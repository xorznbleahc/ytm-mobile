//! What plays and what's next. Runs on its own thread, never the interface's: egui
//! doesn't run while the phone is locked, and the next song still has to start.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::output::{self, Snapshot};
use crate::art::{self, Art};
use crate::login;
use crate::lyrics::Lyrics;
use crate::translate::Extras;
use crate::pages::{self, Browse, Found, Page, Rating};
use crate::yt::{Api, Source, Track, sized};

/// How soon a failed look-up of the next song's stream is tried again.
const AGAIN: Duration = Duration::from_secs(60);
/// Stream addresses last about six hours.
const FRESH: Duration = Duration::from_secs(4 * 3600);
/// Back restarts the song after this many seconds, as other players do.
const RESTART: f64 = 3.0;
/// How often Google is asked for the session's newer cookies.
const REFRESH: Duration = Duration::from_secs(600);
pub const COVER_PX: u32 = 544;
pub const THUMB_PX: u32 = 120;

pub enum Cmd {
    Search(String),
    Play(Vec<Track>, usize),
    /// Play these in a random order, and go on doing so.
    PlayShuffled(Vec<Track>),
    /// Play the queue's song number so many.
    Jump(usize),
    Shuffle,
    Repeat,
    /// Follow the playing song with songs like it.
    Radio,
    Tuned(String, Result<Vec<Track>, String>),
    /// Rate the playing song; the same again takes it back.
    Rate(Rating),
    /// A song's rating as YouTube has it, and why when a new one didn't take.
    Rated(String, Rating, Option<String>),
    /// Look up a song's lyrics; it's so many seconds long. On NetEase too, if so.
    Lyrics(Track, f64, bool),
    Sung(String, Result<Vec<Lyrics>, String>),
    /// Look up a translation into a language, if there is one, and the Latin letters, to keep
    /// under a name.
    Extras(String, Vec<String>, Option<String>, Option<&'static str>, bool),
    Extra(String, Extras),
    /// Load a page, again when it's there already.
    Open(Browse),
    /// Load what comes after a page.
    More(Browse),
    Toggle,
    Next,
    Previous,
    Seek(f64),
    Cover(String),
    /// The song loaded as this number played to its end, or couldn't go on.
    Ended(u64),
    #[cfg_attr(not(target_os = "ios"), allow(dead_code))]
    Failed(u64, String),
    Found(u64, Result<Found, String>),
    Opened(Browse, Result<Page, String>),
    After(Browse, Option<serde_json::Value>),
    Resolved(String, Result<Source, String>),
    /// YouTube holds this song back for so many seconds: its ads would run that long.
    Held(String, f64),
    SignIn,
    /// The sign-in page's cookies, or none when it was closed.
    Cookie(Option<String>),
    SignedIn(Result<bool, String>),
    SignOut,
    SignedOut,
    Fetched(String, Option<Fetched>),
}

pub struct Fetched {
    image: egui::ColorImage,
    bytes: Vec<u8>,
    /// Worked out for the playing song's.
    art: Option<Art>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Default)]
pub struct State {
    pub results: Arc<Found>,
    pub searching: bool,
    /// `None` while on its way.
    pub pages: HashMap<Browse, Option<Result<Arc<Page>, String>>>,
    pub queue: Vec<Track>,
    pub index: usize,
    /// While shuffled, the queue in its own order.
    pub unshuffled: Option<Vec<Track>>,
    pub repeat: Repeat,
    /// Its stream is being looked up.
    pub loading: bool,
    pub playing: bool,
    pub position: f64,
    pub length: f64,
    pub error: Option<String>,
    /// Why the song isn't playing yet.
    pub note: Option<String>,
    pub signed_in: bool,
    /// How the account rated the songs played, by ID.
    pub ratings: HashMap<String, Rating>,
    /// Lyrics by song, from every source that has them: `None` while on their way.
    pub lyrics: HashMap<String, Option<Result<Arc<Vec<Lyrics>>, String>>>,
    /// Translations by the name they were asked for under: `None` while on their way.
    pub extras: HashMap<String, Option<Arc<Extras>>>,
    /// The sign-in page is open, or its session is being checked.
    pub signing_in: bool,
    /// Covers by address; `None` while on their way or when they failed.
    pub covers: HashMap<String, Option<egui::ColorImage>>,
    /// The playing song's cover as a backdrop, and that cover's address.
    pub art: Option<(String, Art)>,
}

