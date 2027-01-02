// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The system's fallback faces are read when a letter needs them (#3547).

use std::path::PathBuf;

use egui::{Context, FontFamily, FontId};

use super::{EMOJI, PREFIX, Search, add, install_with, loaded};
use crate::theme::{FALLBACK_FONT_CAP, SystemFont, font_definitions_with};

/// Latin, Greek and Cyrillic.
const INTER: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
/// Georgian, which none of the bundled fonts has.
const GEORGIAN: &[u8] = include_bytes!("../../../assets/fonts/NotoSansGeorgian-Regular.ttf");

/// A fonts folder with a face of Latin letters, then a Georgian one; removed when dropped.
struct Fonts(PathBuf);

const GROUPS: &[&[&str]] = &[&["missing.ttf", "latin.ttf"], &["georgian.ttf"]];

impl Fonts {
    fn new(name: &str) -> Fonts {
        let dir = std::env::temp_dir().join(format!("mailcraft-fonts-when-needed-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("latin.ttf"), INTER).unwrap();
        std::fs::write(dir.join("georgian.ttf"), GEORGIAN).unwrap();
        Fonts(dir)
    }

    fn search(&self) -> Search<'static> {
        Search::new(std::slice::from_ref(&self.0), GROUPS, FALLBACK_FONT_CAP)
    }

    /// A window with the bundled fonts, its interface in the language of this name.
    fn window(&self, language: &str) -> Context {
        let ctx = Context::default();
        let mut fonts = font_definitions_with(&SystemFont::none());
        install_with(&ctx, &mut fonts, language, self.search());
        ctx.set_fonts(fonts);
        ctx
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn draw(ctx: &Context, text: &str) {
    ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.label(text);
    })
    .drop_without_applying_deltas();
}

fn has(ctx: &Context, c: char) -> bool {
    ctx.fonts_mut(|f| f.has_glyph(&FontId::proportional(12.0), c))
}

#[test]
fn a_face_is_read_when_a_letter_only_it_has_is_drawn() {
    let fonts = Fonts::new("drawn");
    let ctx = fonts.window("English");
    // What the other fonts have, marks that draw nothing and letters of nobody's need none.
    for text in ["Inbox", "Città, Größe, Привет", "\u{2764}\u{fe0f} \u{200d}\u{e000}"] {
        draw(&ctx, text);
        draw(&ctx, text);
        assert_eq!(loaded(&ctx), 0, "{text}");
    }
    let before = crate::fonts::generation(&ctx);
    assert!(!has(&ctx, 'ს'));
    draw(&ctx, "საქართველო");
    draw(&ctx, "საქართველო");
    assert_eq!(loaded(&ctx), 1);
    assert!(has(&ctx, 'ს'));
    assert_ne!(crate::fonts::generation(&ctx), before, "what is laid out is laid out again");
    // Behind every other font of every family, under the name of its place.
    ctx.fonts(|f| {
        for (family, names) in &f.definitions().families {
            assert_eq!(names.last().map(String::as_str), Some("SystemFallback1"), "{family:?}");
        }
    });
}

#[test]
fn a_letter_no_face_has_is_looked_for_once_and_stays_a_box() {
    let fonts = Fonts::new("nobody");
    let ctx = fonts.window("English");
    for _ in 0..3 {
        draw(&ctx, "斯洛文尼亚");
    }
    assert_eq!(loaded(&ctx), 0);
    draw(&ctx, "ს");
    draw(&ctx, "ს");
    assert_eq!(loaded(&ctx), 1, "the next letter is still looked for");
}

#[test]
fn the_faces_of_the_interfaces_language_are_there_from_the_first_frame() {
    let fonts = Fonts::new("language");
    let ctx = fonts.window("ქართული");
    draw(&ctx, "");
    assert_eq!(loaded(&ctx), 1);
    assert!(has(&ctx, 'ქ'));
}

/// Other parts of the program give egui its fonts anew: the faces are put back.
#[test]
fn the_faces_are_given_again_when_the_fonts_are_replaced() {
    let fonts = Fonts::new("again");
    let ctx = fonts.window("ქართული");
    draw(&ctx, "");
    ctx.set_fonts(font_definitions_with(&SystemFont::none()));
    draw(&ctx, "");
    draw(&ctx, "");
    assert_eq!(loaded(&ctx), 1);
}

/// Each letter is drawn in the first face that has it, whichever was read first: as when all of
/// them are there.
#[test]
fn a_letter_goes_to_the_first_face_that_has_it() {
    let fonts = Fonts::new("order");
    let mut search = fonts.search();
    let georgian = search.faces_for(&['ს'], &[]);
    assert_eq!(georgian.keys().copied().collect::<Vec<_>>(), [1], "the face before it is not kept");
    let latin = search.faces_for(&['д', 'ს'], &[1]);
    assert_eq!(latin.keys().copied().collect::<Vec<_>>(), [0]);
    let mut definitions = font_definitions_with(&SystemFont::none());
    assert!(add(&mut definitions, &georgian));
    assert!(add(&mut definitions, &latin));
    assert!(!add(&mut definitions, &latin));
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let names: Vec<&String> = definitions.families[&family].iter().filter(|n| n.starts_with(PREFIX)).collect();
        assert_eq!(names, ["SystemFallback0", "SystemFallback1"]);
    }
}

