//! Song search and streams from YouTube Music: signed out, or signed in where YouTube asks.
//!
//! Adapted from ytm-rs (`ytmapi.rs`, `ytm.rs`, `innertube.rs`, `model.rs`), GPL-3.0,
//! https://github.com/grapedjuice/ytm-rs. Its notes on YouTube's behavior still apply:
//! the visionOS client gets plain URLs that need no signature or PO token.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context;
use serde_json::{Value, json};

use crate::account::{self, Session};
use crate::lyrics::{self, Lyrics};
use crate::pages::{self, Browse, Channel, Found, Items, LIBRARY, Page, Rating, Shelf, Target};
use crate::settings::{RESTRICTED, SEARCH_NO_VIDEOS, Settings};
use crate::themes::Theme;
use crate::translate::{self, Extras};
use crate::versions::{self, Film, Version};
use crate::{jsc, login, tv};

const ORIGIN: &str = "https://music.youtube.com";
pub const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
/// Accepts YouTube's cookie consent, so signed-out requests get content, not a consent page.
const CONSENT: &str = "SOCS=CAISAiAD";
/// The search chips "Songs", "Videos", "Albums" and "Artists" on music.youtube.com.
const SONGS: &str = "EgWKAQIIAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D";
const VIDEOS: &str = "EgWKAQIQAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D";
const ALBUMS: &str = "EgWKAQIYAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D";
const ARTISTS: &str = "EgWKAQIgAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D";
const VISIONOS_VERSION: &str = "1.02";
/// How long songs are asked for signed in at once, after YouTube refused one signed out.
const DISTRUST: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artists: String,
    /// The first artist's page.
    pub artist_id: Option<String>,
    pub album: Option<String>,
    /// Seconds.
    pub duration: Option<u32>,
    pub cover: Option<String>,
    /// "13M plays", where YouTube says it.
    pub plays: Option<String>,
    pub explicit: bool,
    /// It has a moving picture: a music video, or a listener's upload.
    pub video: bool,
    /// It's a song's official music video.
    pub official: bool,
}

impl Track {
    pub fn to_json(&self) -> Value {
        json!({"id": self.id, "title": self.title, "artists": self.artists, "artist_id": self.artist_id, "album": self.album, "duration": self.duration, "cover": self.cover, "explicit": self.explicit, "video": self.video, "official": self.official})
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let text = |key: &str| v[key].as_str().map(str::to_owned);
        Some(Self {
            id: text("id")?,
            title: text("title")?,
            artists: text("artists").unwrap_or_default(),
            artist_id: text("artist_id"),
            album: text("album"),
            duration: v["duration"].as_u64().map(|d| d as u32),
            cover: text("cover"),
            plays: None,
            explicit: v["explicit"] == true,
            video: v["video"] == true,
            official: v["official"] == true,
        })
    }
}

/// Where a song plays from.
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub url: String,
    /// The browser its address was made for.
    pub agent: Option<&'static str>,
    /// Seconds, where it's told.
    pub length: Option<f64>,
    /// In dB over the level YouTube plays songs at, where it says.
    pub loudness: Option<f32>,
    /// Its moving picture, where that was asked for.
    pub film: Option<Film>,
}

/// YouTube wants an account for this song, or on this connection.
#[derive(Debug)]
struct SignInNeeded(String);

impl std::fmt::Display for SignInNeeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "YouTube wants you to sign in to play this: open Library and tap Sign in. ({})", self.0)
    }
}

impl std::error::Error for SignInNeeded {}

struct Account {
    cookie: String,
    /// Known once YouTube has checked the cookies, in this run.
    session: Option<Session>,
}

#[derive(Clone)]
struct Web {
    version: String,
    visitor: String,
    /// Where YouTube takes this connection to be.
    country: String,
}

pub struct Api {
    http: reqwest::Client,
    web: tokio::sync::Mutex<Option<Web>>,
    account: tokio::sync::Mutex<Option<Account>>,
    solver: jsc::Solver,
    refused: Mutex<Option<Instant>>,
    settings: Mutex<Settings>,
}