impl State {
    pub fn current(&self) -> Option<&Track> {
        self.queue.get(self.index)
    }

    pub fn rating(&self) -> Rating {
        self.current().and_then(|t| self.ratings.get(&t.id)).copied().unwrap_or_default()
    }

    /// The playing song goes on, with these after it in place of the queue.
    fn tune(&mut self, songs: Vec<Track>) {
        let Some(now) = self.current().cloned() else { return };
        self.queue = songs.into_iter().filter(|t| t.id != now.id).collect();
        self.queue.insert(0, now);
        (self.index, self.unshuffled) = (0, None);
    }

    /// The song after this one.
    fn next(&self) -> Option<usize> {
        let next = self.index + 1;
        if next < self.queue.len() { Some(next) } else { (self.repeat == Repeat::All && !self.queue.is_empty()).then_some(0) }
    }

    /// Shuffle what isn't playing, the playing song first; or put the queue back in order.
    fn shuffle(&mut self, on: bool) {
        if let Some(queue) = self.unshuffled.take() {
            let id = self.current().map(|t| t.id.clone());
            self.index = queue.iter().position(|t| Some(&t.id) == id.as_ref()).unwrap_or(0);
            self.queue = queue;
        }
        if on && self.index < self.queue.len() {
            self.unshuffled = Some(self.queue.clone());
            self.queue.swap(0, self.index);
            self.index = 0;
            for i in (2..self.queue.len()).rev() {
                self.queue.swap(i, 1 + random(i));
            }
        }
    }
}

/// A number under `n`.
fn random(n: usize) -> usize {
    use std::hash::{BuildHasher, RandomState};
    (RandomState::new().hash_one(n) % n as u64) as usize
}

/// A song's stream: being looked up, its address, or not found.
#[derive(Clone)]
enum Stream {
    Looking,
    Ready(Source),
    Failed,
}

#[derive(Clone)]
pub struct Player {
    pub tx: UnboundedSender<Cmd>,
    state: Arc<Mutex<State>>,
}

