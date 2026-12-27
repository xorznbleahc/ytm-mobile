//! A song's words, and when each line is sung.
//!
//! Adapted from ytm-rs (`lyrics.rs`), GPL-3.0. Of its sources, the two that need no server
//! of Aeri's: YouTube Music's own lyrics and LRCLIB.

use serde_json::Value;

use crate::yt::arr;

/// How far LRCLIB's song may be from this one in length: names alone could be a cover's.
const SAME_SONG: f64 = 3.0;
/// Shorter stretches nobody sings over aren't shown.
const PAUSE: f64 = 5.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Seconds into the song; 0 in lyrics without times.
    pub start: f64,
    /// Empty while nobody sings, or between verses.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lyrics {
    pub lines: Vec<Line>,
    pub synced: bool,
    pub source: &'static str,
}

impl Lyrics {
    /// `None` when there's nothing to sing.
    fn new(source: &'static str, synced: bool, mut lines: Vec<Line>) -> Option<Self> {
        for l in &mut lines {
            l.text = l.text.trim().trim_matches('♪').trim().to_owned();
        }
        lines.sort_by(|a, b| a.start.total_cmp(&b.start));
        lines.dedup_by(|b, a| a.text.is_empty() && b.text.is_empty());
        if synced {
            let next: Vec<f64> = lines.iter().skip(1).map(|l| l.start).chain([f64::MAX]).collect();
            let mut next = next.into_iter();
            lines.retain(|l| next.next().is_some_and(|n| !l.text.is_empty() || n - l.start > PAUSE));
        } else {
            let sung = |l: &Line| !l.text.is_empty();
            lines.truncate(lines.iter().rposition(sung).map_or(0, |i| i + 1));
            lines.drain(..lines.iter().position(sung).unwrap_or(0));
        }
        lines.iter().any(|l| !l.text.is_empty()).then_some(Self { lines, synced, source })
    }

    /// The line sung at `position`; `None` before the first.
    pub fn at(&self, position: f64) -> Option<usize> {
        self.lines.partition_point(|l| l.start <= position).checked_sub(1)
    }
}

/// The first with times, else the first.
pub fn best(mut found: Vec<Lyrics>) -> Option<Lyrics> {
    let i = found.iter().position(|l| l.synced).unwrap_or(0);
    (i < found.len()).then(|| found.swap_remove(i))
}

/// YouTube Music's: the Lyrics tab's web `page`, and the mobile app's with times.
pub fn from_youtube(page: &Value, timed: &Value, length: f64) -> Vec<Lyrics> {
    const SOURCE: &str = "YouTube Music";
    let lines = arr(&timed["contents"]["elementRenderer"]["newElement"]["type"]["componentType"]["model"]["timedLyricsModel"]["lyricsData"]["timedLyricsData"]);
    let line = |l: &Value| Some(Line { start: l["cueRange"]["startTimeMilliseconds"].as_str()?.parse::<f64>().ok()? / 1000.0, text: l["lyricLine"].as_str()?.to_owned() });
    // Times past the song's end are another version's, as some sped-up songs have.
    let synced = lines.iter().map(line).collect::<Option<Vec<_>>>().filter(|lines| lines.iter().all(|l| l.start < length + 1.0));
    let text: String = arr(&page["contents"]["sectionListRenderer"]["contents"])
        .iter()
        .flat_map(|s| arr(&s["musicDescriptionShelfRenderer"]["description"]["runs"]))
        .filter_map(|r| r["text"].as_str())
        .collect();
    synced.and_then(|lines| Lyrics::new(SOURCE, true, lines)).into_iter().chain(Lyrics::new(SOURCE, false, plain(&text))).collect()
}

/// The closest of LRCLIB's songs in length, one with times first.
pub fn from_lrclib(hits: &Value, length: f64) -> Vec<Lyrics> {
    const SOURCE: &str = "LRCLIB";
    let off = |h: &Value| h["duration"].as_f64().map_or(f64::MAX, |d| (d - length).abs());
    let text = |h: &Value, key: &str| h[key].as_str().unwrap_or_default().trim().to_owned();
    let same = arr(hits).iter().filter(|h| off(h) <= SAME_SONG);
    let Some(best) = same.min_by(|a, b| text(a, "syncedLyrics").is_empty().cmp(&text(b, "syncedLyrics").is_empty()).then(off(a).total_cmp(&off(b)))) else { return vec![] };
    [Lyrics::new(SOURCE, true, lrc(&text(best, "syncedLyrics"))), Lyrics::new(SOURCE, false, plain(&text(best, "plainLyrics")))].into_iter().flatten().collect()
}

