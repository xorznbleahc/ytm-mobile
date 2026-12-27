//! The audio session and the lock screen. The lock screen's calls belong on the main
//! thread, which keeps running behind it while sound plays, so they're all sent there.

use std::cell::RefCell;
use std::ptr::NonNull;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Instant;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker, class, msg_send};
use objc2_avf_audio::*;
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSData, NSMutableDictionary, NSNotification, NSNotificationCenter, NSNotificationName, NSNumber, NSString};
use objc2_media_player::*;
use objc2_ui_kit::{UIApplication, UIApplicationDidEnterBackgroundNotification, UIApplicationWillEnterForegroundNotification, UIImage, UIPasteboard};
use tokio::sync::mpsc::UnboundedSender;

use crate::player::Cmd;
use crate::sound::{self, Snapshot};
use crate::yt::Track;

/// iOS stops an app that draws while in the background.
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// What the lock screen shows.
#[derive(Default)]
struct Deck {
    track: Track,
    artwork: Option<Retained<MPMediaItemArtwork>>,
    now: Snapshot,
}

/// What the lock screen was last told and when, and the last position logged, in steps of
/// five seconds.
static TOLD: Mutex<Option<(Snapshot, Instant, u64)>> = Mutex::new(None);

thread_local!(static DECK: RefCell<Option<Deck>> = const { RefCell::new(None) });

/// Run `f` on the main thread, soon.
fn on_deck(f: impl FnOnce(&mut Deck, MainThreadMarker) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        let Some(mtm) = MainThreadMarker::new() else { return };
        DECK.with(|d| {
            if let Some(d) = d.borrow_mut().as_mut() {
                f(d, mtm);
            }
        });
    });
}

/// Called from `main`'s thread, once.
pub fn init(tx: UnboundedSender<Cmd>, ctx: egui::Context) {
    if let Ok(query) = std::env::var("YTM_TEST_QUERY") {
        type_in(query);
    }
    if let Some(after) = std::env::var("YTM_TEST_SIDEWAYS").ok().and_then(|s| s.parse().ok()) {
        turn(after);
    }
    // SAFETY: plain calls on the main thread, with the types Apple documents.
    unsafe {
        let session = AVAudioSession::sharedInstance();
        if let Some(category) = AVAudioSessionCategoryPlayback
            && let Err(e) = session.setCategory_error(category)
        {
            log::error!("audio session: {e}");
        }
        DECK.with(|d| *d.borrow_mut() = Some(Deck::default()));

        // A call, or an alarm: iOS stops the sound, and says when it may go on.
        if let Some(name) = AVAudioSessionInterruptionNotification {
            observe(name, |n| match number(n, AVAudioSessionInterruptionTypeKey) {
                Some(1) => PAUSED.store(sound::pause(), Relaxed),
                Some(0) if number(n, AVAudioSessionInterruptionOptionKey).unwrap_or(0) & 1 != 0 && PAUSED.swap(false, Relaxed) => sound::resume(),
                _ => {}
            });
        }
        // Headphones pulled out, or gone: the speaker doesn't take over.
        if let Some(name) = AVAudioSessionRouteChangeNotification {
            observe(name, |n| {
                if number(n, AVAudioSessionRouteChangeReasonKey) == Some(2) {
                    sound::pause();
                }
            });
        }
        observe(UIApplicationDidEnterBackgroundNotification, |_| {
            HIDDEN.store(true, Relaxed);
            super::reel::stop();
        });
        observe(UIApplicationWillEnterForegroundNotification, move |_| {
            HIDDEN.store(false, Relaxed);
            ctx.request_repaint();
        });

        let center = MPRemoteCommandCenter::sharedCommandCenter();
        // Play and pause act right here: iOS may have the app suspended, and wakes it for
        // just this call.
        command(&center.playCommand(), |_| at_once(sound::resume));
        command(&center.pauseCommand(), |_| at_once(|| _ = sound::pause()));
        command(&center.togglePlayPauseCommand(), |_| at_once(sound::toggle));
        let next = tx.clone();
        command(&center.nextTrackCommand(), move |_| _ = next.send(Cmd::Next));
        let previous = tx.clone();
        command(&center.previousTrackCommand(), move |_| _ = previous.send(Cmd::Previous));
        command(&center.changePlaybackPositionCommand(), move |e| {
            // SAFETY: this command's events are of this class.
            let e = e.cast::<MPChangePlaybackPositionCommandEvent>().as_ref();
            _ = tx.send(Cmd::Seek(e.positionTime()));
        });
    }
}

