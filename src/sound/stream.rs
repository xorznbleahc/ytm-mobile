//! A song's audio off the network, and its decoder.
//!
//! YouTube gives songs out in one of two forms, both AAC: an HLS playlist of short files
//! (ADTS frames after an ID3 tag), or one MP4 of fragments with an index at its start. Either
//! way a song is a list of parts, each loaded on its own, a few ahead of the one being played,
//! and tried again when the connection drops.
//!
//! The ADTS reading, the MP4's trim and how a song's end is measured are Aeri's (ytm-rs,
//! `hls.rs`, `stream.rs`, `audio.rs`), GPL-3.0.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use reqwest::{StatusCode, Url};
use symphonia_codec_aac::AacDecoder;
use symphonia_core::audio::{Channels, SampleBuffer};
use symphonia_core::codecs::{CODEC_TYPE_AAC, CodecParameters, Decoder as _, DecoderOptions};
use symphonia_core::formats::Packet;

use super::tempo::Source as Samples;
use crate::yt::Source;

type Bytes = Arc<[u8]>;

/// Read first: a playlist, or an MP4's index.
const HEAD: u64 = 64 * 1024;
/// Parts loaded ahead of the one playing (5 to 10 s each), and how many at a time.
const AHEAD: usize = 30;
const AT_ONCE: usize = 3;
/// Past this many bytes, what's played is let go of.
const KEPT: usize = 32 * 1024 * 1024;
/// A part is asked for this often, waiting longer each time: half a minute in all.
const TRIES: u32 = 6;
const STALL: Duration = Duration::from_secs(20);

/// Samples in an AAC frame, per channel.
const FRAME: usize = 1024;
/// Encoders put up to this many frames of silence around a song without saying so.
const PADDING: usize = 2 * FRAME;
const PADDING_LEVEL: f32 = 1e-4;

struct Part {
    url: String,
    range: Option<(u64, u64)>,
    /// Seconds into the audio.
    start: f64,
}

#[derive(Clone)]
enum Slot {
    Empty,
    Loading,
    Here(Bytes),
    Failed(String),
}

struct Loaded {
    slots: Vec<Slot>,
    /// The part being read.
    want: usize,
}

/// What an MP4's start says of its samples.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Mp4 {
    rate: u32,
    channels: u16,
    /// Each sample's bytes, where a fragment doesn't say.
    size: u32,
    /// Seconds before the song starts, and how long it is, where it says.
    lead: f64,
    length: Option<f64>,
}

pub struct Song {
    http: reqwest::Client,
    agent: Option<&'static str>,
    runtime: tokio::runtime::Handle,
    parts: Vec<Part>,
    /// None for ADTS.
    mp4: Option<Mp4>,
    /// Seconds.
    pub length: f64,
    /// The length is where the song is to be cut.
    exact: bool,
    loaded: Mutex<Loaded>,
    changed: Condvar,
}

/// The bytes asked for, the file's whole size where it's told, and where they came from.
async fn get(http: &reqwest::Client, url: &str, agent: Option<&str>, range: Option<(u64, u64)>) -> anyhow::Result<(Vec<u8>, Option<u64>, Url)> {
    let mut request = http.get(url);
    if let Some(agent) = agent {
        request = request.header("User-Agent", agent);
    }
    if let Some((from, to)) = range {
        request = request.header("Range", format!("bytes={from}-{to}"));
    }
    // Errors leave the address out: it has this connection's IP address in it.
    let mut answer = tokio::time::timeout(STALL, request.send()).await.context("the song's server didn't answer")?.map_err(reqwest::Error::without_url)?.error_for_status().map_err(reqwest::Error::without_url)?;
    let partial = answer.status() == StatusCode::PARTIAL_CONTENT;
    ensure!(partial || range.is_none_or(|(from, _)| from == 0), "the song's server sent the whole file");
    let total: Option<u64> = answer.headers().get("content-range").and_then(|v| v.to_str().ok()?.rsplit('/').next()?.parse().ok());
    let url = answer.url().clone();
    let mut bytes = Vec::new();
    while let Some(more) = tokio::time::timeout(STALL, answer.chunk()).await.context("the song stopped loading")?.map_err(reqwest::Error::without_url)? {
        bytes.extend_from_slice(&more);
    }
    if let (true, Some((from, to)), Some(total)) = (partial, range, total) {
        ensure!(bytes.len() as u64 == to.min(total.saturating_sub(1)) - from + 1, "part of the song came cut short");
    }
    Ok((bytes, total.filter(|_| partial), url))
}

