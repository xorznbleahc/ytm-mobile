//! AVPlayer, the audio session and the lock screen. Apple's player lives on the main
//! thread, which keeps running behind the lock screen while sound plays, so every call
//! is sent there, and what it's doing is left in `NOW` for the player's thread to read.

use std::cell::RefCell;
use std::ptr::NonNull;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker, class, msg_send};
use objc2_av_foundation::*;
use objc2_avf_audio::{AVAudioSession, AVAudioSessionCategoryPlayback};
use objc2_core_foundation::CGSize;
use objc2_core_media::CMTime;
use objc2_foundation::{NSData, NSMutableDictionary, NSNotification, NSNotificationCenter, NSNotificationName, NSNumber, NSString, NSURL};
use objc2_media_player::*;
use objc2_ui_kit::{UIApplication, UIApplicationDidEnterBackgroundNotification, UIApplicationWillEnterForegroundNotification, UIImage, UIPasteboard};
use tokio::sync::mpsc::UnboundedSender;

use super::{Snapshot, Sound};
use crate::player::Cmd;
use crate::yt::{Source, Track};

static NOW: Mutex<Snapshot> = Mutex::new(Snapshot { load: 0, position: 0.0, length: 0.0, playing: false });
/// iOS stops an app that draws while in the background.
static HIDDEN: AtomicBool = AtomicBool::new(false);

