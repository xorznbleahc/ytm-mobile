//! What the phone has around the sound: its audio session, the lock screen with its
//! controls, the clipboard (`output/ios.rs`), and music videos' pictures (`output/reel.rs`). Elsewhere, what little it takes to try
//! the app on a PC. The sound itself is `sound.rs`'s.

#[cfg(target_os = "ios")]
#[path = "output/ios.rs"]
mod imp;
#[cfg(target_os = "ios")]
#[path = "output/reel.rs"]
mod reel;
#[cfg(not(target_os = "ios"))]
#[path = "output/pc.rs"]
mod imp;

pub use imp::*;
#[cfg(target_os = "ios")]
pub use reel::Reel;
