//! A song's words, and when each line and word is sung, from every source that lets an app
//! ask: LRCLIB (word by word for many songs), Unison, YouTube Music's own Lyrics tab, NetEase
//! Cloud Music when switched on, and the original's LRCLIB lyrics retimed for a speed edit.
//!
//! Adapted from ytm-rs (`lyrics.rs`), GPL-3.0. Its Better Lyrics stream is left out: that
//! answers only Aeri's own builds, by a private key.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use crate::settings::{self, FIRST, LRCLIB, Settings, UNISON, YOUTUBE};

const UNISON_API: &str = "https://unison.betterlyrics.org/lyrics";
const LRCLIB_SEARCH: &str = "https://lrclib.net/api/search";
const NETEASE: &str = "https://music.163.com";
/// LRCLIB asks apps to say who they are.
pub const USER_AGENT: &str = concat!("YTM Mobile/", env!("CARGO_PKG_VERSION"));

/// One source of lyrics, the finest timed first: the first a song has is shown.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Provider {
    UnisonRich,
    UnisonWord,
    LrclibWord,
    NeteaseWord,
    UnisonSynced,
    LrclibSynced,
    NeteaseSynced,
    OriginalRetimed,
    YoutubeSynced,
    UnisonPlain,
    LrclibPlain,
    NeteasePlain,
    YoutubePlain,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Provider::UnisonRich | Provider::UnisonWord | Provider::UnisonSynced | Provider::UnisonPlain => "Unison",
            Provider::LrclibWord | Provider::LrclibSynced | Provider::LrclibPlain => "LRCLIB",
            Provider::NeteaseWord | Provider::NeteaseSynced | Provider::NeteasePlain => "NetEase",
            Provider::OriginalRetimed => "LRCLIB, retimed",
            Provider::YoutubeSynced | Provider::YoutubePlain => "YouTube Music",
        }
    }
}

/// How a set of lines is timed, decided from the lines themselves (`deriveSyncType`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Sync {
    None,
    Line,
    Word,
}

/// A timed piece of a line: a syllable, a word or several words.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub start: i32,
    pub dur: i32,
    pub text: String,
    /// Background vocals, shown on their own row under the line.
    pub bg: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub start: i32,
    pub dur: i32,
    pub text: String,
    /// Empty for line-synced and plain lyrics.
    pub parts: Vec<Part>,
    /// Singer: `v1`, `v2`, … or `v1000` for everyone.
    pub agent: Option<String>,
    /// A gap of more than five seconds nobody sings over.
    pub instrumental: bool,
    /// Translations shipped with the lyrics, by language.
    pub translations: Vec<(String, String)>,
    /// Romanization shipped with the lyrics, and its timing when it has some.
    pub romanization: Option<String>,
    pub timed_roman: Vec<Part>,
}

impl Line {
    pub fn end(&self) -> i32 {
        self.start + self.dur
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lyrics {
    pub lines: Vec<Line>,
    pub sync: Sync,
    pub provider: Provider,
    /// Language the source says the lyrics are in.
    pub language: Option<String>,
    pub songwriters: Vec<String>,
    /// Unison's credit: its song page and who submitted the lyrics.
    pub unison: Option<UnisonCredit>,
}

/// Unison asks every app to credit it and the lyrics' submitter, both linked.
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct UnisonCredit {
    pub video_id: String,
    /// `submitter.displayName` and `submitter.keyId`.
    pub submitter: Option<(String, String)>,
}

impl UnisonCredit {
    pub fn song_url(&self) -> String {
        format!("https://unison.betterlyrics.org/song/{}", self.video_id)
    }

    pub fn submitter_url(key_id: &str) -> String {
        format!("https://unison.betterlyrics.org/curator/{key_id}")
    }
}

impl Lyrics {
    fn new(provider: Provider, lines: Vec<Line>, language: Option<String>, songwriters: Vec<String>) -> Option<Self> {
        if lines.is_empty() {
            return None;
        }
        let sync = derive_sync(&lines);
        Some(Self { lines, sync, provider, language, songwriters, unison: None })
    }
}

/// `deriveSyncType`: richsync if any sung line has a part with a duration.
fn derive_sync(lines: &[Line]) -> Sync {
    if lines.iter().any(|l| !l.instrumental && l.parts.iter().any(|p| p.dur != 0)) {
        Sync::Word
    } else if lines.iter().all(|l| l.start == 0) {
        Sync::None
    } else {
        Sync::Line
    }
}

/// Lyrics worth showing: some line is sung (the extension's `hideInstrumentalOnly`).
pub fn usable(l: &Lyrics) -> bool {
    l.lines.iter().any(|x| !x.instrumental && !x.text.trim().is_empty())
}

/// A song to find the lyrics of.
pub struct Query<'a> {
    pub video_id: &'a str,
    pub title: &'a str,
    pub artists: &'a str,
    /// In seconds; it tells the song from other versions.
    pub length: f64,
}

impl Query<'_> {
    fn ms(&self) -> i32 {
        (self.length * 1000.0) as i32
    }
}

/// Every source's lyrics for a song, `youtube`'s among them, the best first; and whether they
/// all answered.
pub async fn fetch(http: &reqwest::Client, q: &Query<'_>, settings: &Settings, youtube: impl Future<Output = anyhow::Result<Vec<Lyrics>>>) -> (Vec<Lyrics>, bool) {
    async fn asked(on: bool, lyrics: impl Future<Output = anyhow::Result<Vec<Lyrics>>>) -> anyhow::Result<Vec<Lyrics>> {
        if on { lyrics.await } else { Ok(vec![]) }
    }
    let (youtube, lrclib, unison, netease) = tokio::join!(
        asked(settings.on(YOUTUBE), youtube),
        asked(settings.on(LRCLIB), fetch_lrclib(http, q)),
        asked(settings.on(UNISON), fetch_unison(http, q)),
        asked(settings.on(settings::NETEASE), fetch_netease(http, q)),
    );
    let (mut sources, mut all) = (Vec::new(), true);
    let mut add = |name, found: anyhow::Result<Vec<Lyrics>>| match found {
        Ok(found) => sources.extend(found.into_iter().filter(usable)),
        Err(e) => {
            log::warn!("lyrics from {name}: {e:#}");
            all = false;
        }
    };
    add("YouTube Music", youtube);
    add("LRCLIB", lrclib);
    add("Unison", unison);
    add("NetEase", netease);
    if let Some((title, edit)) = original_lookup(q, &sources).filter(|_| settings.on(LRCLIB)) {
        let artist = main_artist(q.artists);
        match search_lrclib(http, &title, artist).await {
            Ok(hits) => sources.extend(from_lrclib_original(&hits, &title, artist, edit, q.length)),
            Err(e) => log::warn!("the original's lyrics: {e:#}"),
        }
    }
    let first = [None, Some("Unison"), Some("LRCLIB"), Some("YouTube Music")][settings.get(FIRST)];
    sources.sort_by_key(|l| (first.is_some_and(|name| !l.provider.name().starts_with(name)), l.provider));
    (sources, all)
}

async fn fetch_lrclib(http: &reqwest::Client, q: &Query<'_>) -> anyhow::Result<Vec<Lyrics>> {
    Ok(from_lrclib(&search_lrclib(http, bare(q.title), main_artist(q.artists)).await?, q.ms()))
}

async fn search_lrclib(http: &reqwest::Client, title: &str, artist: &str) -> anyhow::Result<Vec<Value>> {
    let request = http.get(LRCLIB_SEARCH).query(&[("track_name", title), ("artist_name", artist)]).header("User-Agent", USER_AGENT).timeout(Duration::from_secs(10));
    Ok(request.send().await?.error_for_status()?.json().await?)
}

async fn fetch_unison(http: &reqwest::Client, q: &Query<'_>) -> anyhow::Result<Vec<Lyrics>> {
    let length = q.length.round().to_string();
    let request = http.get(UNISON_API).query(&[("v", q.video_id), ("song", q.title), ("artist", q.artists), ("duration", &length)]);
    let answer = request.header("User-Agent", USER_AGENT).timeout(Duration::from_secs(10)).send().await?;
    if answer.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(vec![]);
    }
    let v: Value = answer.error_for_status()?.json().await?;
    Ok(from_unison(&v["data"], q.video_id, q.ms()))
}

/// "Song (feat. B) [Live]" is searched for as "Song": its length tells the versions apart.
fn bare(title: &str) -> &str {
    [" (", " ["].iter().filter_map(|e| title.find(e)).min().map_or(title, |i| &title[..i]).trim()
}

/// "A" of "A, B & C".
fn main_artist(artists: &str) -> &str {
    [", ", " & ", " • "].iter().filter_map(|e| artists.find(e)).min().map_or(artists, |i| &artists[..i]).trim()
}

/// The title without its guests: "Song [Live]" for "Song (feat. B) [Live]".
fn without_guests(title: &str) -> String {
    let open = title.char_indices().find(|(i, c)| matches!(c, '(' | '[') && ["feat", "ft.", "ft ", "with "].iter().any(|g| title[i + 1..].get(..g.len()).is_some_and(|s| s.eq_ignore_ascii_case(g))));
    let cut = open.and_then(|(i, c)| Some((i, i + title[i..].find(if c == '(' { ')' } else { ']' })? + 1)));
    cut.map_or(title.to_owned(), |(from, to)| format!("{} {}", title[..from].trim(), title[to..].trim()).trim().to_owned())
}

/// NetEase Cloud Music: the recording `netease_matches` picks, then its lyrics in every
/// timing it has, with its translation and romanization.
async fn fetch_netease(http: &reqwest::Client, q: &Query<'_>) -> anyhow::Result<Vec<Lyrics>> {
    let (title, artist) = (without_guests(q.title), main_artist(q.artists));
    if artist.is_empty() {
        return Ok(vec![]);
    }
    let duration = q.ms().max(0) as u32;
    // Searched by the title before its translation: "孤勇者 - Warrior of the Darkness"
    // finds nothing.
    let query = format!("{} {}", title_before_translation(&title).unwrap_or_else(|| title.clone()), artist);
    let get = |path: &str| http.get(format!("{NETEASE}{path}")).header(reqwest::header::REFERER, NETEASE)
        .header(reqwest::header::USER_AGENT, "Mozilla/5.0").timeout(Duration::from_secs(4));
    // `cloudsearch` lists artists' and songs' other names too ("Jay Chou" for 周杰伦).
    let found: Value = get("/api/cloudsearch/pc").query(&[("s", query.as_str()), ("type", "1"), ("limit", "10")])
        .send().await?.error_for_status()?.json().await?;
    let lyrics = |id: u64| async move {
        let lyrics: Value = get("/api/song/lyric/v1").query(&[("id", id.to_string().as_str()), ("lv", "-1"), ("tv", "-1"), ("rv", "-1"), ("yv", "-1")])
            .send().await?.error_for_status()?.json().await?;
        anyhow::Ok(netease_lyrics(&lyrics, q.ms()))
    };
    let mut ids = netease_matches(&found["result"]["songs"], &title, artist, duration).into_iter();
    let Some(id) = ids.next() else { return Ok(vec![]) };
    let mut first = lyrics(id).await?;
    let word = |l: &Lyrics| l.provider == Provider::NeteaseWord;
    // A single can have its lyrics line by line where the album has each word timed
    // ("Lemon"): up to two more releases are asked for those, both at once. Only their
    // word timing is taken, so this release's lines and translation stay.
    if !first.iter().any(word) {
        let (a, b) = (ids.next(), ids.next());
        let ask = |id: Option<u64>| async move { if let Some(id) = id { Some(lyrics(id).await) } else { None } };
        let (a, b) = tokio::join!(ask(a), ask(b));
        for other in [a, b].into_iter().flatten() {
            match other {
                Ok(other) if other.iter().any(word) => {
                    first.extend(other.into_iter().filter(word));
                    break;
                }
                Ok(_) => {}
                Err(e) => log::info!("NetEase: another release's lyrics: {e:#}"),
            }
        }
    }
    Ok(first)
}

