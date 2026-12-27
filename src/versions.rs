//! A song and its music video: which goes with which, and the video's picture among the
//! streams YouTube gives.
//!
//! Adapted from ytm-rs (`ytm.rs`), GPL-3.0.

use serde_json::Value;

use crate::pages;
use crate::yt::{Track, arr, between};

/// The other version of a track: a song's music video, or a music video's song.
#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub track: Track,
    /// Its place at the track's start, in seconds: later for an intro before the song,
    /// earlier for a song that opens with what the video cut. 0 when not known.
    pub offset: f64,
}

/// A music video's moving picture, without its sound.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Film {
    pub url: String,
    /// The browser its address was made for.
    pub agent: Option<&'static str>,
}

/// The sort of upload an item plays, in the first of these parts that says.
fn sort<'a>(parts: &[&'a Value]) -> Option<&'a str> {
    fn find(v: &Value) -> Option<&str> {
        match v {
            Value::Object(m) => m.get("musicVideoType").and_then(Value::as_str).or_else(|| m.values().find_map(find)),
            Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    parts.iter().find_map(|p| find(p)).and_then(|s| s.strip_prefix("MUSIC_VIDEO_TYPE_"))
}

/// Whether an item has a moving picture, and whether it's a song's official music video.
pub fn moving(parts: &[&Value]) -> (bool, bool) {
    let sort = sort(parts);
    (matches!(sort, Some("OMV" | "UGC" | "OFFICIAL_SOURCE_MUSIC")), sort == Some("OMV"))
}

/// What YouTube itself pairs with `t` (for Premium accounts only), from its answer about what
/// plays after it: a song's music video, or a music video's song.
pub fn paired(v: &Value, t: &Track) -> Option<Version> {
    pages::panel(v)
        .iter()
        .map(|i| &i["playlistPanelVideoWrapperRenderer"])
        .filter(|w| w["primaryRenderer"]["playlistPanelVideoRenderer"]["videoId"] == t.id.as_str())
        .flat_map(|w| arr(&w["counterpart"]))
        .find_map(|c| {
            let track = pages::panel_song(&c["counterpartRenderer"]["playlistPanelVideoRenderer"])?;
            // The pair lines the two up: this far into the one is that far into the other.
            let seg = &c["segmentMap"]["segment"][0];
            let ms = |key: &str| seg[key].as_str().and_then(|n| n.parse::<f64>().ok());
            let offset = ms("counterpartVideoStartTimeMilliseconds").zip(ms("primaryVideoStartTimeMilliseconds")).map_or(0.0, |(other, own)| (other - own) / 1000.0);
            (track.video != t.video && (track.official || t.official)).then_some(Version { track, offset })
        })
}

/// What to search for to find `t`'s other version.
pub fn query(t: &Track) -> Option<String> {
    let artist = credits(&t.artists).into_iter().next()?;
    let title = if t.video { without_artist(&song_title(&t.title), &t.artists) } else { t.title.clone() };
    Some(format!("{artist} {title}"))
}

/// A song among the first few found only: further down, a match is more likely another
/// recording. A video anywhere: YouTube lists many a listener's upload before the official one.
pub fn sure(t: &Track, found: Vec<Track>) -> Option<Version> {
    let fits = |h: &Track| if t.video { same_song(t, h) } else { h.official && same_song(h, t) };
    let look_at = if t.video { 5 } else { found.len() };
    // One with only the words moving goes after the real one.
    let still = |h: &Track| words(&h.title).split(' ').any(|w| ["lyric", "lyrics", "audio", "visualizer", "visualiser"].contains(&w));
    found.into_iter().take(look_at).filter(fits).min_by_key(still).map(|track| Version { track, offset: 0.0 })
}

/// Whether `song` is the song of the music video `video`: the same title once the video's own
/// markings are off, the same kind of recording (no live, remix, cover, clean… on one side
/// only), everyone on the video credited on the song, and a length that fits. A video can run
/// longer (an intro, a skit), and often shorter: many are cut down from the song.
fn same_song(video: &Track, song: &Track) -> bool {
    let title = without_artist(&song_title(&video.title), &video.artists);
    let (base, name) = (base_title(&title), base_title(&song.title));
    // "SB19 'GENTO' Music Video": the artist, with nothing between.
    let led = || credits(&video.artists).iter().any(|a| base.strip_prefix(a.as_str()).is_some_and(|rest| rest.strip_prefix(' ') == Some(&name)));
    let fits = match (video.duration, song.duration) {
        (Some(v), Some(s)) => s + 30.max(v / 5) >= v && s <= v * 2,
        _ => false,
    };
    let (theirs, own) = (credits(&video.artists), credits(&song.artists));
    !song.video
        && !name.is_empty()
        && (base == name || led())
        // The whole title: "Song | Acoustic Version" says what the cut-off part is.
        && variants(&video.title) == variants(&song.title)
        && qualifiers_agree(&title, &song.title)
        && !theirs.is_empty()
        && theirs.iter().all(|a| own.contains(a))
        && fits
}

/// Everyone named in a line of artists. Bands with an "&" come apart the same way on both sides.
fn credits(artists: &str) -> Vec<String> {
    let separated = [" | ", " & ", ", ", " x ", " feat. ", " ft. ", " and ", " with "].iter().fold(artists.to_lowercase(), |s, sep| s.replace(sep, "\n"));
    separated.lines().map(words).filter(|w| !w.is_empty()).collect()
}

/// Bracketed parts on one title only must be ones that don't change the recording: a
/// featured artist, where it's from, a remaster. "(Clean)" against "(Explicit)" or
/// "(7" Mix)" on one side only: not sure enough.
fn qualifiers_agree(a: &str, b: &str) -> bool {
    let harmless = |q: &String| {
        let w: Vec<&str> = q.split(' ').collect();
        // A guest as other languages credit one too ("avec Justice", "con Bad Bunny").
        matches!(w.first(), Some(&("feat" | "ft" | "featuring" | "with" | "from" | "avec" | "con" | "mit" | "com")))
            || w.iter().any(|w| w.starts_with("remaster"))
            || w.iter().all(|w| w.bytes().all(|c| c.is_ascii_digit()))
    };
    let (qa, qb) = (split_brackets(a).1, split_brackets(b).1);
    qa.iter().filter(|q| !qb.contains(q)).chain(qb.iter().filter(|q| !qa.contains(q))).all(harmless)
}

/// A title outside its brackets, and the words of each bracketed part.
fn split_brackets(title: &str) -> (String, Vec<String>) {
    let (mut outside, mut parts) = (String::new(), Vec::new());
    let (mut depth, mut part) = (0u32, String::new());
    for c in title.chars() {
        match c {
            '(' | '[' => {
                if depth == 0 {
                    part.clear();
                }
                depth += 1;
            }
            ')' | ']' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    parts.push(words(&part));
                }
            }
            _ if depth > 0 => part.push(c),
            _ => outside.push(c),
        }
    }
    (outside, parts)
}

