//! Settings: the categories in Aeri's groups, a page for each, and a search over them all.

use egui::{Align2, Color32, Id, Pos2, Rect, Ui, UiBuilder, Vec2, pos2, vec2};

use super::parts::*;
use super::{App, CARD_PX, FIELD, GAP, MARGIN, TOP, vector};
use crate::pages::Browse;
use crate::player::{Cmd, State};
use crate::settings::{self, *};
use crate::sound::eq;
use crate::themes::{self, Look, Theme};

/// Settings and its pages open over a tab as others do, under IDs that start with this.
pub const SETTINGS: &str = "settings";
const LISTENED: &str = "settings: listening history";

// Lucide's outlines (ISC) that the icon font hasn't got.
const SHIELD: &str = "M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z";
const PALETTE: &str = "M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.926 0 1.648-.746 1.648-1.688 0-.437-.18-.835-.437-1.125-.29-.289-.438-.652-.438-1.125a1.64 1.64 0 0 1 1.668-1.668h1.996c3.051 0 5.555-2.503 5.555-5.554C21.965 6.012 17.461 2 12 2zM13 6.5a.5.5 0 1 0 1 0a.5.5 0 1 0-1 0M17 10.5a.5.5 0 1 0 1 0a.5.5 0 1 0-1 0M8 7.5a.5.5 0 1 0 1 0a.5.5 0 1 0-1 0M6 12.5a.5.5 0 1 0 1 0a.5.5 0 1 0-1 0";
const SLIDERS: &str = "M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M2 14h4M10 8h4M18 16h4";
const PAINTBRUSH: &str = "M14.622 17.897l-10.68-2.913M18.376 2.622a1 1 0 1 1 3.002 3.002L17.36 9.643a.5.5 0 0 0 0 .707l.944.944a2.41 2.41 0 0 1 0 3.408l-.944.944a.5.5 0 0 1-.707 0L8.354 7.348a.5.5 0 0 1 0-.707l.944-.944a2.41 2.41 0 0 1 3.408 0l.944.944a.5.5 0 0 0 .707 0zM9 8c-1.804 2.71-3.97 3.46-6.583 3.948a.507.507 0 0 0-.302.819l7.32 8.883a1 1 0 0 0 1.185.204C12.735 20.405 16 16.792 16 15";
const WRENCH: &str = "M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z";
const CLAPPER: &str = "M7 3h10a4 4 0 0 1 4 4v10a4 4 0 0 1-4 4H7a4 4 0 0 1-4-4V7a4 4 0 0 1 4-4zM10 8.5v7l5.5-3.5z";
const INFO: &str = "M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M12 16v-4M12 8h.01";

