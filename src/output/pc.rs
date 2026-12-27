use std::sync::Mutex;

use tokio::sync::mpsc::UnboundedSender;

use crate::player::Cmd;
use crate::sound::Snapshot;
use crate::yt::Track;

pub fn init(_tx: UnboundedSender<Cmd>, _ctx: egui::Context) {}

pub fn activate() {}

pub fn latency() -> f64 {
    0.0
}

pub fn describe(_track: &Track) {}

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