impl Song {
    pub async fn open(http: &reqwest::Client, source: &Source) -> anyhow::Result<Arc<Self>> {
        let (mut head, total, mut url) = get(http, &source.url, source.agent, Some((0, HEAD - 1))).await?;
        let whole = |head: &[u8], total: Option<u64>| total.is_none_or(|t| t <= head.len() as u64);
        let mut slot = Slot::Empty;
        let (parts, mp4, length) = if head.get(4..8) == Some(b"ftyp") {
            // A long song's index can be longer.
            if let Some(end) = index_end(&head).filter(|end| *end > head.len()) {
                (head, _, url) = get(http, &source.url, source.agent, Some((0, end as u64 - 1))).await?;
            }
            let (mp4, parts, length) = index(&head).context("the song's file has no index")?;
            let parts = parts.into_iter().map(|(range, start)| Part { url: url.to_string(), range: Some(range), start }).collect();
            (parts, Some(mp4), mp4.length.unwrap_or(length - mp4.lead))
        } else {
            if !whole(&head, total) {
                (head, _, url) = get(http, &source.url, source.agent, None).await?;
            }
            if head.starts_with(b"#EXTM3U") {
                let (parts, length) = playlist(&url, std::str::from_utf8(&head)?)?;
                (parts, None, length)
            } else {
                let length = frames(&head, None).len() as f64 * FRAME as f64 / f64::from(adts(&head).context("this song isn't in a form the app plays")?.0);
                slot = Slot::Here(head.into());
                (vec![Part { url: url.into(), range: None, start: 0.0 }], None, length)
            }
        };
        ensure!(!parts.is_empty(), "the song is empty");
        let mut slots = vec![Slot::Empty; parts.len()];
        slots[0] = slot;
        // An MP4 says better itself.
        let cut = source.length.filter(|l| mp4.is_none_or(|m| m.length.is_none()) && *l > 0.0);
        let exact = cut.is_some() || mp4.is_some_and(|m| m.length.is_some());
        Ok(Arc::new(Self {
            http: http.clone(),
            agent: source.agent,
            runtime: tokio::runtime::Handle::current(),
            parts,
            mp4,
            length: cut.unwrap_or(length),
            exact,
            loaded: Loaded { slots, want: 0 }.into(),
            changed: Condvar::new(),
        }))
    }

    /// Load what's to come, as far as there's room for it at once.
    fn load_on(self: &Arc<Self>, loaded: &mut Loaded) {
        let to = (loaded.want + AHEAD).min(self.parts.len());
        let mut loading = loaded.slots.iter().filter(|s| matches!(s, Slot::Loading)).count();
        for k in loaded.want..to {
            if loading >= AT_ONCE {
                break;
            }
            if matches!(loaded.slots[k], Slot::Empty) {
                loaded.slots[k] = Slot::Loading;
                loading += 1;
                self.load(k);
            }
        }
    }

    fn load(self: &Arc<Self>, k: usize) {
        let (http, agent, url, range) = (self.http.clone(), self.agent, self.parts[k].url.clone(), self.parts[k].range);
        // Nobody plays it any more: what's loading is let go of.
        let song = Arc::downgrade(self);
        self.runtime.spawn(async move {
            let mut tried = 0;
            let slot = loop {
                match get(&http, &url, agent, range).await {
                    Ok((bytes, ..)) => break Slot::Here(bytes.into()),
                    Err(e) => {
                        tried += 1;
                        // An address that ran out doesn't come back.
                        let refused = e.downcast_ref::<reqwest::Error>().and_then(reqwest::Error::status).is_some_and(|s| s.is_client_error() && s != StatusCode::TOO_MANY_REQUESTS);
                        if refused || tried == TRIES || song.strong_count() == 0 {
                            log::warn!("part {k} of a song: {e:#}");
                            break Slot::Failed(if refused { "YouTube stopped giving out this song. Play it again.".into() } else { "The song stopped loading. Check your internet and try again.".into() });
                        }
                        tokio::time::sleep(Duration::from_millis(500 << tried.min(4))).await;
                    }
                }
            };
            let Some(song) = song.upgrade() else { return };
            let mut loaded = song.loaded.lock().unwrap();
            loaded.slots[k] = slot;
            song.load_on(&mut loaded);
            drop(loaded);
            song.changed.notify_all();
        });
    }

