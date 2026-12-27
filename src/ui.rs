//! The screens, in Aeri's look (ytm-rs, GPL-3.0): its moving cover background, shelves,
//! cards and player bar, laid out for a phone held in one hand.

// Taken whole from Aeri, with parts only its themes use.
#[allow(dead_code)]
mod karaoke;
mod options;
mod parts;
#[allow(dead_code)]
pub mod style;
mod vector;

use std::collections::HashMap;
use std::sync::Arc;

use egui::scroll_area::{ScrollBarVisibility, ScrollSource};
use egui::{Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2, pos2, vec2};

use crate::art;
use crate::film;
use crate::lyrics::{Lyrics, Provider, Sync};
use crate::pages::{Browse, Card, Chip, EXPLORE, HOME, Items, Kind, LIBRARY, Link, Page, Rating, Shelf, Target};
use crate::player::{Cmd, Player, Repeat, State, THUMB_PX};
use crate::settings::{self, Settings, BACKDROP, BRIGHTNESS, DIM_BRIGHT, DISLIKE, DRIFT, EXTRA_SIZE, FONT, GLOW, HIDE_COVERS, HIGHLIGHT, LATIN, LYRICS_FONT, SIZE, SPEED, START, TIME_LEFT, TRANSLATION, WAVE, WEIGHT};
use crate::shader::{Background, Params};
use crate::themes::{Look, Mode, Shape, Theme};
use crate::translate::Extras;
use crate::yt::{Track, sized};
pub use parts::{BACKGROUND, DIM, RED, TEXT};
use parts::*;

const MARGIN: f32 = 16.0;
const ROW: f32 = 60.0;
const CARD: f32 = 148.0;
/// The room under a card's picture for its title and subtitle.
const CAPTION: f32 = 62.0;
const CARD_H: f32 = CARD + CAPTION;
const GAP: f32 = 14.0;
/// Under Now Playing's cover: the song's name and the controls, then the row at the bottom.
const CONTROLS: f32 = 372.0;
/// The same under the queue and the lyrics, which take the rest.
const CONTROLS_LOW: f32 = 318.0;
const CARD_PX: u32 = 360;
const BANNER_PX: u32 = 1080;
const HEADING: f32 = 58.0;
const BAR: f32 = 64.0;
const TABS: f32 = 50.0;
const TOP: f32 = 56.0;
/// On a phone held sideways: the player bar, the tabs and playlists down the left side, and
/// Up next at the right.
const SLIM: f32 = 54.0;
const RAIL: f32 = 60.0;
const ASIDE: f32 = 290.0;
const FIELD: f32 = 46.0;
/// How many of the songs found show before "Show all".
const SONGS: usize = 5;
/// How long the background takes to turn into the next song's.
const FADE: f64 = 1.2;
/// How long a video's controls stay up after a touch (s).
const CONTROLS_STAY: f64 = 3.5;
const TEXTURES_KEPT: usize = 150;
/// What Now Playing shows over its controls.
#[derive(Clone, Copy, PartialEq)]
enum View {
    Cover,
    Queue,
    Lyrics,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Home,
    Search,
    Library,
}

pub struct App {
    player: Player,
    tab: Tab,
    /// The pages opened over each tab, the last one showing.
    opened: [Vec<Browse>; 3],
    /// Home as its chips have it.
    home: Browse,
    /// Which of the account's lists Library shows.
    library: usize,
    query: String,
    all_songs: bool,
    /// Pictures by address, and when each was last drawn.
    textures: HashMap<String, (TextureHandle, f64)>,
    background: Option<Background>,
    /// Whose cover the background shows, since when, and how bright it and the last one are.
    shown: String,
    since: f64,
    brightness: [f32; 2],
    settings: Settings,
    /// The theme chosen, as it's drawn.
    look: Look,
    look_of: Option<Arc<Theme>>,
    /// How far a cover shown as a record has turned (rad).
    turned: f64,
    /// The cover's accent, and the one in use.
    cover_accent: Color32,
    accent: Color32,
    /// The playing song's ID.
    now: Option<String>,
    /// The background's own clock, running while a song plays.
    drift: f64,
    /// Now Playing is up.
    open: bool,
    view: View,
    /// Up next is open beside the pages of a phone held sideways.
    aside: bool,
    /// The song's position as the player last gave it, and when.
    heard: (f64, f64),
    /// Where the queue was drawn last, and whether that's where it stays: bringing a song to
    /// the middle goes wrong while it slides.
    list: Rect,
    settled: bool,
    /// The lyrics as they're drawn, and their own clock.
    karaoke: karaoke::View,
    clock: Clock,
    /// Whose lyrics were picked for a song, in place of the first there are.
    picked: HashMap<String, Provider>,
    /// The finger on the screen moves sideways, or up and down; unknown until it moved.
    sideways: Option<bool>,
    /// What was tapped once and can't be taken back, such as "Sign out": the second tap does it.
    sure: Option<&'static str>,
    /// How importing settings went.
    said: Option<&'static str>,
    /// What Settings is searched for.
    wanted: String,
    /// Now Playing's menu is up.
    menu: bool,
    /// Where music videos show.
    film: film::Screen,
    /// A video or the lyrics have the screen to themselves, and when that was last touched.
    full: bool,
    touched: f64,
    /// Where the finger holds the progress bar, 0 to 1.
    seeking: Option<f32>,
}

impl App {
    pub fn new(ctx: &egui::Context, gpu: Option<&eframe::egui_wgpu::RenderState>) -> anyhow::Result<Self> {
        let settings = Settings::load();
        fonts(ctx, &settings);
        ctx.set_theme(egui::Theme::Dark);
        let player = Player::start(ctx.clone(), settings.clone())?;
        // For the automatic check on a simulator (`.github/workflows/ios.yml`).
        // On iPhone it's typed on the keyboard instead, by `output/ios.rs`.
        let test = std::env::var("YTM_TEST_QUERY").ok();
        let query = test.clone().filter(|_| !cfg!(target_os = "ios")).unwrap_or_default();
        if !query.is_empty() {
            player.send(Cmd::Search(query.clone()));
        }
        Ok(Self {
            player,
            tab: if test.is_some() { Tab::Search } else { [Tab::Home, Tab::Search, Tab::Library][settings.get(START)] },
            opened: Default::default(),
            home: Browse::new(HOME),
            library: 0,
            query,
            all_songs: false,
            textures: HashMap::new(),
            background: gpu.map(Background::new),
            shown: String::new(),
            since: f64::MIN,
            brightness: [0.0; 2],
            look: Look::of(settings.theme.as_deref()),
            look_of: settings.theme.clone(),
            turned: 0.0,
            settings,
            cover_accent: RED,
            accent: RED,
            now: None,
            drift: 0.0,
            open: false,
            view: View::Cover,
            aside: false,
            heard: (0.0, 0.0),
            list: Rect::NOTHING,
            settled: false,
            karaoke: Default::default(),
            clock: Default::default(),
            picked: Default::default(),
            sideways: None,
            sure: None,
            said: None,
            wanted: String::new(),
            menu: false,
            film: film::Screen::new(gpu),
            full: false,
            touched: 0.0,
            seeking: None,
        })
    }

    /// The texture of a cover, asked for when it isn't here yet.
    fn texture(&mut self, ctx: &egui::Context, s: &mut State, url: &str) -> Option<TextureHandle> {
        let now = ctx.input(|i| i.time);
        if let Some((t, used)) = self.textures.get_mut(url) {
            *used = now;
            return Some(t.clone());
        }
        match s.covers.get_mut(url) {
            None => {
                s.covers.insert(url.to_owned(), None);
                self.player.send(Cmd::Cover(url.to_owned()));
                None
            }
            Some(there) => {
                // The graphics chip has it from here on.
                let t = ctx.load_texture(url, there.take()?, TextureOptions::LINEAR);
                if self.textures.len() >= TEXTURES_KEPT {
                    self.textures.retain(|_, (_, used)| now - *used < 5.0);
                    s.covers.retain(|url, image| image.is_some() || self.textures.contains_key(url));
                }
                self.textures.insert(url.to_owned(), (t.clone(), now));
                Some(t)
            }
        }
    }

    /// The middle of a cover, filling `rect`. `small` stands in until the large one is here.
    fn cover(&mut self, ui: &Ui, s: &mut State, url: Option<&str>, px: u32, small: bool, rect: Rect, radius: u8) {
        if !ui.is_rect_visible(rect) {
            return;
        }
        let Some((t, uv)) = self.cropped(ui, s, url, px, small, rect.aspect_ratio()) else {
            ui.painter().rect_filled(rect, radius, glass(0.08));
            return;
        };
        ui.painter().add(egui::epaint::RectShape::filled(rect, CornerRadius::same(radius), Color32::WHITE).with_texture(t.id(), uv));
    }

    /// A cover's texture, and the middle of it that's `aspect` times as wide as it's high.
    fn cropped(&mut self, ui: &Ui, s: &mut State, url: Option<&str>, px: u32, small: bool, aspect: f32) -> Option<(TextureHandle, Rect)> {
        let url = url.filter(|_| !self.settings.on(HIDE_COVERS));
        let large = url.and_then(|u| self.texture(ui.ctx(), s, &sized(u, px)));
        let t = large.or_else(|| url.filter(|_| small).and_then(|u| self.texture(ui.ctx(), s, &sized(u, THUMB_PX))))?;
        let [w, h] = t.size().map(|n| n as f32);
        let wider = (w / h) / aspect;
        let (x, y) = ((1.0 - 1.0 / wider).max(0.0) / 2.0, (1.0 - wider).max(0.0) / 2.0);
        Some((t, Rect::from_min_max(pos2(x, y), pos2(1.0 - x, 1.0 - y))))
    }

