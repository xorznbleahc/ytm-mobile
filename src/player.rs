//! What plays and what's next. Runs on its own thread, never the interface's: egui
//! doesn't run while the phone is locked, and the next song still has to start.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::output;
use crate::art::{self, Art};
use crate::login;
use crate::lyrics::Lyrics;
use crate::translate::Extras;
use crate::pages::{self, Browse, Channel, Found, Page, Rating};
use crate::settings::{self, Settings};
use crate::sound::{self, Snapshot, Sound};
use crate::themes::{self, Theme};
use crate::versions::{Film, Version};
use crate::yt::{Api, Source, Track, sized};

/// How soon a failed look-up of the next song's stream is tried again.
const AGAIN: Duration = Duration::from_secs(60);
/// Stream addresses last about six hours.
const FRESH: Duration = Duration::from_secs(4 * 3600);
/// Back restarts the song after this many seconds, as other players do.
const RESTART: f64 = 3.0;
/// How often Google is asked for the session's newer cookies.
const REFRESH: Duration = Duration::from_secs(600);
/// The next song is got ready this long before this one ends (s).
const EARLY: f64 = 40.0;
/// The most a quiet song is turned up (dB): past this its peaks would be held down all the time.
const MAX_BOOST: f32 = 6.0;
/// How long a song waits to know whether it plays as its other version.
const PAIRED_WITHIN: Duration = Duration::from_secs(8);
/// How often the queue and the place in it are written down while a song plays.
const NOTED: Duration = Duration::from_secs(10);
/// A song that plays this long (s) isn't being skipped over: its other version is got ready.
const SETTLED: f64 = 2.0;
/// A song counts as listened to after this many seconds.
const HEARD: f64 = 5.0;
const HISTORY_KEPT: usize = 200;
/// Smart shuffle mixes one song in after this many.
const MIXED_AFTER: usize = 3;
pub const COVER_PX: u32 = 544;
pub const THUMB_PX: u32 = 120;

pub enum Cmd {
    /// Settings changed.
    Settings(Box<Settings>),
    ClearHistory,
    /// Forget the pages, covers and lyrics loaded.
    ClearCache,
    /// List the account's channels.
    Channels,
    Listed(Result<(Vec<Channel>, Option<String>), String>),
    /// List the shared themes.
    Themes,
    Themed(Result<Arc<[Arc<Theme>]>, String>),
    /// Songs like this one, for after the queue's end; or to mix into it.
    Follow(String, Result<Vec<Track>, String>),
    Mixed(String, Result<Vec<Track>, String>),
    /// YouTube took a dislike of this song.
    Disliked(String),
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
    /// Play the music video, or the song, of this queue's from here on.
    Side(bool),
    /// A track's other version, if it has one.
    Paired(String, Option<Version>),
    /// The picture of this video didn't load.
    Unseen(String, String),
    Tuned(String, Result<Vec<Track>, String>),
    /// Rate the playing song; the same again takes it back.
    Rate(Rating),
    /// A song's rating as YouTube has it, and why when a new one didn't take.
    Rated(String, Rating, Option<String>),
    /// Look up a song's lyrics; it's so many seconds long.
    Lyrics(Track, f64),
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
    Failed(u64, String),
    /// The one got ready as this number plays now, right after the one before it.
    Went(u64),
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

/// A picture to come.
#[derive(Clone, Debug, PartialEq)]
pub struct Coming {
    pub film: Film,
    /// How much further on it is than the song (s).
    pub offset: f64,
    /// The load it comes with; 0 while it isn't asked for.
    pub load: u64,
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
    /// The side picked by hand for this queue: its music videos, or its songs.
    pub side: Option<bool>,
    /// Tracks' other versions by ID: `None` while looked up.
    pub versions: HashMap<String, Option<Option<Version>>>,
    /// What plays in place of the queue's song.
    pub version: Option<Version>,
    /// It plays with its moving picture, and that once it's known.
    pub picture: bool,
    pub film: Option<Film>,
    /// The side picked is on its way; what played plays on until it's here.
    pub turning: bool,
    /// The music video's picture, got ready before the song turns to it.
    pub coming: Option<Coming>,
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
    /// The account's channels, and the page ID of the one in use: `None` until asked for, then
    /// until they're here.
    #[allow(clippy::type_complexity)]
    pub channels: Option<Option<Result<(Vec<Channel>, Option<String>), String>>>,
    /// The shared themes: `None` until asked for, then last time's until the site answers;
    /// and why it didn't.
    pub themes: Option<Arc<[Arc<Theme>]>>,
    pub themes_error: Option<String>,
    /// The songs listened to, the last one first.
    pub history: Vec<Track>,
    /// Which of the queue have started playing.
    pub played: HashSet<String>,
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

    /// What plays: the queue's song, or its other version.
    pub fn sounding(&self) -> Option<&Track> {
        self.version.as_ref().map(|v| &v.track).or_else(|| self.current())
    }

    /// Whether the playing song is there both as a song and as a video.
    pub fn both(&self) -> bool {
        self.current().is_some_and(|t| t.video || matches!(self.versions.get(&t.id), Some(Some(Some(_)))))
    }

    /// The playing song's version that doesn't play, and how much further on it is.
    fn other(&self) -> Option<(Track, f64)> {
        let t = self.current()?;
        match &self.version {
            Some(v) => Some((t.clone(), -v.offset)),
            None => self.versions.get(&t.id)?.as_ref()?.as_ref().map(|v| (v.track.clone(), v.offset)),
        }
    }

    /// The place in the queue's own song.
    fn place(&self) -> f64 {
        (self.position - self.version.as_ref().map_or(0.0, |v| v.offset)).max(0.0)
    }

    /// What a song of the queue plays as, and whether with its picture; `None` while its
    /// other version is looked up.
    fn plays_as(&self, t: &Track, settings: &Settings) -> Option<(Option<Version>, bool)> {
        let video = self.side.unwrap_or(settings.on(settings::SHOW_VIDEOS));
        // Videos on in Settings leaves songs be: only one picked by hand plays in their place.
        let other = if t.video { t.official && !video && (self.side.is_some() || settings.on(settings::PLAY_SONGS)) } else { self.side == Some(true) };
        if !other {
            return Some((None, t.video && video));
        }
        let version = self.versions.get(&t.id)?.clone()?;
        let moves = version.as_ref().map_or(t.video, |v| v.track.video);
        Some((version, video && moves))
    }

    /// Start `t` as what it plays as, from `at` in its own time; from where that is.
    fn take(&mut self, t: &Track, (version, picture): (Option<Version>, bool), at: f64) -> f64 {
        let length = f64::from(version.as_ref().map_or(t.duration, |v| v.track.duration).unwrap_or(0));
        // One that starts, starts at its own start, with the intro it may have.
        let offset = version.as_ref().filter(|_| at > 0.0).map_or(0.0, |v| v.offset);
        let end = if length > 1.0 { length - 1.0 } else { f64::MAX };
        self.position = if offset == 0.0 && version.is_none() { at } else { (at + offset).clamp(0.0, end) };
        (self.version, self.picture, self.length) = (version, picture, length);
        self.film = None;
        self.position
    }