enum Glyph {
    Font(&'static str),
    Outline(&'static str),
}

struct Category {
    title: &'static str,
    glyph: Glyph,
    /// Rows under a heading, or under none.
    sections: &'static [(&'static str, &'static [Row])],
}

/// A row of a category's page: a setting of `settings::ALL`, or something else.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    Set(usize),
    Presets,
    Bands,
    Looks,
    /// Whether lyrics in some languages are left in their own letters, or untranslated.
    AsIs { latin: bool },
    Hidden { artists: bool },
    Account,
    Channel,
    Listened,
    Clear(Clear),
    Copy,
    Paste,
    Text(&'static str, &'static str),
}

#[derive(Clone, Copy, PartialEq)]
enum Clear {
    History,
    Cache,
    Settings,
}

use Row::{Set, Text};

const GROUPS: [(&str, &[Category]); 4] = [
    (
        "Listening",
        &[
            Category { title: "Playback", glyph: Glyph::Font(PLAY), sections: &[("", &[Set(AUTOPLAY), Set(PICK_UP), Set(RESUME), Set(AWAKE)]), ("Between songs", &[Set(GAPLESS), Set(CROSSFADE), Set(CROSSFADE_LENGTH), Set(CROSSFADE_STYLE), Set(CROSSFADE_SKIPS), Set(SKIP_SILENCE)]), ("Shuffle", &[Set(SMART), Set(UNPLAYED)])] },
            Category {
                title: "Sound",
                glyph: Glyph::Font(VOLUME),
                sections: &[
                    ("Volume", &[Set(LOUDNESS), Set(PAUSE_FADE)]),
                    ("Speed and pitch", &[Set(SPEED), Set(PITCH), Set(TRANSPOSE)]),
                    ("Effects", &[Set(BASS), Set(REVERB), Set(ROOM)]),
                    ("Left and right", &[Set(CROSSFEED), Set(MONO), Set(BALANCE)]),
                ],
            },
            Category { title: "Equalizer", glyph: Glyph::Outline(SLIDERS), sections: &[("", &[Set(EQUALIZER)]), ("Bands", &[Row::Presets, Row::Bands, Set(NO_CLIP)])] },
            Category {
                title: "Lyrics",
                glyph: Glyph::Font(MIC),
                sections: &[
                    ("Text and size", &[Set(SIZE), Set(WEIGHT), Set(LYRICS_FONT)]),
                    ("Motion", &[Set(HIGHLIGHT), Set(WAVE), Set(GLOW), Set(DELAY)]),
                    ("Translation and romanization", &[Set(TRANSLATION), Row::AsIs { latin: false }, Set(LATIN), Row::AsIs { latin: true }, Set(EXTRA_SIZE)]),
                    ("Lyrics sources", &[Set(FIRST), Set(UNISON), Set(LRCLIB), Set(YOUTUBE), Set(NETEASE)]),
                ],
            },
            Category { title: "Music videos", glyph: Glyph::Outline(CLAPPER), sections: &[("", &[Set(SHOW_VIDEOS), Set(PLAY_SONGS), Set(VIDEO_QUALITY)]), ("In lists", &[Set(SEARCH_NO_VIDEOS), Set(HOME_VIDEOS)])] },
            Category {
                title: "Content & ratings",
                glyph: Glyph::Outline(SHIELD),
                sections: &[("Content", &[Set(EXPLICIT), Set(RESTRICTED)]), ("Ratings", &[Set(DISLIKE), Set(DISLIKE_SKIPS)]), ("Hidden", &[Row::Hidden { artists: true }, Row::Hidden { artists: false }])],
            },
        ],
    ),
    (
        "Look",
        &[
            Category { title: "Themes", glyph: Glyph::Outline(PALETTE), sections: &[("", &[Row::Looks, Set(ACCENT)])] },
            Category {
                title: "Appearance",
                glyph: Glyph::Outline(PAINTBRUSH),
                sections: &[("Text", &[Set(FONT)]), ("Background", &[Set(BACKDROP), Set(DRIFT), Set(BRIGHTNESS), Set(DIM_BRIGHT)]), ("Layout and motion", &[Set(HIDE_COVERS), Set(TIME_LEFT), Set(MOTION)])],
            },
        ],
    ),
    ("Accounts", &[Category { title: "Account", glyph: Glyph::Font(PERSON), sections: &[("", &[Row::Account]), ("Channel", &[Row::Channel])] }]),
    (
        "App",
        &[
            Category { title: "General", glyph: Glyph::Font(GEAR), sections: &[("", &[Set(START), Set(COUNTRY)]), ("Listening history", &[Set(HISTORY), Row::Listened, Row::Clear(Clear::History)])] },
            Category { title: "Advanced", glyph: Glyph::Outline(WRENCH), sections: &[("Cache", &[Row::Clear(Clear::Cache)]), ("Settings", &[Row::Copy, Row::Paste, Row::Clear(Clear::Settings)])] },
            Category {
                title: "About",
                glyph: Glyph::Outline(INFO),
                sections: &[
                    ("", &[Text("YTM Mobile", concat!("Version ", env!("CARGO_PKG_VERSION"), ". Not made by or for YouTube or Google."))]),
                    (
                        "Credits",
                        &[
                            Text("Aeri (ytm-rs)", "The look, the lyrics, the settings and the way to YouTube Music are its work, under GPL-3.0. So is this app."),
                            Text("Lyrics", "Unison, LRCLIB, YouTube Music and NetEase Cloud Music."),
                            Text("Themes", "By the people named on them, shared on themes.aerimusic.app."),
                            Text("Background", "A port of Kawarp, MIT © Better Lyrics."),
                            Text("Fonts and icons", "Inter, DM Sans and Figtree (SIL OFL 1.1). Lucide (ISC)."),
                        ],
                    ),
                ],
            },
        ],
    ),
];

impl Row {
    /// Its title, and what's said under it.
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Set(i) => (ALL[i].title, ALL[i].about),
            Text(title, about) => (title, about),
            Self::Presets => ("Preset", ""),
            Self::Bands => ("Bands", "In dB, from bass to treble. Tap one twice to set it back to 0."),
            Self::Looks => ("Theme", "Aeri takes its colors from the cover, Classic is red on plain black. The others are the most used of those that Aeri's listeners share."),
            Self::AsIs { latin: false } => ("Don't translate these languages", "Where the lyrics' source says which one it is."),
            Self::AsIs { latin: true } => ("Don't romanize these languages", "Where the lyrics' source says which one it is."),
            Self::Hidden { artists: true } => ("Hidden artists", "To hide one, use Hide artist on their page, or ⋮ in Now playing. Tap one to show it again."),
            Self::Hidden { artists: false } => ("Hidden songs", "To hide one, use ⋮ in Now playing. Tap one to show it again."),
            Self::Account => ("Google account", "Your home feed, library and likes come from this account. The sign-in is kept in this phone's Keychain."),
            Self::Channel => ("Channel", "Your Google account and each YouTube channel it manages have their own library, likes and recommendations."),
            Self::Listened => ("Songs you played", "The last 200, on this phone only."),
            Self::Clear(Clear::History) => ("Clear history", "Forget the songs you played."),
            Self::Clear(Clear::Cache) => ("Clear cache", "Forget the pages, covers and lyrics loaded, so they load anew."),
            Self::Clear(Clear::Settings) => ("Reset settings", "Every setting as it was at first. Your account and what you've hidden stay."),
            Self::Copy => ("Export settings", "Copies them as text, to keep in Notes or send to another phone."),
            Self::Paste => ("Import settings", "Takes them from the text you copied last."),
        }
    }

    /// Some only matter with others set.
    fn shows(self, s: &Settings, signed_in: bool) -> bool {
        match self {
            Set(DRIFT) => s.get(BACKDROP) == 0,
            // A plain one has no picture to dim.
            Set(BRIGHTNESS | DIM_BRIGHT) => s.get(BACKDROP) != 2,
            Set(WAVE | GLOW | DELAY) => s.get(HIGHLIGHT) != 2,
            Set(CROSSFADE_LENGTH | CROSSFADE_STYLE | CROSSFADE_SKIPS) => s.on(CROSSFADE),
            // Shown, they play as what they are.
            Set(PLAY_SONGS) => !s.on(SHOW_VIDEOS),
            Set(ROOM) => s.get(REVERB) != 0,
            Self::Presets | Self::Bands | Set(NO_CLIP) => s.on(EQUALIZER),
            Set(EXTRA_SIZE) => s.get(TRANSLATION) != 0 || s.get(LATIN) != 0,
            Self::AsIs { latin } => s.get(if latin { LATIN } else { TRANSLATION }) != 0,
            Self::Channel => signed_in,
            _ => true,
        }
    }
}

