//! The themes Aeri's listeners share on its site, and what of one this app draws: its colors,
//! backgrounds, corners, cover and lyrics. Nothing the site sends is trusted as it comes.
//!
//! The format, its defaults and its limits are Aeri's (`preset.rs`, `themes_site.rs`), GPL-3.0.

use std::sync::Arc;

use anyhow::{Context, ensure};
use egui::Color32;
use serde_json::{Value, json};

use crate::art::readable;
use crate::settings;
use crate::ui::style::{self, Fill, LyricStyle, colour};
use crate::ui::{BACKGROUND, DIM, TEXT};

/// Where the pictures and the list are asked for.
pub const SITE: &str = "https://themes.aerimusic.app";
/// How many of the most downloaded show.
const TOP: usize = 30;
/// A few dozen themes of some KB each are far under this.
const MAX_LIST: usize = 8 << 20;
/// Pictures are kept no wider than a card is sharp at.
const PICTURE_PX: u32 = 640;

/// A theme as the site lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub slug: String,
    pub name: String,
    /// Who made it.
    pub by: String,
    /// Its picture's path on the site.
    picture: Option<String>,
    body: Value,
    /// Its background's color and its accent, for until the picture is here.
    pub colors: [Color32; 2],
}

impl Theme {
    /// A theme of the site's answer, or one `written` before, if it's sound.
    pub fn read(v: &Value) -> Option<Self> {
        let slug = v["slug"].as_str().filter(|s| (1..=40).contains(&s.len()) && !["aeri", "classic"].contains(s))?;
        let body = v.get("body").filter(|b| b.is_object() && within_limits(b))?;
        // The official ones are all published by Aeri: whom they're by is in the theme.
        let makers = body["__creators"].as_array().filter(|_| v["official"] == true);
        let makers = makers.map(|m| m.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "));
        let owner = &v["owner"];
        let by = [makers.as_deref(), owner["name"].as_str(), owner["login"].as_str()].into_iter().flatten().map(|n| shown(n, 40)).find(|n| !n.is_empty());
        let name = v["name"].as_str().map(|n| shown(n, 60)).filter(|n| !n.is_empty());
        Some(Self {
            slug: slug.to_owned(),
            name: name.unwrap_or_else(|| slug.to_owned()),
            by: by.unwrap_or_default(),
            // Its maker's, or else the site's own of it.
            picture: ["image", "card"].iter().filter_map(|k| v[k].as_str()).find(|p| valid_picture(p)).map(str::to_owned),
            body: body.clone(),
            colors: [base(body), accent(body).unwrap_or(crate::ui::RED)],
        })
    }

    pub fn written(&self) -> Value {
        json!({ "slug": self.slug, "name": self.name, "owner": { "name": self.by }, "image": self.picture, "body": self.body })
    }

    pub fn picture(&self) -> Option<String> {
        self.picture.as_ref().map(|path| format!("{SITE}{path}"))
    }
}

/// The first `TOP` sound themes in the site's list, once each.
fn list(answer: &Value) -> Arc<[Arc<Theme>]> {
    let mut themes: Vec<Arc<Theme>> = Vec::new();
    for t in crate::yt::arr(&answer["items"]).iter().filter_map(Theme::read) {
        if themes.len() < TOP && !themes.iter().any(|other| other.slug == t.slug) {
            themes.push(t.into());
        }
    }
    themes.into()
}

/// The list as it was last time.
pub fn kept() -> Arc<[Arc<Theme>]> {
    list(&settings::kept("themes"))
}

/// The most downloaded themes, kept for when the site can't be reached.
pub async fn fetch(http: &reqwest::Client) -> anyhow::Result<Arc<[Arc<Theme>]>> {
    // Aeri's own two are in the site's list as well.
    let url = format!("{SITE}/api/themes?sort=popular&page=0&limit={}", TOP + 2);
    let mut answer = http.get(url).header("User-Agent", crate::lyrics::USER_AGENT).send().await?.error_for_status()?;
    let mut body = Vec::new();
    while let Some(chunk) = answer.chunk().await? {
        ensure!(body.len() + chunk.len() <= MAX_LIST, "the themes' list is far too long");
        body.extend_from_slice(&chunk);
    }
    let themes = list(&serde_json::from_slice(&body)?);
    ensure!(!themes.is_empty(), "the site listed no themes");
    settings::keep("themes", &json!({ "items": themes.iter().map(|t| t.written()).collect::<Vec<_>>() }));
    Ok(themes)
}

/// A theme's picture, no larger than it's shown: anyone may have sent it to the site.
pub fn picture(bytes: &[u8]) -> anyhow::Result<image::RgbImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(4096), Some(4096));
    reader.limits(limits);
    let picture = reader.decode().context("a theme's picture")?;
    Ok(if picture.width() > PICTURE_PX { picture.thumbnail(PICTURE_PX, PICTURE_PX) } else { picture }.to_rgb8())
}