/// A name for comparing: letters and digits only, in one width and case, with "Slowed
/// Down" and "Speed Up" spelt as the shorter forms other releases use.
fn netease_norm(name: &str) -> String {
    let n: String = name.nfkc().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    n.replace("sloweddown", "slowed").replace("speedup", "spedup")
}

/// A NetEase song's or artist's name and its other names, for comparing.
fn netease_names(v: &Value) -> Vec<String> {
    let other = ["alia", "alias", "tns", "transNames"].into_iter().filter_map(|k| v[k].as_array()).flatten().filter_map(Value::as_str);
    v["name"].as_str().into_iter().chain(other).map(netease_norm).filter(|n| !n.is_empty()).collect()
}

/// Latin letters, accented ones too.
fn latin(s: &str) -> bool {
    s.chars().filter(|c| c.is_alphabetic()).all(|c| c.is_ascii() || matches!(c, '\u{C0}'..='\u{24F}' | '\u{1E00}'..='\u{1EFF}'))
}

/// The title before its translation: "晴天" for "晴天 (Sunny Day)", "孤勇者" for "孤勇者 -
/// Warrior of the Darkness", and for "孤勇者 (《英雄聯盟》主題曲) - Warrior of the Darkness"
/// too, one at a time from the end. Only a title in another script has one, and a bracket
/// or dash naming a version ("(Live)", "- Slowed") or a guest ("(feat. Someone)") isn't a
/// translation. After a dash it's Latin letters alone, as "A - B" can be all of a title.
/// What's left is as YouTube wrote it, full-width letters and all.
fn title_before_translation(title: &str) -> Option<String> {
    const VERSION_WORDS: &[&str] =
        &["live", "remix", "mix", "edit", "slowed", "sped", "speed", "nightcore", "daycore", "reverb", "acoustic", "instrumental", "inst", "version", "ver", "cover", "demo", "karaoke", "remaster", "remastered", "piano", "tv", "short", "vocal", "from"];
    const GUEST_WORDS: &[&str] = &["feat", "ft", "featuring", "with", "w", "prod"];
    const OPEN: [char; 5] = ['(', '[', '（', '［', '【'];
    const CLOSE: [char; 5] = [')', ']', '）', '］', '】'];
    // In one width, so "（Ｌｉｖｅ）" reads as "(Live)".
    let fold = |s: &str| s.nfkc().collect::<String>();
    let t = title.trim_end();
    let (base, extra) = match t.rfind(OPEN) {
        Some(open) if t.ends_with(CLOSE) => t.split_at(open),
        _ => [" - ", " – ", " — ", " － "].into_iter().find_map(|dash| t.rsplit_once(dash)).filter(|(_, extra)| extra.chars().any(char::is_alphabetic) && latin(&fold(extra)))?,
    };
    // A bracket inside another ("曲 (Foo (Bar))") isn't cut in two.
    if extra.matches(CLOSE).count() > 1 || base.matches(OPEN).count() != base.matches(CLOSE).count() {
        return None;
    }
    let extra = fold(extra).to_lowercase();
    let mut words = extra.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    let guest = words.clone().next().is_some_and(|w| GUEST_WORDS.contains(&w));
    let version = words.any(|w| VERSION_WORDS.contains(&w)) || ["版", "现场", "現場", "伴奏", "翻唱"].iter().any(|w| extra.contains(w));
    let base = (!guest && !version && base.chars().any(char::is_alphabetic) && !latin(&fold(base))).then(|| base.trim_end().to_owned())?;
    Some(title_before_translation(&base).unwrap_or(base))
}

/// The NetEase recordings that are this song, best first: the same title (or the title
/// before its translation, or one of the hit's other names), an artist going by the
/// artist's name, and a length within 4 s. Slowed and sped-up releases say so in their
/// titles, so they only match their own entry. When YouTube writes the artist in another
/// script ("Kenshi Yonezu" for 米津玄師), the title has to match, the length be within a
/// second, and every such hit be by the same artist. A hit with the whole title beats one
/// with the title before its translation. After the best come its other releases: the same
/// name by the same artists, within a second of its length, whether or not NetEase gives
/// them the artist's other name ("Lemon" on the album isn't by "Kenshi Yonezu").
fn netease_matches(hits: &Value, title: &str, artist: &str, duration: u32) -> Vec<u64> {
    struct Hit<'a> {
        shortened: bool,
        // Only another name of it ("Lemon (Live)", also known as "Lemon") is the title.
        aliased: bool,
        delta: u64,
        id: u64,
        length: u64,
        name: String,
        first: &'a str,
        credits: Vec<String>,
    }
    let titles: Vec<String> = std::iter::once(title.to_owned()).chain(title_before_translation(title)).map(|t| netease_norm(&t)).filter(|t| !t.is_empty()).collect();
    let (artist_latin, artist) = (latin(artist), netease_norm(artist));
    if titles.is_empty() || artist.is_empty() {
        return vec![];
    }
    // Every hit with the title, and which of them are by the artist's name or by length.
    let mut all = Vec::new();
    let mut named = Vec::new();
    let mut by_length = Vec::new();
    for song in hits.as_array().into_iter().flatten() {
        let (Some(id), Some(length)) = (song["id"].as_u64(), song["dt"].as_u64().or_else(|| song["duration"].as_u64())) else { continue };
        let delta = length.abs_diff(u64::from(duration));
        let artists = song["ar"].as_array().or_else(|| song["artists"].as_array()).map(Vec::as_slice).unwrap_or_default();
        let names = netease_names(song);
        if delta > 4000 || !names.iter().any(|n| titles.contains(n)) {
            continue;
        }
        let first = artists.first().and_then(|a| a["name"].as_str()).unwrap_or_default();
        let mut credits: Vec<String> = artists.iter().map(|a| netease_norm(a["name"].as_str().unwrap_or_default())).collect();
        credits.sort();
        let shortened = !names.contains(&titles[0]);
        let name = netease_norm(song["name"].as_str().unwrap_or_default());
        let hit = Hit { shortened, aliased: !titles.contains(&name), delta, id, length, name, first, credits };
        if artists.iter().any(|a| netease_names(a).contains(&artist)) {
            named.push(all.len());
        } else if !first.is_empty() && delta <= 1000 && latin(first) != artist_latin {
            by_length.push(all.len());
        }
        all.push(hit);
    }
    // By length alone, only when every such hit is by one artist.
    let picks = if !named.is_empty() || by_length.windows(2).any(|w| all[w[0]].first != all[w[1]].first) { named } else { by_length };
    let Some(best) = picks.iter().map(|&i| &all[i]).min_by_key(|h| (h.shortened, h.aliased, h.delta, h.id)) else { return vec![] };
    let mut same: Vec<&Hit> = all.iter().filter(|h| h.name == best.name && h.credits == best.credits && h.length.abs_diff(best.length) <= 1000).collect();
    same.sort_by_key(|h| (h.id != best.id, h.delta, h.id));
    same.iter().map(|h| h.id).collect()
}

/// Lines of NetEase's own that aren't lyrics: who holds the rights, and "pure music,
/// enjoy" on instrumentals.
fn netease_notice(t: &str) -> bool {
    t.contains("纯音乐，请欣赏") || split_label(t.trim()).is_some_and(|(label, _)| label.contains("版权"))
}

/// The writers on NetEase's credit lines, which come as JSON (`{"t":0,"c":[{"tx":"作词: "},{"tx":"米津玄師"}]}`)
/// ahead of the timed lines.
fn netease_songwriters(text: &str) -> Vec<String> {
    let credits = text.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).map(|v| {
        v["c"].as_array().into_iter().flatten().filter_map(|c| c["tx"].as_str()).collect::<String>()
    });
    dedup(credits.flat_map(|c| writers_on(&c)).chain(lrc_songwriters(text)).collect())
}

/// A `yrc` time in ms, if a song could have it (up to a day).
fn yrc_ms(s: &str) -> Option<i32> {
    s.trim().parse().ok().filter(|ms| (0..=86_400_000).contains(ms))
}

/// `(start,dur,0)`: a `yrc` word's timing in ms, and what follows it.
fn yrc_stamp(s: &str) -> Option<(i32, i32, &str)> {
    let (inner, after) = s.strip_prefix('(')?.split_once(')')?;
    let mut n = inner.split(',');
    let (Some(start), Some(dur), Some(flag), None) = (n.next().and_then(yrc_ms), n.next().and_then(yrc_ms), n.next(), n.next()) else { return None };
    flag.trim().parse::<i32>().ok()?;
    Some((start, dur, after))
}

/// NetEase's word-timed `yrc`: `[start,dur](start,dur,0)word(start,dur,0)word…` a line, in ms.
fn parse_yrc(text: &str, song_ms: i32) -> Vec<Line> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let Some((head, mut rest)) = raw.trim().strip_prefix('[').and_then(|r| r.split_once(']')) else { continue };
        let Some((Some(start), Some(dur))) = head.split_once(',').map(|(s, d)| (yrc_ms(s), yrc_ms(d))) else { continue };
        let mut parts: Vec<Part> = Vec::new();
        while let Some(c) = rest.chars().next() {
            if let Some((start, dur, after)) = yrc_stamp(rest) {
                parts.push(Part { start, dur, text: String::new(), bg: false });
                rest = after;
            } else {
                if let Some(p) = parts.last_mut() {
                    p.text.push(c);
                }
                rest = &rest[c.len_utf8()..];
            }
        }
        let text = parts.iter().map(|p| p.text.as_str()).collect::<String>().trim().to_owned();
        if text.is_empty() || is_credit_line(&text) || netease_notice(&text) {
            continue;
        }
        lines.push(Line { start, dur, text, parts, ..Default::default() });
    }
    insert_instrumentals(lines, song_ms)
}

/// A line with words to sing.
fn sung(l: &Line) -> bool {
    !l.instrumental && !l.text.trim().is_empty()
}

/// Puts each line of a translation (or with `roman`, a romanization) on the sung line
/// starting nearest it, within 80 ms. A line takes one, and the nearest line gets it.
fn attach_extras(lines: &mut [Line], extras: &[Line], roman: bool) {
    for e in extras {
        let near = lines.iter().enumerate().filter(|(_, l)| sung(l) && l.start.abs_diff(e.start) <= 80).min_by_key(|(_, l)| l.start.abs_diff(e.start));
        let Some(i) = near.map(|(i, _)| i) else { continue };
        let line = &mut lines[i];
        if line.text == e.text {
            continue;
        }
        if roman {
            line.romanization.get_or_insert_with(|| e.text.clone());
        } else if line.translations.is_empty() {
            line.translations.push(("zh-Hans".to_owned(), e.text.clone()));
        }
    }
}

