use std::sync::Mutex;
use std::time::Instant;

use tokio::sync::mpsc::UnboundedSender;

use super::{Snapshot, Sound};
use crate::player::Cmd;
use crate::yt::{Source, Track};

struct Clock {
    speed: f64,
    tx: Option<UnboundedSender<Cmd>>,
    load: u64,
    length: f64,
    at: f64,
    since: Option<Instant>,
}

impl Default for Clock {
    fn default() -> Self {
        Self { speed: 1.0, tx: None, load: 0, length: 0.0, at: 0.0, since: None }
    }
}

impl Clock {
    fn position(&self) -> f64 {
        self.at + self.since.map_or(0.0, |s| s.elapsed().as_secs_f64() * self.speed)
    }
}

static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Clock) -> R) -> R {
    f(CLOCK.lock().unwrap().get_or_insert_default())
}

pub fn init(tx: UnboundedSender<Cmd>, _ctx: egui::Context) {
    with(|c| c.tx = Some(tx));
}

pub fn describe(load: u64, track: &Track) {
    with(|c| (c.load, c.length, c.at, c.since) = (load, track.duration.unwrap_or(0).into(), 0.0, None));
}

pub fn load(_load: u64, _source: &Source, at: f64) {
    with(|c| (c.at, c.since) = (at, Some(Instant::now())));
}

pub fn toggle() {
    with(|c| if c.since.is_some() { (c.at, c.since) = (c.position(), None) } else { c.since = Some(Instant::now()) });
}

pub fn pause() {
    with(|c| (c.at, c.since) = (c.position(), None));
}

pub fn seek(to: f64) {
    with(|c| (c.at, c.since) = (to, c.since.map(|_| Instant::now())));
}

pub fn sound(sound: Sound) {
    with(|c| (c.at, c.since, c.speed) = (c.position(), c.since.map(|_| Instant::now()), sound.speed.into()));
}

pub fn volume(_volume: f32) {}

pub fn awake(_on: bool) {}

static COPIED: Mutex<String> = Mutex::new(String::new());

pub fn copy(text: &str) {
    *COPIED.lock().unwrap() = text.to_owned();
}

pub fn copied() -> Option<String> {
    Some(COPIED.lock().unwrap().clone())
}

pub fn artwork(_bytes: Vec<u8>) {}

pub fn snapshot() -> Snapshot {
    with(|c| {
        if c.since.is_some() && c.length > 0.0 && c.position() >= c.length {
            (c.at, c.since) = (c.length, None);
            if let Some(tx) = &c.tx {
                let _ = tx.send(Cmd::Ended(c.load));
            }
        }
        Snapshot { load: c.load, position: c.position(), length: c.length, playing: c.since.is_some() }
    })
}

pub fn repaint(ctx: &egui::Context) {
    ctx.request_repaint();
}
