// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Themes that are data (#1203): the commands, `ui.json`, a file picked and one saved, and what
//! the window shows.

use std::sync::mpsc;

use mailcraft_engine::Session;
use mailcraft_model::theme_file::{MAX_BYTES, MAX_THEMES, Part};
use serde_json::{Value, json};

use crate::theme::{Accent, Appearance, Tokens};
use crate::{MailApp, Services, UiState, themes};

const NOW: i64 = 1_791_993_600;

fn app() -> MailApp {
    app_with(Services::default())
}

fn app_with(services: Services) -> MailApp {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), services);
    a.autosave = false;
    a
}

/// An app whose file dialog answers with `path` at once.
fn app_picking(path: &std::path::Path) -> MailApp {
    let path = path.to_string_lossy().into_owned();
    app_with(Services {
        file_dialog: Some(Box::new(move |_| {
            let (tx, rx) = mpsc::channel();
            let _ = tx.send(Some(vec![path.clone()]));
            rx
        })),
        ..Services::default()
    })
}

fn theme(name: &str) -> Value {
    json!({"mailcraftTheme": 1, "name": name, "base": "dark", "colors": {"surface": "#203040", "accent": "#FFAA00"}})
}

fn shown(a: &mut MailApp, ctx: &egui::Context) -> Tokens {
    a.logic(ctx);
    Tokens::get(ctx)
}

#[test]
fn mailcrafts_own_themes_are_all_read() {
    let names: Vec<&str> = themes::built_in().iter().map(|t| t.name()).collect();
    assert_eq!(names, ["Warm Light", "Slate", "Parchment", "Harbour", "Forest", "Desert", "Ocean"]);
}

#[test]
fn a_pane_a_theme_doesnt_mention_follows_the_ones_it_does() {
    let mut a = app();
    let ctx = egui::Context::default();
    let two = json!({"mailcraftTheme": 1, "name": "Two", "base": "dark", "colors": {"window": "#262B33", "surface": "#333A45"}});
    a.execute("ui.importTheme", json!({"theme": two})).unwrap();
    let t = shown(&mut a, &ctx);
    assert_eq!((t.panel, t.ribbon), (t.canvas, t.surface));
}

#[test]
fn a_theme_is_added_used_and_removed() {
    let mut a = app();
    let ctx = egui::Context::default();
    a.execute("ui.theme", json!({"value": "light"})).unwrap();
    let light = shown(&mut a, &ctx);
    let r = a.execute("ui.importTheme", json!({"theme": theme("Night")})).unwrap();
    assert_eq!(r, json!({"name": "Night", "replaced": false}));
    let night = shown(&mut a, &ctx);
    assert!(night.dark && ctx.global_style().visuals.dark_mode);
    assert_eq!(night.surface, egui::Color32::from_rgb(0x20, 0x30, 0x40));
    // Another of that name, whatever its capitals, takes its place.
    assert_eq!(a.execute("ui.importTheme", json!({"theme": theme("NIGHT")})).unwrap()["replaced"], true);
    assert_eq!(a.ui.themes.len(), 1);
    assert_eq!(a.execute("ui.exportTheme", json!({})).unwrap()["theme"], theme("NIGHT"));
    let list = a.execute("ui.themes", json!({})).unwrap();
    assert_eq!((list["using"].as_str(), list["themes"].as_array().unwrap().len()), (Some("NIGHT"), 8));
    // A plain appearance takes its place, and the theme is still there to go back to.
    a.execute("ui.theme", json!({"value": "light"})).unwrap();
    assert_eq!(shown(&mut a, &ctx).surface, light.surface);
    a.execute("ui.useTheme", json!({"name": "night"})).unwrap();
    // Removing the one in use goes back to the appearance.
    a.execute("ui.removeTheme", json!({"name": "night"})).unwrap();
    assert!(a.ui.themes.is_empty() && a.ui.theme_file.is_empty());
    assert_eq!(shown(&mut a, &ctx).surface, light.surface);
}