    pub fn rating(&self) -> Rating {
        self.current().and_then(|t| self.ratings.get(&t.id)).copied().unwrap_or_default()
    }

    /// The playing song goes on, with these after it in place of the queue.
    fn tune(&mut self, songs: Vec<Track>) {
        let Some(now) = self.current().cloned() else { return };
        self.queue = songs.into_iter().filter(|t| t.id != now.id).collect();
        self.queue.insert(0, now);
        self.played.clear();
        (self.index, self.unshuffled) = (0, None);
    }

    /// The song after this one.
    fn next(&self) -> Option<usize> {
        let next = self.index + 1;
        if next < self.queue.len() { Some(next) } else { (self.repeat == Repeat::All && !self.queue.is_empty()).then_some(0) }
    }

    /// Shuffle what isn't playing, the playing song first; or put the queue back in order.
    /// With `unplayed`, an album's songs that have played stay before it.
    fn shuffle(&mut self, on: bool, unplayed: bool) {
        if let Some(queue) = self.unshuffled.take() {
            let now = self.current().cloned();
            self.queue = queue;
            self.index = self.queue.iter().position(|t| Some(&t.id) == now.as_ref().map(|t| &t.id)).unwrap_or_else(|| {
                // One mixed in: it plays on before the rest.
                self.queue.splice(0..0, now);
                0
            });
        }
        if on && let Some(now) = self.current().cloned() {
            let album = now.album.is_some() && self.queue.iter().all(|t| t.album == now.album);
            self.unshuffled = Some(self.queue.clone());
            self.queue.remove(self.index);
            let (mut before, mut after): (Vec<_>, Vec<_>) = std::mem::take(&mut self.queue).into_iter().partition(|t| unplayed && album && self.played.contains(&t.id));
            for i in (1..after.len()).rev() {
                after.swap(i, random(i + 1));
            }
            self.index = before.len();
            before.push(now);
            before.append(&mut after);
            self.queue = before;
        }
    }

    /// Add songs to the queue's end, those that aren't in it yet.
    fn follow(&mut self, songs: Vec<Track>) {
        let new: Vec<Track> = songs.into_iter().filter(|t| self.queue.iter().all(|q| q.id != t.id)).collect();
        if let Some(queue) = &mut self.unshuffled {
            queue.extend(new.iter().cloned());
        }
        self.queue.extend(new);
    }

    /// Mix songs into the shuffled ones to come, one after every few.
    fn mix(&mut self, songs: Vec<Track>) {
        if self.unshuffled.is_none() {
            return;
        }
        let mut new = songs.into_iter().filter(|t| self.queue.iter().all(|q| q.id != t.id)).collect::<Vec<_>>().into_iter();
        let mut at = self.index + 1 + MIXED_AFTER;
        while at <= self.queue.len()
            && let Some(t) = new.next()
        {
            self.queue.insert(at, t);
            at += MIXED_AFTER + 1;
        }
    }

    /// Take out the songs mixed in that are still to come.
    fn unmix(&mut self) {
        let Some(own) = &self.unshuffled else { return };
        let mut i = 0;
        self.queue.retain(|t| {
            i += 1;
            i <= self.index + 1 || own.iter().any(|o| o.id == t.id)
        });
    }

    /// Take the songs Settings hides out of everything loaded; the one playing stays.
    fn hide(&mut self, settings: &Settings) {
        for page in self.pages.values_mut().flatten().flatten() {
            pages::hide(Arc::make_mut(page), settings);
        }
        hide_found(Arc::make_mut(&mut self.results), settings);
        let before = self.queue.iter().take(self.index).filter(|t| settings.hides(t)).count();
        let mut i = 0;
        self.queue.retain(|t| {
            i += 1;
            i == self.index + 1 || !settings.hides(t)
        });
        self.index -= before;
        let now = self.current().map(|t| t.id.clone());
        if let Some(queue) = &mut self.unshuffled {
            queue.retain(|t| Some(&t.id) == now.as_ref() || !settings.hides(t));
        }
    }

    /// As it's kept for the next start.
    fn written(&self) -> Value {
        let songs = |queue: &[Track]| queue.iter().map(Track::to_json).collect::<Vec<_>>();
        json!({"queue": songs(&self.queue), "index": self.index, "position": self.place(), "unshuffled": self.unshuffled.as_deref().map(songs)})
    }