/// NetEase's lyrics in every timing it has: word-timed (`yrc`), by line (`lrc`), or as
/// plain text when its `lrc` has no times. Its translation (`tlyric`, into Chinese) and
/// romanization (`romalrc`) are LRC tracks of their own, stamped like `lrc`'s lines;
/// `ytlrc` and `yromalrc` are the same, stamped like `yrc`'s.
fn netease_lyrics(value: &Value, song_ms: i32) -> Vec<Lyrics> {
    let text = |k: &str| value[k]["lyric"].as_str().unwrap_or_default();
    // The credit lines are JSON; the rest is LRC.
    let lrc_only = |t: &str| t.lines().filter(|l| !l.trim_start().starts_with('{')).collect::<Vec<_>>().join("\n");
    let extra = |k: &str| parse_lrc(&lrc_only(text(k)), song_ms).into_iter().filter(|l| !l.text.trim().is_empty()).collect::<Vec<_>>();
    let writers = netease_songwriters(&format!("{}\n{}", text("lrc"), text("yrc")));
    let mut lines = parse_lrc(&lrc_only(text("lrc")), song_ms);
    lines.retain(|l| !netease_notice(&l.text));
    attach_extras(&mut lines, &extra("tlyric"), false);
    attach_extras(&mut lines, &extra("romalrc"), true);
    let mut out = Vec::new();
    let mut words = parse_yrc(text("yrc"), song_ms);
    attach_extras(&mut words, &extra("ytlrc"), false);
    attach_extras(&mut words, &extra("yromalrc"), true);
    // Without those, a `yrc` line takes the extras of `lrc`'s line with the same words: in
    // order when both have the same lines, else the nearest within a second, as `yrc` is
    // timed a little differently.
    let same = |a: &Line, b: &Line| netease_norm(&a.text) == netease_norm(&b.text);
    let by_line: Vec<&Line> = lines.iter().filter(|l| sung(l)).collect();
    let word_lines: Vec<&mut Line> = words.iter_mut().filter(|l| sung(l)).collect();
    let in_order = by_line.len() == word_lines.len() && by_line.iter().zip(&word_lines).all(|(a, b)| same(a, b));
    for (i, line) in word_lines.into_iter().enumerate() {
        let near = || by_line.iter().copied().filter(|l| same(l, line) && l.start.abs_diff(line.start) <= 1000).min_by_key(|l| l.start.abs_diff(line.start));
        let Some(from) = (if in_order { Some(by_line[i]) } else { near() }) else { continue };
        if line.translations.is_empty() {
            line.translations = from.translations.clone();
        }
        if line.romanization.is_none() {
            line.romanization = from.romanization.clone();
        }
    }
    out.extend(Lyrics::new(Provider::NeteaseWord, words, None, writers.clone()));
    // An untimed `lrc` comes as bare lines, or every line at one time.
    let starts: Vec<i32> = lines.iter().filter(|l| sung(l)).map(|l| l.start).collect();
    if starts.windows(2).any(|w| w[0] != w[1]) || (starts.len() == 1 && starts[0] > 0) {
        out.extend(Lyrics::new(Provider::NeteaseSynced, lines, None, writers));
    } else {
        let plain = if lines.is_empty() { parse_plain(&lrc_only(text("lrc"))) } else { lines.into_iter().map(|l| Line { text: l.text, ..Default::default() }).collect() };
        let meta = |t: &str| t.starts_with('[') && t.ends_with(']');
        let plain: Vec<Line> = plain.into_iter().filter(|l| !meta(l.text.trim()) && !netease_notice(&l.text) && !is_credit_line(&l.text)).collect();
        out.extend(Lyrics::new(Provider::NeteasePlain, plain, None, writers).filter(usable));
    }
    out
}

/// The best of LRCLib's search hits for a song `dur_ms` long.
fn from_lrclib(hits: &[Value], dur_ms: i32) -> Vec<Lyrics> {
    let off = |h: &Value| h["duration"].as_f64().map_or(i32::MAX, |d| ((d * 1000.0) as i32 - dur_ms).abs());
    let text = |h: &Value, k: &str| h[k].as_str().filter(|t| !t.trim().is_empty()).map(str::to_owned);
    let Some(best) = hits
        .iter()
        .filter(|h| h["instrumental"] != true && off(h) <= 3000)
        .min_by_key(|h| (text(h, "syncedLyrics").is_none(), off(h)))
    else {
        return vec![];
    };
    let mut out = Vec::new();
    let words = |h: &Value| parse_lyricsfile(h["lyricsfile"].as_str().filter(|_| h["hasWordSync"] == true)?, dur_ms);
    let near = hits.iter().filter(|h| h["instrumental"] != true && off(h) <= 3000);
    if let Some((_, lines)) = near.filter_map(|h| Some((off(h), words(h)?))).min_by_key(|(off, _)| *off) {
        out.extend(Lyrics::new(Provider::LrclibWord, lines, None, vec![]).filter(|l| l.sync == Sync::Word));
    }
    if let Some(t) = text(best, "syncedLyrics") {
        out.extend(Lyrics::new(Provider::LrclibSynced, parse_lrc(&t, dur_ms), None, lrc_songwriters(&t)));
    }
    if let Some(t) = text(best, "plainLyrics") {
        out.extend(Lyrics::new(Provider::LrclibPlain, parse_plain(&t), None, vec![]));
    }
    out
}

/// LRCLIB's own format with a time for each word: the few lines of YAML it writes, not YAML at
/// large. `None` when there's anything else in it.
fn parse_lyricsfile(text: &str, song_ms: i32) -> Option<Vec<Line>> {
    let mut lines: Vec<Line> = Vec::new();
    // A word's own end, or a line's, where it has one.
    let (mut line_ends, mut word_ends): (Vec<Option<i32>>, Vec<Vec<Option<i32>>>) = (vec![], vec![]);
    for raw in text.lines().skip_while(|l| *l != "lines:").skip(1) {
        let entry = raw.trim_start();
        let indent = raw.len() - entry.len();
        let (new, entry) = entry.strip_prefix("- ").map_or((false, entry), |e| (true, e));
        if indent == 0 && !new {
            break;
        }
        // Lines are listed at the edge, their words two in.
        let word = if new { indent > 0 } else { indent > 2 };
        match (new, word) {
            (true, false) => {
                lines.push(Line::default());
                line_ends.push(None);
                word_ends.push(vec![]);
            }
            (true, true) => {
                lines.last_mut()?.parts.push(Part { start: 0, dur: 0, text: String::new(), bg: false });
                word_ends.last_mut()?.push(None);
            }
            _ => {}
        }
        let (key, value) = entry.split_once(':')?;
        let (line, value) = (lines.last_mut()?, value.trim());
        match key {
            "text" if word => line.parts.last_mut()?.text = yaml_text(value)?,
            "text" => line.text = yaml_text(value)?,
            "start_ms" if word => line.parts.last_mut()?.start = value.parse().ok()?,
            "start_ms" => line.start = value.parse().ok()?,
            "end_ms" if word => *word_ends.last_mut()?.last_mut()? = value.parse().ok(),
            "end_ms" => *line_ends.last_mut()? = value.parse().ok(),
            _ => {}
        }
    }
    // A line runs to its end, or the next; a word to its own, the next word's start or the line's end.
    let starts: Vec<i32> = lines.iter().skip(1).map(|l| l.start).chain([song_ms]).collect();
    for (i, l) in lines.iter_mut().enumerate() {
        let end = line_ends[i].unwrap_or(starts[i]);
        l.dur = end.saturating_sub(l.start).max(0);
        let next: Vec<i32> = l.parts.iter().skip(1).map(|p| p.start).chain([end]).collect();
        for (k, p) in l.parts.iter_mut().enumerate() {
            p.dur = word_ends[i][k].unwrap_or(next[k]).saturating_sub(p.start).max(0);
        }
    }
    lines.retain(|l| !l.text.trim().is_empty() && !is_credit_line(&l.text));
    Some(insert_instrumentals(lines, song_ms))
}