fn base_title(title: &str) -> String {
    words(&split_brackets(title).0)
}

/// A title without the "Artist - " some music videos lead with.
fn without_artist(title: &str, artists: &str) -> String {
    let Some((lead, rest)) = title.split_once(" - ") else { return title.to_owned() };
    let lead = words(lead);
    if !rest.trim().is_empty() && (credits(artists).contains(&lead) || words(artists) == lead) { rest.trim().to_owned() } else { title.to_owned() }
}

/// A music video's title without what marks it as a video: "(Official Video)", "[4K]",
/// "| Lyric Video", "Official Music Video" at the end.
fn song_title(title: &str) -> String {
    const VIDEO_WORDS: &[&str] = &[
        "official", "video", "music", "lyric", "lyrics", "lyrical", "audio", "visualizer", "visualiser", "hd", "4k", "hq", "mv", "clip", "videoclip",
        "officiel", "full", "song", "with",
    ];
    const TRAILING: &[&str] = &["official music video", "official lyric video", "official video", "official audio", "official visualizer", "official mv", "music video", "lyric video", "lyrical video", "video song", "full video", " mv", " m/v"];
    // Bracketed parts only about the video ("(Remix Official Video)" says more: it stays).
    let mut out = String::new();
    let mut rest = title.split(" | ").next().unwrap_or(title);
    while let Some(open) = rest.find(['(', '[']) {
        let close = if rest[open..].starts_with('(') { ')' } else { ']' };
        let Some(len) = rest[open..].find(close) else { break };
        out.push_str(&rest[..open]);
        if !words(&rest[open + 1..open + len]).split(' ').all(|w| VIDEO_WORDS.contains(&w)) {
            out.push_str(&rest[open..=open + len]);
        }
        rest = &rest[open + len + 1..];
    }
    out.push_str(rest);
    let mut t = out.trim().to_owned();
    loop {
        let ends_with = |p: &&&str| t.len() >= p.len() && t.is_char_boundary(t.len() - p.len()) && t[t.len() - p.len()..].eq_ignore_ascii_case(p);
        let Some(cut) = TRAILING.iter().find(ends_with).map(|p| t.len() - p.len()) else { break };
        let shorter = t[..cut].trim_end_matches(|c: char| c.is_whitespace() || "-–|:\"'".contains(c)).to_owned();
        if shorter.is_empty() {
            break;
        }
        t = shorter;
    }
    t
}