    /// Now playing's cover, in the theme's shape.
    fn front(&mut self, ui: &Ui, s: &mut State, track: &Track, rect: Rect) {
        let (px, url) = (crate::player::COVER_PX, track.cover.as_deref());
        let radius = self.look.rounded(rect.width());
        shadow(ui, rect, radius);
        if self.look.shape != Shape::Record {
            return self.cover(ui, s, url, px, true, rect, radius);
        }
        let (at, r) = (rect.center(), rect.width() / 2.0);
        match self.cropped(ui, s, url, px, true, 1.0) {
            Some((t, uv)) => disc(ui, &t, uv, at, r, self.turned as f32),
            None => _ = ui.painter().circle_filled(at, r, glass(0.08)),
        }
        if self.look.grooves {
            for i in 1..6 {
                ui.painter().circle_stroke(at, r * (0.42 + i as f32 * 0.1), egui::Stroke::new(1.0, shade(0.18)));
            }
            ui.painter().circle_filled(at, r * 0.18, shade(0.35));
            ui.painter().circle_filled(at, r * 0.044, BACKGROUND);
        }
        if s.playing {
            // It's seen to step at the background's pace.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    // ---------------------------------------------------------------- background

    /// Take in the playing song's cover, and move the background on.
    fn tune(&mut self, ctx: &egui::Context, s: &State) {
        let (now, dt) = ctx.input(|i| (i.time, i.stable_dt.min(0.1)));
        if let Some((url, art)) = s.art.as_ref().filter(|(url, _)| *url != self.shown && !self.settings.on(HIDE_COVERS)) {
            if let Some(b) = &self.background {
                b.set_art(art.clone(), self.fade(now));
            }
            self.brightness = [self.brightness[1], art.brightness];
            (self.shown, self.since, self.cover_accent) = (url.clone(), now, art.accent);
        }
        if self.settings.on(HIDE_COVERS) {
            self.cover_accent = RED;
            self.shown.clear();
        }
        self.accent = self.settings.accent().or(self.look.accent).unwrap_or(self.cover_accent);
        write_in(self.look.text);
        if self.heard.0 != s.position {
            self.heard = (s.position, now);
        }
        if s.playing && self.settings.get(BACKDROP) == 0 {
            self.drift += f64::from(dt) * settings::DRIFTS[self.settings.get(DRIFT)] * self.look.speed;
        }
        if s.playing {
            self.turned = (self.turned + f64::from(dt) * std::f64::consts::TAU / self.look.turn) % std::f64::consts::TAU;
        }
        if s.playing || self.fade(now) < 1.0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        }
    }

    fn fade(&self, now: f64) -> f32 {
        ((now - self.since) / FADE).clamp(0.0, 1.0) as f32
    }

    /// The background over `clip`: the pages', or the one behind Now Playing and its song.
    fn backdrop(&mut self, ui: &mut Ui, s: &mut State, screen: Rect, clip: Rect, playing: Option<&Track>) {
        let painter = ui.painter().with_clip_rect(clip);
        painter.rect_filled(screen, 0, self.look.base);
        let scene = if playing.is_some() { self.look.playing } else { self.look.page };
        let plain = self.settings.get(BACKDROP) == 2 || self.settings.on(HIDE_COVERS);
        if scene.mode == Mode::Solid {
            return;
        }
        if plain || scene.mode == Mode::Accent {
            return gradient(&painter, screen, self.accent.gamma_multiply(if playing.is_some() { 0.28 } else { 0.14 }), Color32::TRANSPARENT);
        }
        let level = (scene.dim * [0.6, 1.0, 1.4][self.settings.get(BRIGHTNESS)]).min(1.0);
        // How much of it the shades leave.
        let left = 1.0 - (scene.shades[0] + scene.shades[1]) / 2.0;
        let [dim_prev, dim] = self.brightness.map(|b| level * if self.settings.on(DIM_BRIGHT) { art::readable_dim(b * level * left) } else { 1.0 });
        if let Some(track) = playing.filter(|_| scene.mode == Mode::Cover) {
            let mut whole = ui.new_child(UiBuilder::new().max_rect(screen).id_salt("whole cover"));
            whole.set_clip_rect(clip);
            self.cover(&whole, s, track.cover.as_deref(), BANNER_PX, true, screen, 0);
            painter.rect_filled(screen, 0, shade(1.0 - dim));
        } else if let Some(b) = &self.background {
            let blend = self.fade(ui.input(|i| i.time));
            let intensity = if scene.mode == Mode::Still { 0.0 } else { scene.intensity };
            b.paint(&painter, screen, Params { time: self.drift as f32, blend, intensity, saturation: scene.saturation, dim, dim_prev, scale: scene.scale, contrast: scene.contrast, dither: 0.006, rotate: 0.0, alpha: 1.0 });
        } else {
            return;
        }
        gradient(&painter, screen, shade(scene.shades[0]), shade(scene.shades[1]));
    }

    // ---------------------------------------------------------------- songs and shelves

    /// A song's row; whether it was tapped. `number` stands in for the cover on albums.
    fn song(&mut self, ui: &Ui, s: &mut State, t: &Track, rect: Rect, id: Id, number: Option<usize>, time: bool) -> bool {
        if !ui.is_rect_visible(rect) {
            return false;
        }
        let row = ui.interact(rect, id, Sense::click());
        row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), format!("{}, {}", t.title, t.artists)));
        let current = self.now.as_ref() == Some(&t.id);
        let fill = if row.is_pointer_button_down_on() { 0.12 } else if current { 0.07 } else { 0.0 };
        ui.painter().rect_filled(rect.shrink2(vec2(MARGIN - 8.0, 1.0)), 8, glass(fill));
        let cover = Rect::from_center_size(pos2(rect.left() + MARGIN + 22.0, rect.center().y), Vec2::splat(44.0));
        let bars = Rect::from_center_size(cover.center(), vec2(17.0, 14.0));
        match number {
            Some(_) if current => equalizer(ui, bars, s.playing, self.accent),
            Some(n) => _ = ui.painter().text(cover.center(), Align2::CENTER_CENTER, n, regular(15.0), soft()),
            None => {
                self.cover(ui, s, t.cover.as_deref(), THUMB_PX, false, cover, self.look.thumb);
                if current {
                    ui.painter().rect_filled(cover, self.look.thumb, shade(0.5));
                    equalizer(ui, bars, s.playing, Color32::WHITE);
                }
            }
        }
        let mut right = rect.right() - MARGIN;
        if let Some(d) = t.duration.filter(|_| time) {
            right = ui.painter().text(pos2(right, rect.center().y), Align2::RIGHT_CENTER, clock(d.into()), regular(13.0), soft()).left() - 12.0;
        }
        let x = cover.right() + 12.0;
        line(ui, pos2(x, rect.center().y - 10.0), right - x, &t.title, semibold(15.0), if current { self.accent } else { ink() });
        let mut under = x;
        if t.explicit {
            let badge = Rect::from_center_size(pos2(x + 6.5, rect.center().y + 10.0), Vec2::splat(13.0));
            ui.painter().rect_filled(badge, 3, soft());
            ui.painter().text(badge.center(), Align2::CENTER_CENTER, "E", bold(9.0), BACKGROUND);
            under += 18.0;
        }
        let about = [Some(&t.artists).filter(|a| !a.is_empty()), t.plays.as_ref().filter(|_| !time)];
        let about = about.into_iter().flatten().map(String::as_str).collect::<Vec<_>>().join(" • ");
        line(ui, pos2(under, rect.center().y + 10.0), right - under, &about, regular(13.0), soft());
        row.clicked()
    }

    /// A list of songs down the page.
    fn songs(&mut self, ui: &mut Ui, s: &mut State, tracks: &[Track], numbered: bool) {
        ui.push_id("songs", |ui| {
            for (i, t) in tracks.iter().enumerate() {
                let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
                if self.song(ui, s, t, rect, ui.scope_id().with(i), numbered.then_some(i + 1), true) {
                    self.player.send(Cmd::Play(tracks.to_vec(), i));
                }
            }
        });
    }

    fn heading(ui: &mut Ui, strap: Option<&str>, title: &str) -> Rect {
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), HEADING + if strap.is_some() { 14.0 } else { 0.0 }));
        let (at, width) = (rect.left_bottom() + vec2(MARGIN, -23.0), rect.width() - 2.0 * MARGIN);
        if let Some(strap) = strap {
            line(ui, at - vec2(0.0, 23.0), width, &strap.to_uppercase(), semibold(12.0), soft());
        }
        line(ui, at, width, title, bold(22.0), ink());
        rect
    }

    /// A shelf: a heading over cards, or over songs four to a column, swiped sideways.
    fn shelf(&mut self, ui: &mut Ui, s: &mut State, shelf: &Shelf, i: usize) {
        if !shelf.title.is_empty() {
            Self::heading(ui, shelf.strap.as_deref(), &shelf.title);
        }
        let screen = ui.available_width();
        let (height, step, count) = match &shelf.items {
            Items::Cards(cards) => (CARD_H, CARD + GAP, cards.len()),
            // The next column peeks in at the edge.
            Items::Songs(songs) => (ROW * songs.len().min(4) as f32, (screen - 40.0).min(380.0), songs.len().div_ceil(4)),
            Items::Grid(cards) => return self.grid(ui, s, cards, i),
            Items::Links(links) => return self.links(ui, links, i),
        };
        let (_, rect) = ui.allocate_space(vec2(screen, height));
        if !ui.is_rect_visible(rect) {
            return;
        }
        let margin = if matches!(shelf.items, Items::Cards(_)) { MARGIN } else { 0.0 };
        let id = ui.scope_id().with(("shelf", i, &shelf.title));
        let offset = swiped(ui, id, rect, step * count as f32 + 2.0 * margin, self.sideways);
        for column in 0..count {
            let at = rect.left_top() + vec2(margin + step * column as f32 - offset, 0.0);
            match &shelf.items {
                Items::Cards(cards) => self.card(ui, s, &cards[column], Rect::from_min_size(at, vec2(CARD, CARD_H)), id.with(column)),
                Items::Songs(songs) => {
                    for (row, t) in songs.iter().enumerate().skip(column * 4).take(4) {
                        let rect = Rect::from_min_size(at + vec2(0.0, ROW * (row % 4) as f32), vec2(step, ROW));
                        if self.song(ui, s, t, rect, id.with(row), None, false) {
                            self.player.send(Cmd::Play(songs.clone(), row));
                        }
                    }
                }
                Items::Grid(_) | Items::Links(_) => {}
            }
        }
    }

    fn grid(&mut self, ui: &mut Ui, s: &mut State, cards: &[Card], i: usize) {
        let width = ui.available_width() - 2.0 * MARGIN + GAP;
        let columns = (width / 190.0).floor().max(2.0);
        let side = width / columns - GAP;
        let id = ui.scope_id().with(("grid", i));
        ui.add_space(8.0);
        for (row, cards) in cards.chunks(columns as usize).enumerate() {
            let (_, rect) = ui.allocate_space(vec2(ui.available_width(), side + CAPTION));
            for (column, c) in cards.iter().enumerate() {
                let at = rect.min + vec2(MARGIN + (side + GAP) * column as f32, 0.0);
                self.card(ui, s, c, Rect::from_min_size(at, vec2(side, side + CAPTION)), id.with((row, column)));
            }
        }
    }

    /// Buttons two to a row; Explore's own three side by side, with their icons.
    fn links(&mut self, ui: &mut Ui, links: &[Link], i: usize) {
        let icons = links.len() == 3;
        let (columns, height) = if icons { (3, 76.0) } else { (2, 48.0) };
        let width = (ui.available_width() - 2.0 * MARGIN + 10.0) / columns as f32 - 10.0;
        ui.add_space(8.0);
        for (row, links) in links.chunks(columns).enumerate() {
            let (_, line) = ui.allocate_space(vec2(ui.available_width(), height + 10.0));
            for (column, link) in links.iter().enumerate() {
                let rect = Rect::from_min_size(line.min + vec2(MARGIN + (width + 10.0) * column as f32, 0.0), vec2(width, height));
                let (clicked, fill) = tap(ui, rect, (i, row, column), &link.title, glass(0.1));
                ui.painter().rect_filled(rect, 10, fill);
                if icons {
                    let at = rect.center_top() + vec2(0.0, 27.0);
                    match &*link.page.id {
                        crate::pages::CHARTS => {
                            for (x, high) in [(-7.0, 8.0), (0.0, 18.0), (7.0, 13.0)] {
                                ui.painter().rect_filled(Rect::from_min_max(at + vec2(x - 1.5, 9.0 - high), at + vec2(x + 1.5, 9.0)), 1.5, ink());
                            }
                        }
                        id => _ = ui.painter().text(at, Align2::CENTER_CENTER, if id.contains("moods") { SPARKLES } else { DISC }, icon(20.0), ink()),
                    }
                    let label = wrapped(ui, width - 8.0, 1, &link.title, semibold(13.0), ink());
                    ui.painter().galley(pos2(rect.center().x - label.size().x / 2.0, rect.top() + 48.0), label, ink());
                } else {
                    if let Some([r, g, b]) = link.color {
                        let left = CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 };
                        ui.painter().rect_filled(rect.with_max_x(rect.left() + 6.0), left, Color32::from_rgb(r, g, b));
                    }
                    line_in(ui, rect, &link.title);
                }
                if clicked {
                    self.go(&Target::Page(link.page.clone()));
                }
            }
        }
    }

    /// A card in `rect`: its picture as wide as that, its title and subtitle under it.
    fn card(&mut self, ui: &Ui, s: &mut State, c: &Card, rect: Rect, id: Id) {
        let (at, side) = (rect.min, rect.width());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let r = ui.interact(rect, id, Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &c.title));
        let picture = Rect::from_min_size(at, Vec2::splat(side));
        let picture = if r.is_pointer_button_down_on() { picture.shrink(3.0) } else { picture };
        let radius = if c.round { (side / 2.0) as u8 } else { self.look.card };
        self.cover(ui, s, c.cover.as_deref(), CARD_PX, false, picture, radius);
        if matches!(&c.target, Target::Song(t) if self.now.as_ref() == Some(&t.id)) {
            ui.painter().rect_filled(picture, radius, shade(0.45));
            equalizer(ui, Rect::from_center_size(picture.center(), vec2(30.0, 26.0)), s.playing, Color32::WHITE);
        }
        let title = wrapped(ui, side, 2, &c.title, semibold(14.0), ink());
        let y = at.y + side + 8.0;
        let under = y + title.size().y + 10.0;
        ui.painter().galley(pos2(at.x, y), title, ink());
        line(ui, pos2(at.x, under), side, &c.subtitle, regular(13.0), soft());
        if r.clicked() {
            self.go(&c.target);
        }
    }

    fn go(&mut self, target: &Target) {
        match target {
            // A song on its own goes on with songs like it.
            Target::Song(t) => {
                self.player.send(Cmd::Play(vec![t.clone()], 0));
                self.player.send(Cmd::Radio);
            }
            Target::Page(page) => {
                self.open = false;
                self.opened[self.tab as usize].push(page.clone());
            }
        }
    }

    /// The page of the chip that was tapped.
    fn chips(&mut self, ui: &mut Ui, chips: &[Chip]) -> Option<Browse> {
        let mut tapped = None;
        if chips.is_empty() {
            return tapped;
        }
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 50.0));
        let labels: Vec<_> = chips.iter().map(|c| ui.painter().layout_no_wrap(c.title.clone(), semibold(13.5), Color32::PLACEHOLDER)).collect();
        let full: f32 = labels.iter().map(|l| l.size().x + 28.0 + 8.0).sum::<f32>() + 2.0 * MARGIN;
        let mut x = rect.left() + MARGIN - swiped(ui, ui.scope_id().with("chips"), rect, full, self.sideways);
        for (chip, label) in chips.iter().zip(labels) {
            let chip_rect = Rect::from_min_size(pos2(x, rect.top() + 8.0), vec2(label.size().x + 28.0, 34.0));
            x = chip_rect.right() + 8.0;
            let (fill, color) = if chip.selected { (ink(), BACKGROUND) } else { (glass(0.09), ink()) };
            let (clicked, fill) = tap(ui, chip_rect.expand2(vec2(0.0, 5.0)), "chip", &chip.title, fill);
            ui.painter().rect_filled(chip_rect, self.look.chip, fill);
            ui.painter().galley(chip_rect.center() - label.size() / 2.0, label, color);
            if clicked {
                tapped = Some(chip.page.clone());
            }
        }
        tapped
    }

    /// `content` down a scrolling page in `area`.
    fn scroll(&mut self, ui: &mut Ui, area: Rect, id: impl std::hash::Hash + std::fmt::Debug, content: impl FnOnce(&mut Self, &mut Ui)) {
        let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area.intersect(ui.clip_rect()));
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        // While a shelf is swiped sideways the page holds still.
        let source = if self.sideways == Some(true) { ScrollSource::MOUSE_WHEEL } else { ScrollSource::ALL };
        egui::ScrollArea::vertical().id_salt(Id::unique(id)).auto_shrink(false).scroll_source(source).scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden).show(&mut ui, |ui| {
            content(self, ui);
            ui.add_space(24.0);
        });
    }

    // ---------------------------------------------------------------- pages

    fn note(&self, ui: &Ui, area: Rect, text: &str, color: Color32) -> Rect {
        let galley = wrapped(ui, area.width() - 64.0, 8, text, regular(16.0), color);
        let rect = Align2::CENTER_CENTER.align_size_within_rect(galley.size(), area.with_max_y(area.top() + 240.0));
        ui.painter().galley(rect.min, galley, color);
        rect
    }

    fn spinner(&self, ui: &Ui, at: Pos2) {
        egui::Spinner::new().size(28.0).color(self.accent).paint_at(ui, Rect::from_center_size(at, Vec2::splat(28.0)));
    }

    fn page(&mut self, ui: &mut Ui, s: &mut State, browse: &Browse, area: Rect) {
        let page = match s.pages.get(browse) {
            None => {
                s.pages.insert(browse.clone(), None);
                self.player.send(Cmd::Open(browse.clone()));
                return;
            }
            Some(None) => return self.spinner(ui, area.center_top() + vec2(0.0, 120.0)),
            Some(Some(Err(e))) => {
                let under = self.note(ui, area, e, ERROR);
                if pill(ui, pos2(area.center().x - 60.0, under.bottom() + 40.0), 120.0, None, "Try again", glass(0.12), ink()).0 {
                    self.player.send(Cmd::Open(browse.clone()));
                }
                return;
            }
            Some(Some(Ok(page))) => page.clone(),
        };
        self.scroll(ui, area, (self.tab as u8, browse), |app, ui| {
            if page.kind != Kind::Home {
                app.header(ui, s, &page);
            } else if let Some(home) = app.chips(ui, &page.chips) {
                app.home = home;
            }
            if page.tracks.is_empty() && page.shelves.is_empty() && page.more.is_none() {
                app.note(ui, area, "Nothing here yet.", soft());
            }
            if page.kind == Kind::Artist && !page.tracks.is_empty() {
                Self::heading(ui, None, "Top songs");
            }
            app.songs(ui, s, &page.tracks, page.kind == Kind::Album);
            for (i, shelf) in page.shelves.iter().enumerate() {
                app.shelf(ui, s, shelf, i);
            }
            // The rest is asked for a screen before its place comes up.
            let end = ui.cursor().top();
            if page.more.is_some() && end < area.bottom() + area.height() {
                app.player.send(Cmd::More(browse.clone()));
            }
        });
    }

    /// The top of an album, a playlist or an artist.
    fn header(&mut self, ui: &mut Ui, s: &mut State, page: &Page) {
        let (width, high) = (ui.available_width(), ui.clip_rect().height());
        let middle = |ui: &Ui, y: f32, text: &str, rows, font, color| {
            let text = wrapped(ui, width - 48.0, rows, text, font, color);
            let size = text.size();
            ui.painter().galley(pos2(ui.max_rect().center().x - size.x / 2.0, y), text, color);
            y + size.y
        };
        let top = ui.cursor().top();
        if page.kind == Kind::Titled {
            // Beside the back button.
            let (_, rect) = ui.allocate_space(vec2(width, TOP - 8.0));
            return line(ui, rect.left_center() + vec2(54.0, 0.0), width - 54.0 - MARGIN, &page.title, bold(22.0), ink());
        }
        let mut hide = (false, soft());
        let mut y = if page.kind == Kind::Artist {
            let banner = Rect::from_min_size(pos2(ui.max_rect().left(), top), vec2(width, (width * 0.62).min(high * 0.62)));
            self.cover(ui, s, page.cover.as_deref(), BANNER_PX, true, banner, 0);
            let name = wrapped(ui, width - 2.0 * MARGIN, 2, &page.title, bold(32.0), ink());
            gradient(ui.painter(), banner.with_min_y(banner.center().y), Color32::TRANSPARENT, shade(0.65));
            ui.painter().galley(banner.left_bottom() + vec2(MARGIN, -12.0 - name.size().y), name, ink());
            line(ui, pos2(ui.max_rect().left() + MARGIN, banner.bottom() + 20.0), width - 2.0 * MARGIN - 90.0, &page.subtitle, regular(14.0), soft());
            hide = tap(ui, Rect::from_min_max(pos2(banner.right() - 120.0, banner.bottom()), banner.right_bottom() + vec2(0.0, 40.0)), "hide", "Hide artist", soft());
            ui.painter().text(pos2(banner.right() - MARGIN, banner.bottom() + 20.0), Align2::RIGHT_CENTER, "Hide artist", semibold(14.0), hide.1);
            banner.bottom() + 32.0
        } else {
            let side = (width * 0.56).min(260.0).min(high * 0.56);
            let cover = Rect::from_center_size(pos2(ui.max_rect().center().x, top + 12.0 + side / 2.0), Vec2::splat(side));
            shadow(ui, cover, 10);
            self.cover(ui, s, page.cover.as_deref(), crate::player::COVER_PX, false, cover, 10);
            let y = middle(ui, cover.bottom() + 20.0, &page.title, 3, bold(24.0), ink());
            middle(ui, y + 4.0, &page.subtitle, 2, regular(14.0), soft())
        };
        if !page.tracks.is_empty() {
            let half = (width - 2.0 * MARGIN - 12.0) / 2.0;
            let left = pos2(ui.max_rect().left() + MARGIN, y + 38.0);
            if pill(ui, left, half, Some(""), "Play", ink(), BACKGROUND).0 {
                self.player.send(Cmd::Play(page.tracks.clone(), 0));
            }
            if pill(ui, left + vec2(half + 12.0, 0.0), half, Some(SHUFFLE), "Shuffle", glass(0.12), ink()).0 {
                self.player.send(Cmd::PlayShuffled(page.tracks.clone()));
            }
            y += 70.0;
        }
        ui.allocate_space(vec2(width, y - top));
        // The page's own ID is the artist's.
        if hide.0
            && let Some(browse) = self.opened[self.tab as usize].pop()
        {
            self.settings.hidden_artists.push((browse.id, page.title.clone()));
            self.apply();
        }
    }

    fn home(&mut self, ui: &mut Ui, s: &mut State, area: Rect) {
        let mut list = area;
        // Sideways, there's only room for what matters; Settings is at the side.
        if !wide(ui.ctx().viewport_rect()) {
            let logo = area.left_top() + vec2(MARGIN + 14.0, TOP / 2.0);
            ui.painter().circle_filled(logo, 14.0, RED);
            ui.painter().circle_stroke(logo, 8.5, egui::Stroke::new(1.5, Color32::WHITE));
            play_glyph(ui, logo, 4.2, Color32::WHITE, false);
            ui.painter().text(logo + vec2(23.0, 0.0), Align2::LEFT_CENTER, "Music", bold(22.0), ink());
            self.gear(ui, area.right_top() + vec2(-MARGIN - 12.0, TOP / 2.0), ink());
            list.min.y += TOP;
        }
        // A sign-in that failed.
        if let Some(e) = s.error.clone().filter(|_| s.current().is_none()) {
            line(ui, pos2(list.left() + MARGIN, list.top() + 10.0), list.width() - 2.0 * MARGIN, &e, regular(13.0), ERROR);
            list.min.y += 24.0;
        }
        let home = self.home.clone();
        self.page(ui, s, &home, list);
    }

    /// The account's playlists, songs, albums and artists.
    fn library(&mut self, ui: &mut Ui, s: &mut State, area: Rect) {
        let mut list = area;
        if !wide(ui.ctx().viewport_rect()) {
            ui.painter().text(area.left_top() + vec2(MARGIN, TOP / 2.0), Align2::LEFT_CENTER, "Library", bold(22.0), ink());
            self.gear(ui, area.right_top() + vec2(-MARGIN - 12.0, TOP / 2.0), ink());
            list.min.y += TOP;
        }
        if !s.signed_in {
            let at = list.center_top() + vec2(0.0, 90.0);
            ui.painter().text(at, Align2::CENTER_CENTER, LIBRARY_ICON, icon(44.0), soft());
            let under = self.note(ui, list.with_min_y(at.y - 60.0), "Sign in to see your playlists, songs, albums and artists here.", soft());
            let label = if s.signing_in { "Signing in…" } else { "Sign in" };
            if pill(ui, pos2(area.center().x - 70.0, under.bottom() + 40.0), 140.0, None, label, ink(), BACKGROUND).0 && !s.signing_in {
                self.player.send(Cmd::SignIn);
            }
            if let Some(e) = s.error.as_ref().filter(|_| s.current().is_none()) {
                self.note(ui, list.with_min_y(under.bottom()), e, ERROR);
            }
            return;
        }
        let chips: Vec<Chip> = LIBRARY.iter().enumerate().map(|(i, (title, id))| Chip { title: (*title).into(), selected: i == self.library, page: Browse::new(*id) }).collect();
        let mut row = ui.new_child(UiBuilder::new().max_rect(list).id_salt("library"));
        if let Some(page) = self.chips(&mut row, &chips) {
            self.library = LIBRARY.iter().position(|(_, id)| *id == page.id).unwrap_or(0);
        }
        self.page(ui, s, &Browse::new(LIBRARY[self.library].1), list.with_min_y(list.top() + 50.0));
    }

    /// Opens Settings.
    fn gear(&mut self, ui: &Ui, at: Pos2, color: Color32) {
        let opened = &mut self.opened[self.tab as usize];
        if button(ui, at, GEAR, 22.0, color, "Settings") && opened.last().is_none_or(|p| p.id != options::SETTINGS) {
            opened.push(Browse::new(options::SETTINGS));
            self.wanted.clear();
        }
    }

    fn search(&mut self, ui: &mut Ui, s: &mut State, area: Rect) {
        let field = Rect::from_min_size(area.min + vec2(MARGIN, 6.0), vec2(area.width() - 2.0 * MARGIN, FIELD));
        ui.painter().rect_filled(field, 21, glass(0.1));
        ui.painter().text(field.left_center() + vec2(24.0, 0.0), Align2::CENTER_CENTER, SEARCH, icon(18.0), soft());
        let inner = Rect::from_min_max(field.min + vec2(44.0, 0.0), field.max - vec2(TOUCH, 0.0));
        let edit = egui::TextEdit::singleline(&mut self.query)
            .id(Id::unique(FIELD_ID))
            .frame(egui::Frame::NONE)
            .font(regular(17.0))
            .text_color(ink())
            .hint_text(egui::RichText::new("Search songs, albums, artists").color(soft()))
            .align(Align2::LEFT_CENTER);
        let edit = ui.put(inner, edit);
        let found = s.results.clone();
        if self.query.is_empty() && found.songs.is_empty() && !s.searching && std::env::var_os("YTM_TEST_QUERY").is_some() {
            edit.request_focus();
        }
        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.query.trim().is_empty() {
            self.all_songs = false;
            self.player.send(Cmd::Search(self.query.trim().to_owned()));
        }
        if !self.query.is_empty() && button(ui, field.right_center() - vec2(24.0, 0.0), CLOSE, 18.0, soft(), "Clear") {
            self.query.clear();
            // Back to what there is to explore.
            s.results = Default::default();
            edit.request_focus();
        }

        let list = area.with_min_y(field.bottom() + 6.0);
        if s.searching {
            return self.spinner(ui, list.center_top() + vec2(0.0, 80.0));
        }
        if found.songs.is_empty() && found.shelves.is_empty() {
            match s.error.as_deref().filter(|_| !self.query.is_empty() && s.current().is_none()) {
                Some(e) => _ = self.note(ui, list, e, ERROR),
                None => self.page(ui, s, &Browse::new(EXPLORE), list),
            }
            return;
        }
        self.scroll(ui, list, ("results", Arc::as_ptr(&found) as usize), |app, ui| {
            if let Some(top) = &found.top {
                app.top_result(ui, s, top);
            }
            if !found.songs.is_empty() {
                let head = Self::heading(ui, None, "Songs");
                let some = &found.songs[..SONGS.min(found.songs.len())];
                if some.len() < found.songs.len() {
                    let label = if app.all_songs { "Show less" } else { "Show all" };
                    let rect = Rect::from_min_max(pos2(head.right() - 100.0, head.bottom() - TOUCH), head.right_bottom());
                    let (clicked, color) = tap(ui, rect, "all", label, soft());
                    ui.painter().text(pos2(head.right() - MARGIN, head.bottom() - 23.0), Align2::RIGHT_CENTER, label, semibold(14.0), color);
                    app.all_songs ^= clicked;
                }
                // Every song found plays on, shown or not.
                let shown = if app.all_songs { &found.songs[..] } else { some };
                for (i, t) in shown.iter().enumerate() {
                    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
                    if app.song(ui, s, t, rect, ui.scope_id().with(("found", i)), None, true) {
                        app.player.send(Cmd::Play(found.songs.clone(), i));
                    }
                }
            }
            for (i, shelf) in found.shelves.iter().enumerate() {
                app.shelf(ui, s, shelf, i);
            }
        });
    }

    fn top_result(&mut self, ui: &mut Ui, s: &mut State, c: &Card) {
        Self::heading(ui, None, "Top result");
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 104.0));
        let rect = rect.shrink2(vec2(MARGIN, 0.0));
        let (clicked, fill) = tap(ui, rect, "top", &c.title, glass(0.1));
        ui.painter().rect_filled(rect, 12, fill);
        let picture = Rect::from_min_size(rect.min + Vec2::splat(14.0), Vec2::splat(76.0));
        self.cover(ui, s, c.cover.as_deref(), CARD_PX, false, picture, if c.round { 38 } else { 6 });
        let x = picture.right() + 14.0;
        let plays = matches!(c.target, Target::Song(_));
        let right = rect.right() - if plays { 66.0 } else { 14.0 };
        line(ui, pos2(x, rect.center().y - 12.0), right - x, &c.title, bold(20.0), ink());
        line(ui, pos2(x, rect.center().y + 14.0), right - x, &c.subtitle, regular(13.0), soft());
        if plays {
            let at = pos2(rect.right() - 36.0, rect.center().y);
            ui.painter().circle_filled(at, 21.0, Color32::WHITE);
            play_glyph(ui, at, 7.5, BACKGROUND, false);
        }
        if clicked {
            self.go(&c.target);
        }
    }

    // ---------------------------------------------------------------- player

    fn bar(&mut self, ui: &mut Ui, s: &mut State, track: &Track, rect: Rect) {
        let bar = ui.interact(rect, ui.scope_id().with("bar"), Sense::click_and_drag());
        bar.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), "Now playing"));
        let up = bar.dragged() && bar.total_drag_delta().is_some_and(|d| d.y < -30.0 && -d.y > d.x.abs());
        if bar.clicked() || up {
            self.open = true;
        }
        let cover = Rect::from_center_size(pos2(rect.left() + MARGIN + 22.0, rect.center().y), Vec2::splat(44.0));
        self.cover(ui, s, track.cover.as_deref(), THUMB_PX, false, cover, self.look.thumb);
        let wide = wide(ui.ctx().viewport_rect());
        let end = if wide { rect.center().x - 82.0 } else { rect.right() - 12.0 - TOUCH * 2.0 };
        let (x, width) = (cover.right() + 12.0, end - cover.right() - 20.0);
        line(ui, pos2(x, rect.center().y - 9.0), width, &track.title, semibold(15.0), ink());
        let (under, color) = under_title(s, track);
        line(ui, pos2(x, rect.center().y + 10.0), width, under, regular(13.0), color);
        let play = if wide { rect.center() } else { pos2(end + TOUCH / 2.0, rect.center().y) };
        let apart = if wide { 60.0 } else { TOUCH };
        self.play_button(ui, s, play, 19.0);
        if button(ui, play + vec2(apart, 0.0), FORWARD, 21.0, ink(), "Next song") {
            self.player.send(Cmd::Next);
        }
        if wide {
            if button(ui, play - vec2(apart, 0.0), BACK, 21.0, ink(), "Previous song") {
                self.player.send(Cmd::Previous);
            }
            let at = pos2(rect.right() - 12.0 - TOUCH / 2.0, rect.center().y);
            if self.aside {
                ui.painter().circle_filled(at + vec2(0.0, 18.0), 2.5, self.accent);
            }
            self.aside ^= button(ui, at, QUEUE, 21.0, if self.aside { self.accent } else { ink() }, "Up next");
        }
        let part = (s.position / s.length.max(1.0)).clamp(0.0, 1.0) as f32;
        let groove = rect.with_max_y(rect.top() + 2.0);
        ui.painter().rect_filled(groove, 0, glass(0.12));
        ui.painter().rect_filled(groove.with_max_x(groove.left() + groove.width() * part), 0, self.accent);
    }

    /// Play or pause, in a white circle `r` across from its middle.
    fn play_button(&mut self, ui: &Ui, s: &State, at: Pos2, r: f32) {
        let label = if s.playing { "Pause" } else { "Play" };
        let (clicked, fill) = tap(ui, Rect::from_center_size(at, Vec2::splat(TOUCH.max(2.0 * r))), "transport", label, Color32::WHITE);
        ui.painter().circle_filled(at, r, fill);
        if s.loading {
            egui::Spinner::new().color(BACKGROUND).paint_at(ui, Rect::from_center_size(at, Vec2::splat(r)));
        } else {
            play_glyph(ui, at, r * 0.36, BACKGROUND, s.playing);
        }
        if clicked && !s.loading {
            self.player.send(Cmd::Toggle);
        }
    }

    fn in_settings(&self) -> bool {
        self.opened[self.tab as usize].last().is_some_and(|p| p.id.starts_with(options::SETTINGS))
    }

    /// Down the left side of a phone held sideways: the tabs, the account's playlists and Settings.
    fn rail(&mut self, ui: &mut Ui, s: &mut State, rect: Rect) {
        self.tabs(ui, rect, true, s.signed_in);
        let color = if self.in_settings() { self.accent } else { ink() };
        self.gear(ui, pos2(rect.center().x, rect.bottom() - TOUCH / 2.0), color);
        if !s.signed_in {
            return;
        }
        let list = Rect::from_x_y_ranges(rect.x_range(), rect.top() + 3.0 * TOUCH + 9.0..=rect.bottom() - TOUCH);
        ui.painter().hline(rect.shrink2(vec2(14.0, 0.0)).x_range(), list.top() - 5.0, egui::Stroke::new(1.0, glass(0.15)));
        let browse = Browse::new(LIBRARY[0].1);
        let page = match s.pages.get(&browse) {
            None => {
                s.pages.insert(browse.clone(), None);
                return self.player.send(Cmd::Open(browse));
            }
            // What went wrong is said in Library.
            Some(None | Some(Err(_))) => return,
            Some(Some(Ok(page))) => page.clone(),
        };
        self.scroll(ui, list, "rail", |app, ui| {
            let cards = page.shelves.iter().filter_map(|shelf| if let Items::Grid(cards) = &shelf.items { Some(cards) } else { None });
            for (i, c) in cards.flatten().enumerate() {
                let (_, row) = ui.allocate_space(vec2(ui.available_width(), TOUCH));
                let (clicked, _) = tap(ui, row, ("rail", i), &c.title, ink());
                let picture = Rect::from_center_size(row.center(), Vec2::splat(36.0));
                app.cover(ui, s, c.cover.as_deref(), THUMB_PX, false, picture, app.look.thumb);
                if c.cover.is_none() || app.settings.on(HIDE_COVERS) {
                    let first = c.title.chars().next().unwrap_or_default();
                    ui.painter().text(picture.center(), Align2::CENTER_CENTER, first, semibold(16.0), ink());
                }
                let opened = &mut app.opened[app.tab as usize];
                if matches!((&c.target, opened.last()), (Target::Page(page), Some(last)) if page == last) {
                    ui.painter().rect_stroke(picture, app.look.thumb, egui::Stroke::new(2.0, app.accent), egui::StrokeKind::Outside);
                } else if clicked {
                    // From one to the next, there's nothing to go back through.
                    opened.clear();
                    app.go(&c.target);
                }
            }
            if page.more.is_some() && ui.cursor().top() < list.bottom() + list.height() {
                app.player.send(Cmd::More(browse.clone()));
            }
        });
    }

    /// The tabs in a row; or, down the side, one under the other and without their names.
    fn tabs(&mut self, ui: &Ui, rect: Rect, down: bool, signed_in: bool) {
        let width = rect.width() / 3.0;
        // Settings has its own place at the side.
        let settings = down && self.in_settings();
        for (i, (tab, glyph, label)) in [(Tab::Home, HOUSE, "Home"), (Tab::Search, SEARCH, "Search"), (Tab::Library, LIBRARY_ICON, "Library")].into_iter().enumerate() {
            let on = self.tab == tab && !settings;
            let part = if down {
                Rect::from_min_size(rect.min + vec2(0.0, TOUCH * i as f32), vec2(rect.width(), TOUCH))
            } else {
                Rect::from_min_size(rect.min + vec2(width * i as f32, 0.0), vec2(width, rect.height()))
            };
            let (clicked, color) = tap(ui, part, "tab", label, if on && down { self.accent } else if on || down { ink() } else { soft() });
            if down {
                ui.painter().text(part.center(), Align2::CENTER_CENTER, glyph, icon(22.0), color);
                if on {
                    ui.painter().circle_filled(part.center() + vec2(0.0, 18.0), 2.5, self.accent);
                }
            } else {
                if on {
                    ui.painter().rect_filled(Rect::from_center_size(part.center_top() + vec2(0.0, 18.0), vec2(56.0, 28.0)), 14, glass(0.12));
                }
                ui.painter().text(part.center_top() + vec2(0.0, 18.0), Align2::CENTER_CENTER, glyph, icon(19.0), color);
                ui.painter().text(part.center_top() + vec2(0.0, 41.0), Align2::CENTER_CENTER, label, semibold(11.0), color);
            }
            if clicked {
                // Tapped again, a tab goes back to its start. From there Home and Library load
                // anew, and Search is typed in.
                if self.tab == tab && std::mem::take(&mut self.opened[i]).is_empty() {
                    match tab {
                        Tab::Home => {
                            self.home = Browse::new(HOME);
                            self.player.send(Cmd::Open(self.home.clone()));
                        }
                        Tab::Search => ui.memory_mut(|m| m.request_focus(Id::unique(FIELD_ID))),
                        Tab::Library if signed_in => self.player.send(Cmd::Open(Browse::new(LIBRARY[self.library].1))),
                        Tab::Library => {}
                    }
                }
                self.tab = tab;
            }
        }
    }

    fn now_playing(&mut self, ui: &mut Ui, s: &mut State, track: &Track, screen: Rect, area: Rect) {
        // Takes the touches meant for what's under it; pulled down, it closes.
        let sheet = ui.interact(screen, ui.scope_id().with("sheet"), Sense::click_and_drag());
        if sheet.dragged() && sheet.total_drag_delta().is_some_and(|d| d.y > 90.0 && d.y > 2.0 * d.x.abs()) {
            self.open = false;
        }
        let wide = wide(screen);
        let full = wide && self.view == if s.picture { View::Cover } else { View::Lyrics };
        if full && !std::mem::replace(&mut self.full, full) {
            self.touched = ui.input(|i| i.time);
        }
        self.full = full;
        if full && s.picture {
            return self.full_screen(ui, s, track, screen, area, sheet.clicked());
        } else if full {
            return self.sing_along(ui, s, track, area, sheet.clicked());
        }
        self.corners(ui, area);
        // Held sideways, the controls share the width with the cover, or with the list open.
        let (column, right) = if !wide {
            (area.shrink2(vec2(24.0, 0.0)), area)
        } else if self.view == View::Cover {
            let side = (area.height() - TOP - 16.0).min(area.width() * 0.42);
            let right = area.with_min_x(area.left() + 24.0 + side + 32.0);
            (right.with_max_x(area.right() - 24.0), right)
        } else {
            let left = area.with_min_x(area.left() + 24.0).with_max_x(area.left() + area.width() * 0.44);
            (left, area.with_min_x(left.right() + 16.0))
        };
        let head = pos2(right.center().x, area.top() + 28.0);
        // A music video's song has its own words.
        let heard = s.sounding().unwrap_or(track).clone();
        let sources = if let Some(Some(Ok(l))) = s.lyrics.get(&heard.id) { l.clone() } else { Arc::default() };
        let title = match self.view {
            View::Cover => "Now playing",
            View::Queue => "Up next",
            View::Lyrics => "Lyrics",
        };
        if self.view == View::Lyrics && !sources.is_empty() && !s.picture {
            self.sources(ui, head, &heard.id, &sources);
        } else if self.view == View::Cover && s.both() {
            self.sides(ui, s, head);
        } else {
            ui.painter().text(head, Align2::CENTER_CENTER, title, semibold(14.0), soft());
        }
        // Upright, the controls keep their room; the cover takes what's left.
        let cover = if wide {
            let side = if self.view == View::Cover { column.left() - 32.0 - area.left() - 24.0 } else { 56.0 };
            Rect::from_min_size(area.min + vec2(24.0, TOP), Vec2::splat(side))
        } else {
            let side = column.width().min(area.height() - TOP - CONTROLS).max(80.0);
            Rect::from_center_size(pos2(area.center().x, area.top() + TOP + side / 2.0 + 8.0), Vec2::splat(side))
        };
        let (top, list) = if wide {
            (area.top() + 28.0, right.with_min_y(area.top() + TOP))
        } else {
            let top = if self.view == View::Cover { cover.bottom() } else { area.bottom() - CONTROLS_LOW } - area.top();
            let top = area.top() + ui.ctx().animate_value_with_time(Id::unique("controls"), top, self.settings.motion(0.2));
            (top, Rect::from_x_y_ranges(area.x_range(), area.top() + TOP..=top + 12.0))
        };
        self.settled = std::mem::replace(&mut self.list, list) == list;
        match self.view {
            View::Queue => self.queue(ui, s, list, "now playing"),
            View::Lyrics if s.picture => _ = self.note(ui, list, "Music videos play without lyrics. Pick Song to read along.", soft()),
            View::Lyrics => self.lyrics(ui, s, &heard, list),
            // As wide as the screen: a video is wider than it's high.
            View::Cover if s.picture => self.picture(ui, s, track, cover.with_min_x(area.left()).with_max_x(area.right()), cover),
            View::Cover => self.front(ui, s, track, cover),
        }
        let beside = wide && self.view != View::Cover;
        if beside {
            self.cover(ui, s, track.cover.as_deref(), THUMB_PX, false, cover, self.look.thumb);
        }
        self.controls(ui, s, track, column, top + 40.0, if beside { cover.width() + 12.0 } else { 0.0 });
        if self.menu {
            self.song_menu(ui, track, screen, area.right_top() + vec2(-MARGIN, 50.0));
        }
    }

    /// Now Playing's way out, and its menu.
    fn corners(&mut self, ui: &Ui, area: Rect) {
        if button(ui, area.left_top() + vec2(MARGIN + 12.0, 28.0), DOWN, 26.0, ink(), "Close") {
            self.open = false;
        }
        if button(ui, area.right_top() + vec2(-MARGIN - 12.0, 28.0), MORE, 22.0, ink(), "More") {
            self.menu = true;
        }
    }

    /// The switch between a song and its music video, around `at`.
    fn sides(&self, ui: &Ui, s: &State, at: Pos2) {
        // The one picked shows as picked while it's looked up.
        let video = s.side.filter(|_| s.loading || s.turning).or(if s.picture { Some(true) } else { s.sounding().filter(|t| !t.video).map(|_| false) });
        if let Some(i) = segments(ui, Rect::from_center_size(at, vec2(168.0, 38.0)), "side", &["Song", "Video"], video.map(usize::from)) {
            self.player.send(Cmd::Side(i == 1));
        }
    }

    /// The music video's picture, as large as fits in `rect`; until it's here, its cover in `cover`.
    fn picture(&mut self, ui: &Ui, s: &mut State, track: &Track, rect: Rect, cover: Rect) {
        let Some((id, size)) = self.film.picture() else {
            let url = s.sounding().unwrap_or(track).cover.clone();
            return self.cover(ui, s, url.as_deref(), crate::player::COVER_PX, true, cover, 10);
        };
        let fit = (rect.width() / size.x).min(rect.height() / size.y);
        ui.painter().image(id, Rect::from_center_size(rect.center(), size * fit), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
    }

    /// A music video over the whole screen of a phone held sideways. A tap brings its
    /// controls up, or puts them away.
    fn full_screen(&mut self, ui: &mut Ui, s: &mut State, track: &Track, screen: Rect, area: Rect, tapped: bool) {
        ui.painter().rect_filled(screen, 0, Color32::BLACK);
        self.picture(ui, s, track, screen, Rect::from_center_size(screen.center(), Vec2::splat(screen.height() * 0.6)));
        let Some(mut ui) = self.over(ui, s, screen, tapped) else { return };
        let ui = &mut ui;
        ui.painter().rect_filled(screen, 0, shade(0.5));
        self.corners(ui, area);
        if s.both() {
            self.sides(ui, s, area.center_top() + vec2(0.0, 28.0));
        }
        if button(ui, area.right_top() + vec2(-MARGIN - 64.0, 28.0), QUEUE, 21.0, ink(), "Up next") {
            self.view = View::Queue;
        }
        self.transport(ui, s, screen.center(), 110.0);
        let bar = area.shrink2(vec2(24.0, 0.0));
        let y = area.bottom() - 32.0;
        let (under, color) = under_title(s, track);
        line(ui, pos2(bar.left(), y - 58.0), bar.width(), &track.title, bold(20.0), ink());
        line(ui, pos2(bar.left(), y - 34.0), bar.width(), under, regular(14.0), color);
        self.progress(ui, s, Rect::from_center_size(pos2(bar.center().x, y), vec2(bar.width(), TOUCH)));
        if self.menu {
            self.song_menu(ui, track, screen, area.right_top() + vec2(-MARGIN, 50.0));
        }
    }

    /// The lyrics on a phone held sideways, with nothing but the cover and the song's name
    /// beside them. A tap anywhere but on a line brings the controls up over the cover.
    fn sing_along(&mut self, ui: &mut Ui, s: &mut State, track: &Track, area: Rect, tapped: bool) {
        self.menu = false;
        let side = (area.height() - 32.0 - 56.0).min(area.width() * 0.42);
        let cover = Rect::from_min_size(area.min + vec2(24.0, (area.height() - side - 56.0) / 2.0), Vec2::splat(side));
        let list = area.with_min_x(cover.right() + 24.0);
        self.settled = std::mem::replace(&mut self.list, list) == list;
        let heard = s.sounding().unwrap_or(track).clone();
        self.lyrics(ui, s, &heard, list);
        self.front(ui, s, track, cover);
        line(ui, cover.left_bottom() + vec2(0.0, 25.0), side, &track.title, bold(18.0), ink());
        let (under, color) = under_title(s, track);
        line(ui, cover.left_bottom() + vec2(0.0, 47.0), side, under, regular(14.0), color);

        let Some(mut ui) = self.over(ui, s, cover, tapped) else { return };
        let ui = &mut ui;
        ui.painter().rect_filled(cover, self.look.rounded(side), shade(0.6));
        if button(ui, cover.left_top() + vec2(28.0, 28.0), DOWN, 26.0, ink(), "Close") {
            self.open = false;
        }
        if button(ui, cover.right_top() + vec2(-76.0, 28.0), MIC, 21.0, self.accent, "Lyrics") {
            self.view = View::Cover;
        }
        if button(ui, cover.right_top() + vec2(-28.0, 28.0), QUEUE, 21.0, ink(), "Up next") {
            self.view = View::Queue;
        }
        self.transport(ui, s, cover.center(), side * 0.32);
        self.progress(ui, s, Rect::from_center_size(pos2(cover.center().x, cover.bottom() - 42.0), vec2(side - 40.0, TOUCH)));
    }

    /// Where controls that come and go are drawn in `rect`: up while the song waits and for a
    /// while after a touch, until a tap puts them away. None while they're away.
    fn over(&mut self, ui: &mut Ui, s: &State, rect: Rect, tapped: bool) -> Option<Ui> {
        let (now, held) = ui.input(|i| (i.time, i.pointer.primary_down()));
        let up = !s.playing || s.loading || self.menu || self.seeking.is_some() || now - self.touched < CONTROLS_STAY;
        if tapped {
            self.touched = if up { f64::MIN } else { now };
        } else if up && held {
            self.touched = now;
        }
        let shown = ui.ctx().animate_bool_with_time(Id::unique("controls over"), up, self.settings.motion(0.2));
        if shown == 0.0 {
            return None;
        }
        let mut ui = ui.new_child(UiBuilder::new().max_rect(rect).id_salt("controls over"));
        ui.multiply_opacity(shown);
        if !up {
            ui.disable();
        }
        Some(ui)
    }

    /// Previous, play or pause, and next, `apart` from each other.
    fn transport(&mut self, ui: &Ui, s: &State, at: Pos2, apart: f32) {
        self.play_button(ui, s, at, 35.0);
        if button(ui, at - vec2(apart, 0.0), BACK, 28.0, ink(), "Previous song") {
            self.player.send(Cmd::Previous);
        }
        if button(ui, at + vec2(apart, 0.0), FORWARD, 28.0, ink(), "Next song") {
            self.player.send(Cmd::Next);
        }
    }

    /// The song's name (its middle at `y`, `indent` in), its progress and the buttons, down
    /// `column` to the row at its bottom.
    fn controls(&mut self, ui: &mut Ui, s: &mut State, track: &Track, column: Rect, mut y: f32, indent: f32) {
        let (left, width, center) = (column.left(), column.width(), column.center().x);
        line(ui, pos2(left + indent, y), width - indent, &track.title, bold(if indent > 0.0 { 20.0 } else { 26.0 }), ink());
        y += 30.0;
        let artist = Rect::from_min_max(pos2(left + indent, y - 17.0), pos2(column.right(), y + 17.0));
        let (clicked, color) = if track.artist_id.is_some() { tap(ui, artist, "artist", &track.artists, soft()) } else { (false, soft()) };
        line(ui, artist.left_center(), artist.width(), &track.artists, regular(17.0), color);
        if let Some(id) = track.artist_id.as_ref().filter(|_| clicked) {
            self.go(&Target::Page(Browse::new(id)));
        }

        y += 44.0;
        self.progress(ui, s, Rect::from_center_size(pos2(center, y), vec2(width, TOUCH)));

        y += 76.0;
        self.transport(ui, s, pos2(center, y), 80.0);
        if button(ui, pos2(left + 12.0, y), SHUFFLE, 22.0, if s.unshuffled.is_some() { self.accent } else { soft() }, "Shuffle") {
            self.player.send(Cmd::Shuffle);
        }
        let repeat = if s.repeat == Repeat::One { REPEAT_ONE } else { REPEAT };
        if button(ui, pos2(left + width - 12.0, y), repeat, 22.0, if s.repeat == Repeat::Off { soft() } else { self.accent }, "Repeat") {
            self.player.send(Cmd::Repeat);
        }
        if let Some((e, color)) = s.note.as_ref().map(|n| (n, soft())).or(s.error.as_ref().map(|e| (e, ERROR))) {
            // As much as fits over the row.
            let rows = (((column.bottom() - 59.0 - y - 44.0) / 18.0) as usize).clamp(1, 4);
            let text = wrapped(ui, width, rows, e, regular(14.0), color);
            ui.painter().galley(pos2(left, y + 44.0), text, color);
        }
        self.actions(ui, s, Rect::from_center_size(pos2(center, column.bottom() - 34.0), vec2(width, 50.0)));
    }

    /// What else there is to do with the playing song, its right top at `at`.
    fn song_menu(&mut self, ui: &Ui, track: &Track, screen: Rect, at: Pos2) {
        // Tapped anywhere else, it closes.
        let (away, _) = tap(ui, screen, "away", "Close menu", ink());
        let mut rows = vec![("Hide this song".to_owned(), None)];
        rows.extend(track.artist_id.clone().map(|id| (format!("Hide {}", first_artist(&track.artists)), Some(id))));
        let width = 260.0;
        let rect = Rect::from_min_size(at - vec2(width, 0.0), vec2(width, 48.0 * rows.len() as f32 + 46.0));
        shadow(ui, rect, 14);
        ui.painter().rect_filled(rect, 14, Color32::from_rgb(0x2a, 0x26, 0x2e));
        for (i, (label, artist)) in rows.into_iter().enumerate() {
            let row = Rect::from_min_size(rect.min + vec2(0.0, 48.0 * i as f32), vec2(width, 48.0));
            let (clicked, color) = tap(ui, row, "menu", &label, ink());
            line(ui, row.left_center() + vec2(MARGIN, 0.0), width - 2.0 * MARGIN, &label, semibold(15.0), color);
            if clicked {
                match artist {
                    Some(id) => self.settings.hidden_artists.push((id, first_artist(&track.artists).to_owned())),
                    None => self.settings.hidden_songs.push((track.id.clone(), format!("{}, {}", track.title, track.artists))),
                }
                self.apply();
            }
            self.menu &= !clicked;
        }
        let note = wrapped(ui, width - 2.0 * MARGIN, 2, "Settings, Content & ratings, shows them again.", regular(12.5), soft());
        ui.painter().galley(pos2(rect.left() + MARGIN, rect.bottom() - 42.0), note, soft());
        self.menu &= !away;
    }

    /// The row at the bottom, where a thumb reaches: rate, radio, lyrics, up next. Its ends
    /// are under Shuffle and Repeat.
    fn actions(&mut self, ui: &Ui, s: &State, row: Rect) {
        let rates = [(THUMB_UP, Rating::Like, "Like"), (THUMB_DOWN, Rating::Dislike, "Dislike")];
        let rates = &rates[..1 + usize::from(self.settings.on(DISLIKE))];
        let step = (row.width() - 24.0) / (rates.len() + 2) as f32;
        let at = |i: usize| row.left_center() + vec2(12.0 + step * i as f32, 0.0);
        for (i, (glyph, rating, label)) in rates.iter().enumerate() {
            let color = if s.rating() == *rating { self.accent } else { ink() };
            if button(ui, at(i), glyph, 22.0, color, label) {
                self.player.send(Cmd::Rate(*rating));
            }
        }
        for (i, (view, glyph, label)) in [(None, RADIO, "Radio"), (Some(View::Lyrics), MIC, "Lyrics"), (Some(View::Queue), QUEUE, "Up next")].into_iter().enumerate() {
            let at = at(rates.len() + i);
            let on = view == Some(self.view);
            if on {
                ui.painter().circle_filled(at + vec2(0.0, 19.0), 2.5, self.accent);
            }
            if button(ui, at, glyph, 22.0, if on { self.accent } else { ink() }, label) {
                self.view = match view {
                    Some(_) if on => View::Cover,
                    Some(view) => view,
                    None => {
                        self.player.send(Cmd::Radio);
                        View::Queue
                    }
                };
            }
        }
    }

    fn progress(&mut self, ui: &Ui, s: &mut State, bar: Rect) {
        let drag = ui.interact(bar, ui.scope_id().with("seek"), Sense::click_and_drag());
        drag.widget_info(|| egui::WidgetInfo::slider(true, s.position, "Position in the song"));
        if let Some(p) = drag.interact_pointer_pos().filter(|_| s.length > 0.0) {
            self.seeking = Some(((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0));
        }
        let part = self.seeking.map_or(s.position / s.length.max(1.0), f64::from).clamp(0.0, 1.0);
        if (drag.drag_stopped() || drag.clicked())
            && let Some(to) = self.seeking.take()
        {
            // Shown there at once, before the player says so.
            s.position = f64::from(to) * s.length;
            self.player.send(Cmd::Seek(s.position));
        }
        let held = drag.is_pointer_button_down_on();
        let groove = Rect::from_center_size(bar.center(), vec2(bar.width(), if held { 6.0 } else { 4.0 }));
        let x = groove.left() + groove.width() * part as f32;
        ui.painter().rect_filled(groove, 3, glass(0.2));
        ui.painter().rect_filled(groove.with_max_x(x), 3, Color32::WHITE);
        ui.painter().circle_filled(pos2(x, groove.center().y), if held { 9.0 } else { 6.0 }, Color32::WHITE);
        let y = bar.center().y + 20.0;
        ui.painter().text(pos2(bar.left(), y), Align2::LEFT_CENTER, clock(part * s.length), regular(13.0), soft());
        let end = if self.settings.on(TIME_LEFT) { format!("-{}", clock((1.0 - part) * s.length)) } else { clock(s.length) };
        ui.painter().text(pos2(bar.right(), y), Align2::RIGHT_CENTER, end, regular(13.0), soft());
    }

    /// Which of a song's lyrics show: the ones picked, else the first.
    fn source(&self, id: &str, sources: &[Lyrics]) -> usize {
        self.picked.get(id).and_then(|p| sources.iter().position(|l| l.provider == *p)).unwrap_or(0)
    }

    /// Whose lyrics show, around `at`; a tap goes on to the next source that has them.
    fn sources(&mut self, ui: &Ui, at: Pos2, id: &str, sources: &[Lyrics]) {
        let i = self.source(id, sources);
        let timed = match sources[i].sync {
            Sync::Word => "by word",
            Sync::Line => "by line",
            Sync::None => "not timed",
        };
        let mut label = format!("{}, {timed}", sources[i].provider.name());
        if sources.len() == 1 {
            ui.painter().text(at, Align2::CENTER_CENTER, label, semibold(14.0), soft());
            return;
        }
        label += &format!("  {}/{}", i + 1, sources.len());
        let text = ui.painter().layout_no_wrap(label.clone(), semibold(14.0), Color32::PLACEHOLDER);
        let rect = Rect::from_center_size(at, text.size() + vec2(28.0, 14.0));
        let (clicked, color) = tap(ui, rect.with_min_y(at.y - TOUCH / 2.0).with_max_y(at.y + TOUCH / 2.0), "source", &label, ink());
        ui.painter().rect_filled(rect, rect.height() / 2.0, glass(0.09));
        ui.painter().galley(at - text.size() / 2.0, text, color);
        if clicked {
            self.picked.insert(id.to_owned(), sources[(i + 1) % sources.len()].provider);
        }
    }

    /// The playing song's words as they're sung; a tapped line is played from.
    fn lyrics(&mut self, ui: &mut Ui, s: &mut State, track: &Track, area: Rect) {
        let look_up = Cmd::Lyrics(track.clone(), s.length);
        let sources = match s.lyrics.get(&track.id) {
            // Its length tells it from other versions.
            None if s.length == 0.0 && s.loading => return self.spinner(ui, area.center()),
            None if s.length == 0.0 => {
                self.note(ui, area, "The lyrics come once the song plays.", soft());
                return;
            }
            None => {
                s.lyrics.insert(track.id.clone(), None);
                return self.player.send(look_up);
            }
            Some(None) => return self.spinner(ui, area.center()),
            Some(Some(Err(e))) => {
                let under = self.note(ui, area, e, ERROR);
                if pill(ui, pos2(area.center().x - 60.0, under.bottom() + 40.0), 120.0, None, "Try again", glass(0.12), ink()).0 {
                    self.player.send(look_up);
                }
                return;
            }
            Some(Some(Ok(sources))) => sources.clone(),
        };
        let Some(lyrics) = sources.get(self.source(&track.id, &sources)) else {
            self.note(ui, area, "No lyrics for this song.", soft());
            return;
        };
        // Some languages are read as they are.
        let as_is = |list: &[String]| lyrics.language.as_ref().is_some_and(|l| list.contains(&l.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase()));
        let target = self.settings.get(TRANSLATION).checked_sub(1).map(|i| settings::LANGUAGES[i]).filter(|_| !as_is(&self.settings.no_translation));
        let latin = if as_is(&self.settings.no_latin) { 0 } else { self.settings.get(LATIN) };
        let extras = self.extras(s, track, lyrics, target, latin > 0);
        let under = Under::new(lyrics, extras.as_deref(), target, latin > 0);
        if lyrics.sync == Sync::None || self.settings.get(HIGHLIGHT) == 2 {
            self.plain(ui, track, lyrics, &under, latin == 2, area);
        } else {
            self.sung(ui, s, track, lyrics, under, latin == 2, area);
        }
    }

    /// The translation of a song's lyrics, asked for the first time it's wanted.
    fn extras(&self, s: &mut State, track: &Track, lyrics: &Lyrics, target: Option<&'static str>, latin: bool) -> Option<Arc<Extras>> {
        if target.is_none() && !latin {
            return None;
        }
        let name = format!("{} {:?} {target:?} {latin}", track.id, lyrics.provider);
        if let Some(extras) = s.extras.get(&name) {
            return extras.clone();
        }
        s.extras.insert(name.clone(), None);
        let lines = lyrics.lines.iter().map(|l| l.text.clone()).collect();
        self.player.send(Cmd::Extras(name, lines, lyrics.language.clone(), target, latin));
        None
    }

    fn sung(&mut self, ui: &mut Ui, s: &mut State, track: &Track, lyrics: &Lyrics, under: Under, instead: bool, area: Rect) {
        use std::hash::{Hash, Hasher};
        let now = ui.input(|i| i.time);
        let speed = f64::from(settings::SPEEDS[self.settings.get(SPEED)]);
        // The player gives the position a few times a second; in between it runs on.
        let position = s.position + if s.playing { (now - self.heard.1).min(0.5) * speed } else { 0.0 };
        let delay = self.settings.delay();
        let t = self.clock.tick(position, s.playing.then_some(speed), now) - delay;
        let style = self.look.style(self.settings.get(HIGHLIGHT) == 0, self.settings.on(WAVE), self.settings.on(GLOW));
        let mut h = std::hash::DefaultHasher::new();
        (&track.id, lyrics.provider, self.settings.get(FONT), self.settings.get(LYRICS_FONT), instead, std::ptr::from_ref(style) as usize).hash(&mut h);
        (under.latin.iter().map(|l| l.map(|l| l.text())).collect::<Vec<_>>(), &under.translated).hash(&mut h);
        let own = karaoke::Own {
            size: Some([23.0, 28.0, 34.0][self.settings.get(SIZE)]),
            weight: Some([style::Weight::Regular, style::Weight::Semibold, style::Weight::Bold][self.settings.get(WEIGHT)]),
            deco_scale: self.extra_size(),
            ..Default::default()
        };
        let frame = karaoke::Frame {
            lyrics,
            key: h.finish(),
            roman: under.latin,
            trans: under.translated,
            roman_only: instead,
            t,
            playing: s.playing,
            now,
            rect: area.shrink2(vec2(MARGIN, 0.0)),
            style,
            accent: self.accent,
            centered: false,
            own,
            fullscreen: false,
            quick_scroll: false,
            soft: false,
        };
        let out = self.karaoke.show(ui, frame);
        if let Some(start) = out.seek {
            let to = (start + delay).max(0.0);
            // Shown there at once, before the player says so.
            s.position = to;
            self.heard = (to, now);
            self.karaoke.resume();
            self.player.send(Cmd::Seek(to));
        }
        if out.animating {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        }
        // Scrolled away, they follow again by themselves after a while, or at once.
        if out.user_scrolling && pill(ui, pos2(area.center().x - 80.0, area.bottom() - 28.0), 160.0, None, "Follow the song", ink(), BACKGROUND).0 {
            self.karaoke.resume();
        }
    }

    /// Of the translation and the Latin letters, over their usual size.
    fn extra_size(&self) -> f32 {
        [0.85, 1.0, 1.2][self.settings.get(EXTRA_SIZE)]
    }

    /// Lyrics as text to scroll.
    fn plain(&mut self, ui: &mut Ui, track: &Track, lyrics: &Lyrics, under: &Under, instead: bool, area: Rect) {
        let size = [21.0, 26.0, 32.0][self.settings.get(SIZE)];
        let font = ["lyrics regular", "lyrics semibold", "lyrics bold"][self.settings.get(WEIGHT)];
        self.scroll(ui, area, ("lyrics", &track.id), |app, ui| {
            ui.add_space(8.0);
            for (i, l) in lyrics.lines.iter().enumerate().filter(|(_, l)| !l.instrumental) {
                let latin = under.latin[i].map(|l| l.text());
                let (text, latin) = if instead { (latin.unwrap_or(&l.text), None) } else { (l.text.as_str(), latin) };
                let small = |t| (t, regular(size * 0.62 * app.extra_size()), soft());
                for (text, font, color) in [Some((text, named(size, font), ink().gamma_multiply(0.92))), latin.map(small), under.translated[i].map(small)].into_iter().flatten() {
                    let mut job = crate::bidi::job(text, font, color);
                    job.wrap.max_width = ui.available_width() - 48.0;
                    let text = ui.painter().layout_job(job);
                    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), text.size().y + 3.0));
                    let left = if crate::bidi::rtl_base(&l.text) { rect.right() - 24.0 - text.size().x } else { rect.left() + 24.0 };
                    ui.painter().galley(pos2(left, rect.top()), text, color);
                }
                ui.add_space(size * 0.5);
            }
        });
    }

    /// The songs that play after another. `place` tells apart the two it may be seen in at once.
    fn queue(&mut self, ui: &mut Ui, s: &mut State, area: Rect, place: &'static str) {
        let queue = std::mem::take(&mut s.queue);
        let index = s.index;
        let at = Id::unique(("queue at", place));
        self.scroll(ui, area, ("queue", place), |app, ui| {
            for (i, t) in queue.iter().enumerate() {
                let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
                if app.settled && i == index && ui.data_mut(|d| d.get_temp::<usize>(at) != Some(index)) {
                    // The playing song comes into sight when it changes.
                    ui.data_mut(|d| d.insert_temp(at, index));
                    ui.scroll_to_rect(rect, Some(egui::Align::Center));
                }
                if app.song(ui, s, t, rect, ui.scope_id().with(("queue", i)), None, true) {
                    app.player.send(Cmd::Jump(i));
                }
            }
        });
        s.queue = queue;
    }
}