#[test]
fn a_refused_theme_changes_nothing() {
    let mut a = app();
    a.execute("ui.importTheme", json!({"theme": theme("Night")})).unwrap();
    let before = serde_json::to_value(&a.ui).unwrap();
    let mut path = theme("Path");
    path["colors"]["image"] = json!("/etc/passwd");
    for (id, junk) in [
        ("ui.importTheme", json!({"theme": path})),
        ("ui.importTheme", json!({"theme": theme("slate")})),
        ("ui.importTheme", json!({"theme": "/etc/passwd"})),
        ("ui.importTheme", json!({"path": "/etc/passwd"})),
        ("ui.importTheme", json!({})),
        ("ui.useTheme", json!({"name": "Nowhere"})),
        ("ui.useTheme", json!({"name": ""})),
        ("ui.useTheme", json!({"name": 3})),
        ("ui.useTheme", json!(null)),
        ("ui.exportTheme", json!({"name": "Nowhere"})),
        ("ui.exportTheme", json!({"name": ["Night"]})),
        ("ui.removeTheme", json!({"name": "Slate"})),
        ("ui.removeTheme", json!({})),
    ] {
        assert!(a.execute(id, junk.clone()).is_err(), "{id} {junk}");
    }
    assert_eq!(serde_json::to_value(&a.ui).unwrap(), before);
}

/// An agent may show a theme there is; adding one or removing the owner's waits for their yes.
#[test]
fn an_agent_asks_before_it_changes_the_owners_themes() {
    use mailcraft_engine::agent::{Access, Class, access};
    for id in ["ui.themes", "ui.useTheme", "ui.exportTheme"] {
        assert_eq!(access(id), Some(Access::Safe), "{id}");
    }
    for id in ["ui.importTheme", "ui.removeTheme"] {
        assert_eq!(access(id), Some(Access::Owner(Class::Settings)), "{id}");
    }
}

#[test]
fn no_more_themes_are_kept_than_the_most() {
    let mut a = app();
    for i in 0..MAX_THEMES {
        a.execute("ui.importTheme", json!({"theme": theme(&format!("T{i}"))})).unwrap();
    }
    assert!(a.execute("ui.importTheme", json!({"theme": theme("One more")})).is_err());
    assert_eq!(a.execute("ui.importTheme", json!({"theme": theme("t0")})).unwrap()["replaced"], true);
}

#[test]
fn themes_are_saved_and_a_damaged_one_costs_nothing_else() {
    let mut a = app();
    a.execute("ui.importTheme", json!({"theme": theme("Night")})).unwrap();
    let back: UiState = serde_json::from_value(serde_json::to_value(&a.ui).unwrap()).unwrap();
    assert_eq!((&back.themes, back.theme_file.as_str()), (&a.ui.themes, "Night"));

    let mut bad = theme("Bad");
    bad["colors"]["surface"] = json!("#FFFFFF");
    let many: Vec<Value> = (0..200).map(|i| theme(&format!("T{i}"))).collect();
    for (kept, themes) in [
        (1, json!([bad, 5, null, theme("Night"), theme("night"), theme("Slate")])),
        (0, json!({"a": 1})),
        (0, json!("x")),
        (0, json!(null)),
        (MAX_THEMES, json!(many)),
    ] {
        let ui: UiState = serde_json::from_value(json!({"theme": "dark", "accent": "teal", "themeFile": "Bad", "themes": themes})).unwrap();
        assert_eq!((ui.themes.len(), ui.theme, ui.accent), (kept, Appearance::Dark, Accent::Teal));
        assert!(themes::in_use(&ui).is_none(), "a theme that isn't there is none");
    }
    for junk in [json!(5), json!(null), json!(["Night"])] {
        let ui: UiState = serde_json::from_value(json!({"theme": "dark", "themeFile": junk})).unwrap();
        assert_eq!((ui.theme, ui.theme_file.as_str()), (Appearance::Dark, ""));
    }
}