impl Player {
    pub fn start(ctx: egui::Context) -> anyhow::Result<Self> {
        let (tx, rx) = unbounded_channel();
        let state = Arc::new(Mutex::new(State::default()));
        output::init(tx.clone(), ctx.clone());
        let api = Arc::new(Api::new()?);
        let engine = Engine { api, tx: tx.clone(), state: state.clone(), ctx, load: 0, search: 0, streams: HashMap::new(), waiting: None, retried: false };
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        std::thread::Builder::new().name("player".into()).spawn(move || runtime.block_on(engine.run(rx)))?;
        Ok(Self { tx, state })
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

struct Engine {
    api: Arc<Api>,
    tx: UnboundedSender<Cmd>,
    state: Arc<Mutex<State>>,
    ctx: egui::Context,
    /// Counts loads and searches, so a late answer about an earlier one is told apart.
    load: u64,
    search: u64,
    streams: HashMap<String, (Stream, Instant)>,
    /// The song to start, and where, once its stream is known.
    waiting: Option<(String, f64)>,
    retried: bool,
}

impl Engine {
    async fn run(mut self, mut rx: UnboundedReceiver<Cmd>) {
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        let (api, tx) = (self.api.clone(), self.tx.clone());
        tokio::spawn(async move {
            let _ = tx.send(Cmd::SignedIn(Ok(api.signed_in().await)));
            #[cfg(target_os = "ios")]
            if std::env::var_os("YTM_TEST_SIGN_IN").is_some() {
                api.try_solver().await;
                let _ = tx.send(Cmd::SignIn);
            }
            loop {
                api.refresh().await;
                tokio::time::sleep(REFRESH).await;
            }
        });
        loop {
            tokio::select! {
                cmd = rx.recv() => match cmd {
                    Some(cmd) => self.handle(cmd),
                    None => return,
                },
                _ = tick.tick() => {
                    if !self.tick() { continue }
                }
            }
            output::repaint(&self.ctx);
        }
    }

    /// Whether anything shown changed.
    fn tick(&mut self) -> bool {
        let Snapshot { load, position, length, playing } = output::snapshot();
        if load != self.load || self.waiting.is_some() {
            return false;
        }
        let mut s = self.state.lock().unwrap();
        let changed = s.playing != playing || s.position != position;
        (s.playing, s.position) = (playing, position);
        if length > 0.0 {
            s.length = length;
        }
        // The next song's stream is known early, so it starts at once: iOS suspends a
        // locked phone's app soon after the sound stops.
        let next = s.next().filter(|_| playing).map(|i| s.queue[i].id.clone());
        drop(s);
        if let Some(id) = next
            && !matches!(self.streams.get(&id), Some((Stream::Failed, when)) if when.elapsed() < AGAIN)
        {
            self.resolve(id);
        }
        changed
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Search(query) => {
                self.search += 1;
                let mut s = self.state.lock().unwrap();
                (s.searching, s.error) = (true, None);
                let (api, tx, n) = (self.api.clone(), self.tx.clone(), self.search);
                tokio::spawn(async move {
                    let found = api.search(&query).await.map_err(|e| message(&e));
                    let _ = tx.send(Cmd::Found(n, found));
                });
            }
            Cmd::Found(n, found) if n == self.search => {
                let mut s = self.state.lock().unwrap();
                s.searching = false;
                match found {
                    Ok(found) => {
                        log::info!("found {} songs", found.songs.len());
                        s.results = found.into();
                    }
                    Err(e) => s.error = Some(e),
                }
            }
            Cmd::Found(..) => {}
            Cmd::Open(page) => {
                let mut s = self.state.lock().unwrap();
                // One that's there stays until the new one is.
                if !matches!(s.pages.get(&page), Some(Some(Ok(_)))) {
                    s.pages.insert(page.clone(), None);
                }
                let (api, tx) = (self.api.clone(), self.tx.clone());
                tokio::spawn(async move {
                    let opened = api.page(&page).await.map_err(|e| message(&e));
                    let _ = tx.send(Cmd::Opened(page, opened));
                });
            }
            Cmd::Opened(page, opened) => {
                let mut s = self.state.lock().unwrap();
                match (&opened, s.pages.get(&page)) {
                    (Err(e), Some(Some(Ok(_)))) => log::warn!("reloading a page: {e}"),
                    _ => _ = s.pages.insert(page, Some(opened.map(Arc::new))),
                }
            }
            Cmd::More(page) => {
                let mut s = self.state.lock().unwrap();
                let Some(Some(Ok(there))) = s.pages.get_mut(&page) else { return };
                let Some(token) = Arc::make_mut(there).more.take() else { return };
                let (api, tx) = (self.api.clone(), self.tx.clone());
                tokio::spawn(async move {
                    let after = api.more(&token).await.inspect_err(|e| log::warn!("the rest of a page: {e:#}")).ok();
                    let _ = tx.send(Cmd::After(page, after));
                });
            }
            Cmd::After(page, after) => {
                if let (Some(Some(Ok(there))), Some(v)) = (self.state.lock().unwrap().pages.get_mut(&page), after) {
                    pages::add_more(Arc::make_mut(there), &v);
                }
            }
            Cmd::Play(queue, index) => {
                let mut s = self.state.lock().unwrap();
                let shuffled = s.unshuffled.take().is_some();
                (s.queue, s.index) = (queue, index);
                s.shuffle(shuffled);
                let index = s.index;
                drop(s);
                self.go(index);
            }
            Cmd::PlayShuffled(queue) if queue.is_empty() => {}
            Cmd::PlayShuffled(queue) => {
                let mut s = self.state.lock().unwrap();
                (s.unshuffled, s.index, s.queue) = (None, random(queue.len()), queue);
                s.shuffle(true);
                drop(s);
                self.go(0);
            }
            Cmd::Jump(index) => self.go(index),
            Cmd::Shuffle => {
                let mut s = self.state.lock().unwrap();
                let on = s.unshuffled.is_none();
                s.shuffle(on);
            }
            Cmd::Repeat => {
                let mut s = self.state.lock().unwrap();
                s.repeat = match s.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                };
            }
            Cmd::Radio => {
                let Some(id) = self.state.lock().unwrap().current().map(|t| t.id.clone()) else { return };
                let (api, tx) = (self.api.clone(), self.tx.clone());
                tokio::spawn(async move {
                    let songs = api.radio(&id).await.map_err(|e| message(&e));
                    let _ = tx.send(Cmd::Tuned(id, songs));
                });
            }
            Cmd::Tuned(id, songs) => {
                let mut s = self.state.lock().unwrap();
                // Another song by now: its queue stays.
                if s.current().is_some_and(|t| t.id == id) {
                    match songs {
                        Ok(songs) => s.tune(songs),
                        Err(e) => s.note = Some(e),
                    }
                }
            }
            Cmd::Rate(rating) => {
                let mut s = self.state.lock().unwrap();
                let Some(id) = s.current().map(|t| t.id.clone()) else { return };
                if !s.signed_in {
                    s.note = Some("Sign in from Library to rate songs.".into());
                    return;
                }
                let was = s.rating();
                let rating = if rating == was { Rating::None } else { rating };
                // Shown at once, before YouTube answers.
                s.ratings.insert(id.clone(), rating);
                let (api, tx) = (self.api.clone(), self.tx.clone());
                tokio::spawn(async move {
                    if let Err(e) = api.rate(&id, rating).await {
                        let _ = tx.send(Cmd::Rated(id, was, Some(message(&e))));
                    }
                });
            }
            Cmd::Rated(id, rating, why) => {
                let mut s = self.state.lock().unwrap();
                // One tapped meanwhile stays.
                if why.is_some() || !s.ratings.contains_key(&id) {
                    s.ratings.insert(id, rating);
                }
                s.note = why.or(s.note.take());
            }
            Cmd::Lyrics(track, length, netease) => {
                self.state.lock().unwrap().lyrics.insert(track.id.clone(), None);
                let (api, tx) = (self.api.clone(), self.tx.clone());
                tokio::spawn(async move {
                    let lyrics = api.lyrics(&track, length, netease).await.map_err(|e| message(&e));
                    let _ = tx.send(Cmd::Sung(track.id, lyrics));
                });
            }
            Cmd::Sung(id, lyrics) => _ = self.state.lock().unwrap().lyrics.insert(id, Some(lyrics.map(Arc::new))),
            Cmd::Extras(name, lines, lang, target, romanize) => {
                self.state.lock().unwrap().extras.insert(name.clone(), None);
                let (api, tx) = (self.api.clone(), self.tx.clone());
                tokio::spawn(async move {
                    // The lyrics stay as they are without them.
                    let extras = api.extras(&lines, lang.as_deref(), target, romanize).await;
                    let extras = extras.inspect_err(|e| log::warn!("translation: {e:#}")).unwrap_or_default();
                    let _ = tx.send(Cmd::Extra(name, extras));
                });
            }
            Cmd::Extra(name, extras) => _ = self.state.lock().unwrap().extras.insert(name, Some(Arc::new(extras))),
            Cmd::Toggle => {
                let s = self.state.lock().unwrap();
                let (index, idle) = (s.index, s.error.is_some() && !s.loading);
                let any = s.current().is_some();
                drop(s);
                if idle && any {
                    self.go(index);
                } else if any && self.waiting.is_none() {
                    output::toggle();
                }
            }
            Cmd::Next => self.step(),
            Cmd::Previous => {
                let s = self.state.lock().unwrap();
                let (index, restart) = (s.index, s.position > RESTART || s.index == 0);
                drop(s);
                if restart { self.seek(0.0) } else { self.go(index - 1) }
            }
            Cmd::Seek(to) => self.seek(to),
            Cmd::Ended(load) if load == self.load => {
                let s = self.state.lock().unwrap();
                let again = (s.repeat == Repeat::One).then_some(s.index);
                drop(s);
                match again {
                    Some(index) => self.go(index),
                    None => self.step(),
                }
            }
            Cmd::Failed(load, e) if load == self.load && self.waiting.is_none() => {
                log::warn!("playback failed: {e}");
                let s = self.state.lock().unwrap();
                let Some((id, at)) = s.current().map(|t| (t.id.clone(), s.position)) else { return };
                drop(s);
                // The address may have run out: once, look it up again and go on from there.
                if std::mem::replace(&mut self.retried, true) {
                    let mut s = self.state.lock().unwrap();
                    (s.playing, s.error) = (false, Some(e));
                } else {
                    self.streams.remove(&id);
                    self.begin(id, at);
                }
            }
            Cmd::Ended(_) | Cmd::Failed(..) => {}
            Cmd::Resolved(id, stream) => {
                let error = stream.as_ref().err().cloned();
                self.streams.insert(id.clone(), (stream.map_or(Stream::Failed, Stream::Ready), Instant::now()));
                if let Some((_, at)) = self.waiting.clone().filter(|(w, _)| *w == id) {
                    match error {
                        None => self.begin(id, at),
                        Some(e) => {
                            self.waiting = None;
                            let mut s = self.state.lock().unwrap();
                            (s.loading, s.playing, s.error, s.note) = (false, false, Some(e), None);
                        }
                    }
                }
            }
            Cmd::Held(id, seconds) => {
                if self.waiting.as_ref().is_some_and(|(w, _)| *w == id) {
                    self.state.lock().unwrap().note = Some(format!("YouTube starts this song in about {:.0} s", seconds.ceil()));
                }
            }
            Cmd::SignIn => {
                if !std::mem::replace(&mut self.state.lock().unwrap().signing_in, true) {
                    login::open(self.tx.clone());
                }
            }
            Cmd::Cookie(None) => self.state.lock().unwrap().signing_in = false,
            Cmd::Cookie(Some(cookie)) => {
                let (api, tx) = (self.api.clone(), self.tx.clone());
                tokio::spawn(async move {
                    let _ = tx.send(Cmd::SignedIn(api.sign_in(&cookie).await.map(|()| true).map_err(|e| message(&e))));
                });
            }
            Cmd::SignedIn(done) => {
                let mut s = self.state.lock().unwrap();
                let was_asked = std::mem::take(&mut s.signing_in);
                match done {
                    Ok(signed_in) => {
                        if was_asked {
                            // They're this account's now.
                            s.pages.clear();
                            s.ratings.clear();
                        }
                        s.signed_in = signed_in;
                        log::info!("signed {}", if signed_in { "in" } else { "out" });
                        // The song that needed it.
                        let again = (was_asked && s.error.take().is_some() && s.current().is_some()).then_some(s.index);
                        drop(s);
                        if let Some(index) = again {
                            self.go(index);
                        }
                    }
                    Err(e) => {
                        log::warn!("signing in: {e}");
                        s.error = Some(e);
                    }
                }
            }
            Cmd::SignOut => {
                let mut s = self.state.lock().unwrap();
                s.signed_in = false;
                let (api, tx) = (self.api.clone(), self.tx.clone());
                tokio::spawn(async move {
                    api.sign_out().await;
                    let _ = tx.send(Cmd::SignedOut);
                });
            }
            Cmd::SignedOut => {
                let mut s = self.state.lock().unwrap();
                s.pages.clear();
                s.ratings.clear();
            }
            Cmd::Cover(url) => self.cover(url),
            Cmd::Fetched(url, image) => {
                let mut s = self.state.lock().unwrap();
                let image = image.map(|Fetched { image, bytes, art }| {
                    if s.current().is_some_and(|t| large_cover(t).as_deref() == Some(&*url)) {
                        output::artwork(bytes);
                        s.art = art.map(|art| (url.clone(), art)).or(s.art.take());
                    }
                    image
                });
                s.covers.insert(url, image);
            }
        }
    }

