// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A theme as data (#1203): a name, whether it is light or dark, and a few colours.
//!
//! A theme file comes from anywhere, so it is read as hostile. It is a small JSON object with
//! the fields below and no others: nothing in it is a path, an address, a font, a picture or
//! anything that runs, so there is nothing to fetch, open or start. A file with anything else in
//! it is refused whole, and what is refused is said without repeating what the file holds.
//!
//! ```json
//! {"mailcraftTheme": 1, "name": "Slate", "base": "dark", "colors": {"window": "#23282F"}}
//! ```
//!
//! A [`ThemeFile`] only comes from [`ThemeFile::parse`] or [`ThemeFile::from_value`], so one that
//! exists has passed every check here, the backgrounds' ([`Refused::Background`]) among them. The
//! text drawn on them is the front end's to fit.

use serde_json::{Map, Value, json};

use crate::Rgb;

/// The most a theme file may hold, in bytes: many times what every colour takes.
pub const MAX_BYTES: usize = 16 * 1024;
/// The longest name, in characters.
pub const MAX_NAME: usize = 40;
/// The most themes an owner keeps.
pub const MAX_THEMES: usize = 50;
/// The version of the format this program reads and writes.
pub const VERSION: u64 = 1;
/// The extension a theme is saved with (any is read).
pub const EXTENSION: &str = "mailcrafttheme";

/// The lightest a dark theme's background may be, and the darkest a light one's, as relative
/// luminance (WCAG 2). Within them black or white text has 7:1 to spare on every background, so
/// that the theme's dimmed text, accent and washes can all be fitted.
pub const DARK_MOST: f32 = 0.09;
pub const LIGHT_LEAST: f32 = 0.45;

/// What a theme can colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The window itself: the module bar, the status bar, what shows between the panes.
    Window,
    /// The title bar and the row of tabs under it. Any colour: what is on it is black or white.
    TitleBar,
    /// The folder pane.
    Panel,
    /// The message list, the reading pane, the calendar.
    Surface,
    /// The ribbon and the menus.
    Ribbon,
    Ink,
    DimInk,
    Border,
    Accent,
    /// A selected row.
    Selection,
    /// A flagged row.
    Flagged,
}

impl Part {
    pub const COUNT: usize = 11;
    /// In the order they are written.
    pub const ALL: [Part; Part::COUNT] = [
        Part::Window,
        Part::TitleBar,
        Part::Panel,
        Part::Surface,
        Part::Ribbon,
        Part::Ink,
        Part::DimInk,
        Part::Border,
        Part::Accent,
        Part::Selection,
        Part::Flagged,
    ];

    /// Its key in the file.
    pub fn key(self) -> &'static str {
        match self {
            Part::Window => "window",
            Part::TitleBar => "titleBar",
            Part::Panel => "panel",
            Part::Surface => "surface",
            Part::Ribbon => "ribbon",
            Part::Ink => "text",
            Part::DimInk => "textDim",
            Part::Border => "border",
            Part::Accent => "accent",
            Part::Selection => "selection",
            Part::Flagged => "flagged",
        }
    }

    fn from_key(key: &str) -> Option<Part> {
        Part::ALL.into_iter().find(|p| p.key() == key)
    }

    /// Whether the theme's text is drawn on it, so that it must suit the theme's base.
    fn is_background(self) -> bool {
        matches!(self, Part::Window | Part::Panel | Part::Surface | Part::Ribbon)
    }
}

/// The colours a theme sets; one it leaves out is its base's, or worked out from the others.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Colors([Option<Rgb>; Part::COUNT]);

impl Colors {
    pub fn get(&self, part: Part) -> Option<Rgb> {
        self.0.get(part as usize).copied().flatten()
    }

    /// Leave `part` to what the others make of it.
    pub fn clear(&mut self, part: Part) {
        if let Some(slot) = self.0.get_mut(part as usize) {
            *slot = None;
        }
    }

    fn set(&mut self, part: Part, color: Rgb) {
        if let Some(slot) = self.0.get_mut(part as usize) {
            *slot = Some(color);
        }
    }
}

/// Why a theme isn't taken. None of them holds anything of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("a theme file is at most 16 KB")]
    TooLarge,
    #[error("the file isn't a MailCraft theme")]
    NotATheme,
    #[error("the theme was made for a newer version of MailCraft")]
    Newer,
    #[error("the theme has something in it that isn't a color setting")]
    Unknown,
    #[error("a theme needs a name of 1 to 40 characters")]
    Name,
    #[error("the theme's `base` is light or dark")]
    Base,
    #[error("the theme's `{0}` isn't a color written as #RRGGBB")]
    Color(&'static str),
    #[error("the theme's `{0}` is too light or too dark for its base, so text on it would be hard to read")]
    Background(&'static str),
}

/// A theme that has passed every check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeFile {
    name: String,
    dark: bool,
    colors: Colors,
}