#[test]
fn a_theme_goes_out_to_a_file_and_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Night.mailcrafttheme");
    let mut a = app_picking(&path);
    a.execute("ui.importTheme", json!({"theme": theme("Night")})).unwrap();
    a.run("ui.exportTheme", json!({})).unwrap();
    a.execute("ui.removeTheme", json!({"name": "Night"})).unwrap();
    a.run("ui.importTheme", json!({})).unwrap();
    assert_eq!(themes::in_use(&a.ui).unwrap().to_value(), theme("Night"));
    assert_eq!(a.theme_note, None);
}

#[test]
fn a_file_that_is_not_a_theme_is_refused_and_said() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.mailcrafttheme");
    for (what, bytes) in [
        ("text", b"SECRET-CONTENT".to_vec()),
        ("too large", [theme("Night").to_string().into_bytes(), vec![b' '; MAX_BYTES]].concat()),
        ("empty", Vec::new()),
    ] {
        std::fs::write(&path, bytes).unwrap();
        let mut a = app_picking(&path);
        let _ = a.run("ui.importTheme", json!({}));
        let note = a.theme_note.clone().unwrap_or_default();
        assert!(!note.is_empty() && !note.contains("SECRET") && a.ui.themes.is_empty(), "{what}: {note}");
    }
    // Not a file at all, or one that is gone.
    for path in [dir.path().to_path_buf(), dir.path().join("gone")] {
        assert!(themes::read(&path.to_string_lossy()).is_err());
    }
    #[cfg(unix)]
    assert!(themes::read("/dev/zero").is_err());
}

#[test]
fn high_contrast_stands_before_a_theme() {
    let mut a = app();
    let ctx = egui::Context::default();
    a.execute("ui.useTheme", json!({"name": "Parchment"})).unwrap();
    a.execute("ui.highContrast", json!({"on": true})).unwrap();
    let t = shown(&mut a, &ctx);
    let plain = Tokens::build(false, Accent::Blue, true);
    assert!(t.high_contrast);
    assert_eq!((t.surface, t.text, t.canvas), (plain.surface, plain.text, plain.canvas));
}

#[test]
fn the_owners_accent_shows_in_a_theme_without_one() {
    let mut a = app();
    let ctx = egui::Context::default();
    a.execute("ui.useTheme", json!({"name": "Slate"})).unwrap();
    assert!(!themes::sets_accent(&a.ui));
    let blue = shown(&mut a, &ctx).accent;
    a.execute("ui.accent", json!({"accent": "teal"})).unwrap();
    assert_ne!(shown(&mut a, &ctx).accent, blue);
    a.execute("ui.useTheme", json!({"name": "Harbour"})).unwrap();
    assert!(themes::sets_accent(&a.ui));
}

/// The title bar and tabs take the theme's colour, and leave the window's tokens as they were.
#[test]
fn a_coloured_title_bar_is_drawn_and_put_back() {
    let mut w = crate::people_view::testing::window("view.mail");
    w.state_mut().execute("ui.useTheme", json!({"name": "Harbour"})).unwrap();
    let bar = themes::drawn(&w.state().ui).unwrap().color(Part::TitleBar).unwrap();
    w.run_steps(4);
    let t = Tokens::get(&w.ctx);
    assert!(t.title_band && t.title_bar == bar && t.surface == egui::Color32::WHITE);
    assert_ne!(t.text, egui::Color32::WHITE);
    assert_eq!(t.on_title().text, egui::Color32::WHITE);
}

#[test]
fn an_owner_creates_a_theme_directly() {
    let mut a = app();
    let made = json!({
        "mailcraftTheme": 1,
        "name": "My Theme",
        "base": "light",
        "colors": {
            "window": "#ECE6DA",
            "panel": "#F5EFE3",
            "surface": "#FFFDF8",
            "ribbon": "#FFFFFF",
            "accent": "#246B52"
        }
    });
    assert_eq!(a.execute("ui.importTheme", json!({"theme": made.clone()})).unwrap()["name"], "My Theme");
    assert_eq!(themes::in_use(&a.ui).unwrap().to_value(), made);
    let changed = json!({"mailcraftTheme": 1, "name": "My Theme", "base": "dark", "colors": {"accent": "#88CCAA"}});
    assert_eq!(a.execute("ui.importTheme", json!({"theme": changed})).unwrap()["replaced"], true);
}

