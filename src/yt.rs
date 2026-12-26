//! Song search and streams from YouTube Music, signed out.
//!
//! Adapted from ytm-rs (`ytmapi.rs`, `ytm.rs`, `innertube.rs`, `model.rs`), GPL-3.0,
//! https://github.com/grapedjuice/ytm-rs. Its notes on YouTube's behavior still apply:
//! the visionOS client gets plain URLs that need no signature or PO token.

use std::time::Duration;

use anyhow::Context;
use serde_json::{Value, json};

const ORIGIN: &str = "https://music.youtube.com";
pub const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
/// Accepts YouTube's cookie consent, so signed-out requests get content, not a consent page.
const CONSENT: &str = "SOCS=CAISAiAD";
/// The search chip "Songs" on music.youtube.com.
const SONGS: &str = "EgWKAQIIAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D";
const VISIONOS_VERSION: &str = "1.02";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artists: String,
    pub album: Option<String>,
    /// Seconds.
    pub duration: Option<u32>,
    pub cover: Option<String>,
}

#[derive(Clone)]
struct Web {
    version: String,
    visitor: String,
}

pub struct Api {
    http: reqwest::Client,
    web: tokio::sync::Mutex<Option<Web>>,
}

impl Api {
    pub fn new() -> anyhow::Result<Self> {
        let http = reqwest::Client::builder().user_agent(UA).connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(20)).build()?;
        Ok(Self { http, web: Default::default() })
    }

    /// The client version and visitor ID from music.youtube.com, read once a run or when
    /// `fresh` (YouTube refused the ones there were).
    async fn web(&self, fresh: bool) -> anyhow::Result<Web> {
        let mut slot = self.web.lock().await;
        if let Some(w) = slot.as_ref().filter(|_| !fresh) {
            return Ok(w.clone());
        }
        let html = self.http.get(ORIGIN).header("Cookie", CONSENT).header("Accept-Language", "en").send().await?.error_for_status()?.text().await?;
        let web = Web {
            version: between(&html, "\"INNERTUBE_CLIENT_VERSION\":\"", "\"").context("YouTube Music sent an unexpected page")?.to_owned(),
            visitor: between(&html, "\"VISITOR_DATA\":\"", "\"").context("YouTube Music gave no visitor ID")?.to_owned(),
        };
        *slot = Some(web.clone());
        Ok(web)
    }

    pub async fn search(&self, query: &str) -> anyhow::Result<Vec<Track>> {
        match self.search_once(query, false).await {
            // YouTube refuses the odd request at random; a fresh visitor ID settles the rest.
            Err(e) => {
                log::warn!("search: {e:#}; trying again");
                self.search_once(query, true).await
            }
            ok => ok,
        }
    }

    async fn search_once(&self, query: &str, fresh: bool) -> anyhow::Result<Vec<Track>> {
        let web = self.web(fresh).await?;
        let body = json!({
            "context": {"client": {"clientName": "WEB_REMIX", "clientVersion": web.version, "hl": "en", "gl": "US", "visitorData": web.visitor}},
            "query": query,
            "params": SONGS,
        });
        let answer: Value = self
            .http
            .post(format!("{ORIGIN}/youtubei/v1/search?prettyPrint=false"))
            .header("Origin", ORIGIN)
            .header("Referer", ORIGIN)
            .header("Cookie", CONSENT)
            .header("X-YouTube-Client-Name", "67")
            .header("X-YouTube-Client-Version", &web.version)
            .header("X-Goog-Visitor-Id", &web.visitor)
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(parse_search(&answer))
    }

    /// Where a song plays from: its HLS audio playlist (AAC, in the packed form Apple's
    /// player takes), or the plain AAC file when it has no playlist.
    pub async fn stream(&self, id: &str) -> anyhow::Result<String> {
        // For `ios/try.sh`: YouTube takes GitHub's servers for bots and gives them no songs.
        if let Ok(url) = std::env::var("YTM_TEST_STREAM") {
            return Ok(url);
        }
        match self.stream_once(id, false).await {
            Err(e) => {
                log::warn!("stream {id}: {e:#}; trying again");
                self.stream_once(id, true).await
            }
            ok => ok,
        }
    }

    async fn stream_once(&self, id: &str, fresh: bool) -> anyhow::Result<String> {
        let visitor = self.web(fresh).await?.visitor;
        let body = json!({
            "context": {"client": {
                "clientName": "VISIONOS", "clientVersion": VISIONOS_VERSION,
                "deviceMake": "Apple", "deviceModel": "RealityDevice17,1",
                "userAgent": UA, "osName": "visionOS", "osVersion": "26.5.23O471",
                "hl": "en", "gl": "US", "visitorData": visitor,
            }},
            "videoId": id,
            "contentCheckOk": true,
            "racyCheckOk": true,
        });
        let answer: Value = self
            .http
            .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .header("X-YouTube-Client-Name", "101")
            .header("X-YouTube-Client-Version", VISIONOS_VERSION)
            .header("X-Goog-Visitor-Id", &visitor)
            .header("Origin", "https://www.youtube.com")
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let status = &answer["playabilityStatus"];
        anyhow::ensure!(status["status"] == "OK", "{}", status["reason"].as_str().unwrap_or("YouTube won't play this song"));
        let streams = &answer["streamingData"];
        if let Some(master) = streams["hlsManifestUrl"].as_str() {
            let master = self.http.get(master).send().await?.error_for_status()?.text().await?;
            if let Some(url) = hls_audio(&master) {
                return Ok(url);
            }
        }
        arr(&streams["adaptiveFormats"]).iter().find(|f| f["itag"] == 140).and_then(|f| f["url"].as_str()).map(str::to_owned).context("YouTube gave no audio for this song")
    }

    pub async fn image(&self, url: &str) -> anyhow::Result<Vec<u8>> {
        Ok(self.http.get(url).send().await?.error_for_status()?.bytes().await?.to_vec())
    }
}

