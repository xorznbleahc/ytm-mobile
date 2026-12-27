//! What the listener chose in Settings, kept in a file by the options' names. The settings,
//! their words and their categories are Aeri's (ytm-rs, GPL-3.0), as far as a phone has them.

use std::path::PathBuf;
use std::sync::Arc;

use egui::Color32;
use serde_json::{Value, json};

use crate::sound::eq;
use crate::themes::Theme;
use crate::yt::Track;

/// How a setting is changed.
#[derive(Clone, Copy, PartialEq)]
pub enum Control {
    /// Its options are "Off" and "On".
    Switch,
    /// One of a few, or of many in a row that swipes.
    Pick,
    /// Less and more, either side of the option chosen.
    Step,
    Colors,
}

/// A setting: its name in the file, its options, and the one to start with.
pub struct Setting {
    key: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub control: Control,
    pub options: &'static [&'static str],
    start: usize,
}

macro_rules! settings {
    ($($name:ident = $key:literal, $title:literal, $about:literal, $control:ident, $options:expr, $start:literal;)*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        enum Place { $($name),* }
        $(pub const $name: usize = Place::$name as usize;)*
        pub const ALL: &[Setting] = &[$(Setting { key: $key, title: $title, about: $about, control: Control::$control, options: $options, start: $start }),*];
    };
}

const ONOFF: &[&str] = &["Off", "On"];

