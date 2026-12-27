//! The sound. On iPhone, Apple's player with the lock screen's controls (`output/ios.rs`);
//! elsewhere a silent clock, to try the screens on a PC.

#[cfg(target_os = "ios")]
#[path = "output/ios.rs"]
mod imp;
#[cfg(not(target_os = "ios"))]
#[path = "output/silent.rs"]
mod imp;

pub use imp::*;

/// How songs play, as Settings has it.
#[derive(Clone, Copy)]
pub struct Sound {
    pub speed: f32,
    #[cfg_attr(not(target_os = "ios"), allow(dead_code))]
    pub keep_pitch: bool,
    /// Pausing turns the music down first.
    #[cfg_attr(not(target_os = "ios"), allow(dead_code))]
    pub fade: bool,
}

/// What the player is doing.
#[derive(Clone, Copy, Default)]
pub struct Snapshot {
    /// The number of the load this is about.
    pub load: u64,
    pub position: f64,
    /// 0 while unknown.
    pub length: f64,
    pub playing: bool,
}