const FIELD_ID: &str = "search field";

fn first_artist(artists: &str) -> &str {
    artists.split([',', '&']).next().unwrap_or_default().trim()
}

/// A label in the middle of a button's height, clear of the stripe at its left.
fn line_in(ui: &Ui, rect: Rect, text: &str) {
    line(ui, rect.left_center() + vec2(18.0, 0.0), rect.width() - 28.0, text, semibold(14.0), ink());
}

/// What's said under the song's name, and its color. A note is always newer than the error.
fn under_title<'a>(s: &'a State, track: &'a Track) -> (&'a str, Color32) {
    match (&s.error, &s.note) {
        (_, Some(n)) => (n, soft()),
        (Some(e), _) => (e, ERROR),
        _ => (&track.artists, soft()),
    }
}

/// Whether the phone is held sideways.
fn wide(screen: Rect) -> bool {
    screen.width() > screen.height()
}

fn shadow(ui: &Ui, rect: Rect, radius: u8) {
    let shadow = egui::Shadow { offset: [0, 10], blur: 50, spread: 0, color: shade(0.5) };
    ui.painter().add(shadow.as_shape(rect, radius));
}

/// The `uv` part of a cover as a disc, turned by `angle`. Its edge fades over a pixel: a mesh
/// isn't smoothed.
fn disc(ui: &Ui, t: &TextureHandle, uv: Rect, at: Pos2, r: f32, angle: f32) {
    const SIDES: u32 = 240;
    let feather = 0.5 / ui.ctx().pixels_per_point();
    let mut mesh = egui::Mesh::with_texture(t.id());
    let mut add = |pos, uv, color| mesh.vertices.push(egui::epaint::Vertex { pos, uv, color });
    add(at, uv.center(), Color32::WHITE);
    for i in 0..SIDES {
        let a = i as f32 / SIDES as f32 * std::f32::consts::TAU;
        let rim = uv.center() + Vec2::angled(a - angle) * uv.size() / 2.0;
        add(at + Vec2::angled(a) * (r - feather), rim, Color32::WHITE);
        add(at + Vec2::angled(a) * (r + feather), rim, Color32::TRANSPARENT);
    }
    for i in 0..SIDES {
        let (this, next) = (1 + 2 * i, 1 + 2 * ((i + 1) % SIDES));
        mesh.add_triangle(0, this, next);
        mesh.add_triangle(this, this + 1, next);
        mesh.add_triangle(this + 1, next + 1, next);
    }
    ui.painter().add(mesh);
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
        self.tune(&ctx, &s);
        self.karaoke.release_hidden(ctx.cumulative_pass_nr());

        // `YTM_TEST_QUERY`: the first song found plays by itself.
        if s.queue.is_empty() && !s.results.songs.is_empty() && std::env::var_os("YTM_TEST_QUERY").is_some() {
            let mut songs = s.results.songs.clone();
            songs[0].video |= std::env::var_os("YTM_TEST_FILM").is_some();
            player.send(Cmd::Play(songs, 0));
            self.open = std::env::var_os("YTM_TEST_OPEN").is_some_and(|v| !v.is_empty());
        }

        // Which way a finger goes is settled once, as it sets off.
        let moved = ui.input(|i| i.pointer.press_origin().zip(i.pointer.latest_pos()).filter(|_| i.pointer.primary_down()));
        match moved {
            None => self.sideways = None,
            Some((from, to)) if self.sideways.is_none() && from.distance(to) > 8.0 => self.sideways = Some((to.x - from.x).abs() > (to.y - from.y).abs()),
            Some(_) => {}
        }

        let track = s.current().cloned();
        let now = track.as_ref().map(|t| t.id.clone());
        self.now = now;
        let up = ctx.animate_bool_with_time_and_easing(Id::unique("open"), self.open && track.is_some(), self.settings.motion(0.28), egui::emath::easing::cubic_out);
        // The picture runs only while it's looked at.
        let seen = self.open && self.view == View::Cover;
        // Behind a song's cover its video waits, to be there when it's picked.
        let coming = s.coming.clone().filter(|_| seen && !s.picture);
        let looked_at = seen && (s.picture || coming.as_ref().is_some_and(|c| c.load != 0));
        let film = s.film.clone().filter(|_| s.picture).or(coming.as_ref().map(|c| c.film.clone()));
        let sound = looked_at.then(crate::sound::peek).map(|mut now| {
            if let Some(c) = coming.filter(|c| c.load != now.load) {
                now.position = (now.position + c.offset).max(0.0);
            }
            now
        });
        if let Some((film, e)) = film.as_ref().zip(self.film.roll(film.as_ref(), sound)) {
            player.send(Cmd::Unseen(film.url.clone(), e));
        }
        if looked_at && film.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(if s.playing { 16 } else { 100 }));
        }
        if up < 1.0 {
            self.backdrop(ui, &mut s, screen, screen, None);
            ui.add_enabled_ui(!self.open, |ui| self.under(ui, &mut s, track.as_ref(), screen, area, moved));
        }
        if up > 0.0
            && let Some(t) = &track
        {
            let down = vec2(0.0, (1.0 - up) * screen.height());
            self.backdrop(ui, &mut s, screen, screen.translate(down).intersect(screen), Some(t));
            self.now_playing(ui, &mut s, t, screen.translate(down), area.translate(down));
        }
    }

    /// The tabs' pages, and the player bar and tabs under them.
    fn under(&mut self, ui: &mut Ui, s: &mut State, track: Option<&Track>, screen: Rect, area: Rect, finger: Option<(Pos2, Pos2)>) {
        // Held sideways, the tabs go down the side: there's more width than height.
        let wide = wide(screen);
        let high = if wide { 0.0 } else { TABS } + if track.is_none() { 0.0 } else if wide { SLIM } else { BAR };
        let panel = Rect::from_min_max(pos2(screen.left(), area.bottom() - high), screen.max);
        let mut content = area.with_max_y(panel.top());
        let rail = content.with_max_x(content.left() + RAIL);
        let aside = wide && self.aside && track.is_some();
        if wide {
            content.min.x = rail.right();
            content.max.x -= if aside { ASIDE } else { 0.0 };
        }
        let opened = &mut self.opened[self.tab as usize];
        if let Some(page) = opened.last().cloned() {
            let back = pos2(content.left() + 24.0, content.top() + 24.0);
            if page.id.starts_with(options::SETTINGS) {
                self.settings(ui, s, &page.id, content);
            } else {
                self.page(ui, s, &page, content);
            }
            ui.painter().circle_filled(back, 17.0, shade(0.45));
            // From the left edge inwards, as everywhere on an iPhone.
            let pulled = finger.is_some_and(|(from, to)| from.x < 24.0 && to.x - from.x > 70.0) && self.sideways == Some(true);
            if button(ui, back - vec2(1.0, 0.0), LEFT, 22.0, ink(), "Back") || (pulled && ui.is_enabled()) {
                self.opened[self.tab as usize].pop();
                // One pull, one page.
                self.sideways = Some(false);
            }
        } else if self.tab == Tab::Home {
            self.home(ui, s, content);
        } else if self.tab == Tab::Search {
            self.search(ui, s, content);
        } else {
            self.library(ui, s, content);
        }
        if wide {
            ui.painter().rect_filled(Rect::from_min_max(screen.min, pos2(rail.right(), panel.top())), 0, shade(0.3));
            self.rail(ui, s, rail);
            let shown = ui.ctx().animate_bool_with_time(Id::unique("aside"), aside, self.settings.motion(0.2));
            if shown > 0.0 {
                let right = area.right() - ASIDE + (1.0 - shown) * (screen.right() - area.right() + ASIDE);
                let list = Rect::from_min_size(pos2(right, area.top()), vec2(ASIDE, content.height()));
                ui.painter().rect_filled(Rect::from_min_max(pos2(right, screen.top()), pos2(screen.right(), panel.top())), 0, shade(0.3));
                line(ui, list.left_top() + vec2(MARGIN, 24.0), ASIDE - 2.0 * MARGIN, "Up next", bold(18.0), ink());
                let list = list.with_min_y(list.top() + 46.0);
                self.settled = std::mem::replace(&mut self.list, list) == list;
                self.queue(ui, s, list, "aside");
            }
        }
        // Without a song there's nothing under the pages of a phone held sideways.
        if high > 0.0 {
            ui.painter().rect_filled(panel, 0, shade(0.6));
        }
        if let Some(t) = track {
            let bar = if wide { area.with_min_y(panel.top()) } else { panel.with_max_y(panel.top() + BAR) };
            self.bar(ui, s, t, bar);
        }
        if !wide {
            self.tabs(ui, area.with_min_y(area.bottom() - TABS), false, s.signed_in);
        }
    }
}

