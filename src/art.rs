//! What a cover gives the app: a blurred backdrop for the animated background, and the accent.
//!
//! From ytm-rs (`art.rs`), GPL-3.0, after Kawarp (MIT, Better Lyrics).

use egui::Color32;

pub const SIZE: u32 = 64;

/// How far dark pixels are pulled toward the accent, at full colour (Kawarp's 45%).
const TINT: f32 = 0.45;
/// The tint aims at the accent dimmed to this luma at most (and never above the
/// sleeve's own level, see `backdrop`): the UI accent is lifted to read on dark
/// surfaces, and pulling the backdrop toward that bright a colour glows brighter
/// than the sleeve it stands for.
const TINT_LUMA: f32 = 110.0;
/// A pixel scores into the vivid bucket above this.
const VIVID_SCORE: f32 = 0.05;
/// The bucket only picks the accent if it holds this share of the cover: less is
/// noise, even when the noise out-scores everything else on the sleeve.
const VIVID_SHARE: f32 = 0.015;
/// The vivid bucket is split into this many hue sectors (30° each), and the accent
/// comes from the strongest.
const HUE_BINS: usize = 12;
/// The least luma a lifted accent has: about 3:1 on the dark UI, even for pure blue.
pub const ACCENT_LUMA: f32 = 90.0;
/// Below this much colour a cover counts as greyscale: neutral accent, no tint.
const GREYSCALE: f32 = 0.05;

#[derive(Clone)]
pub struct Art {
    /// SIZE×SIZE RGBA, already tinted and blurred.
    pub rgba: Vec<u8>,
    /// Most vivid colour, lifted for use on dark backgrounds (progress bar,
    /// highlights). A greyscale cover gets a neutral grey instead, so the UI never
    /// wears a hue the sleeve doesn't have.
    pub accent: Color32,
    /// How bright the cover is overall, 0..1.
    pub brightness: f32,
}

/// The middle square of `img`: a video's picture is wide.
pub fn process(img: &image::RgbImage) -> Art {
    let (w, h) = img.dimensions();
    let side = w.min(h);
    let view = image::imageops::crop_imm(img, (w - side) / 2, (h - side) / 2, side, side);
    process_small(&image::imageops::resize(&*view, SIZE, SIZE, image::imageops::FilterType::Triangle))
}

/// The accent, tint and blur of a cover already SIZE×SIZE.
fn process_small(small: &image::RgbImage) -> Art {
    let look = analyse(small);
    let px: Vec<[f32; 3]> = small.pixels().map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]).collect();
    backdrop(px, &look)
}