/// The AAC-LC audio (group 234) in an HLS master playlist.
fn hls_audio(master: &str) -> Option<String> {
    let line = master.lines().find(|l| l.starts_with("#EXT-X-MEDIA:") && l.contains("TYPE=AUDIO") && l.contains("GROUP-ID=\"234\"") && l.contains("URI=\""))?;
    between(line, "URI=\"", "\"").map(str::to_owned)
}

fn parse_search(v: &Value) -> Vec<Track> {
    arr(&v["contents"]["tabbedSearchResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"])
        .iter()
        .flat_map(|s| arr(&s["musicShelfRenderer"]["contents"]))
        .filter_map(|i| song(&i["musicResponsiveListItemRenderer"]))
        .collect()
}

fn song(r: &Value) -> Option<Track> {
    let runs = |i: usize| arr(&r["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"]);
    let title: String = runs(0).iter().filter_map(|r| r["text"].as_str()).collect();
    let id = r["playlistItemData"]["videoId"].as_str()?.to_owned();
    // The second column: "Artist & Artist • Album • 3:22".
    let line: String = runs(1).iter().filter_map(|r| r["text"].as_str()).collect();
    let mut parts: Vec<&str> = line.split(" • ").map(str::trim).filter(|p| !p.is_empty() && *p != "Song").collect();
    let duration = parts.last().and_then(|p| seconds(p));
    if duration.is_some() {
        parts.pop();
    }
    let cover = arr(&r["thumbnail"]["musicThumbnailRenderer"]["thumbnail"]["thumbnails"]).last().and_then(|t| t["url"].as_str()).map(str::to_owned);
    (!title.is_empty()).then(|| Track { id, title, artists: parts.first().map(|s| s.to_string()).unwrap_or_default(), album: parts.get(1).map(|s| s.to_string()), duration, cover })
}

/// "3:22" → 202.
fn seconds(s: &str) -> Option<u32> {
    s.contains(':').then(|| s.split(':').try_fold(0u32, |acc, p| acc.checked_mul(60)?.checked_add(p.parse().ok()?))).flatten()
}

/// A cover at `px` square: Google's image host takes the size in the address.
pub fn sized(url: &str, px: u32) -> String {
    match url.rfind('=') {
        Some(i) if url.contains("googleusercontent.com") || url.contains("ggpht.com") => format!("{}=w{px}-h{px}-l90-rj", &url[..i]),
        _ => url.to_owned(),
    }
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let j = s[i..].find(end)?;
    Some(&s[i..i + j])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_song_row() {
        let runs = |t: &[&str]| json!({"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": t.iter().map(|t| json!({"text": t})).collect::<Vec<_>>()}}});
        let row = json!({"playlistItemData": {"videoId": "abc"}, "flexColumns": [runs(&["Title"]), runs(&["A", " & ", "B", " • ", "Album", " • ", "3:22"])]});
        let t = song(&row).unwrap();
        assert_eq!((t.title.as_str(), t.artists.as_str(), t.album.as_deref(), t.duration), ("Title", "A & B", Some("Album"), Some(202)));
        assert_eq!(song(&json!({})), None);
    }

    #[test]
    fn times_and_cover_sizes() {
        assert_eq!((seconds("1:02:03"), seconds("Album: x"), seconds("99")), (Some(3723), None, None));
        assert_eq!(sized("https://lh3.googleusercontent.com/x=w60-h60-l90-rj", 544), "https://lh3.googleusercontent.com/x=w544-h544-l90-rj");
        assert_eq!(sized("https://i.ytimg.com/vi/x/default.jpg?a=b", 544), "https://i.ytimg.com/vi/x/default.jpg?a=b");
    }

    #[test]
    fn picks_the_aac_lc_playlist() {
        let master = "#EXTM3U\n#EXT-X-MEDIA:URI=\"https://a/233\",TYPE=AUDIO,GROUP-ID=\"233\"\n#EXT-X-MEDIA:URI=\"https://a/234\",TYPE=AUDIO,GROUP-ID=\"234\"\n";
        assert_eq!(hls_audio(master).as_deref(), Some("https://a/234"));
        assert_eq!(hls_audio("#EXTM3U"), None);
    }

    /// Asks YouTube itself: `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn finds_and_opens_a_real_song() {
        let api = Api::new().unwrap();
        let songs = api.search("daft punk one more time").await.unwrap();
        assert!(songs.len() > 5 && songs[0].duration.is_some() && songs[0].cover.is_some(), "{songs:?}");
        let playlist = String::from_utf8(api.image(&api.stream(&songs[0].id).await.unwrap()).await.unwrap()).unwrap();
        let segment = playlist.lines().find(|l| l.starts_with("https://")).unwrap();
        assert!(playlist.starts_with("#EXTM3U") && api.image(segment).await.unwrap().starts_with(b"ID3"));
    }
}