/// What goes under each line: the lyrics' own where they bring them, else the translator's.
struct Under<'a> {
    latin: Vec<Option<karaoke::Roman<'a>>>,
    translated: Vec<Option<&'a str>>,
}

impl<'a> Under<'a> {
    fn new(lyrics: &'a Lyrics, extras: Option<&'a Extras>, target: Option<&str>, latin: bool) -> Self {
        use karaoke::Roman;
        let base = |lang: &str| lang.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
        let (mut under, lines) = (Self { latin: vec![], translated: vec![] }, lyrics.lines.iter().enumerate());
        for (i, l) in lines {
            let new = |t: &&str| !l.instrumental && !t.trim().is_empty() && !t.trim().eq_ignore_ascii_case(l.text.trim());
            let own = l.romanization.as_deref().filter(new).map(|r| if l.timed_roman.is_empty() { Roman::Text(r) } else { Roman::Timed(&l.timed_roman, r) });
            let found = || extras?.roman.get(i)?.as_deref().filter(new).map(Roman::Text);
            under.latin.push(if latin { own.or_else(found) } else { None });
            let own = target.and_then(|target| l.translations.iter().find(|(lang, _)| base(lang) == base(target))).map(|(_, t)| t.as_str());
            under.translated.push(own.or_else(|| target.and(extras)?.trans.get(i)?.as_deref()).filter(new));
        }
        under
    }
}

