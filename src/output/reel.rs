//! The iPhone's own player for a music video's picture: silent, and told by `film.rs` where
//! to be. Used on the main thread only.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{AnyThread, MainThreadMarker, class, msg_send};
use objc2_av_foundation::{AVPlayer, AVPlayerItem, AVPlayerItemStatus, AVPlayerItemVideoOutput};
use objc2_core_media::{CMClock, CMTime};
use objc2_core_video::{CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress};
use objc2_foundation::{NSMutableDictionary, NSNumber, NSString, NSURL};

use crate::film::At;
use crate::versions::Film;

/// 'BGRA', what the graphics chip takes as it is.
const BGRA: u32 = 0x4247_5241;

thread_local!(static SHOWING: RefCell<Option<Retained<AVPlayer>>> = const { RefCell::new(None) });

/// The app goes to the background: the picture stops, its sound plays on.
pub fn stop() {
    SHOWING.with(|p| {
        if let Some(p) = &*p.borrow() {
            // SAFETY: on the main thread, where notifications of the app come.
            unsafe { p.pause() };
        }
    });
}

pub struct Reel {
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    output: Retained<AVPlayerItemVideoOutput>,
    seeking: Rc<Cell<bool>>,
    /// `ios/try.sh` looks for the line about the first picture.
    seen: Cell<bool>,
}

fn time(seconds: f64) -> CMTime {
    // SAFETY: plain arithmetic.
    unsafe { CMTime::with_seconds(seconds, 90_000) }
}

impl Reel {
    pub fn new(film: &Film) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        // SAFETY: on the main thread, with the types Apple documents.
        unsafe {
            let url = NSURL::URLWithString(&NSString::from_str(&film.url))?;
            let item = match film.agent {
                None => AVPlayerItem::playerItemWithURL(&url, mtm),
                Some(agent) => {
                    // YouTube gives a file only to the browser its address was made for.
                    let headers = NSMutableDictionary::<NSString, NSString>::new();
                    headers.insert(&*NSString::from_str("User-Agent"), &NSString::from_str(agent));
                    let options = NSMutableDictionary::<NSString, AnyObject>::new();
                    options.insert(&*NSString::from_str("AVURLAssetHTTPHeaderFieldsKey"), &headers);
                    let asset: Retained<AnyObject> = msg_send![class!(AVURLAsset), URLAssetWithURL: &*url, options: &*options];
                    msg_send![class!(AVPlayerItem), playerItemWithAsset: &*asset]
                }
            };
            let attributes = NSMutableDictionary::<NSString, AnyObject>::new();
            // `kCVPixelBufferPixelFormatTypeKey`.
            attributes.insert(&*NSString::from_str("PixelFormatType"), &NSNumber::new_u32(BGRA));
            let output = AVPlayerItemVideoOutput::initWithPixelBufferAttributes(AVPlayerItemVideoOutput::alloc(), Some(&attributes));
            item.addOutput(&output);
            let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
            player.setMuted(true);
            // Needed to start at a given moment of the sound.
            player.setAutomaticallyWaitsToMinimizeStalling(false);
            // AirPlay takes the sound; the picture stays here.
            player.setAllowsExternalPlayback(false);
            SHOWING.with(|p| *p.borrow_mut() = Some(player.clone()));
            Some(Self { player, item, output, seeking: Rc::default(), seen: Cell::new(false) })
        }
    }

    pub fn error(&self) -> Option<String> {
        // SAFETY: on the main thread, as all below.
        unsafe {
            (self.item.status() == AVPlayerItemStatus::Failed).then(|| self.item.error().map_or("it doesn't play".into(), |e| e.to_string()))
        }
    }

    /// `None` until it's ready.
    pub fn at(&self) -> Option<At> {
        unsafe {
            if self.item.status() != AVPlayerItemStatus::ReadyToPlay {
                return None;
            }
            let length = self.item.duration().seconds();
            Some(At { seconds: self.player.currentTime().seconds(), speed: self.player.rate(), length: if length.is_finite() { length } else { 0.0 }, seeking: self.seeking.get() })
        }
    }

    pub fn pause(&self) {
        unsafe { self.player.pause() };
    }

    pub fn seek(&self, to: f64) {
        self.seeking.set(true);
        let seeking = self.seeking.clone();
        let done = RcBlock::new(move |_: Bool| seeking.set(false));
        unsafe { self.player.seekToTime_toleranceBefore_toleranceAfter_completionHandler(time(to), time(0.0), time(0.0), &done) };
    }

    /// Be at `at` right now, and go on from there.
    pub fn play(&self, at: f64, speed: f32) {
        unsafe { self.player.setRate_time_atHostTime(speed, time(at), CMClock::host_time_clock().time()) };
    }

    /// Hand over the picture for now, if it's a new one: its BGRA pixels, the bytes in a row,
    /// its width and its height.
    pub fn frame(&self, take: impl FnOnce(&[u8], u32, u32, u32)) {
        unsafe {
            let now = self.player.currentTime();
            if !self.output.hasNewPixelBufferForItemTime(now) {
                return;
            }
            let Some(buffer) = self.output.copyPixelBufferForItemTime_itemTimeForDisplay(now, std::ptr::null_mut()) else { return };
            if CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly) != 0 {
                return;
            }
            let (width, height, stride) = (CVPixelBufferGetWidth(&buffer), CVPixelBufferGetHeight(&buffer), CVPixelBufferGetBytesPerRow(&buffer));
            let pixels = CVPixelBufferGetBaseAddress(&buffer).cast::<u8>();
            if !pixels.is_null() && width > 0 && height > 0 {
                // The last row may end with its last pixel.
                let pixels = std::slice::from_raw_parts(pixels, stride * (height - 1) + width * 4);
                take(pixels, stride as u32, width as u32, height as u32);
                if !self.seen.replace(true) {
                    log::info!("picture {width}x{height} at {:.1} s", now.seconds());
                }
            }
            CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly);
        }
    }
}

impl Drop for Reel {
    fn drop(&mut self) {
        SHOWING.with(|p| _ = p.borrow_mut().take_if(|p| *p == self.player));
        // Nothing of it loads on.
        unsafe {
            self.player.pause();
            self.player.replaceCurrentItemWithPlayerItem(None);
        }
    }
}