    fn step(&mut self) {
        let s = self.state.lock().unwrap();
        let next = s.next();
        drop(s);
        if let Some(next) = next {
            self.go(next);
        } else {
            output::pause();
            self.seek(0.0);
        }
    }

    fn seek(&mut self, to: f64) {
        self.state.lock().unwrap().position = to;
        match &mut self.waiting {
            Some((_, at)) => *at = to,
            None => output::seek(to),
        }
    }

    /// Play the queue's song `index` from its start.
    fn go(&mut self, index: usize) {
        self.retried = false;
        let mut s = self.state.lock().unwrap();
        let Some(track) = s.queue.get(index).cloned() else { return };
        s.index = index;
        s.position = 0.0;
        s.length = track.duration.unwrap_or(0).into();
        let unrated = s.signed_in && !s.ratings.contains_key(&track.id);
        drop(s);
        if unrated {
            let (api, tx, id) = (self.api.clone(), self.tx.clone(), track.id.clone());
            tokio::spawn(async move {
                match api.rating(&id).await {
                    Ok(rating) => _ = tx.send(Cmd::Rated(id, rating, None)),
                    Err(e) => log::warn!("rating of {id}: {e:#}"),
                }
            });
        }
        // A new number at once: whatever the last song still reports is about the last song.
        self.load += 1;
        output::describe(self.load, &track);
        if let Some(url) = large_cover(&track) {
            self.cover(url);
        }
        self.begin(track.id, 0.0);
    }