/// The lyrics' clock: the song's position without the small steps back it's given with.
#[derive(Default)]
struct Clock {
    shown: f64,
    at: f64,
    playing: bool,
}

impl Clock {
    /// `speed`: how fast the song plays, when it does.
    fn tick(&mut self, position: f64, speed: Option<f64>, now: f64) -> f64 {
        let playing = speed.is_some();
        let dt = (now - self.at).max(0.0) * speed.unwrap_or(1.0);
        let runs = self.shown + dt;
        let off = position - runs;
        self.shown = if playing && self.playing && off.abs() < 0.25 {
            // Eased towards the player's, never backwards.
            (runs + off * (dt * 6.0).min(1.0)).max(self.shown)
        } else {
            position
        };
        (self.at, self.playing) = (now, playing);
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::{Line, Part};
    use crate::pages::Found;
    use crate::versions::Version;
    use serde_json::json;
    use egui::{Event, PointerButton, TouchDeviceId, TouchId, TouchPhase};

    /// The real screens over the silent player, touched by a finger.
    struct Phone {
        ctx: egui::Context,
        app: App,
        time: f64,
        size: Vec2,
    }

    impl Phone {
        fn new() -> Self {
            let ctx = egui::Context::default();
            let app = App::new(&ctx, None).unwrap();
            // Home isn't asked for from here.
            for page in [HOME, EXPLORE] {
                app.player.state().pages.insert(Browse::new(page), Some(Ok(Arc::default())));
            }
            Self { ctx, app, time: 0.0, size: vec2(393.0, 852.0) }
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.02;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.time), events, ..Default::default() };
            self.ctx.run_ui(input, |ui| self.app.draw(ui)).textures_delta.clear();
        }

