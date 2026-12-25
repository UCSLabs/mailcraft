// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Themes that are data (#1203): the ones MailCraft comes with, the owner's own, and bringing one
//! in from a file or saving one to a file.
//!
//! A theme file is read by [`mailcraft_model::theme_file`], which takes colours and nothing else.
//! What is taken is kept in `ui.json`, so no folder is watched and no file is read again later.
//! A command takes and answers a theme's contents, never a path: only the file the owner picks in
//! a dialog is read, and only where they say is one written, so an agent has no way to a file
//! through a theme.

use egui::Ui;
use mailcraft_model::theme_file::{EXTENSION, MAX_BYTES, MAX_THEMES, Part, Refused, ThemeFile};
use serde_json::{Value, json};

use crate::theme::{Themed, Tokens};
use crate::{MailApp, UiState, files};

/// What a file dialog for a theme is opened for.
pub const PURPOSE: &str = "theme";

/// The themes MailCraft comes with, in the format of a file. The colours are its own.
const BUILT_IN: [&str; 3] = [
    r##"{"mailcraftTheme": 1, "name": "Slate", "base": "dark", "colors": {
        "window": "#262B33", "panel": "#2C323B", "surface": "#333A45", "ribbon": "#3B4350",
        "text": "#E9ECF1", "textDim": "#BCC4D0", "border": "#4B5563"}}"##,
    r##"{"mailcraftTheme": 1, "name": "Parchment", "base": "light", "colors": {
        "window": "#EAE4D8", "panel": "#F1ECE2", "surface": "#FAF7F0", "ribbon": "#FDFBF6",
        "text": "#2B2620", "textDim": "#665D50", "border": "#D8CFBE", "accent": "#8A4B14"}}"##,
    r##"{"mailcraftTheme": 1, "name": "Harbour", "base": "light", "colors": {
        "titleBar": "#17435F", "window": "#ECF1F4", "panel": "#F5F8F9", "surface": "#FFFFFF",
        "ribbon": "#FFFFFF", "border": "#D5DEE4", "accent": "#17608A"}}"##,
];

/// The themes MailCraft comes with, read once.
pub fn built_in() -> &'static [ThemeFile] {
    static READ: std::sync::OnceLock<Vec<ThemeFile>> = std::sync::OnceLock::new();
    READ.get_or_init(|| BUILT_IN.iter().filter_map(|t| ThemeFile::parse(t.as_bytes()).ok()).collect())
}

/// Every theme there is: MailCraft's, then the owner's.
fn all(ui: &UiState) -> impl Iterator<Item = &ThemeFile> {
    built_in().iter().chain(&ui.themes)
}

fn find<'a>(ui: &'a UiState, name: &str) -> Option<&'a ThemeFile> {
    all(ui).find(|t| t.is_named(name))
}

/// The theme in use; none when it is one of the plain appearances ([`UiState::theme`]), as it is
/// when the name kept is of no theme there is.
pub fn in_use(ui: &UiState) -> Option<&ThemeFile> {
    if ui.theme_file.is_empty() { None } else { find(ui, &ui.theme_file) }
}

/// [`in_use`], as the window is drawn in it.
pub fn drawn(ui: &UiState) -> Option<Themed> {
    in_use(ui).map(Themed::from)
}

/// The owner's themes in `ui.json`. Someone may have edited that file: each theme is read as
/// strictly as from a file of its own, and one that isn't taken is left out, never the whole of
/// the settings.
pub mod kept {
    use super::{MAX_THEMES, ThemeFile, Value, built_in};

    pub fn serialize<S: serde::Serializer>(themes: &[ThemeFile], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(themes.iter().map(ThemeFile::to_value))
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<ThemeFile>, D::Error> {
        let value = <Value as serde::Deserialize>::deserialize(d)?;
        let mut themes: Vec<ThemeFile> = Vec::new();
        for theme in value.as_array().into_iter().flatten().filter_map(|t| ThemeFile::from_value(t).ok()) {
            if themes.len() < MAX_THEMES && !built_in().iter().chain(&themes).any(|t| t.is_named(theme.name())) {
                themes.push(theme);
            }
        }
        Ok(themes)
    }

    /// The name of the theme in use: anything but text reads as none.
    pub fn name<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
        let value = <Value as serde::Deserialize>::deserialize(d)?;
        Ok(value.as_str().unwrap_or_default().to_string())
    }
}