/// `/media/`, 32 hex digits and a kind of picture, as the site names them.
fn valid_picture(path: &str) -> bool {
    let Some((name, kind)) = path.strip_prefix("/media/").and_then(|file| file.split_once('.')) else { return false };
    name.len() == 32 && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) && matches!(kind, "png" | "jpg" | "webp")
}

/// Text from the site as it's shown: one line of at most `max` letters.
fn shown(text: &str, max: usize) -> String {
    let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    line.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

/// Numbers within a million either way, lists of at most 64 and no endless text, so nothing
/// comes out infinite or is drawn thousands of times over.
fn within_limits(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_f64().is_some_and(|f| f.abs() <= 1e6),
        Value::String(s) => s.len() <= 20_000,
        Value::Array(a) => a.len() <= 64 && a.iter().all(within_limits),
        Value::Object(o) => o.values().all(within_limits),
        _ => true,
    }
}

// -------------------------------------------------------------------- what's drawn

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// The cover, blurred and flowing.
    Moving,
    /// The cover, blurred.
    Still,
    /// A touch of the accent over the theme's color.
    Accent,
    Solid,
    /// The cover itself over the whole screen, behind Now playing.
    Cover,
}

/// A background, by the shader's numbers.
#[derive(Clone, Copy)]
pub struct Scene {
    pub mode: Mode,
    pub dim: f32,
    pub intensity: f32,
    pub saturation: f32,
    pub scale: f32,
    pub contrast: f32,
    /// Black over it, at its top and its bottom.
    pub shades: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Rounded,
    Circle,
    /// It turns while the song plays.
    Record,
}

