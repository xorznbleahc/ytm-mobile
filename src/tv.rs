//! A song's stream asked for as YouTube's TV app, signed in: for accounts without Premium.
//!
//! Adapted from ytm-rs (`tv.rs`, `webmusic.rs`), GPL-3.0. Its answers come with the ads the
//! TV app would play first, and YouTube holds the song back until those would be over.

use std::time::Duration;

use anyhow::Context;
use reqwest::Url;
use serde_json::{Value, json};

use crate::account::{Session, set_cookies};
use crate::jsc::Player;
use crate::versions::{Film, file_film};
use crate::yt::{Source, arr, loudness};

const ORIGIN: &str = "https://www.youtube.com";
const VERSION: &str = "5.20260707";
/// A 30 s ad, and some.
const LONGEST_WAIT: f64 = 45.0;

/// The TVs asked in turn: the next when one is answered with nothing to play.
const TVS: [(&str, &[(&str, &str)]); 2] = [
    ("Mozilla/5.0 (ChromiumStylePlatform) Cobalt/Version", &[]),
    (
        "Mozilla/5.0 (SMART-TV; Linux; Tizen 2.4.0) AppleWebKit/538.1 (KHTML, like Gecko) Version/2.4.0 TV Safari/538.1",
        &[("deviceMake", "Samsung"), ("deviceModel", "UKS9800"), ("osName", "Tizen"), ("osVersion", "2.4.0")],
    ),
];

/// Song `id`'s stream, once YouTube gives it out: `held` is told the seconds until then.
/// Also the cookies Google replaced meanwhile.
pub async fn stream(http: &reqwest::Client, session: &Session, player: &Player, id: &str, height: Option<u32>, held: impl Fn(f64)) -> (anyhow::Result<Source>, Vec<String>) {
    let mut newer = Vec::new();
    let mut last = Err(anyhow::anyhow!("YouTube gave no audio for this song"));
    for (agent, device) in TVS {
        last = one(http, session, player, id, height, agent, device, &held, &mut newer).await;
        match &last {
            Ok(_) => break,
            Err(e) => log::info!("TV: {id}: {e:#}"),
        }
    }
    (last, newer)
}

#[allow(clippy::too_many_arguments)]
async fn one(http: &reqwest::Client, session: &Session, player: &Player, id: &str, height: Option<u32>, agent: &'static str, device: &[(&str, &str)], held: &impl Fn(f64), newer: &mut Vec<String>) -> anyhow::Result<Source> {
    let mut client = json!({"clientName": "TVHTML5", "clientVersion": VERSION, "userAgent": agent, "hl": "en", "gl": "US", "visitorData": session.visitor});
    for (k, v) in device {
        client[*k] = json!(v);
    }
    let body = json!({
        "context": {"client": client},
        "videoId": id,
        "playbackContext": {"contentPlaybackContext": {"html5Preference": "HTML5_PREF_WANTS", "signatureTimestamp": player.sts}},
        "contentCheckOk": true,
        "racyCheckOk": true,
    });
    let request = http
        .post(format!("{ORIGIN}/youtubei/v1/player?prettyPrint=false"))
        .header("User-Agent", agent)
        .header("X-YouTube-Client-Name", "7")
        .header("X-YouTube-Client-Version", VERSION)
        .header("X-Goog-Visitor-Id", &session.visitor)
        .header("Origin", ORIGIN)
        .header("X-Origin", ORIGIN);
    let answer = session.sign(request, ORIGIN)?.json(&body).send().await?;
    newer.extend(set_cookies(answer.headers()));
    let answer: Value = answer.error_for_status()?.json().await?;
    let asked = tokio::time::Instant::now();

    let status = &answer["playabilityStatus"];
    anyhow::ensure!(status["status"] == "OK", "{}", status["reason"].as_str().unwrap_or("YouTube won't play this song"));
    let format = pick(&answer).context("YouTube gave no audio for this song")?;
    let url = address(player, format).await?;
    let film = match height.and_then(|height| file_film(arr(&answer["streamingData"]["adaptiveFormats"]), height)) {
        // The song plays without it all the same.
        Some(f) => address(player, f).await.inspect_err(|e| log::warn!("TV: the picture of {id}: {e:#}")).ok().map(|url| Film { url, agent: Some(agent) }),
        None => None,
    };

    let ads = ads(&answer);
    anyhow::ensure!(ads <= LONGEST_WAIT, "YouTube holds this song back for {ads:.0} s");
    if ads > 0.0 {
        log::info!("TV: {id} held back for {ads:.1} s");
        held(ads);
        // YouTube counts in whole seconds.
        tokio::time::sleep_until(asked + Duration::from_secs_f64(ads.ceil())).await;
    }
    opens(http, &url, agent, format).await?;
    let length = format["approxDurationMs"].as_str().and_then(|d| d.parse::<f64>().ok()).map(|ms| ms / 1000.0);
    Ok(Source { url, agent: Some(agent), length, loudness: loudness(&answer, format), film })
}

/// The best AAC without DRM that has an address.
fn pick(answer: &Value) -> Option<&Value> {
    let formats = arr(&answer["streamingData"]["adaptiveFormats"]);
    [141, 140, 139].iter().find_map(|itag| formats.iter().find(|f| f["itag"] == *itag && f["drmFamilies"].is_null() && (f["url"].is_string() || f["signatureCipher"].is_string())))
}