impl App {
    /// Keep the settings and have the player take them in.
    pub(super) fn apply(&mut self) {
        self.settings.save();
        if self.settings.theme != self.look_of {
            self.look = Look::of(self.settings.theme.as_deref());
            self.look_of = self.settings.theme.clone();
        }
        self.player.send(Cmd::Settings(Box::new(self.settings.clone())));
    }

    /// Settings' page `id` in `area`, its back button drawn over it by the caller.
    pub(super) fn settings(&mut self, ui: &mut Ui, s: &mut State, id: &str, area: Rect) {
        let category = GROUPS.iter().flat_map(|(_, c)| *c).find(|c| id.strip_prefix(SETTINGS) == Some(c.title));
        let title = if id == LISTENED { "Songs you played" } else { category.map_or("Settings", |c| c.title) };
        line(ui, area.left_top() + vec2(54.0, 24.0), area.width() - 70.0, title, bold(22.0), ink());
        let mut list = area.with_min_y(area.top() + TOP - 8.0);
        if id == LISTENED {
            let songs = s.history.clone();
            if songs.is_empty() {
                self.note(ui, list, "The songs you play show here.", soft());
            }
            return self.scroll(ui, list, id, |app, ui| app.songs(ui, s, &songs, false));
        }
        if let Some(c) = category {
            return self.scroll(ui, list, id, |app, ui| {
                for (section, rows) in c.sections {
                    app.section(ui, s, section, rows);
                }
            });
        }

        let field = Rect::from_min_size(list.min + vec2(MARGIN, 4.0), vec2(list.width() - 2.0 * MARGIN, FIELD));
        ui.painter().rect_filled(field, 21, glass(0.1));
        ui.painter().text(field.left_center() + vec2(24.0, 0.0), Align2::CENTER_CENTER, SEARCH, icon(18.0), soft());
        let edit = egui::TextEdit::singleline(&mut self.wanted).id(Id::unique("settings field")).frame(egui::Frame::NONE).font(regular(17.0)).text_color(ink());
        let edit = edit.hint_text(egui::RichText::new("Search settings").color(soft())).align(Align2::LEFT_CENTER);
        ui.put(Rect::from_min_max(field.min + vec2(44.0, 0.0), field.max - vec2(TOUCH, 0.0)), edit);
        if !self.wanted.is_empty() && button(ui, field.right_center() - vec2(24.0, 0.0), CLOSE, 18.0, soft(), "Clear") {
            self.wanted.clear();
        }
        list.min.y = field.bottom() + 4.0;

        let wanted = self.wanted.trim().to_lowercase();
        if wanted.is_empty() {
            return self.scroll(ui, list, id, |app, ui| app.categories(ui, s));
        }
        self.scroll(ui, list, "settings found", |app, ui| {
            let found = found(&wanted);
            for (title, rows) in &found {
                app.section(ui, s, title, rows);
            }
            if found.is_empty() {
                app.note(ui, list, &format!("No settings match “{}”.", app.wanted.trim()), soft());
            }
        });
    }