/// How the app looks: Aeri's own way, or a theme's.
pub struct Look {
    /// None for the cover's.
    pub accent: Option<Color32>,
    pub base: Color32,
    /// Text's color, and the quieter one.
    pub text: [Color32; 2],
    pub page: Scene,
    pub playing: Scene,
    /// How fast the background moves.
    pub speed: f64,
    /// How round the corners of songs' covers, of cards and of chips are.
    pub thumb: u8,
    pub card: u8,
    pub chip: u8,
    /// Now playing's cover: its shape, its corners by its side, its seconds to a turn, and
    /// whether it has a record's grooves.
    pub shape: Shape,
    pub corner: Corner,
    pub turn: f64,
    pub grooves: bool,
    lyrics: Option<LyricStyle>,
    /// `lyrics` by whether words light up one by one, letters wave and lit words glow.
    styles: [Option<&'static LyricStyle>; 8],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Corner {
    Points(f32),
    Share(f32),
}

impl Default for Look {
    fn default() -> Self {
        let page = Scene { mode: Mode::Moving, dim: 0.5, intensity: 0.9, saturation: 1.35, scale: 1.12, contrast: 1.0, shades: [0.12, 0.55] };
        Self {
            accent: None,
            base: BACKGROUND,
            text: [TEXT, DIM],
            page,
            playing: Scene { dim: 0.6, intensity: 1.0, saturation: 1.5, scale: 1.2, ..page },
            speed: 1.0,
            thumb: 5,
            card: 8,
            chip: 10,
            shape: Shape::Rounded,
            corner: Corner::Points(10.0),
            turn: 60.0,
            grooves: false,
            lyrics: None,
            styles: [None; 8],
        }
    }
}

impl Look {
    /// A field left out is as Aeri has it by default; one that makes no sense, too.
    pub fn of(theme: Option<&Theme>) -> Self {
        let own = Self::default();
        let Some(body) = theme.map(|t| &t.body) else { return own };
        let at = |path: &str| body.pointer(path);
        let maybe = |path: &str, lo: f32, hi: f32| at(path).and_then(Value::as_f64).map(|n| (n as f32).clamp(lo, hi));
        let n = |path: &str, lo: f32, hi: f32, or: f32| maybe(path, lo, hi).unwrap_or(or);
        let word = |path: &str| at(path).and_then(Value::as_str).unwrap_or_default();

        let mode = match word("/background/mode") {
            "kawarp" => Mode::Moving,
            "accent_gradient" => Mode::Accent,
            "solid" => Mode::Solid,
            "cover_fullbleed" => Mode::Cover,
            _ => Mode::Still,
        };
        let playing = Scene {
            mode,
            dim: {
                // A second cover under the first shows through it.
                let under = n("/background/layer/opacity", 0.0, 1.0, 0.0) * n("/background/layer/brightness", 0.0, 1.0, 1.0);
                let dim = n("/background/np_dim", 0.0, 1.0, 0.25);
                dim + (1.0 - dim) * under
            },
            intensity: n("/background/intensity", 0.0, 4.0, 1.0),
            saturation: n("/background/saturation", 0.0, 4.0, 1.5),
            scale: n("/background/scale", 0.5, 4.0, 1.2),
            contrast: n("/background/np_contrast", 0.2, 3.0, 1.0),
            shades: match at("/background/scrim_gradient").and_then(Value::as_array).map(Vec::as_slice) {
                Some([top, bottom]) => [top, bottom].map(|a| a.as_f64().unwrap_or_default().clamp(0.0, 0.95) as f32),
                _ => [0.6, 1.4].map(|part| (n("/background/scrim", 0.0, 4.0, 0.0) * part).min(0.95)),
            },
        };
        let page = Scene {
            mode: match word("/app/page_bg") {
                // Behind lists, it's blurred.
                "same" if mode == Mode::Cover => Mode::Moving,
                "same" => mode,
                "static" => Mode::Still,
                "accent" => Mode::Accent,
                _ => Mode::Solid,
            },
            dim: maybe("/app/page_dim", 0.0, 1.0).unwrap_or(n("/background/page_dim", 0.0, 1.0, 0.5)),
            intensity: playing.intensity * 0.9,
            saturation: maybe("/app/page_saturation", 0.0, 4.0).unwrap_or(playing.saturation * 0.9),
            scale: maybe("/app/page_scale", 0.5, 4.0).unwrap_or((playing.scale - 0.08).max(1.0)),
            contrast: n("/app/page_contrast", 0.2, 3.0, 1.0),
            shades: own.page.shades,
        };
        let accent = accent(body);
        let ink = |path: &str, luma: f32, or: Color32| {
            let own = if word(path) == "accent" { accent } else { colour(word(path)) };
            readable(own.unwrap_or(or), luma)
        };
        let round = |path: &str, or: u8| maybe(path, 0.0, 255.0).map_or(or, |r| r as u8);
        Self {
            accent,
            base: base(body),
            text: [ink("/app/text_color", 180.0, TEXT), ink("/app/text_dim", 140.0, DIM)],
            page,
            playing,
            speed: n("/background/speed", 0.0, 20.0, 1.0).into(),
            thumb: round("/app/thumb_radius", own.thumb),
            card: round("/app/card_radius", own.card),
            chip: round("/app/chip_radius", own.chip),
            shape: match word("/cover/shape") {
                "circle" => Shape::Circle,
                "record" => Shape::Record,
                _ => Shape::Rounded,
            },
            corner: maybe("/cover/radius_pct", 0.0, 0.5).map_or(Corner::Points(n("/cover/radius", 0.0, 255.0, 3.0)), Corner::Share),
            turn: n("/cover/spin_secs", 4.0, 1e6, 60.0).into(),
            grooves: at("/cover/record_details") == Some(&Value::Bool(true)),
            lyrics: Some(lyrics(&body["lyrics"])),
            styles: [None; 8],
        }
    }

    /// The radius of the corners of a cover this wide.
    pub fn rounded(&self, side: f32) -> u8 {
        let radius = match (self.shape, self.corner) {
            (Shape::Circle | Shape::Record, _) => side / 2.0,
            (_, Corner::Points(px)) => px,
            (_, Corner::Share(part)) => part * side,
        };
        radius.clamp(0.0, (side / 2.0).clamp(0.0, 255.0)) as u8
    }

    /// The lyrics' style, with what Settings switches off left out.
    pub fn style(&mut self, words: bool, wave: bool, glow: bool) -> &'static LyricStyle {
        let Some(l) = &self.lyrics else { return style::look(words, wave, glow) };
        // The renderer tells styles apart by their address, so each stays.
        // shortcut: some KB stay behind for each theme tried, free them if themes come to change by themselves.
        self.styles[usize::from(words) | usize::from(wave) << 1 | usize::from(glow) << 2].get_or_insert_with(|| {
            let mut l = l.clone();
            if !words {
                l.fill = Fill::Line;
            }
            l.letter_wave.on &= wave;
            l.wobble &= wave;
            if !glow {
                (l.glow_alpha, l.long_glow_alpha) = (0.0, 0.0);
            }
            Box::leak(Box::new(l))
        })
    }
}

