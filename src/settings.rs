//! What the listener chose in Settings, kept in a file by the options' names.

use std::path::PathBuf;

use egui::Color32;
use serde_json::{Value, json};

/// A setting: its name in the file, its options, and the one to start with.
pub struct Setting {
    key: &'static str,
    pub title: &'static str,
    pub options: &'static [&'static str],
    start: usize,
}

pub const ACCENT: usize = 0;
pub const BACKDROP: usize = 1;
pub const BRIGHTNESS: usize = 2;
pub const FONT: usize = 3;
pub const SIZE: usize = 4;
pub const TIMING: usize = 5;

pub const ALL: [Setting; 6] = [
    Setting { key: "accent", title: "Accent color", options: &["From the cover", "Red", "Orange", "Green", "Blue", "Purple", "Pink"], start: 0 },
    Setting { key: "background", title: "Background", options: &["Moving", "Still", "Plain"], start: 0 },
    Setting { key: "brightness", title: "Background brightness", options: &["Dark", "Normal", "Bright"], start: 1 },
    Setting { key: "font", title: "Font", options: &["Inter", "Figtree", "DM Sans"], start: 0 },
    Setting { key: "lyrics_size", title: "Text size", options: &["Small", "Medium", "Large"], start: 1 },
    Setting { key: "lyrics_timing", title: "Lines", options: &["Follow the song", "Plain text"], start: 0 },
];

/// The accents after "From the cover", light enough to read on the dark screens.
pub const ACCENTS: [Color32; 6] = [
    Color32::from_rgb(255, 48, 72),
    Color32::from_rgb(255, 149, 64),
    Color32::from_rgb(78, 205, 130),
    Color32::from_rgb(92, 160, 255),
    Color32::from_rgb(0xc9, 0xb6, 0xf2),
    Color32::from_rgb(255, 128, 184),
];

/// Aeri's own two looks: a name, its accent and its background.
pub const THEMES: [(&str, usize, usize); 2] = [("Aeri", 0, 0), ("Classic", 1, 2)];

/// The option chosen for each of `ALL`, by its place.
pub struct Settings([usize; ALL.len()]);

impl Settings {
    pub fn load() -> Self {
        let saved = file().and_then(|f| std::fs::read(f).ok());
        Self::read(&saved.and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or_default())
    }

    /// An option this version doesn't have is left at the one to start with.
    fn read(saved: &Value) -> Self {
        Self(ALL.map(|s| s.options.iter().position(|o| saved[s.key] == *o).unwrap_or(s.start)))
    }

    fn written(&self) -> Value {
        ALL.iter().zip(self.0).map(|(s, i)| (s.key.to_owned(), json!(s.options[i]))).collect::<serde_json::Map<_, _>>().into()
    }

    pub fn get(&self, setting: usize) -> usize {
        self.0[setting]
    }

    pub fn set(&mut self, setting: usize, option: usize) {
        self.0[setting] = option;
        let Some(file) = file() else { return };
        let saved = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, self.written().to_string()));
        if let Err(e) = saved {
            log::warn!("couldn't keep the settings: {e}");
        }
    }

    pub fn accent(&self) -> Option<Color32> {
        self.0[ACCENT].checked_sub(1).map(|i| ACCENTS[i])
    }
}

fn file() -> Option<PathBuf> {
    // Tests start afresh and leave the real file alone.
    if cfg!(test) {
        return None;
    }
    let folder = if cfg!(target_os = "ios") { "Library/Application Support" } else { ".ytm-mobile" };
    Some(std::env::home_dir()?.join(folder).join("settings.json"))
}

#[cfg(test)]
#[test]
fn settings_come_back_by_name() {
    assert_eq!(ACCENTS.len() + 1, ALL[ACCENT].options.len());
    let mut s = Settings::read(&Value::Null);
    s.set(FONT, 2);
    s.set(ACCENT, 1);
    let mut file = s.written();
    assert_eq!(Settings::read(&file).0, s.0);
    file["font"] = json!("Gone");
    file["accent"] = json!(7);
    assert_eq!(Settings::read(&file).0, Settings::read(&Value::Null).0);
    assert_eq!(Settings::read(&Value::Null).0, [0, 0, 1, 0, 1, 0]);
}
