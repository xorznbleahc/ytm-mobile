//! The pieces every screen is made of: Aeri's fonts, colors, icons and rows that swipe.

use std::cell::Cell;

use crate::settings::{FONT, LYRICS_FONT, Settings};
use egui::{Align2, Color32, FontFamily, FontId, Id, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};

pub const BACKGROUND: Color32 = Color32::from_rgb(0x0c, 0x0a, 0x0e);
pub const TEXT: Color32 = Color32::from_rgb(242, 240, 245);
pub const DIM: Color32 = Color32::from_rgb(0xb2, 0xac, 0xba);
pub const ERROR: Color32 = Color32::from_rgb(0xff, 0x9a, 0x9a);
/// Aeri's own accent, until a cover gives one.
pub const RED: Color32 = Color32::from_rgb(255, 48, 72);

pub const BACK: &str = "\u{e15f}";
pub const FORWARD: &str = "\u{e160}";
pub const SEARCH: &str = "\u{e151}";
pub const CLOSE: &str = "\u{e1b2}";
pub const DOWN: &str = "\u{e06d}";
pub const LEFT: &str = "\u{e06e}";
pub const HOUSE: &str = "\u{e0f5}";
pub const SHUFFLE: &str = "\u{e15e}";
pub const REPEAT: &str = "\u{e146}";
pub const REPEAT_ONE: &str = "\u{e1fd}";
pub const QUEUE: &str = "\u{e2e0}";
pub const PERSON: &str = "\u{e19f}";
pub const LIBRARY_ICON: &str = "\u{e100}";
pub const RADIO: &str = "\u{e142}";
pub const THUMB_UP: &str = "\u{e18a}";
pub const THUMB_DOWN: &str = "\u{e189}";
pub const DISC: &str = "\u{e494}";
pub const GEAR: &str = "\u{e154}";
pub const MIC: &str = "\u{e349}";
pub const CHECK: &str = "\u{e06c}";
pub const MORE: &str = "\u{e0b7}";
pub const RIGHT: &str = "\u{e06f}";
pub const PLAY: &str = "\u{e13c}";
pub const VOLUME: &str = "\u{e1ab}";
pub const NOTE: &str = "\u{e122}";
pub const SPARKLES: &str = "\u{e412}";

/// The smallest thing a finger hits well, by Apple's guidelines.
pub const TOUCH: f32 = 44.0;

thread_local! {
    static INK: Cell<[Color32; 2]> = const { Cell::new([TEXT, DIM]) };
}

/// Write in these colors from here on: the theme's.
pub fn write_in(text: [Color32; 2]) {
    INK.set(text);
}

/// Text's color.
pub fn ink() -> Color32 {
    INK.get()[0]
}

/// The quieter one, for what matters less.
pub fn soft() -> Color32 {
    INK.get()[1]
}

/// White at `a` opacity, for controls and panels.
pub fn glass(a: f32) -> Color32 {
    Color32::from_white_alpha((a * 255.0) as u8)
}

pub fn shade(a: f32) -> Color32 {
    Color32::from_black_alpha((a * 255.0) as u8)
}