    fn categories(&mut self, ui: &mut Ui, s: &State) {
        for (group, categories) in GROUPS {
            small_heading(ui, group);
            let (_, card) = ui.allocate_space(vec2(ui.available_width(), 54.0 * categories.len() as f32));
            let card = card.shrink2(vec2(MARGIN, 0.0));
            ui.painter().rect_filled(card, 14, glass(0.07));
            for (i, c) in categories.iter().enumerate() {
                let row = Rect::from_min_size(card.min + vec2(0.0, 54.0 * i as f32), vec2(card.width(), 54.0));
                if i > 0 {
                    divider(ui, row, 52.0);
                }
                let (clicked, color) = tap(ui, row, "category", c.title, ink());
                let at = row.left_center() + vec2(28.0, 0.0);
                match c.glyph {
                    Glyph::Font(g) => _ = ui.painter().text(at, Align2::CENTER_CENTER, g, icon(20.0), self.accent),
                    Glyph::Outline(d) => vector::lucide(ui, d, at, 20.0, self.accent),
                }
                line(ui, row.left_center() + vec2(52.0, 0.0), row.width() - 90.0, c.title, semibold(16.0), color);
                if c.title == "Account" {
                    let state = if s.signed_in { "Signed in" } else { "Not signed in" };
                    ui.painter().text(row.right_center() - vec2(36.0, 0.0), Align2::RIGHT_CENTER, state, regular(14.0), soft());
                }
                ui.painter().text(row.right_center() - vec2(20.0, 0.0), Align2::CENTER_CENTER, RIGHT, icon(18.0), soft());
                if clicked {
                    self.opened[self.tab as usize].push(Browse::new(format!("{SETTINGS}{}", c.title)));
                }
            }
        }
    }