        fn finger(&mut self, phase: TouchPhase, at: Pos2) {
            let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            let mut events = vec![Event::Touch { device_id: TouchDeviceId(0), id: TouchId(0), phase, pos: at, force: None }];
            match phase {
                TouchPhase::Start => events.extend([Event::PointerMoved(at), press(true)]),
                TouchPhase::Move => events.push(Event::PointerMoved(at)),
                _ => events.extend([press(false), Event::PointerGone]),
            }
            self.frame(events);
        }

        fn swipe(&mut self, from: Pos2, to: Pos2) {
            self.frame(vec![]);
            self.finger(TouchPhase::Start, from);
            if from != to {
                for i in 1..=8 {
                    self.finger(TouchPhase::Move, from.lerp(to, i as f32 / 8.0));
                }
                // Held there a moment, so nothing coasts on.
                for _ in 0..10 {
                    self.finger(TouchPhase::Move, to);
                }
            }
            self.finger(TouchPhase::End, to);
            for _ in 0..40 {
                self.frame(vec![]);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }

        fn tap(&mut self, at: Pos2) {
            self.swipe(at, at);
        }

        fn playing(&self) -> Option<String> {
            self.app.player.state().current().map(|t| t.id.clone())
        }
    }

    fn song(id: &str) -> Track {
        Track { id: id.into(), title: id.into(), duration: Some(200), ..Default::default() }
    }