    /// Start song `id` at `at` seconds, now if its stream is known, else once it is.
    fn begin(&mut self, id: String, at: f64) {
        let known = match self.streams.get(&id) {
            Some((Stream::Ready(source), when)) if when.elapsed() < FRESH => Some(source.clone()),
            _ => None,
        };
        let mut s = self.state.lock().unwrap();
        (s.error, s.note) = (None, None);
        s.loading = known.is_none();
        drop(s);
        match known {
            Some(source) => {
                self.waiting = None;
                output::load(self.load, &source, at);
            }
            None => {
                self.waiting = Some((id.clone(), at));
                self.resolve(id);
            }
        }
    }

    fn resolve(&mut self, id: String) {
        match self.streams.get(&id) {
            Some((Stream::Looking, _)) => return,
            Some((Stream::Ready(_), when)) if when.elapsed() < FRESH => return,
            _ => {}
        }
        self.streams.insert(id.clone(), (Stream::Looking, Instant::now()));
        let (api, tx) = (self.api.clone(), self.tx.clone());
        tokio::spawn(async move {
            let held = |seconds| _ = tx.send(Cmd::Held(id.clone(), seconds));
            let stream = api.stream(&id, held).await.map_err(|e| message(&e));
            let _ = tx.send(Cmd::Resolved(id, stream));
        });
    }