/// Why a theme wasn't taken, in the owner's language.
fn why(refused: Refused) -> String {
    let named = |text: &str, part: &str| crate::i18n::fmt(text, &[("part", part)]);
    match refused {
        Refused::TooLarge => tl!("A theme file is at most 16 KB.").into(),
        Refused::NotATheme => tl!("That file isn't a MailCraft theme.").into(),
        Refused::Newer => tl!("That theme was made for a newer version of MailCraft.").into(),
        Refused::Unknown => tl!("That theme has something in it that isn't a color setting, so it wasn't added.").into(),
        Refused::Name => tl!("A theme needs a name of 1 to 40 characters.").into(),
        Refused::Base => tl!("A theme's “base” is “light” or “dark”.").into(),
        Refused::Color(part) => named(tl!("The theme's “{part}” isn't a color written as #RRGGBB."), part),
        Refused::Background(part) => {
            named(tl!("The theme's “{part}” is too light or too dark for its base, so text on it would be hard to read."), part)
        }
    }
}

pub(crate) fn command(app: &mut MailApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    let name = || p.get("name").and_then(Value::as_str).ok_or_else(|| "`name` is a theme's name".to_string());
    let none = || tl!("There is no theme with that name.").to_string();
    Some(match id {
        "ui.themes" => {
            let using = in_use(&app.ui).map(|t| t.name().to_string());
            let list: Vec<Value> = all(&app.ui)
                .enumerate()
                .map(|(i, t)| json!({"name": t.name(), "base": if t.dark() { "dark" } else { "light" }, "builtIn": i < built_in().len()}))
                .collect();
            Ok(json!({"themes": list, "using": using}))
        }
        "ui.useTheme" => name().and_then(|name| {
            let theme = find(&app.ui, name).ok_or_else(none)?.name().to_string();
            app.ui.theme_file.clone_from(&theme);
            Ok(json!({"name": theme}))
        }),
        "ui.importTheme" => match p.get("theme") {
            Some(theme) => add(app, ThemeFile::from_value(theme)),
            None => Err("`theme` is the contents of a theme file".into()),
        },
        "ui.exportTheme" => named_or_in_use(app, p).map(|t| json!({"name": t.name(), "theme": t.to_value()})),
        "ui.removeTheme" => name().and_then(|name| {
            if built_in().iter().any(|t| t.is_named(name)) {
                return Err(tl!("A theme that comes with MailCraft can't be removed.").into());
            }
            let at = app.ui.themes.iter().position(|t| t.is_named(name)).ok_or_else(none)?;
            let gone = app.ui.themes.remove(at);
            if gone.is_named(&app.ui.theme_file) {
                app.ui.theme_file.clear();
            }
            Ok(json!({"removed": gone.name()}))
        }),
        _ => return None,
    })
}

/// Keep a theme that was read, in place of the owner's own of that name, and use it.
fn add(app: &mut MailApp, read: Result<ThemeFile, Refused>) -> Result<Value, String> {
    let theme = read.map_err(why)?;
    if built_in().iter().any(|t| t.is_named(theme.name())) {
        return Err(tl!("A theme that comes with MailCraft has that name. Give yours another one.").into());
    }
    let name = theme.name().to_string();
    let at = app.ui.themes.iter().position(|t| t.is_named(&name));
    if at.is_none() && app.ui.themes.len() >= MAX_THEMES {
        return Err(tl!("You have as many themes as MailCraft keeps. Remove one first.").into());
    }
    match at.and_then(|i| app.ui.themes.get_mut(i)) {
        Some(kept) => *kept = theme,
        None => app.ui.themes.push(theme),
    }
    let replaced = at.is_some();
    app.ui.theme_file.clone_from(&name);
    Ok(json!({"name": name, "replaced": replaced}))
}

fn named_or_in_use<'a>(app: &'a MailApp, p: &Value) -> Result<&'a ThemeFile, String> {
    match p.get("name") {
        Some(name) => name.as_str().and_then(|n| find(&app.ui, n)),
        None => in_use(&app.ui),
    }
    .ok_or_else(|| tl!("There is no theme with that name.").to_string())
}

/// Import and Export by hand: a file dialog, or in the browser its picker and a download.
pub(crate) fn intercept(app: &mut MailApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    match id {
        "ui.importTheme" if p.get("theme").is_none() => {
            files::open(app, PURPOSE);
            Some(Ok(json!({"pending": PURPOSE})))
        }
        "ui.exportTheme" if app.services.download.is_some() || app.services.file_dialog.is_some() => Some(export(app, p)),
        _ => None,
    }
}