struct Deck {
    player: Retained<AVPlayer>,
    tx: UnboundedSender<Cmd>,
    load: u64,
    track: Track,
    artwork: Option<Retained<MPMediaItemArtwork>>,
    /// The playing file's length, where Apple's player reads it wrong.
    length: Option<f64>,
    sound: Sound,
    /// How loud this song plays, and which turning up or down is the latest.
    volume: f32,
    ramp: u64,
    /// Being turned down, to pause.
    stopping: bool,
    /// Told once per load.
    failed: bool,
    /// What the lock screen was last told.
    shown_playing: bool,
    /// The last position logged, in steps of five seconds.
    logged: u64,
}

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
    let mtm = MainThreadMarker::new().expect("started on the main thread");
    if let Ok(query) = std::env::var("YTM_TEST_QUERY") {
        type_in(query);
    }
    // SAFETY: plain calls on the main thread, with the types Apple documents.
    unsafe {
        let session = AVAudioSession::sharedInstance();
        if let Some(category) = AVAudioSessionCategoryPlayback
            && let Err(e) = session.setCategory_error(category)
        {
            log::error!("audio session: {e}");
        }
        let player = AVPlayer::new(mtm);
        DECK.with(|d| *d.borrow_mut() = Some(Deck { player, tx: tx.clone(), load: 0, track: Track::default(), artwork: None, length: None, sound: Sound { speed: 1.0, keep_pitch: true, fade: false }, volume: 1.0, ramp: 0, stopping: false, failed: false, shown_playing: false, logged: 0 }));

        observe(AVPlayerItemDidPlayToEndTimeNotification, |_| on_deck(|d, _| _ = d.tx.send(Cmd::Ended(d.load))));
        observe(UIApplicationDidEnterBackgroundNotification, |_| HIDDEN.store(true, Relaxed));
        observe(UIApplicationWillEnterForegroundNotification, move |_| {
            HIDDEN.store(false, Relaxed);
            ctx.request_repaint();
        });

        let center = MPRemoteCommandCenter::sharedCommandCenter();
        // Play and pause act right here: iOS may have the app suspended, and wakes it for
        // just this call.
        command(&center.playCommand(), |_| on_deck(|d, _| d.resume()));
        command(&center.pauseCommand(), |_| on_deck(|d, _| d.pause()));
        command(&center.togglePlayPauseCommand(), |_| on_deck(|d, _| d.toggle()));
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
    fn play(&mut self) {
        self.ramp += 1;
        self.stopping = false;
        // SAFETY: on the main thread (`Deck` never leaves it).
        unsafe {
            // Again each time: a call or another app may have taken the sound since.
            if let Err(e) = AVAudioSession::sharedInstance().setActive_error(true) {
                log::error!("audio session: {e}");
            }
            self.player.setVolume(self.volume);
            // Playing is having a speed.
            self.player.setRate(self.sound.speed);
        }
    }

    fn playing(&self) -> bool {
        // SAFETY: as in `play`.
        !self.stopping && unsafe { self.player.timeControlStatus() != AVPlayerTimeControlStatus::Paused }
    }

    /// Play on after a pause.
    fn resume(&mut self) {
        if self.playing() {
            return;
        }
        // SAFETY: as in `play`.
        let from = unsafe { if self.stopping { self.player.volume() } else { 0.0 } };
        self.play();
        if self.sound.fade {
            self.fade(from, self.volume);
        }
    }

    fn pause(&mut self) {
        if !self.playing() {
            return;
        }
        // SAFETY: as in `play`.
        unsafe {
            if self.sound.fade {
                self.stopping = true;
                self.fade(self.player.volume(), 0.0);
            } else {
                self.player.pause();
            }
        }
    }

    /// Turn the volume over a fifth of a second, then pause if that's what it's for.
    fn fade(&mut self, from: f32, to: f32) {
        const STEPS: u16 = 10;
        self.ramp += 1;
        let ramp = self.ramp;
        // SAFETY: as in `play`.
        unsafe { self.player.setVolume(from) };
        std::thread::spawn(move || {
            for step in 1..=STEPS {
                std::thread::sleep(std::time::Duration::from_millis(20));
                on_deck(move |d, _| {
                    if d.ramp != ramp {
                        return;
                    }
                    // SAFETY: on the main thread.
                    unsafe {
                        d.player.setVolume(from + (to - from) * f32::from(step) / f32::from(STEPS));
                        if step == STEPS && std::mem::take(&mut d.stopping) {
                            d.player.pause();
                        }
                    }
                });
            }
        });
    }

    /// Songs played faster or slower sound higher or lower, or don't.
    fn pitch(&self, item: &AVPlayerItem) {
        // SAFETY: on the main thread; both names are Apple's own.
        unsafe {
            if let Some(how) = if self.sound.keep_pitch { AVAudioTimePitchAlgorithmSpectral } else { AVAudioTimePitchAlgorithmVarispeed } {
                item.setAudioTimePitchAlgorithm(how);
            }
        }
    }

    fn toggle(&mut self) {
        if self.playing() { self.pause() } else { self.resume() }
    }

    /// What the player is doing, and to whom it matters: `NOW` and the lock screen.
    fn look(&mut self) {
        // SAFETY: as in `play`.
        unsafe {
            let finite = |t: CMTime| Some(t.seconds()).filter(|s| s.is_finite()).unwrap_or(0.0);
            let item = self.player.currentItem();
            let playing = item.is_some() && self.playing();
            let position = finite(self.player.currentTime());
            let step = position as u64 / 5;
            if playing && step != self.logged {
                self.logged = step;
                // `ios/try.sh` looks for this line.
                log::info!("playing{} at {position:.0} s", if HIDDEN.load(Relaxed) { " in the background" } else { "" });
            }
            let length = self.length.unwrap_or_else(|| item.as_ref().map_or(0.0, |i| finite(i.duration())));
            *NOW.lock().unwrap() = Snapshot { load: self.load, position, length, playing };
            if let Some(item) = item
                && item.status() == AVPlayerItemStatus::Failed
                && !std::mem::replace(&mut self.failed, true)
            {
                let why = item.error().map_or("This song couldn't be played.".into(), |e| e.localizedDescription().to_string());
                let _ = self.tx.send(Cmd::Failed(self.load, why));
            }
            if playing != self.shown_playing {
                self.show();
            }
        }
    }

    /// Tell the lock screen what's playing and where: it counts on from there by itself.
    fn show(&mut self) {
        // SAFETY: as in `play`; each key is given the type Apple documents for it.
        unsafe {
            self.shown_playing = self.playing();
            let position = Some(self.player.currentTime().seconds()).filter(|s| s.is_finite()).unwrap_or(0.0);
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
            number(MPNowPlayingInfoPropertyElapsedPlaybackTime, position);
            number(MPNowPlayingInfoPropertyPlaybackRate, if self.shown_playing { self.sound.speed.into() } else { 0.0 });
            if let Some(a) = &self.artwork {
                info.insert(MPMediaItemPropertyArtwork, a);
            }
            MPNowPlayingInfoCenter::defaultCenter().setNowPlayingInfo(Some(&info));
        }
    }
}

