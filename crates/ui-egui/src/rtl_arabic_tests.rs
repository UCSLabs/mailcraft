// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use mailcraft_i18n::Lang;

fn in_language<R>(lang: Lang, f: impl FnOnce() -> R) -> R {
    // Held so that the language is put back even when an assert fails (other tests run in the same process).
    let _language = crate::i18n::RestoreLanguage::hold();
    crate::i18n::set_current(lang);
    f()
}

#[test]
fn a_left_to_right_window_keeps_egui_s_layouts() {
    in_language(Lang::English, || {
        assert_eq!(leading_layout(Align::Center), Layout::left_to_right(Align::Center));
        assert_eq!(trailing_layout(Align::Min), Layout::right_to_left(Align::Min));
        assert_eq!(start_align(), Align::Min);
    });
}

#[test]
fn an_arabic_window_swaps_the_start_and_the_end() {
    in_language(Lang::Arabic, || {
        assert_eq!(leading_layout(Align::Center), Layout::right_to_left(Align::Center));
        assert_eq!(trailing_layout(Align::Min), Layout::left_to_right(Align::Min));
        assert_eq!(start_align(), Align::Max);
    });
}

#[test]
fn a_row_in_an_arabic_window_puts_its_first_item_at_the_right() {
    in_language(Lang::Arabic, || {
        let ctx = egui::Context::default();
        let mut first = egui::Rect::NOTHING;
        let mut second = egui::Rect::NOTHING;
        // The frame's output is not dropped with texture changes still unapplied (epaint panics).
        ctx.run_ui(egui::RawInput::default(), |ui| {
            line(ui, |ui| {
                first = ui.label("a").rect;
                second = ui.label("b").rect;
            });
        })
        .textures_delta
        .clear();
        assert!(first.min.x > second.min.x, "{first:?} {second:?}");
    });
}

#[test]
fn a_flip_reflects_a_row_about_its_middle_in_an_arabic_window_only() {
    let region = egui::Rect::from_min_max(egui::pos2(10.0, 0.0), egui::pos2(110.0, 20.0));
    let item = egui::Rect::from_min_max(egui::pos2(20.0, 2.0), egui::pos2(50.0, 18.0));
    in_language(Lang::English, || {
        let flip = Flip::new(region);
        assert!(!flip.on());
        assert_eq!(flip.rect(item), item);
        assert_eq!(flip.x(20.0), 20.0);
    });
    in_language(Lang::Arabic, || {
        let flip = Flip::new(region);
        assert!(flip.on());
        // 20 and 50 are 10 and 40 from the left edge; they stand as far from the right edge.
        assert_eq!(flip.rect(item), egui::Rect::from_min_max(egui::pos2(70.0, 2.0), egui::pos2(100.0, 18.0)));
        assert_eq!(flip.rect(flip.rect(item)), item);
        assert_eq!(flip.pos(egui::pos2(20.0, 5.0)), egui::pos2(100.0, 5.0));
    });
}