/// Regular, semibold and bold of each font in Settings.
const FONTS: [[&[u8]; 3]; 3] = [
    [include_bytes!("../../assets/fonts/Inter-Regular.ttf"), include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"), include_bytes!("../../assets/fonts/Inter-ExtraBold.ttf")],
    [include_bytes!("../../assets/fonts/Figtree-Regular.ttf"), include_bytes!("../../assets/fonts/Figtree-SemiBold.ttf"), include_bytes!("../../assets/fonts/Figtree-ExtraBold.ttf")],
    [include_bytes!("../../assets/fonts/DMSans-Regular.ttf"), include_bytes!("../../assets/fonts/DMSans-SemiBold.ttf"), include_bytes!("../../assets/fonts/DMSans-Bold.ttf")],
];

/// Write in the fonts chosen.
pub fn fonts(ctx: &egui::Context, settings: &Settings) {
    let font = settings.get(FONT);
    let lyrics = settings.get(LYRICS_FONT).checked_sub(1).unwrap_or(font);
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (family, name, bytes) in [
        (FontFamily::Proportional, "regular", FONTS[font][0]),
        (FontFamily::Name("semibold".into()), "semibold", FONTS[font][1]),
        (FontFamily::Name("bold".into()), "bold", FONTS[font][2]),
        (FontFamily::Name("lyrics regular".into()), "lyrics regular", FONTS[lyrics][0]),
        (FontFamily::Name("lyrics semibold".into()), "lyrics semibold", FONTS[lyrics][1]),
        (FontFamily::Name("lyrics bold".into()), "lyrics bold", FONTS[lyrics][2]),
        (FontFamily::Name("icons".into()), "lucide", &include_bytes!("../../assets/fonts/lucide.ttf")[..]),
    ] {
        fonts.font_data.insert(name.into(), egui::FontData::from_static(bytes).into());
        fonts.families.insert(family, std::iter::once(name.to_owned()).chain(fallback.iter().cloned()).collect());
    }
    ctx.set_fonts(fonts);
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

/// One of the lyrics' own fonts, such as "lyrics bold".
pub fn named(size: f32, family: &str) -> FontId {
    FontId::new(size, FontFamily::Name(family.into()))
}

pub fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// Something to tap over `rect`: whether it was, and its color while a finger is on it.
pub fn tap(ui: &Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug, label: &str, color: Color32) -> (bool, Color32) {
    let r = ui.interact(rect, ui.scope_id().with((label, Id::unique(id))), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    (r.clicked(), if r.is_pointer_button_down_on() { color.gamma_multiply(0.5) } else { color })
}

/// An icon to tap, its touch area larger than it looks.
pub fn button(ui: &Ui, at: Pos2, glyph: &str, size: f32, color: Color32, label: &str) -> bool {
    let (clicked, color) = tap(ui, Rect::from_center_size(at, Vec2::splat(TOUCH.max(size + 14.0))), "icon", label, color);
    ui.painter().text(at, Align2::CENTER_CENTER, glyph, icon(size), color);
    clicked
}

/// A rounded button with a label, its left middle at `at`; `width` 0 fits the label.
pub fn pill(ui: &Ui, at: Pos2, width: f32, glyph: Option<&str>, label: &str, fill: Color32, color: Color32) -> (bool, Rect) {
    let text = ui.painter().layout_no_wrap(label.to_owned(), semibold(15.0), color);
    let lead = if glyph.is_some() { 24.0 } else { 0.0 };
    let rect = Rect::from_min_size(at - vec2(0.0, 20.0), vec2(width.max(text.size().x + lead + 32.0), 40.0));
    let (clicked, fill) = tap(ui, rect.expand2(vec2(0.0, 2.0)), "pill", label, fill);
    ui.painter().rect_filled(rect, 20, fill);
    let left = rect.center().x - (text.size().x + lead) / 2.0;
    match glyph {
        // Aeri's play button is a solid triangle, not the outline of its icon font.
        Some("") => play_glyph(ui, pos2(left + 7.0, at.y), 7.0, color, false),
        Some(glyph) => _ = ui.painter().text(pos2(left + 8.0, at.y), Align2::CENTER_CENTER, glyph, icon(16.0), color),
        None => {}
    }
    ui.painter().galley(pos2(left + lead, at.y - text.size().y / 2.0), text, color);
    (clicked, rect)
}

/// Options side by side across `rect`, the chosen one filled in; which one was tapped.
pub fn segments(ui: &Ui, rect: Rect, title: &str, options: &[&str], chosen: Option<usize>) -> Option<usize> {
    ui.painter().rect_filled(rect, 12, glass(0.09));
    let width = rect.width() / options.len() as f32;
    let mut tapped = None;
    for (i, option) in options.iter().enumerate() {
        let part = Rect::from_min_size(rect.min + vec2(width * i as f32, 0.0), vec2(width, rect.height()));
        let on = chosen == Some(i);
        let (clicked, color) = tap(ui, part, title, option, if on { BACKGROUND } else { ink() });
        if on {
            ui.painter().rect_filled(part.shrink(3.0), 10, ink());
        }
        ui.painter().text(part.center(), Align2::CENTER_CENTER, option, semibold(14.0), color);
        if clicked {
            tapped = Some(i);
        }
    }
    tapped
}

/// A play triangle `r` tall each way from its centroid, or pause bars while `playing`.
pub fn play_glyph(ui: &Ui, at: Pos2, r: f32, color: Color32, playing: bool) {
    if playing {
        for dx in [-0.45, 0.45] {
            ui.painter().rect_filled(Rect::from_center_size(at + vec2(dx * r, 0.0), vec2(r * 0.42, r * 1.7)), r * 0.1, color);
        }
    } else {
        let back = -r * 0.6 + r / 15.0;
        let points = vec![at + vec2(back, -r), at + vec2(r + r / 15.0, 0.0), at + vec2(back, r)];
        ui.painter().add(Shape::convex_polygon(points, color, Stroke::NONE));
    }
}

/// The playing row's bars, rising and falling while it plays.
pub fn equalizer(ui: &Ui, rect: Rect, playing: bool, color: Color32) {
    let time = if playing { ui.input(|i| i.time) as f32 } else { 0.0 };
    for (i, pace) in [5.1f32, 6.7, 4.3].into_iter().enumerate() {
        let high = if playing { 0.6 + 0.4 * (time * pace + i as f32 * 1.7).sin() } else { 0.2 };
        let x = rect.left() + rect.width() * (i as f32 + 0.5) / 3.0;
        let bar = Rect::from_min_max(pos2(x - 1.75, rect.bottom() - rect.height() * high.max(0.2)), pos2(x + 1.75, rect.bottom()));
        ui.painter().rect_filled(bar, 1.5, color);
    }
}

/// From `top` down to `bottom`.
pub fn gradient(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    for (at, color) in [(rect.left_top(), top), (rect.right_top(), top), (rect.left_bottom(), bottom), (rect.right_bottom(), bottom)] {
        mesh.colored_vertex(at, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(mesh);
}

/// Text in at most `rows` rows of `width`, cut with "…".
pub fn wrapped(ui: &Ui, width: f32, rows: usize, text: &str, font: FontId, color: Color32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width.max(0.0));
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = rows == 1;
    ui.painter().layout_job(job)
}

/// One line of text from `at` (its left middle).
pub fn line(ui: &Ui, at: Pos2, width: f32, text: &str, font: FontId, color: Color32) {
    let galley = wrapped(ui, width, 1, text, font, color);
    ui.painter().galley(at - vec2(0.0, galley.size().y / 2.0), galley, color);
}

/// How far a row of things `full` wide, shown in `rect`, is swiped to the left.
/// `sideways`: the finger on the screen moves that way, rather than scrolling the page.
pub fn swiped(ui: &Ui, id: Id, rect: Rect, full: f32, sideways: Option<bool>) -> f32 {
    let (mut offset, mut speed) = ui.data(|d| d.get_temp::<(f32, f32)>(id)).unwrap_or_default();
    let before = offset;
    let (held, moved, dt) = ui.input(|i| {
        let mine = i.pointer.press_origin().is_some_and(|at| rect.intersect(ui.clip_rect()).contains(at));
        (mine && i.pointer.primary_down(), i.pointer.delta().x, i.stable_dt.clamp(0.001, 0.1))
    });
    if held && ui.is_enabled() {
        if sideways == Some(true) {
            offset -= moved;
            speed += (-moved / dt - speed) * 0.4;
        } else {
            speed = 0.0;
        }
    } else if speed != 0.0 {
        offset += speed * dt;
        speed *= (-4.0 * dt).exp();
        ui.ctx().request_repaint();
    }
    offset = offset.clamp(0.0, (full - rect.width()).max(0.0));
    // Stopped at an end, or all but.
    if !held && (offset == before || speed.abs() < 8.0) {
        speed = 0.0;
    }
    ui.data_mut(|d| d.insert_temp(id, (offset, speed)));
    offset
}

/// 202.4 → "3:22".
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
#[test]
fn clocks() {
    assert_eq!([clock(0.0), clock(202.9), clock(3723.0), clock(-1.0)], ["0:00", "3:22", "1:02:03", "0:00"]);
}
