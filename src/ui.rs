//! The screens, in Aeri's look: its fonts, icons and colors (ytm-rs, GPL-3.0), laid out for
//! a phone held in one hand.

use std::collections::HashMap;

use egui::{Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2, pos2, vec2};

use crate::player::{Cmd, Player, State, THUMB_PX, large_cover};
use crate::yt::{Track, sized};

const BACKGROUND: Color32 = Color32::from_rgb(0x0c, 0x0a, 0x0e);
const TEXT: Color32 = Color32::WHITE;
const DIM: Color32 = Color32::from_rgb(0xb2, 0xac, 0xba);
const GLASS: Color32 = Color32::from_rgb(0x24, 0x20, 0x29);
const ERROR: Color32 = Color32::from_rgb(0xff, 0x9a, 0x9a);
const ACCENT: Color32 = Color32::from_rgb(0xc9, 0xb6, 0xf2);

const PLAY: &str = "\u{e13c}";
const PAUSE: &str = "\u{e12e}";
const BACK: &str = "\u{e15f}";
const FORWARD: &str = "\u{e160}";
const SEARCH: &str = "\u{e151}";
const CLOSE: &str = "\u{e1b2}";
const DOWN: &str = "\u{e06d}";

const MARGIN: f32 = 16.0;
const ROW: f32 = 64.0;
const BAR: f32 = 64.0;
/// The smallest thing a finger hits well, by Apple's guidelines.
const TOUCH: f32 = 44.0;

pub struct App {
    player: Player,
    query: String,
    textures: HashMap<String, TextureHandle>,
    /// The playing cover shrunk to a few pixels: stretched over the screen, a soft glow of
    /// its colors.
    glow: Option<(String, TextureHandle, Color32)>,
    open: bool,
    /// "Sign out" was tapped once: the second tap does it.
    sure: bool,
    /// Where the finger holds the progress bar, 0 to 1.
    seeking: Option<f32>,
}

impl App {
    pub fn new(ctx: &egui::Context) -> anyhow::Result<Self> {
        fonts(ctx);
        ctx.set_theme(egui::Theme::Dark);
        let player = Player::start(ctx.clone())?;
        // For the automatic check on a simulator (`.github/workflows/ios.yml`).
        // On iPhone it's typed on the keyboard instead, by `output/ios.rs`.
        let query = if cfg!(target_os = "ios") { String::new() } else { std::env::var("YTM_TEST_QUERY").unwrap_or_default() };
        if !query.is_empty() {
            player.send(Cmd::Search(query.clone()));
        }
        Ok(Self { player, query, textures: HashMap::new(), glow: None, open: false, sure: false, seeking: None })
    }

    /// The texture of a cover, asked for when it isn't here yet.
    fn texture(&mut self, ctx: &egui::Context, s: &mut State, url: &str) -> Option<TextureHandle> {
        if let Some(t) = self.textures.get(url) {
            return Some(t.clone());
        }
        match s.covers.get_mut(url) {
            None => self.player.send(Cmd::Cover(url.to_owned())),
            Some(slot) => {
                let image = slot.clone()?;
                if self.textures.len() > 200 {
                    self.textures.clear();
                }
                let t = ctx.load_texture(url, image, TextureOptions::LINEAR);
                self.textures.insert(url.to_owned(), t.clone());
                return Some(t);
            }
        }
        None
    }

    fn glow(&mut self, ctx: &egui::Context, s: &State) {
        let Some(url) = s.current().and_then(large_cover) else { return };
        if self.glow.as_ref().is_some_and(|(u, ..)| *u == url) {
            return;
        }
        let Some(Some(image)) = s.covers.get(&url) else { return };
        let (small, accent) = shrink(image);
        self.glow = Some((url, ctx.load_texture("glow", small, TextureOptions::LINEAR), accent));
    }

    fn accent(&self) -> Color32 {
        self.glow.as_ref().map_or(ACCENT, |(.., a)| *a)
    }

