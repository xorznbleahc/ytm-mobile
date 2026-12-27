//! The sound: songs are loaded and decoded here (`sound/stream.rs`), each on a thread of its
//! own, and mixed on the device's thread, where the equalizer and the other effects are too.
//! So songs can run into each other without a gap or fade over one another.
//!
//! The effects and how songs fade are Aeri's (ytm-rs, `audio.rs`), GPL-3.0.

mod bass;
pub mod eq;
mod limiter;
pub mod reverb;
pub mod stereo;
mod stream;
mod tempo;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use anyhow::Context;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use tokio::sync::mpsc::UnboundedSender;

use crate::output;
use crate::player::Cmd;
use crate::yt::Source;
use stream::{Decoder, Song, Tail};
use tempo::{Speed, Tempo};

/// Asked of the phone, which brings it to its speaker's or headphones' own.
const RATE: u32 = 48_000;
/// Each song is worked out this far ahead (s), so changes to its speed are heard soon.
const READY: f64 = 0.3;
/// How long pausing takes to fade (s), with "Fade when pausing" and without.
const PAUSE_FADE: f32 = 0.2;
const INSTANT_FADE: f32 = 0.005;
/// Where one song is left for another, or for another place in it (s): long enough not to click.
const QUICK_FADE: f64 = 0.04;
const SEEK_FADE: f64 = 0.01;
/// The longest silence taken off the start of a song faded into (s).
const MAX_LEAD: f64 = 8.0;
/// A song's end is looked at when this much of it is left (s).
const LOOK_AT_END: f64 = 60.0;
/// Quieter than this for so long (s) in a song's second half is its end.
const SILENT_LEVEL: f32 = 0.001;
const SILENT_FOR: f64 = 3.0;

/// How songs play, as Settings has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub speed: f32,
    pub keep_pitch: bool,
    pub semitones: i32,
    /// Pausing turns the music down first.
    pub pause_fade: bool,
    /// How long songs fade into each other (s), and how.
    pub crossfade: Option<(f64, Style)>,
    pub skip_silence: bool,
    /// Keep peaks from clipping: for songs turned up.
    pub limit: bool,
    pub eq: Option<eq::Gains>,
    pub no_clip: bool,
    /// Per cent, both.
    pub bass: u8,
    pub reverb: u8,
    pub room: reverb::RoomSize,
    pub stereo: stereo::Settings,
}

/// What the player is doing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Snapshot {
    /// The number of the load this is about.
    pub load: u64,
    pub position: f64,
    /// 0 while unknown.
    pub length: f64,
    pub playing: bool,
    #[cfg_attr(not(target_os = "ios"), allow(dead_code))]
    pub speed: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Style {
    #[default]
    Linear,
    Smooth,
    /// The basslines change places over the middle of the fade, so they don't mix.
    BassSwap,
}

/// How loud a fading song is, and its bass.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Gain {
    full: f32,
    bass: f32,
}

impl Style {
    fn gain(self, x: f32) -> Gain {
        let smooth = |x: f32| x * x * (3.0 - 2.0 * x);
        match self {
            Self::Linear => Gain { full: x, bass: x },
            Self::Smooth => Gain { full: smooth(x), bass: smooth(x) },
            Self::BassSwap => Gain { full: x, bass: smooth(((x - 0.3) / 0.4).clamp(0.0, 1.0)) },
        }
    }
}

/// A song coming up from silence, or going down to it from how loud it was. In frames.
#[derive(Clone, Copy)]
struct Fade {
    out_from: Option<Gain>,
    at: u32,
    len: u32,
    /// Full volume until then.
    hold: u32,
    style: Style,
}

impl Fade {
    fn gain(&self) -> Gain {
        let x = self.at.saturating_sub(self.hold) as f32 / (self.len - self.hold).max(1) as f32;
        match self.out_from {
            None => self.style.gain(x),
            Some(from) => {
                let to = self.style.gain(1.0 - x);
                Gain { full: from.full * to.full, bass: from.bass * to.bass }
            }
        }
    }
}

/// What a song's thread has ready for the device's: a second of the song each block starts
/// at, and its samples.
#[derive(Default)]
struct Line {
    queue: Mutex<Queue>,
    room: Condvar,
    /// The song isn't wanted any more.
    gone: Arc<AtomicBool>,
}

#[derive(Default)]
struct Queue {
    blocks: VecDeque<(f64, Vec<f32>)>,
    /// Played, to fill again: the device's thread never frees memory.
    spare: Vec<Vec<f32>>,
    over: bool,
    failed: Option<String>,
}

impl Line {
    /// Whether to go on, once there's room.
    fn push(&self, at: f64, block: Vec<f32>, most: usize) -> bool {
        let mut queue = self.queue.lock().unwrap();
        queue.blocks.push_back((at, block));
        while queue.blocks.len() >= most && !self.gone.load(Relaxed) {
            queue = self.room.wait_timeout(queue, Duration::from_millis(200)).unwrap().0;
        }
        !self.gone.load(Relaxed)
    }

    fn ready(&self) -> bool {
        !self.queue.lock().unwrap().blocks.is_empty()
    }

    /// Ended without a sound.
    fn dead(&self) -> bool {
        let queue = self.queue.lock().unwrap();
        queue.over && queue.blocks.is_empty()
    }
}

/// What's known of a song once it's opened, kept when it's played from another place.
#[derive(Clone, Default)]
struct Known {
    song: Arc<OnceLock<Arc<Song>>>,
    tail: Arc<OnceLock<Tail>>,
}