/// For `ios/try.sh`: types `text`, then Return, the way the iPhone's keyboard does.
fn type_in(text: String) {
    std::thread::spawn(move || {
        for (wait, text) in [(4, text), (4, "\n".into())] {
            std::thread::sleep(std::time::Duration::from_secs(wait));
            DispatchQueue::main().exec_async(move || {
                let Some(mtm) = MainThreadMarker::new() else { return };
                // SAFETY: on the main thread; winit's view takes `insertText:`.
                unsafe {
                    let app = UIApplication::sharedApplication(mtm);
                    let window: Option<Retained<AnyObject>> = msg_send![&app, keyWindow];
                    let Some(window) = window else { return log::error!("no window to type in") };
                    let controller: Option<Retained<AnyObject>> = msg_send![&window, rootViewController];
                    let Some(controller) = controller else { return log::error!("no screen to type in") };
                    let view: Retained<AnyObject> = msg_send![&controller, view];
                    let keyboard: bool = msg_send![&view, isFirstResponder];
                    log::info!("typing {text:?}, keyboard {}", if keyboard { "up" } else { "down" });
                    let _: () = msg_send![&view, insertText: &*NSString::from_str(&text)];
                }
            });
        }
    });
}

/// For `ios/try.sh`: `after` so many seconds, turns the screen as if the phone were turned.
fn turn(after: u64) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(after));
        DispatchQueue::main().exec_async(|| {
            let Some(mtm) = MainThreadMarker::new() else { return };
            // SAFETY: on the main thread, with the types Apple documents; from iOS 16 on.
            unsafe {
                let window: Option<Retained<AnyObject>> = msg_send![&UIApplication::sharedApplication(mtm), keyWindow];
                let Some(window) = window else { return log::error!("no window to turn") };
                let scene: Retained<AnyObject> = msg_send![&window, windowScene];
                // `UIInterfaceOrientationMaskLandscapeRight`.
                let to: Retained<AnyObject> = msg_send![msg_send![class!(UIWindowSceneGeometryPreferencesIOS), alloc], initWithInterfaceOrientations: 8usize];
                let _: () = msg_send![&scene, requestGeometryUpdateWithPreferences: &*to, errorHandler: std::ptr::null::<AnyObject>()];
            }
        });
    });
}

/// Whether an interruption is what paused the music.
static PAUSED: AtomicBool = AtomicBool::new(false);

/// Do what the lock screen asks, and have it show that.
fn at_once(f: impl FnOnce()) {
    f();
    look(sound::snapshot());
}

/// SAFETY: `n` must be a notification.
unsafe fn number(n: NonNull<NSNotification>, key: Option<&NSString>) -> Option<usize> {
    let info = unsafe { n.as_ref() }.userInfo()?;
    let value = info.objectForKey(key?)?;
    Some(value.downcast::<NSNumber>().ok()?.unsignedIntegerValue())
}

/// SAFETY: `name` must be a notification's name.
unsafe fn observe(name: &NSNotificationName, f: impl Fn(NonNull<NSNotification>) + 'static) {
    let block = RcBlock::new(f);
    let token = unsafe { NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) };
    // Kept for as long as the app runs.
    std::mem::forget(token);
}

unsafe fn command(command: &MPRemoteCommand, f: impl Fn(NonNull<MPRemoteCommandEvent>) + 'static) {
    let block = RcBlock::new(move |e: NonNull<MPRemoteCommandEvent>| {
        f(e);
        MPRemoteCommandHandlerStatus::Success
    });
    unsafe { command.addTargetWithHandler(&block) };
}