    /// Rows on a card, under a heading when they have one.
    fn section(&mut self, ui: &mut Ui, s: &mut State, title: &str, rows: &[Row]) {
        let rows: Vec<Row> = rows.iter().copied().filter(|r| r.shows(&self.settings, s.signed_in)).collect();
        if rows.is_empty() {
            return;
        }
        if title.is_empty() { ui.add_space(10.0) } else { small_heading(ui, title) }
        let back = ui.painter().add(egui::Shape::Noop);
        let top = ui.cursor().top();
        let card = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=top).shrink2(vec2(MARGIN, 0.0));
        let mut inner = ui.new_child(UiBuilder::new().max_rect(card.with_max_y(top + 10_000.0)).id_salt(title));
        for (i, row) in rows.iter().enumerate() {
            if i > 0 {
                divider(&inner, Rect::from_min_size(inner.cursor().min, vec2(card.width(), 0.0)), MARGIN);
            }
            self.row(&mut inner, s, *row);
        }
        let card = card.with_max_y(inner.min_rect().bottom());
        ui.painter().set(back, egui::epaint::RectShape::filled(card, 14, glass(0.07)));
        ui.allocate_space(vec2(ui.available_width(), card.height()));
    }

    fn row(&mut self, ui: &mut Ui, s: &mut State, row: Row) {
        let (title, about) = row.words();
        let Set(setting) = row else { return self.other(ui, s, row) };
        let Setting { control, options, .. } = ALL[setting];
        let chosen = self.settings.get(setting);
        let tapped = match control {
            Control::Switch => {
                let rect = words(ui, title, about, 60.0);
                self.switch(ui, rect, title, chosen == 1).then_some(1 - chosen)
            }
            Control::Step => {
                let rect = words(ui, title, about, 148.0);
                step(ui, rect.right_center() - vec2(MARGIN, 0.0), title, options, chosen)
            }
            Control::Colors => self.accents(ui, title, options),
            Control::Pick if options.len() > 4 => {
                words(ui, title, about, 0.0);
                flow(ui, title, options, |i| i == chosen)
            }
            Control::Pick => {
                let rect = words(ui, title, about, 0.0);
                let rect = under(ui, rect);
                segments(ui, rect, title, options, Some(chosen))
            }
        };
        if let Some(option) = tapped {
            self.settings.set(setting, option);
            if [FONT, LYRICS_FONT].contains(&setting) {
                fonts(ui.ctx(), &self.settings);
            }
            self.apply();
        }
    }

    /// The rows that are no plain setting.
    fn other(&mut self, ui: &mut Ui, s: &mut State, row: Row) {
        let (title, about) = row.words();
        match row {
            Set(_) => {}
            Text(..) => _ = words(ui, title, about, 0.0),
            Row::Presets => {
                words(ui, title, about, 0.0);
                let on = eq::preset_name(&self.settings.bands);
                if let Some(i) = flow(ui, title, &eq::PRESETS.map(|(name, _)| name), |i| on == Some(eq::PRESETS[i].0)) {
                    self.settings.bands = eq::PRESETS[i].1;
                    self.apply();
                }
            }
            Row::Bands => {
                words(ui, title, about, 0.0);
                if bands(ui, &mut self.settings.bands, self.accent) {
                    self.apply();
                }
            }
            Row::Looks => {
                words(ui, title, about, 0.0);
                self.themes(ui, s);
            }
            Row::AsIs { latin } => {
                words(ui, title, about, 0.0);
                let list = if latin { &mut self.settings.no_latin } else { &mut self.settings.no_translation };
                if let Some(i) = flow(ui, title, &LYRICS_IN.map(|(name, _)| name), |i| list.iter().any(|l| l == LYRICS_IN[i].1)) {
                    toggle(list, LYRICS_IN[i].1.to_owned());
                    self.apply();
                }
            }
            Row::Hidden { artists } => {
                words(ui, title, about, 0.0);
                let list = if artists { &mut self.settings.hidden_artists } else { &mut self.settings.hidden_songs };
                let names: Vec<&str> = list.iter().map(|(_, name)| name.as_str()).collect();
                if let Some(i) = flow(ui, title, &names, |_| false) {
                    list.remove(i);
                    self.apply();
                }
            }
            Row::Account => self.account(ui, s),
            Row::Channel => self.channels(ui, s),
            Row::Listened => {
                let rect = words(ui, title, about, 40.0);
                ui.painter().text(rect.right_center() - vec2(20.0, 0.0), Align2::CENTER_CENTER, RIGHT, icon(18.0), soft());
                if tap(ui, rect, "listened", title, ink()).0 {
                    self.opened[self.tab as usize].push(Browse::new(LISTENED));
                }
            }
            Row::Clear(what) => {
                let rect = words(ui, title, about, 100.0);
                let label = if what == Clear::Settings { "Reset" } else { "Clear" };
                if !self.really(ui, rect, title, label, what != Clear::Cache) {
                    return;
                }
                match what {
                    Clear::History => self.player.send(Cmd::ClearHistory),
                    Clear::Cache => {
                        self.textures.clear();
                        self.player.send(Cmd::ClearCache);
                    }
                    Clear::Settings => {
                        self.settings.reset();
                        fonts(ui.ctx(), &self.settings);
                        self.apply();
                    }
                }
            }
            Row::Copy => {
                let rect = words(ui, title, about, 100.0);
                if self.really(ui, rect, title, "Copy", false) {
                    crate::output::copy(&self.settings.export());
                }
            }
            Row::Paste => {
                let rect = words(ui, title, about, 100.0);
                if self.really(ui, rect, title, "Paste", false) {
                    match crate::output::copied().and_then(|text| self.settings.import(&text)) {
                        Some(settings) => {
                            self.settings = settings;
                            fonts(ui.ctx(), &self.settings);
                            self.apply();
                            self.said = Some("Settings imported.");
                        }
                        None => self.said = Some("What you copied last isn't exported settings."),
                    }
                }
                if let Some(said) = self.said {
                    words(ui, "", said, 0.0);
                }
            }
        }
    }

    /// Aeri's own two looks and the shared themes, each by its picture.
    fn themes(&mut self, ui: &mut Ui, s: &mut State) {
        let mut shared = match &s.themes {
            Some(themes) => themes.to_vec(),
            None => {
                self.player.send(Cmd::Themes);
                s.themes.insert(themes::kept()).to_vec()
            }
        };
        // The one in use shows even once it's no longer among the most used.
        if let Some(own) = self.settings.theme.as_ref().filter(|own| !shared.iter().any(|t| t.slug == own.slug)) {
            shared.insert(0, own.clone());
        }
        let width = ui.available_width() - 2.0 * MARGIN + GAP;
        let columns = (width / 190.0).floor().max(2.0) as usize;
        let side = width / columns as f32 - GAP;
        let size = vec2(side, side * 0.625);
        let mut line = Rect::NOTHING;
        for i in 0..THEMES.len() + shared.len() {
            if i % columns == 0 {
                (_, line) = ui.allocate_space(vec2(ui.available_width(), size.y + 56.0));
            }
            let picture = Rect::from_min_size(line.min + vec2(MARGIN + (side + GAP) * (i % columns) as f32, 0.0), size);
            let theme = i.checked_sub(THEMES.len()).map(|i| &shared[i]);
            let (_, accent, backdrop, _) = THEMES[i.min(THEMES.len() - 1)];
            let on = match (theme, &self.settings.theme) {
                (Some(t), Some(own)) => t.slug == own.slug,
                (None, None) => self.settings.get(ACCENT) == accent && self.settings.get(BACKDROP) == backdrop,
                _ => false,
            };
            if self.theme(ui, s, i, theme, picture, on) {
                self.settings.theme = theme.cloned();
                // It brings its own.
                self.settings.set(ACCENT, if theme.is_some() { 0 } else { accent });
                self.settings.set(BACKDROP, if theme.is_some() { 0 } else { backdrop });
                self.apply();
            }
        }
        if let Some(e) = s.themes_error.clone() {
            let rect = words(ui, "", &format!("The shared themes didn't load: {e}"), 100.0);
            if self.really(ui, rect, "themes", "Retry", false) {
                self.player.send(Cmd::Themes);
            }
        } else if shared.is_empty() {
            let (_, rect) = ui.allocate_space(vec2(ui.available_width(), TOUCH + 12.0));
            self.spinner(ui, rect.center());
        }
    }

    /// A theme's picture, its name and its maker's; whether it was tapped.
    fn theme(&mut self, ui: &Ui, s: &mut State, i: usize, theme: Option<&std::sync::Arc<Theme>>, picture: Rect, on: bool) -> bool {
        let card = picture.with_max_y(picture.bottom() + 46.0);
        if !ui.is_rect_visible(card) {
            return false;
        }
        let (name, by, url, [base, accent]) = match theme {
            Some(t) => (&*t.name, &*t.by, t.picture(), t.colors),
            None => (THEMES[i].0, "Aeri", Some(format!("{}{}", themes::SITE, THEMES[i].3)), [BACKGROUND, RED]),
        };
        let (clicked, color) = tap(ui, card, ("theme", i), name, ink());
        // Its colors, until the picture is here or when there's none.
        ui.painter().rect_filled(picture, 10, base);
        ui.painter().circle_filled(picture.center(), picture.height() * 0.2, accent);
        self.cover(ui, s, url.as_deref(), CARD_PX, false, picture, 10);
        if on {
            ui.painter().rect_stroke(picture, 10, egui::Stroke::new(2.5, self.accent), egui::StrokeKind::Outside);
            let at = picture.right_top() + vec2(-16.0, 16.0);
            ui.painter().circle_filled(at, 11.0, self.accent);
            ui.painter().text(at, Align2::CENTER_CENTER, CHECK, icon(14.0), BACKGROUND);
        }
        line(ui, picture.left_bottom() + vec2(0.0, 17.0), picture.width(), name, semibold(14.0), color);
        line(ui, picture.left_bottom() + vec2(0.0, 35.0), picture.width(), by, regular(12.5), soft());
        clicked
    }

    /// A button at a row's right; whether it's to be done. With `ask`, that takes a second tap.
    fn really(&mut self, ui: &Ui, row: Rect, what: &'static str, label: &str, ask: bool) -> bool {
        let sure = self.sure == Some(what);
        let label = if sure { "Sure?" } else { label };
        let width = 82.0;
        let clicked = pill(ui, row.right_center() - vec2(MARGIN + width, 0.0), width, None, label, if sure { self.accent } else { glass(0.12) }, ink()).0;
        // Any other tap takes it back.
        if clicked || (sure && ui.input(|i| i.pointer.any_click())) {
            self.sure = (clicked && ask && !sure).then_some(what);
        }
        if clicked {
            self.said = None;
        }
        clicked && (sure || !ask)
    }

    fn switch(&self, ui: &Ui, row: Rect, title: &str, on: bool) -> bool {
        let r = ui.interact(row, ui.scope_id().with(("switch", title)), egui::Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), on, title));
        let rect = Rect::from_center_size(row.right_center() - vec2(MARGIN + 24.0, 0.0), vec2(48.0, 28.0));
        let part = ui.ctx().animate_bool_with_time(r.id, on, self.settings.motion(0.15));
        ui.painter().rect_filled(rect, 14, glass(0.18));
        ui.painter().rect_filled(rect, 14, self.accent.gamma_multiply(part));
        ui.painter().circle_filled(pos2(rect.left() + 14.0 + 20.0 * part, rect.center().y), 11.0, Color32::WHITE);
        r.clicked()
    }

    fn accents(&mut self, ui: &mut Ui, title: &str, options: &[&str]) -> Option<usize> {
        let rect = words(ui, title, "", 0.0);
        let rect = under(ui, rect);
        let wide = rect.width() / options.len() as f32;
        let mut tapped = None;
        for (i, option) in options.iter().enumerate() {
            let at = pos2(rect.left() + wide * (i as f32 + 0.5), rect.center().y);
            let color = i.checked_sub(1).map_or(self.look.accent.unwrap_or(self.cover_accent), |i| settings::ACCENTS[i]);
            let (clicked, fill) = tap(ui, Rect::from_center_size(at, vec2(wide, TOUCH)), title, option, color);
            ui.painter().circle_filled(at, 14.0, fill);
            if i == 0 {
                ui.painter().text(at, Align2::CENTER_CENTER, DISC, icon(16.0), BACKGROUND);
            }
            if self.settings.get(ACCENT) == i {
                ui.painter().circle_stroke(at, 18.5, egui::Stroke::new(2.0, ink()));
            }
            if clicked {
                tapped = Some(i);
            }
        }
        tapped
    }

    /// Whether the account is signed in, and the way in or out.
    fn account(&mut self, ui: &mut Ui, s: &State) {
        let (_, about) = Row::Account.words();
        let (title, about) = if s.signed_in { ("Signed in with Google", about) } else { ("Not signed in", "Sign in to get your home feed, library and likes.") };
        let rect = words(ui, title, about, 0.0);
        let rect = under(ui, rect);
        let sure = self.sure == Some("sign out");
        let label = match (s.signing_in, s.signed_in, sure) {
            (true, ..) => "Signing in…",
            (_, false, _) => "Sign in with Google",
            (_, true, false) => "Sign out",
            (_, true, true) => "Really sign out?",
        };
        let clicked = pill(ui, rect.left_center(), rect.width(), Some(PERSON), label, glass(0.12), ink()).0;
        if sure && ui.input(|i| i.pointer.any_click()) {
            self.sure = None;
        }
        if clicked && !s.signing_in {
            match (s.signed_in, sure) {
                (true, false) => self.sure = Some("sign out"),
                // The next sign-in starts on its own channel.
                (signed_in, _) => {
                    self.settings.channel = None;
                    self.apply();
                    self.player.send(if signed_in { Cmd::SignOut } else { Cmd::SignIn });
                }
            }
        }
        // A sign-in that failed.
        if let Some(e) = s.error.as_ref().filter(|_| s.current().is_none()) {
            words(ui, "", e, 0.0);
        }
    }

    fn channels(&mut self, ui: &mut Ui, s: &mut State) {
        let (title, about) = Row::Channel.words();
        words(ui, title, about, 0.0);
        match &s.channels {
            None => {
                s.channels = Some(None);
                self.player.send(Cmd::Channels);
            }
            Some(None) => {
                let (_, rect) = ui.allocate_space(vec2(ui.available_width(), TOUCH));
                self.spinner(ui, rect.center());
            }
            Some(Some(Err(e))) => {
                let rect = words(ui, "", e, 100.0);
                if self.really(ui, rect, title, "Retry", false) {
                    self.player.send(Cmd::Channels);
                }
            }
            Some(Some(Ok((channels, now)))) => {
                for c in channels {
                    let rect = words(ui, &c.name, c.handle.as_deref().unwrap_or_default(), 40.0);
                    if c.page_id == *now {
                        ui.painter().text(rect.right_center() - vec2(24.0, 0.0), Align2::CENTER_CENTER, CHECK, icon(18.0), self.accent);
                    } else if tap(ui, rect, ("channel", &c.page_id), &c.name, ink()).0 {
                        self.settings.channel = Some(c.page_id.clone());
                        self.apply();
                    }
                }
            }
        }
    }
}