/// A song playing from somewhere in it on.
struct Voice {
    load: u64,
    source: Source,
    known: Known,
    line: Arc<Line>,
    block: Vec<f32>,
    /// The next frame of the block, and where in the song the block starts (s).
    frame: usize,
    at: f64,
    /// Nothing was ready: not looked at again for this buffer.
    dry: bool,
    over: bool,
    /// Over before its end.
    failed: bool,
    /// How loud it's to be, and is.
    volume: f32,
    gain: f32,
    fade: Option<Fade>,
    low: [f32; 2],
    /// Frames of silence so far.
    quiet: u32,
}

enum Next {
    Frame([f32; 2]),
    Waiting,
    Over,
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.line.gone.store(true, Relaxed);
        self.line.room.notify_all();
    }
}

impl Voice {
    fn new(load: u64, source: Source, known: Known, at: f64, volume: f32) -> Self {
        Self { load, source, known, line: Arc::default(), block: Vec::new(), frame: 0, at, dry: false, over: false, failed: false, volume, gain: volume, fade: None, low: [0.0; 2], quiet: 0 }
    }

    fn position(&self, rate: u32, speed: f32) -> f64 {
        self.at + self.frame as f64 / f64::from(rate) * f64::from(speed)
    }

    fn length(&self) -> f64 {
        self.known.song.get().map_or(0.0, |s| s.length)
    }

    /// Go to second `to` of what's ready, letting go of what's before it: whether that's there.
    fn catch_up(&mut self, to: f64, rate: u32, speed: f32) -> bool {
        let per_frame = f64::from(speed) / f64::from(rate);
        let mut queue = self.line.queue.lock().unwrap();
        while let Some((at, block)) = queue.blocks.pop_front() {
            let frame = ((to - at) / per_frame).max(0.0) as usize;
            if 2 * frame < block.len() {
                let played = std::mem::replace(&mut self.block, block);
                queue.spare.push(played);
                (self.at, self.frame) = (at, frame);
                drop(queue);
                self.line.room.notify_all();
                return true;
            }
            queue.spare.push(block);
        }
        drop(queue);
        self.line.room.notify_all();
        false
    }

    fn fading_out(&self) -> bool {
        self.fade.is_some_and(|f| f.out_from.is_some())
    }

    fn fade_out(&mut self, len: u32, hold: u32, style: Style) {
        let out_from = Some(self.fade.map_or(Gain { full: 1.0, bass: 1.0 }, |f| f.gain()));
        self.fade = Some(Fade { out_from, at: 0, len, hold, style });
    }

    fn next(&mut self, glide: f32, low_pass: f32) -> Next {
        if self.over || self.fade.is_some_and(|f| f.out_from.is_some() && f.at >= f.len) {
            return Next::Over;
        }
        if 2 * self.frame >= self.block.len() {
            if self.dry {
                return Next::Waiting;
            }
            let mut queue = self.line.queue.lock().unwrap();
            let Some((at, block)) = queue.blocks.pop_front() else {
                (self.dry, self.over, self.failed) = (true, queue.over, queue.failed.is_some());
                return if queue.over { Next::Over } else { Next::Waiting };
            };
            let played = std::mem::replace(&mut self.block, block);
            queue.spare.push(played);
            drop(queue);
            self.line.room.notify_all();
            (self.at, self.frame) = (at, 0);
        }
        let mut frame = [self.block[2 * self.frame], self.block[2 * self.frame + 1]];
        self.frame += 1;
        self.quiet = if frame.iter().all(|s| s.abs() < SILENT_LEVEL) { self.quiet.saturating_add(1) } else { 0 };
        self.gain += (self.volume - self.gain) * glide;
        let gain = self.fade.map(|f| f.gain());
        for (s, low) in frame.iter_mut().zip(&mut self.low) {
            *s *= self.gain;
            *low += low_pass * (*s - *low);
            if let Some(g) = gain {
                // The rest is `s - low`, so with both the same this is `s` times that.
                *s = *s * g.full + *low * (g.bass - g.full);
            }
        }
        if let Some(fade) = &mut self.fade {
            fade.at += 1;
            if fade.at >= fade.len && fade.out_from.is_none() {
                self.fade = None;
            }
        }
        Next::Frame(frame)
    }
}

/// What the device's thread reads the effects' settings from.
#[derive(Default)]
struct Wanted {
    speed: Arc<Speed>,
    eq: Arc<eq::EqParams>,
    bass: Arc<bass::BassParams>,
    reverb: Arc<reverb::ReverbParams>,
    stereo: Arc<stereo::StereoParams>,
    limit: Arc<AtomicBool>,
}

struct Effects {
    eq: eq::Eq,
    bass: bass::Bass,
    reverb: reverb::Reverb,
    stereo: stereo::Stereo,
    limiter: limiter::Limiter,
}

impl Effects {
    fn new(w: &Wanted, rate: u32) -> Self {
        Self {
            eq: eq::Eq::new(w.eq.clone(), rate, 2),
            bass: bass::Bass::new(w.bass.clone(), rate, 2),
            reverb: reverb::Reverb::new(w.reverb.clone(), rate),
            stereo: stereo::Stereo::new(w.stereo.clone(), rate),
            limiter: limiter::Limiter::new(w.limit.clone(), rate, 2),
        }
    }

    fn process(&mut self, frame: &mut [f32; 2]) {
        for (c, s) in frame.iter_mut().enumerate() {
            *s = self.eq.process(*s, c);
        }
        // What makes the music's peaks higher has them held.
        if self.bass.process(frame) | self.reverb.process(frame) {
            self.limiter.boost();
        }
        self.stereo.process(frame);
        if self.stereo.boosts() {
            self.limiter.boost();
        }
        for (c, s) in frame.iter_mut().enumerate() {
            *s = self.limiter.process(*s, c);
        }
    }
}