impl ThemeFile {
    /// A theme from a file's bytes.
    pub fn parse(bytes: &[u8]) -> Result<ThemeFile, Refused> {
        if bytes.len() > MAX_BYTES {
            return Err(Refused::TooLarge);
        }
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        // (serde_json stops at 128 levels of nesting, so a deep file is an error, not a crash.)
        let value: Value = serde_json::from_slice(bytes).map_err(|_| Refused::NotATheme)?;
        ThemeFile::from_value(&value)
    }

    /// A theme from JSON already read: a command's params, or the settings.
    pub fn from_value(value: &Value) -> Result<ThemeFile, Refused> {
        let file = value.as_object().ok_or(Refused::NotATheme)?;
        match file.get("mailcraftTheme").and_then(Value::as_u64) {
            Some(VERSION) => {}
            Some(n) if n > VERSION => return Err(Refused::Newer),
            _ => return Err(Refused::NotATheme),
        }
        if file.keys().any(|k| !matches!(k.as_str(), "mailcraftTheme" | "name" | "base" | "colors")) {
            return Err(Refused::Unknown);
        }
        let name = file.get("name").and_then(Value::as_str).and_then(name).ok_or(Refused::Name)?;
        let dark = match file.get("base").and_then(Value::as_str) {
            Some("dark") => true,
            Some("light") => false,
            _ => return Err(Refused::Base),
        };
        let mut colors = Colors::default();
        for (key, value) in file.get("colors").and_then(Value::as_object).ok_or(Refused::NotATheme)? {
            let part = Part::from_key(key).ok_or(Refused::Unknown)?;
            let color = value.as_str().and_then(color).ok_or(Refused::Color(part.key()))?;
            let light = luminance(color);
            if part.is_background() && if dark { light > DARK_MOST } else { light < LIGHT_LEAST } {
                return Err(Refused::Background(part.key()));
            }
            colors.set(part, color);
        }
        Ok(ThemeFile { name, dark, colors })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The same theme under the first of "name 2", "name 3" and so on that isn't `taken`, the
    /// name cut where the number needs the room. None when a thousand of them are.
    pub fn renamed(&self, taken: impl Fn(&str) -> bool) -> Option<ThemeFile> {
        (2..1000).find_map(|n| {
            let number = format!(" {n}");
            let start: String = self.name.chars().take(MAX_NAME.saturating_sub(number.len())).collect();
            let name = name(&format!("{}{number}", start.trim_end()))?;
            (!taken(&name)).then(|| ThemeFile { name, ..self.clone() })
        })
    }

    /// Whether it is a dark theme.
    pub fn dark(&self) -> bool {
        self.dark
    }

    pub fn colors(&self) -> &Colors {
        &self.colors
    }

    /// Whether `name` is this theme's, whatever its capitals.
    pub fn is_named(&self, name: &str) -> bool {
        self.name.to_lowercase() == name.trim().to_lowercase()
    }

    /// As it is written, to a file or into the settings.
    pub fn to_value(&self) -> Value {
        let colors: Map<String, Value> =
            Part::ALL.into_iter().filter_map(|p| Some((p.key().to_string(), Value::String(self.colors.get(p)?.hex())))).collect();
        json!({"mailcraftTheme": VERSION, "name": self.name, "base": if self.dark { "dark" } else { "light" }, "colors": colors})
    }
}

/// A name as it is kept: one line, without characters that show nothing or turn the text round.
/// One that is too long is refused rather than cut.
fn name(text: &str) -> Option<String> {
    if text.chars().count() > MAX_NAME {
        return None;
    }
    mailcraft_names::incoming(text, MAX_NAME)
}

/// `#RRGGBB` and nothing else.
fn color(text: &str) -> Option<Rgb> {
    let digits = text.strip_prefix('#')?;
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit())).then(|| Rgb::parse(digits)).flatten()
}

/// Relative luminance, 0 (black) to 1 (white), as WCAG 2 has it.
pub fn luminance(c: Rgb) -> f32 {
    let channel = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(c.0) + 0.7152 * channel(c.1) + 0.0722 * channel(c.2)
}
