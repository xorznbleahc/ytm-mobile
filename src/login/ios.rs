//! The sheet is a web view with Google's sign-in page. The app never sees what's typed
//! there: it takes youtube.com's cookies once the page lands on YouTube Music.

use std::cell::RefCell;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use block2::{Block, RcBlock};
use dispatch2::DispatchQueue;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, Bool};
use objc2::{MainThreadMarker, class, msg_send};
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSString, NSURL};
use objc2_ui_kit::UIApplication;
use tokio::sync::mpsc::UnboundedSender;

use crate::account::has_auth;
use crate::player::Cmd;
use crate::yt::UA;

#[link(name = "WebKit", kind = "framework")]
unsafe extern "C" {}

const START: &str = "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fmusic.youtube.com%2F";
const HOME: &str = "music.youtube.com";
const SERVICE: &str = "dev.ytmmobile.app";
const ACCOUNT: &str = "google session";

struct Sheet {
    web: Retained<AnyObject>,
    controller: Retained<AnyObject>,
    tx: UnboundedSender<Cmd>,
    done: Arc<AtomicBool>,
}

// On the main thread only.
thread_local!(static SHEET: RefCell<Option<Sheet>> = const { RefCell::new(None) });

/// Show the sign-in page; `Cmd::Cookie` follows, without one when it's pulled down.
pub fn open(tx: UnboundedSender<Cmd>) {
    DispatchQueue::main().exec_async(move || {
        let done = Arc::new(AtomicBool::new(false));
        match show() {
            Some((web, controller)) => SHEET.with(|s| *s.borrow_mut() = Some(Sheet { web, controller, tx, done: done.clone() })),
            None => {
                let _ = tx.send(Cmd::Cookie(None));
                return;
            }
        }
        std::thread::spawn(move || {
            while !done.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(500));
                DispatchQueue::main().exec_async(look);
            }
        });
    });
}

fn show() -> Option<(Retained<AnyObject>, Retained<AnyObject>)> {
    let mtm = MainThreadMarker::new()?;
    // SAFETY: on the main thread, with the types Apple documents.
    unsafe {
        let window: Option<Retained<AnyObject>> = msg_send![&UIApplication::sharedApplication(mtm), keyWindow];
        let root: Option<Retained<AnyObject>> = msg_send![&window?, rootViewController];
        let root = root?;
        let config: Retained<AnyObject> = msg_send![class!(WKWebViewConfiguration), new];
        // Kept in memory only: the next sign-in starts fresh.
        let store: Retained<AnyObject> = msg_send![class!(WKWebsiteDataStore), nonPersistentDataStore];
        let _: () = msg_send![&config, setWebsiteDataStore: &*store];
        let web: Allocated<AnyObject> = msg_send![class!(WKWebView), alloc];
        let web: Retained<AnyObject> = msg_send![web, initWithFrame: CGRect::ZERO, configuration: &*config];
        // Its own name lacks Safari's, and YouTube Music then doesn't open.
        let _: () = msg_send![&web, setCustomUserAgent: &*NSString::from_str(UA)];
        let url = NSURL::URLWithString(&NSString::from_str(START))?;
        let request: Retained<AnyObject> = msg_send![class!(NSURLRequest), requestWithURL: &*url];
        let _: Option<Retained<AnyObject>> = msg_send![&web, loadRequest: &*request];
        let controller: Retained<AnyObject> = msg_send![class!(UIViewController), new];
        let _: () = msg_send![&controller, setView: &*web];
        let _: () = msg_send![&root, presentViewController: &*controller, animated: Bool::YES, completion: None::<&Block<dyn Fn()>>];
        log::info!("sign-in page shown");
        Some((web, controller))
    }
}

/// Whether the sheet was closed, or has a signed-in session.
fn look() {
    let Some((web, controller)) = SHEET.with(|s| s.borrow().as_ref().map(|s| (s.web.clone(), s.controller.clone()))) else { return };
    // SAFETY: as in `show`.
    unsafe {
        let under: Option<Retained<AnyObject>> = msg_send![&controller, presentingViewController];
        if under.is_none() {
            return finish(None);
        }
        let url: Option<Retained<NSURL>> = msg_send![&web, URL];
        let host: Option<Retained<NSString>> = url.and_then(|u| msg_send![&u, host]);
        if host.is_none_or(|h| h.to_string() != HOME) {
            return;
        }
        let config: Retained<AnyObject> = msg_send![&web, configuration];
        let store: Retained<AnyObject> = msg_send![&config, websiteDataStore];
        let cookies: Retained<AnyObject> = msg_send![&store, httpCookieStore];
        let took = RcBlock::new(|all: NonNull<AnyObject>| {
            let cookie = header(all.as_ref());
            // Signed out, it lands there as well.
            if has_auth(&cookie) {
                finish(Some(cookie));
            }
        });
        let _: () = msg_send![&cookies, getAllCookies: &*took];
    }
}

/// The `Cookie` header the browser would send to YouTube Music.
///
/// SAFETY: `all` must be an array of `NSHTTPCookie`.
unsafe fn header(all: &AnyObject) -> String {
    let text = |s: Retained<NSString>| s.to_string();
    let count: usize = unsafe { msg_send![all, count] };
    let pairs = (0..count).filter_map(|i| unsafe {
        let cookie: Retained<AnyObject> = msg_send![all, objectAtIndex: i];
        let domain = text(msg_send![&cookie, domain]);
        let domain = domain.trim_start_matches('.');
        (domain == HOME || domain == "youtube.com").then(|| format!("{}={}", text(msg_send![&cookie, name]), text(msg_send![&cookie, value])))
    });
    pairs.collect::<Vec<_>>().join("; ")
}

fn finish(cookie: Option<String>) {
    let Some(sheet) = SHEET.with(|s| s.borrow_mut().take()) else { return };
    sheet.done.store(true, Relaxed);
    if cookie.is_some() {
        // SAFETY: as in `show`.
        let _: () = unsafe { msg_send![&sheet.controller, dismissViewControllerAnimated: Bool::YES, completion: None::<&Block<dyn Fn()>>] };
    }
    let _ = sheet.tx.send(Cmd::Cookie(cookie));
}

pub fn saved() -> Option<String> {
    let cookie = security_framework::passwords::get_generic_password(SERVICE, ACCOUNT).ok()?;
    String::from_utf8(cookie).ok()
}

pub fn save(cookie: &str) {
    // Refused while the phone is locked: the next newer cookies are saved again.
    if let Err(e) = security_framework::passwords::set_generic_password(SERVICE, ACCOUNT, cookie.as_bytes()) {
        log::warn!("couldn't keep the session: {e}");
    }
}

pub fn forget() {
    let _ = security_framework::passwords::delete_generic_password(SERVICE, ACCOUNT);
}