settings! {
    AUTOPLAY = "autoplay", "Autoplay", "Keep playing similar songs when the queue ends.", Switch, ONOFF, 1;
    PICK_UP = "pick_up_queue", "Bring back the queue", "Open the app with the last queue, paused where you left it.", Switch, ONOFF, 1;
    RESUME = "resume_on_open", "Resume playback when the app opens", "Play the last song on from where you left it.", Switch, ONOFF, 0;
    UNPLAYED = "shuffle_unplayed_albums", "Shuffle only unplayed album tracks", "When you turn on shuffle during an album, only tracks that haven't started playing in this queue are shuffled next.", Switch, ONOFF, 0;
    SMART = "smart_shuffle", "Smart shuffle", "While shuffling, songs like the one playing are mixed in, one after every three. They go again when shuffle is switched off.", Switch, ONOFF, 0;
    AWAKE = "keep_screen_on", "Keep the screen on while music plays", "The phone doesn't lock by itself while a song plays and the app is open.", Switch, ONOFF, 0;

    GAPLESS = "gapless", "Gapless playback", "Play consecutive songs without a pause between them, for albums and live sets that run together.", Switch, ONOFF, 1;
    CROSSFADE = "crossfade", "Crossfade songs", "Blend the end of each song into the start of the next.", Switch, ONOFF, 0;
    CROSSFADE_LENGTH = "crossfade_length", "Crossfade length", "", Step, &["1 s", "2 s", "3 s", "4 s", "5 s", "6 s", "7 s", "8 s", "9 s", "10 s", "11 s", "12 s"], 4;
    CROSSFADE_STYLE = "crossfade_style", "Crossfade style", "Blend at a steady rate, ease into and out of the fade, or switch the bass near the middle.", Pick, &["Linear", "Smooth", "Bass swap"], 0;
    CROSSFADE_SKIPS = "crossfade_skips", "Crossfade when skipping", "Also fade into the next song when you skip ahead. Going back or picking a song still switches right away.", Switch, ONOFF, 0;
    SKIP_SILENCE = "skip_silence", "Skip silence at the end", "When a song goes quiet for a few seconds in its second half, go on to the next one. Skips long silent endings and the hidden tracks after them.", Switch, ONOFF, 0;

    LOUDNESS = "normalization", "Volume normalization", "Brings songs to one level: loud ones are turned down, quiet ones up. Loud is 3 dB above Normal, Quiet 5 dB below.", Pick, &["Off", "Loud", "Normal", "Quiet"], 2;
    PAUSE_FADE = "fade_pause", "Fade when pausing", "Turn the music down when you pause, and back up when you play again, over a fifth of a second.", Switch, ONOFF, 1;
    SPEED = "speed", "Speed", "", Step, &["0.5×", "0.75×", "0.9×", "1×", "1.1×", "1.25×", "1.5×", "1.75×", "2×"], 3;
    PITCH = "keep_pitch", "Keep the pitch", "Faster or slower without sounding higher or lower. Off, the pitch changes with the speed, like a record.", Switch, ONOFF, 1;
    TRANSPOSE = "transpose", "Transpose", "Higher or lower by semitones, at the same speed. 12 is an octave. Songs sped up with their pitch kept can't go as low.", Step, &["-12", "-11", "-10", "-9", "-8", "-7", "-6", "-5", "-4", "-3", "-2", "-1", "0", "+1", "+2", "+3", "+4", "+5", "+6", "+7", "+8", "+9", "+10", "+11", "+12"], 12;
    BASS = "bass_boost", "Bass boost", "Lifts the lows, on top of the equalizer.", Step, &["Off", "10%", "20%", "30%", "40%", "50%", "60%", "70%", "80%", "90%", "100%"], 0;
    REVERB = "reverb", "Reverb", "Songs sound as if played in a room or a hall.", Step, &["Off", "10%", "20%", "30%", "40%", "50%", "60%", "70%", "80%", "90%", "100%"], 0;
    ROOM = "reverb_room", "Room size", "", Pick, &["Room", "Hall", "Big hall"], 0;
    CROSSFEED = "crossfeed", "Headphone crossfeed", "Let each ear hear a little of the other side's bass, as from speakers in front of you, so songs panned hard to one side are easier on the ears over headphones.", Pick, &["Off", "Light", "Medium", "Strong"], 0;
    MONO = "mono", "Mono audio", "Play both channels in each ear: for one earbud, or hearing in one ear.", Switch, ONOFF, 0;
    BALANCE = "balance", "Balance", "Move the sound toward the left or right ear. It stays as loud overall: the side it moves toward gets louder as the other gets quieter.", Step, &["L 100", "L 90", "L 80", "L 70", "L 60", "L 50", "L 40", "L 30", "L 20", "L 10", "Center", "R 10", "R 20", "R 30", "R 40", "R 50", "R 60", "R 70", "R 80", "R 90", "R 100"], 10;

    EQUALIZER = "equalizer", "Equalizer", "Shape the sound from deep bass to treble.", Switch, ONOFF, 0;
    NO_CLIP = "eq_no_clip", "Prevent clipping", "Turn everything down by as much as the bands boost, so loud songs are less likely to crackle.", Switch, ONOFF, 1;

    HIGHLIGHT = "lyrics_timing", "Highlight", "", Pick, &["Word by word", "Whole lines", "Plain text"], 0;
    SIZE = "lyrics_size", "Text size", "", Pick, &["Small", "Medium", "Large"], 1;
    WEIGHT = "lyrics_weight", "Text weight", "", Pick, &["Regular", "Semibold", "Bold"], 2;
    LYRICS_FONT = "lyrics_font", "Lyrics font", "", Pick, &["App's font", "Inter", "Figtree", "DM Sans"], 0;
    WAVE = "lyrics_wave", "Letters rise as they're sung", "", Switch, ONOFF, 1;
    GLOW = "lyrics_glow", "Sung words glow", "", Switch, ONOFF, 1;
    DELAY = "lyrics_delay", "Lyrics timing", "In seconds. More brings the lyrics later, for Bluetooth speakers that play late.", Step, &["-1", "-0.9", "-0.8", "-0.7", "-0.6", "-0.5", "-0.4", "-0.3", "-0.2", "-0.1", "0", "+0.1", "+0.2", "+0.3", "+0.4", "+0.5", "+0.6", "+0.7", "+0.8", "+0.9", "+1"], 10;
    TRANSLATION = "lyrics_translation", "Translation", "Shown under each line. The lyrics are sent to Unison or Google to be translated.", Pick, &LANGUAGE_NAMES, 0;
    LATIN = "lyrics_latin", "Other alphabets in Latin letters", "", Pick, &["Off", "Under", "Instead"], 0;
    EXTRA_SIZE = "lyrics_extra_size", "Translation and Latin letters' size", "", Pick, &["Small", "Medium", "Large"], 1;
    FIRST = "lyrics_first", "Lyrics to show first", "Best takes the ones timed by word before the ones timed by line.", Pick, &["Best", "Unison", "LRCLIB", "YouTube"], 0;
    UNISON = "lyrics_unison", "Search Unison", "", Switch, ONOFF, 1;
    LRCLIB = "lyrics_lrclib", "Search LRCLIB", "", Switch, ONOFF, 1;
    YOUTUBE = "lyrics_youtube", "Search YouTube Music", "", Switch, ONOFF, 1;
    NETEASE = "lyrics_netease", "Search NetEase Cloud Music", "", Switch, ONOFF, 0;

    EXPLICIT = "hide_explicit", "Hide explicit songs", "Leave songs marked E out of lists, search, the queue and autoplay. Ones already playing finish.", Switch, ONOFF, 0;
    RESTRICTED = "restricted", "Restricted Mode", "YouTube leaves out songs and videos it finds mature.", Switch, ONOFF, 0;
    DISLIKE = "dislike_button", "Dislike button in the player", "", Switch, ONOFF, 1;
    DISLIKE_SKIPS = "dislike_skips", "Dislike skips to the next song", "Once YouTube Music has taken the dislike.", Switch, ONOFF, 0;

    PLAY_SONGS = "play_songs", "Play songs, not music videos", "An official music video plays as its song, the album recording, when YouTube Music has one: no intros, skits or video-only edits. Lists still show what they hold.", Switch, ONOFF, 1;
    SHOW_VIDEOS = "show_video", "Show music videos", "Music videos play as moving video, with their own sound and no lyrics. Turned off while songs play in their place, songs have no Song and Video switch in Now playing; music videos keep theirs.", Switch, ONOFF, 1;
    VIDEO_QUALITY = "video_quality", "Video quality", "Music videos play this sharp, or as close below it as the video comes. Sharper takes more data and battery.", Pick, &["360p", "480p", "720p", "1080p"], 2;
    SEARCH_NO_VIDEOS = "hide_search_videos", "Hide videos in search", "Only songs, albums, artists and playlists in search results.", Switch, ONOFF, 0;
    HOME_VIDEOS = "home_videos", "Show music videos on Home", "Include music video shelves and videos in your Home feed instead of hiding them.", Switch, ONOFF, 0;

    ACCENT = "accent", "Accent color", "", Colors, &["The theme's own", "Red", "Orange", "Green", "Blue", "Purple", "Pink"], 0;

    FONT = "font", "Font", "", Pick, &["Inter", "Figtree", "DM Sans"], 0;
    BACKDROP = "background", "Background", "", Pick, &["Moving", "Still", "Plain"], 0;
    DRIFT = "background_speed", "Background speed", "", Step, &["25%", "50%", "75%", "100%", "150%", "200%", "300%"], 3;
    BRIGHTNESS = "brightness", "Background brightness", "", Pick, &["Dark", "Normal", "Bright"], 1;
    DIM_BRIGHT = "dim_bright", "Dim bright covers", "Darkens the background when the album art is bright, so the lyrics and titles over it stay easy to read.", Switch, ONOFF, 1;
    HIDE_COVERS = "hide_covers", "Hide cover art", "Leave every cover as a plain tile and load none.", Switch, ONOFF, 0;
    MOTION = "animation_speed", "Animation speed", "How fast Now playing opens and its lists move.", Pick, &["Off", "Slow", "Normal", "Fast"], 2;
    TIME_LEFT = "time_left", "Show the time left", "At the end of the progress bar, in place of the song's length.", Switch, ONOFF, 0;

    START = "open_on", "Open on", "The page the app starts on.", Pick, &["Home", "Search", "Library"], 0;
    COUNTRY = "country", "Country", "Whose charts and suggestions YouTube Music shows. Automatic goes by your internet connection, as new releases always do.", Pick, &COUNTRY_NAMES, 0;
    HISTORY = "history", "Keep listening history", "Notes the songs you play. It stays on this phone and isn't sent anywhere.", Switch, ONOFF, 1;
}

