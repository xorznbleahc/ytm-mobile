//! What the phone has around the sound: its audio session, the lock screen with its
//! controls, and the clipboard (`output/ios.rs`). Elsewhere, what little it takes to try
//! the app on a PC. The sound itself is `sound.rs`'s.

#[cfg(target_os = "ios")]
#[path = "output/ios.rs"]
mod imp;
#[cfg(not(target_os = "ios"))]
#[path = "output/pc.rs"]
mod imp;

pub use imp::*;