/// A format's address with its challenges solved.
async fn address(player: &Player, format: &Value) -> anyhow::Result<String> {
    // Plain, or `signatureCipher`: s=<challenge>&sp=<its answer's name>&url=<address>.
    let (raw, cipher) = match format["url"].as_str() {
        Some(url) => (url.to_owned(), None),
        None => {
            let cipher = Url::parse(&format!("http://x/?{}", format["signatureCipher"].as_str().unwrap_or_default()))?;
            let get = |k: &str| cipher.query_pairs().find(|(key, _)| key == k).map(|(_, v)| v.into_owned());
            (get("url").context("no address")?, Some((get("s").context("no signature")?, get("sp").unwrap_or("signature".into()))))
        }
    };
    let mut url = Url::parse(&raw)?;
    let mut pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let n = pairs.iter().find(|(k, _)| k == "n").map(|(_, v)| v.clone());
    let (n, sig) = player.solve(n.as_deref(), cipher.as_ref().map(|(s, _)| &**s)).await?;
    if let Some(n) = n {
        pairs.iter_mut().filter(|(k, _)| k == "n").for_each(|(_, v)| *v = n.clone());
    }
    if let (Some(sig), Some((_, name))) = (sig, cipher) {
        pairs.push((name, sig));
    }
    url.query_pairs_mut().clear().extend_pairs(pairs);
    Ok(url.into())
}

/// Whether the file is given out to its end: its last byte is asked for. No answer at all
/// isn't a no.
async fn opens(http: &reqwest::Client, url: &str, agent: &str, format: &Value) -> anyhow::Result<()> {
    let last = format["contentLength"].as_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(1).saturating_sub(1);
    let mut tries = 0;
    loop {
        let answer = http.get(url).header("User-Agent", agent).header("Range", format!("bytes={last}-{last}")).timeout(Duration::from_secs(5)).send().await;
        match answer {
            Ok(r) if !r.status().is_success() && tries == 2 => anyhow::bail!("YouTube refused this song's file ({})", r.status()),
            Ok(r) if !r.status().is_success() => tries += 1,
            _ => return Ok(()),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// How long the ads before the song run (s), until they can be skipped where they can.
fn ads(answer: &Value) -> f64 {
    let mut ads = Vec::new();
    for p in arr(&answer["adPlacements"]) {
        let p = &p["adPlacementRenderer"];
        if p["config"]["adPlacementConfig"]["kind"] == "AD_PLACEMENT_KIND_START" {
            ads.push(&p["renderer"]["instreamVideoAdRenderer"]);
        }
    }
    for s in arr(&answer["adSlots"]) {
        let s = &s["adSlotRenderer"];
        if s["adSlotMetadata"]["triggerEvent"] == "SLOT_TRIGGER_EVENT_BEFORE_CONTENT" {
            let shown = &s["fulfillmentContent"]["fulfilledLayout"]["playerBytesAdLayoutRenderer"]["renderingContent"];
            ads.push(&shown["instreamVideoAdRenderer"]);
            ads.extend(arr(&shown["playerBytesSequentialLayoutRenderer"]["sequentialLayouts"]).iter().map(|l| &l["playerBytesAdLayoutRenderer"]["renderingContent"]["instreamVideoAdRenderer"]));
        }
    }
    let seconds = |ad: &Value| {
        if let Some(ms) = ad["skipOffsetMilliseconds"].as_f64() {
            return Some(ms / 1000.0);
        }
        let vars = Url::parse(&format!("http://x/?{}", ad["playerVars"].as_str()?)).ok()?;
        vars.query_pairs().find(|(k, _)| k == "length_seconds")?.1.parse::<f64>().ok()
    };
    ads.into_iter().filter_map(seconds).filter(|s| s.is_finite() && *s > 0.0).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_aac_it_can_open() {
        let answer = |formats: Value| json!({"streamingData": {"adaptiveFormats": formats}});
        assert_eq!(pick(&answer(json!([{"itag": 251, "url": "a"}, {"itag": 139, "url": "a"}, {"itag": 140, "signatureCipher": "s=1"}]))).unwrap()["itag"], 140);
        assert_eq!(pick(&answer(json!([{"itag": 140}, {"itag": 141, "url": "a", "drmFamilies": ["FAIRPLAY"]}, {"itag": 139, "url": "a"}]))).unwrap()["itag"], 139);
        assert!(pick(&answer(json!([{"itag": 251, "url": "a"}]))).is_none());
    }

    #[test]
    fn waits_for_the_ads_before_the_song_only() {
        let placed = |kind: &str, ad: Value| json!({"adPlacementRenderer": {"config": {"adPlacementConfig": {"kind": kind}}, "renderer": {"instreamVideoAdRenderer": ad}}});
        let answer = json!({"adPlacements": [
            placed("AD_PLACEMENT_KIND_START", json!({"skipOffsetMilliseconds": 5000, "playerVars": "length_seconds=30"})),
            placed("AD_PLACEMENT_KIND_START", json!({"playerVars": "a=1&length_seconds=15"})),
            placed("AD_PLACEMENT_KIND_END", json!({"playerVars": "length_seconds=20"})),
        ]});
        assert_eq!(ads(&answer), 20.0);
        assert_eq!(ads(&json!({})), 0.0);
    }
}