impl Deck {
    /// Tell the lock screen what's playing and where: it counts on from there by itself.
    fn show(&self) {
        // SAFETY: on the main thread; each key is given the type Apple documents for it.
        unsafe {
            let length = f64::from(self.track.duration.unwrap_or(0));
            let info = NSMutableDictionary::<NSString, AnyObject>::new();
            let text = |key: &NSString, s: &str| info.insert(key, &NSString::from_str(s));
            let number = |key: &NSString, n: f64| info.insert(key, &NSNumber::new_f64(n));
            text(MPMediaItemPropertyTitle, &self.track.title);
            text(MPMediaItemPropertyArtist, &self.track.artists);
            if let Some(album) = &self.track.album {
                text(MPMediaItemPropertyAlbumTitle, album);
            }
            number(MPMediaItemPropertyPlaybackDuration, length);
            number(MPNowPlayingInfoPropertyElapsedPlaybackTime, self.now.position);
            number(MPNowPlayingInfoPropertyPlaybackRate, if self.now.playing { self.now.speed.into() } else { 0.0 });
            if let Some(a) = &self.artwork {
                info.insert(MPMediaItemPropertyArtwork, a);
            }
            MPNowPlayingInfoCenter::defaultCenter().setNowPlayingInfo(Some(&info));
        }
    }
}

/// The song that plays from here on.
pub fn describe(track: &Track) {
    let track = track.clone();
    *TOLD.lock().unwrap() = None;
    on_deck(move |d, _| {
        *d = Deck { track, ..Default::default() };
        d.show();
    });
}

/// How long what plays is, where that isn't the song as it's listed.
pub fn length(seconds: f64) {
    on_deck(move |d, _| {
        d.track.duration = Some(seconds as u32);
        d.show();
    });
}

/// Before sound starts, each time: a call or another app may have taken it since.
pub fn activate() {
    // SAFETY: the session may be used from any thread.
    if let Err(e) = unsafe { AVAudioSession::sharedInstance().setActive_error(true) } {
        log::error!("audio session: {e}");
    }
}

/// How long sound takes to come out (s): Bluetooth headphones play it late.
pub fn latency() -> f64 {
    // SAFETY: as in `activate`.
    unsafe { AVAudioSession::sharedInstance().outputLatency() }
}

/// Have the lock screen know what the player is doing. It counts on from there by itself.
pub fn look(now: Snapshot) {
    let mut told = TOLD.lock().unwrap();
    let (known, mut logged) = match &*told {
        Some((was, when, logged)) => {
            let going = if was.playing { when.elapsed().as_secs_f64() * f64::from(was.speed) } else { 0.0 };
            ((was.load, was.playing, was.speed) == (now.load, now.playing, now.speed) && (was.position + going - now.position).abs() < 1.0, *logged)
        }
        None => (false, 0),
    };
    let step = now.position as u64 / 5;
    if now.playing && step != logged {
        logged = step;
        // `ios/try.sh` looks for this line.
        log::info!("playing{} at {:.0} s", place(), now.position);
    }
    if known {
        if let Some(told) = &mut *told {
            told.2 = logged;
        }
        return;
    }
    *told = Some((now, Instant::now(), logged));
    drop(told);
    on_deck(move |d, _| {
        d.now = now;
        d.show();
    });
}

/// For the log: " in the background" while it's there.
pub fn place() -> &'static str {
    if HIDDEN.load(Relaxed) { " in the background" } else { "" }
}

/// Keep the phone from locking by itself, or don't.
pub fn awake(on: bool) {
    on_deck(move |_, mtm| UIApplication::sharedApplication(mtm).setIdleTimerDisabled(on));
}

pub fn copy(text: &str) {
    // SAFETY: called by the screens, on the main thread.
    unsafe { UIPasteboard::generalPasteboard().setString(Some(&NSString::from_str(text))) };
}

pub fn copied() -> Option<String> {
    // SAFETY: as in `copy`.
    unsafe { UIPasteboard::generalPasteboard().string() }.map(|s| s.to_string())
}

/// The playing song's cover, for the lock screen.
pub fn artwork(bytes: Vec<u8>) {
    on_deck(move |d, _| {
        // SAFETY: the image lives as long as the block that hands it out.
        unsafe {
            let Some(image) = UIImage::imageWithData(&NSData::with_bytes(&bytes)) else { return };
            let size = image.size();
            let give = RcBlock::new(move |_: CGSize| NonNull::from(&*image));
            // Sent by hand: the binding has this only for the Mac's images.
            d.artwork = Some(msg_send![MPMediaItemArtwork::alloc(), initWithBoundsSize: size, requestHandler: &*give]);
        }
        d.show();
    });
}

pub fn repaint(ctx: &egui::Context) {
    if !HIDDEN.load(Relaxed) {
        ctx.request_repaint();
    }
}