/// The backdrop from SIZE×SIZE pixels (0–255): tinted toward the accent, then blurred.
fn backdrop(mut px: Vec<[f32; 3]>, look: &Look) -> Art {
    let brightness = px.iter().map(|p| (0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]) / 255.0).sum::<f32>() / px.len().max(1) as f32;

    // Kawarp's tint pass: pull near-black regions toward the accent so dark covers
    // still produce a coloured backdrop instead of a black one. Two guards keep the
    // wash honest to the sleeve: it scales with how much colour the cover carries
    // (a greyscale one stays greyscale), and it aims at a dimmed accent.
    let mut tint = [look.accent.r() as f32, look.accent.g() as f32, look.accent.b() as f32];
    let tint_luma = 0.299 * tint[0] + 0.587 * tint[1] + 0.114 * tint[2];
    // Dimmed twice over. By luma, for the eye; and to the sleeve's own level by its
    // strongest channel, since luma barely counts red or blue: a pure red at full
    // strength is under `TINT_LUMA`, and pulling a maroon sleeve toward it turned
    // the whole backdrop a bright red the cover doesn't have. The accent is lifted
    // for the UI; the backdrop must not be lit past the cover it stands for.
    let level = px.iter().map(|p| p[0].max(p[1]).max(p[2])).sum::<f32>() / px.len().max(1) as f32;
    let tint_max = tint[0].max(tint[1]).max(tint[2]);
    let k = (TINT_LUMA / tint_luma.max(1.0)).min(level / tint_max.max(1.0)).min(1.0);
    for c in &mut tint {
        *c *= k;
    }
    // Darkness is judged, and the tint mixed, on the encoded values, the way the
    // picture looks: in linear light half-way is already a light grey, so nearly the
    // whole cover counted as dark and was pulled. Only the blur runs in linear light.
    for p in &mut px {
        let luma = (0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]) / 255.0;
        let dark = 1.0 - smoothstep(0.0, 0.5, luma);
        let pull = dark * TINT * look.colour;
        for c in 0..3 {
            p[c] = srgb_to_linear((p[c] + (tint[c] - p[c]) * pull) / 255.0);
        }
    }
    // Three box-blur passes approximate a wide Gaussian (Kawarp runs 8 Kawase passes).
    for _ in 0..3 {
        px = box_blur(&px, SIZE as usize, 6);
    }
    let rgba = px.iter().flat_map(|p| [linear_to_srgb(p[0]), linear_to_srgb(p[1]), linear_to_srgb(p[2]), 255]).collect();
    Art { rgba, accent: readable(look.accent, ACCENT_LUMA), brightness }
}

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let srgb = if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (srgb * 255.0).round().clamp(0.0, 255.0) as u8
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Two box-blur passes (one horizontal, one vertical), which together read as a
/// Gaussian.
fn box_blur(src: &[[f32; 3]], n: usize, r: usize) -> Vec<[f32; 3]> {
    if n == 0 || r == 0 {
        return src.to_vec();
    }
    let mut scratch = vec![[0.0; 3]; src.len()];
    let mut out = vec![[0.0; 3]; src.len()];
    let d = (2 * r + 1) as f32;
    let edge = n as isize - 1;

    // Seed each row once, then update the window with one leaving and one entering pixel.
    for y in 0..n {
        let mut sum = [0.0; 3];
        for offset in -(r as isize)..=r as isize {
            let x = offset.clamp(0, edge) as usize;
            let p = src[y * n + x];
            for c in 0..3 { sum[c] += p[c]; }
        }
        for x in 0..n {
            scratch[y * n + x] = [sum[0] / d, sum[1] / d, sum[2] / d];
            if x + 1 < n {
                let leave = (x as isize - r as isize).clamp(0, edge) as usize;
                let enter = (x as isize + r as isize + 1).clamp(0, edge) as usize;
                let (a, b) = (src[y * n + leave], src[y * n + enter]);
                for c in 0..3 { sum[c] += b[c] - a[c]; }
            }
        }
    }
    // Repeat down columns. The running sum makes each blur pass linear in pixel count.
    for x in 0..n {
        let mut sum = [0.0; 3];
        for offset in -(r as isize)..=r as isize {
            let y = offset.clamp(0, edge) as usize;
            let p = scratch[y * n + x];
            for c in 0..3 { sum[c] += p[c]; }
        }
        for y in 0..n {
            out[y * n + x] = [sum[0] / d, sum[1] / d, sum[2] / d];
            if y + 1 < n {
                let leave = (y as isize - r as isize).clamp(0, edge) as usize;
                let enter = (y as isize + r as isize + 1).clamp(0, edge) as usize;
                let (a, b) = (scratch[leave * n + x], scratch[enter * n + x]);
                for c in 0..3 { sum[c] += b[c] - a[c]; }
            }
        }
    }
    out
}

/// What one pass over the cover says: the accent for the UI, and how much colour
/// the sleeve carries (0..1) — the tint pull scales with it, so a greyscale cover
/// keeps a greyscale backdrop.
struct Look {
    accent: Color32,
    colour: f32,
}