impl Api {
    pub fn new(settings: Settings) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder().user_agent(UA).connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(20)).build()?;
        let account = login::saved().map(|cookie| Account { cookie, session: None });
        Ok(Self { http, web: Default::default(), account: account.into(), solver: Default::default(), refused: Default::default(), settings: settings.into() })
    }

    pub fn set(&self, settings: Settings) {
        *self.settings.lock().unwrap() = settings;
    }

    pub async fn signed_in(&self) -> bool {
        self.account.lock().await.is_some()
    }

    /// Take the cookies from the sign-in page, once YouTube knows them.
    pub async fn sign_in(&self, cookie: &str) -> anyhow::Result<()> {
        let session = Session::check(&self.http, cookie).await?;
        login::save(&session.cookie);
        *self.account.lock().await = Some(Account { cookie: session.cookie.clone(), session: Some(session) });
        Ok(())
    }

    pub async fn sign_out(&self) {
        *self.account.lock().await = None;
        login::forget();
    }

    /// The session, checked with YouTube the first time; `None` when signed out.
    async fn session(&self) -> anyhow::Result<Option<Session>> {
        let mut slot = self.account.lock().await;
        let Some(account) = slot.as_mut() else { return Ok(None) };
        if account.session.is_none() {
            let session = Session::check(&self.http, &account.cookie).await?;
            login::save(&session.cookie);
            (account.cookie, account.session) = (session.cookie.clone(), Some(session));
        }
        let channel = self.settings.lock().unwrap().channel.clone();
        Ok(account.session.clone().map(|s| if let Some(channel) = channel { s.on_channel(channel) } else { s }))
    }

    /// Take in the cookies Google answered a request made with `old` with.
    async fn keep(&self, old: &str, newer: &[String]) {
        let mut slot = self.account.lock().await;
        // Signed out meanwhile, or in as someone else.
        let Some(account) = slot.as_mut().filter(|a| account::same_login(&a.cookie, old)) else { return };
        if let Some(cookie) = account::updated(&account.cookie, newer) {
            login::save(&cookie);
            if let Some(s) = &mut account.session {
                s.cookie = cookie.clone();
            }
            account.cookie = cookie;
        }
    }

    /// Keep the session alive; asked for every few minutes.
    pub async fn refresh(&self) {
        let Some(cookie) = self.account.lock().await.as_ref().map(|a| a.cookie.clone()) else { return };
        match account::rotate(&self.http, &cookie).await {
            Ok(newer) => self.keep(&cookie, &newer).await,
            Err(e) => log::warn!("refreshing the session: {e:#}"),
        }
    }

    #[cfg(target_os = "ios")]
    pub async fn try_solver(&self) {
        jsc::try_out(&self.http).await;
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
            country: between(&html, "\"GL\":\"", "\"").unwrap_or("US").to_owned(),
        };
        *slot = Some(web.clone());
        Ok(web)
    }

    /// Songs, and what else goes by these words.
    pub async fn search(&self, query: &str) -> anyhow::Result<Found> {
        let ask = |params: Option<&str>| {
            let mut body = json!({"query": query});
            if let Some(p) = params {
                body["params"] = json!(p);
            }
            async move { self.ask("search", body, false).await }
        };
        let no_videos = self.settings.lock().unwrap().on(SEARCH_NO_VIDEOS);
        let videos = async { if no_videos { Ok(Value::Null) } else { ask(Some(VIDEOS)).await } };
        let (songs, all, artists, albums, videos) = tokio::join!(ask(Some(SONGS)), ask(None), ask(Some(ARTISTS)), ask(Some(ALBUMS)), videos);
        // The songs are what's asked for; the rest shows when it's there.
        let rest = |answer: anyhow::Result<Value>| answer.inspect_err(|e| log::warn!("search: {e:#}")).unwrap_or_default();
        let (top, playlists) = pages::lead(&rest(all));
        let shelves = [("Artists", pages::cards(&rest(artists))), ("Albums", pages::cards(&rest(albums))), ("Playlists", playlists)];
        let shelves = shelves.into_iter().filter(|(_, cards)| !cards.is_empty()).map(|(title, cards)| Shelf { strap: None, title: title.into(), items: Items::Cards(cards) });
        // Podcasts come among them.
        let videos: Vec<Track> = pages::songs(&rest(videos)).into_iter().filter(|t| t.video).collect();
        let videos = Some(videos).filter(|v| !v.is_empty()).map(|v| Shelf { strap: None, title: "Videos".into(), items: Items::Songs(v) });
        let top = top.filter(|c| !(no_videos && matches!(&c.target, Target::Song(t) if t.video)));
        Ok(Found { top, songs: pages::songs(&songs?), shelves: videos.into_iter().chain(shelves).collect() })
    }

    pub async fn page(&self, page: &Browse) -> anyhow::Result<Page> {
        if LIBRARY.iter().any(|(_, id)| *id == page.id) {
            return pages::library(&self.own("browse", json!({"browseId": page.id})).await?).context("YouTube Music sent your library in a form this app can't read");
        }
        let mut body = json!({"browseId": page.id});
        if let Some(p) = &page.params {
            body["params"] = json!(p);
        }
        pages::page(&self.ask("browse", body, true).await?).context("YouTube Music sent an empty page")
    }

    /// What comes after a page, for `pages::add_more`.
    pub async fn more(&self, token: &str) -> anyhow::Result<Value> {
        self.ask("browse", json!({"continuation": token}), true).await
    }

    /// The Google account's channels, its own first; and the page ID of the one in use.
    pub async fn channels(&self) -> anyhow::Result<(Vec<Channel>, Option<String>)> {
        let session = self.session().await?.context("Sign in first.")?;
        let list = pages::channels(&self.ask_once("account/accounts_list", &json!({}), false, Some(&session.clone().on_channel(None))).await?);
        anyhow::ensure!(!list.is_empty(), "YouTube Music listed no channels for this account.");
        Ok((list, session.page_id))
    }

    /// Ask as the signed-in account, or not at all.
    async fn own(&self, what: &str, body: Value) -> anyhow::Result<Value> {
        let session = self.session().await?.context("Sign in from Library first.")?;
        self.ask_once(what, &body, false, Some(&session)).await
    }

    /// Songs like this one, itself the first.
    pub async fn radio(&self, id: &str) -> anyhow::Result<Vec<Track>> {
        let body = json!({"videoId": id, "playlistId": format!("RDAMVM{id}"), "params": "wAEB8gECeAE%3D", "enablePersistentPlaylistPanel": true, "isAudioOnly": true, "tunerSettingValue": "AUTOMIX_SETTING_NORMAL"});
        let songs = pages::radio(&self.ask("next", body, true).await?);
        anyhow::ensure!(songs.len() > 1, "YouTube Music has no radio for this song");
        Ok(songs)
    }

    /// A song's music video, or a music video's song: YouTube's own pair where the account
    /// gets those, else by a search, and only when it's a sure match.
    pub async fn version(&self, track: &Track) -> anyhow::Result<Option<Version>> {
        let body = json!({"videoId": track.id, "isAudioOnly": true, "enablePersistentPlaylistPanel": true});
        let after = self.ask("next", body, true).await?;
        if let Some(pair) = versions::paired(&after, track) {
            return Ok(Some(pair));
        }
        // A card says less of a song than its own answer does, such as its length.
        let known = pages::radio(&after).into_iter().find(|t| t.id == track.id);
        let track = &known.map_or_else(|| track.clone(), |t| Track { video: track.video, official: track.official, ..t });
        let Some(query) = versions::query(track).filter(|_| track.duration.is_some()) else { return Ok(None) };
        // Signed out: the account's search history is for what its listener looked for.
        let find = |query: String, params: &str| {
            let body = json!({"query": query, "params": params});
            async move { anyhow::Ok(pages::songs(&self.ask("search", body, false).await?)) }
        };
        if track.video {
            return Ok(versions::sure(track, find(query, SONGS).await?));
        }
        // Either way of asking misses some.
        let (found, more) = tokio::join!(find(query.clone(), VIDEOS), find(format!("{query} official video"), VIDEOS));
        Ok(versions::sure(track, [found?, more.unwrap_or_default()].concat()))
    }

    /// A song's lyrics from every source, the best first; `length` in seconds tells it from
    /// other versions. Settings say which are asked.
    pub async fn lyrics(&self, track: &Track, length: f64) -> anyhow::Result<Vec<Lyrics>> {
        let settings = self.settings.lock().unwrap().clone();
        let q = lyrics::Query { video_id: &track.id, title: &track.title, artists: &track.artists, length };
        let (found, all) = lyrics::fetch(&self.http, &q, &settings, self.own_lyrics(&track.id, length)).await;
        anyhow::ensure!(all || !found.is_empty(), "The lyrics didn't load. Check your internet and try again.");
        Ok(found)
    }

    /// What goes under each line: see `translate::extras`.
    pub async fn extras(&self, lines: &[String], lang: Option<&str>, target: Option<&str>, romanize: bool) -> anyhow::Result<Extras> {
        translate::extras(&self.http, lines, lang, target, romanize).await
    }

    async fn own_lyrics(&self, id: &str, length: f64) -> anyhow::Result<Vec<Lyrics>> {
        let watch = self.ask("next", json!({"videoId": id}), false).await?;
        let tabs = arr(&watch["contents"]["singleColumnMusicWatchNextResultsRenderer"]["tabbedRenderer"]["watchNextTabbedResultsRenderer"]["tabs"]);
        // The Lyrics tab, by its page.
        let Some(page) = tabs.iter().filter_map(|t| t["tabRenderer"]["endpoint"]["browseEndpoint"]["browseId"].as_str()).find(|id| id.starts_with("MPLY")) else { return Ok(vec![]) };
        let (plain, timed) = tokio::join!(self.ask("browse", json!({"browseId": page}), false), self.timed_lyrics(page));
        let timed = timed.inspect_err(|e| log::warn!("timed lyrics: {e:#}")).unwrap_or_default();
        let text: String = arr(&plain?["contents"]["sectionListRenderer"]["contents"])
            .iter()
            .flat_map(|s| arr(&s["musicDescriptionShelfRenderer"]["description"]["runs"]))
            .filter_map(|r| r["text"].as_str())
            .collect();
        Ok(lyrics::from_youtube(&text, &timed, (length * 1000.0) as i32))
    }

    /// A Lyrics tab as YouTube Music's Android app gets it, the one that has the times.
    async fn timed_lyrics(&self, page: &str) -> anyhow::Result<Value> {
        const VERSION: &str = "9.50.51";
        // Only the lines: the whole answer is over 600 KB.
        const LINES: &str = "contents/elementRenderer/newElement/type/componentType/model/timedLyricsModel/lyricsData/timedLyricsData(lyricLine,cueRange)";
        let request = self
            .http
            .post(format!("{ORIGIN}/youtubei/v1/browse"))
            .query(&[("prettyPrint", "false"), ("fields", LINES)])
            .header("User-Agent", format!("com.google.android.apps.youtube.music/{VERSION} (Linux; U; Android 14) gzip"))
            .header("X-YouTube-Client-Name", "21")
            .header("X-YouTube-Client-Version", VERSION)
            .json(&json!({"context": {"client": {"clientName": "ANDROID_MUSIC", "clientVersion": VERSION, "hl": "en", "gl": "US"}}, "browseId": page}));
        let answer = request.send().await?;
        // What it says when there are none with times.
        if answer.status() == reqwest::StatusCode::BAD_REQUEST {
            return Ok(Value::Null);
        }
        Ok(answer.error_for_status()?.json().await?)
    }

    pub async fn rating(&self, id: &str) -> anyhow::Result<Rating> {
        pages::rating(&self.own("next", json!({"videoId": id, "isAudioOnly": true})).await?, id).context("no rating in the answer")
    }

    pub async fn rate(&self, id: &str, rating: Rating) -> anyhow::Result<()> {
        let what = match rating {
            Rating::Like => "like/like",
            Rating::Dislike => "like/dislike",
            Rating::None => "like/removelike",
        };
        self.own(what, json!({"target": {"videoId": id}})).await.map(|_| ())
    }

    /// Ask YouTube Music; `personal`: as the signed-in account, when there is one.
    async fn ask(&self, what: &str, body: Value, personal: bool) -> anyhow::Result<Value> {
        if personal {
            let answer = match self.session().await {
                Ok(None) => None,
                Ok(Some(session)) => Some(self.ask_once(what, &body, false, Some(&session)).await),
                Err(e) => Some(Err(e)),
            };
            match answer {
                Some(Ok(v)) => return Ok(v),
                // Most pages are anyone's to see.
                Some(Err(e)) => log::warn!("{what} signed in: {e:#}; asking signed out"),
                None => {}
            }
        }
        match self.ask_once(what, &body, false, None).await {
            // YouTube refuses the odd request at random; a fresh visitor ID settles the rest.
            Err(e) => {
                log::warn!("{what}: {e:#}; trying again");
                self.ask_once(what, &body, true, None).await
            }
            ok => ok,
        }
    }

    async fn ask_once(&self, what: &str, body: &Value, fresh: bool, session: Option<&Session>) -> anyhow::Result<Value> {
        let web = self.web(fresh).await?;
        let visitor = session.map_or(&web.visitor, |s| &s.visitor);
        let mut body = body.clone();
        let (country, restricted) = {
            let s = self.settings.lock().unwrap();
            (s.country().unwrap_or(&web.country).to_owned(), s.on(RESTRICTED))
        };
        body["context"] = json!({"client": {"clientName": "WEB_REMIX", "clientVersion": web.version, "hl": "en", "gl": country, "visitorData": visitor}});
        // Charts go by the page's own list of countries.
        if body["browseId"] == pages::CHARTS {
            body["formData"] = json!({"selectedValues": [country]});
        }
        if restricted {
            body["context"]["user"] = json!({"enableSafetyMode": true});
        }
        let request = self
            .http
            .post(format!("{ORIGIN}/youtubei/v1/{what}?prettyPrint=false"))
            .header("Origin", ORIGIN)
            .header("Referer", ORIGIN)
            .header("X-YouTube-Client-Name", "67")
            .header("X-YouTube-Client-Version", &web.version)
            .header("X-Goog-Visitor-Id", visitor)
            .json(&body);
        let request = match session {
            Some(s) => s.sign(request, ORIGIN)?,
            None => request.header("Cookie", CONSENT),
        };
        let answer = request.send().await?.error_for_status()?;
        if let Some(s) = session {
            self.keep(&s.cookie, &account::set_cookies(answer.headers())).await;
        }
        Ok(answer.json().await?)
    }

    /// Where a song plays from: its HLS audio playlist (AAC, in the packed form Apple's
    /// player takes), or the plain AAC file when it has no playlist. Signed in, YouTube is
    /// asked as a TV where it refuses that; `held` is told how long it holds the song back.
    /// With `height`, its moving picture too, that sharp at most.
    pub async fn stream(&self, id: &str, height: Option<u32>, held: impl Fn(f64)) -> anyhow::Result<Source> {
        // For `ios/try.sh`: YouTube takes GitHub's servers for bots and gives them no songs.
        if let Ok(url) = std::env::var("YTM_TEST_STREAM") {
            let length = std::env::var("YTM_TEST_LENGTH").ok().and_then(|l| l.parse().ok());
            let film = std::env::var("YTM_TEST_FILM").ok().filter(|_| height.is_some()).map(|url| Film { url, agent: None });
            return Ok(Source { url, agent: length.map(|_| UA), length, loudness: None, film });
        }
        let distrusted = self.refused.lock().unwrap().is_some_and(|at| at.elapsed() < DISTRUST);
        if !distrusted || !self.signed_in().await {
            let answer = match self.stream_once(id, height, false).await {
                // A fresh visitor doesn't change that.
                Err(e) if !e.is::<SignInNeeded>() => {
                    log::warn!("stream {id}: {e:#}; trying again");
                    self.stream_once(id, height, true).await
                }
                answer => answer,
            };
            match answer {
                Ok(source) => return Ok(source),
                Err(e) if e.is::<SignInNeeded>() && self.signed_in().await => *self.refused.lock().unwrap() = Some(Instant::now()),
                Err(e) => return Err(e),
            }
        }
        let Some(session) = self.session().await? else { anyhow::bail!("Sign in to play this song.") };
        let player = self.solver.player(&self.http).await?;
        let (stream, newer) = tv::stream(&self.http, &session, &player, id, height, held).await;
        self.keep(&session.cookie, &newer).await;
        stream
    }

    async fn stream_once(&self, id: &str, height: Option<u32>, fresh: bool) -> anyhow::Result<Source> {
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
        if status["status"] == "LOGIN_REQUIRED" {
            anyhow::bail!(SignInNeeded(status["reason"].as_str().unwrap_or_default().to_owned()));
        }
        anyhow::ensure!(status["status"] == "OK", "{}", status["reason"].as_str().unwrap_or("YouTube won't play this song"));
        let streams = &answer["streamingData"];
        let format = arr(&streams["adaptiveFormats"]).iter().find(|f| f["itag"] == 140).unwrap_or(&Value::Null);
        if let Some(master) = streams["hlsManifestUrl"].as_str() {
            let master = self.http.get(master).send().await?.error_for_status()?.text().await?;
            if let Some(url) = hls_audio(&master) {
                let film = height.and_then(|height| versions::hls_film(&master, height)).map(|url| Film { url, agent: None });
                return Ok(Source { url, loudness: loudness(&answer, format), film, ..Default::default() });
            }
        }
        let film = height.and_then(|height| versions::file_film(arr(&streams["adaptiveFormats"]), height)).and_then(|f| f["url"].as_str()).map(|url| Film { url: url.to_owned(), agent: Some(UA) });
        let url = format["url"].as_str().context("YouTube gave no audio for this song")?.to_owned();
        Ok(Source { url, loudness: loudness(&answer, format), film, ..Default::default() })
    }

    pub async fn themes(&self) -> anyhow::Result<Arc<[Arc<Theme>]>> {
        crate::themes::fetch(&self.http).await
    }

    pub async fn image(&self, url: &str) -> anyhow::Result<Vec<u8>> {
        Ok(self.http.get(url).send().await?.error_for_status()?.bytes().await?.to_vec())
    }
}

