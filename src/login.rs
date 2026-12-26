//! Signing in: Google's own page in a sheet, and the Keychain, which keeps the session.

#[cfg(target_os = "ios")]
#[path = "login/ios.rs"]
mod imp;

#[cfg(not(target_os = "ios"))]
mod imp {
    pub fn open(tx: tokio::sync::mpsc::UnboundedSender<crate::player::Cmd>) {
        log::warn!("signing in works on the iPhone only");
        let _ = tx.send(crate::player::Cmd::Cookie(None));
    }

    pub fn saved() -> Option<String> {
        None
    }

    pub fn save(_cookie: &str) {}

    pub fn forget() {}
}

pub use imp::*;