/// The accent and the cover's colourfulness, from one pass over the pixels.
///
/// Vividness is scored only where colour is visible (a bright `max`): saturation
/// divided by `max` explodes in the dark, and a black cover's warm compression
/// noise out-scores every real colour on it. Scoring pixels go into a bucket split
/// by hue; the strongest hue is averaged by score — one noisy pixel can't repaint
/// the accent alone — and the bucket must hold a real share of the cover before it
/// speaks for it. What's left
/// is judged by how much colour the sleeve carries overall: a greyscale one gets a
/// neutral accent (dark covers invert to near-white, like their own ink; pale ones
/// settle at mid grey), and a cover whose colour is a diffuse cast rather than a
/// vivid area gets its mean hue faded toward grey.
fn analyse(img: &image::RgbImage) -> Look {
    let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
    // The vivid bucket, split by hue: averaging every vivid pixel together mixes the
    // sleeve's colours into one it doesn't show (blue and yellow make grey, green and
    // purple a pale mint). Each bin holds score-weighted RGB, the weight and the count.
    let (mut chroma, mut bins, mut bucket_n) = (0.0f32, [[0.0f32; 5]; HUE_BINS], 0.0f32);
    for p in img.pixels() {
        let rgb = [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0];
        for c in 0..3 {
            sum[c] += rgb[c];
        }
        n += 1.0;
        let (max, min) = (rgb[0].max(rgb[1]).max(rgb[2]), rgb[0].min(rgb[1]).min(rgb[2]));
        chroma += max - min;
        // Favour saturated, mid-to-bright pixels — but only bright enough that the
        // colour could be seen at a glance; 0.45 is past the casts dark sleeves carry.
        if max <= 0.45 {
            continue;
        }
        let sat = (max - min) / max;
        let score = sat * sat * (1.0 - (max - 0.75).abs()) * smoothstep(0.45, 0.6, max);
        if score > VIVID_SCORE {
            let bin = &mut bins[hue_bin(rgb, max, min)];
            for c in 0..3 {
                bin[c] += rgb[c] * score;
            }
            bin[3] += score;
            bin[4] += 1.0;
            bucket_n += 1.0;
        }
    }
    let mean = [sum[0] / n, sum[1] / n, sum[2] / n];
    // How colourful the sleeve is: its mean chroma, helped out by the vivid bucket's
    // share — nine-tenths black around one bright red rose should still tint a little.
    let raw = (chroma / n + bucket_n / n * 0.35).clamp(0.0, 1.0);
    let colour = smoothstep(GREYSCALE, 0.26, raw);
    // A greyscale sleeve's accent follows its tone rather than inventing a hue: a
    // dark one inverts to near-white (the sleeve's own ink), a pale one settles at
    // mid grey; both read against the blurred backdrop.
    let luma = 0.299 * mean[0] + 0.587 * mean[1] + 0.114 * mean[2];
    let neutral = if luma > 0.6 { 140.0 } else { 210.0 };
    // Each hue with the bins either side, so a hue on a bin edge isn't split — but only
    // where the middle bin is a real part of the window, so a near-empty bin can't join
    // two hues either side of it into one between them. Only a hue covering a real
    // share of the sleeve can speak for it.
    let group = |i: usize| {
        let mut g = [0.0f32; 5];
        for d in [HUE_BINS - 1, 0, 1] {
            let bin = bins[(i + d) % HUE_BINS];
            for c in 0..5 {
                g[c] += bin[c];
            }
        }
        g
    };
    let centred = |&i: &usize| bins[i][3] * 4.0 >= group(i)[3];
    let vivid = (0..HUE_BINS).filter(centred).map(group).filter(|g| g[4] / n >= VIVID_SHARE).max_by(|a, b| a[3].total_cmp(&b[3]));
    let accent = if let Some(v) = vivid {
        // A bright vivid area the sleeve really shows: the score-weighted colour of
        // its strongest hue, lifted for the UI. Full strength, whatever the cover's
        // overall greyness — this is the sleeve's identity, not its cast.
        lift([v[0] / v[3] * 255.0, v[1] / v[3] * 255.0, v[2] / v[3] * 255.0], 3.5)
    } else if colour <= 0.0 {
        Color32::from_gray(neutral as u8)
    } else {
        // Colourful overall but nothing bright and vivid to point at (a deep navy
        // sleeve, say): the mean, lifted gently. Amplifying a dark mean without
        // bound is the other way a whisper of colour became a bright wash.
        let mut c = lift([mean[0] * 255.0, mean[1] * 255.0, mean[2] * 255.0], 3.0);
        // The hue here is a wash, not a choice, so fade it toward the greyscale
        // accent as the colour drains: the boundary to greyscale is a fade, not a
        // cliff (fading to its own grey left a dim, hard-to-read accent there).
        let keep = (colour * 2.0).min(1.0);
        if keep < 1.0 {
            let fade = |v: u8| (neutral + (f32::from(v) - neutral) * keep) as u8;
            c = Color32::from_rgb(fade(c.r()), fade(c.g()), fade(c.b()));
        }
        c
    };
    Look { accent, colour }
}