    /// Part `k`, waiting for it; none when `gone` comes first. Only looking at it (`peek`)
    /// leaves what's loaded ahead as it is.
    fn part(self: &Arc<Self>, k: usize, gone: &AtomicBool, peek: bool) -> Result<Option<Bytes>, String> {
        let mut loaded = self.loaded.lock().unwrap();
        if !peek && loaded.want != k {
            loaded.want = k;
            let size = |s: &Slot| if let Slot::Here(b) = s { b.len() } else { 0 };
            if loaded.slots.iter().map(size).sum::<usize>() > KEPT {
                for (i, slot) in loaded.slots.iter_mut().enumerate() {
                    if (i + 1 < k || i > k + AHEAD) && matches!(slot, Slot::Here(_)) {
                        *slot = Slot::Empty;
                    }
                }
            }
        }
        // The one waited for goes before those ahead.
        if matches!(loaded.slots[k], Slot::Empty) {
            loaded.slots[k] = Slot::Loading;
            self.load(k);
        }
        if !peek {
            self.load_on(&mut loaded);
        }
        loop {
            if gone.load(Relaxed) {
                return Ok(None);
            }
            match &loaded.slots[k] {
                Slot::Here(bytes) => return Ok(Some(bytes.clone())),
                Slot::Failed(why) => return Err(why.clone()),
                Slot::Loading => {}
                // Let go of meanwhile, by another reader.
                Slot::Empty => {
                    loaded.slots[k] = Slot::Loading;
                    self.load(k);
                }
            }
            loaded = self.changed.wait_timeout(loaded, Duration::from_millis(200)).unwrap().0;
        }
    }
}

/// The parts in an HLS playlist, and its length.
fn playlist(base: &Url, text: &str) -> anyhow::Result<(Vec<Part>, f64)> {
    let (mut parts, mut length, mut next) = (Vec::new(), 0.0, None);
    for line in text.lines().map(str::trim) {
        if let Some(seconds) = line.strip_prefix("#EXTINF:") {
            next = Some(seconds.split(',').next().unwrap_or_default().trim().parse::<f64>()?);
        } else if line.starts_with("#EXT-X-MAP:") || line.starts_with("#EXT-X-BYTERANGE:") || line.starts_with("#EXT-X-KEY:") && !line.contains("METHOD=NONE") {
            bail!("this song isn't in a form the app plays");
        } else if !line.is_empty() && !line.starts_with('#') {
            parts.push(Part { url: base.join(line)?.into(), range: None, start: length });
            length += next.take().filter(|s| s.is_finite() && *s >= 0.0).context("the song's playlist is broken")?;
        }
    }
    Ok((parts, length))
}

const RATES: [u32; 13] = [96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000, 7_350];

/// The rate, channels, header and whole length of the ADTS frame `data` starts with.
fn adts_frame(data: &[u8]) -> Option<(u32, u16, usize, usize)> {
    let h = data.get(..7)?;
    if h[0] != 0xff || h[1] & 0xf6 != 0xf0 {
        return None;
    }
    let header = if h[1] & 1 == 1 { 7 } else { 9 };
    let rate = *RATES.get(((h[2] >> 2) & 0xf) as usize)?;
    let channels = u16::from((h[2] & 1) << 2 | h[3] >> 6);
    let len = usize::from(h[3] & 3) << 11 | usize::from(h[4]) << 3 | usize::from(h[5]) >> 5;
    // One AAC frame in each, as YouTube writes them.
    (len >= header && len <= data.len() && h[6] & 3 == 0).then_some((rate, channels, header, len))
}

/// The rate and channels of the first ADTS frame in `data`.
fn adts(data: &[u8]) -> Option<(u32, u16)> {
    (after_id3(data)..data.len()).find_map(|at| adts_frame(&data[at..])).map(|(rate, channels, ..)| (rate, channels))
}

fn after_id3(data: &[u8]) -> usize {
    if data.len() < 10 || !data.starts_with(b"ID3") {
        return 0;
    }
    let size = data[6..10].iter().fold(0, |n, b| n << 7 | usize::from(b & 0x7f));
    (10 + size + if data[5] & 0x10 != 0 { 10 } else { 0 }).min(data.len())
}