/// How fast a song plays, by the option chosen.
pub const SPEEDS: [f32; 9] = [0.5, 0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];
/// The background's, of its own.
pub const DRIFTS: [f64; 7] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0];

/// How sharp music videos play, in lines.
pub const HEIGHTS: [u32; 4] = [360, 480, 720, 1080];

const LANGUAGE_NAMES: [&str; 13] = ["Off", "English", "Filipino", "Spanish", "Portuguese", "French", "German", "Italian", "Indonesian", "Vietnamese", "Japanese", "Korean", "Chinese"];
/// The languages after "Off", as translators call them.
pub const LANGUAGES: [&str; 12] = ["en", "tl", "es", "pt", "fr", "de", "it", "id", "vi", "ja", "ko", "zh-CN"];

/// Languages lyrics come in, for those left as they are.
pub const LYRICS_IN: [(&str, &str); 14] = [
    ("English", "en"),
    ("Filipino", "tl"),
    ("Spanish", "es"),
    ("Portuguese", "pt"),
    ("French", "fr"),
    ("German", "de"),
    ("Italian", "it"),
    ("Japanese", "ja"),
    ("Korean", "ko"),
    ("Chinese", "zh"),
    ("Russian", "ru"),
    ("Arabic", "ar"),
    ("Hindi", "hi"),
    ("Thai", "th"),
];