/// The owner's accent over a theme's own, and the theme's back again.
#[test]
fn the_owners_accent_can_stand_before_a_themes() {
    let mut a = app();
    let ctx = egui::Context::default();
    a.execute("ui.useTheme", json!({"name": "Harbour"})).unwrap();
    a.execute("ui.accent", json!({"accent": "violet"})).unwrap();
    let own = shown(&mut a, &ctx).accent;
    a.execute("ui.ownAccent", json!({"on": true})).unwrap();
    let violet = shown(&mut a, &ctx).accent;
    assert_ne!(violet, own);
    a.execute("ui.accent", json!({"accent": "teal"})).unwrap();
    assert_ne!(shown(&mut a, &ctx).accent, violet);
    // The theme itself is as it was: what is exported has its own accent.
    assert_eq!(a.execute("ui.exportTheme", json!({})).unwrap()["theme"]["colors"]["accent"], "#17608A");
    a.execute("ui.ownAccent", json!({"on": false})).unwrap();
    assert_eq!(shown(&mut a, &ctx).accent, own);
}

/// The title bar follows the accent in every appearance and theme, and is plain in high contrast.
#[test]
fn the_title_bar_takes_the_accent_when_asked() {
    let mut a = app();
    let ctx = egui::Context::default();
    a.execute("ui.accentTitleBar", json!({"on": true})).unwrap();
    let looks = [("ui.theme", "value", "light"), ("ui.theme", "value", "classicLight"), ("ui.theme", "value", "dark")]
        .into_iter()
        .chain(themes::built_in().iter().map(|t| ("ui.useTheme", "name", t.name())));
    for (id, key, name) in looks {
        a.execute(id, json!({key: name})).unwrap();
        a.execute("ui.accent", json!({"accent": "teal"})).unwrap();
        a.execute("ui.ownAccent", json!({"on": true})).unwrap();
        let teal = shown(&mut a, &ctx);
        assert!(teal.title_band && teal.title_bar == teal.tab_strip && teal.title_bar != teal.canvas, "{name}");
        a.execute("ui.accent", json!({"accent": "violet"})).unwrap();
        assert_ne!(shown(&mut a, &ctx).title_bar, teal.title_bar, "{name}");
    }
    a.execute("ui.highContrast", json!({"on": true})).unwrap();
    assert!(!shown(&mut a, &ctx).title_band);
    a.execute("ui.highContrast", json!({"on": false})).unwrap();
    a.execute("ui.theme", json!({"value": "light"})).unwrap();
    a.execute("ui.accentTitleBar", json!({"on": false})).unwrap();
    let t = shown(&mut a, &ctx);
    assert!(!t.title_band && t.title_bar == t.canvas);
}

#[test]
fn the_accent_switches_are_saved_and_junk_changes_nothing() {
    let mut a = app();
    for id in ["ui.accentTitleBar", "ui.ownAccent"] {
        a.execute(id, json!({"on": true})).unwrap();
        for junk in [json!({}), json!({"on": "yes"}), json!({"on": 1}), json!(null)] {
            assert!(a.execute(id, junk).is_err());
        }
    }
    let saved = serde_json::to_value(&a.ui).unwrap();
    assert_eq!((&saved["accentTitleBar"], &saved["ownAccent"]), (&json!(true), &json!(true)));
    let back: UiState = serde_json::from_value(saved).unwrap();
    assert!(back.accent_title_bar && back.own_accent);
    let bad: UiState = serde_json::from_value(json!({"theme": "dark", "accentTitleBar": 7, "ownAccent": "x"})).unwrap();
    assert_eq!((bad.theme, bad.accent_title_bar, bad.own_accent), (Appearance::Dark, false, false));
}