/// The rows of each category with all of these words in them or over them.
fn found(wanted: &str) -> Vec<(&'static str, Vec<Row>)> {
    let categories = GROUPS.iter().flat_map(|(_, c)| *c);
    let rows = categories.map(|c| {
        let has = |section: &str, row: &Row| {
            let (title, about) = row.words();
            let all = format!("{} {section} {title} {about}", c.title).to_lowercase();
            wanted.split_whitespace().all(|w| all.contains(w))
        };
        (c.title, c.sections.iter().flat_map(|(section, rows)| rows.iter().filter(move |r| has(section, r))).copied().collect::<Vec<_>>())
    });
    rows.filter(|(_, rows)| !rows.is_empty()).collect()
}

fn toggle(list: &mut Vec<String>, item: String) {
    match list.iter().position(|l| *l == item) {
        Some(i) => _ = list.remove(i),
        None => list.push(item),
    }
}

fn small_heading(ui: &mut Ui, title: &str) {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 42.0));
    line(ui, rect.left_bottom() + vec2(MARGIN + 6.0, -14.0), rect.width() - 2.0 * MARGIN, title, semibold(13.5), soft());
}

/// A thin line along the top of `row`, from `left` in.
fn divider(ui: &Ui, row: Rect, left: f32) {
    ui.painter().hline(row.left() + left..=row.right(), row.top(), egui::Stroke::new(1.0, glass(0.08)));
}