struct Mixer {
    tx: UnboundedSender<Cmd>,
    rate: u32,
    sound: Sound,
    wanted: Wanted,
    effects: Effects,
    /// The song that plays, or is about to: its number is known before its stream is.
    load: u64,
    now: Option<Voice>,
    /// Goes on when that one ends.
    next: Option<Voice>,
    /// The playing song's other version, to turn to once it's ready, and how much further on
    /// the same moment is in it (s).
    aside: Option<(Voice, f64)>,
    /// Fading out, or about to once the one after them is heard.
    leaving: Vec<Voice>,
    /// How the song that's about to play comes in over them (s).
    entry: Option<(f64, Style)>,
    playing: bool,
    /// How far up from a pause it is, 0 to 1.
    level: f32,
    /// The end of the playing song was told.
    told: bool,
    /// Done with, for another thread to free.
    done: Vec<Voice>,
}

impl Mixer {
    fn new(tx: UnboundedSender<Cmd>, rate: u32) -> Self {
        let wanted = Wanted::default();
        let sound = Sound {
            speed: 1.0,
            keep_pitch: true,
            semitones: 0,
            pause_fade: false,
            crossfade: None,
            skip_silence: false,
            limit: false,
            eq: None,
            no_clip: true,
            bass: 0,
            reverb: 0,
            room: Default::default(),
            stereo: Default::default(),
        };
        Self {
            tx,
            rate,
            sound,
            effects: Effects::new(&wanted, rate),
            wanted,
            load: 0,
            now: None,
            next: None,
            aside: None,
            leaving: Vec::with_capacity(16),
            entry: None,
            playing: false,
            level: 0.0,
            told: false,
            done: Vec::with_capacity(16),
        }
    }

    fn set(&mut self, sound: Sound) {
        let w = &self.wanted;
        w.speed.set(sound.speed);
        w.speed.set_keep_pitch(sound.keep_pitch);
        w.speed.set_pitch(sound.semitones);
        if (sound.eq, sound.no_clip) != (self.sound.eq, self.sound.no_clip) {
            w.eq.set_over(sound.eq.is_some(), &sound.eq.unwrap_or_default(), sound.no_clip, 0);
        }
        w.bass.set_over(sound.bass, 0, false);
        w.reverb.set_over(sound.reverb, sound.room, 0, false);
        w.stereo.set(sound.stereo);
        w.limit.store(sound.limit, Relaxed);
        self.sound = sound;
    }

    fn frames(&self, seconds: f64) -> u32 {
        (seconds * f64::from(self.rate)).max(1.0) as u32
    }

    /// The playing song makes room for load `load`: at once, or fading into it once that's
    /// heard.
    fn leave(&mut self, load: u64, fade: bool) {
        self.entry = self.sound.crossfade.filter(|_| fade && self.playing);
        (self.load, self.told) = (load, false);
        let quick = self.frames(QUICK_FADE);
        self.done.extend(self.aside.take().map(|(v, _)| v));
        self.leaving.extend(self.now.take());
        if self.entry.is_none() {
            for v in &mut self.leaving {
                v.fade_out(quick, 0, Style::Linear);
            }
        }
        self.clear_if_silent();
    }

    /// Nothing fades out while paused.
    fn clear_if_silent(&mut self) {
        if self.level == 0.0 {
            self.done.append(&mut self.leaving);
        }
    }

    /// The song that was up next plays now, over the end of this one or after it.
    fn advance(&mut self, over: Option<(f64, Style, bool)>) {
        let Some(mut next) = self.next.take() else { return };
        self.done.extend(self.aside.take().map(|(v, _)| v));
        if let Some(mut now) = self.now.take() {
            if let Some((seconds, style, hold)) = over {
                let len = self.frames(seconds.max(QUICK_FADE));
                now.fade_out(len, if hold { len - self.frames(QUICK_FADE).min(len) } else { 0 }, style);
                next.fade = Some(Fade { out_from: None, at: 0, len, hold: 0, style });
                self.leaving.push(now);
            } else {
                self.done.push(now);
            }
        }
        (self.load, self.told, self.entry) = (next.load, false, None);
        self.now = Some(next);
        let _ = self.tx.send(Cmd::Went(self.load));
    }

    /// Once per buffer: the other version takes over where this one is, once it's got there.
    fn turn_over(&mut self) {
        let (Some((voice, offset)), Some(now)) = (&mut self.aside, &mut self.now) else { return };
        if voice.catch_up(now.position(self.rate, self.sound.speed) + *offset, self.rate, self.sound.speed) {
            let len = (QUICK_FADE * f64::from(self.rate)).max(1.0) as u32;
            now.fade_out(len, 0, Style::Linear);
            voice.fade = Some(Fade { out_from: None, at: 0, len, hold: 0, style: Style::Linear });
            self.leaving.extend(self.now.take());
            self.take_aside();
        } else if voice.line.dead() {
            let why = voice.line.queue.lock().unwrap().failed.take().unwrap_or_else(|| "The other version is over by here".into());
            let _ = self.tx.send(Cmd::Failed(voice.load, why));
            self.done.extend(self.aside.take().map(|(v, _)| v));
        }
    }

    fn take_aside(&mut self) {
        let Some((voice, _)) = self.aside.take() else { return };
        (self.load, self.told, self.entry) = (voice.load, false, None);
        self.done.extend(self.now.replace(voice));
        let _ = self.tx.send(Cmd::Went(self.load));
    }