/// Words that make a recording something other than the song itself.
fn variants(title: &str) -> Vec<String> {
    const VARIANTS: &[&str] = &[
        "live", "acoustic", "remix", "remixed", "cover", "instrumental", "karaoke", "sped", "slowed", "reverb", "nightcore", "8d", "demo",
        "unplugged", "orchestral", "extended", "version", "mashup", "rehearsal", "edit", "mix", "rework", "bootleg",
    ];
    let mut found: Vec<String> = words(title).split(' ').filter(|w| VARIANTS.contains(w)).map(str::to_owned).collect();
    found.sort();
    found.dedup();
    found
}

/// Lowercase words, punctuation dropped ("Don't" = "dont").
fn words(s: &str) -> String {
    let kept: String = s.to_lowercase().chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The picture in an HLS master playlist at `height`, or as close below it as there is.
pub fn hls_film(master: &str, height: u32) -> Option<String> {
    let lines: Vec<&str> = master.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let sizes = lines.windows(2).filter_map(|w| {
        let about = w[0].strip_prefix("#EXT-X-STREAM-INF:").filter(|a| a.contains("avc1"))?;
        let about = format!("{about},");
        let (wide, high) = between(&about, "RESOLUTION=", ",")?.split_once('x')?;
        let rate = between(&about, "FRAME-RATE=", ",").and_then(|r| r.parse::<f32>().ok()).unwrap_or(30.0);
        // An upright video goes by its width, as YouTube counts.
        Some((wide.parse::<u32>().ok()?.min(high.parse().ok()?), rate, w[1]))
    });
    best(sizes, height).map(str::to_owned)
}

/// The same among a player answer's files.
pub fn file_film(formats: &[Value], height: u32) -> Option<&Value> {
    let sizes = formats.iter().filter(|f| f["mimeType"].as_str().is_some_and(|m| m.starts_with("video/mp4") && m.contains("avc1")) && f["drmFamilies"].is_null()).filter_map(|f| {
        let side = f["width"].as_u64()?.min(f["height"].as_u64()?) as u32;
        Some((side, f["fps"].as_f64().unwrap_or(30.0) as f32, f))
    });
    best(sizes, height)
}

/// By height, then no smoother than the screens are drawn; the smallest when all are larger.
fn best<T>(sizes: impl Iterator<Item = (u32, f32, T)>, height: u32) -> Option<T> {
    let rank = |(side, rate, _): &(u32, f32, T)| (*side <= height, if *side <= height { i64::from(*side) } else { -i64::from(*side) }, *rate <= 31.0);
    sizes.max_by_key(rank).map(|(.., t)| t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn track(title: &str, artists: &str, duration: u32, video: bool) -> Track {
        Track { id: title.into(), title: title.into(), artists: artists.into(), duration: Some(duration), video, official: video, ..Default::default() }
    }

    #[test]
    fn only_a_sure_match_is_the_songs_video() {
        let song = track("One More Time", "Daft Punk", 321, false);
        for (title, artists, length, sure_one) in [
            ("Daft Punk - One More Time (Official Video)", "Daft Punk", 322, true),
            ("One More Time [Official HD Video]", "Daft Punk", 240, true),
            ("Daft Punk 'One More Time' Official MV", "Daft Punk", 322, true),
            ("One More Time (Live)", "Daft Punk", 321, false),
            ("One More Time", "Someone Else", 321, false),
            ("One More Time (Remix Official Video)", "Daft Punk", 321, false),
            ("One More Time", "Daft Punk", 900, false),
            ("Aerodynamic", "Daft Punk", 321, false),
        ] {
            assert_eq!(sure(&song, vec![track(title, artists, length, true)]).is_some(), sure_one, "{title}");
        }
        let two = vec![track("One More Time (Lyrics)", "Daft Punk", 321, true), track("One More Time", "Daft Punk", 322, true)];
        assert_eq!(sure(&song, two).unwrap().track.title, "One More Time");
        // A listener's own upload isn't the official one.
        assert!(sure(&song, vec![Track { official: false, ..track("One More Time", "Daft Punk", 321, true) }]).is_none());
        // The other way round, and with everyone credited.
        let video = track("Get Lucky (Live) (Official Video)", "Daft Punk", 250, true);
        assert!(sure(&video, vec![track("Get Lucky", "Daft Punk", 250, false)]).is_none());
        let video = track("Levitating (Official Music Video)", "Dua Lipa & DaBaby", 230, true);
        assert!(sure(&video, vec![track("Levitating (feat. DaBaby)", "Dua Lipa, DaBaby", 203, false)]).is_some());
        assert!(sure(&video, vec![track("Levitating", "Dua Lipa", 203, false)]).is_none());
        assert_eq!(query(&video).as_deref(), Some("dua lipa Levitating"));
    }

    #[test]
    fn a_pair_says_how_it_lines_up() {
        let watch = |sort: &str| json!({"watchEndpoint": {"watchEndpointMusicSupportedConfigs": {"watchEndpointMusicConfig": {"musicVideoType": format!("MUSIC_VIDEO_TYPE_{sort}")}}}});
        let item = |id: &str, sort: &str| json!({"playlistPanelVideoRenderer": {"videoId": id, "title": {"runs": [{"text": id}]}, "navigationEndpoint": watch(sort)}});
        let segment = json!({"segment": [{"primaryVideoStartTimeMilliseconds": "0", "counterpartVideoStartTimeMilliseconds": "12500"}]});
        let counterpart = json!([{"counterpartRenderer": item("video", "OMV"), "segmentMap": segment}]);
        let row = json!({"playlistPanelVideoWrapperRenderer": {"primaryRenderer": item("song", "ATV"), "counterpart": counterpart}});
        let v = json!({"contents": {"singleColumnMusicWatchNextResultsRenderer": {"tabbedRenderer": {"watchNextTabbedResultsRenderer": {"tabs": [{"tabRenderer": {"content": {"musicQueueRenderer": {"content": {"playlistPanelRenderer": {"contents": [row]}}}}}}]}}}}});
        let song = track("song", "", 1, false);
        let found = paired(&v, &song).unwrap();
        assert!(found.track.id == "video" && found.track.official && found.offset == 12.5, "{found:?}");
        assert_eq!(paired(&v, &track("other", "", 1, false)), None);
        assert_eq!(paired(&Value::Null, &song), None);
    }

    #[test]
    fn picks_the_picture_at_or_below_the_quality() {
        let variant = |size: &str, rate: &str, codec: &str| format!("#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"{codec},mp4a.40.2\",RESOLUTION={size},FRAME-RATE={rate},AUDIO=\"234\"\nhttps://a/{size}/{rate}/{codec}\n");
        let master = ["#EXTM3U\n".to_owned(), variant("640x360", "25", "avc1.4D401E"), variant("1280x720", "50", "avc1.4D4020"), variant("1280x720", "25", "avc1.4D401F"), variant("1920x1080", "25", "avc1.640028"), variant("1280x720", "25", "vp09.00")].concat();
        assert_eq!(hls_film(&master, 720).as_deref(), Some("https://a/1280x720/25/avc1.4D401F"));
        assert_eq!(hls_film(&master, 480).as_deref(), Some("https://a/640x360/25/avc1.4D401E"));
        assert_eq!(hls_film(&master, 1080).as_deref(), Some("https://a/1920x1080/25/avc1.640028"));
        assert_eq!(hls_film(&master, 144).as_deref(), Some("https://a/640x360/25/avc1.4D401E"));
        assert_eq!(hls_film("#EXTM3U", 720), None);
        let file = |w: u32, h: u32, mime: &str| json!({"width": w, "height": h, "mimeType": mime});
        let files = [file(1080, 1920, "video/mp4; codecs=\"avc1.6\""), file(720, 1280, "video/mp4; codecs=\"avc1.4\""), file(720, 1280, "video/webm; codecs=\"vp9\""), json!({"mimeType": "audio/mp4"})];
        assert_eq!(file_film(&files, 720), Some(&files[1]));
    }
}