/// A face taken away since it was looked at is passed over, never a panic or an endless search.
#[test]
fn a_face_that_is_gone_is_passed_over() {
    let fonts = Fonts::new("gone");
    let mut search = fonts.search();
    assert_eq!(search.faces_for(&['ს'], &[]).len(), 1);
    std::fs::remove_file(fonts.0.join("latin.ttf")).unwrap();
    assert!(search.faces_for(&['д'], &[1]).is_empty());
}

/// Only the faces that draw the interface itself are read at the start (#3547).
#[test]
fn the_start_reads_no_emoji_and_no_message_fonts() {
    let system = SystemFont::load();
    assert!(!system.has_emoji());
    assert!(system.document_faces().is_empty());
}

/// The colour emoji face (JetBrains Mono stands in for it: it has a lightning bolt, and no heart) is
/// read when a sign it has, that the window's letters lack, is drawn; it goes in front of egui's
/// black-and-white emoji, and brings no fallback face along.
#[test]
fn the_colour_emoji_are_read_when_one_is_drawn() {
    let fonts = Fonts::new("emoji");
    std::fs::write(fonts.0.join("colour.ttf"), include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf")).unwrap();
    let ctx = Context::default();
    let mut definitions = font_definitions_with(&SystemFont::none());
    install_with(&ctx, &mut definitions, "English", fonts.search().with_emoji(&["missing.ttf", "Colour.ttf"]));
    ctx.set_fonts(definitions);
    // Letters, signs the window's own font has, and an emoji the colour face lacks: nothing is kept.
    for text in ["Inbox", "Città → €", "\u{2764}"] {
        draw(&ctx, text);
        draw(&ctx, text);
        assert_eq!(loaded(&ctx), 0, "{text}");
    }
    let before = crate::fonts::generation(&ctx);
    draw(&ctx, "\u{26a1}");
    draw(&ctx, "\u{26a1}");
    assert_eq!(loaded(&ctx), 1);
    assert_ne!(crate::fonts::generation(&ctx), before, "what is laid out is laid out again");
    ctx.fonts(|f| {
        for (family, names) in &f.definitions().families {
            let at = names.iter().position(|n| n == EMOJI).unwrap();
            assert_eq!(names[at + 1], "NotoEmoji-Regular", "{family:?}");
            assert!(!names.iter().any(|n| n.starts_with(PREFIX)), "{family:?}");
        }
    });
}

/// A letter only the face put in front for Chinese, Japanese or Korean had is looked for again once
/// that face is taken out (#3599 review), though the text it is in stays the same.
#[test]
fn a_letter_is_looked_for_again_when_the_face_that_had_it_goes() {
    use crate::theme::{Cjk, prefer_cjk};
    let fonts = Fonts::new("face-gone");
    let ctx = fonts.window("English");
    // (The Georgian face stands in for the Japanese one.)
    let face = std::sync::Arc::new(egui::FontData::from_static(GEORGIAN));
    let mut with = font_definitions_with(&SystemFont::none());
    assert!(prefer_cjk(&mut with, Some((Cjk::Japanese, &face))));
    ctx.set_fonts(with.clone());
    draw(&ctx, "ს");
    draw(&ctx, "ს");
    assert_eq!(loaded(&ctx), 0);
    assert!(has(&ctx, 'ს'));
    assert!(prefer_cjk(&mut with, None));
    ctx.set_fonts(with);
    for _ in 0..3 {
        draw(&ctx, "ს");
    }
    assert_eq!(loaded(&ctx), 1);
    assert!(has(&ctx, 'ს'));
}
