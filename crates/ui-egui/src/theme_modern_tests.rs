// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Modern Light and Modern Dark (#2220): the `ui.theme` values, `ui.json`, that only these two
//! have the card look, and that a change of language and theme at once keeps both faces.

use mailcraft_engine::Session;
use serde_json::{Value, json};

use crate::theme::{Accent, Appearance, DarkStyle, ThemeChoice, Tokens};
use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

fn app() -> MailApp {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    a.autosave = false;
    a.session.driver.set_auto_sync(false);
    a
}

/// The tokens the window is drawn with after a frame.
fn shown(a: &mut MailApp, ctx: &egui::Context) -> Tokens {
    ctx.run_ui(egui::RawInput::default(), |ui| a.logic(ui.ctx())).drop_without_applying_deltas();
    Tokens::get(ctx)
}

#[test]
fn the_two_are_chosen_kept_and_drawn_as_cards() {
    for (code, theme, label, dark) in
        [("modernLight", Appearance::ModernLight, "Modern Light", false), ("modernDark", Appearance::ModernDark, "Modern Dark", true)]
    {
        assert_eq!(theme.label(), label);
        assert!(Appearance::ALL.contains(&theme), "{label} is offered with the others");
        let mut a = app();
        assert_eq!(a.execute("ui.theme", json!({"value": code})).unwrap()["value"], code);
        a.execute("ui.accent", json!({"accent": "teal"})).unwrap();
        let saved: Value = serde_json::to_value(a.prefs()).unwrap();
        assert_eq!(saved["theme"], code);
        // The next start reads it back and draws it.
        let mut b = app();
        b.apply_prefs(serde_json::from_value(saved).unwrap());
        assert_eq!((b.ui.theme, b.ui.accent), (theme, Accent::Teal));
        let t = shown(&mut b, &egui::Context::default());
        assert!(b.card_look() && t.cards && t.dark == dark, "{label}");
        assert_eq!(t.accent, Accent::Teal.ink(dark, false, None).accent);
    }
    let mut a = app();
    for junk in ["modern", "modern light", "modernBlue"] {
        assert!(a.execute("ui.theme", json!({"value": junk})).is_err(), "{junk}");
    }
}

/// The system's theme chooses between Light and Dark: a look of its own is only ever chosen.
#[test]
fn the_other_themes_are_never_cards() {
    for appearance in Appearance::ALL {
        for (dark_style, high_contrast) in
            [(DarkStyle::Neutral, false), (DarkStyle::Neutral, true), (DarkStyle::Blue, false), (DarkStyle::Blue, true)]
        {
            let palette = ThemeChoice { appearance, dark_style, high_contrast, ..Default::default() }.palette();
            let modern = matches!(appearance, Appearance::ModernLight | Appearance::ModernDark);
            assert_eq!((palette.light.cards, palette.dark.cards), (modern, modern), "{}", appearance.label());
        }
    }
}

/// The window hidden (no frame drawn) while the language and the theme both change: the face for
/// the language's characters and Figtree are both there at the next frame.
#[test]
fn a_language_and_a_theme_changed_at_once_keep_both_faces() {
    let _language = crate::i18n::RestoreLanguage::hold();
    let ctx = egui::Context::default();
    let mut a = app();
    a.execute("ui.theme", json!({"value": "light"})).unwrap();
    shown(&mut a, &ctx);
    let has_japanese = crate::theme::cjk_face(&crate::theme::font_definitions(), crate::theme::Cjk::Japanese).is_some();
    for theme in ["modernLight", "light"] {
        a.execute("ui.language", json!({"language": "ja"})).unwrap();
        a.execute("ui.theme", json!({"value": theme})).unwrap();
        shown(&mut a, &ctx);
        ctx.run_ui(egui::RawInput::default(), |_| {}).drop_without_applying_deltas();
        assert_eq!(crate::theme::cjk_preferred(&ctx).is_some(), has_japanese, "{theme}: where this system has a Japanese face");
        let regular = ctx.fonts(|f| f.definitions().families[&egui::FontFamily::Proportional].clone());
        assert_eq!(regular.iter().any(|face| face.contains("Figtree")), theme == "modernLight", "{theme}: {regular:?}");
        a.execute("ui.language", json!({"language": "en"})).unwrap();
        shown(&mut a, &ctx);
        ctx.run_ui(egui::RawInput::default(), |_| {}).drop_without_applying_deltas();
    }
}