    fn read(&mut self, kept: &Value) {
        let songs = |v: &Value| v.as_array().map(|a| a.iter().filter_map(Track::from_json).collect::<Vec<_>>());
        self.queue = songs(&kept["queue"]).unwrap_or_default();
        self.unshuffled = songs(&kept["unshuffled"]);
        self.index = kept["index"].as_u64().unwrap_or(0) as usize;
        if self.index >= self.queue.len() {
            self.index = 0;
        }
        self.position = kept["position"].as_f64().unwrap_or(0.0);
        self.length = self.current().and_then(|t| t.duration).unwrap_or(0).into();
    }
}

fn hide_found(found: &mut Found, settings: &Settings) {
    found.songs.retain(|t| !settings.hides(t));
    found.top = found.top.take().filter(|c| pages::shows(c, settings));
    pages::hide_shelves(&mut found.shelves, settings);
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

/// The song got ready to go on with.
struct Next {
    /// Its load's number.
    load: u64,
    index: usize,
    /// The queue's song, and what it plays as.
    track: Track,
    plays_as: (Option<Version>, bool),
}

impl Next {
    /// What its stream goes by.
    fn id(&self) -> &str {
        self.plays_as.0.as_ref().map_or(&self.track.id, |v| &v.track.id)
    }
}

#[derive(Clone)]
pub struct Player {
    pub tx: UnboundedSender<Cmd>,
    state: Arc<Mutex<State>>,
}

impl Player {
    pub fn start(ctx: egui::Context, settings: Settings) -> anyhow::Result<Self> {
        let (tx, rx) = unbounded_channel();
        let mut state = State { history: settings::kept("history").as_array().map(|a| a.iter().filter_map(Track::from_json).collect()).unwrap_or_default(), ..Default::default() };
        // The checks on a simulator start with nothing.
        if (settings.on(settings::PICK_UP) || settings.on(settings::RESUME)) && std::env::var_os("YTM_TEST_QUERY").is_none() {
            state.read(&settings::kept("queue"));
        }
        let state = Arc::new(Mutex::new(state));
        output::init(tx.clone(), ctx.clone());
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        sound::init(tx.clone(), runtime.handle().clone())?;
        sound::set(sound(&settings));
        let api = Arc::new(Api::new(settings.clone())?);
        let engine = Engine { settings, awake: false, asked: None, noted: Instant::now(), heard: 0, api, tx: tx.clone(), state: state.clone(), ctx, load: 0, loads: 0, ready: None, search: 0, streams: HashMap::new(), waiting: None, retried: false, unseen: false, turned: None };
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
    settings: Settings,
    /// The screen is kept on.
    awake: bool,
    /// The last song that songs like it were asked for, to go on with.
    asked: Option<String>,
    /// When the queue was last written down.
    noted: Instant,
    /// The last load noted as listened to.
    heard: u64,
    api: Arc<Api>,
    tx: UnboundedSender<Cmd>,
    state: Arc<Mutex<State>>,
    ctx: egui::Context,
    /// Counts loads and searches, so a late answer about an earlier one is told apart.
    load: u64,
    loads: u64,
    ready: Option<Next>,
    search: u64,
    streams: HashMap<String, (Stream, Instant)>,
    /// The song to start, and where, once its stream is known; or none while it isn't known
    /// yet whether it plays as its other version.
    waiting: Option<(Option<String>, f64)>,
    retried: bool,
    /// The picture was looked up anew already.
    unseen: bool,
    /// The load the song turns to, and as what.
    turned: Option<(u64, (Option<Version>, bool))>,
}

impl Engine {
    async fn run(mut self, mut rx: UnboundedReceiver<Cmd>) {
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        let s = self.state.lock().unwrap();
        let (kept, url) = (s.current().is_some(), s.current().and_then(large_cover));
        drop(s);
        if let Some(url) = url {
            self.cover(url);
        }
        if kept && self.settings.on(settings::RESUME) {
            self.pick_up();
        }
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
        let Snapshot { load, position, length, playing, .. } = {
            let now = sound::snapshot();
            output::look(now);
            now
        };
        // Nothing has been loaded yet: the last start's queue keeps its place.
        if load != self.load || self.load == 0 || self.waiting.is_some() {
            return false;
        }
        let awake = playing && self.settings.on(settings::AWAKE);
        if awake != self.awake {
            self.awake = awake;
            output::awake(awake);
        }
        let mut s = self.state.lock().unwrap();
        let changed = s.playing != playing || s.position != position;
        (s.playing, s.position) = (playing, position);
        if length > 0.0 {
            s.length = length;
        }
        // The next song's stream is known early, so it starts at once: iOS suspends a
        // locked phone's app soon after the sound stops.
        let after = if s.repeat == Repeat::One { Some(s.index) } else { s.next() };
        let near = s.length > 0.0 && s.length - position < EARLY * f64::from(settings::SPEEDS[self.settings.get(settings::SPEED)]).max(1.0);
        let ready = after.filter(|_| near || self.ready.is_some()).map(|i| (i, s.queue[i].clone()));
        let next = s.next().filter(|_| playing).map(|i| s.queue[i].clone());
        if s.picture
            && s.film.is_none()
            && let Some(Source { film, .. }) = s.sounding().and_then(|t| self.source(&t.id))
        {
            s.film = film;
        }
        // So is the playing song's other version: the switch in Now playing is to be instant.
        let other = s.other().filter(|_| playing && position > SETTLED && !s.turning);
        // So are the songs that go on after the queue.
        let last = s.current().filter(|t| playing && next.is_none() && s.repeat == Repeat::Off && self.settings.on(settings::AUTOPLAY) && self.asked.as_ref() != Some(&t.id)).map(|t| t.id.clone());
        let heard = s.current().filter(|_| position > HEARD && self.heard != load && self.settings.on(settings::HISTORY)).cloned();
        if let Some(t) = heard {
            self.heard = load;
            s.history.retain(|h| h.id != t.id);
            s.history.insert(0, t);
            s.history.truncate(HISTORY_KEPT);
            settings::keep("history", &s.history.iter().map(Track::to_json).collect());
        }
        if changed && self.noted.elapsed() > NOTED || s.position != 0.0 && changed && !playing {
            self.noted = Instant::now();
            settings::keep("queue", &s.written());
        }
        drop(s);
        if let Some(id) = last {
            self.asked = Some(id.clone());
            self.like(id, Cmd::Follow);
        }
        if let Some(t) = next
            && let Some((id, video)) = self.stream_of(&t)
            && !matches!(self.streams.get(&id), Some((Stream::Failed, when)) if when.elapsed() < AGAIN)
        {
            self.resolve(id, video);
        }
        if let Some((t, offset)) = other {
            self.keep_other(t, offset);
        }
        self.get_ready(ready);
        changed
    }

    /// Have the playing song's other version ready to turn to.
    fn keep_other(&mut self, t: Track, offset: f64) {
        let Some(source) = self.source(&t.id) else {
            if !matches!(self.streams.get(&t.id), Some((Stream::Failed, when)) if when.elapsed() < AGAIN) {
                self.resolve(t.id, t.video);
            }
            return;
        };
        sound::ahead(Some(&source));
        let coming = source.film.filter(|_| !self.unseen).map(|film| Coming { film, offset, load: 0 });
        self.state.lock().unwrap().coming = coming;
    }

    /// Turn the playing song to the side picked, as far as that's known yet.
    fn turn(&mut self) {
        let mut s = self.state.lock().unwrap();
        let Some(t) = s.current().filter(|_| s.turning && self.turned.is_none()).cloned() else { return };
        let Some((version, picture)) = s.plays_as(&t, &self.settings) else {
            drop(s);
            return self.look_up(&t);
        };
        let id = |v: &Option<Version>| v.as_ref().map(|v| v.track.id.clone());
        // The same upload with its picture, or without.
        if id(&version) == id(&s.version) {
            (s.picture, s.turning) = (picture, false);
            return;
        }
        let offset = |v: &Option<Version>| v.as_ref().map_or(0.0, |v| v.offset);
        let offset = offset(&version) - offset(&s.version);
        drop(s);
        let other = version.as_ref().map_or(&t, |v| &v.track);
        let Some(source) = self.source(&other.id) else { return self.resolve(other.id.clone(), other.video) };
        self.loads += 1;
        self.state.lock().unwrap().coming = source.film.clone().filter(|_| picture).map(|film| Coming { film, offset, load: self.loads });
        sound::turn_to(self.loads, &source, offset, volume(&self.settings, &source));
        self.turned = Some((self.loads, (version, picture)));
    }

    /// The side picked can't be had: what plays goes on.
    fn turn_back(&mut self, why: String) {
        self.turned = None;
        let mut s = self.state.lock().unwrap();
        (s.turning, s.coming, s.side, s.note) = (false, None, Some(s.picture), Some(why));
    }

    /// Have this song of the queue ready to go on with, in place of any other.
    fn get_ready(&mut self, next: Option<(usize, Track)>) {
        let s = &self.settings;
        let next = next.filter(|_| s.on(settings::GAPLESS) || s.on(settings::CROSSFADE));
        if let (Some(ready), Some((index, track))) = (&mut self.ready, &next)
            && ready.track.id == track.id
        {
            // The queue may have changed around it.
            ready.index = *index;
            return;
        }
        let next = next.and_then(|(index, track)| {
            let plays_as = self.state.lock().unwrap().plays_as(&track, &self.settings)?;
            let next = Next { load: self.loads + 1, index, track, plays_as };
            Some((self.source(next.id())?, next))
        });
        if let Some((source, next)) = next {
            self.loads = next.load;
            sound::queue(Some((next.load, &source, volume(&self.settings, &source))));
            self.ready = Some(next);
        } else {
            self.unready();
        }
    }

    /// What was to come after this song isn't any more.
    fn unready(&mut self) {
        if self.ready.take().is_some() {
            sound::queue(None);
        }
    }

    /// What a song of the queue streams as, and whether with a picture. Its other version is
    /// looked up first where that's what plays.
    fn stream_of(&self, t: &Track) -> Option<(String, bool)> {
        let plays_as = self.state.lock().unwrap().plays_as(t, &self.settings);
        let Some((version, _)) = plays_as else {
            self.look_up(t);
            return None;
        };
        let t = version.as_ref().map_or(t, |v| &v.track);
        Some((t.id.clone(), t.video))
    }

    /// Look for a track's other version, once.
    fn look_up(&self, t: &Track) {
        let mut s = self.state.lock().unwrap();
        // A listener's own upload isn't any song's video.
        if (t.video && !t.official) || s.versions.contains_key(&t.id) {
            return;
        }
        s.versions.insert(t.id.clone(), None);
        let (api, tx, t) = (self.api.clone(), self.tx.clone(), t.clone());
        tokio::spawn(async move {
            let found = tokio::time::timeout(PAIRED_WITHIN, api.version(&t)).await.unwrap_or_else(|e| Err(e.into()));
            let found = found.inspect_err(|e| log::warn!("the other version of {}: {e:#}", t.id)).ok().flatten();
            log::info!("{} {}", t.id, found.as_ref().map_or("has no other version".into(), |v| format!("is also {} at {:.1} s", v.track.id, v.offset)));
            let _ = tx.send(Cmd::Paired(t.id, found));
        });
    }

    /// A song's stream, if it's known and still good.
    fn source(&self, id: &str) -> Option<Source> {
        match self.streams.get(id) {
            Some((Stream::Ready(source), when)) if when.elapsed() < FRESH => Some(source.clone()),
            _ => None,
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Settings(new) => self.set(*new),
            Cmd::ClearHistory => {
                self.state.lock().unwrap().history.clear();
                settings::keep("history", &json!([]));
            }
            Cmd::ClearCache => {
                let mut s = self.state.lock().unwrap();
                s.pages.clear();
                s.covers.clear();
                s.lyrics.clear();
                s.extras.clear();
            }
            Cmd::Channels => {
                self.state.lock().unwrap().channels = Some(None);
                let (api, tx) = (self.api.clone(), self.tx.clone());
                tokio::spawn(async move {
                    let _ = tx.send(Cmd::Listed(api.channels().await.map_err(|e| message(&e))));
                });
            }
            Cmd::Listed(channels) => self.state.lock().unwrap().channels = Some(Some(channels)),
            Cmd::Themes => {
                let mut s = self.state.lock().unwrap();
                s.themes_error = None;
                // Pictures that didn't load are tried again as well.
                s.covers.retain(|url, image| image.is_some() || !url.starts_with(themes::SITE));
                drop(s);
                let (api, tx) = (self.api.clone(), self.tx.clone());
                tokio::spawn(async move {
                    let _ = tx.send(Cmd::Themed(api.themes().await.map_err(|e| message(&e))));
                });
            }
            Cmd::Themed(themes) => {
                let mut s = self.state.lock().unwrap();
                match themes {
                    Ok(themes) => s.themes = Some(themes),
                    Err(e) => s.themes_error = Some(e),
                }
            }
            Cmd::Follow(id, songs) => {
                let mut s = self.state.lock().unwrap();
                match songs {
                    Ok(mut songs) if s.current().is_some_and(|t| t.id == id) => {
                        songs.retain(|t| !self.settings.hides(t));
                        s.follow(songs);
                    }
                    Ok(_) => {}
                    Err(e) => log::warn!("songs to go on with: {e}"),
                }
            }
            Cmd::Mixed(id, songs) => {
                let mut s = self.state.lock().unwrap();
                match songs {
                    Ok(mut songs) if self.settings.on(settings::SMART) && s.queue.iter().any(|t| t.id == id) => {
                        songs.retain(|t| !self.settings.hides(t));
                        s.unmix();
                        s.mix(songs);
                    }
                    Ok(_) => {}
                    Err(e) => log::warn!("songs to mix in: {e}"),
                }
            }
            Cmd::Disliked(id) => {
                let here = self.state.lock().unwrap().current().is_some_and(|t| t.id == id);
                if here && self.settings.on(settings::DISLIKE_SKIPS) {
                    self.step(false);
                }
            }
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
                    Ok(mut found) => {
                        hide_found(&mut found, &self.settings);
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
            Cmd::Opened(page, mut opened) => {
                if let Ok(page) = &mut opened {
                    pages::hide(page, &self.settings);
                }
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
                    let page = Arc::make_mut(there);
                    pages::add_more(page, &v);
                    pages::hide(page, &self.settings);
                }
            }
            Cmd::Play(queue, index) => {
                let mut s = self.state.lock().unwrap();
                let shuffled = s.unshuffled.take().is_some();
                (s.queue, s.index, s.side) = (queue, index, None);
                s.played.clear();
                // The one asked for plays all the same.
                s.hide(&self.settings);
                s.shuffle(shuffled, false);
                let index = s.index;
                drop(s);
                self.go(index);
                self.mix();
            }
            Cmd::PlayShuffled(mut queue) => {
                queue.retain(|t| !self.settings.hides(t));
                if queue.is_empty() {
                    return;
                }
                let mut s = self.state.lock().unwrap();
                (s.unshuffled, s.index, s.side, s.queue) = (None, random(queue.len()), None, queue);
                s.played.clear();
                s.shuffle(true, false);
                drop(s);
                self.go(0);
                self.mix();
            }
            Cmd::Jump(index) => self.go(index),
            Cmd::Shuffle => {
                let mut s = self.state.lock().unwrap();
                let on = s.unshuffled.is_none();
                s.shuffle(on, self.settings.on(settings::UNPLAYED));
                drop(s);
                self.mix();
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
                self.like(id, Cmd::Tuned);
            }
            Cmd::Side(video) => {
                let mut s = self.state.lock().unwrap();
                if s.turning && s.side == Some(video) || s.current().is_none() {
                    return;
                }
                (s.side, s.note) = (Some(video), None);
                let (index, at) = (s.index, s.place());
                // Nothing plays yet that could go on meanwhile.
                s.turning = self.waiting.is_none() && self.load != 0;
                let turning = s.turning;
                drop(s);
                if turning {
                    // If it has just turned, word of that is on its way, and it turns back then.
                    if self.turned.is_some() && sound::stay() {
                        self.turned = None;
                    }
                    self.unready();
                    self.turn();
                } else {
                    self.go_from(index, at, false);
                }
            }
            Cmd::Paired(id, version) => {
                let mut s = self.state.lock().unwrap();
                s.versions.insert(id.clone(), Some(version));
                let here = s.current().is_some_and(|t| t.id == id);
                drop(s);
                if let Some((None, at)) = self.waiting.clone().filter(|_| here) {
                    self.begin(at);
                }
                self.turn();
            }
            Cmd::Unseen(url, e) => {
                let mut s = self.state.lock().unwrap();
                // One that isn't shown yet is looked up again when it's to be.
                if s.coming.as_ref().is_some_and(|c| c.film.url == url) {
                    log::warn!("the picture to come: {e}");
                    self.unseen = true;
                    s.coming = None;
                    return;
                }
                let Some(id) = s.sounding().map(|t| t.id.clone()).filter(|_| s.film.as_ref().is_some_and(|f| f.url == url)) else { return };
                log::warn!("the picture of {id}: {e}");
                s.film = None;
                // The address may have run out: once, look it up again.
                if std::mem::replace(&mut self.unseen, true) {
                    (s.picture, s.note) = (false, Some("This video's picture didn't load. Its sound plays on.".into()));
                } else {
                    drop(s);
                    self.streams.remove(&id);
                    self.resolve(id, true);
                }
            }
            Cmd::Tuned(id, songs) => {
                let mut s = self.state.lock().unwrap();
                // Another song by now: its queue stays.
                if s.current().is_some_and(|t| t.id == id) {
                    match songs {
                        Ok(mut songs) => {
                            songs.retain(|t| !self.settings.hides(t));
                            s.tune(songs);
                        }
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
                    let _ = match api.rate(&id, rating).await {
                        Err(e) => tx.send(Cmd::Rated(id, was, Some(message(&e)))),
                        Ok(()) if rating == Rating::Dislike => tx.send(Cmd::Disliked(id)),
                        Ok(()) => return,
                    };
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
            Cmd::Lyrics(track, length) => {
                self.state.lock().unwrap().lyrics.insert(track.id.clone(), None);
                let (api, tx) = (self.api.clone(), self.tx.clone());
                tokio::spawn(async move {
                    let lyrics = api.lyrics(&track, length).await.map_err(|e| message(&e));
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
                if any && self.load == 0 {
                    self.pick_up();
                } else if idle && any {
                    self.go(index);
                } else if any && self.waiting.is_none() {
                    sound::toggle();
                }
            }
            Cmd::Next => self.step(self.settings.on(settings::CROSSFADE_SKIPS)),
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
                    None => self.step(false),
                }
            }
            Cmd::Went(load) if self.turned.as_ref().is_some_and(|(turned, _)| *turned == load) => {
                let Some((_, (version, picture))) = self.turned.take() else { return };
                log::info!("turned to the {}{}", if picture { "video" } else { "song" }, output::place());
                if self.heard == self.load {
                    self.heard = load;
                }
                (self.load, self.retried, self.unseen) = (load, false, false);
                let mut s = self.state.lock().unwrap();
                s.film = s.coming.take().map(|c| c.film);
                // The other side may have been picked since.
                (s.version, s.picture, s.turning) = (version, picture, s.side.is_some_and(|side| side != picture));
                s.length = s.sounding().and_then(|t| t.duration).unwrap_or(0).into();
                output::length(s.length);
                drop(s);
                self.turn();
            }
            Cmd::Failed(load, e) if self.turned.as_ref().is_some_and(|(turned, _)| *turned == load) => {
                log::warn!("the other version failed: {e}");
                self.turned = None;
                // The address may have run out: once, look it up again.
                if std::mem::replace(&mut self.retried, true) {
                    self.turn_back(e);
                } else {
                    let other = self.state.lock().unwrap().other();
                    if let Some((t, _)) = other {
                        self.streams.remove(&t.id);
                    }
                    self.turn();
                }
            }
            Cmd::Went(load) => {
                let Some(Next { index, track, plays_as, .. }) = self.ready.take_if(|ready| ready.load == load) else { return };
                let s = self.state.lock().unwrap();
                // Taken out of the queue just now.
                let index = s.queue.get(index).filter(|t| t.id == track.id).map(|_| index).or_else(|| s.queue.iter().position(|t| t.id == track.id));
                drop(s);
                log::info!("went on to song {load}{}", output::place());
                match index.and_then(|index| self.arrive(index, 0.0)) {
                    Some(track) => {
                        self.load = load;
                        output::describe(&track);
                        self.take(&track, plays_as, 0.0);
                    }
                    None => self.step(false),
                }
            }
            Cmd::Failed(load, e) if load == self.load && self.waiting.is_none() => {
                log::warn!("playback failed: {e}");
                let s = self.state.lock().unwrap();
                let Some((id, video, at)) = s.sounding().map(|t| (t.id.clone(), t.video, s.position)) else { return };
                drop(s);
                // The address may have run out: once, look it up again and go on from there.
                if std::mem::replace(&mut self.retried, true) {
                    let mut s = self.state.lock().unwrap();
                    (s.playing, s.error) = (false, Some(e));
                } else {
                    self.streams.remove(&id);
                    self.start(id, video, at);
                }
            }
            Cmd::Ended(_) | Cmd::Failed(..) => {}
            Cmd::Resolved(id, stream) => {
                let error = stream.as_ref().err().cloned();
                self.streams.insert(id.clone(), (stream.map_or(Stream::Failed, Stream::Ready), Instant::now()));
                let s = self.state.lock().unwrap();
                let turns = s.turning && self.turned.is_none() && s.other().is_some_and(|(t, _)| t.id == id);
                drop(s);
                if turns {
                    match error {
                        None => self.turn(),
                        Some(e) => self.turn_back(e),
                    }
                } else if let Some((_, at)) = self.waiting.clone().filter(|(w, _)| w.as_ref() == Some(&id)) {
                    match error {
                        None => self.start(id, false, at),
                        Some(e) => {
                            self.waiting = None;
                            let mut s = self.state.lock().unwrap();
                            (s.loading, s.playing, s.error, s.note) = (false, false, Some(e), None);
                        }
                    }
                }
            }
            Cmd::Held(id, seconds) => {
                if self.waiting.as_ref().is_some_and(|(w, _)| w.as_ref() == Some(&id)) {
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
                            s.channels = None;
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
                s.channels = None;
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

    /// Take in what changed in Settings.
    fn set(&mut self, new: Settings) {
        let old = std::mem::replace(&mut self.settings, new);
        let new = &self.settings;
        self.api.set(new.clone());
        sound::set(sound(new));
        let changed = |setting| old.get(setting) != new.get(setting);
        let mut s = self.state.lock().unwrap();
        if !old.same_songs(new) || old.channel != new.channel {
            // What was left out of the pages comes back by loading them anew.
            s.pages.clear();
            s.hide(new);
        }
        if old.channel != new.channel {
            (s.channels, s.ratings) = (None, HashMap::new());
        }
        if [settings::FIRST, settings::UNISON, settings::LRCLIB, settings::YOUTUBE, settings::NETEASE].into_iter().any(changed) {
            s.lyrics.clear();
        }
        let sharpness = changed(settings::VIDEO_QUALITY);
        if sharpness {
            // Their pictures are looked up anew, that sharp.
            self.streams.retain(|_, (stream, _)| !matches!(stream, Stream::Ready(Source { film: Some(_), .. })));
            s.film = None;
        }
        let again = s.sounding().filter(|t| t.video && s.picture && self.load != 0 && sharpness).map(|t| t.id.clone());
        let sides = changed(settings::SHOW_VIDEOS) || changed(settings::PLAY_SONGS);
        let current = s.current().cloned();
        let now = s.sounding().map(|t| t.id.clone());
        let cover = s.current().and_then(large_cover).filter(|_| changed(settings::HIDE_COVERS));
        let smart = changed(settings::SMART);
        if smart {
            s.unmix();
        }
        drop(s);
        let loud = |id: Option<&String>| id.and_then(|id| self.source(id)).map(|source| volume(&self.settings, &source));
        sound::volume(loud(now.as_ref()), loud(self.ready.as_ref().map(|next| next.id().to_owned()).as_ref()));
        if let Some(url) = cover {
            self.cover(url);
        }
        if smart {
            self.mix();
        }
        if let Some(id) = again {
            self.resolve(id, true);
        }
        // The playing one stays as it is; the next goes by what's set now.
        if sides || sharpness {
            self.unready();
        }
        if let Some(t) = current.filter(|_| sides) {
            self.look_for_both(&t);
        }
    }

    /// Have Now playing know whether the song is there as a video, or the video as a song.
    fn look_for_both(&self, t: &Track) {
        let songs_only = self.settings.on(settings::PLAY_SONGS) && !self.settings.on(settings::SHOW_VIDEOS) && self.state.lock().unwrap().side.is_none();
        if t.video || !songs_only {
            self.look_up(t);
        }
    }

    /// Ask for songs like song `id`.
    fn like(&self, id: String, then: fn(String, Result<Vec<Track>, String>) -> Cmd) {
        let (api, tx) = (self.api.clone(), self.tx.clone());
        tokio::spawn(async move {
            let songs = api.radio(&id).await.map_err(|e| message(&e));
            let _ = tx.send(then(id, songs));
        });
    }

    /// Smart shuffle: songs like the playing one are looked for, to mix in.
    fn mix(&self) {
        let s = self.state.lock().unwrap();
        if let Some(t) = s.current().filter(|_| s.unshuffled.is_some() && self.settings.on(settings::SMART)) {
            self.like(t.id.clone(), Cmd::Mixed);
        }
    }

    /// Play on from where the last start of the app left off.
    fn pick_up(&mut self) {
        let s = self.state.lock().unwrap();
        let (index, at) = (s.index, s.place());
        drop(s);
        self.go_from(index, at, false);
    }

    /// On to the next song, fading into it with `fade`.
    fn step(&mut self, fade: bool) {
        let s = self.state.lock().unwrap();
        let next = s.next();
        drop(s);
        if let Some(next) = next {
            self.go_from(next, 0.0, fade);
        } else {
            sound::pause();
            self.seek(0.0);
        }
    }

    fn seek(&mut self, to: f64) {
        self.state.lock().unwrap().position = to;
        match &mut self.waiting {
            Some((_, at)) => *at = to,
            None => sound::seek(to),
        }
    }

    /// Play the queue's song `index` from its start.
    fn go(&mut self, index: usize) {
        self.go_from(index, 0.0, false);
    }

    fn go_from(&mut self, index: usize, at: f64, fade: bool) {
        let Some(track) = self.arrive(index, at) else { return };
        // A new number at once: whatever the last song still reports is about the last song.
        self.loads += 1;
        self.load = self.loads;
        sound::leave(self.load, fade);
        output::describe(&track);
        self.begin(at);
        // What was to come after the last song isn't what comes after this one.
        self.unready();
    }

    /// The queue's song `index` is the one that plays now.
    fn arrive(&mut self, index: usize, at: f64) -> Option<Track> {
        (self.retried, self.unseen) = (false, false);
        let mut s = self.state.lock().unwrap();
        let track = s.queue.get(index).cloned()?;
        s.index = index;
        s.position = at;
        s.played.insert(track.id.clone());
        s.length = track.duration.unwrap_or(0).into();
        (s.version, s.picture, s.film) = (None, false, None);
        (s.turning, s.coming) = (false, None);
        self.turned = None;
        sound::ahead(None);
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
        if let Some(url) = large_cover(&track) {
            self.cover(url);
        }
        self.noted = Instant::now();
        settings::keep("queue", &self.state.lock().unwrap().written());
        Some(track)
    }

    /// Start the queue's song at `at` seconds of its own time, as itself or its other version.
    fn begin(&mut self, at: f64) {
        let Some(t) = self.state.lock().unwrap().current().cloned() else { return };
        self.look_for_both(&t);
        let Some((id, video)) = self.stream_of(&t) else {
            let mut s = self.state.lock().unwrap();
            (s.error, s.note, s.loading) = (None, None, true);
            self.waiting = Some((None, at));
            return;
        };
        let plays_as = self.state.lock().unwrap().plays_as(&t, &self.settings).unwrap_or_default();
        let at = self.take(&t, plays_as, at);
        self.start(id, video, at);
    }

    /// See `State::take`; the lock screen shows how long that is.
    fn take(&self, t: &Track, plays_as: (Option<Version>, bool), at: f64) -> f64 {
        let mut s = self.state.lock().unwrap();
        let at = s.take(t, plays_as, at);
        if s.version.is_some() {
            output::length(s.length);
        }
        at
    }

    /// Start stream `id` at `at` seconds, now if it's known, else once it is.
    fn start(&mut self, id: String, video: bool, at: f64) {
        let known = self.source(&id);
        let mut s = self.state.lock().unwrap();
        (s.error, s.note) = (None, None);
        s.loading = known.is_none();
        drop(s);
        match known {
            Some(source) => {
                self.waiting = None;
                sound::load(self.load, &source, at, volume(&self.settings, &source));
            }
            None => {
                self.waiting = Some((Some(id.clone()), at));
                self.resolve(id, video);
            }
        }
    }

    /// Look up a stream, with its picture for a `video`.
    fn resolve(&mut self, id: String, video: bool) {
        match self.streams.get(&id) {
            Some((Stream::Looking, _)) => return,
            Some((Stream::Ready(_), when)) if when.elapsed() < FRESH => return,
            _ => {}
        }
        let height = video.then(|| settings::HEIGHTS[self.settings.get(settings::VIDEO_QUALITY)]);
        self.streams.insert(id.clone(), (Stream::Looking, Instant::now()));
        let (api, tx) = (self.api.clone(), self.tx.clone());
        tokio::spawn(async move {
            let held = |seconds| _ = tx.send(Cmd::Held(id.clone(), seconds));
            let stream = api.stream(&id, height, held).await.map_err(|e| message(&e));
            let _ = tx.send(Cmd::Resolved(id, stream));
        });
    }

    fn cover(&mut self, url: String) {
        if self.settings.on(settings::HIDE_COVERS) {
            return;
        }
        let mut s = self.state.lock().unwrap();
        let playing = s.current().and_then(large_cover).as_deref() == Some(&*url);
        s.covers.entry(url.clone()).or_insert(None);
        drop(s);
        let (api, tx) = (self.api.clone(), self.tx.clone());
        tokio::spawn(async move {
            let image = async {
                let bytes = api.image(&url).await?;
                let rgb = if url.starts_with(themes::SITE) { themes::picture(&bytes)? } else { image::load_from_memory(&bytes)?.to_rgb8() };
                let size = [rgb.width() as usize, rgb.height() as usize];
                anyhow::Ok(Fetched { image: egui::ColorImage::from_rgb(size, rgb.as_raw()), bytes, art: playing.then(|| art::process(&rgb)) })
            };
            let image = image.await.inspect_err(|e| log::warn!("cover: {e:#}")).ok();
            let _ = tx.send(Cmd::Fetched(url, image));
        });
    }
}

fn sound(s: &Settings) -> Sound {
    use settings::*;
    use sound::{Style, reverb::RoomSize, stereo};
    Sound {
        speed: SPEEDS[s.get(SPEED)],
        keep_pitch: s.on(PITCH),
        semitones: s.get(TRANSPOSE) as i32 - 12,
        pause_fade: s.on(PAUSE_FADE),
        crossfade: s.on(CROSSFADE).then(|| (s.get(CROSSFADE_LENGTH) as f64 + 1.0, [Style::Linear, Style::Smooth, Style::BassSwap][s.get(CROSSFADE_STYLE)])),
        skip_silence: s.on(SKIP_SILENCE),
        limit: s.get(LOUDNESS) != 0,
        eq: s.on(EQUALIZER).then_some(s.bands),
        no_clip: s.on(NO_CLIP),
        bass: s.get(BASS) as u8 * 10,
        reverb: s.get(REVERB) as u8 * 10,
        room: RoomSize::ALL[s.get(ROOM)],
        stereo: stereo::Settings { crossfeed: stereo::Crossfeed::ALL[s.get(CROSSFEED)], mono: s.on(MONO), balance: (s.get(BALANCE) as i8 - 10) * 10 },
    }
}

/// How loud a song plays: 1 is as it was made.
fn volume(s: &Settings, source: &Source) -> f32 {
    // Aeri's levels, in dB over YouTube's.
    let level = [None, Some(3.0), Some(0.0), Some(-5.0)][s.get(settings::LOUDNESS)];
    level.zip(source.loudness).map_or(1.0, |(level, loudness): (f32, f32)| 10f32.powf((level - loudness).min(MAX_BOOST) / 20.0))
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
        let player = Player::start(egui::Context::default(), Settings::load()).unwrap();
        player.state().covers.insert(url.clone(), None);
        player.send(Cmd::Cover(url));
        let start = Instant::now();
        while host.accept().is_err() {
            assert!(start.elapsed() < Duration::from_secs(5), "never asked for");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn songs(ids: std::ops::Range<usize>) -> Vec<Track> {
        ids.map(|i| Track { id: i.to_string(), album: Some("LP".into()), ..Default::default() }).collect()
    }

    fn ids(songs: &[Track]) -> Vec<usize> {
        songs.iter().map(|t| t.id.parse().unwrap()).collect()
    }

    #[test]
    fn an_albums_played_songs_stay_behind() {
        let mut s = State { queue: songs(0..20), index: 2, played: ["0", "1", "2"].map(String::from).into(), ..Default::default() };
        s.shuffle(true, true);
        assert!(s.index == 2 && ids(&s.queue[..3]) == [0, 1, 2] && s.queue.len() == 20);
        s.shuffle(false, true);
        assert!(s.index == 2 && s.queue == songs(0..20));
    }

    #[test]
    fn mixes_in_one_after_every_three_and_takes_them_out() {
        let mut s = State { queue: songs(0..8), ..Default::default() };
        s.mix(songs(100..110));
        assert_eq!(s.queue.len(), 8, "only while shuffled");
        s.shuffle(true, false);
        s.mix(songs(5..103));
        let mixed: Vec<usize> = ids(&s.queue).iter().enumerate().filter(|(_, id)| **id >= 8).map(|(i, _)| i).collect();
        assert_eq!(mixed, [4, 8]);
        // The one playing stays when they go, and when the shuffle does.
        s.index = 4;
        s.unmix();
        assert!(s.queue.len() == 9 && s.queue[4].id == "8");
        s.shuffle(false, false);
        assert!(s.index == 0 && ids(&s.queue) == [8, 0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn hides_all_but_the_playing_song() {
        let mut settings = Settings::load();
        for id in ["0", "2", "3"] {
            settings.hidden_songs.push((id.into(), String::new()));
        }
        let mut s = State { queue: songs(0..5), index: 2, ..Default::default() };
        s.hide(&settings);
        assert!(ids(&s.queue) == [1, 2, 4] && s.index == 1);
    }

    #[test]
    fn a_song_plays_as_the_side_chosen() {
        let mut settings = Settings::load();
        let song = Track { duration: Some(200), ..songs(0..1).remove(0) };
        let video = Track { id: "v".into(), video: true, official: true, duration: Some(230), ..Default::default() };
        let mut s = State { queue: vec![song.clone(), video.clone()], ..Default::default() };
        // As they are: a video with its picture.
        assert_eq!(s.plays_as(&song, &settings), Some((None, false)));
        assert_eq!(s.plays_as(&video, &settings), Some((None, true)));
        // The video picked, once it's found; a song without one plays as itself.
        s.side = Some(true);
        assert_eq!(s.plays_as(&song, &settings), None);
        s.versions.insert("0".into(), Some(None));
        assert_eq!(s.plays_as(&song, &settings), Some((None, false)));
        let other = Version { track: video.clone(), offset: 12.0 };
        s.versions.insert("0".into(), Some(Some(other.clone())));
        let as_video = s.plays_as(&song, &settings).unwrap();
        assert!(as_video == (Some(other), true) && s.both());
        // Switched in the middle it goes on at the same place, and from the start at its own.
        assert_eq!(s.take(&song, as_video.clone(), 60.0), 72.0);
        assert!(s.place() == 60.0 && s.length == 230.0 && s.sounding() == Some(&video) && s.current() == Some(&song));
        assert_eq!(s.take(&song, as_video.clone(), 0.0), 0.0);
        assert_eq!(s.take(&song, as_video, 228.0), 229.0);
        // Songs in place of videos.
        s.side = None;
        settings.set(settings::SHOW_VIDEOS, 0);
        assert_eq!(s.plays_as(&video, &settings), None);
        let other = Version { track: song.clone(), offset: -12.0 };
        s.versions.insert("v".into(), Some(Some(other.clone())));
        assert_eq!(s.plays_as(&video, &settings), Some((Some(other), false)));
        settings.set(settings::PLAY_SONGS, 0);
        assert_eq!(s.plays_as(&video, &settings), Some((None, false)));
    }

    #[test]
    fn the_queue_comes_back() {
        let mut s = State { queue: songs(0..5), index: 3, position: 41.5, ..Default::default() };
        s.shuffle(true, false);
        let mut back = State::default();
        back.read(&s.written());
        assert!(back.queue == s.queue && back.index == s.index && back.position == 41.5 && back.unshuffled == s.unshuffled);
        back.read(&Value::Null);
        assert!(back.queue.is_empty() && back.index == 0);
    }

    #[test]
    fn songs_are_brought_to_one_level() {
        let mut settings = Settings::load();
        let at = |settings: &Settings, loudness| volume(settings, &Source { loudness, ..Default::default() });
        assert!((at(&settings, Some(6.0)) - 0.501).abs() < 0.001);
        assert!((at(&settings, Some(-4.0)) - 1.585).abs() < 0.001 && (at(&settings, Some(-20.0)) - 1.995).abs() < 0.001);
        assert_eq!(at(&settings, None), 1.0);
        settings.set(settings::LOUDNESS, 0);
        assert_eq!(at(&settings, Some(6.0)), 1.0);
    }

    #[test]
    fn shuffling_keeps_the_song_and_the_order() {
        let queue: Vec<Track> = (0..30).map(|i| Track { id: i.to_string(), ..Default::default() }).collect();
        let mut s = State { queue: queue.clone(), index: 7, ..Default::default() };
        s.shuffle(true, false);
        assert!(s.index == 0 && s.current() == Some(&queue[7]) && s.queue[1..] != queue[1..]);
        let mut same = s.queue.clone();
        same.sort_by_key(|t| t.id.parse::<u32>().unwrap());
        assert_eq!(same, queue);
        s.index = 4;
        let playing = s.current().cloned();
        s.shuffle(false, false);
        assert!(s.queue == queue && s.current().cloned() == playing && s.unshuffled.is_none());
        s.index = 29;
        assert_eq!(s.next(), None);
        s.repeat = Repeat::All;
        assert_eq!(s.next(), Some(0));
        State::default().shuffle(true, false);

        // A radio leads with the song it's for.
        s.index = 3;
        s.tune(vec![queue[3].clone(), queue[9].clone()]);
        assert!(s.index == 0 && s.queue == [queue[3].clone(), queue[9].clone()]);
    }

    /// A real song turned to its video and back, also at once and twice over: the sound never
    /// stops, and it's at the same place after.
    #[test]
    #[ignore = "needs the internet"]
    fn turns_a_real_song_to_its_video() {
        let player = Player::start(egui::Context::default(), Settings::load()).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let song = runtime.block_on(async { Api::new(Settings::load()).unwrap().search("a-ha take on me").await.unwrap().songs[0].clone() });
        let wait = |what: &str, seconds: u64, until: &dyn Fn(&State) -> bool| {
            let start = Instant::now();
            while !until(&player.state()) {
                let s = player.state();
                assert!(start.elapsed() < Duration::from_secs(seconds), "{what}: {:?} {:?} turning {} at {}", s.error, s.note, s.turning, s.position);
                drop(s);
                std::thread::sleep(Duration::from_millis(2));
            }
            start.elapsed()
        };
        let turn = |video: bool| {
            let before = sound::snapshot();
            let start = Instant::now();
            player.send(Cmd::Side(video));
            let (mut last, mut still) = ((before.load, before.position), Duration::ZERO);
            let mut moved = Instant::now();
            // Until it has turned and played on a little.
            while player.state().picture != video || player.state().turning || moved.elapsed() > Duration::from_millis(100) {
                assert!(start.elapsed() < Duration::from_secs(20), "{:?}", player.state().note);
                let now = sound::snapshot();
                if (now.load, now.position) != last {
                    still = still.max(moved.elapsed());
                    (last, moved) = ((now.load, now.position), Instant::now());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            println!("to the {}: {:?}, still for {still:?} at most", if video { "video" } else { "song" }, start.elapsed());
            still
        };
        player.send(Cmd::Play(vec![song], 0));
        println!("plays after {:?}", wait("plays", 30, &|s| s.playing && s.position > 0.0));
        println!("has a video after {:?}", wait("the other version", 20, &State::both));
        // Before it's got ready.
        let early = turn(true);
        turn(false);
        wait("is got ready", 20, &|s| s.position > 8.0 && s.coming.is_some());
        std::thread::sleep(Duration::from_secs(3));
        let stills = [early, turn(true), turn(false), turn(true)];
        assert!(stills.iter().all(|s| *s < Duration::from_millis(300)), "{stills:?}");
        // Picked and picked again.
        for video in [false, true, false, true, false] {
            player.send(Cmd::Side(video));
            std::thread::sleep(Duration::from_millis(15));
        }
        wait("settles", 20, &|s| !s.turning && !s.picture);
        let at = player.state().position;
        wait("plays on", 5, &|s| s.playing && s.position > at + 1.0);
        // Not playing, it turns too.
        player.send(Cmd::Toggle);
        wait("pauses", 5, &|s| !s.playing);
        std::thread::sleep(Duration::from_millis(500));
        player.send(Cmd::Side(true));
        wait("turns while paused", 20, &|s| s.picture && !s.turning && !s.playing);
    }
}