/// Which of [`HUE_BINS`] equal hue sectors a pixel with chroma (`max > min`) falls in.
fn hue_bin(rgb: [f32; 3], max: f32, min: f32) -> usize {
    let d = max - min;
    let h = if max == rgb[0] {
        ((rgb[1] - rgb[2]) / d).rem_euclid(6.0)
    } else if max == rgb[1] {
        (rgb[2] - rgb[0]) / d + 2.0
    } else {
        (rgb[0] - rgb[1]) / d + 4.0
    };
    ((h / 6.0 * HUE_BINS as f32) as usize).min(HUE_BINS - 1)
}

/// Raise brightness so the colour reads on a dark UI, but no further than
/// `gain_cap`: past that, brightness is being invented rather than lifted.
fn lift(c: [f32; 3], gain_cap: f32) -> Color32 {
    let max = c[0].max(c[1]).max(c[2]).max(1.0);
    let k = (220.0 / max).clamp(1.0, gain_cap);
    Color32::from_rgb((c[0] * k).min(255.0) as u8, (c[1] * k).min(255.0) as u8, (c[2] * k).min(255.0) as u8)
}

/// How bright a colour is to the eye, 0 to 255.
pub fn luma(c: Color32) -> f32 {
    0.299 * f32::from(c.r()) + 0.587 * f32::from(c.g()) + 0.114 * f32::from(c.b())
}

/// The accent as the UI shows it. A colour bright in one channel can still be dark to
/// the eye (pure blue is under 2:1 on the dark UI): it's washed toward white until it
/// reaches `least`, [`ACCENT_LUMA`] for accents. Only the UI's copy: the backdrop tint aims at the colour itself.
pub fn readable(c: Color32, least: f32) -> Color32 {
    let l = luma(c);
    let t = ((least - l) / (255.0 - l).max(1.0)).clamp(0.0, 1.0);
    let c = [c.r(), c.g(), c.b()].map(f32::from).map(|v| (v + (255.0 - v) * t) as u8);
    Color32::from_rgb(c[0], c[1], c[2])
}

/// A neutral backdrop for when nothing is playing, with the accent and brightness the
/// app starts with (a song without a cover takes them too).
pub fn idle() -> Art {
    let n = SIZE as usize;
    let mut rgba = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 / n as f32, y as f32 / n as f32);
            let r = 40.0 + 70.0 * (1.0 - fy) * fx;
            let g = 18.0 + 10.0 * fy;
            let b = 46.0 + 60.0 * fy * (1.0 - fx);
            rgba.extend_from_slice(&[r as u8, g as u8, b as u8, 255]);
        }
    }
    Art { rgba, accent: crate::ui::RED, brightness: 0.0 }
}

/// Below this, a background behind white text is left as the theme has it.
const READABLE_KNEE: f32 = 0.2;
/// What brighter backgrounds are eased toward and never quite reach.
const READABLE_CAP: f32 = 0.3;

/// How much to darken a background whose overall brightness, as it would show (0..1),
/// is `shown`, for white text over it to stay readable (Settings › Appearance › Dim bright
/// covers). 1 leaves it be: anything up to [`READABLE_KNEE`] is, so dark covers aren't
/// dulled. Above that the brightness eases toward [`READABLE_CAP`], darkening a bright
/// cover in proportion to how far over it is.
pub fn readable_dim(shown: f32) -> f32 {
    if !shown.is_finite() || shown <= READABLE_KNEE {
        return 1.0;
    }
    let room = READABLE_CAP - READABLE_KNEE;
    let eased = READABLE_KNEE + room * (1.0 - (-(shown - READABLE_KNEE) / room).exp());
    eased / shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cover_gives_its_color() {
        let red = process(&image::RgbImage::from_pixel(90, 60, image::Rgb([200, 20, 20])));
        assert!(red.accent.r() > 2 * red.accent.g() && red.rgba.len() == (SIZE * SIZE * 4) as usize);
        let grey = process(&image::RgbImage::from_pixel(3, 3, image::Rgb([90, 90, 90]))).accent;
        assert!(grey.r() == grey.g() && grey.g() == grey.b());
        assert!(readable_dim(0.1) == 1.0 && readable_dim(0.9) < 0.4);
    }
}