    fn cards(title: &str) -> Shelf {
        let card = |i| Card { title: format!("{title} {i}"), subtitle: String::new(), cover: None, round: false, target: Target::Song(song(&format!("{title} {i}"))) };
        Shelf { strap: None, title: title.into(), items: Items::Cards((0..10).map(card).collect()) }
    }

    /// A song's row plays it, the player bar opens, the progress seeks, a pull down closes.
    #[test]
    fn taps_reach_what_they_should() {
        let mut phone = Phone::new();
        phone.app.tab = Tab::Search;
        phone.app.player.state().results = Found { songs: vec![song("one"), song("two")], ..Default::default() }.into();
        phone.tap(pos2(150.0, 6.0 + FIELD + 6.0 + HEADING + ROW * 1.5));
        assert_eq!(phone.playing().as_deref(), Some("two"));
        assert!(!phone.app.open);
        phone.tap(pos2(150.0, 852.0 - TABS - BAR / 2.0));
        assert!(phone.app.open);

        // The bar sits 114 under the cover, which is as wide as the screen allows.
        let bar = TOP + 8.0 + 345.0 + 40.0 + 30.0 + 44.0;
        phone.swipe(pos2(100.0, bar), pos2(24.0 + 345.0 / 2.0, bar));
        let at = phone.app.player.state().position;
        assert!((at - 100.0).abs() < 3.0, "seeked to {at}");
        assert!(phone.app.open);

        // "Up next" at the bottom right, in place of the cover: its first song.
        let up_next = pos2(393.0 - 36.0, 852.0 - 34.0);
        phone.tap(up_next);
        phone.tap(pos2(150.0, TOP + ROW / 2.0));
        assert_eq!(phone.playing().as_deref(), Some("one"));
        phone.tap(up_next);

        // A like is for an account to give, and says so.
        phone.tap(pos2(36.0, 852.0 - 34.0));
        assert!(phone.app.player.state().note.as_ref().is_some_and(|n| n.contains("Sign in")));

        phone.swipe(pos2(200.0, 200.0), pos2(200.0, 400.0));
        assert!(!phone.app.open);
    }

    /// The same with the phone held sideways: the tabs down the side, the controls beside
    /// the cover, and Up next beside the controls.
    #[test]
    fn taps_reach_what_they_should_sideways() {
        let mut phone = Phone::new();
        phone.size = vec2(852.0, 393.0);
        phone.app.player.send(Cmd::Play(vec![song("one"), song("two")], 0));
        std::thread::sleep(std::time::Duration::from_millis(100));
        phone.tap(pos2(RAIL / 2.0, TOUCH * 2.5));
        assert!(phone.app.tab == Tab::Library && !phone.app.open);
        phone.tap(pos2(200.0, 393.0 - 30.0));
        assert!(phone.app.open);

        let side = 393.0 - TOP - 16.0;
        let (left, right) = (24.0 + side + 32.0, 852.0 - 24.0);
        let bar = 28.0 + 40.0 + 30.0 + 44.0;
        phone.swipe(pos2(left + 50.0, bar), pos2((left + right) / 2.0, bar));
        let at = phone.app.player.state().position;
        assert!((at - 100.0).abs() < 3.0, "seeked to {at}");

        phone.tap(pos2(right - 12.0, 393.0 - 34.0));
        assert!(phone.app.view == View::Queue);
        phone.tap(pos2(650.0, TOP + ROW * 1.5));
        assert_eq!(phone.playing().as_deref(), Some("two"));
    }

    /// The side of a phone held sideways opens playlists and Settings; the bar's Up next opens
    /// beside the pages.
    #[test]
    fn the_side_has_playlists_and_up_next() {
        let mut phone = Phone::new();
        phone.size = vec2(852.0, 393.0);
        let list = |i: i32| Card { title: format!("list {i}"), subtitle: String::new(), cover: None, round: false, target: Target::Page(Browse::new(format!("VL{i}"))) };
        // Once the player has looked whether someone is signed in.
        std::thread::sleep(std::time::Duration::from_millis(200));
        let lists = Page { shelves: vec![Shelf { strap: None, title: String::new(), items: Items::Grid((0..9).map(list).collect()) }], ..Default::default() };
        {
            let mut s = phone.app.player.state();
            s.signed_in = true;
            s.pages.insert(Browse::new(LIBRARY[0].1), Some(Ok(lists.into())));
            for i in 0..9 {
                s.pages.insert(Browse::new(format!("VL{i}")), Some(Ok(Arc::default())));
            }
        }
        let row = |i: f32| pos2(RAIL / 2.0, 3.0 * TOUCH + 9.0 + TOUCH * (i + 0.5));
        phone.tap(row(0.0));
        phone.tap(row(1.0));
        assert_eq!(phone.app.opened[0], [Browse::new("VL1")], "one in place of the other");
        // More of them come up from below.
        phone.swipe(row(2.0), row(0.0));
        phone.tap(row(1.0));
        assert!(phone.app.opened[0].len() == 1 && phone.app.opened[0][0] != Browse::new("VL1"));
        let gear = pos2(RAIL / 2.0, 393.0 - TOUCH / 2.0);
        phone.tap(gear);
        phone.tap(gear);
        assert!(phone.app.opened[0].len() == 2 && phone.app.in_settings());
        phone.tap(pos2(RAIL / 2.0, TOUCH / 2.0));
        assert!(phone.app.opened[0].is_empty());

        phone.app.player.send(Cmd::Play(vec![song("one"), song("two")], 0));
        std::thread::sleep(std::time::Duration::from_millis(100));
        let queue = pos2(852.0 - 34.0, 393.0 - SLIM / 2.0);
        phone.tap(queue);
        phone.tap(pos2(852.0 - ASIDE + 100.0, 46.0 + ROW * 1.5));
        assert!(phone.playing().as_deref() == Some("two") && !phone.app.open);
        phone.tap(pos2(852.0 / 2.0 - 60.0, 393.0 - SLIM / 2.0));
        assert_eq!(phone.playing().as_deref(), Some("one"));
        phone.tap(queue);
        assert!(!phone.app.aside);
    }

    /// A song that has a video has the switch; the video fills the screen of a phone held
    /// sideways, where a tap puts its controls away and brings them back.
    #[test]
    fn a_music_video_shows() {
        let mut phone = Phone::new();
        phone.app.player.send(Cmd::Play(vec![song("one")], 0));
        std::thread::sleep(std::time::Duration::from_millis(100));
        phone.app.open = true;
        let video = pos2(393.0 / 2.0 + 42.0, 28.0);
        phone.app.player.state().versions.insert("one".into(), Some(None));
        phone.tap(video);
        assert_eq!(phone.app.player.state().side, None, "no switch without a video");
        let version = Version { track: Track { video: true, official: true, ..song("video") }, offset: 0.0 };
        phone.app.player.state().versions.insert("one".into(), Some(Some(version)));
        phone.tap(video);
        let s = phone.app.player.state();
        assert!(s.side == Some(true) && s.picture && s.sounding().is_some_and(|t| t.id == "video"));
        drop(s);

        phone.size = vec2(852.0, 393.0);
        (phone.app.player.state().playing, phone.app.player.state().loading) = (true, false);
        let up = |phone: &mut Phone| {
            (phone.app.player.state().playing, phone.app.player.state().loading) = (true, false);
            phone.frame(vec![]);
            phone.time - phone.app.touched < CONTROLS_STAY
        };
        assert!(up(&mut phone) && phone.app.full);
        phone.finger(TouchPhase::Start, pos2(200.0, 150.0));
        phone.finger(TouchPhase::End, pos2(200.0, 150.0));
        assert!(!up(&mut phone), "put away");
        phone.finger(TouchPhase::Start, pos2(200.0, 150.0));
        phone.finger(TouchPhase::End, pos2(200.0, 150.0));
        assert!(up(&mut phone), "back");
        // Up next, from its corner.
        phone.tap(pos2(852.0 - MARGIN - 64.0, 28.0));
        assert!(phone.app.view == View::Queue && !phone.app.full);
    }

    fn lyrics(provider: Provider, sync: Sync, lines: Vec<Line>) -> Lyrics {
        Lyrics { lines, sync, provider, language: None, songwriters: vec![], unison: None }
    }