/// A row's title and what's under it, with `right` left free at its right; the whole row.
fn words(ui: &mut Ui, title: &str, about: &str, right: f32) -> Rect {
    let width = ui.available_width() - 2.0 * MARGIN - right;
    let title = Some(title).filter(|t| !t.is_empty()).map(|t| wrapped(ui, width, 2, t, semibold(15.5), ink()));
    let about = Some(about).filter(|a| !a.is_empty()).map(|a| wrapped(ui, width, 8, a, regular(13.0), soft()));
    let high = |g: &Option<std::sync::Arc<egui::Galley>>| g.as_ref().map_or(0.0, |g| g.size().y);
    let gap = if title.is_some() && about.is_some() { 3.0 } else { 0.0 };
    let text = high(&title) + gap + high(&about);
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), (text + 24.0).max(if right > 0.0 { 54.0 } else { 0.0 })));
    let mut at = pos2(rect.left() + MARGIN, rect.center().y - text / 2.0);
    for (galley, color) in [(title, ink()), (about, soft())] {
        if let Some(g) = galley {
            let next = at + vec2(0.0, g.size().y + gap);
            ui.painter().galley(at, g, color);
            at = next;
        }
    }
    rect
}

/// Room for a control under a row's words.
fn under(ui: &mut Ui, row: Rect) -> Rect {
    ui.allocate_space(vec2(row.width(), TOUCH + 8.0));
    Rect::from_min_size(row.left_bottom() + vec2(MARGIN, -4.0), vec2(row.width() - 2.0 * MARGIN, TOUCH))
}

/// "−", the option chosen and "+", their right middle at `at`.
fn step(ui: &Ui, at: Pos2, title: &str, options: &[&str], chosen: usize) -> Option<usize> {
    let rect = Rect::from_min_size(at - vec2(136.0, 20.0), vec2(136.0, 40.0));
    ui.painter().rect_filled(rect, 20, glass(0.09));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, options[chosen], semibold(15.0), ink());
    let mut tapped = None;
    for (more, x) in [(false, rect.left() + 22.0), (true, rect.right() - 22.0)] {
        let to = if more { Some(chosen + 1).filter(|i| *i < options.len()) } else { chosen.checked_sub(1) };
        let label = format!("{title}: {}", if more { "more" } else { "less" });
        let color = if to.is_some() { ink() } else { soft().gamma_multiply(0.4) };
        let (clicked, color) = tap(ui, Rect::from_center_size(pos2(x, rect.center().y), Vec2::splat(TOUCH)), "step", &label, color);
        let stroke = egui::Stroke::new(2.0, color);
        ui.painter().hline(x - 6.0..=x + 6.0, rect.center().y, stroke);
        if more {
            ui.painter().vline(x, rect.center().y - 6.0..=rect.center().y + 6.0, stroke);
        }
        if clicked {
            tapped = to;
        }
    }
    tapped
}