    /// Once per buffer: whether it's time for the next song.
    fn turn(&mut self) {
        let next = self.next.as_ref().is_some_and(|n| n.line.ready());
        if self.next.as_ref().is_some_and(|n| n.line.dead()) {
            self.done.extend(self.next.take());
        }
        let Some(now) = &mut self.now else { return };
        now.dry = false;
        let speed = f64::from(self.sound.speed);
        let (at, length) = (now.position(self.rate, self.sound.speed), now.length());
        if self.sound.skip_silence && !now.over && at * 2.0 > length && f64::from(now.quiet) > SILENT_FOR / speed * f64::from(self.rate) {
            log::info!("skipping the silence at {at:.0} s of {length:.0}");
            now.over = true;
        }
        if now.over {
            if next && !now.failed {
                self.advance(None);
            } else if (self.next.is_none() || now.failed) && !std::mem::replace(&mut self.told, true) {
                let failed = now.line.queue.lock().unwrap().failed.take();
                let _ = self.tx.send(failed.map_or(Cmd::Ended(self.load), |why| Cmd::Failed(self.load, why)));
                // The one before it isn't to play on alone.
                let quick = self.frames(QUICK_FADE);
                self.leaving.iter_mut().filter(|v| !v.fading_out()).for_each(|v| v.fade_out(quick, 0, Style::Linear));
            }
            return;
        }
        let Some((seconds, style)) = self.sound.crossfade.filter(|_| next && length > 0.0) else { return };
        let tail = now.known.tail.get().copied().unwrap_or_default();
        let mut end = length - tail.silence;
        // Nearly all of it is silence.
        if end < 2.0 * seconds {
            end = length;
        }
        let after = self.next.as_ref().map(Voice::length).filter(|l| *l > 0.0).unwrap_or(f64::MAX);
        let seconds = seconds.min(length / speed / 3.0).min(after / speed / 3.0);
        let left = (end - at) / speed;
        if left <= seconds {
            // One fading out by itself isn't faded again on top.
            let hold = tail.fade * 2.0 >= left * speed;
            self.advance(Some((left, style, hold)));
        }
    }

    /// The next stretch of sound, two channels interleaved.
    fn render(&mut self, out: &mut [f32]) {
        self.turn_over();
        self.leaving.iter_mut().for_each(|v| v.dry = false);
        self.turn();
        let step = 1.0 / (self.rate as f32 * if self.sound.pause_fade { PAUSE_FADE } else { INSTANT_FADE });
        let low_pass = 1.0 - (-std::f32::consts::TAU * 160.0 / self.rate as f32).exp();
        let glide = 1.0 - (-200.0 / self.rate as f32).exp();
        for out in out.chunks_exact_mut(2) {
            self.level = if self.playing { (self.level + step).min(1.0) } else { (self.level - step).max(0.0) };
            let mut frame = [0.0; 2];
            if self.level > 0.0 {
                frame = self.mix(glide, low_pass).map(|s| s * self.level);
            }
            self.effects.process(&mut frame);
            out.copy_from_slice(&frame);
        }
        for i in (0..self.leaving.len()).rev() {
            let v = &self.leaving[i];
            if v.over || v.fade.is_some_and(|f| f.at >= f.len) {
                self.done.push(self.leaving.swap_remove(i));
            }
        }
        self.clear_if_silent();
    }

    fn mix(&mut self, glide: f32, low_pass: f32) -> [f32; 2] {
        let mut mixed = [0.0; 2];
        let mut add = |f: [f32; 2]| mixed.iter_mut().zip(f).for_each(|(m, s)| *m += s);
        let mut next = self.now.as_mut().map(|v| v.next(glide, low_pass));
        // Right on, without a gap.
        if matches!(next, Some(Next::Over)) && self.now.as_ref().is_some_and(|v| !v.failed) && self.next.as_ref().is_some_and(|n| n.line.ready()) {
            self.advance(None);
            next = self.now.as_mut().map(|v| v.next(glide, low_pass));
        }
        if let Some(Next::Frame(frame)) = next {
            add(frame);
            // The first of it: those before it can go.
            if let Some((seconds, style)) = self.entry.take() {
                let len = self.frames(seconds);
                self.leaving.iter_mut().filter(|v| !v.fading_out()).for_each(|v| v.fade_out(len, 0, style));
                if let Some(now) = &mut self.now {
                    now.fade = Some(Fade { out_from: None, at: 0, len, hold: 0, style });
                }
            }
        }
        for v in &mut self.leaving {
            if let Next::Frame(frame) = v.next(glide, low_pass) {
                add(frame);
            }
        }
        mixed
    }

    fn snapshot(&self) -> Snapshot {
        let (position, length) = self.now.as_ref().map_or((0.0, 0.0), |v| (v.position(self.rate, self.sound.speed), v.length()));
        let position = if length > 0.0 { position.min(length) } else { position };
        Snapshot { load: self.load, position, length, playing: self.playing && self.now.as_ref().is_some_and(|v| !self.told || !v.over), speed: self.sound.speed }
    }
}

struct Engine {
    mixer: Mixer,
    /// The playing song's other version, opened ahead, by its address.
    other: Option<(String, Known)>,
    http: reqwest::Client,
    runtime: tokio::runtime::Handle,
}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);
static DEVICE: Mutex<Option<cpal::Stream>> = Mutex::new(None);
/// The device stopped by itself.
static BROKEN: AtomicBool = AtomicBool::new(false);
/// Songs fade into each other, so where they end is looked for.
static FADES: AtomicBool = AtomicBool::new(false);

fn with<R>(f: impl FnOnce(&mut Engine) -> R) -> Option<R> {
    ENGINE.lock().unwrap().as_mut().map(f)
}

pub fn init(tx: UnboundedSender<Cmd>, runtime: tokio::runtime::Handle) -> anyhow::Result<()> {
    let http = reqwest::Client::builder().user_agent(crate::yt::UA).connect_timeout(Duration::from_secs(10)).build()?;
    *ENGINE.lock().unwrap() = Some(Engine { mixer: Mixer::new(tx, RATE), other: None, http, runtime });
    Ok(())
}