/// Where each AAC frame of a part is in it.
fn frames(data: &[u8], mp4: Option<Mp4>) -> Vec<Range<usize>> {
    let mut frames = Vec::new();
    if let Some(mp4) = mp4 {
        fragments(data, mp4, &mut frames);
        return frames;
    }
    let mut at = after_id3(data);
    while at < data.len() {
        match adts_frame(&data[at..]) {
            Some((.., header, len)) => {
                frames.push(at + header..at + len);
                at += len;
            }
            // Damaged: on to where one starts again.
            None => at += 1,
        }
    }
    frames
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// The MP4 boxes in `b[within]`: what each is, where it starts and where its contents are,
/// the last one's as far as it's there.
fn boxes(b: &[u8], within: Range<usize>) -> impl Iterator<Item = ([u8; 4], usize, Range<usize>)> {
    let mut at = within.start;
    std::iter::from_fn(move || {
        let size = be32(b, at)? as usize;
        let kind: [u8; 4] = b.get(at + 4..at + 8)?.try_into().ok()?;
        if size < 8 || at >= within.end {
            return None;
        }
        let start = at;
        at = at.checked_add(size)?;
        Some((kind, start, start + 8..at.min(within.end).max(start + 8)))
    })
}

fn inside(b: &[u8], mut within: Range<usize>, path: &[&[u8; 4]]) -> Option<Range<usize>> {
    for kind in path {
        within = boxes(b, within).find(|(k, ..)| k == *kind)?.2;
    }
    Some(within)
}

/// Where an MP4's index ends, going by what of it is in `head`.
fn index_end(head: &[u8]) -> Option<usize> {
    let mut end = 0;
    for (kind, start, _) in boxes(head, 0..head.len()) {
        end = start + be32(head, start)? as usize;
        if &kind == b"sidx" {
            return Some(end);
        }
    }
    // The index is past what's here, not far.
    Some(end + 4096).filter(|end| *end < 16 * 1024 * 1024)
}

/// An MP4's samples, its fragments (their bytes, and seconds) and all of their length.
#[allow(clippy::type_complexity)]
fn index(head: &[u8]) -> Option<(Mp4, Vec<((u64, u64), f64)>, f64)> {
    let all = 0..head.len();
    let time = |at: Range<usize>| be32(&head[at.clone()], if head.get(at.start) == Some(&1) { 20 } else { 12 }).filter(|t| *t > 0).map(f64::from);
    let moov = inside(head, all.clone(), &[b"moov"])?;
    let trak = inside(head, moov.clone(), &[b"trak"])?;
    let media = time(inside(head, trak.clone(), &[b"mdia", b"mdhd"])?)?;
    let movie = time(inside(head, moov.clone(), &[b"mvhd"])?)?;
    let stsd = inside(head, trak.clone(), &[b"mdia", b"minf", b"stbl", b"stsd"])?;
    // The entry's own fields come before what's in it.
    let entry = inside(head, stsd.start + 8..stsd.end, &[b"mp4a"])?;
    let esds = inside(head, entry.start + 28..entry.end, &[b"esds"])?;
    let (rate, channels) = config(&head[esds])?;
    let mut mp4 = Mp4 { rate, channels, ..Default::default() };
    mp4.size = inside(head, moov, &[b"mvex", b"trex"]).and_then(|t| be32(&head[t], 16)).unwrap_or(0);
    if let Some(at) = inside(head, trak, &[b"edts", b"elst"]) {
        let edit = &head[at];
        let (length, from) = if edit.first() == Some(&1) { (be64(edit, 8)?, be64(edit, 16)?) } else { (be32(edit, 8)?.into(), be32(edit, 12)?.into()) };
        // One that skips far into the song isn't about the encoder's silence.
        if be32(edit, 4) == Some(1) && from as f64 <= media {
            mp4.lead = from as f64 / media;
            mp4.length = Some(length as f64 / movie).filter(|l| *l > 0.0);
        }
    }

    let (_, start, at) = boxes(head, all).find(|(kind, ..)| kind == b"sidx")?;
    let whole = start + be32(head, start)? as usize;
    let sidx = head.get(at.start..whole)?;
    let scale = f64::from(be32(sidx, 8).filter(|t| *t > 0)?);
    let (first, from, counts) = if sidx[0] == 0 { (be32(sidx, 12)?.into(), be32(sidx, 16)?.into(), 20) } else { (be64(sidx, 12)?, be64(sidx, 20)?, 28) };
    let count = be32(sidx, counts)? & 0xffff;
    let (mut byte, mut ticks, mut parts) = (whole as u64 + from, first, Vec::new());
    for i in 0..count as usize {
        let size = u64::from(be32(sidx, counts + 4 + 12 * i)?);
        // The top bit is for an index of indexes.
        if size == 0 || size >> 31 != 0 {
            return None;
        }
        parts.push(((byte, byte + size - 1), ticks as f64 / scale));
        byte += size;
        ticks += u64::from(be32(sidx, counts + 8 + 12 * i)?);
    }
    // The song may be over before its last fragment is.
    let length = ticks as f64 / scale;
    mp4.length = mp4.length.map(|l| l.min(length - mp4.lead));
    Some((mp4, parts, length))
}

/// The rate and channels in an `esds` box: the decoder's setup is its descriptor 5.
fn config(esds: &[u8]) -> Option<(u32, u16)> {
    let mut at = 4;
    loop {
        let tag = *esds.get(at)?;
        let (mut size, mut byte) = (0, 0x80);
        while byte & 0x80 != 0 {
            at += 1;
            byte = *esds.get(at)?;
            size = size << 7 | usize::from(byte & 0x7f);
        }
        at += 1;
        match tag {
            3 => {
                let flags = *esds.get(at + 2)?;
                at += 3 + if flags & 0x80 != 0 { 2 } else { 0 } + if flags & 0x20 != 0 { 2 } else { 0 };
            }
            4 => at += 13,
            5 => {
                let bits = u16::from_be_bytes(esds.get(at..at + 2)?.try_into().ok()?);
                // Of HE-AAC, the plain half plays. (YouTube has better for nearly every song.)
                return Some((*RATES.get(usize::from(bits >> 7 & 0xf))?, bits >> 3 & 0xf));
            }
            _ => at += size,
        }
    }
}

/// Where the samples of a part's fragments are.
fn fragments(data: &[u8], mp4: Mp4, frames: &mut Vec<Range<usize>>) {
    for (kind, start, moof) in boxes(data, 0..data.len()) {
        if &kind != b"moof" {
            continue;
        }
        let Some(traf) = inside(data, moof.clone(), &[b"traf"]) else { continue };
        let Some(tfhd) = inside(data, traf.clone(), &[b"tfhd"]).map(|at| &data[at]) else { continue };
        let flags = be32(tfhd, 0).unwrap_or(0) & 0xff_ffff;
        let fields = [(0x1, 8), (0x2, 4), (0x8, 4)].iter().filter(|(flag, _)| flags & flag != 0).map(|(_, size)| size).sum::<usize>();
        let size = if flags & 0x10 != 0 { be32(tfhd, 8 + fields).unwrap_or(0) } else { mp4.size };
        // Right after this box and the next one's header, unless a run says.
        let mut at = moof.end + 8;
        for (_, _, run) in boxes(data, traf).filter(|(kind, ..)| kind == b"trun") {
            let run = &data[run];
            let (Some(flags), Some(count)) = (be32(run, 0), be32(run, 4)) else { continue };
            let mut field = 8;
            if flags & 0x1 != 0 {
                at = start + be32(run, field).unwrap_or(0) as usize;
                field += 4;
            }
            if flags & 0x4 != 0 {
                field += 4;
            }
            let has = |flag: u32| if flags & flag != 0 { 4 } else { 0 };
            for _ in 0..count {
                let size = if flags & 0x200 != 0 { be32(run, field + has(0x100)) } else { Some(size) };
                let Some(to) = size.map(|s| at + s as usize).filter(|to| *to <= data.len() && *to > at) else { break };
                frames.push(at..to);
                at = to;
                field += has(0x100) + has(0x200) + has(0x400) + has(0x800);
            }
        }
    }
}

/// A song decoded from somewhere in it on, two channels interleaved, without the silence
/// its encoder put around it.
pub struct Decoder {
    song: Arc<Song>,
    gone: Arc<AtomicBool>,
    peek: bool,
    rate: u32,
    aac: AacDecoder,
    part: usize,
    data: Bytes,
    frames: std::vec::IntoIter<Range<usize>>,
    samples: Option<SampleBuffer<f32>>,
    /// Decoded and not handed out yet, from `at` on.
    out: Vec<f32>,
    at: usize,
    /// Samples to drop before the place asked for, and to hand out until the song's end.
    skip: usize,
    left: usize,
    over: bool,
    /// Why it ended early.
    pub failed: Arc<Mutex<Option<String>>>,
}

impl Decoder {
    /// From `from` seconds on. None when `gone` came first.
    pub fn new(song: Arc<Song>, from: f64, gone: Arc<AtomicBool>, peek: bool) -> anyhow::Result<Option<Self>> {
        let lead = song.mp4.map_or(0.0, |m| m.lead);
        let part = song.parts.partition_point(|p| p.start <= from + lead).saturating_sub(1);
        let Some(data) = song.part(part, &gone, peek).map_err(anyhow::Error::msg)? else { return Ok(None) };
        let (rate, channels) = match song.mp4 {
            Some(m) => (m.rate, m.channels),
            None => adts(&data).context("this song isn't in a form the app plays")?,
        };
        let channels = match channels {
            1 => Channels::FRONT_LEFT,
            2 => Channels::FRONT_LEFT | Channels::FRONT_RIGHT,
            n => bail!("songs with {n} channels aren't supported"),
        };
        let mut params = CodecParameters::new();
        params.for_codec(CODEC_TYPE_AAC).with_sample_rate(rate).with_channels(channels);
        let samples = |seconds: f64| 2 * (seconds.max(0.0) * f64::from(rate)).round() as usize;
        let mut decoder = Self {
            aac: AacDecoder::try_new(&params, &DecoderOptions::default())?,
            frames: frames(&data, song.mp4).into_iter(),
            skip: samples(from + lead - song.parts[part].start),
            left: if song.exact { samples(song.length - from) } else { usize::MAX },
            song,
            gone,
            peek,
            rate,
            part,
            data,
            samples: None,
            out: Vec::new(),
            at: 0,
            over: false,
            failed: Arc::default(),
        };
        if from == 0.0 && lead == 0.0 {
            while decoder.out.len() < 4 * PADDING && !decoder.over {
                decoder.decode();
            }
            decoder.at = 2 * decoder.out.chunks_exact(2).take(PADDING).take_while(|f| quiet(f)).count();
        }
        Ok(Some(decoder))
    }

    /// The next frame onto `out`, or the end.
    fn decode(&mut self) {
        self.out.drain(..self.at);
        self.at = 0;
        let Some(frame) = self.frames.next() else {
            let next = if self.part + 1 < self.song.parts.len() { self.song.part(self.part + 1, &self.gone, self.peek) } else { Ok(None) };
            match next {
                Ok(Some(data)) => {
                    self.part += 1;
                    self.frames = frames(&data, self.song.mp4).into_iter();
                    self.data = data;
                }
                end => {
                    self.over = true;
                    *self.failed.lock().unwrap() = end.err();
                    if !self.song.exact {
                        let padding = self.out.chunks_exact(2).rev().take(PADDING).take_while(|f| quiet(f)).count();
                        self.out.truncate(self.out.len() - 2 * padding);
                    }
                }
            }
            return;
        };
        match self.aac.decode(&Packet::new_from_slice(0, 0, FRAME as u64, &self.data[frame])) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                let samples = self.samples.get_or_insert_with(|| SampleBuffer::new(decoded.capacity() as u64, spec));
                samples.copy_interleaved_ref(decoded);
                if spec.channels.count() == 1 {
                    self.out.extend(samples.samples().iter().flat_map(|s| [*s, *s]));
                } else {
                    self.out.extend_from_slice(samples.samples());
                }
            }
            // Silence in its place keeps the time.
            Err(e) => {
                log::debug!("a damaged frame: {e}");
                self.out.resize(self.out.len() + 2 * FRAME, 0.0);
            }
        }
        let drop = self.skip.min(self.out.len());
        self.skip -= drop;
        self.at = drop;
    }
}