/// The song that starts next, as load number `load`: the last one stops.
pub fn describe(load: u64, track: &Track) {
    let track = track.clone();
    on_deck(move |d, _| {
        (d.load, d.track, d.artwork, d.failed) = (load, track, None, false);
        (d.ramp, d.stopping) = (d.ramp + 1, false);
        // SAFETY: on the main thread.
        unsafe {
            d.player.pause();
            d.player.replaceCurrentItemWithPlayerItem(None);
        }
        d.show();
    });
}

pub fn load(load: u64, source: &Source, at: f64) {
    let Source { url, agent, length, .. } = source.clone();
    on_deck(move |d, mtm| {
        if load != d.load {
            return;
        }
        // SAFETY: on the main thread, with a valid address.
        unsafe {
            let Some(url) = NSURL::URLWithString(&NSString::from_str(&url)) else {
                _ = d.tx.send(Cmd::Failed(load, "YouTube gave a broken address.".into()));
                return;
            };
            let item = match agent {
                None => AVPlayerItem::playerItemWithURL(&url, mtm),
                Some(agent) => {
                    let headers = NSMutableDictionary::<NSString, AnyObject>::new();
                    headers.insert(&*NSString::from_str("User-Agent"), &NSString::from_str(agent));
                    let options = NSMutableDictionary::<NSString, AnyObject>::new();
                    options.insert(&*NSString::from_str("AVURLAssetHTTPHeaderFieldsKey"), &headers);
                    let asset: Retained<AnyObject> = msg_send![class!(AVURLAsset), URLAssetWithURL: &*url, options: &*options];
                    msg_send![class!(AVPlayerItem), playerItemWithAsset: &*asset]
                }
            };
            // YouTube's plain files count as twice their length: silence would follow.
            if let Some(length) = length {
                item.setForwardPlaybackEndTime(CMTime::with_seconds(length, 600));
            }
            d.pitch(&item);
            d.length = length;
            // `ios/try.sh` looks for this line.
            log::info!("starting song {load}{}", if HIDDEN.load(Relaxed) { " in the background" } else { "" });
            d.failed = false;
            d.player.replaceCurrentItemWithPlayerItem(Some(&item));
            if at > 0.0 {
                d.player.seekToTime(CMTime::with_seconds(at, 600));
            }
        }
        d.play();
        d.show();
    });
}

pub fn toggle() {
    on_deck(|d, _| d.toggle());
}

pub fn pause() {
    // SAFETY: on the main thread.
    on_deck(|d, _| unsafe { d.player.pause() });
}

pub fn seek(to: f64) {
    on_deck(move |d, _| {
        // SAFETY: on the main thread. The lock screen is told once the player is there.
        unsafe {
            let done = RcBlock::new(|_: objc2::runtime::Bool| on_deck(|d, _| d.show()));
            d.player.seekToTime_completionHandler(CMTime::with_seconds(to, 600), &done);
        }
    });
}

pub fn sound(sound: Sound) {
    on_deck(move |d, _| {
        d.sound = sound;
        // SAFETY: on the main thread.
        unsafe {
            if let Some(item) = d.player.currentItem() {
                d.pitch(&item);
            }
            // A paused one would start playing.
            if d.playing() && d.player.rate() != 0.0 {
                d.player.setRate(sound.speed);
                d.show();
            }
        }
    });
}

/// How loud the song plays, 0 to 1.
pub fn volume(volume: f32) {
    on_deck(move |d, _| {
        d.volume = volume;
        if d.playing() {
            d.ramp += 1;
            // SAFETY: on the main thread.
            unsafe { d.player.setVolume(volume) };
        }
    });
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

/// What the player was doing a moment ago; asks for the next look.
pub fn snapshot() -> Snapshot {
    on_deck(|d, _| d.look());
    *NOW.lock().unwrap()
}

pub fn repaint(ctx: &egui::Context) {
    if !HIDDEN.load(Relaxed) {
        ctx.request_repaint();
    }
}