fn open() -> anyhow::Result<cpal::Stream> {
    let device = cpal::default_host().default_output_device().context("nothing to play sound on")?;
    let config = if cfg!(target_os = "ios") {
        cpal::StreamConfig { channels: 2, sample_rate: RATE, buffer_size: cpal::BufferSize::Default }
    } else {
        device.default_output_config()?.config()
    };
    let (rate, channels) = (config.sample_rate, usize::from(config.channels));
    with(|e| {
        let m = &mut e.mixer;
        if m.rate != rate {
            (m.rate, m.effects) = (rate, Effects::new(&m.wanted, rate));
        }
    });
    let mut stereo = Vec::new();
    let play = move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
        if channels == 2 {
            with(|e| e.mixer.render(out));
            return;
        }
        stereo.resize(out.len() / channels * 2, 0.0);
        with(|e| e.mixer.render(&mut stereo));
        for (out, s) in out.chunks_exact_mut(channels).zip(stereo.chunks_exact(2)) {
            out.fill(0.0);
            match out {
                [one] => *one = (s[0] + s[1]) / 2.0,
                [left, right, ..] => (*left, *right) = (s[0], s[1]),
                [] => {}
            }
        }
    };
    let error = |e: cpal::Error| {
        log::warn!("sound device: {e}");
        if matches!(e.kind(), cpal::ErrorKind::StreamInvalidated | cpal::ErrorKind::DeviceNotAvailable) {
            BROKEN.store(true, Relaxed);
        }
    };
    Ok(device.build_output_stream(config, play, error, None)?)
}

/// Have the device ask for sound, opening it when that's needed.
fn wake() {
    // Without a sound: for tests, and to try the screens on a PC.
    if cfg!(test) || std::env::var_os("YTM_SILENT").is_some() {
        static CLOCK: std::sync::Once = std::sync::Once::new();
        CLOCK.call_once(|| {
            _ = std::thread::spawn(|| {
                let (start, mut played, mut out) = (std::time::Instant::now(), 0.0, vec![0.0; RATE as usize / 25]);
                loop {
                    with(|e| e.mixer.render(&mut out));
                    played += 0.02;
                    std::thread::sleep(Duration::from_secs_f64((played - start.elapsed().as_secs_f64()).max(0.0)));
                }
            });
        });
        return;
    }
    output::activate();
    let mut device = DEVICE.lock().unwrap();
    if BROKEN.swap(false, Relaxed) {
        *device = None;
    }
    let started = match &*device {
        Some(d) => d.play().map_err(anyhow::Error::from),
        None => Err(anyhow::anyhow!("not open")),
    };
    if started.is_err() {
        *device = None;
        match open().and_then(|d| Ok(d.play().map(|()| d)?)) {
            Ok(d) => *device = Some(d),
            Err(e) => log::error!("sound device: {e:#}"),
        }
    }
}

/// `snapshot`, asked for on another thread, may have paused the device between `wake` and the
/// song being there to play.
fn keep_on() {
    if let Some(d) = &*DEVICE.lock().unwrap()
        && let Err(e) = d.play()
    {
        log::warn!("sound device: {e}");
    }
}

impl Engine {
    /// See the function of this name.
    fn turn_to(&mut self, load: u64, source: Source, offset: f64, volume: f32) {
        let Some(now) = &self.mixer.now else { return };
        let from = (now.position(self.mixer.rate, self.mixer.sound.speed) + offset).max(0.0);
        // Turned back from, the one that plays is there at once.
        let was = (now.source.url.clone(), now.known.clone());
        let known = self.other.replace(was).filter(|(url, _)| *url == source.url).map(|(_, known)| known).unwrap_or_default();
        let voice = Voice::new(load, source, known, from, volume);
        self.start(&voice, from, false);
        let m = &mut self.mixer;
        m.done.extend(m.aside.replace((voice, offset)).map(|(v, _)| v));
        // Paused, nothing is heard of it: there's no moment to wait for.
        if !m.playing && m.level == 0.0 {
            m.take_aside();
        }
    }