/// What LRCLIB is asked for: "Song (feat. B) [Live]" by "A & B" is "Song" by "A".
pub fn bare<'a>(title: &'a str, artists: &'a str) -> (&'a str, &'a str) {
    let until = |s: &'a str, ends: &[&str]| ends.iter().filter_map(|e| s.find(e)).min().map_or(s, |i| &s[..i]).trim();
    (until(title, &[" (", " ["]), until(artists, &[", ", " & ", " • "]))
}

fn plain(text: &str) -> Vec<Line> {
    text.lines().map(|l| Line { start: 0.0, text: l.to_owned() }).collect()
}

/// An LRC file's lines: `[01:02.30]words`, with several times for a line that's sung again.
/// The times words have of their own in some files are left out.
fn lrc(text: &str) -> Vec<Line> {
    let (mut lines, mut offset) = (Vec::new(), 0.0);
    for line in text.lines() {
        let (mut rest, mut starts) = (line.trim(), Vec::new());
        while let Some((tag, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            if let Some(start) = seconds(tag) {
                starts.push(start);
            } else if let Some(ms) = tag.strip_prefix("offset:").and_then(|o| o.trim().parse::<i32>().ok()) {
                offset = f64::from(ms) / 1000.0;
            } else {
                break;
            }
            rest = after.trim_start();
        }
        let mut words = String::new();
        while let Some((before, after)) = rest.split_once('<') {
            words += before;
            rest = match after.split_once('>') {
                Some((tag, after)) if seconds(tag).is_some() => after,
                _ => {
                    words.push('<');
                    after
                }
            };
        }
        words += rest;
        lines.extend(starts.into_iter().map(|start| Line { start, text: words.clone() }));
    }
    for l in &mut lines {
        l.start = (l.start - offset).max(0.0);
    }
    lines
}

/// "01:02.30" → 62.3
fn seconds(tag: &str) -> Option<f64> {
    let (minutes, seconds) = tag.split_once(':')?;
    let seconds: f64 = seconds.parse().ok().filter(|s| (0.0..60.0).contains(s))?;
    Some(f64::from(minutes.parse::<u16>().ok()?) * 60.0 + seconds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(start: f64, text: &str) -> Line {
        Line { start, text: text.into() }
    }

    #[test]
    fn reads_lrc() {
        let text = "[ar:Someone]\n[offset:500]\n[00:10.50]One <3\n[00:20.50] <00:20.50>Two <00:21.00>words\n[00:22.50]\n[00:23.50]Three\n[00:30.50]\n[00:31.50]♪\n[01:00.50][00:40.50]Again\n[Chorus]\nno time";
        let l = Lyrics::new("", true, lrc(text)).unwrap();
        assert_eq!(l.lines, [line(10.0, "One <3"), line(20.0, "Two words"), line(23.0, "Three"), line(30.0, ""), line(40.0, "Again"), line(60.0, "Again")]);
        assert_eq!([0.0, 10.0, 39.9, 500.0].map(|t| l.at(t)), [None, Some(0), Some(3), Some(5)]);
        assert_eq!(Lyrics::new("", true, lrc("[00:01.00]\n[nan:nan]x\n[00:nan]x")), None);
    }

    #[test]
    fn picks_the_same_song_with_times() {
        let hits = json!([
            {"duration": 200.0, "plainLyrics": "\nplain\n\nwords\n"},
            {"duration": 202.0, "syncedLyrics": "[00:01.00]synced", "plainLyrics": "synced"},
            {"duration": 260.0, "syncedLyrics": "[00:01.00]a cover"},
        ]);
        let found = best(from_lrclib(&hits, 200.0)).unwrap();
        assert!(found.synced && found.lines == [line(1.0, "synced")]);
        let only = best(from_lrclib(&json!([hits[0]]), 200.0)).unwrap();
        assert!(!only.synced && only.lines == [line(0.0, "plain"), line(0.0, ""), line(0.0, "words")]);
        assert_eq!(best(from_lrclib(&hits, 100.0)), None);
        assert_eq!(bare("One (feat. B) [Live]", "A, B & C"), ("One", "A"));
        assert_eq!(bare("(Intro)", "A"), ("(Intro)", "A"));
    }

    #[test]
    fn drops_another_versions_times() {
        let cue = |ms: &str| json!({"lyricLine": "la", "cueRange": {"startTimeMilliseconds": ms}});
        let timed = json!({"contents": {"elementRenderer": {"newElement": {"type": {"componentType": {"model": {"timedLyricsModel": {"lyricsData": {"timedLyricsData": [cue("1000"), cue("90000")]}}}}}}}}});
        assert!(from_youtube(&Value::Null, &timed, 95.0)[0].synced);
        assert!(from_youtube(&Value::Null, &timed, 60.0).is_empty());
    }
}