    fn cover(&mut self, ui: &Ui, s: &mut State, track: &Track, rect: Rect, radius: u8, large: bool) {
        let small = track.cover.as_deref().map(|u| sized(u, THUMB_PX));
        let big = large.then(|| large_cover(track)).flatten().and_then(|u| self.texture(ui.ctx(), s, &u));
        // The list's small cover stands in until the large one is here.
        let texture = big.or_else(|| self.texture(ui.ctx(), s, &small?));
        match texture {
            Some(t) => {
                // A video's picture is wide: its middle square.
                let [w, h] = t.size().map(|n| n as f32);
                let (x, y) = ((1.0 - h / w).max(0.0) / 2.0, (1.0 - w / h).max(0.0) / 2.0);
                let uv = Rect::from_min_max(pos2(x, y), pos2(1.0 - x, 1.0 - y));
                ui.painter().add(egui::epaint::RectShape::filled(rect, CornerRadius::same(radius), Color32::WHITE).with_texture(t.id(), uv));
            }
            None => _ = ui.painter().rect_filled(rect, radius, GLASS),
        }
    }

    fn search_screen(&mut self, ui: &mut Ui, s: &mut State, area: Rect) {
        let left = area.left() + MARGIN;
        let width = area.width() - 2.0 * MARGIN;
        ui.painter().text(pos2(left, area.top() + 12.0), Align2::LEFT_TOP, "Search", bold(32.0), TEXT);
        self.account(ui, s, pos2(area.right() - MARGIN, area.top() + 32.0));

        let field = Rect::from_min_size(pos2(left, area.top() + 62.0), vec2(width, 48.0));
        ui.painter().rect_filled(field, 21, GLASS);
        ui.painter().text(field.left_center() + vec2(24.0, 0.0), Align2::CENTER_CENTER, SEARCH, icon(18.0), DIM);
        let inner = Rect::from_min_max(field.min + vec2(44.0, 0.0), field.max - vec2(TOUCH, 0.0));
        let edit = egui::TextEdit::singleline(&mut self.query)
            .frame(egui::Frame::NONE)
            .font(FontId::proportional(17.0))
            .text_color(TEXT)
            .hint_text(egui::RichText::new("Songs and artists").color(DIM))
            .align(Align2::LEFT_CENTER);
        let edit = ui.put(inner, edit);
        if self.query.is_empty() && s.results.is_empty() && !s.searching && std::env::var_os("YTM_TEST_QUERY").is_some() {
            edit.request_focus();
        }
        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.query.trim().is_empty() {
            self.player.send(Cmd::Search(self.query.trim().to_owned()));
        }
        if !self.query.is_empty() && button(ui, field.right_center() - vec2(24.0, 0.0), CLOSE, 18.0, DIM, "Clear") {
            self.query.clear();
            edit.request_focus();
        }

        let list = Rect::from_min_max(pos2(area.left(), field.bottom() + 12.0), area.max);
        let middle = list.center_top() + vec2(0.0, 80.0);
        let note = |ui: &Ui, text: &str, color| {
            let text = ui.painter().layout(text.to_owned(), FontId::proportional(16.0), color, width - 32.0);
            ui.painter().galley(middle - vec2(text.size().x / 2.0, 0.0), text, color);
        };
        if let Some(e) = s.error.as_deref().filter(|_| s.results.is_empty()) {
            return note(ui, e, ERROR);
        }
        if s.searching {
            egui::Spinner::new().size(28.0).color(self.accent()).paint_at(ui, Rect::from_center_size(middle, Vec2::splat(28.0)));
            return;
        }
        if s.results.is_empty() {
            return note(ui, "Search for a song to play it.", DIM);
        }

        let results = std::mem::take(&mut s.results);
        let playing = s.current().map(|t| t.id.clone());
        let mut ui = ui.new_child(UiBuilder::new().max_rect(list));
        ui.set_clip_rect(list);
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show_rows(&mut ui, ROW, results.len(), |ui, range| {
            for i in range {
                let t = &results[i];
                let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}, {}", t.title, t.artists)));
                if row.is_pointer_button_down_on() {
                    ui.painter().rect_filled(rect, 0, Color32::from_white_alpha(14));
                }
                let cover = Rect::from_min_size(rect.min + vec2(MARGIN, 8.0), Vec2::splat(48.0));
                self.cover(ui, s, t, cover, 5, false);
                let current = playing.as_deref() == Some(&*t.id);
                let mut right = rect.right() - MARGIN;
                if let Some(d) = t.duration {
                    right = ui.painter().text(pos2(right, rect.center().y), Align2::RIGHT_CENTER, clock(d.into()), FontId::proportional(13.0), DIM).left() - 12.0;
                }
                let x = cover.right() + 12.0;
                line(ui, pos2(x, rect.center().y - 10.0), right - x, &t.title, semibold(16.0), if current { self.accent() } else { TEXT });
                line(ui, pos2(x, rect.center().y + 11.0), right - x, &t.artists, FontId::proportional(14.0), DIM);
                if row.clicked() {
                    self.player.send(Cmd::Play(results.clone(), i));
                }
            }
        });
        s.results = results;
    }

    /// "Sign in" or "Sign out", its right middle at `at`.
    fn account(&mut self, ui: &mut Ui, s: &State, at: Pos2) {
        let label = match (s.signing_in, s.signed_in, self.sure) {
            (true, ..) => "Signing in…",
            (_, false, _) => "Sign in",
            (_, true, false) => "Sign out",
            (_, true, true) => "Really sign out?",
        };
        let shown = ui.painter().text(at, Align2::RIGHT_CENTER, label, semibold(15.0), if s.signed_in { DIM } else { ACCENT });
        let r = ui.interact(Rect::from_center_size(shown.center(), vec2(shown.width() + 16.0, TOUCH)), ui.scope_id().with("account"), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !s.signing_in, label));
        if r.clicked() && !s.signing_in {
            match (s.signed_in, self.sure) {
                (false, _) => self.player.send(Cmd::SignIn),
                (true, false) => return self.sure = true,
                (true, true) => self.player.send(Cmd::SignOut),
            }
        }
        // Any other tap takes it back.
        if ui.input(|i| i.pointer.any_click()) {
            self.sure = false;
        }
    }

    fn mini(&mut self, ui: &mut Ui, s: &mut State, track: &Track, rect: Rect) {
        let bar = ui.interact(rect, ui.scope_id().with("mini"), Sense::click());
        ui.painter().rect_filled(rect, 18, GLASS);
        let cover = Rect::from_min_size(rect.min + Vec2::splat(10.0), Vec2::splat(BAR - 20.0));
        self.cover(ui, s, track, cover, 5, false);
        let end = rect.right() - 8.0 - TOUCH * 2.0;
        let x = cover.right() + 12.0;
        line(ui, pos2(x, rect.center().y - 9.0), end - x - 8.0, &track.title, semibold(15.0), TEXT);
        let (under, color) = match (&s.error, &s.note) {
            (Some(e), _) => (e.as_str(), ERROR),
            (_, Some(n)) => (n.as_str(), DIM),
            _ => (track.artists.as_str(), DIM),
        };
        line(ui, pos2(x, rect.center().y + 10.0), end - x - 8.0, under, FontId::proportional(13.0), color);
        self.play_button(ui, s, pos2(end + TOUCH / 2.0, rect.center().y), 24.0, TEXT);
        if button(ui, pos2(end + TOUCH * 1.5, rect.center().y), FORWARD, 22.0, TEXT, "Next song") {
            self.player.send(Cmd::Next);
        }
        let part = (s.position / s.length.max(1.0)).clamp(0.0, 1.0) as f32;
        let track_line = Rect::from_min_size(rect.left_bottom() + vec2(18.0, -3.0), vec2(rect.width() - 36.0, 2.0));
        ui.painter().rect_filled(track_line, 1, Color32::from_white_alpha(30));
        ui.painter().rect_filled(track_line.with_max_x(track_line.left() + track_line.width() * part), 1, self.accent());
        if bar.clicked() {
            self.open = true;
        }
    }

    fn play_button(&mut self, ui: &mut Ui, s: &State, at: Pos2, size: f32, color: Color32) {
        if s.loading {
            egui::Spinner::new().size(size).color(color).paint_at(ui, Rect::from_center_size(at, Vec2::splat(size)));
        } else if button(ui, at, if s.playing { PAUSE } else { PLAY }, size, color, if s.playing { "Pause" } else { "Play" }) {
            self.player.send(Cmd::Toggle);
        }
    }

    fn now_playing(&mut self, ui: &mut Ui, s: &mut State, track: &Track, screen: Rect, area: Rect) {
        // Takes the touches meant for what's under it; pulled down, it closes.
        let sheet = ui.interact(screen, ui.scope_id().with("sheet"), Sense::click_and_drag());
        if sheet.dragged() && sheet.total_drag_delta().is_some_and(|d| d.y > 90.0 && d.y > 2.0 * d.x.abs()) {
            self.open = false;
        }
        ui.painter().rect_filled(screen, 0, BACKGROUND);
        if let Some((_, glow, _)) = &self.glow {
            ui.painter().image(glow.id(), screen, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::from_gray(130));
        }
        let accent = self.accent();
        if button(ui, area.left_top() + vec2(MARGIN + 12.0, 28.0), DOWN, 26.0, TEXT, "Close") {
            self.open = false;
        }
        let left = area.left() + 24.0;
        let width = area.width() - 48.0;
        // The controls keep their room; the cover takes what's left.
        let side = width.min(area.height() - 56.0 - 300.0).max(80.0);
        let cover = Rect::from_center_size(pos2(area.center().x, area.top() + 56.0 + side / 2.0 + 8.0), Vec2::splat(side));
        let shadow = egui::Shadow { offset: [0, 10], blur: 60, spread: 0, color: Color32::from_black_alpha(140) };
        ui.painter().add(shadow.as_shape(cover, 12));
        self.cover(ui, s, track, cover, 12, true);

        let mut y = cover.bottom() + 40.0;
        line(ui, pos2(left, y), width, &track.title, bold(26.0), TEXT);
        y += 30.0;
        line(ui, pos2(left, y), width, &track.artists, FontId::proportional(17.0), DIM);

        y += 44.0;
        let bar = Rect::from_center_size(pos2(area.center().x, y), vec2(width, TOUCH));
        let drag = ui.interact(bar, ui.scope_id().with("seek"), Sense::click_and_drag());
        drag.widget_info(|| egui::WidgetInfo::slider(true, s.position, "Position in the song"));
        if let Some(p) = drag.interact_pointer_pos().filter(|_| s.length > 0.0) {
            self.seeking = Some(((p.x - left) / width).clamp(0.0, 1.0));
        }
        let part = self.seeking.map_or(s.position / s.length.max(1.0), f64::from).clamp(0.0, 1.0);
        if (drag.drag_stopped() || drag.clicked())
            && let Some(to) = self.seeking.take()
        {
            // Shown there at once, before the player says so.
            s.position = f64::from(to) * s.length;
            self.player.send(Cmd::Seek(s.position));
        }
        let thick = if drag.is_pointer_button_down_on() { 8.0 } else { 5.0 };
        let groove = Rect::from_center_size(bar.center(), vec2(width, thick));
        ui.painter().rect_filled(groove, 4, Color32::from_white_alpha(50));
        ui.painter().rect_filled(groove.with_max_x(left + width * part as f32), 4, accent);
        let small = FontId::proportional(13.0);
        ui.painter().text(pos2(left, y + 20.0), Align2::LEFT_CENTER, clock(part * s.length), small.clone(), DIM);
        ui.painter().text(pos2(left + width, y + 20.0), Align2::RIGHT_CENTER, clock(s.length), small, DIM);

        y += 76.0;
        ui.painter().circle_filled(pos2(area.center().x, y), 36.0, Color32::WHITE);
        self.play_button(ui, s, pos2(area.center().x, y), 30.0, BACKGROUND);
        if button(ui, pos2(area.center().x - 88.0, y), BACK, 30.0, TEXT, "Previous song") {
            self.player.send(Cmd::Previous);
        }
        if button(ui, pos2(area.center().x + 88.0, y), FORWARD, 30.0, TEXT, "Next song") {
            self.player.send(Cmd::Next);
        }
        if let Some((e, color)) = s.error.as_ref().map(|e| (e, ERROR)).or(s.note.as_ref().map(|n| (n, DIM))) {
            let text = ui.painter().layout(e.clone(), FontId::proportional(14.0), color, width);
            ui.painter().galley(pos2(left, y + 48.0), text, color);
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        BACKGROUND.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl App {
    fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let (screen, area) = (ctx.viewport_rect(), ctx.content_rect());
        let player = self.player.clone();
        let mut s = player.state();
        self.glow(&ctx, &s);
        ui.painter().rect_filled(screen, 0, BACKGROUND);

        // `YTM_TEST_QUERY`: the first song found plays by itself.
        if s.queue.is_empty() && !s.results.is_empty() && std::env::var_os("YTM_TEST_QUERY").is_some() {
            player.send(Cmd::Play(s.results.clone(), 0));
            self.open = std::env::var_os("YTM_TEST_OPEN").is_some_and(|v| !v.is_empty());
        }

        let track = s.current().cloned();
        let shown = ctx.animate_bool_with_time_and_easing(egui::Id::unique("open"), self.open && track.is_some(), 0.28, egui::emath::easing::cubic_out);
        if shown < 1.0 {
            ui.add_enabled_ui(!self.open, |ui| {
                let mut list = area;
                if track.is_some() {
                    list.max.y -= BAR + 8.0;
                }
                self.search_screen(ui, &mut s, list);
                if let Some(t) = &track {
                    let bar = Rect::from_min_max(pos2(area.left() + 10.0, area.bottom() - BAR), pos2(area.right() - 10.0, area.bottom()));
                    self.mini(ui, &mut s, t, bar);
                }
            });
        }
        if shown > 0.0
            && let Some(t) = &track
        {
            let down = vec2(0.0, (1.0 - shown) * screen.height());
            self.now_playing(ui, &mut s, t, screen.translate(down), area.translate(down));
        }
    }
}

fn fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (family, name, bytes) in [
        (FontFamily::Proportional, "inter", &include_bytes!("../assets/fonts/Inter-Regular.ttf")[..]),
        (FontFamily::Name("semibold".into()), "inter-semibold", include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
        (FontFamily::Name("bold".into()), "inter-bold", include_bytes!("../assets/fonts/Inter-ExtraBold.ttf")),
        (FontFamily::Name("icons".into()), "lucide", include_bytes!("../assets/fonts/lucide.ttf")),
    ] {
        fonts.font_data.insert(name.into(), egui::FontData::from_static(bytes).into());
        fonts.families.insert(family, std::iter::once(name.to_owned()).chain(fallback.iter().cloned()).collect());
    }
    ctx.set_fonts(fonts);
}

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// An icon to tap, its touch area larger than it looks.
fn button(ui: &mut Ui, at: Pos2, glyph: &str, size: f32, color: Color32, label: &str) -> bool {
    let r = ui.interact(Rect::from_center_size(at, Vec2::splat(TOUCH.max(size + 14.0))), ui.scope_id().with((label, at.x as i32)), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let color = if r.is_pointer_button_down_on() { color.gamma_multiply(0.5) } else { color };
    ui.painter().text(at, Align2::CENTER_CENTER, glyph, icon(size), color);
    r.clicked()
}

/// One line of text from `at` (its left middle), cut with "…" at `width`.
fn line(ui: &Ui, at: Pos2, width: f32, text: &str, font: FontId, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(at - vec2(0.0, galley.size().y / 2.0), galley, color);
}

/// 202.4 → "3:22".
fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// `image` as 6 × 6 averages, and its most colorful one lightened to read on dark.
fn shrink(image: &egui::ColorImage) -> (egui::ColorImage, Color32) {
    const N: usize = 6;
    let [w, h] = image.size;
    let mut pixels = Vec::with_capacity(N * N);
    for by in 0..N {
        for bx in 0..N {
            let (mut sum, mut n) = ([0u64; 3], 0);
            for y in (by * h / N..(by + 1) * h / N).step_by(4) {
                for x in (bx * w / N..(bx + 1) * w / N).step_by(4) {
                    let p = image.pixels[y * w + x];
                    for (s, c) in sum.iter_mut().zip([p.r(), p.g(), p.b()]) {
                        *s += u64::from(c);
                    }
                    n += 1;
                }
            }
            let [r, g, b] = sum.map(|s| (s / n.max(1)) as u8);
            pixels.push(Color32::from_rgb(r, g, b));
        }
    }
    let spread = |c: &Color32| c.r().max(c.g()).max(c.b()) - c.r().min(c.g()).min(c.b());
    let vivid = pixels.iter().copied().max_by_key(spread).unwrap_or(ACCENT);
    let accent = if spread(&vivid) < 24 { ACCENT } else { vivid.lerp_to_gamma(Color32::WHITE, 0.45) };
    (egui::ColorImage::new([N, N], pixels), accent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks() {
        assert_eq!([clock(0.0), clock(202.9), clock(3723.0), clock(-1.0)], ["0:00", "3:22", "1:02:03", "0:00"]);
    }

    /// Fingers on the real screens, over the silent player: a song's row plays it, the
    /// small player opens, the bar seeks, a pull down closes.
    #[test]
    fn taps_reach_what_they_should() {
        use egui::{Event, PointerButton, TouchDeviceId, TouchId, TouchPhase};
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx).unwrap();
        let song = |id: &str| Track { id: id.into(), title: id.into(), duration: Some(200), ..Default::default() };
        app.player.state().results = vec![song("one"), song("two")];
        let mut time = 0.0;
        let mut frame = |app: &mut App, events: Vec<Event>| {
            time += 0.05;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(393.0, 852.0))), time: Some(time), events, ..Default::default() };
            ctx.run_ui(input, |ui| app.draw(ui)).textures_delta.clear();
        };
        let finger = |phase, at: Pos2| {
            let mut e = vec![Event::Touch { device_id: TouchDeviceId(0), id: TouchId(0), phase, pos: at, force: None }];
            match phase {
                TouchPhase::Start => e.extend([Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Default::default() }]),
                TouchPhase::Move => e.push(Event::PointerMoved(at)),
                _ => e.extend([Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Default::default() }, Event::PointerGone]),
            }
            e
        };
        let mut swipe = |app: &mut App, from: Pos2, to: Pos2| {
            frame(app, vec![]);
            frame(app, finger(TouchPhase::Start, from));
            if from != to {
                frame(app, finger(TouchPhase::Move, from.lerp(to, 0.5)));
                frame(app, finger(TouchPhase::Move, to));
            }
            frame(app, finger(TouchPhase::End, to));
            for _ in 0..10 {
                frame(app, vec![]);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        };

        let second_row = pos2(150.0, 62.0 + 48.0 + 12.0 + ROW * 1.5);
        swipe(&mut app, second_row, second_row);
        assert_eq!(app.player.state().current().map(|t| t.id.clone()).as_deref(), Some("two"));
        assert!(!app.open);

        let mini = pos2(150.0, 852.0 - BAR / 2.0);
        swipe(&mut app, mini, mini);
        assert!(app.open);

        // The bar sits 114 under the cover, which is as wide as the screen allows.
        let bar = 56.0 + 8.0 + 345.0 + 40.0 + 30.0 + 44.0;
        swipe(&mut app, pos2(100.0, bar), pos2(24.0 + 345.0 / 2.0, bar));
        let at = app.player.state().position;
        assert!((at - 100.0).abs() < 3.0, "seeked to {at}");
        assert!(app.open);

        swipe(&mut app, pos2(200.0, 200.0), pos2(200.0, 400.0));
        assert!(!app.open);
    }

    #[test]
    fn glow_takes_the_covers_color() {
        let red = egui::ColorImage::filled([60, 40], Color32::from_rgb(200, 0, 0));
        let (small, accent) = shrink(&red);
        assert_eq!(small.pixels[0], Color32::from_rgb(200, 0, 0));
        assert!(accent.r() > accent.g());
        assert_eq!(shrink(&egui::ColorImage::filled([3, 3], Color32::GRAY)).1, ACCENT);
    }
}