fn quiet(frame: &[f32]) -> bool {
    frame.iter().all(|s| s.abs() < PADDING_LEVEL)
}

impl Iterator for Decoder {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.left == 0 {
            return None;
        }
        // What may be the silence at the end is held back until it's known.
        while !self.over && self.out.len() - self.at <= if self.song.exact { 0 } else { 2 * PADDING } {
            self.decode();
        }
        let sample = *self.out.get(self.at)?;
        self.at += 1;
        self.left -= 1;
        Some(sample)
    }
}

impl Samples for Decoder {
    fn channels(&self) -> usize {
        2
    }

    fn rate(&self) -> u32 {
        self.rate
    }
}

/// How a song ends: seconds of silence after its music, and how long its music was fading
/// out before that.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tail {
    pub silence: f64,
    pub fade: f64,
}

/// How much of a song's end is looked at.
const TAIL: f64 = 30.0;
const WINDOW: f64 = 0.05;
/// Silence is at least this quiet (dBFS).
const SILENT_DB: f32 = -60.0;

impl Tail {
    pub fn of(song: Arc<Song>, gone: Arc<AtomicBool>) -> Option<Self> {
        let mut end = Decoder::new(song.clone(), (song.length - TAIL).max(0.0), gone.clone(), true).ok()??;
        let samples = 2 * (WINDOW * f64::from(end.rate)) as usize;
        let levels: Vec<f32> = std::iter::from_fn(|| level(&mut end, samples)).collect();
        (!gone.load(Relaxed)).then(|| Self::measure(&levels))
    }