    fn cover(&mut self, url: String) {
        let mut s = self.state.lock().unwrap();
        let playing = s.current().and_then(large_cover).as_deref() == Some(&*url);
        s.covers.entry(url.clone()).or_insert(None);
        drop(s);
        let (api, tx) = (self.api.clone(), self.tx.clone());
        tokio::spawn(async move {
            let image = async {
                let bytes = api.image(&url).await?;
                let rgb = image::load_from_memory(&bytes)?.to_rgb8();
                let size = [rgb.width() as usize, rgb.height() as usize];
                anyhow::Ok(Fetched { image: egui::ColorImage::from_rgb(size, rgb.as_raw()), bytes, art: playing.then(|| art::process(&rgb)) })
            };
            let image = image.await.inspect_err(|e| log::warn!("cover: {e:#}")).ok();
            let _ = tx.send(Cmd::Fetched(url, image));
        });
    }
}

pub fn large_cover(t: &Track) -> Option<String> {
    t.cover.as_deref().map(|u| sized(u, COVER_PX))
}

fn message(e: &anyhow::Error) -> String {
    match e.downcast_ref::<reqwest::Error>() {
        Some(r) if r.is_connect() || r.is_timeout() => "No connection to YouTube Music. Check your internet and try again.".into(),
        Some(r) => format!("YouTube Music didn't answer as expected ({}).", r.status().map_or("no status".into(), |s| s.to_string())),
        None => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The screens mark a cover as on its way before they ask for it.
    #[test]
    fn fetches_a_cover_the_screen_marked() {
        let host = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        host.set_nonblocking(true).unwrap();
        let url = format!("http://{}/cover", host.local_addr().unwrap());
        let player = Player::start(egui::Context::default()).unwrap();
        player.state().covers.insert(url.clone(), None);
        player.send(Cmd::Cover(url));
        let start = Instant::now();
        while host.accept().is_err() {
            assert!(start.elapsed() < Duration::from_secs(5), "never asked for");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn shuffling_keeps_the_song_and_the_order() {
        let queue: Vec<Track> = (0..30).map(|i| Track { id: i.to_string(), ..Default::default() }).collect();
        let mut s = State { queue: queue.clone(), index: 7, ..Default::default() };
        s.shuffle(true);
        assert!(s.index == 0 && s.current() == Some(&queue[7]) && s.queue[1..] != queue[1..]);
        let mut same = s.queue.clone();
        same.sort_by_key(|t| t.id.parse::<u32>().unwrap());
        assert_eq!(same, queue);
        s.index = 4;
        let playing = s.current().cloned();
        s.shuffle(false);
        assert!(s.queue == queue && s.current().cloned() == playing && s.unshuffled.is_none());
        s.index = 29;
        assert_eq!(s.next(), None);
        s.repeat = Repeat::All;
        assert_eq!(s.next(), Some(0));
        State::default().shuffle(true);

        // A radio leads with the song it's for.
        s.index = 3;
        s.tune(vec![queue[3].clone(), queue[9].clone()]);
        assert!(s.index == 0 && s.queue == [queue[3].clone(), queue[9].clone()]);
    }
}