/// The theme's accent, light enough to read; none for the cover's.
fn accent(body: &Value) -> Option<Color32> {
    match body["accent"].as_str() {
        None => Some(Color32::from_rgb(255, 0, 51)),
        Some(name) => style::hex(name).map(|c| readable(c, crate::art::ACCENT_LUMA)),
    }
}

/// The theme's page color, deep enough for light text.
fn base(body: &Value) -> Color32 {
    let c = body.pointer("/background/solid").and_then(Value::as_str).and_then(colour).unwrap_or(Color32::from_rgb(3, 3, 3));
    c.lerp_to_gamma(Color32::BLACK, 1.0 - (56.0 / crate::art::luma(c).max(1.0)).min(1.0))
}

/// A theme's lyrics within what the renderer can draw. As in Aeri: sizes that text is laid
/// out by or that are divided by, how wide blurs are, and pairs that have to be in order.
fn lyrics(v: &Value) -> LyricStyle {
    let mut l: LyricStyle = if v.is_null() {
        Default::default()
    } else {
        serde_json::from_value(v.clone()).inspect_err(|e| log::warn!("a theme's lyrics: {e}")).unwrap_or_default()
    };
    let fit = |v: &mut f32, lo: f32, hi: f32| *v = v.clamp(lo, hi);
    fit(&mut l.rem, 4.0, 64.0);
    l.font_rem.iter_mut().for_each(|s| fit(&mut s[1], 0.5, 40.0));
    let steps = l.font_vw_steps.iter_mut().map(|[_, lo, _, hi]| (lo, hi, 0.5, 40.0));
    let sizes = [&mut l.font_vw, &mut l.font_vw_full].into_iter().flatten().map(|[lo, _, hi]| (lo, hi, 0.5, 40.0));
    let gaps = [&mut l.padding_vw, &mut l.line_padding_vh].into_iter().flatten().map(|[lo, _, hi]| (lo, hi, 0.0, 48.0));
    for (lo, hi, least, most) in steps.chain(sizes).chain(gaps) {
        fit(lo, least, most);
        fit(hi, *lo, most);
    }
    // Made for a wide window, they'd leave a phone no room.
    l.padding_inline.iter_mut().for_each(|p| fit(p, 0.0, 32.0));
    fit(&mut l.line_height, 0.5, 4.0);
    fit(&mut l.line_padding_rem, 0.0, 50.0);
    fit(&mut l.stroke_em, 0.0, 0.5);
    fit(&mut l.glow_rem, 0.0, 20.0);
    fit(&mut l.letter_wave.glow_rem, 0.0, 20.0);
    fit(&mut l.anchor, 0.1, 0.9);
    for scale in [&mut l.background_em, &mut l.roman_scale, &mut l.trans_scale, &mut l.rest_scale, &mut l.active_scale, &mut l.fullscreen_scale] {
        fit(scale, 0.25, 4.0);
    }
    for scale in [&mut l.hover_scale, &mut l.scroll_scale].into_iter().flatten() {
        fit(scale, 0.25, 4.0);
    }
    l.instrumental_rem.iter_mut().for_each(|r| fit(r, 0.5, 40.0));
    l.active_blur_from.iter_mut().for_each(|b| fit(b, 0.0, 64.0));
    for step in [&mut l.past, &mut l.upcoming, &mut l.past_line_synced, &mut l.upcoming_line_synced].into_iter().flatten() {
        fit(&mut step[1], 0.0, 64.0);
    }
    // Some are written dark on Aeri's light pages, which this app doesn't have.
    let colors = [&mut l.sung_color, &mut l.past_color, &mut l.roman_color, &mut l.trans_color];
    for c in colors.into_iter().chain(&mut l.agent_colors) {
        if colour(c).is_some_and(|c| crate::art::luma(c) < 110.0) {
            *c = "white".into();
        }
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    const PICTURE: &str = "/media/0123456789abcdef0123456789abcdef.webp";

    fn theme(body: Value) -> Theme {
        Theme::read(&json!({ "slug": "one", "body": body })).unwrap()
    }

    #[test]
    fn the_list_is_checked() {
        let item = |slug: &str| json!({ "slug": slug, "name": " Mid\nnight ", "owner": { "login": "ann" }, "image": null, "card": PICTURE, "body": {} });
        let mut items = vec![item("aeri"), item("a"), item("a"), json!({ "slug": "no-body" }), json!({ "slug": "far", "body": { "x": 1e9 } }), json!(3)];
        items.extend((0..40).map(|i| item(&format!("t{i}"))));
        let themes = list(&json!({ "items": items }));
        assert_eq!(themes.len(), TOP);
        let first = &themes[0];
        assert_eq!((&*first.slug, &*first.name, &*first.by, first.picture()), ("a", "Mid night", "ann", Some(format!("{SITE}{PICTURE}"))));
        assert_eq!(themes[1].slug, "t0");
        // Kept and read again, it's the same.
        assert_eq!(Theme::read(&first.written()).as_ref(), Some(&**first));
        for path in ["https://elsewhere/x.png", "/media/../../x.png", "/media/0123.webp", "/media/0123456789ABCDEF0123456789abcdef.webp", "/media/0123456789abcdef0123456789abcdef.svg"] {
            assert!(!valid_picture(path), "{path}");
        }
        assert!(list(&Value::Null).is_empty());
    }

    #[test]
    fn a_theme_gives_its_look() {
        let mut look = Look::of(Some(&theme(json!({
            "accent": "#000040",
            "background": { "mode": "cover_fullbleed", "solid": "#87CEEB", "np_dim": 0.5, "layer": { "opacity": 0.5 }, "scrim": 0.3 },
            "app": { "page_bg": "same", "text_color": "#1B365D", "thumb_radius": 1000 },
            "cover": { "shape": "record", "spin_secs": 0 },
            "lyrics": { "fill": "word", "glow_alpha": 1, "sung_color": "#222831", "line_height": 0, "some_new_thing": 1 }
        }))));
        assert!(look.playing.mode == Mode::Cover && look.page.mode == Mode::Moving);
        assert!((look.playing.dim - 0.75).abs() < 1e-6 && (look.playing.shades[0] - 0.18).abs() < 1e-6);
        assert!(look.thumb == 255 && look.turn == 4.0 && look.rounded(300.0) == 150);
        // Light text stays readable, whatever the theme says.
        assert!(crate::art::luma(look.base) < 60.0 && crate::art::luma(look.text[0]) > 170.0);
        assert!(crate::art::luma(look.accent.unwrap()) > 85.0);
        let on = look.style(true, true, true);
        assert!(on.fill == Fill::Word && on.glow_alpha == 1.0 && on.line_height == 0.5 && on.sung_color == "white");
        assert!(std::ptr::eq(on, look.style(true, true, true)));
        let off = look.style(false, false, false);
        assert!(off.fill == Fill::Line && off.glow_alpha == 0.0 && !off.letter_wave.on);
    }

    #[test]
    fn nonsense_is_as_if_left_out() {
        let mut look = Look::of(Some(&theme(json!({ "accent": "system", "background": 3, "app": { "page_bg": [], "text_color": "mauve" }, "cover": { "radius": "x" }, "lyrics": { "rem": "big" } }))));
        assert!(look.accent.is_none() && look.text[0] == TEXT && look.playing.mode == Mode::Still && look.page.mode == Mode::Solid);
        assert!(look.corner == Corner::Points(3.0) && look.style(true, true, true).rem == 10.0);
    }

    #[test]
    fn pictures_are_kept_small() {
        let png = |w, h| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::RgbImage::new(w, h).write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        assert_eq!(picture(&png(1280, 800)).unwrap().dimensions(), (640, 400));
        assert_eq!(picture(&png(480, 300)).unwrap().dimensions(), (480, 300));
        assert!(picture(&png(5000, 2)).is_err() && picture(b"no").is_err());
    }

    /// Asks the site itself: `cargo test -- --ignored the_site`.
    #[tokio::test]
    #[ignore]
    async fn the_site_lists_themes() {
        let http = reqwest::Client::new();
        let themes = fetch(&http).await.unwrap();
        assert_eq!(themes.len(), TOP);
        for t in themes.iter() {
            let bytes = http.get(t.picture().expect(&t.slug)).send().await.unwrap().bytes().await.unwrap();
            let size = picture(&bytes).expect(&t.slug).dimensions();
            let lyrics = t.body.get("lyrics").cloned().unwrap_or(json!({}));
            let parsed = serde_json::from_value::<LyricStyle>(lyrics).map(|_| ());
            let look = Look::of(Some(t));
            println!("{} by {}: {size:?} {:?}/{:?} {:?} lyrics {parsed:?}", t.name, t.by, look.playing.mode, look.page.mode, look.shape);
            assert!(parsed.is_ok(), "{}", t.slug);
        }
    }
}