/// The card look's scroll bars are there while there is more than fits, not only under the pointer;
/// the other themes', and those that float as a Mac's do, stay egui's own, also after a change of theme.
#[test]
fn the_card_looks_scroll_bars_stay_in_view() {
    let own = egui::style::ScrollStyle::default();
    assert!(own.dormant_handle_opacity <= 0.0, "egui's are out of view until they are used");
    let ctx = egui::Context::default();
    let mut a = app();
    a.overlay_scroll_bars = false;
    for (theme, cards) in [("modernLight", true), ("light", false), ("modernDark", true), ("dark", false)] {
        a.execute("ui.theme", json!({"value": theme})).unwrap();
        shown(&mut a, &ctx);
        let bar = ctx.global_style().spacing.scroll;
        assert_eq!(bar.dormant_handle_opacity > 0.0, cards, "{theme}");
        assert!(cards || bar == own, "{theme}: as it was");
        assert!(bar.allocated_width() <= 0.0, "{theme}: it takes no room from what it scrolls");
    }
    let mut mac = app();
    mac.overlay_scroll_bars = true;
    mac.execute("ui.theme", json!({"value": "modernLight"})).unwrap();
    shown(&mut mac, &ctx);
    assert!(ctx.global_style().spacing.scroll == own);
}

/// What `add` paints in the theme `code` with the pointer at `pointer`, and the theme's tokens.
fn painted(code: &str, pointer: Option<egui::Pos2>, add: impl Fn(&mut egui::Ui)) -> (Tokens, Vec<egui::Shape>) {
    let mut a = app();
    a.execute("ui.theme", json!({"value": code})).unwrap();
    let ctx = egui::Context::default();
    shown(&mut a, &ctx);
    let mut shapes = Vec::new();
    for _ in 0..3 {
        let events = pointer.map(egui::Event::PointerMoved).into_iter().collect();
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| add(ui));
        shapes = std::mem::take(&mut out.shapes).into_iter().map(|s| s.shape).collect();
        out.drop_without_applying_deltas();
    }
    (Tokens::get(&ctx), shapes)
}

/// The fill of the rectangles in `shapes`, the see-through ones left out.
fn fills(shapes: &[egui::Shape]) -> Vec<egui::Color32> {
    let fill = |s: &egui::Shape| match s {
        egui::Shape::Rect(r) if r.fill.a() > 0 => Some(r.fill),
        _ => None,
    };
    shapes.iter().filter_map(fill).collect()
}

/// The chosen row of a menu has the colours of the chosen folder, its check mark too: in the
/// accent on the colour of selected text it was hard to read.
#[test]
fn a_menus_chosen_row_has_the_chosen_folders_colours() {
    for code in ["modernLight", "modernDark"] {
        let (t, shapes) = painted(code, None, |ui| {
            crate::widgets::menu_row(ui, true, egui::Button::new(("\u{2713}", "Date")).selected(true));
        });
        assert!(fills(&shapes).contains(&t.accent_soft), "{code}: {:?}", fills(&shapes));
        let inks: Vec<_> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Text(s) => Some(s.fallback_color),
                _ => None,
            })
            .collect();
        assert_eq!(inks, [t.accent_soft_text; 2], "{code}");
    }
}

/// A switch shows that the pointer is on it, whether it is on or off.
#[test]
fn a_switch_under_the_pointer_is_filled_otherwise() {
    for code in ["modernLight", "modernDark"] {
        for on in [false, true] {
            let at = std::cell::Cell::new(egui::Pos2::ZERO);
            let add = |ui: &mut egui::Ui| at.set(crate::widgets::switch(ui, on, "All day").rect.center());
            let (t, away) = painted(code, None, add);
            let (_, under) = painted(code, Some(at.get()), add);
            let want = if on { (t.accent, t.accent_text) } else { (t.pill_quiet, t.pressed) };
            assert!(fills(&away).contains(&want.0) && !fills(&away).contains(&want.1), "{code}, on {on}: {:?}", fills(&away));
            assert!(fills(&under).contains(&want.1), "{code}, on {on}: {:?}", fills(&under));
        }
    }
}
