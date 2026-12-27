//! The signed-in Google session: youtube.com's cookies, taken from the sign-in page.
//!
//! Adapted from ytm-rs (`webmusic.rs`, `ytmapi.rs`), GPL-3.0.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use reqwest::header::HeaderMap;
use sha1::{Digest, Sha1};

use crate::yt::{UA, between};

#[derive(Clone)]
pub struct Session {
    pub cookie: String,
    /// Which of the browser's accounts, and the channel it acts as when that isn't its own.
    index: u32,
    pub page_id: Option<String>,
    pub visitor: String,
}

impl Session {
    /// Check the cookies with YouTube and read whose they are.
    pub async fn check(http: &reqwest::Client, cookie: &str) -> anyhow::Result<Self> {
        let answer = http.get("https://www.youtube.com/results?search_query=").header("Cookie", cookie).send().await?.error_for_status()?;
        let newer = set_cookies(answer.headers());
        let html = answer.text().await?;
        anyhow::ensure!(html.contains("\"USER_SESSION_ID\":\"") && has_auth(cookie), "YouTube no longer takes this sign-in. Sign out, then sign in again.");
        // "<channel>||<user>" for a brand channel, "<user>||" for the account's own.
        let page_id = between(&html, "\"datasyncId\":\"", "\"").and_then(|d| d.split_once("||")).filter(|(_, user)| !user.is_empty()).map(|(page, _)| page.to_owned());
        Ok(Self {
            cookie: updated(cookie, &newer).unwrap_or_else(|| cookie.to_owned()),
            index: between(&html, "\"SESSION_INDEX\":\"", "\"").and_then(|s| s.parse().ok()).unwrap_or(0),
            page_id,
            visitor: between(&html, "\"VISITOR_DATA\":\"", "\"").context("YouTube gave no visitor ID")?.to_owned(),
        })
    }

    /// The same sign-in, acting as another of its channels.
    pub fn on_channel(self, page_id: Option<String>) -> Self {
        Self { page_id, ..self }
    }

    /// Add the signed-in headers for a request to `origin`.
    pub fn sign(&self, request: reqwest::RequestBuilder, origin: &str) -> anyhow::Result<reqwest::RequestBuilder> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let mut request = request.header("Cookie", &self.cookie).header("Authorization", authorization(&self.cookie, origin, now)).header("X-Goog-AuthUser", self.index.to_string());
        if let Some(page) = &self.page_id {
            request = request.header("X-Goog-PageId", page);
        }
        Ok(request)
    }
}

/// Fresh cookies from Google, as an open YouTube tab asks for every few minutes: it signs
/// out a copy that never takes new ones.
pub async fn rotate(http: &reqwest::Client, cookie: &str) -> anyhow::Result<Vec<String>> {
    const ACCOUNTS: &str = "https://accounts.youtube.com";
    let request = http
        .post(format!("{ACCOUNTS}/RotateCookies"))
        .header("User-Agent", UA)
        .header("Origin", ACCOUNTS)
        .header("Content-Type", "application/json")
        .header("Cookie", cookie)
        .body(r#"[000,"-0000000000000000000"]"#)
        .timeout(Duration::from_secs(15));
    Ok(set_cookies(request.send().await?.error_for_status()?.headers()))
}

fn get<'a>(cookie: &'a str, name: &str) -> Option<&'a str> {
    cookie.split(';').find_map(|kv| kv.trim().strip_prefix(name)?.strip_prefix('='))
}

/// Whether these are a signed-in session's cookies.
pub fn has_auth(cookie: &str) -> bool {
    ["SAPISID", "__Secure-1PAPISID"].iter().any(|name| get(cookie, name).is_some_and(|v| !v.is_empty()))
}

/// `SAPISIDHASH` authorization, as the web clients send it.
fn authorization(cookie: &str, origin: &str, now: u64) -> String {
    let parts: Vec<String> = [("SAPISIDHASH", "SAPISID"), ("SAPISID1PHASH", "__Secure-1PAPISID"), ("SAPISID3PHASH", "__Secure-3PAPISID")]
        .iter()
        .filter_map(|(scheme, name)| Some(format!("{scheme} {now}_{:x}", Sha1::digest(format!("{now} {} {origin}", get(cookie, name)?)))))
        .collect();
    parts.join(" ")
}

/// Whether two copies of the cookies, of whatever age, are one sign-in's.
pub fn same_login(a: &str, b: &str) -> bool {
    get(a, "SAPISID") == get(b, "SAPISID")
}

pub fn set_cookies(headers: &HeaderMap) -> Vec<String> {
    headers.get_all("set-cookie").iter().filter_map(|c| c.to_str().ok().map(str::to_owned)).collect()
}

/// `cookie` with these `Set-Cookie` lines applied, when they change anything. Only those
/// for all of youtube.com count, and deletions are left out.
pub fn updated(cookie: &str, lines: &[String]) -> Option<String> {
    let year = 1970 + SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / 31_556_952;
    let mut jar: Vec<(&str, &str)> = cookie.split(';').filter_map(|kv| kv.trim().split_once('=')).collect();
    let mut changed = false;
    for line in lines {
        let mut parts = line.split(';');
        let Some((name, value)) = parts.next().and_then(|kv| kv.trim().split_once('=')) else { continue };
        let attr = |key: &str| parts.clone().find_map(|a| a.trim().split_once('=').filter(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.trim()));
        let wide = attr("domain").is_some_and(|d| d.trim_start_matches('.').eq_ignore_ascii_case("youtube.com"));
        let gone = value.is_empty()
            || attr("max-age").is_some_and(|a| a.parse::<i64>().is_ok_and(|a| a <= 0))
            || attr("expires").and_then(|e| e.split(|c: char| !c.is_ascii_digit()).find(|t| t.len() == 4)?.parse::<u64>().ok()).is_some_and(|y| y < year);
        if !wide || gone {
            continue;
        }
        match jar.iter_mut().find(|(k, _)| *k == name) {
            Some((_, v)) if *v == value => continue,
            Some((_, v)) => *v = value,
            None => jar.push((name, value)),
        }
        changed = true;
    }
    changed.then(|| jar.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_needs_its_key_cookie() {
        assert!(has_auth("SID=x; SAPISID=abc") && has_auth("__Secure-1PAPISID=abc"));
        assert!(!has_auth("SID=x; SAPISID=") && !has_auth("XSAPISID=abc"));
    }

    #[test]
    fn signs_as_the_website_does() {
        // printf '1700000000 abc https://www.youtube.com' | sha1sum
        assert_eq!(authorization("SID=x; SAPISID=abc", "https://www.youtube.com", 1_700_000_000), "SAPISIDHASH 1700000000_27b236f59d4ec583d7530f2c7055d2f9c6aecf92");
    }

    #[test]
    fn takes_newer_cookies_only() {
        let lines = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(updated("A=1; B=2", &lines(&["A=3; Domain=.youtube.com; Path=/", "C=4; domain=youtube.com"])).as_deref(), Some("A=3; B=2; C=4"));
        assert_eq!(updated("A=1", &lines(&["A=1; Domain=.youtube.com", "A=9; Domain=.google.com", "A=; Domain=.youtube.com", "A=9; Domain=.youtube.com; Max-Age=0", "A=9; Domain=.youtube.com; Expires=Thu, 01-Jan-1970 00:00:00 GMT"])), None);
    }
}