/// A song's loudness over YouTube's own level, in dB: its format's figure, else the song's.
pub fn loudness(answer: &Value, format: &Value) -> Option<f32> {
    let song = &answer["playerConfig"]["audioConfig"];
    let all = || Some(song["trackAbsoluteLoudnessLkfs"].as_f64().or_else(|| song["perceptualLoudnessDb"].as_f64())? - song["loudnessTargetLkfs"].as_f64().unwrap_or(-14.0));
    format["loudnessDb"].as_f64().or_else(all).map(|db| db as f32)
}

/// The AAC-LC audio (group 234) in an HLS master playlist.
fn hls_audio(master: &str) -> Option<String> {
    let line = master.lines().find(|l| l.starts_with("#EXT-X-MEDIA:") && l.contains("TYPE=AUDIO") && l.contains("GROUP-ID=\"234\"") && l.contains("URI=\""))?;
    between(line, "URI=\"", "\"").map(str::to_owned)
}

/// A cover at `px` square: Google's image host takes the size in the address.
pub fn sized(url: &str, px: u32) -> String {
    match url.rfind('=') {
        Some(i) if url.contains("googleusercontent.com") || url.contains("ggpht.com") => format!("{}=w{px}-h{px}-l90-rj", &url[..i]),
        _ => url.to_owned(),
    }
}

