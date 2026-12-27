//! A music video's moving picture. The sound engine plays the video's sound, like any
//! song's; the phone's own player shows the picture, silent and kept in step with it
//! (`output/reel.rs`).

use std::time::{Duration, Instant};

use eframe::egui_wgpu::RenderState;
use egui::{TextureId, Vec2, vec2};

use crate::output::Reel;
use crate::sound::Snapshot;
use crate::versions::Film;

/// How far the picture may be off the sound (s): less than this isn't seen.
const IN_STEP: f64 = 0.06;
/// The same while paused.
const STILL: f64 = 0.2;
/// Further off than this it's sought to: closer by, it can jump.
const FAR: f64 = 1.5;
/// How long an attempt to get in step is given, and a seek before the next one.
const PATIENCE: Duration = Duration::from_millis(600);
const SEEK_PATIENCE: Duration = Duration::from_secs(5);

/// Where the picture is, and what it's doing.
#[derive(Clone, Copy, Debug)]
pub struct At {
    pub seconds: f64,
    pub speed: f32,
    pub length: f64,
    pub seeking: bool,
}

#[derive(Debug, PartialEq)]
enum Step {
    Stay,
    Pause,
    Seek(f64),
    Play,
}

/// What gets the picture in step with the sound. `tried`, `sought`: how long ago it was last
/// told anything, and to seek.
fn step(at: At, sound: &Snapshot, tried: Duration, sought: Duration) -> Step {
    let off = (sound.position - at.seconds).abs();
    if at.speed != 0.0 && !sound.playing {
        return Step::Pause;
    }
    // Over before its sound is: the last picture stays.
    let over = at.length > 0.0 && sound.position > at.length - 0.2;
    if over || tried < PATIENCE || (at.seeking && sought < SEEK_PATIENCE) {
        return Step::Stay;
    }
    let sought_lately = sought < SEEK_PATIENCE;
    match sound.playing {
        false if off > STILL && !sought_lately => Step::Seek(sound.position),
        true if off > FAR && !sought_lately => Step::Seek(sound.position),
        true if off > IN_STEP || at.speed != sound.speed => Step::Play,
        _ => Step::Stay,
    }
}

struct Picture {
    texture: wgpu::Texture,
    id: TextureId,
}

/// What a music video shows on.
pub struct Screen {
    gpu: Option<RenderState>,
    film: Option<Film>,
    reel: Option<Reel>,
    picture: Option<Picture>,
    /// This film has a picture in `picture`; before that it's the last one's.
    shows: bool,
    tried: Option<Instant>,
    sought: Option<Instant>,
}

impl Screen {
    pub fn new(gpu: Option<&RenderState>) -> Self {
        Self { gpu: gpu.cloned(), film: None, reel: None, picture: None, shows: false, tried: None, sought: None }
    }

    /// The picture as it is now, and its size in pixels.
    pub fn picture(&self) -> Option<(TextureId, Vec2)> {
        let p = self.picture.as_ref().filter(|_| self.shows)?;
        Some((p.id, vec2(p.texture.width() as f32, p.texture.height() as f32)))
    }

    /// Show `film` in step with `sound`, or hold it while nobody looks. What went wrong with it, once.
    pub fn roll(&mut self, film: Option<&Film>, sound: Option<Snapshot>) -> Option<String> {
        if self.film.as_ref() != film {
            (self.film, self.reel, self.shows) = (film.cloned(), film.and_then(Reel::new), false);
            (self.tried, self.sought) = (None, None);
        }
        let reel = self.reel.as_ref()?;
        if let Some(e) = reel.error() {
            self.reel = None;
            return Some(e);
        }
        let at = reel.at()?;
        let Some(sound) = sound else {
            if at.speed != 0.0 {
                reel.pause();
            }
            return None;
        };
        let ago = |t: Option<Instant>| t.map_or(Duration::MAX, |t| t.elapsed());
        let now = Some(Instant::now());
        match step(at, &sound, ago(self.tried), ago(self.sought)) {
            Step::Stay => {}
            Step::Pause => reel.pause(),
            Step::Seek(to) => {
                (self.tried, self.sought) = (now, now);
                reel.seek(to);
            }
            Step::Play => {
                self.tried = now;
                reel.play(sound.position, sound.speed);
            }
        }
        let (gpu, picture, shows) = (self.gpu.as_ref()?, &mut self.picture, &mut self.shows);
        reel.frame(|pixels, stride, width, height| {
            draw(gpu, picture, pixels, stride, width, height);
            *shows = true;
        });
        None
    }
}

/// Put a frame (BGRA, `stride` bytes to a row) on the graphics chip.
fn draw(gpu: &RenderState, picture: &mut Option<Picture>, pixels: &[u8], stride: u32, width: u32, height: u32) {
    let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let same = picture.take_if(|p| p.texture.size() == size);
    if let Some(old) = picture.take() {
        gpu.renderer.write().free_texture(&old.id);
    }
    let picture = picture.insert(same.unwrap_or_else(|| {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("music video"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let id = gpu.renderer.write().register_native_texture(&gpu.device, &view, wgpu::FilterMode::Linear);
        Picture { texture, id }
    }));
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: &picture.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        pixels,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: Some(height) },
        size,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_follows_the_sound() {
        let long = Duration::from_secs(60);
        let at = |seconds, speed| At { seconds, speed, length: 200.0, seeking: false };
        let sound = |position, playing| Snapshot { position, playing, speed: 1.0, ..Default::default() };
        let go = |a, s| step(a, &s, long, long);
        assert_eq!(go(at(10.0, 1.0), sound(10.03, true)), Step::Stay);
        assert_eq!(go(at(10.0, 1.0), sound(10.3, true)), Step::Play);
        assert_eq!(go(at(10.0, 0.0), sound(10.0, true)), Step::Play);
        assert_eq!(go(at(10.0, 1.0), sound(50.0, true)), Step::Seek(50.0));
        // Another speed.
        assert_eq!(go(at(10.0, 1.0), Snapshot { speed: 1.5, ..sound(10.0, true) }), Step::Play);
        // Paused, and sought in while paused.
        assert_eq!(go(at(10.0, 1.0), sound(10.0, false)), Step::Pause);
        assert_eq!(go(at(10.0, 0.0), sound(10.1, false)), Step::Stay);
        assert_eq!(go(at(10.0, 0.0), sound(12.0, false)), Step::Seek(12.0));
        // Not asked over and over: a slow connection never got there.
        let lately = Duration::from_millis(100);
        assert_eq!(step(at(10.0, 0.0), &sound(50.0, true), lately, lately), Step::Stay);
        assert_eq!(step(at(48.0, 0.0), &sound(50.0, true), Duration::from_secs(1), Duration::from_secs(1)), Step::Play);
        assert_eq!(step(At { seeking: true, ..at(10.0, 0.0) }, &sound(50.0, true), Duration::from_secs(1), Duration::from_secs(1)), Step::Stay);
        // Its end.
        assert_eq!(go(at(200.0, 0.0), sound(200.5, true)), Step::Stay);
    }
}