    /// Have a song worked out on a thread of its own, as `voice` plays it. With `lead`, the
    /// silence it starts with is left out.
    fn start(&self, voice: &Voice, from: f64, lead: bool) {
        let (line, known, source) = (voice.line.clone(), voice.known.clone(), voice.source.clone());
        let (http, runtime, speed, rate) = (self.http.clone(), self.runtime.clone(), self.mixer.wanted.speed.clone(), self.mixer.rate);
        let started = std::thread::Builder::new().name("song".into()).spawn(move || {
            let failed = work_out(&line, &known, &source, &http, &runtime, speed, rate, from, lead).err();
            if let Some(e) = &failed {
                log::warn!("a song: {e:#}");
            }
            let mut queue = line.queue.lock().unwrap();
            (queue.over, queue.failed) = (true, failed.map(|e| e.to_string()));
        });
        if let Err(e) = started {
            log::error!("a song's thread: {e}");
            voice.line.queue.lock().unwrap().over = true;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn work_out(line: &Line, known: &Known, source: &Source, http: &reqwest::Client, runtime: &tokio::runtime::Handle, speed: Arc<Speed>, rate: u32, from: f64, lead: bool) -> anyhow::Result<()> {
    let song = match known.song.get() {
        Some(song) => song.clone(),
        None => {
            let song = runtime.block_on(Song::open(http, source))?;
            known.song.get_or_init(|| song).clone()
        }
    };
    let from = from.clamp(0.0, (song.length - 0.1).max(0.0));
    let Some(mut decoder) = Decoder::new(song.clone(), from, line.gone.clone(), false)? else { return Ok(()) };
    let failed = decoder.failed.clone();
    let from = if lead { stream::skip_silence(&mut decoder, MAX_LEAD) } else { from };
    let mut song_at_speed = Tempo::new(decoder, speed, Duration::from_secs_f64(from), Arc::default(), rate);
    let mut looked = known.tail.get().is_some();
    loop {
        let mut block = line.queue.lock().unwrap().spare.pop().unwrap_or_default();
        let Some(at) = song_at_speed.next_block(&mut block) else { break };
        let most = (READY * f64::from(rate) * 2.0 / block.len().max(1) as f64).ceil() as usize;
        if !line.push(at, block, most.clamp(2, 64)) {
            return Ok(());
        }
        if !looked && at > song.length - LOOK_AT_END && FADES.load(Relaxed) {
            looked = true;
            let (song, tail, gone) = (song.clone(), known.tail.clone(), line.gone.clone());
            std::thread::spawn(move || {
                if let Some(t) = Tail::of(song, gone) {
                    log::info!("the song ends with {:.1} s of silence after fading for {:.1} s", t.silence, t.fade);
                    let _ = tail.set(t);
                }
            });
        }
    }
    failed.lock().unwrap().take().map_or(Ok(()), |why| Err(anyhow::Error::msg(why)))
}

/// Load number `load` is what plays next: the song before it stops, or fades into it with
/// `fade`.
pub fn leave(load: u64, fade: bool) {
    with(|e| e.mixer.leave(load, fade));
}

/// Play load `load` from `at` seconds, this loud.
pub fn load(load: u64, source: &Source, at: f64, volume: f32) {
    wake();
    with(|e| {
        if e.mixer.load != load {
            return;
        }
        // It may have been got ready already.
        let ready = e.mixer.next.take_if(|n| n.source.url == source.url && at == 0.0);
        let mut voice = ready.unwrap_or_else(|| {
            let voice = Voice::new(load, source.clone(), Known::default(), at, volume);
            e.start(&voice, at, e.mixer.entry.is_some());
            voice
        });
        voice.load = load;
        let m = &mut e.mixer;
        m.done.extend(m.now.replace(voice));
        (m.playing, m.told) = (true, false);
    });
    keep_on();
    // `ios/try.sh` looks for this line.
    log::info!("starting song {load}{}", output::place());
}

/// The song to go on with when this one ends, or none.
pub fn queue(next: Option<(u64, &Source, f32)>) {
    with(|e| {
        let old = e.mixer.next.take();
        e.mixer.done.extend(old);
        if let Some((load, source, volume)) = next {
            let voice = Voice::new(load, source.clone(), Known::default(), 0.0, volume);
            e.start(&voice, 0.0, e.mixer.sound.crossfade.is_some());
            e.mixer.next = Some(voice);
        }
    });
}

/// Open the playing song's other version ahead, or let go of it.
pub fn ahead(source: Option<&Source>) {
    with(|e| {
        let Some(source) = source else { return e.other = None };
        if e.other.as_ref().is_some_and(|(url, _)| *url == source.url) {
            return;
        }
        let known = Known::default();
        e.other = Some((source.url.clone(), known.clone()));
        let (http, source) = (e.http.clone(), source.clone());
        e.runtime.spawn(async move {
            // Failing, it's tried again when it's to play.
            match Song::open(&http, &source).await {
                Ok(song) => _ = known.song.set(song),
                Err(e) => log::info!("opening ahead: {e:#}"),
            }
        });
    });
}

/// Go on with another version of the playing song, `offset` seconds further on in it. The
/// one that plays does so until this one is ready.
pub fn turn_to(load: u64, source: &Source, offset: f64, volume: f32) {
    with(|e| e.turn_to(load, source.clone(), offset, volume));
}

/// Don't turn to it after all: whether it hadn't yet.
pub fn stay() -> bool {
    with(|e| e.mixer.aside.take().map(|(v, _)| e.mixer.done.push(v)).is_some()) == Some(true)
}

pub fn resume() {
    wake();
    with(|e| e.mixer.playing = true);
    keep_on();
}

/// Whether it was playing.
pub fn pause() -> bool {
    with(|e| std::mem::take(&mut e.mixer.playing)) == Some(true)
}

pub fn toggle() {
    if !pause() {
        resume();
    }
}

pub fn seek(to: f64) {
    with(|e| {
        let Some(mut old) = e.mixer.now.take() else { return };
        let mut voice = Voice::new(old.load, old.source.clone(), old.known.clone(), to, old.volume);
        e.start(&voice, to, false);
        let m = &mut e.mixer;
        let len = m.frames(SEEK_FADE);
        old.fade_out(len, 0, Style::Linear);
        voice.fade = Some(Fade { out_from: None, at: 0, len, hold: 0, style: Style::Linear });
        m.leaving.push(old);
        m.clear_if_silent();
        (m.now, m.told) = (Some(voice), false);
        // The one to turn to goes there, too.
        if let Some((v, offset)) = m.aside.take() {
            e.other = Some((v.source.url.clone(), v.known.clone()));
            e.turn_to(v.load, v.source.clone(), offset, v.volume);
        }
    });
}

pub fn set(sound: Sound) {
    FADES.store(sound.crossfade.is_some(), Relaxed);
    with(|e| e.mixer.set(sound));
}

/// How loud the playing song and the one after it are: 1 is as they are.
pub fn volume(now: Option<f32>, next: Option<f32>) {
    with(|e| {
        for (voice, volume) in [(&mut e.mixer.now, now), (&mut e.mixer.next, next)] {
            if let (Some(voice), Some(volume)) = (voice, volume) {
                voice.volume = volume;
            }
        }
    });
}

/// What's playing. Asked for often: it also sees to the device.
pub fn snapshot() -> Snapshot {
    let silent = || with(|e| !e.mixer.playing && e.mixer.level == 0.0) == Some(true);
    drop(with(|e| std::mem::replace(&mut e.mixer.done, Vec::with_capacity(16))));
    if silent() {
        // Paused, the phone may put the app to sleep.
        if let Some(d) = &*DEVICE.lock().unwrap()
            // Still: a song may have started meanwhile.
            && silent()
            && let Err(e) = d.pause()
        {
            log::warn!("sound device: {e}");
        }
    } else if BROKEN.load(Relaxed) {
        wake();
    }
    peek()
}

/// What's playing, and nothing else: for the screens.
pub fn peek() -> Snapshot {
    let mut now = with(|e| e.mixer.snapshot()).unwrap_or_default();
    now.position = (now.position - output::latency() * f64::from(now.speed)).max(0.0);
    now
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    const R: usize = 1000;

    /// A song of one level, so long (s), all of it ready.
    fn voice(load: u64, level: f32, seconds: f64) -> Voice {
        let v = Voice::new(load, Source::default(), Known::default(), 0.0, 1.0);
        let mut queue = v.line.queue.lock().unwrap();
        for i in 0..(seconds * 10.0).round() as usize {
            queue.blocks.push_back((i as f64 / 10.0, vec![level; R / 10 * 2]));
        }
        queue.over = true;
        drop(queue);
        v
    }

    fn mixer() -> (Mixer, UnboundedReceiver<Cmd>) {
        let (tx, rx) = unbounded_channel();
        let mut m = Mixer::new(tx, R as u32);
        (m.playing, m.level) = (true, 1.0);
        (m, rx)
    }

    /// The left channel of the next `seconds`.
    fn hear(m: &mut Mixer, seconds: f64) -> Vec<f32> {
        let mut heard = Vec::new();
        for _ in 0..(seconds * 100.0).round() as usize {
            let mut out = [0.0; R / 100 * 2];
            m.render(&mut out);
            heard.extend(out.iter().step_by(2));
        }
        heard
    }

    fn said(rx: &mut UnboundedReceiver<Cmd>) -> Vec<(&'static str, u64)> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|cmd| match cmd {
                Cmd::Went(load) => ("went", load),
                Cmd::Ended(load) => ("ended", load),
                Cmd::Failed(load, _) => ("failed", load),
                _ => ("?", 0),
            })
            .collect()
    }

    /// The limiter looks ahead by this many frames.
    const LATE: usize = 2;

    #[test]
    fn songs_run_into_each_other() {
        let (mut m, mut rx) = mixer();
        (m.load, m.now, m.next) = (1, Some(voice(1, 0.5, 1.0)), Some(voice(2, 0.25, 1.0)));
        let heard = hear(&mut m, 1.5);
        assert!(heard[LATE..R + LATE].iter().all(|s| *s == 0.5) && heard[R + LATE..].iter().all(|s| *s == 0.25), "a gap, or a step elsewhere");
        assert_eq!(said(&mut rx), [("went", 2)]);
        assert!((m.snapshot().position - 0.5).abs() < 0.01 && m.snapshot().load == 2);
        hear(&mut m, 1.0);
        assert_eq!(said(&mut rx), [("ended", 2)], "told once");
        assert!(!m.snapshot().playing);
    }

    #[test]
    fn songs_fade_into_each_other() {
        for style in [Style::Linear, Style::Smooth, Style::BassSwap] {
            let (mut m, mut rx) = mixer();
            (m.load, m.now, m.next) = (1, Some(voice(1, 0.5, 9.0)), Some(voice(2, 0.5, 9.0)));
            m.sound.crossfade = Some((2.0, style));
            // Without its length known, it can't tell when to.
            assert!(hear(&mut m, 5.0)[LATE..].iter().all(|s| *s == 0.5));
            m.advance(Some((2.0, style, false)));
            let heard = hear(&mut m, 3.0);
            assert!(heard.iter().all(|s| (s - 0.5).abs() < 0.03), "{style:?}: as loud all through");
            assert!(m.leaving.is_empty() && m.done.len() == 1 && m.now.as_ref().unwrap().fade.is_none());
            assert_eq!(said(&mut rx), [("went", 2)]);
        }
    }

    #[test]
    fn a_skip_fades_once_the_next_song_is_heard() {
        let (mut m, _rx) = mixer();
        (m.load, m.now) = (1, Some(voice(1, 0.5, 9.0)));
        m.sound.crossfade = Some((1.0, Style::Linear));
        m.leave(2, true);
        assert!(m.snapshot().load == 2 && m.snapshot().position == 0.0);
        assert!(hear(&mut m, 0.5)[LATE..].iter().all(|s| *s == 0.5), "plays on meanwhile");
        m.now = Some(voice(2, 0.0, 9.0));
        let heard = hear(&mut m, 1.1);
        assert!((heard[R / 2] - 0.25).abs() < 0.01 && heard[R + LATE + 1] == 0.0 && m.leaving.is_empty());
        // Without, it goes at once.
        m.now = Some(voice(2, 0.5, 9.0));
        m.leave(3, false);
        assert_eq!(hear(&mut m, 0.1)[60], 0.0);
    }

    /// A song turns to its video: heard without a break, at the same moment of it.
    #[test]
    fn a_song_turns_to_its_other_version() {
        let (mut m, mut rx) = mixer();
        (m.load, m.now) = (1, Some(voice(1, 0.5, 9.0)));
        hear(&mut m, 2.0);
        let video = voice(2, 0.5, 9.0);
        let line = video.line.clone();
        let Queue { blocks: ready, .. } = std::mem::take(&mut *line.queue.lock().unwrap());
        m.aside = Some((video, 3.0));
        assert!(hear(&mut m, 0.5).iter().all(|s| *s == 0.5), "plays on until it's ready");
        assert!(said(&mut rx).is_empty() && m.snapshot().load == 1);
        line.queue.lock().unwrap().blocks = ready;
        assert!(hear(&mut m, 0.5).iter().all(|s| (s - 0.5).abs() < 0.03), "a break");
        assert_eq!(said(&mut rx), [("went", 2)]);
        assert!((m.snapshot().position - 6.0).abs() < 0.02 && m.leaving.is_empty(), "{:?}", m.snapshot());
        // One that can't be played leaves the song be.
        let broken = voice(3, 0.0, 0.0);
        broken.line.queue.lock().unwrap().failed = Some("no".into());
        m.aside = Some((broken, 0.0));
        assert!(hear(&mut m, 0.5).iter().all(|s| *s == 0.5));
        assert!(said(&mut rx) == [("failed", 3)] && m.snapshot().load == 2 && m.aside.is_none());
    }

    #[test]
    fn pausing_keeps_the_place() {
        let (mut m, _rx) = mixer();
        m.sound.pause_fade = true;
        m.now = Some(voice(1, 0.5, 9.0));
        hear(&mut m, 1.0);
        m.playing = false;
        let down = hear(&mut m, 0.5);
        assert!((down[100] - 0.25).abs() < 0.01 && down[210] == 0.0);
        assert!((m.snapshot().position - 1.2).abs() < 0.01 && !m.snapshot().playing);
        // One left while paused doesn't sound when playing goes on.
        m.leave(2, false);
        assert!(m.leaving.is_empty());
        m.playing = true;
        assert!(hear(&mut m, 0.3).iter().all(|s| *s == 0.0));
    }

    #[test]
    fn a_songs_volume_and_a_failure() {
        let (mut m, mut rx) = mixer();
        let mut v = voice(7, 0.5, 1.0);
        (v.volume, v.gain) = (0.5, 0.5);
        v.line.queue.lock().unwrap().failed = Some("no".into());
        (m.load, m.now) = (7, Some(v));
        // The one after it couldn't be opened either.
        m.next = Some(voice(8, 0.0, 0.0));
        assert!(hear(&mut m, 0.9)[LATE..].iter().all(|s| *s == 0.25));
        assert!(m.next.is_none());
        hear(&mut m, 0.5);
        assert_eq!(said(&mut rx), [("failed", 7)]);
    }

    #[test]
    fn a_silent_ending_is_skipped() {
        let (mut m, mut rx) = mixer();
        let v = voice(1, 0.5, 1.0);
        v.line.queue.lock().unwrap().blocks.extend((10..100).map(|i| (f64::from(i) / 10.0, vec![0.0; R / 10 * 2])));
        (m.load, m.now, m.sound.skip_silence) = (1, Some(v), true);
        hear(&mut m, 3.9);
        assert!(said(&mut rx).is_empty());
        hear(&mut m, 0.2);
        assert_eq!(said(&mut rx), [("ended", 1)]);
    }

    /// Plays Apple's test audio, as `ios/try.sh` does: a playlist, sought in, then on into
    /// one file.
    #[test]
    #[ignore = "needs the internet"]
    fn plays_a_stream() {
        let (tx, mut rx) = unbounded_channel();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        init(tx, runtime.handle().clone()).unwrap();
        let audio = "https://devstreaming-cdn.apple.com/videos/streaming/examples/bipbop_4x3/gear0";
        let list = Source { url: format!("{audio}/prog_index.m3u8"), ..Default::default() };
        let one = Source { url: format!("{audio}/fileSequence0.aac"), length: Some(6.0), ..Default::default() };
        let wait = |what: &str, until: &dyn Fn(Snapshot) -> bool| {
            let start = std::time::Instant::now();
            while !until(snapshot()) {
                assert!(start.elapsed() < Duration::from_secs(20), "{what}: {:?}", snapshot());
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        leave(1, false);
        load(1, &list, 0.0, 1.0);
        wait("plays", &|s| s.position > 1.0 && s.playing);
        let length = snapshot().length;
        assert!(length > 100.0, "{length}");
        seek(length - 3.0);
        queue(Some((2, &one, 1.0)));
        wait("goes on", &|s| s.load == 2 && s.position > 1.0 && s.length == 6.0);
        wait("ends", &|s| !s.playing);
        assert_eq!(said(&mut rx), [("went", 2), ("ended", 2)]);
    }

    /// Two of YouTube's songs, the end of one faded into the start of the other.
    #[test]
    #[ignore = "needs the internet"]
    fn fades_real_songs() {
        let (tx, mut rx) = unbounded_channel();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        init(tx, runtime.handle().clone()).unwrap();
        let api = crate::yt::Api::new(crate::settings::Settings::load()).unwrap();
        let [one, two] = ["daft punk one more time", "daft punk aerodynamic"].map(|name| {
            runtime.block_on(async {
                let id = api.search(name).await.unwrap().songs[0].id.clone();
                api.stream(&id, None, |_| ()).await.unwrap()
            })
        });
        let mut sound = with(|e| e.mixer.sound.clone()).unwrap();
        (sound.crossfade, sound.bass, sound.reverb, sound.eq) = (Some((4.0, Style::BassSwap)), 50, 30, Some(eq::PRESETS[1].1));
        set(sound);
        let wait = |what: &str, seconds: u64, until: &dyn Fn(Snapshot) -> bool| {
            let start = std::time::Instant::now();
            while !until(snapshot()) {
                assert!(start.elapsed() < Duration::from_secs(seconds), "{what}: {:?}", snapshot());
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        leave(1, false);
        load(1, &one, 0.0, 1.0);
        wait("plays", 20, &|s| s.position > 1.0 && s.playing);
        let length = snapshot().length;
        assert!(length > 200.0, "{length}");
        queue(Some((2, &two, 1.0)));
        seek(length - 20.0);
        wait("sought", 20, &|s| s.position > length - 19.0);
        wait("fades", 30, &|s| s.load == 2);
        assert!(with(|e| e.mixer.leaving.iter().any(Voice::fading_out)).unwrap(), "one over the other");
        wait("goes on", 20, &|s| s.position > 5.0);
        assert!(with(|e| e.mixer.leaving.is_empty()).unwrap());
        assert_eq!(said(&mut rx), [("went", 2)]);
    }
}