pub fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let j = s[i..].find(end)?;
    Some(&s[i..i + j])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{ALL, COUNTRY};

    #[test]
    fn cover_sizes() {
        assert_eq!(sized("https://lh3.googleusercontent.com/x=w60-h60-l90-rj", 544), "https://lh3.googleusercontent.com/x=w544-h544-l90-rj");
        assert_eq!(sized("https://i.ytimg.com/vi/x/default.jpg?a=b", 544), "https://i.ytimg.com/vi/x/default.jpg?a=b");
    }

    #[test]
    fn songs_are_kept_as_they_were() {
        let t = Track { id: "a".into(), title: "T".into(), artists: "B".into(), artist_id: Some("UC1".into()), duration: Some(90), explicit: true, video: true, ..Default::default() };
        assert_eq!(Track::from_json(&t.to_json()), Some(t));
        assert_eq!(Track::from_json(&Value::Null), None);
    }

    #[test]
    fn loudness_is_the_formats_else_the_songs() {
        let answer = json!({"playerConfig": {"audioConfig": {"perceptualLoudnessDb": -8.5, "loudnessTargetLkfs": -14.0}}});
        assert_eq!(loudness(&answer, &json!({"loudnessDb": 3.25})), Some(3.25));
        assert_eq!(loudness(&answer, &Value::Null), Some(5.5));
        assert_eq!(loudness(&Value::Null, &Value::Null), None);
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
        let api = Api::new(Settings::load()).unwrap();
        let found = api.search("daft punk one more time").await.unwrap();
        let songs = &found.songs;
        assert!(found.top.is_some() && found.shelves.len() > 1 && songs.len() > 5 && songs[0].duration.is_some() && songs[0].cover.is_some(), "{songs:?}");
        let source = api.stream(&songs[0].id, None, |_| ()).await.unwrap();
        assert!(source.loudness.is_some_and(|db| db.abs() < 20.0), "{source:?}");
        let playlist = String::from_utf8(api.image(&source.url).await.unwrap()).unwrap();
        let segment = playlist.lines().find(|l| l.starts_with("https://")).unwrap();
        assert!(playlist.starts_with("#EXTM3U") && api.image(segment).await.unwrap().starts_with(b"ID3"));
    }

    /// A real song's music video, its picture, and the song back from it.
    #[tokio::test]
    #[ignore]
    async fn finds_a_real_music_video() {
        let api = Api::new(Settings::load()).unwrap();
        let found = api.search("the weeknd blinding lights").await.unwrap();
        assert!(found.shelves.iter().any(|s| s.title == "Videos" && matches!(&s.items, Items::Songs(v) if v.iter().all(|t| t.video))));
        let song = found.songs[0].clone();
        assert!(!song.video);
        let video = api.version(&song).await.unwrap().expect("no video").track;
        assert!(video.official && video.id != song.id, "{video:?}");
        let back = api.version(&video).await.unwrap().expect("no song").track;
        assert!(!back.video, "{back:?}");
        let film = api.stream(&video.id, Some(720), |_| ()).await.unwrap().film.expect("no picture");
        let playlist = String::from_utf8(api.image(&film.url).await.unwrap()).unwrap();
        println!("{video:?}\n{}", playlist.lines().take(12).collect::<Vec<_>>().join("\n"));
        assert!(playlist.starts_with("#EXTM3U"));
    }

    /// How many of a dozen well-known songs get their video: YouTube's order changes.
    #[tokio::test]
    #[ignore]
    async fn finds_most_real_music_videos() {
        let api = Api::new(Settings::load()).unwrap();
        let mut found = 0;
        for query in ["the weeknd blinding lights", "eminem without me", "a-ha take on me", "dua lipa levitating", "queen bohemian rhapsody", "sb19 gento", "newjeans ditto", "adele hello", "michael jackson billie jean", "ben&ben kathang isip", "taylor swift blank space", "bruno mars grenade"] {
            let songs = pages::songs(&api.ask("search", json!({"query": query, "params": SONGS}), false).await.unwrap());
            let Some(song) = songs.first() else { continue };
            let version = api.version(song).await.unwrap();
            println!("{} | {} | {:?}: {:?}", song.title, song.artists, song.duration, version.as_ref().map(|v| (&v.track.id, &v.track.title, v.track.duration)));
            found += usize::from(version.is_some());
        }
        assert!(found >= 8, "{found}");
    }

    #[tokio::test]
    #[ignore]
    async fn explores_and_plays_a_real_radio() {
        let api = Api::new(Settings::load()).unwrap();
        let explore = api.page(&Browse::new(pages::EXPLORE)).await.unwrap();
        let Items::Links(links) = &explore.shelves[0].items else { panic!("{:?}", explore.shelves[0]) };
        assert_eq!(links.len(), 3);
        for link in links {
            let page = api.page(&link.page).await.unwrap();
            assert!(page.kind == pages::Kind::Titled && page.title == link.title && !page.shelves.is_empty(), "{page:?}");
        }
        let moods = explore.shelves.iter().skip(1).find_map(|s| if let Items::Links(l) = &s.items { Some(l) } else { None }).unwrap();
        assert!(moods[0].color.is_some() && api.page(&moods[0].page).await.unwrap().shelves.len() > 1);
        let radio = api.radio("J7p4bzqLvCw").await.unwrap();
        assert!(radio.len() > 10 && radio[0].id == "J7p4bzqLvCw" && radio.iter().all(|t| t.cover.is_some() && !t.artists.is_empty()), "{radio:?}");
        // Nothing of an account's without one.
        assert!(api.page(&Browse::new(LIBRARY[0].1)).await.is_err() && api.rating("J7p4bzqLvCw").await.is_err());
    }

    #[tokio::test]
    #[ignore]
    async fn charts_go_by_the_country() {
        let mut settings = Settings::load();
        settings.set(COUNTRY, ALL[COUNTRY].options.iter().position(|o| *o == "Japan").unwrap());
        let api = Api::new(settings).unwrap();
        let charts = format!("{:?}", api.page(&Browse::new(pages::CHARTS)).await.unwrap());
        assert!(charts.contains("Trending 20 Japan"), "{charts}");
    }

    #[tokio::test]
    #[ignore]
    async fn finds_real_lyrics() {
        use crate::lyrics::{Provider, Sync};
        let api = Api::new(Settings::load()).unwrap();
        let song = api.search("daft punk one more time").await.unwrap().songs[0].clone();
        let length = f64::from(song.duration.unwrap());
        let found = api.lyrics(&song, length).await.unwrap();
        println!("{:?}", found.iter().map(|l| (l.provider, l.sync, l.lines.len())).collect::<Vec<_>>());
        for wanted in [Provider::LrclibWord, Provider::LrclibSynced, Provider::YoutubeSynced] {
            assert!(found.iter().any(|l| l.provider == wanted && l.lines.len() > 20), "{wanted:?}");
        }
        assert_eq!(found[0].sync, Sync::Word);
    }

    /// Every kind of page, reached the way a finger would.
    #[tokio::test]
    #[ignore]
    async fn opens_real_pages() {
        use pages::{Card, HOME, Kind, Target};
        let api = Api::new(Settings::load()).unwrap();
        let mut home = api.page(&Browse::new(HOME)).await.unwrap();
        assert!(home.kind == Kind::Home && home.chips.len() > 3, "{:?}", home.chips);
        let first = home.shelves.len();
        let after = api.more(home.more.as_ref().unwrap()).await.unwrap();
        pages::add_more(&mut home, &after);
        assert!(home.shelves.len() > first);
        assert!(home.shelves.iter().any(|s| matches!(&s.items, Items::Songs(t) if t.iter().all(|t| t.cover.is_some() && !t.artists.is_empty()))));
        let chip = api.page(&home.chips[0].page).await.unwrap();
        assert!(chip.chips[0].selected);

        let found = api.search("daft punk").await.unwrap();
        let Some(Card { target: Target::Page(artist), round: true, .. }) = &found.top else { panic!("{:?}", found.top) };
        let artist = api.page(artist).await.unwrap();
        assert!(artist.kind == Kind::Artist && artist.tracks.len() > 3 && artist.shelves.len() > 2 && artist.subtitle.contains("audience"), "{artist:?}");
        let mut seen = Vec::new();
        for shelf in &found.shelves {
            let Items::Cards(cards) = &shelf.items else { panic!() };
            let Target::Page(page) = &cards[0].target else { panic!() };
            let page = api.page(page).await.unwrap();
            assert!(!page.title.is_empty() && !page.tracks.is_empty() && page.tracks.iter().all(|t| t.cover.is_some() && (t.duration.is_some() || page.kind == Kind::Artist)), "{page:?}");
            seen.push(page.kind);
        }
        assert_eq!(seen, [Kind::Artist, Kind::Album, Kind::Playlist]);
    }
}