    /// The music ends after its last window above both `SILENT_DB` and 50 dB under the end's
    /// loud level (its 95th percentile). Its fade-out starts after its last window within
    /// 6 dB of that.
    fn measure(levels: &[f32]) -> Self {
        let mut sorted = levels.to_vec();
        sorted.sort_by(f32::total_cmp);
        let Some(&loud) = sorted.get(sorted.len() * 95 / 100) else { return Self::default() };
        let silent = (loud - 50.0).min(SILENT_DB);
        let end = levels.iter().rposition(|l| *l > silent).map_or(0, |i| i + 1);
        let from = levels[..end].iter().rposition(|l| *l >= loud - 6.0).map_or(0, |i| i + 1);
        Self { silence: WINDOW * (levels.len() - end) as f64, fade: WINDOW * (end - from) as f64 }
    }
}

/// How loud the next `n` samples are (dBFS); none once it's over.
fn level(of: &mut impl Iterator<Item = f32>, n: usize) -> Option<f32> {
    let (sum, count) = of.take(n).fold((0.0, 0), |(sum, count), s| (sum + s * s, count + 1));
    (count > 0).then(|| 10.0 * (sum / count as f32).log10())
}

/// Take the silence off the start of a song, up to `max` seconds of it; how much went.
pub fn skip_silence(of: &mut impl Samples, max: f64) -> f64 {
    let frames = of.rate() as usize / 100;
    let mut skipped = 0;
    while (skipped as f64) < max * f64::from(of.rate())
        && let Some(db) = level(of, 2 * frames)
    {
        skipped += frames;
        if db > SILENT_DB {
            break;
        }
    }
    skipped as f64 / f64::from(of.rate())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
        let body = parts.concat();
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, &body].concat()
    }

    fn words(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_be_bytes()).collect()
    }

    fn header(length: u32, lead: u32) -> Vec<u8> {
        // 44.1 kHz, stereo.
        let esds = [&[0; 4][..], &[3, 25, 0, 0, 0, 4, 17, 0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 2, 0x12, 0x10]].concat();
        let stsd = boxed(b"stsd", &[&words(&[0, 1]), &boxed(b"mp4a", &[&[0; 28], &boxed(b"esds", &[&esds])])]);
        let mdhd = boxed(b"mdhd", &[&words(&[0, 0, 0, 44_100, 0])]);
        let mdia = boxed(b"mdia", &[&mdhd, &boxed(b"minf", &[&boxed(b"stbl", &[&stsd])])]);
        let edts = boxed(b"edts", &[&boxed(b"elst", &[&words(&[0, 1, length, lead, 0x1_0000])])]);
        let mvex = boxed(b"mvex", &[&boxed(b"trex", &[&words(&[0, 1, 1, 1024, 7, 0])])]);
        let moov = boxed(b"moov", &[&boxed(b"mvhd", &[&words(&[0, 0, 0, 1000, 0])]), &mvex, &boxed(b"trak", &[&edts, &mdia])]);
        let sidx = boxed(b"sidx", &[&words(&[0, 1, 44_100, 0, 0, 2, 500, 441_000, 0, 300, 220_500, 0])]);
        [boxed(b"ftyp", &[b"dash"]), moov, sidx].concat()
    }

    #[test]
    fn reads_an_mp4s_index() {
        let head = header(14_900, 1600);
        assert_eq!(index_end(&head), Some(head.len()));
        assert!(index_end(&head[..head.len() - 20]) == Some(head.len()), "known before all of it is there");
        let (mp4, parts, length) = index(&head).unwrap();
        assert_eq!((mp4.rate, mp4.channels, mp4.size, length), (44_100, 2, 7, 15.0));
        assert!((mp4.lead - 1600.0 / 44_100.0).abs() < 1e-9 && mp4.length == Some(14.9));
        let n = head.len() as u64;
        assert_eq!(parts, [((n, n + 499), 0.0), ((n + 500, n + 799), 10.0)]);
        // Said to be longer than it is.
        assert!((index(&header(30_000, 0)).unwrap().0.length.unwrap() - 15.0).abs() < 1e-9);
        assert!(index(&head[..head.len() - 20]).is_none() && index(b"").is_none());
    }

    #[test]
    fn finds_the_frames_of_a_fragment() {
        let mp4 = Mp4 { size: 3, ..Default::default() };
        let part = |tfhd: &[u32], trun: &[u32]| {
            let moof = boxed(b"moof", &[&boxed(b"mfhd", &[&words(&[0, 1])]), &boxed(b"traf", &[&boxed(b"tfhd", &[&words(tfhd)]), &boxed(b"trun", &[&words(trun)])])]);
            (moof.len() + 8, [moof, boxed(b"mdat", &[&[0; 9]])].concat())
        };
        // Each with a size of its own, after its duration.
        let (at, data) = part(&[0x2_0000, 1], &[0x300, 2, 1024, 4, 1024, 5]);
        assert_eq!(frames(&data, Some(mp4)), [at..at + 4, at + 4..at + 9]);
        // All of one size, the track's or the fragment's; one past the end is left out.
        let (at, data) = part(&[0x2_0000, 1], &[0, 4]);
        assert_eq!(frames(&data, Some(mp4)), [at..at + 3, at + 3..at + 6, at + 6..at + 9]);
        // Where the run says, over right after the box.
        let from = at + 4;
        let (at, data) = part(&[0x2_0010, 1, 9], &[0x1, 1, from as u32]);
        assert_ne!(from, at);
        assert_eq!(frames(&data, Some(mp4)), [from..from + 9]);
    }

    #[test]
    fn finds_the_frames_of_a_playlists_part() {
        let frame = |payload: usize| {
            let len = payload + 7;
            [vec![0xff, 0xf1, 0x50, 0x80 | (len >> 11) as u8, (len >> 3) as u8, (len << 5) as u8 | 0x1f, 0xfc], vec![0; payload]].concat()
        };
        let id3 = [&b"ID3\x04\0\0\0\0\0\x05"[..], &[0xff; 5]].concat();
        let data = [id3, frame(20), vec![1, 2, 3], frame(9)].concat();
        assert_eq!(adts(&data), Some((44_100, 2)));
        assert_eq!(frames(&data, None), [22..42, 52..61]);
        assert!(frames(&data[..30], None).is_empty() && adts(b"").is_none());
    }

    #[test]
    fn reads_a_playlist() {
        let base = Url::parse("https://a/b/list.m3u8").unwrap();
        let (parts, length) = playlist(&base, "#EXTM3U\n#EXTINF:5.5,\n1.aac\n#EXTINF:4,title\nhttps://c/2.aac\n#EXT-X-ENDLIST\n").unwrap();
        assert_eq!(parts.iter().map(|p| (&*p.url, p.start)).collect::<Vec<_>>(), [("https://a/b/1.aac", 0.0), ("https://c/2.aac", 5.5)]);
        assert_eq!(length, 9.5);
        assert!(playlist(&base, "#EXTM3U\n1.aac").is_err());
        assert!(playlist(&base, "#EXTM3U\n#EXT-X-MAP:URI=\"i\"\n#EXTINF:5,\n1.mp4").is_err());
    }

    #[test]
    fn hears_where_the_music_ends() {
        let flat = |db: f32, seconds: f64| vec![db; (seconds / WINDOW) as usize];
        let near = |a: f64, b: f64| (a - b).abs() < 0.11;
        let hard = Tail::measure(&[flat(-12.0, 25.0), flat(-90.0, 5.0)].concat());
        assert!(near(hard.silence, 5.0) && near(hard.fade, 0.0), "{hard:?}");
        let down: Vec<f32> = (0..200).map(|i| -12.0 - i as f32 * 0.25).collect();
        let fades = Tail::measure(&[flat(-12.0, 18.0), down, flat(-100.0, 2.0)].concat());
        assert!(near(fades.silence, 2.0) && near(fades.fade, 8.75), "{fades:?}");
        assert_eq!(Tail::measure(&[]), Tail::default());
    }
}