/// The equalizer's sliders, each with its gain over it and its frequency under it; whether
/// one was moved.
fn bands(ui: &mut Ui, gains: &mut eq::Gains, accent: Color32) -> bool {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 214.0));
    let rect = rect.shrink2(vec2(8.0, 0.0));
    let wide = rect.width() / gains.len() as f32;
    let mut moved = false;
    for (i, (gain, hz)) in gains.iter_mut().zip(eq::BANDS).enumerate() {
        let column = Rect::from_min_size(rect.min + vec2(wide * i as f32, 0.0), vec2(wide, rect.height() - 10.0));
        let track = Rect::from_x_y_ranges(column.x_range(), column.top() + 32.0..=column.bottom() - 32.0);
        let r = ui.interact(column, ui.scope_id().with(("band", i)), egui::Sense::click_and_drag());
        let was = *gain;
        if r.double_clicked() {
            *gain = 0.0;
        } else if let Some(at) = r.interact_pointer_pos().filter(|_| r.dragged()) {
            // By half a dB.
            *gain = (egui::remap_clamp(at.y, track.y_range(), eq::MAX_DB..=-eq::MAX_DB) * 2.0).round() / 2.0;
        }
        moved |= *gain != was;
        let name = if hz < 1000.0 { format!("{hz:.0}") } else { format!("{:.0}k", hz / 1000.0) };
        r.widget_info(|| egui::WidgetInfo::slider(true, f64::from(*gain), format!("{name} Hz")));
        let y = |db: f32| egui::remap(db, -eq::MAX_DB..=eq::MAX_DB, track.bottom()..=track.top());
        let bar = |from: f32, to: f32| Rect::from_x_y_ranges(track.center().x - 2.0..=track.center().x + 2.0, from.min(to)..=from.max(to));
        ui.painter().rect_filled(bar(track.top(), track.bottom()), 2, glass(0.14));
        ui.painter().rect_filled(bar(y(0.0), y(*gain)), 2, accent);
        ui.painter().circle_filled(pos2(track.center().x, y(*gain)), if r.dragged() { 11.0 } else { 9.0 }, Color32::WHITE);
        let label = if *gain == 0.0 { "0".into() } else { format!("{gain:+}") };
        ui.painter().text(pos2(track.center().x, column.top() + 8.0), Align2::CENTER_CENTER, label, regular(11.5), if *gain == 0.0 { soft() } else { ink() });
        ui.painter().text(pos2(track.center().x, column.bottom() - 8.0), Align2::CENTER_CENTER, name, regular(11.5), soft());
    }
    moved
}

/// Options one after another over as many lines as they take; which one was tapped.
fn flow(ui: &mut Ui, title: &str, options: &[&str], on: impl Fn(usize) -> bool) -> Option<usize> {
    if options.is_empty() {
        return None;
    }
    let (start, width) = (ui.cursor().min + vec2(MARGIN, -4.0), ui.available_width() - 2.0 * MARGIN);
    let (mut at, mut tapped) = (Vec2::ZERO, None);
    for (i, option) in options.iter().enumerate() {
        let color = if on(i) { BACKGROUND } else { ink() };
        let label = wrapped(ui, width - 26.0, 1, option, semibold(13.5), color);
        let size = vec2(label.size().x + 26.0, 34.0);
        if at.x > 0.0 && at.x + size.x > width {
            at = vec2(0.0, at.y + 42.0);
        }
        let rect = Rect::from_min_size(start + at, size);
        let (clicked, fill) = tap(ui, rect.expand(4.0), (title, i), option, if on(i) { ink() } else { glass(0.09) });
        ui.painter().rect_filled(rect, 10, fill);
        ui.painter().galley(rect.center() - label.size() / 2.0, label, color);
        at.x += size.x + 8.0;
        if clicked {
            tapped = Some(i);
        }
    }
    ui.allocate_space(vec2(ui.available_width(), at.y + 34.0 + 10.0));
    tapped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_has_its_place() {
        let rows: Vec<Row> = GROUPS.iter().flat_map(|(_, c)| *c).flat_map(|c| c.sections).flat_map(|(_, rows)| rows.iter().copied()).collect();
        for i in 0..ALL.len() {
            assert_eq!(rows.iter().filter(|r| **r == Set(i)).count(), 1, "{}", ALL[i].title);
        }
    }

    #[test]
    fn settings_are_found_by_their_words() {
        let titles = |wanted| found(wanted).iter().map(|(title, rows)| (*title, rows.len())).collect::<Vec<_>>();
        assert_eq!(titles("smart shuffle"), [("Playback", 1)]);
        assert_eq!(titles("country"), [("General", 1)]);
        assert!(titles("nothing at all like it").is_empty());
        // A category's name finds all of it.
        assert_eq!(titles("sound volume"), [("Sound", 2)]);
    }
}