const COUNTRY_NAMES: [&str; 21] = ["Automatic", "United States", "Philippines", "United Kingdom", "Canada", "Australia", "India", "Indonesia", "Malaysia", "Singapore", "Thailand", "Vietnam", "Japan", "South Korea", "Taiwan", "Germany", "France", "Spain", "Italy", "Brazil", "Mexico"];
/// Those after "Automatic".
const COUNTRIES: [&str; 20] = ["US", "PH", "GB", "CA", "AU", "IN", "ID", "MY", "SG", "TH", "VN", "JP", "KR", "TW", "DE", "FR", "ES", "IT", "BR", "MX"];

/// The accents after "The theme's own", light enough to read on the dark screens.
pub const ACCENTS: [Color32; 6] = [
    Color32::from_rgb(255, 48, 72),
    Color32::from_rgb(255, 149, 64),
    Color32::from_rgb(78, 205, 130),
    Color32::from_rgb(92, 160, 255),
    Color32::from_rgb(0xc9, 0xb6, 0xf2),
    Color32::from_rgb(255, 128, 184),
];

/// Aeri's own two looks: a name, its accent, its background and its picture on the themes' site.
pub const THEMES: [(&str, usize, usize, &str); 2] = [("Aeri", 0, 0, "/media/a24fe5d60277aafd841ffd5dd8190483.webp"), ("Classic", 1, 2, "/media/79cbb60a3ee10c66f8819f59c3d601fb.webp")];

/// The option chosen for each of `ALL`, by its place, and the lists kept with them.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    chosen: [usize; ALL.len()],
    /// The equalizer's, in dB.
    pub bands: eq::Gains,
    /// By ID, with the name to show.
    pub hidden_artists: Vec<(String, String)>,
    pub hidden_songs: Vec<(String, String)>,
    /// Languages lyrics aren't put in Latin letters from, and not translated from.
    pub no_latin: Vec<String>,
    pub no_translation: Vec<String>,
    /// The channel picked in place of the sign-in's own: its page ID, or none for the
    /// Google account's.
    pub channel: Option<Option<String>>,
    /// A shared theme, whole, so it's there without the site; none for Aeri's own looks.
    pub theme: Option<Arc<Theme>>,
}

impl Settings {
    pub fn load() -> Self {
        Self::read(&kept("settings"))
    }