/// A YAML text on one line: bare, or in quotes of either kind.
fn yaml_text(s: &str) -> Option<String> {
    if let Some(inner) = s.strip_prefix('\'') {
        return Some(inner.strip_suffix('\'')?.replace("''", "'"));
    }
    if s.starts_with('"') {
        return serde_json::from_str(s).ok();
    }
    (!s.starts_with(['|', '>'])).then(|| s.to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpeedEdit {
    Slowed,
    SpedUp,
}

impl SpeedEdit {
    fn from_marker(marker: &str) -> Option<Self> {
        let marker = lrclib_name(&marker.replace('-', " "));
        let marker = marker.split_once('+').filter(|(_, rest)| rest.trim() == "reverb").map_or(marker.as_str(), |(speed, _)| speed);
        match marker.trim() {
            "slowed down" | "slowed" | "super slowed" | "daycore" => Some(Self::Slowed),
            "sped up" | "speed up" | "nightcore" => Some(Self::SpedUp),
            _ => None,
        }
    }

    fn ratio(self, duration: f64, original: f64) -> Option<f64> {
        let ratio = duration / original;
        let range = match self {
            Self::Slowed => 1.02..=2.0,
            Self::SpedUp => 0.5..=0.98,
        };
        range.contains(&ratio).then_some(ratio)
    }
}

/// A speed marker has its own brackets or is set off at one end of the title.
fn original_title(title: &str) -> Option<(String, SpeedEdit)> {
    const BRACKETS: &[(char, char)] = &[
        ('(', ')'), ('[', ']'), ('{', '}'), ('<', '>'),
        ('（', '）'), ('［', '］'), ('｛', '｝'), ('＜', '＞'),
        ('【', '】'), ('「', '」'), ('『', '』'), ('〈', '〉'), ('《', '》'), ('〔', '〕'), ('⟨', '⟩'),
    ];
    for (i, c) in title.char_indices() {
        if let Some((_, close)) = BRACKETS.iter().find(|(open, _)| *open == c)
            && let Some((marker, after)) = title[i + c.len_utf8()..].split_once(*close)
            && let Some(edit) = SpeedEdit::from_marker(marker)
        {
            let original = [title[..i].trim(), after.trim()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
            return (!original.is_empty()).then_some((original, edit));
        }
    }
    for (i, dash) in title.match_indices(['-', '–', '—']) {
        let (lead, tail) = (title[..i].trim(), title[i + dash.len()..].trim());
        if lead.is_empty() || tail.is_empty() {
            continue;
        }
        if let Some(edit) = SpeedEdit::from_marker(lead) {
            return Some((tail.to_owned(), edit));
        }
        if let Some(edit) = SpeedEdit::from_marker(tail) {
            return Some((lead.to_owned(), edit));
        }
    }
    None
}

/// The original to look for when `q` is a speed edit with no synced lyrics of its own.
/// YouTube Music's don't count: it can give an edit the original's times.
fn original_lookup(q: &Query<'_>, sources: &[Lyrics]) -> Option<(String, SpeedEdit)> {
    if q.artists.is_empty() || sources.iter().any(|l| l.provider != Provider::YoutubeSynced && l.sync != Sync::None && usable(l)) {
        return None;
    }
    original_title(q.title)
}

fn lrclib_name(name: &str) -> String {
    let lower: String = name.nfkc().flat_map(char::to_lowercase).collect();
    lower.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn from_lrclib_original(hits: &[Value], title: &str, artist: &str, edit: SpeedEdit, duration: f64) -> Option<Lyrics> {
    let (title, artist) = (lrclib_name(title), lrclib_name(artist));
    let candidates: Vec<_> = hits.iter().filter_map(|h| {
        if h["instrumental"] == true || lrclib_name(h["trackName"].as_str()?) != title || lrclib_name(h["artistName"].as_str()?) != artist {
            return None;
        }
        let length = h["duration"].as_f64().filter(|d| *d > 0.0)?;
        let text = h["syncedLyrics"].as_str()?;
        let lines = parse_lrc(text, (length * 1000.0).round() as i32);
        let lyrics = Lyrics::new(Provider::OriginalRetimed, lines, None, lrc_songwriters(text))?;
        (lyrics.sync != Sync::None && usable(&lyrics)).then_some((length, lyrics))
    }).collect();

    // The most uploads within a second of the same length, then the first sheet in that
    // group. Search order breaks a tie between groups.
    let near = |a: f64, b: f64| (a - b).abs() <= 1.0;
    let (centre, _) = candidates.iter().rev().max_by_key(|(length, _)| candidates.iter().filter(|(d, _)| near(*length, *d)).count())?;
    let centre = *centre;
    let (length, mut lyrics) = candidates.into_iter().find(|(length, _)| near(centre, *length))?;
    scale_timestamps(&mut lyrics.lines, edit.ratio(duration, length)?);
    Some(lyrics)
}

fn scale_timestamps(lines: &mut [Line], ratio: f64) {
    let scale = |ms: i32| (f64::from(ms) * ratio).round() as i32;
    for line in lines {
        line.start = scale(line.start);
        line.dur = scale(line.dur);
        for part in line.parts.iter_mut().chain(&mut line.timed_roman) {
            part.start = scale(part.start);
            part.dur = scale(part.dur);
        }
    }
}

/// YouTube Music's own lyrics for a song `song_ms` long: its Lyrics tab as the mobile app
/// gets it (`innertube::timed_lyrics`), when every line has its time, and the tab's `text`.
pub fn from_youtube(text: &str, tab: &Value, song_ms: i32) -> Vec<Lyrics> {
    let lines = tab["contents"]["elementRenderer"]["newElement"]["type"]["componentType"]["model"]["timedLyricsModel"]["lyricsData"]["timedLyricsData"].as_array();
    let ms = |v: &Value| v.as_str()?.parse::<i32>().ok();
    let timed = lines
        .into_iter()
        .flatten()
        .map(|l| {
            let start = ms(&l["cueRange"]["startTimeMilliseconds"])?;
            let end = ms(&l["cueRange"]["endTimeMilliseconds"])?;
            Some(Line { start, dur: end - start, text: l["lyricLine"].as_str()?.trim().to_owned(), ..Default::default() })
        })
        .collect::<Option<Vec<_>>>()
        // Times past the song's end are another version's, as some sped-up songs have. The
        // song's length is in whole seconds.
        .filter(|t| song_ms == 0 || t.iter().all(|l| l.start < song_ms + 1000));
    // A note stands for a stretch nobody sings over.
    let sung = timed.unwrap_or_default().into_iter().filter(|l| l.text != "♪").collect();
    let synced = Lyrics::new(Provider::YoutubeSynced, insert_instrumentals(sung, song_ms), None, vec![]);
    let plain = Lyrics::new(Provider::YoutubePlain, parse_plain(text), None, vec![]).filter(usable);
    synced.into_iter().chain(plain).collect()
}

/// A Unison answer (`unison.ts`): TTML, LRC or plain text.
fn from_unison(data: &Value, video_id: &str, dur_ms: i32) -> Vec<Lyrics> {
    let (Some(format), Some(text)) = (data["format"].as_str(), data["lyrics"].as_str()) else { return vec![] };
    let lyrics = match format {
        "ttml" => {
            let t = parse_ttml(text, dur_ms);
            let p = if t.word_synced { Provider::UnisonRich } else { Provider::UnisonSynced };
            Lyrics::new(p, t.lines, t.language, t.songwriters)
        }
        "lrc" => {
            let p = if data["syncType"] == "richsync" { Provider::UnisonWord } else { Provider::UnisonSynced };
            Lyrics::new(p, parse_lrc(text, dur_ms), data["language"].as_str().map(str::to_owned), lrc_songwriters(text))
        }
        "plain" => Lyrics::new(Provider::UnisonPlain, parse_plain(text), None, vec![]),
        _ => None,
    };
    let s = |v: &Value| v.as_str().filter(|t| !t.trim().is_empty()).map(str::to_owned);
    let sub = &data["submitter"];
    let credit = UnisonCredit {
        video_id: s(&data["videoId"]).unwrap_or_else(|| video_id.to_owned()),
        submitter: s(&sub["displayName"]).zip(s(&sub["keyId"])),
    };
    lyrics.into_iter().map(|l| Lyrics { unison: Some(credit.clone()), ..l }).collect()
}

/// Gaps over this long between sung lines become instrumental lines.
const INSTRUMENTAL_GAP_MS: i32 = 5000;

/// `et`: instrumental lines for long gaps before, between and after the sung lines.
fn insert_instrumentals(mut lines: Vec<Line>, song_ms: i32) -> Vec<Line> {
    if lines.is_empty() {
        return lines;
    }
    // A line that ends before it starts (a TTML line with no `end`, or `end="00:00:00.000"`
    // as on Unison's "Cinderella", #254) runs to the next line, the last to the song's end.
    for i in 0..lines.len() {
        if lines[i].dur < 0 {
            let until = lines.get(i + 1).map_or(song_ms, |n| n.start);
            lines[i].dur = (until - lines[i].start).max(0);
        }
    }
    let gap = |start: i32, dur: i32| Line { start, dur, instrumental: true, ..Default::default() };
    let mut out = Vec::with_capacity(lines.len() + 4);
    if lines[0].start > INSTRUMENTAL_GAP_MS {
        out.push(gap(0, lines[0].start));
    }
    let n = lines.len();
    // The latest end, not the last line's: one with a bad end would otherwise put a
    // break spanning the whole song at the bottom, which the view follows all along.
    let last_end = lines.iter().map(Line::end).max().unwrap_or(0);
    for (i, l) in lines.iter().enumerate() {
        out.push(l.clone());
        if i + 1 < n {
            let end = l.end();
            let f = lines[i + 1].start - end;
            if f > INSTRUMENTAL_GAP_MS {
                out.push(gap(end, f));
            }
        }
    }
    if song_ms - last_end > INSTRUMENTAL_GAP_MS {
        out.push(gap(last_end, song_ms - last_end));
    }
    out
}

// Credit lines ("作词 : …", "Written by: …") that some providers put in the lyrics.
const WRITER_TAGS: &[&str] = &["词", "詞", "作词", "作詞", "曲", "作曲", "词曲", "詞曲", "作词作曲", "作詞作曲", "writtenby", "lyricsby", "composedby", "lyricist", "composer"];
const CREDIT_TAGS: &[&str] = &[
    "编曲", "編曲", "和声", "和聲", "混音", "吉他", "制作人", "製作人", "演唱", "原唱", "翻唱", "后期", "後期", "和音", "录音", "錄音", "策划", "策劃", "伴奏", "美工", "海报", "海報", "旁白", "producedby",
    "arrangedby", "mixing", "mastering", "vocal", "vocals", "guitar", "bass", "drums", "producer", "arranger",
];
const CREDIT_SUFFIXES: &[char] = &['词', '詞', '曲', '声', '聲', '音'];

fn norm_tag(t: &str) -> String {
    t.to_lowercase().split_whitespace().collect()
}

fn is_credit_tag(t: &str) -> bool {
    WRITER_TAGS.contains(&t) || CREDIT_TAGS.contains(&t) || (t.chars().count() <= 4 && t.ends_with(CREDIT_SUFFIXES))
}

fn tag_pieces(n: &str) -> Vec<String> {
    let no_latin: String = n.chars().filter(|c| !c.is_ascii_lowercase()).collect();
    no_latin.split(['/', '&', '、', ',', '，', '・', '·']).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

/// `X`: a label that only names credits.
fn is_credit_label(t: &str) -> bool {
    let n = norm_tag(t);
    if WRITER_TAGS.contains(&n.as_str()) || CREDIT_TAGS.contains(&n.as_str()) {
        return true;
    }
    let pieces = tag_pieces(&n);
    !pieces.is_empty() && pieces.iter().all(|p| is_credit_tag(p))
}

fn is_writer_label(t: &str) -> bool {
    let n = norm_tag(t);
    WRITER_TAGS.contains(&n.as_str()) || (is_credit_label(t) && tag_pieces(&n).iter().any(|p| WRITER_TAGS.contains(&p.as_str())))
}

fn split_label(t: &str) -> Option<(&str, &str)> {
    let i = t.find([':', '：'])?;
    let sep = t[i..].chars().next()?.len_utf8();
    let (name, rest) = (&t[..i], t[i + sep..].trim_start());
    (!name.is_empty() && !rest.is_empty()).then_some((name, rest))
}

/// `yt`: a "Label: names" credit line rather than a lyric.
fn is_credit_line(t: &str) -> bool {
    split_label(t.trim()).is_some_and(|(name, _)| is_credit_label(name))
}

fn split_names(t: &str) -> Vec<String> {
    t.split(['/', '、', '，', ',']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

/// `tt`: the writers named on a credit line.
fn writers_on(t: &str) -> Vec<String> {
    match split_label(t.trim()) {
        Some((name, rest)) if is_writer_label(name) => split_names(rest),
        _ => vec![],
    }
}

fn dedup(names: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let n = n.trim().to_owned();
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

// ------------------------------------------------------------------- LRC

/// `V`: an LRC timestamp (`mm:ss.xx`, `h:mm:ss.xx` or seconds) in ms.
fn lrc_time(t: &str) -> i32 {
    let p: Vec<&str> = t.split(':').collect();
    let s = match p.len() {
        1 => p[0].parse::<f64>().unwrap_or(0.0) * 1000.0,
        2 => p[0].parse::<f64>().unwrap_or(0.0).trunc() * 60_000.0 + p[1].parse::<f64>().unwrap_or(0.0) * 1000.0,
        3 => p[0].parse::<f64>().unwrap_or(0.0).trunc() * 3_600_000.0 + p[1].parse::<f64>().unwrap_or(0.0).trunc() * 60_000.0 + p[2].parse::<f64>().unwrap_or(0.0) * 1000.0,
        _ => 0.0,
    };
    s.round() as i32
}

const LRC_META_TAGS: &[&str] = &["ti", "ar", "al", "au", "lr", "length", "by", "offset", "re", "tool", "ve", "#"];

/// `[mm:ss.xx]` tags: (byte range, time text).
fn line_stamps(s: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    stamps(s, '[', ']')
}

/// `<mm:ss.xx>` word stamps.
fn word_stamps(s: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    stamps(s, '<', '>')
}

fn stamps(s: &str, open: char, close: char) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(o) = s[i..].find(open) {
        let o = i + o;
        let Some(c) = s[o + 1..].find(close) else { break };
        let inner = &s[o + 1..o + 1 + c];
        let is_time = inner.split_once(':').is_some_and(|(m, sec)| {
            !m.is_empty() && m.bytes().all(|b| b.is_ascii_digit()) && sec.split_once('.').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && a.bytes().chain(b.bytes()).all(|b| b.is_ascii_digit()))
        });
        if is_time {
            out.push((o..o + c + 2, inner));
            i = o + c + 2;
        } else {
            i = o + open.len_utf8();
        }
    }
    out
}

/// Text and stamps alternating, the way JS `split` with a capture group returns them.
fn split_stamps(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut at = 0;
    for (r, t) in word_stamps(s) {
        out.push(&s[at..r.start]);
        out.push(t);
        at = r.end;
    }
    out.push(&s[at..]);
    out
}

fn remove_ranges(s: &str, ranges: &[(std::ops::Range<usize>, &str)]) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    for (r, _) in ranges {
        out.push_str(&s[at..r.start]);
        at = r.end;
    }
    out.push_str(&s[at..]);
    out
}

/// `parseLRC`: line LRC, enhanced (word-by-word) LRC and `[bg: …]` background vocals.
pub fn parse_lrc(text: &str, song_ms: i32) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut meta: HashMap<String, String> = HashMap::new();
    for raw in text.split('\n') {
        let a = raw.trim();
        if let Some(inner) = a.strip_prefix('[').and_then(|r| r.strip_suffix(']'))
            && let Some((tag, val)) = inner.split_once(':')
            && !tag.is_empty()
            && tag.chars().all(|c| c.is_alphanumeric() || c == '_')
            && LRC_META_TAGS.contains(&tag)
        {
            meta.insert(tag.to_owned(), val.to_owned());
            continue;
        }
        let ls = line_stamps(a);
        if ls.is_empty() {
            continue;
        }
        let times: Vec<i32> = ls.iter().map(|(_, t)| lrc_time(t)).collect();
        let (c, u) = (*times.iter().min().unwrap(), *times.iter().max().unwrap());
        let g = remove_ranges(a, &ls).trim().to_owned();
        // `[bg: …]` at the end of the line.
        let (main, bg) = match g.rfind("[bg:") {
            Some(i) if g[i..].trim_end().ends_with(']') => {
                let inner = g[i + 4..].trim_end();
                (g[..i].to_owned(), Some(inner[..inner.len() - 1].to_owned()))
            }
            _ => (g.clone(), None),
        };
        let o = split_stamps(&main);
        // Whitespace-only text between two stamps: the words are spaced by their own segments.
        let spaced = o.iter().enumerate().any(|(e, w)| e % 2 == 0 && e > 0 && e < o.len() - 1 && !w.is_empty() && w.trim().is_empty());
        let mut parts: Vec<Part> = Vec::new();
        let mut prev: Option<i32> = None;
        let mut b = String::new();
        let mut walk = |w: &str, is_bg: bool, parts: &mut Vec<Part>, b: &mut String| {
            for (m, seg) in split_stamps(w).into_iter().enumerate() {
                if m % 2 == 0 {
                    let mut d = seg.to_owned();
                    if spaced {
                        let t = d.trim();
                        d = if t.is_empty() && !d.is_empty() { " ".to_owned() } else { t.to_owned() };
                    }
                    b.push_str(&d);
                    if let Some(last) = parts.last_mut() {
                        last.text.push_str(&d);
                    }
                } else {
                    let d = lrc_time(seg);
                    if let (Some(p), Some(last)) = (prev, parts.last_mut()) {
                        last.dur = d - p;
                    }
                    parts.push(Part { start: d, dur: 0, text: String::new(), bg: is_bg });
                    prev = Some(d);
                }
            }
        };
        walk(&main, false, &mut parts, &mut b);
        if let Some(bg) = &bg {
            walk(bg, true, &mut parts, &mut b);
        }
        let plain: String = remove_ranges(&main, &word_stamps(&main));
        if is_credit_line(&plain) {
            continue;
        }
        lines.push(Line { start: c, dur: u - c, text: b.trim().to_owned(), parts, ..Default::default() });
    }
    let n = lines.len();
    for l in 0..n {
        if l + 1 < n {
            let next_start = lines[l + 1].start;
            let a = &mut lines[l];
            if a.dur == 0 {
                a.dur = (next_start - a.start).max(0);
            }
            if !a.parts.is_empty() {
                let mut c = next_start;
                for f in &a.parts {
                    c = c.max(f.start);
                }
                let last = a.parts.last_mut().unwrap();
                last.dur = (next_start - last.start).max(0);
                a.dur = (c - a.start).max(0);
            }
        } else {
            let a = &mut lines[l];
            let i = song_ms - a.start;
            if a.dur == 0 && i > 0 {
                a.dur = i;
            }
            if let Some(last) = a.parts.last_mut() {
                let u = song_ms - last.start;
                if u > 0 {
                    last.dur = u;
                }
            }
        }
    }
    if let Some(off) = meta.get("offset") {
        // A cast that saturates and a subtraction that does: a file's offset can be any
        // number, and an absurd one mustn't overflow.
        // A whole number is milliseconds, the tag's own unit; a decimal one is seconds.
        let off = match off.trim().parse::<i64>() {
            Ok(ms) => ms.clamp(i32::MIN.into(), i32::MAX.into()) as i32,
            Err(_) => (off.trim().parse::<f64>().unwrap_or(0.0) * 1000.0) as i32,
        };
        for a in &mut lines {
            a.start = a.start.saturating_sub(off);
            for p in &mut a.parts {
                p.start = p.start.saturating_sub(off);
            }
        }
    }
    lines
}

fn lrc_songwriters(text: &str) -> Vec<String> {
    let mut n = Vec::new();
    for s in text.split('\n') {
        let e = s.trim();
        if let Some(inner) = e.strip_prefix('[').and_then(|r| r.strip_suffix(']'))
            && let Some((tag, val)) = inner.split_once(':')
            && (tag == "au" || tag == "lr")
        {
            n.extend(split_names(val));
            continue;
        }
        let ls = line_stamps(e);
        if !ls.is_empty() {
            let o = remove_ranges(e, &ls);
            let o = match o.rfind("[bg:") {
                Some(i) => o[..i].to_owned(),
                None => o,
            };
            n.extend(writers_on(&remove_ranges(&o, &word_stamps(&o))));
        }
    }
    dedup(n)
}

pub fn parse_plain(text: &str) -> Vec<Line> {
    text.split('\n').map(|s| Line { text: s.to_owned(), ..Default::default() }).collect()
}

pub struct Ttml {
    pub lines: Vec<Line>,
    pub word_synced: bool,
    pub language: Option<String>,
    pub songwriters: Vec<String>,
}

/// `C` (parseTTMLTime): `1.5s` / `2m` / `1h` / `250ms`, or `h:m:s.fff`.
pub fn ttml_time(t: &str) -> i32 {
    let t = t.trim();
    if t.is_empty() {
        return 0;
    }
    for (suffix, mul) in [("ms", 1.0), ("h", 3_600_000.0), ("m", 60_000.0), ("s", 1000.0)] {
        if let Some(n) = t.strip_suffix(suffix)
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        {
            return (n.parse::<f64>().unwrap_or(0.0) * mul).round() as i32;
        }
    }
    let s: Vec<f64> = t.split(':').map(|p| p.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect::<String>().parse::<f64>().unwrap_or(0.0)).collect();
    let ms = match s.len() {
        1 => s[0] * 1000.0,
        2 => s[0].trunc() * 60_000.0 + s[1] * 1000.0,
        3 => s[0].trunc() * 3_600_000.0 + s[1].trunc() * 60_000.0 + s[2] * 1000.0,
        _ => 0.0,
    };
    ms.round() as i32
}

/// `At`: declare prefixes the file uses without binding (an XML parser refuses them).
fn bind_prefixes(t: &str) -> String {
    let Some(start) = t.find("<tt") else { return t.to_owned() };
    let Some(len) = t[start..].find('>') else { return t.to_owned() };
    let tag = &t[start..start + len + 1];
    let mut declared: Vec<String> = vec!["xml".into(), "xmlns".into()];
    for (i, _) in tag.match_indices("xmlns:") {
        let name: String = tag[i + 6..].chars().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-')).collect();
        declared.push(name);
    }
    let mut used: Vec<String> = Vec::new();
    let bytes: Vec<char> = t.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        // `<prefix:` / `</prefix:` and ` prefix:attr=`
        let at_tag = bytes[i] == '<' || (bytes[i] == '/' && i > 0 && bytes[i - 1] == '<');
        let at_attr = bytes[i].is_whitespace();
        if at_tag || at_attr {
            let mut j = i + 1;
            let mut name = String::new();
            while j < bytes.len() && (bytes[j].is_alphanumeric() || matches!(bytes[j], '_' | '.' | '-')) {
                name.push(bytes[j]);
                j += 1;
            }
            if !name.is_empty() && name.starts_with(|c: char| c.is_ascii_alphabetic()) && j < bytes.len() && bytes[j] == ':' {
                let ok = if at_attr {
                    let mut k = j + 1;
                    while k < bytes.len() && (bytes[k].is_alphanumeric() || matches!(bytes[k], '_' | '.' | '-')) {
                        k += 1;
                    }
                    while k < bytes.len() && bytes[k].is_whitespace() {
                        k += 1;
                    }
                    k < bytes.len() && bytes[k] == '='
                } else {
                    true
                };
                if ok && !used.contains(&name) {
                    used.push(name);
                }
            }
        }
        i += 1;
    }
    let missing: Vec<&String> = used.iter().filter(|u| !declared.contains(u)).collect();
    if missing.is_empty() {
        return t.to_owned();
    }
    let extra: String = missing.iter().map(|m| format!(" xmlns:{m}=\"urn:braccato:unbound:{m}\"")).collect();
    let new_tag = format!("{}{}>", &tag[..tag.len() - 1], extra);
    t.replacen(tag, &new_tag, 1)
}

fn attr<'a>(n: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}

/// `D`: text of a node and its spans.
fn span_text(n: roxmltree::Node) -> String {
    let mut s = String::new();
    for c in n.children() {
        if let Some(t) = c.text().filter(|_| c.is_text()) {
            s.push_str(t);
        } else if c.is_element() && c.tag_name().name() == "span" {
            s.push_str(&span_text(c));
        }
    }
    s
}

/// `U`: a paragraph's (or transliteration's) children as parts and text.
fn ttml_parts(node: roxmltree::Node, line_start: i32) -> (Vec<Part>, String, bool) {
    let mut s = String::new();
    let mut e: Vec<Part> = Vec::new();
    let mut timed = false;
    for u in node.children() {
        let bg = u.is_element() && attr(u, "role") == Some("x-bg");
        let group: Vec<roxmltree::Node> = if bg { u.children().collect() } else { vec![u] };
        for m in group {
            if m.is_text() {
                let t = m.text().unwrap_or_default();
                if t.is_empty() {
                    continue;
                }
                s.push_str(t);
                let start = e.last().map_or(line_start, |p| p.start + p.dur);
                e.push(Part { start, dur: 0, text: t.to_owned(), bg });
            } else if m.is_element() && m.tag_name().name() == "span" {
                let p = span_text(m);
                if p.is_empty() {
                    continue;
                }
                let b = ttml_time(attr(m, "begin").unwrap_or_default());
                let h = ttml_time(attr(m, "end").unwrap_or_default());
                e.push(Part { start: b, dur: h - b, text: p.clone(), bg });
                s.push_str(&p);
                timed = true;
            }
        }
    }
    if !timed {
        e.clear();
    }
    (e, s, timed)
}

/// `parseTTMLContent`: Apple-style TTML with agents, background vocals, and the
/// translations and transliterations in its iTunes metadata.
pub fn parse_ttml(text: &str, song_ms: i32) -> Ttml {
    let empty = |language| Ttml { lines: vec![], word_synced: false, language, songwriters: vec![] };
    let src = bind_prefixes(&text.replace("\\\"", "\""));
    let Ok(doc) = roxmltree::Document::parse_with_options(&src, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }) else {
        return empty(None);
    };
    let tt = doc.root_element();
    if tt.tag_name().name() != "tt" {
        return empty(None);
    }
    let body = tt.children().find(|n| n.tag_name().name() == "body");
    let language = attr(tt, "lang").or_else(|| body.and_then(|b| attr(b, "lang"))).map(str::to_owned);
    let Some(body) = body else { return empty(language) };
    let head_meta = tt.children().find(|n| n.tag_name().name() == "head").and_then(|h| h.children().find(|n| n.tag_name().name() == "metadata"));
    // Agents: people and characters are v1, v2, …; anything else sings for everyone.
    let mut agents: HashMap<String, String> = HashMap::new();
    if let Some(m) = head_meta {
        let mut k = 0;
        for a in m.children().filter(|n| n.tag_name().name() == "agent") {
            let Some(id) = attr(a, "id") else { continue };
            let kind = attr(a, "type").unwrap_or_default();
            if kind == "person" || kind == "character" {
                k += 1;
                agents.insert(id.to_owned(), format!("v{k}"));
            } else {
                agents.insert(id.to_owned(), "v1000".to_owned());
            }
        }
    }
    let ps: Vec<roxmltree::Node> = body
        .children()
        .filter(|n| n.tag_name().name() == "div")
        .flat_map(|d| d.children().filter(|n| n.tag_name().name() == "p"))
        .collect();
    if ps.is_empty() {
        return empty(language);
    }
    let mut lines: Vec<Line> = Vec::new();
    let mut keys: HashMap<String, Vec<usize>> = HashMap::new();
    let mut word_synced = false;
    for p in ps {
        let Some(begin) = attr(p, "begin") else { continue };
        let start = ttml_time(begin);
        let end = ttml_time(attr(p, "end").unwrap_or_default());
        let (parts, text, timed) = ttml_parts(p, start);
        word_synced |= timed;
        let agent = attr(p, "agent").map(|a| agents.get(a).cloned().unwrap_or_else(|| a.to_owned()));
        if let Some(k) = attr(p, "key") {
            keys.entry(k.to_owned()).or_default().push(lines.len());
        }
        lines.push(Line { start, dur: end - start, text, parts, agent, ..Default::default() });
    }
    // Translations and transliterations, matched to lines by key.
    let meta_root = head_meta.and_then(|m| m.descendants().find(|n| n.tag_name().name() == "iTunesMetadata")).or(head_meta);
    if let Some(m) = meta_root {
        if let Some(ts) = m.descendants().find(|n| n.tag_name().name() == "translations") {
            let default_lang = attr(ts, "lang");
            for t in ts.children().filter(|n| n.tag_name().name() == "translation") {
                let lang = attr(t, "lang").or(default_lang);
                for item in t.children().filter(|n| n.is_element()) {
                    let Some(key) = attr(item, "for").or_else(|| attr(t, "for")) else { continue };
                    let txt = span_text(item);
                    let (Some(lang), false) = (lang, txt.is_empty()) else { continue };
                    for &i in keys.get(key).map(Vec::as_slice).unwrap_or_default() {
                        lines[i].translations.push((lang.to_owned(), txt.clone()));
                    }
                }
            }
        }
        if let Some(ts) = m.descendants().find(|n| n.tag_name().name() == "transliterations") {
            for t in ts.children().filter(|n| n.tag_name().name() == "transliteration") {
                for item in t.children().filter(|n| n.is_element()) {
                    let Some(key) = attr(item, "for") else { continue };
                    for &i in keys.get(key).map(Vec::as_slice).unwrap_or_default() {
                        let (parts, text, _) = ttml_parts(item, lines[i].start);
                        if text.is_empty() {
                            continue;
                        }
                        lines[i].romanization = Some(text);
                        lines[i].timed_roman = parts;
                    }
                }
            }
        }
    }
    let song = attr(body, "dur").map(ttml_time).unwrap_or(song_ms);
    let songwriters = {
        let mut n = Vec::new();
        if let Some(m) = head_meta {
            if let Some(sw) = m.descendants().find(|n| n.tag_name().name() == "songwriters") {
                for w in sw.children().filter(|n| n.tag_name().name() == "songwriter") {
                    n.push(span_text(w));
                }
            }
            for meta in m.children().filter(|n| n.tag_name().name() == "meta") {
                if matches!(attr(meta, "key"), Some("songwriter" | "songwriters"))
                    && let Some(v) = attr(meta, "value")
                {
                    n.push(v.to_owned());
                }
            }
        }
        dedup(n)
    };
    Ttml { lines: insert_instrumentals(lines, song), word_synced, language, songwriters }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn timed(lines: &[(i32, i32, &str, bool)], sync: Sync) -> Lyrics {
        let lines = lines.iter().map(|&(start, dur, text, instrumental)| Line { start, dur, text: text.into(), instrumental, ..Default::default() }).collect();
        Lyrics { lines, sync, provider: Provider::LrclibSynced, language: None, songwriters: vec![], unison: None }
    }

    fn netease_match(hits: &Value, title: &str, artist: &str, duration: u32) -> Option<u64> {
        netease_matches(hits, title, artist, duration).first().copied()
    }

    #[test]
    fn netease_searches_and_matches_by_the_title_before_its_translation() {
        let found = json!([
            {"name": "孤勇者", "ar": [{"name": "陈奕迅", "alias": ["Eason Chan"]}], "dt": 256000, "id": 1},
            {"name": "孤勇者 (Live)", "ar": [{"name": "陈奕迅", "alias": ["Eason Chan"]}], "dt": 257000, "id": 2}
        ]);
        // YouTube's own title for it has both.
        for title in ["孤勇者 - Warrior of the Darkness", "孤勇者 – Warrior of the Darkness", "孤勇者 (Warrior of the Darkness)", "孤勇者 (《英雄聯盟:雙城之戰》動畫劇集中文主題曲) - Warrior of the Darkness"] {
            assert_eq!(title_before_translation(title).as_deref(), Some("孤勇者"), "{title}");
            assert_eq!(netease_match(&found, title, "Eason Chan", 256000), Some(1), "{title}");
            // Someone else's of another length isn't this one.
            assert_eq!(netease_match(&found, title, "Someone Else", 258500), None, "{title}");
        }
        // A version, a title in Latin letters, and a dash with more of a title after it stay whole.
        // A number after a dash, or a title in accented Latin letters, too.
        for title in ["孤勇者 - Live", "孤勇者 - Remastered", "Love - Hate", "孤勇者 - 另一条路", "晴天 - 2", "Élan - Part II"] {
            assert_eq!(title_before_translation(title), None, "{title}");
        }
        // Only a translation comes off: a version before it stays.
        assert_eq!(title_before_translation("孤勇者 (Live) - Warrior of the Darkness").as_deref(), Some("孤勇者 (Live)"));
        assert_eq!(netease_match(&found, "孤勇者 - Live", "Eason Chan", 257000), Some(2));
        // The whole title beats the title before its translation, a little closer in length.
        let both = json!([
            {"name": "晴天", "ar": [{"name": "周杰伦", "alias": ["Jay Chou"]}], "dt": 180000, "id": 1},
            {"name": "晴天 (Sunny Day)", "ar": [{"name": "周杰伦", "alias": ["Jay Chou"]}], "dt": 180500, "id": 2}
        ]);
        assert_eq!(netease_match(&both, "晴天 (Sunny Day)", "Jay Chou", 180000), Some(2));
    }

    /// The single's lyrics are line by line and the album's word by word: both are asked
    /// for, the closest first. Another artist's, or another length's, isn't.
    #[test]
    fn netease_lists_other_releases_of_the_same_recording() {
        let found = json!([
            {"name": "Lemon", "ar": [{"name": "米津玄師"}], "dt": 256000, "id": 1},
            {"name": "Lemon", "ar": [{"name": "米津玄師"}], "dt": 255883, "id": 2},
            {"name": "Lemon", "ar": [{"name": "米津玄師"}], "dt": 254800, "id": 3},
            {"name": "Lemon (Live)", "alia": ["Lemon"], "ar": [{"name": "米津玄師"}], "dt": 256100, "id": 4}
        ]);
        assert_eq!(netease_matches(&found, "Lemon", "Kenshi Yonezu", 256000), [1, 2]);
        // As NetEase has it: the album's is 1.1 s off YouTube's length, too far to be matched
        // by length alone, but it's the single's other release all the same.
        assert_eq!(netease_matches(&found, "Lemon", "Kenshi Yonezu", 257000), [1, 2]);
        let named = json!([
            {"name": "Lemon", "ar": [{"name": "米津玄師", "alias": ["Kenshi Yonezu"]}], "dt": 256000, "id": 1},
            {"name": "Lemon", "ar": [{"name": "Other", "alias": ["Kenshi Yonezu"]}], "dt": 256000, "id": 2},
            {"name": "Lemon", "ar": [{"name": "米津玄師", "alias": ["Kenshi Yonezu"]}], "dt": 255500, "id": 3},
            // With someone else as well: another recording.
            {"name": "Lemon", "ar": [{"name": "米津玄師", "alias": ["Kenshi Yonezu"]}, {"name": "Other"}], "dt": 256300, "id": 5}
        ]);
        assert_eq!(netease_matches(&named, "Lemon", "Kenshi Yonezu", 256000), [1, 3]);
    }

    #[test]
    fn netease_matches_title_artist_and_recording_length() {
        let found = json!([
            {"name": "Song", "artists": [{"name": "Cover Artist"}], "duration": 180000, "id": 1},
            {"name": "Song (Live)", "artists": [{"name": "Artist"}], "duration": 180000, "id": 2},
            {"name": "Song", "artists": [{"name": "Artist"}], "duration": 189000, "id": 3},
            {"name": "Ｓｏｎｇ", "artists": [{"name": "Artist"}], "duration": 181000, "id": 4}
        ]);
        assert_eq!(netease_match(&found, "Song", "artist", 180000), Some(4));
        assert_eq!(netease_match(&found, "Song", "Al", 180000), None);
    }

    #[test]
    fn netease_slowed_and_sped_up_releases_match_their_own_entry() {
        // NetEase's own search hits for "Apple Vines" by The Autocollants.
        let found = json!([
            {"name": "Apple Vines", "ar": [{"name": "The Autocollants"}], "dt": 159386, "id": 1},
            {"name": "Apple Vines (Slowed Down)", "ar": [{"name": "The Autocollants"}], "dt": 167775, "id": 2},
            {"name": "Apple Vines (Sped Up)", "ar": [{"name": "The Autocollants"}], "dt": 144896, "id": 3}
        ]);
        assert_eq!(netease_match(&found, "Apple Vines (Slowed Down)", "The Autocollants", 167000), Some(2));
        assert_eq!(netease_match(&found, "Apple Vines (Slowed)", "The Autocollants", 168000), Some(2));
        assert_eq!(netease_match(&found, "Apple Vines (Speed Up)", "The Autocollants", 145000), Some(3));
        assert_eq!(netease_match(&found, "Apple Vines", "The Autocollants", 159000), Some(1));
        // Only the original there: a slowed version doesn't take it, even at about its length.
        assert_eq!(netease_match(&json!([found[0]]), "Apple Vines (Slowed Down)", "The Autocollants", 160000), None);
        assert_eq!(netease_match(&json!([found[0]]), "Apple Vines", "The Autocollants", 167775), None);
    }

    #[test]
    fn netease_matches_chinese_names_by_their_other_names() {
        let found = json!([
            {"name": "晴天", "tns": ["Sunny Day"], "ar": [{"name": "周杰伦", "alias": ["Jay Chou"]}], "dt": 269000, "id": 1},
            {"name": "晴天 (Live)", "ar": [{"name": "周杰伦", "alias": ["Jay Chou"]}], "dt": 270000, "id": 2}
        ]);
        assert_eq!(netease_match(&found, "Sunny Day", "Jay Chou", 269500), Some(1));
        assert_eq!(netease_match(&found, "晴天", "周杰伦", 269500), Some(1));
        assert_eq!(netease_match(&found, "晴天 (Sunny Day)", "Jay Chou", 269500), Some(1));
        assert_eq!(netease_match(&found, "晴天 (Live)", "Jay Chou", 270000), Some(2));
        // Someone else's 晴天 of another length isn't this one.
        assert_eq!(netease_match(&found, "晴天", "Someone Else", 271000), None);
    }

    #[test]
    fn netease_matches_an_artist_written_in_another_script_only_by_title_and_length() {
        let found = json!([
            {"name": "Lemon", "ar": [{"name": "米津玄師"}], "dt": 256000, "id": 1},
            {"name": "Lemon", "ar": [{"name": "米津玄師"}], "dt": 255883, "id": 2},
            {"name": "Lemon", "ar": [{"name": "Raon"}], "dt": 256400, "id": 3}
        ]);
        assert_eq!(netease_match(&found, "Lemon", "Kenshi Yonezu", 256000), Some(1));
        assert_eq!(netease_match(&found, "Lemon", "Kenshi Yonezu", 258000), None);
        // Two artists in that script with a "Lemon" that long: too close to call.
        let mut two = found.as_array().unwrap().clone();
        two.push(json!({"name": "Lemon", "ar": [{"name": "柠檬乐队"}], "dt": 256100, "id": 4}));
        assert_eq!(netease_match(&json!(two), "Lemon", "Kenshi Yonezu", 256000), None);
    }

    #[test]
    fn netease_keeps_translations_on_their_timestamps_even_if_a_line_is_missing() {
        let document = json!({
            "lrc": {"lyric": "{\"t\":0,\"c\":[{\"tx\":\"作词: \"},{\"tx\":\"Writer\"}]}\n[00:01.00]First\n[00:02.00]Second\n[00:03.00]Third"},
            "tlyric": {"lyric": "[by:someone]\n[00:01.02]第一\n[00:03.00]第三"},
            "romalrc": {"lyric": "[00:02.00]sekando"}
        });
        let got = netease_lyrics(&document, 5000);
        assert_eq!(got.iter().map(|l| l.provider).collect::<Vec<_>>(), [Provider::NeteaseSynced]);
        let lyrics = &got[0];
        assert_eq!(lyrics.songwriters, ["Writer"]);
        assert_eq!(lyrics.lines.len(), 3);
        assert_eq!(lyrics.lines[0].translations[0], ("zh-Hans".into(), "第一".into()));
        assert!(lyrics.lines[1].translations.is_empty());
        assert_eq!(lyrics.lines[1].romanization.as_deref(), Some("sekando"));
        assert_eq!(lyrics.lines[2].translations[0], ("zh-Hans".into(), "第三".into()));
        // Lyrics without a translation are still lyrics.
        assert_eq!(netease_lyrics(&json!({"lrc": document["lrc"]}), 5000)[0].lines.len(), 3);
    }

    #[test]
    fn netease_word_timed_lines_get_the_line_extras() {
        let document = json!({
            "lrc": {"lyric": "[00:01.00]Hello world\n[00:03.00]版权管理方：Somebody\n[00:04.00]Again"},
            "yrc": {"lyric": "{\"t\":0,\"c\":[{\"tx\":\"作曲: \"},{\"tx\":\"Writer\"}]}\n[0,0](0,0,0) 作词 : Writer\n[1100,1500](1100,600,0)Hello (1700,900,0)world\n[4050,800](4050,800,0)(Again)"},
            "tlyric": {"lyric": "[00:01.00]你好世界\n[00:04.00]再一次"}
        });
        let got = netease_lyrics(&document, 6000);
        assert_eq!(got.iter().map(|l| l.provider).collect::<Vec<_>>(), [Provider::NeteaseWord, Provider::NeteaseSynced]);
        let words = &got[0];
        assert_eq!(words.sync, Sync::Word);
        assert_eq!(words.songwriters, ["Writer"]);
        let sung: Vec<&Line> = words.lines.iter().filter(|l| !l.instrumental).collect();
        assert_eq!(sung.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Hello world", "(Again)"]);
        assert_eq!(sung[0].parts.iter().map(|p| (p.start, p.dur, p.text.as_str())).collect::<Vec<_>>(), [(1100, 600, "Hello "), (1700, 900, "world")]);
        assert_eq!(sung[1].translations[0].1, "再一次");
        // The rights holder's line isn't a lyric.
        assert_eq!(got[1].lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Hello world", "Again"]);
    }

    #[test]
    fn netease_untimed_lyrics_are_plain_and_instrumentals_have_none() {
        let plain = netease_lyrics(&json!({"lrc": {"lyric": "[by:someone]\nFirst line\nSecond line"}}), 5000);
        assert_eq!(plain.iter().map(|l| l.provider).collect::<Vec<_>>(), [Provider::NeteasePlain]);
        assert_eq!(plain[0].lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["First line", "Second line"]);
        assert!(netease_lyrics(&json!({"lrc": {"lyric": "[00:00.00] 纯音乐，请欣赏\n"}}), 5000).is_empty());
        assert!(netease_lyrics(&json!({"nolyric": true}), 5000).is_empty());
        // A closing empty stamp doesn't make lines all at one time synced.
        let one_time = netease_lyrics(&json!({"lrc": {"lyric": "[00:00.00]First\n[00:00.00]Second\n[00:30.00]"}}), 40000);
        assert_eq!(one_time.iter().map(|l| l.provider).collect::<Vec<_>>(), [Provider::NeteasePlain]);
    }

    #[test]
    fn netease_versions_and_artists_in_the_same_script_stay_apart() {
        let found = json!([{"name": "晴天", "ar": [{"name": "周杰伦", "alias": ["Jay Chou"]}], "dt": 269000, "id": 1}]);
        assert_eq!(netease_match(&found, "晴天 (Ｓｌｏｗｅｄ)", "Jay Chou", 269000), None);
        assert_eq!(netease_match(&found, "晴天（现场版）", "Jay Chou", 269000), None);
        let lemon = json!([{"name": "Lemon", "ar": [{"name": "Béatrice"}], "dt": 256000, "id": 1}]);
        assert_eq!(netease_match(&lemon, "Lemon", "Alice", 256000), None);
    }

    #[test]
    fn netease_extras_go_on_one_line_each() {
        let document = json!({
            "lrc": {"lyric": "[00:01.000]Yes\n[00:01.060]No\n[00:03.000]Maybe"},
            "tlyric": {"lyric": "[00:01.000]是"}
        });
        let lines = &netease_lyrics(&document, 5000)[0].lines;
        assert_eq!(lines.iter().map(|l| l.translations.len()).collect::<Vec<_>>(), [1, 0, 0]);
    }

    #[test]
    fn netease_word_timed_lines_take_extras_only_from_the_same_line() {
        let document = json!({
            "lrc": {"lyric": "[00:01.00]A\n[00:02.00]B\n[00:03.00]C"},
            "tlyric": {"lyric": "[00:01.00]甲\n[00:02.00]乙\n[00:03.00]丙"},
            "yrc": {"lyric": "[1000,500](1000,500,0)A\n[3000,500](3000,500,0)C\n[4000,500](4000,500,0)D\n[2147483647,1](2147483647,1,0)x"}
        });
        let words = &netease_lyrics(&document, 6000)[0];
        assert_eq!(words.provider, Provider::NeteaseWord);
        let got: Vec<(&str, Option<&str>)> = words.lines.iter().filter(|l| sung(l)).map(|l| (l.text.as_str(), l.translations.first().map(|t| t.1.as_str()))).collect();
        assert_eq!(got, [("A", Some("甲")), ("C", Some("丙")), ("D", None)]);
        // Its own timed translation comes first.
        let mut own = document.clone();
        own["ytlrc"] = json!({"lyric": "[00:01.00]子"});
        assert_eq!(netease_lyrics(&own, 6000)[0].lines.iter().find(|l| l.text == "A").unwrap().translations[0].1, "子");
    }

    #[test]
    fn enhanced_lrc_parts() {
        let l = parse_lrc("[00:31.69] <00:31.69> Like <00:35.63>   <00:35.64> the <00:35.69>\n[00:40.00] Next", 60_000);
        assert_eq!(l[0].text, "Like the");
        assert_eq!(l[0].parts[0].start, 31690);
        // Spaced files: word segments are trimmed, spaces get their own parts.
        assert_eq!(l[0].parts[0].text, "Like");
        assert_eq!(l[0].parts[1].text, " ");
        assert_eq!(l[0].parts[0].dur, 3940);
        assert_eq!(l[1].start, 40000);
        // Last line runs to the end of the song.
        assert_eq!(l[1].dur, 20000);
    }

    #[test]
    fn lrc_skips_credits_and_reads_offset() {
        // The extension reads `offset` in seconds.
        let l = parse_lrc("[offset:+0.5]\n[00:01.00]作词 : 野田洋次郎\n[00:05.00]Hello\n[00:07.00]World", 10_000);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].start, 4500);
        assert_eq!(lrc_songwriters("[00:01.00]作词 : 野田洋次郎\n"), vec!["野田洋次郎"]);
    }

    #[test]
    fn ttml_parts_background_agents_and_extras() {
        let xml = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:itunes="http://music.apple.com/lyric-ttml-internal" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" xml:lang="ja"><head><metadata><ttm:agent type="person" xml:id="v1"/><ttm:agent type="person" xml:id="v2"/><iTunesMetadata xmlns="http://music.apple.com/lyric-ttml-internal"><translations><translation xml:lang="en"><text for="L1">Hello world</text></translation></translations><songwriters><songwriter>野田洋次郎</songwriter></songwriters><transliterations><transliteration xml:lang="ja-Latn"><text for="L1"><span begin="1.0" end="2.0">kon</span> <span begin="2.0" end="3.0">nichiwa</span></text></transliteration></transliterations></iTunesMetadata></metadata></head><body dur="20.0"><div>
<p begin="1.0" end="3.0" itunes:key="L1" ttm:agent="v1"><span begin="1.0" end="1.5">こん</span><span begin="1.5" end="2.0">に</span> <span begin="2.0" end="3.0">ちは</span><span ttm:role="x-bg"><span begin="2.5" end="3.5">(yeah)</span></span></p>
<p begin="10.0" end="11.0" itunes:key="L2" ttm:agent="v2">Line two</p></div></body></tt>"#;
        let t = parse_ttml(xml, 0);
        assert!(t.word_synced);
        assert_eq!(t.language.as_deref(), Some("ja"));
        assert_eq!(t.songwriters, vec!["野田洋次郎"]);
        let l = &t.lines[0];
        assert_eq!(l.text, "こんに ちは(yeah)");
        assert_eq!(l.parts.len(), 5);
        assert_eq!(l.parts[2], Part { start: 2000, dur: 0, text: " ".into(), bg: false });
        assert!(l.parts[4].bg && l.parts[4].start == 2500);
        assert_eq!(l.agent.as_deref(), Some("v1"));
        assert_eq!(l.translations, vec![("en".to_owned(), "Hello world".to_owned())]);
        assert_eq!(l.romanization.as_deref(), Some("kon nichiwa"));
        assert_eq!(l.timed_roman.len(), 3);
        // A gap of more than five seconds becomes an instrumental line.
        assert!(t.lines[1].instrumental && t.lines[1].start == 3000);
        assert_eq!(t.lines[2].agent.as_deref(), Some("v2"));
        assert!(t.lines[2].parts.is_empty());
        assert!(t.lines.last().unwrap().instrumental);
    }

    #[test]
    fn ttml_line_ending_before_it_starts_runs_to_the_next() {
        // Unison's "Cinderella" (#254) ends on an empty line whose end is 0: the break
        // after the last line must come after it, not span the whole song from 0.
        let xml = r#"<tt xmlns="http://www.w3.org/ns/ttml"><body dur="00:08:00.000"><div>
<p begin="00:07:48.320" end="00:07:54.200"><span begin="00:07:48.320" end="00:07:54.200">rain</span></p>
<p begin="00:07:54.200"><span begin="00:07:54.200" end="00:07:55.000">la</span></p>
<p begin="00:07:56.000" end="00:00:00.000"></p></div></body></tt>"#;
        let lines = parse_ttml(xml, 0).lines;
        assert!(lines.windows(2).all(|w| w[0].start <= w[1].start), "{lines:?}");
        assert!(lines.iter().all(|l| l.dur >= 0), "{lines:?}");
        // (lines[0] is the break before the first line.) A line without an end runs to
        // the next one, and the empty last line to the song's end.
        assert_eq!((lines[2].start, lines[2].dur), (474_200, 1800));
        assert_eq!((lines[3].start, lines[3].dur), (476_000, 4000));
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn break_after_the_last_line_follows_the_latest_end() {
        // The last line ends inside the one before it.
        let line = |start, dur| Line { start, dur, text: "x".into(), ..Default::default() };
        let out = insert_instrumentals(vec![line(1000, 20_000), line(2000, 1000)], 60_000);
        let gap = out.last().unwrap();
        assert!(gap.instrumental && gap.start == 21_000 && gap.dur == 39_000, "{out:?}");
    }

    /// A song's Lyrics tab as the mobile app gets it.
    fn youtube_tab(lines: Value) -> Value {
        serde_json::json!({"contents": {"elementRenderer": {"newElement": {"type": {"componentType": {"model": {"timedLyricsModel": {"lyricsData": {"timedLyricsData": lines}}}}}}}}})
    }

    fn cue(text: &str, start: &str, end: &str) -> Value {
        serde_json::json!({"lyricLine": text, "cueRange": {"startTimeMilliseconds": start, "endTimeMilliseconds": end}})
    }

    #[test]
    fn youtube_times_a_songs_lines() {
        let tab = youtube_tab(serde_json::json!([
            cue("♪", "0", "18870"),
            cue("One", "18870", "22850"),
            cue("Two", "22850", "27060"),
            cue("♪", "27060", "30000"),
            cue("Three", "30000", "34000"),
        ]));
        let got = from_youtube("One\nTwo\n\nThree", &tab, 60_000);
        assert_eq!(got.iter().map(|l| (l.provider, l.sync)).collect::<Vec<_>>(), [(Provider::YoutubeSynced, Sync::Line), (Provider::YoutubePlain, Sync::None)]);
        // A note is a stretch nobody sings over: a long one is an instrumental break.
        let lines: Vec<_> = got[0].lines.iter().map(|l| (l.start, l.dur, l.text.as_str(), l.instrumental)).collect();
        assert_eq!(lines, [(0, 18_870, "", true), (18_870, 3_980, "One", false), (22_850, 4_210, "Two", false), (30_000, 4_000, "Three", false), (34_000, 26_000, "", true)]);
    }

    /// A music video's lines mostly come without times, and a song can have no lyrics tab
    /// for the mobile app at all.
    #[test]
    fn youtube_lines_without_times_are_plain_text() {
        for tab in [youtube_tab(serde_json::json!([{"lyricLine": "One"}, {"lyricLine": "Two"}])), Value::Null] {
            let got = from_youtube("One\nTwo", &tab, 60_000);
            assert_eq!(got.iter().map(|l| (l.provider, l.sync, l.lines.len())).collect::<Vec<_>>(), [(Provider::YoutubePlain, Sync::None, 2)]);
        }
        assert!(from_youtube("", &Value::Null, 60_000).is_empty());
    }

    /// Some sped-up songs come with a longer version's times: "Hold the Drama (Sped Up)"
    /// (3JyI190CTN4) is 2:36 long, with a line at 2:50.
    #[test]
    fn youtube_times_past_the_songs_end_are_another_versions() {
        let tab = youtube_tab(serde_json::json!([cue("One", "1000", "4000"), cue("Two", "170500", "174400")]));
        let got = |song_ms| from_youtube("One\nTwo", &tab, song_ms).iter().map(|l| l.provider).collect::<Vec<_>>();
        assert_eq!(got(156_000), [Provider::YoutubePlain]);
        // The length is in whole seconds, and 0 when it isn't known.
        for song_ms in [170_000, 0] {
            assert_eq!(got(song_ms), [Provider::YoutubeSynced, Provider::YoutubePlain]);
        }
    }

    #[test]
    fn lrclib_picks_the_closest_synced_hit() {
        let hits: Vec<Value> = serde_json::from_value(serde_json::json!([
            { "duration": 200.0, "plainLyrics": "far off" },
            { "duration": 181.0, "plainLyrics": "plain only" },
            { "duration": 182.5, "syncedLyrics": "[00:01.00]synced", "plainLyrics": "synced" },
            { "duration": 180.0, "instrumental": true },
        ]))
        .unwrap();
        let got = from_lrclib(&hits, 180_000);
        assert_eq!(got.iter().map(|l| l.provider).collect::<Vec<_>>(), [Provider::LrclibSynced, Provider::LrclibPlain]);
        assert_eq!(got[0].lines.iter().find(|l| !l.instrumental).unwrap().text, "synced");
        // Nothing within 3 s: nothing, rather than another song's lyrics.
        assert!(from_lrclib(&hits, 120_000).is_empty());
    }

    #[test]
    fn speed_markers_leave_the_original_title() {
        for (title, original, edit) in [
            ("Apple Vines (Slowed Down)", "Apple Vines", SpeedEdit::Slowed),
            ("Song [SLOWED]", "Song", SpeedEdit::Slowed),
            ("Song { Slowed + Reverb }", "Song", SpeedEdit::Slowed),
            ("Song <Super Slowed>", "Song", SpeedEdit::Slowed),
            ("Song ［Sped Up］", "Song", SpeedEdit::SpedUp),
            ("Song 【Speed UP】", "Song", SpeedEdit::SpedUp),
            ("Song (Nightcore)", "Song", SpeedEdit::SpedUp),
            ("Song (Daycore)", "Song", SpeedEdit::Slowed),
            ("NIGHTCORE - Song", "Song", SpeedEdit::SpedUp),
            ("Song — DAYCORE", "Song", SpeedEdit::Slowed),
            ("Song (slowed) (2009 Remaster)", "Song (2009 Remaster)", SpeedEdit::Slowed),
        ] {
            assert_eq!(original_title(title), Some((original.to_owned(), edit)));
        }
        for title in ["Song (Reverb)", "Song (Remix)", "Song (Nightcore Remix)", "Slow", "Nightcore", "Nightcore Love", "(Slowed)"] {
            assert_eq!(original_title(title), None, "{title}");
        }
    }

    #[test]
    fn original_length_comes_from_the_largest_duration_group() {
        let hit = |title, artist, duration: Option<f64>, line| serde_json::json!({
            "trackName": title, "artistName": artist, "duration": duration, "syncedLyrics": line,
        });
        let durations = [174.0, 159.0, 159.36, 159.0, 159.386, 159.0, 159.381, 190.0, 159.0, 159.0];
        // A wrong-title hit within the cluster precedes the first real hit.
        let mut hits = vec![
            hit("Apple Vines (Paused)", "The Autocollants", Some(159.386), "[00:05.00]Wrong title"),
            hit("Apple Vines", "Other Artist", Some(159.0), "[00:05.00]Wrong artist"),
            hit("Apple Vines", "The Autocollants", None, "[00:05.00]No duration"),
        ];
        hits.extend(durations.into_iter().enumerate().map(|(i, duration)| {
            let line = if i == 1 { "[00:10.00]First sheet" } else { "[00:15.00]Other sheet" };
            hit("apple  vines", "THE AUTOCOLLANTS", Some(duration), line)
        }));
        let l = from_lrclib_original(&hits, "Apple Vines", "The Autocollants", SpeedEdit::Slowed, 167.8).unwrap();
        assert_eq!(l.provider, Provider::OriginalRetimed);
        assert_eq!(l.sync, Sync::Line);
        assert_eq!(l.lines[0].text, "First sheet");
        assert_eq!(l.lines[0].start, 10_553);
        assert_eq!(l.lines[0].end(), 167_800);
        // The 190 s outlier would fit this marker, but the original's duration doesn't.
        assert!(from_lrclib_original(&hits, "Apple Vines", "The Autocollants", SpeedEdit::SpedUp, 167.8).is_none());

        // Fractional lengths count together even when each is unique.
        let hits = [130.0, 130.0, 120.5, 120.0, 119.6].map(|d| hit("Song", "Artist", Some(d), "[00:01.00]la"));
        let l = from_lrclib_original(&hits, "Song", "Artist", SpeedEdit::Slowed, 150.0).unwrap();
        assert_eq!(l.lines[0].start, 1245);
    }

    #[test]
    fn speed_ratio_agrees_with_the_marker_and_changes_timing_enough() {
        for (edit, valid, invalid) in [
            (SpeedEdit::Slowed, [102.0, 130.0, 200.0], [80.0, 100.0, 101.9, 200.1]),
            (SpeedEdit::SpedUp, [50.0, 80.0, 98.0], [49.9, 98.1, 100.0, 120.0]),
        ] {
            for d in valid {
                assert_eq!(edit.ratio(d, 100.0), Some(d / 100.0));
            }
            for d in invalid {
                assert_eq!(edit.ratio(d, 100.0), None);
            }
        }
    }

    #[test]
    fn retiming_scales_lines_parts_and_timed_romanisation() {
        let part = |start, dur| Part { start, dur, text: "la".into(), bg: false };
        let mut lines = [
            Line { start: 1001, dur: 499, parts: vec![part(1100, 399)], timed_roman: vec![part(1099, 250)], ..Default::default() },
            Line { start: 1500, dur: 1000, instrumental: true, ..Default::default() },
        ];
        scale_timestamps(&mut lines, 1.2);
        assert_eq!((lines[0].start, lines[0].dur), (1201, 599));
        assert_eq!(lines[0].parts, vec![part(1320, 479)]);
        assert_eq!(lines[0].timed_roman, vec![part(1319, 300)]);
        assert_eq!((lines[1].start, lines[1].dur), (1800, 1200));
    }

    #[test]
    fn original_lookup_requires_a_speed_edit_without_usable_synced_lyrics() {
        let q = |title| Query { video_id: "v", title, artists: "Artist", length: 180.0 };
        let slowed = q("Song (Slowed)");
        let plain = timed(&[(0, 0, "plain", false)], Sync::None);
        let instrumental = timed(&[(1000, 8000, "", true)], Sync::Line);
        assert!(original_lookup(&slowed, &[plain, instrumental]).is_some());
        for sync in [Sync::Line, Sync::Word] {
            assert!(original_lookup(&slowed, &[timed(&[(1000, 500, "exact", false)], sync)]).is_none());
        }
        // YouTube Music's times can be the original's, and the retimed ones go before them.
        let youtube = Lyrics { provider: Provider::YoutubeSynced, ..timed(&[(1000, 500, "original's", false)], Sync::Line) };
        assert!(original_lookup(&slowed, &[youtube]).is_some());
        assert!(Provider::OriginalRetimed < Provider::YoutubeSynced);
        assert!(original_lookup(&q("Song"), &[]).is_none());
    }

    /// As LRCLIB writes it, with made-up words.
    #[test]
    fn lyricsfile_times_each_word() {
        let file = "version: '1.0'\nmetadata:\n  title: T\nlines:\n- text: la 'la\n  start_ms: 1000\n  end_ms: 2000\n  words:\n  - text: 'la '\n    start_ms: 1100\n  - text: '''la'\n    start_ms: 1500\n- text: \"do: re\"\n  start_ms: 9000\n  end_ms: 9500\n  words:\n  - text: \"do: \"\n    start_ms: 9000\n    end_ms: 9100\n  - text: re\n    start_ms: 9200\nplain: |-\n  la\n";
        let l = parse_lyricsfile(file, 12_000).unwrap();
        assert_eq!(l.iter().map(|l| (l.start, l.dur, l.text.as_str(), l.instrumental)).collect::<Vec<_>>(), [(1000, 1000, "la 'la", false), (2000, 7000, "", true), (9000, 500, "do: re", false)]);
        let parts = |i: usize| l[i].parts.iter().map(|p| (p.start, p.dur, p.text.as_str())).collect::<Vec<_>>();
        assert_eq!(parts(0), [(1100, 400, "la "), (1500, 500, "'la")]);
        assert_eq!(parts(2), [(9000, 100, "do: "), (9200, 300, "re")]);
        assert_eq!(parse_lyricsfile("lines:\n- text: |-\n    la\n", 0), None);

        // A word-timed one comes first, and the plain ones stay to choose from.
        let hits = [json!({"duration": 12.0, "syncedLyrics": "[00:01.00]la", "plainLyrics": "la"}), json!({"duration": 13.0, "hasWordSync": true, "lyricsfile": file})];
        let mut found = from_lrclib(&hits, 12_000);
        found.sort_by_key(|l| l.provider);
        assert_eq!(found.iter().map(|l| l.provider).collect::<Vec<_>>(), [Provider::LrclibWord, Provider::LrclibSynced, Provider::LrclibPlain]);
    }

    #[test]
    fn names_to_look_up() {
        assert_eq!((bare("One (feat. B) [Live]"), bare("(Intro)"), main_artist("A, B & C")), ("One", "(Intro)", "A"));
        assert_eq!(without_guests("One (feat. B) [Live]"), "One [Live]");
        assert_eq!(without_guests("One (Live)"), "One (Live)");
        assert_eq!(without_guests("孤勇者 (With B)"), "孤勇者");
    }

    #[test]
    fn ttml_times() {
        assert_eq!(ttml_time("1:02.345"), 62345);
        assert_eq!(ttml_time("12.5s"), 12500);
        assert_eq!(ttml_time("250ms"), 250);
        assert_eq!(ttml_time("01:00:01.000"), 3_601_000);
    }

    #[test]
    fn unison_credits_the_song_and_submitter() {
        let v: Value = serde_json::from_str(include_str!("testdata/unison-hey-boyyy.json")).unwrap();
        let got = from_unison(&v["data"], "asked", 180_000);
        let c = got[0].unison.as_ref().unwrap();
        assert_eq!(got[0].provider, Provider::UnisonRich);
        assert_eq!(c.song_url(), "https://unison.betterlyrics.org/song/Xk_vH2uOb2c");
        let (name, key) = c.submitter.as_ref().unwrap();
        assert_eq!(name, "boidu");
        assert_eq!(UnisonCredit::submitter_url(key), "https://unison.betterlyrics.org/curator/a80e8e35cf2d400a2d6a52abb66118690f0c81a7bfad4c4a1603d61e85ae6ea2");
        // No submitter or video id: Unison alone, linked to the song asked for.
        let bare = serde_json::json!({ "format": "plain", "lyrics": "la la" });
        let c = from_unison(&bare, "asked", 0)[0].unison.clone().unwrap();
        assert_eq!(c, UnisonCredit { video_id: "asked".into(), submitter: None });
    }

    #[test]
    fn a_whole_number_lrc_offset_is_milliseconds() {
        // The LRC tag's own unit, as `.lrc` files write it; positive shows the words sooner.
        for (off, start) in [("+500", 4500), ("-500", 5500), ("250", 4750), ("0.5", 4500)] {
            let l = parse_lrc(&format!("[offset:{off}]\n[00:05.00]Hello\n[00:07.00]World"), 10_000);
            assert_eq!(l[0].start, start, "{off}");
        }
    }

    #[test]
    fn an_absurd_lrc_offset_saturates_instead_of_overflowing() {
        for off in ["+99999999999", "-99999999999", "1e300", "-inf"] {
            let l = parse_lrc(&format!("[offset:{off}]\n[00:01.00]<00:01.00>one <00:01.50>two\n[00:05.00]three"), 10_000);
            assert_eq!(l.len(), 2, "{off}");
        }
        let early = parse_lrc("[offset:+99999999999]\n[00:01.00]one", 10_000);
        assert_eq!(early[0].start, 1000 - i32::MAX);
        let late = parse_lrc("[offset:-99999999999]\n[00:01.00]one", 10_000);
        assert_eq!(late[0].start, i32::MAX);
    }
}
