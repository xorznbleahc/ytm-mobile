use std::sync::Mutex;

use tokio::sync::mpsc::UnboundedSender;

use crate::film::At;
use crate::player::Cmd;
use crate::sound::Snapshot;
use crate::versions::Film;
use crate::yt::Track;

pub fn init(_tx: UnboundedSender<Cmd>, _ctx: egui::Context) {}

pub fn activate() {}

pub fn latency() -> f64 {
    0.0
}

pub fn describe(_track: &Track) {}

pub fn length(_seconds: f64) {}

pub fn look(_now: Snapshot) {}

pub fn place() -> &'static str {
    ""
}

pub fn awake(_on: bool) {}

static COPIED: Mutex<String> = Mutex::new(String::new());

pub fn copy(text: &str) {
    *COPIED.lock().unwrap() = text.to_owned();
}

pub fn copied() -> Option<String> {
    Some(COPIED.lock().unwrap().clone())
}

pub fn artwork(_bytes: Vec<u8>) {}

pub fn repaint(ctx: &egui::Context) {
    ctx.request_repaint();
}

/// Music videos' pictures are for the phone's own player: here their covers show.
pub struct Reel;

impl Reel {
    pub fn new(_film: &Film) -> Option<Self> {
        None
    }

    pub fn error(&self) -> Option<String> {
        None
    }

    pub fn at(&self) -> Option<At> {
        None
    }

    pub fn pause(&self) {}

    pub fn seek(&self, _to: f64) {}

    pub fn play(&self, _at: f64, _speed: f32) {}

    pub fn frame(&self, _take: impl FnOnce(&[u8], u32, u32, u32)) {}
}