    /// An option this version doesn't have is left at the one to start with.
    fn read(saved: &Value) -> Self {
        let mut chosen = [0; ALL.len()];
        for (at, s) in chosen.iter_mut().zip(ALL) {
            *at = s.options.iter().position(|o| saved[s.key] == *o).unwrap_or(s.start);
        }
        let list = |key: &str| saved[key].as_array().cloned().unwrap_or_default();
        let named = |key: &str| list(key).iter().filter_map(|v| Some((v[0].as_str()?.to_owned(), v[1].as_str()?.to_owned()))).collect();
        let codes = |key: &str| list(key).iter().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        let bands = saved["eq_bands"].as_array();
        let band = |i: usize| bands.and_then(|b| b.get(i)?.as_f64()).map_or(0.0, |db| (db as f32).clamp(-eq::MAX_DB, eq::MAX_DB));
        Self {
            chosen,
            bands: std::array::from_fn(band),
            hidden_artists: named("hidden_artists"),
            hidden_songs: named("hidden_songs"),
            no_latin: codes("lyrics_no_latin"),
            no_translation: codes("lyrics_no_translation"),
            channel: saved["channel"].as_str().map(|id| Some(id.to_owned()).filter(|id| !id.is_empty())),
            theme: Theme::read(&saved["theme"]).map(Arc::new),
        }
    }

    fn written(&self) -> Value {
        let mut v: serde_json::Map<_, _> = ALL.iter().zip(self.chosen).map(|(s, i)| (s.key.to_owned(), json!(s.options[i]))).collect();
        for (key, list) in [("hidden_artists", &self.hidden_artists), ("hidden_songs", &self.hidden_songs)] {
            v.insert(key.into(), json!(list));
        }
        for (key, list) in [("lyrics_no_latin", &self.no_latin), ("lyrics_no_translation", &self.no_translation)] {
            v.insert(key.into(), json!(list));
        }
        v.insert("eq_bands".into(), json!(self.bands));
        if let Some(channel) = &self.channel {
            v.insert("channel".into(), json!(channel.as_deref().unwrap_or_default()));
        }
        if let Some(theme) = &self.theme {
            v.insert("theme".into(), theme.written());
        }
        v.into()
    }

    pub fn get(&self, setting: usize) -> usize {
        self.chosen[setting]
    }

    pub fn on(&self, setting: usize) -> bool {
        self.chosen[setting] == 1
    }

    /// `save` keeps it.
    pub fn set(&mut self, setting: usize, option: usize) {
        self.chosen[setting] = option;
    }

    pub fn save(&self) {
        keep("settings", &self.written());
    }

    /// As text to keep elsewhere. The channel stays: it's this phone's sign-in's.
    pub fn export(&self) -> String {
        format!("{:#}", Self { channel: None, ..self.clone() }.written())
    }

    /// What `export` gave, if that's what this is.
    pub fn import(&self, text: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(text.trim()).ok()?;
        ALL.iter().any(|s| v[s.key].is_string()).then(|| Self { channel: self.channel.clone(), ..Self::read(&v) })
    }

    /// Every setting as it started; what's hidden and the channel stay.
    pub fn reset(&mut self) {
        self.chosen = Self::read(&Value::Null).chosen;
        self.bands = Default::default();
        self.theme = None;
        self.no_latin.clear();
        self.no_translation.clear();
    }

    pub fn accent(&self) -> Option<Color32> {
        self.get(ACCENT).checked_sub(1).map(|i| ACCENTS[i])
    }

    /// None for wherever the phone is.
    pub fn country(&self) -> Option<&'static str> {
        self.get(COUNTRY).checked_sub(1).map(|i| COUNTRIES[i])
    }

    /// Seconds later the lyrics come.
    pub fn delay(&self) -> f64 {
        (self.get(DELAY) as f64 - 10.0) / 10.0
    }

    /// How long an animation of so many seconds takes.
    pub fn motion(&self, seconds: f32) -> f32 {
        seconds * [0.0, 2.0, 1.0, 0.5][self.get(MOTION)]
    }

    /// Whether this song is left out of what's listed and played.
    pub fn hides(&self, t: &Track) -> bool {
        (t.explicit && self.on(EXPLICIT)) || self.hidden_songs.iter().any(|(id, _)| *id == t.id) || t.artist_id.as_ref().is_some_and(|id| self.hides_artist(id))
    }

    pub fn hides_artist(&self, id: &str) -> bool {
        self.hidden_artists.iter().any(|(hidden, _)| hidden == id)
    }

    /// What decides which songs show.
    pub fn same_songs(&self, other: &Self) -> bool {
        let what = |s: &Self| (s.get(EXPLICIT), s.get(RESTRICTED), s.get(COUNTRY), s.get(HOME_VIDEOS));
        what(self) == what(other) && self.hidden_artists == other.hidden_artists && self.hidden_songs == other.hidden_songs
    }
}