    /// The lyrics follow the song, and a line tapped is played from. Plain ones do neither.
    #[test]
    fn lyrics_follow_and_seek() {
        let mut phone = Phone::new();
        phone.app.player.send(Cmd::Play(vec![song("one")], 0));
        std::thread::sleep(std::time::Duration::from_millis(100));
        let words = |i: i32| (0..2).map(|w| Part { start: i * 5000 + w * 2000, dur: 2000, text: format!("word{w} "), bg: false }).collect();
        let lines = |timed: i32| (0..40).map(|i| Line { start: i * 5000 * timed, dur: 4500 * timed, text: "word0 word1".into(), parts: if timed == 1 { words(i) } else { vec![] }, ..Default::default() }).collect::<Vec<_>>();
        let sources = vec![lyrics(Provider::LrclibWord, Sync::Word, lines(1)), lyrics(Provider::LrclibPlain, Sync::None, lines(0))];
        phone.app.player.state().lyrics.insert("one".into(), Some(Ok(sources.into())));
        phone.app.open = true;
        // Lyrics is between Radio and Up next.
        phone.tap(pos2(276.0, 852.0 - 34.0));
        assert!(phone.app.view == View::Lyrics);
        let seek = |phone: &mut Phone, to| {
            phone.app.player.send(Cmd::Seek(to));
            std::thread::sleep(std::time::Duration::from_millis(100));
            for _ in 0..80 {
                phone.frame(vec![]);
            }
        };
        let at = |phone: &Phone| phone.app.player.state().position;
        seek(&mut phone, 100.0);
        // The line sung sits a little over a third down; a tap there starts it again.
        let sung = pos2(80.0, TOP + (852.0 - CONTROLS_LOW + 12.0 - TOP) * 0.37);
        phone.tap(sung);
        assert!((at(&phone) - 100.0).abs() < 1.0, "sought to {}", at(&phone));
        // Scrolled up, and one further on tapped.
        phone.swipe(sung + vec2(0.0, 160.0), sung);
        phone.tap(sung);
        let further = at(&phone);
        assert!(further > 104.0 && further < 130.0, "sought to {further}");
        // The next source, at the top, has no times: nothing to seek to.
        phone.tap(pos2(393.0 / 2.0, 28.0));
        assert_eq!(phone.app.picked["one"], Provider::LrclibPlain);
        phone.tap(sung);
        assert!((at(&phone) - further).abs() < 3.0);
    }

    /// Held sideways, the lyrics have the screen but for the cover. A tap on it puts the
    /// controls away and brings them back; away, they can't be tapped.
    #[test]
    fn sideways_the_lyrics_are_left_alone() {
        let mut phone = Phone::new();
        phone.size = vec2(852.0, 393.0);
        phone.app.player.send(Cmd::Play(vec![song("one"), song("two")], 0));
        std::thread::sleep(std::time::Duration::from_millis(100));
        let lines = (0..40).map(|i| Line { start: i * 5000, dur: 4500, text: "word0 word1".into(), ..Default::default() }).collect();
        phone.app.player.state().lyrics.insert("one".into(), Some(Ok(vec![lyrics(Provider::LrclibWord, Sync::Line, lines)].into())));
        (phone.app.open, phone.app.view) = (true, View::Lyrics);
        let frames = |phone: &mut Phone, n| {
            for _ in 0..n {
                (phone.app.player.state().playing, phone.app.player.state().loading) = (true, false);
                phone.frame(vec![]);
            }
        };
        let touch = |phone: &mut Phone, at| {
            phone.finger(TouchPhase::Start, at);
            phone.finger(TouchPhase::End, at);
            frames(phone, 20);
        };
        let up = |phone: &Phone| phone.time - phone.app.touched < CONTROLS_STAY;
        let side = 393.0 - 32.0 - 56.0;
        let (photo, queue) = (pos2(24.0 + side / 2.0, 16.0 + side * 0.3), pos2(24.0 + side - 28.0, 16.0 + 28.0));
        frames(&mut phone, 20);
        assert!(phone.app.full && up(&phone), "shown at first");
        frames(&mut phone, 200);
        assert!(!up(&phone), "gone by themselves");
        touch(&mut phone, queue);
        assert!(up(&phone) && phone.app.view == View::Lyrics, "the first tap only brings them up");
        touch(&mut phone, photo);
        assert!(!up(&phone), "put away");
        // A line is still played from.
        let from = phone.app.player.state().position;
        touch(&mut phone, pos2(24.0 + side + 80.0, 393.0 * 0.6));
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(phone.app.player.state().position > from + 3.0 && !up(&phone));
        touch(&mut phone, photo);
        touch(&mut phone, queue);
        assert!(phone.app.view == View::Queue && !phone.app.full);
    }

    #[test]
    fn whats_under_a_line_is_its_own_first() {
        let own = Line { text: "愛".into(), romanization: Some("ai".into()), translations: vec![("en-US".into(), "love".into())], ..Default::default() };
        let l = lyrics(Provider::UnisonRich, Sync::Line, vec![own, Line { text: "夢".into(), ..Default::default() }, Line { text: "la".into(), ..Default::default() }]);
        let extras = Extras { roman: ["x", "yume", "la"].map(|t| Some(t.into())).into(), trans: ["y", "dream", "la"].map(|t| Some(t.into())).into() };
        let under = Under::new(&l, Some(&extras), Some("en"), true);
        assert_eq!(under.translated, [Some("love"), Some("dream"), None]);
        assert_eq!(under.latin.iter().map(|l| l.map(|l| l.text())).collect::<Vec<_>>(), [Some("ai"), Some("yume"), None]);
        let off = Under::new(&l, Some(&extras), None, false);
        assert!(off.latin.iter().all(Option::is_none) && off.translated == [None; 3]);
    }

    #[test]
    fn the_clock_never_steps_back() {
        let mut c = Clock::default();
        assert_eq!(c.tick(10.0, Some(1.0), 1.0), 10.0);
        let next = c.tick(10.05, Some(1.0), 1.1);
        assert!(next > 10.05 && next <= 10.1, "{next}");
        assert!(c.tick(9.95, Some(1.0), 1.1) >= next);
        assert_eq!(c.tick(50.0, Some(1.0), 1.2), 50.0);
        // Twice as fast, it runs on twice as far.
        let fast = c.tick(50.2, Some(2.0), 1.3);
        assert!((fast - 50.2).abs() < 1e-6, "{fast}");
        assert_eq!(c.tick(49.9, None, 1.3), 49.9);
    }

    #[test]
    fn settings_change_the_look() {
        let mut phone = Phone::new();
        phone.tap(pos2(393.0 - MARGIN - 12.0, TOP / 2.0));
        assert_eq!(phone.app.opened[0].last(), Some(&Browse::new(options::SETTINGS)));
        // Themes, the first under Look: past the search field and Listening's six.
        phone.tap(pos2(150.0, 102.0 + 42.0 + 6.0 * 54.0 + 42.0 + 27.0));
        assert_eq!(phone.app.opened[0].len(), 2);
        // The first row: Aeri's picture and Classic's.
        let look = TOP + 140.0;
        phone.tap(pos2(300.0, look));
        assert!(phone.app.settings.get(BACKDROP) == 2 && phone.app.accent == settings::ACCENTS[0]);
        phone.tap(pos2(100.0, look));
        assert!(phone.app.settings.get(BACKDROP) == 0 && phone.app.settings.accent().is_none());
        // Shared ones come after, and bring their colors.
        let night = json!({ "slug": "night", "name": "Night", "body": { "accent": "#80d6fe", "app": { "text_color": "#ffeecc" } } });
        let night = Arc::new(Theme::read(&night).unwrap());
        phone.app.player.state().themes = Some([night.clone()].into());
        phone.tap(pos2(100.0, look + 150.0));
        assert_eq!(phone.app.settings.theme, Some(night));
        assert!(phone.app.accent == Color32::from_rgb(0x80, 0xd6, 0xfe) && ink() == Color32::from_rgb(0xff, 0xee, 0xcc));
        // Gone from the site, the one in use still shows.
        phone.app.player.state().themes = Some([].into());
        phone.tap(pos2(300.0, look));
        assert!(phone.app.settings.theme.is_none() && ink() == TEXT);
        phone.tap(pos2(100.0, look));
        phone.tap(pos2(24.0, 24.0));
        // Playback, the first category, and its first switch.
        phone.tap(pos2(150.0, 102.0 + 42.0 + 27.0));
        assert!(phone.app.settings.on(settings::AUTOPLAY));
        phone.tap(pos2(150.0, TOP + 30.0));
        assert!(!phone.app.settings.on(settings::AUTOPLAY));
        phone.tap(pos2(24.0, 24.0));
        // Found by its name, it's the same switch: under a heading.
        phone.tap(pos2(150.0, 75.0));
        phone.frame(vec![egui::Event::Text("autoplay similar".into())]);
        assert_eq!(phone.app.wanted, "autoplay similar");
        phone.tap(pos2(150.0, 102.0 + 42.0 + 30.0));
        assert!(phone.app.settings.on(settings::AUTOPLAY));
        phone.tap(pos2(24.0, 24.0));
        assert!(phone.app.opened[0].is_empty());
    }

    /// Every page of Settings draws, whatever is set.
    #[test]
    fn every_page_of_settings_opens() {
        let mut phone = Phone::new();
        phone.app.player.state().signed_in = true;
        phone.app.settings.hidden_artists.push(("UC1".into(), "Someone".into()));
        for on in [0, 1] {
            for (i, s) in settings::ALL.iter().enumerate() {
                phone.app.settings.set(i, on.min(s.options.len() - 1));
            }
            for title in ["Playback", "Sound", "Lyrics", "Music videos", "Content & ratings", "Themes", "Appearance", "Account", "General", "Advanced", "About", ": listening history"] {
                phone.app.opened[0] = vec![Browse::new(format!("{}{title}", options::SETTINGS))];
                phone.frame(vec![]);
            }
        }
    }

    #[test]
    fn the_playing_songs_menu_hides_it() {
        let mut phone = Phone::new();
        phone.app.player.send(Cmd::Play(vec![song("one"), song("two")], 0));
        std::thread::sleep(std::time::Duration::from_millis(100));
        phone.app.open = true;
        for _ in 0..30 {
            phone.frame(vec![]);
        }
        let more = pos2(393.0 - MARGIN - 12.0, 28.0);
        phone.tap(more);
        assert!(phone.app.menu);
        phone.tap(pos2(100.0, 500.0));
        assert!(!phone.app.menu && phone.app.settings.hidden_songs.is_empty());
        phone.tap(more);
        phone.tap(pos2(250.0, 50.0 + 24.0));
        assert!(!phone.app.menu && phone.app.settings.hidden_songs[0].0 == "one");
        // It plays on.
        assert_eq!(phone.playing().as_deref(), Some("one"));
    }

    /// Sideways moves the shelf alone; up from a card scrolls the page, not the shelf.
    #[test]
    fn a_swipe_moves_one_thing() {
        let mut phone = Phone::new();
        let home = Page { shelves: ["a", "b", "c", "d", "e"].map(cards).into(), ..Default::default() };
        phone.app.player.state().pages.insert(Browse::new(HOME), Some(Ok(home.into())));
        // The first card of the first shelf: under Home's top and the heading.
        let first = pos2(MARGIN + 60.0, TOP + HEADING + 60.0);
        phone.swipe(first + vec2(250.0, 0.0), first + vec2(250.0 - 162.0, 6.0));
        phone.tap(first);
        let swiped = phone.playing().unwrap();
        assert!(swiped.starts_with("a ") && swiped != "a 0", "{swiped}");
        // One shelf further down the page, that one still at its start.
        phone.swipe(first + vec2(0.0, 300.0), first + vec2(4.0, 300.0 - (HEADING + CARD_H)));
        phone.tap(first);
        let next = phone.playing().unwrap();
        assert!(!next.starts_with("a ") && next.ends_with(" 0"), "{next}");
    }

    #[test]
    fn pages_open_and_go_back() {
        let mut phone = Phone::new();
        let album = Browse::new("MPRE1");
        phone.app.player.state().pages.insert(album.clone(), Some(Ok(Page { kind: Kind::Album, title: "LP".into(), tracks: vec![song("one")], ..Default::default() }.into())));
        phone.app.go(&Target::Page(album.clone()));
        phone.tap(pos2(24.0, 24.0));
        assert!(phone.app.opened[0].is_empty());
        phone.app.go(&Target::Page(album.clone()));
        phone.app.go(&Target::Page(album));
        phone.swipe(pos2(6.0, 400.0), pos2(200.0, 400.0));
        assert_eq!(phone.app.opened[0].len(), 1);
        // The other tab keeps to itself, and a tab tapped twice goes to its start.
        phone.tap(pos2(196.0, 830.0));
        assert!(phone.app.tab == Tab::Search && phone.app.opened[1].is_empty());
        phone.tap(pos2(65.0, 830.0));
        assert_eq!(phone.app.opened[0].len(), 1);
        phone.tap(pos2(65.0, 830.0));
        assert!(phone.app.opened[0].is_empty());
        phone.tap(pos2(330.0, 830.0));
        assert!(phone.app.tab == Tab::Library);
    }

    /// A finger up or down on one sets it, in place of scrolling the page.
    #[test]
    fn the_equalizers_sliders_follow_a_finger() {
        let mut phone = Phone::new();
        phone.app.settings.set(settings::EQUALIZER, 1);
        phone.app.opened[0] = vec![Browse::new(options::SETTINGS), Browse::new(format!("{}Equalizer", options::SETTINGS))];
        // The one for 1 kHz, and the ends of its track.
        let at = |y: f32| pos2(214.0, y);
        phone.swipe(at(513.0), at(430.0));
        assert_eq!(phone.app.settings.bands, [0.0, 0.0, 0.0, 0.0, 0.0, 12.0, 0.0, 0.0, 0.0, 0.0]);
        // Still where it was, so the page didn't move.
        phone.swipe(at(443.0), at(583.0));
        assert_eq!(phone.app.settings.bands[5], -12.0);
        // "Bass boost".
        phone.tap(pos2(139.0, 218.0));
        assert_eq!(phone.app.settings.bands, crate::sound::eq::PRESETS[1].1);
    }
}
