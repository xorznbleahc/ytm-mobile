//! What plays and what's next. Runs on its own thread, never the interface's: egui
//! doesn't run while the phone is locked, and the next song still has to start.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::output::{self, Snapshot};
use crate::login;
use crate::yt::{Api, Source, Track, sized};

/// How soon a failed look-up of the next song's stream is tried again.
const AGAIN: Duration = Duration::from_secs(60);
/// Stream addresses last about six hours.
const FRESH: Duration = Duration::from_secs(4 * 3600);
/// Back restarts the song after this many seconds, as other players do.
const RESTART: f64 = 3.0;
/// How often Google is asked for the session's newer cookies.
const REFRESH: Duration = Duration::from_secs(600);
const COVERS_KEPT: usize = 200;
pub const COVER_PX: u32 = 544;
pub const THUMB_PX: u32 = 120;

pub enum Cmd {
    Search(String),
    Play(Vec<Track>, usize),
    Toggle,
    Next,
    Previous,
    Seek(f64),
    Cover(String),
    /// The song loaded as this number played to its end, or couldn't go on.
    Ended(u64),
    #[cfg_attr(not(target_os = "ios"), allow(dead_code))]
    Failed(u64, String),
    Found(u64, Result<Vec<Track>, String>),
    Resolved(String, Result<Source, String>),
    /// YouTube holds this song back for so many seconds: its ads would run that long.
    Held(String, f64),
    SignIn,
    /// The sign-in page's cookies, or none when it was closed.
    Cookie(Option<String>),
    SignedIn(Result<bool, String>),
    SignOut,
    Fetched(String, Option<(egui::ColorImage, Vec<u8>)>),
}

#[derive(Default)]
pub struct State {
    pub results: Vec<Track>,
    pub searching: bool,
    pub queue: Vec<Track>,
    pub index: usize,
    /// Its stream is being looked up.
    pub loading: bool,
    pub playing: bool,
    pub position: f64,
    pub length: f64,
    pub error: Option<String>,
    /// Why the song isn't playing yet.
    pub note: Option<String>,
    pub signed_in: bool,
    /// The sign-in page is open, or its session is being checked.
    pub signing_in: bool,
    /// Covers by address; `None` while on their way or when they failed.
    pub covers: HashMap<String, Option<egui::ColorImage>>,
}

impl State {
    pub fn current(&self) -> Option<&Track> {
        self.queue.get(self.index)
    }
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
        let next = s.queue.get(s.index + 1).filter(|_| playing).map(|t| t.id.clone());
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
                    Ok(tracks) => {
                        log::info!("found {} songs", tracks.len());
                        s.results = tracks;
                    }
                    Err(e) => s.error = Some(e),
                }
            }
            Cmd::Found(..) => {}
            Cmd::Play(queue, index) => {
                self.state.lock().unwrap().queue = queue;
                self.go(index);
            }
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
            Cmd::Ended(load) if load == self.load => self.step(),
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
                self.state.lock().unwrap().signed_in = false;
                let api = self.api.clone();
                tokio::spawn(async move { api.sign_out().await });
            }
            Cmd::Cover(url) => self.cover(url),
            Cmd::Fetched(url, image) => {
                let mut s = self.state.lock().unwrap();
                let (image, bytes) = image.unzip();
                if let (Some(bytes), true) = (bytes, s.current().is_some_and(|t| large_cover(t).as_deref() == Some(&*url))) {
                    output::artwork(bytes);
                }
                s.covers.insert(url, image);
            }
        }
    }

    fn step(&mut self) {
        let s = self.state.lock().unwrap();
        let next = s.index + 1;
        let more = next < s.queue.len();
        drop(s);
        if more {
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
        drop(s);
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
        // The playing song's again even when shown before: the lock screen needs its bytes.
        if s.covers.contains_key(&url) && !playing {
            return;
        }
        if s.covers.len() > COVERS_KEPT {
            s.covers.clear();
        }
        s.covers.entry(url.clone()).or_insert(None);
        drop(s);
        let (api, tx) = (self.api.clone(), self.tx.clone());
        tokio::spawn(async move {
            let image = async {
                let bytes = api.image(&url).await?;
                let rgb = image::load_from_memory(&bytes)?.to_rgb8();
                let size = [rgb.width() as usize, rgb.height() as usize];
                anyhow::Ok((egui::ColorImage::from_rgb(size, rgb.as_raw()), bytes))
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