fn file(name: &str) -> Option<PathBuf> {
    // Tests start afresh and leave the real files alone.
    if cfg!(test) {
        return None;
    }
    let folder = if cfg!(target_os = "ios") { "Library/Application Support" } else { ".ytm-mobile" };
    Some(std::env::home_dir()?.join(folder).join(name).with_extension("json"))
}

/// What `keep` wrote under this name; null when there's none.
pub fn kept(name: &str) -> Value {
    file(name).and_then(|f| std::fs::read(f).ok()).and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or_default()
}

pub fn keep(name: &str, what: &Value) {
    let Some(file) = file(name) else { return };
    let saved = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, what.to_string()));
    if let Err(e) = saved {
        log::warn!("couldn't keep the {name}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_back_by_name() {
        assert_eq!([ACCENTS.len() + 1, LANGUAGES.len() + 1, COUNTRIES.len() + 1, SPEEDS.len(), DRIFTS.len(), 21], [ACCENT, TRANSLATION, COUNTRY, SPEED, DRIFT, DELAY].map(|s| ALL[s].options.len()));
        assert!(ALL.iter().all(|s| s.start < s.options.len() && (s.control == Control::Switch) == (s.options == ONOFF)));
        let new = Settings::read(&Value::Null);
        assert!(new.delay() == 0.0 && SPEEDS[new.get(SPEED)] == 1.0 && DRIFTS[new.get(DRIFT)] == 1.0 && new.country().is_none());
        let mut s = new.clone();
        s.set(FONT, 2);
        s.set(ACCENT, 1);
        s.hidden_artists.push(("UC1".into(), "Someone".into()));
        s.no_latin.push("ja".into());
        s.bands[1] = -4.5;
        s.channel = Some(None);
        s.theme = Theme::read(&json!({ "slug": "nord", "name": "Nord", "body": { "accent": "#8fbcbb" } })).map(Arc::new);
        assert!(s.theme.is_some());
        let mut file = s.written();
        assert_eq!(Settings::read(&file), s);
        file["font"] = json!("Gone");
        file["accent"] = json!(7);
        assert_eq!(Settings::read(&file).chosen, new.chosen);
        file["eq_bands"] = json!([99, "x"]);
        assert_eq!(Settings::read(&file).bands[..3], [eq::MAX_DB, 0.0, 0.0]);
        // What versions before this one wrote.
        let old = Settings::read(&json!({"lyrics_timing": "Plain text", "lyrics_delay": "+0.2"}));
        assert!(old.get(HIGHLIGHT) == 2 && old.delay() == 0.2);
    }

    #[test]
    fn settings_travel_as_text() {
        let mut s = Settings::read(&Value::Null);
        s.set(SPEED, 5);
        s.channel = Some(Some("900".into()));
        let there = Settings::read(&Value::Null).import(&s.export()).unwrap();
        assert!(there.get(SPEED) == 5 && there.channel.is_none());
        assert!(["", "hello", "{}", "[1]"].iter().all(|t| s.import(t).is_none()));
    }

    #[test]
    fn hides_what_it_should() {
        let mut s = Settings::read(&Value::Null);
        let t = Track { id: "a".into(), explicit: true, artist_id: Some("UC1".into()), ..Default::default() };
        assert!(!s.hides(&t));
        s.set(EXPLICIT, 1);
        assert!(s.hides(&t) && !s.hides(&Track::default()));
        s.set(EXPLICIT, 0);
        s.hidden_artists.push(("UC1".into(), String::new()));
        assert!(s.hides(&t));
    }
}