fn export(app: &mut MailApp, p: &Value) -> Result<Value, String> {
    let theme = named_or_in_use(app, p)?;
    let bytes = serde_json::to_vec_pretty(&theme.to_value()).map_err(|_| tl!("The theme couldn't be saved.").to_string())?;
    // (A name safe on every system, as for every other file MailCraft names.)
    let name = mailcraft_engine::opening::export_name(theme.name(), EXTENSION);
    if let Some(save) = &app.services.download {
        save(&name, &bytes)?;
        app.status(crate::i18n::fmt(tl!("Downloaded {name}"), &[("name", &name)]));
        return Ok(json!({"name": name, "downloaded": true}));
    }
    files::ask(app, files::FileDialogRequest::Save { name }, files::AfterPick::Theme { bytes })
}

/// Write the theme to where the owner said.
pub(crate) fn save(app: &mut MailApp, path: &str, bytes: &[u8]) -> Result<Value, String> {
    write(path, bytes)?;
    let name = files::file_name(path);
    app.status(crate::i18n::fmt(tl!("Saved {name}"), &[("name", &name)]));
    Ok(json!({"name": name}))
}

/// Whole or not at all.
#[cfg(not(target_arch = "wasm32"))]
fn write(path: &str, bytes: &[u8]) -> Result<(), String> {
    mailcraft_engine::store::write_atomic(std::path::Path::new(path), bytes).map_err(|_| tl!("The theme couldn't be saved.").to_string())
}

/// The browser names no file on disk: it downloads the theme instead ([`export`]).
#[cfg(target_arch = "wasm32")]
fn write(_: &str, _: &[u8]) -> Result<(), String> {
    Err(tl!("The theme couldn't be saved.").to_string())
}

/// Take in the file the owner picked, or say why not.
pub(crate) fn picked(app: &mut MailApp, bytes: Result<Vec<u8>, String>) -> Result<Value, String> {
    let r = bytes.and_then(|bytes| add(app, ThemeFile::parse(&bytes)));
    app.theme_note = r.as_ref().err().cloned();
    match &r {
        Ok(v) => {
            let name = v.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            app.status(crate::i18n::fmt(tl!("Added the theme {name}"), &[("name", &name)]));
        }
        Err(e) => app.status(e.clone()),
    }
    r
}

/// The file at `path`, of at most [`MAX_BYTES`]: never more is read, whatever its size says.
pub(crate) fn read(path: &str) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let unread = || tl!("The theme file couldn't be read.").to_string();
    // (Looked at before it is opened: opening a pipe would wait for its other end.)
    if !std::fs::metadata(path).map_err(|_| unread())?.is_file() {
        return Err(unread());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).map_err(|_| unread())?.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|_| unread())?;
    if bytes.len() > MAX_BYTES { Err(why(Refused::TooLarge)) } else { Ok(bytes) }
}

/// The themes in the list of File › Options › General › Interface theme, after the appearances.
pub(crate) fn choices(app: &mut MailApp, ui: &mut Ui) {
    ui.separator();
    let using = in_use(&app.ui).map(|t| t.name().to_string());
    let names: Vec<String> = all(&app.ui).map(|t| t.name().to_string()).collect();
    for name in names {
        if ui.selectable_label(using.as_deref() == Some(name.as_str()), &name).clicked() {
            let _ = app.run("ui.useTheme", json!({"name": name}));
        }
    }
}

/// What can be done with themes, under that list.
pub(crate) fn options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let using = in_use(&app.ui).map(|theme| (theme.name().to_string(), built_in().contains(theme)));
    crate::rtl::line_wrapped(ui, |ui| {
        let import = ui
            .button(tl!("Import Theme…"))
            .on_hover_text(tl!("Add a theme from a file. A theme holds colors only, and MailCraft adjusts text so that it can be read on them."));
        app.hit.add("optionImportTheme", 0, import.rect);
        if import.clicked() {
            app.theme_note = None;
            let _ = app.run("ui.importTheme", json!({}));
        }
        if let Some((name, built_in)) = &using {
            if ui.button(tl!("Export Theme…")).on_hover_text(tl!("Save this theme to a file, to share it or to make your own from it.")).clicked() {
                let _ = app.run("ui.exportTheme", json!({"name": name}));
            }
            if !built_in && ui.button(tl!("Remove Theme")).clicked() {
                let _ = app.run("ui.removeTheme", json!({"name": name}));
            }
        }
    });
    if let Some(note) = &app.theme_note {
        ui.colored_label(t.red, note);
    }
}

/// Whether the theme in use has an accent of its own, which stands before the owner's choice.
pub(crate) fn sets_accent(ui: &UiState) -> bool {
    in_use(ui).is_some_and(|t| t.colors().get(Part::Accent).is_some())
}
