// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The font and size for new mail a message being written starts in (#2528): typing takes them
//! where the text has none of its own, and the message's own chosen with nothing selected lets go.

use super::*;

fn look() -> BaseLook {
    BaseLook { font: Font::parse("Fira Sans"), size: Some(14) }
}

fn body(text: &str) -> RichBody {
    let mut b = RichBody::from_plain(text);
    b.set_base(look());
    b.select(b.text().len(), b.text().len()).unwrap();
    b
}

#[test]
fn typing_takes_it_where_the_text_has_none() {
    let mut b = body("");
    b.type_text("hi").unwrap();
    assert!(b.text().all(0, 2, |s| s.font == look().font && s.size == Some(14)).unwrap());
}

#[test]
fn text_with_a_font_of_its_own_keeps_it() {
    let mut b = body("abc");
    b.select(0, 3).unwrap();
    b.format(Format::Font(Font::parse("Georgia"))).unwrap();
    b.select(3, 3).unwrap();
    b.type_text("d").unwrap();
    let s = b.text().style_at(4);
    assert_eq!((s.font, s.size), (Font::parse("Georgia"), Some(14)), "its own font, the size for new mail");
}

#[test]
fn a_size_out_of_range_is_kept_in_range() {
    let mut b = RichBody::default();
    b.set_base(BaseLook { font: None, size: Some(200) });
    assert_eq!(b.base().size, Some(MAX_SIZE));
    b.set_base(BaseLook { font: None, size: Some(1) });
    assert_eq!(b.typing_style().size, Some(MIN_SIZE));
}

#[test]
fn it_is_kept_with_the_body_and_read_leniently() {
    let b = body("x");
    let saved = serde_json::to_value(&b).unwrap();
    let back: RichBody = serde_json::from_value(saved).unwrap();
    assert_eq!(back.base(), &look());
    // Without one, nothing is written for it.
    let plain = serde_json::to_value(RichBody::from_plain("x")).unwrap();
    assert!(plain.get("base").is_none(), "{plain}");
    // A damaged one is none, and the text still reads.
    let damaged = serde_json::json!({"text": {"paragraphs": [{"runs": [{"text": "kept"}]}]}, "base": {"font": 7, "size": "x"}});
    let back: RichBody = serde_json::from_value(damaged).unwrap();
    assert!(back.base().is_none());
    for junk in [serde_json::json!("junk"), serde_json::json!(5), serde_json::json!([1, 2])] {
        let damaged = serde_json::json!({"text": {"paragraphs": [{"runs": [{"text": "kept"}]}]}, "base": junk});
        let back: RichBody = serde_json::from_value(damaged).unwrap();
        assert!(back.base().is_none() && back.plain() == "kept");
    }
}

#[test]
fn plain_text_pasted_takes_what_typing_would() {
    let b = body("");
    let pasted = b.in_base(RichText::from_plain("one\ntwo"));
    assert!(pasted.all(0, pasted.len(), |s| s.font == look().font && s.size == Some(14)).unwrap());
    // Beside text of a size of its own, the size there, as typing takes.
    let mut b = body("abc");
    b.select(0, 3).unwrap();
    b.format(Format::Size(Some(20))).unwrap();
    b.select(3, 3).unwrap();
    let pasted = b.in_base(RichText::from_plain("x"));
    let s = pasted.style_at(1);
    assert_eq!((s.font, s.size), (look().font, Some(20)));
    // Without a font and size for new mail, a paste is as it always was.
    let mut b = RichBody::from_plain("abc");
    b.select(0, 3).unwrap();
    b.format(Format::Size(Some(20))).unwrap();
    b.select(3, 3).unwrap();
    assert!(b.in_base(RichText::from_plain("x")).style_at(1).is_plain());
}

/// Regression (#2528 review): text typed or pasted in the font for new mail carries it, and that
/// is no reason for the next paste to go without it.
#[test]
fn a_paste_after_typing_or_pasting_keeps_it() {
    let in_look = |b: &RichBody, from: usize, to: usize| b.text().all(from, to, |s| s.font == look().font && s.size == Some(14)).unwrap();
    // Typed, then pasted.
    let mut b = body("");
    b.type_text("a").unwrap();
    let pasted = b.in_base(RichText::from_plain("b"));
    b.paste(&pasted).unwrap();
    assert_eq!(b.plain(), "ab");
    assert!(in_look(&b, 0, 2));
    // Pasted, then pasted again.
    let mut b = body("");
    for t in ["a", "b"] {
        let pasted = b.in_base(RichText::from_plain(t));
        b.paste(&pasted).unwrap();
    }
    assert_eq!(b.plain(), "ab");
    assert!(in_look(&b, 0, 2));
    // The message's own font chosen keeps the font off what is pasted next, not the size.
    let mut b = body("");
    b.type_text("a").unwrap();
    b.format(Format::Font(None)).unwrap();
    let pasted = b.in_base(RichText::from_plain("b"));
    let s = pasted.style_at(1);
    assert_eq!((s.font, s.size), (None, Some(14)));
}

/// Regression (#2528 review): the font and size for new mail are the message's, not a look that
/// pasted plain text brought, so there is no offer to take one off.
#[test]
fn plain_text_pasted_makes_no_offer_to_take_a_look_off() {
    let mut b = body("");
    b.paste_unformatted(RichText::from_plain("one\ntwo")).unwrap();
    assert!(b.text().all(0, b.text().len(), |s| s.font == look().font && s.size == Some(14)).unwrap());
    assert!(b.pasted_look().is_none());
    assert!(!b.drop_pasted_look().unwrap());
}

#[test]
fn a_look_taken_off_a_paste_goes_back_to_the_font_for_new_mail() {
    let mut grey = RichBody::from_plain("grey");
    grey.select(0, 4).unwrap();
    grey.format(Format::Color(safe_color("#eaecf0"))).unwrap();
    grey.format(Format::Font(Font::parse("Georgia"))).unwrap();
    let mut b = body("");
    b.type_text("a").unwrap();
    b.paste(grey.text()).unwrap();
    assert_eq!(b.pasted_look(), Some((1, 5)));
    assert!(b.drop_pasted_look().unwrap());
    let first = b.text().style_at(1);
    assert!(first.font == look().font && first.size == Some(14));
    assert!(b.text().all(0, 5, |s| *s == first).unwrap(), "as the text beside it");
    // One step puts the look back, and without a font for new mail it goes back to the message's own.
    assert!(b.undo());
    assert_eq!(b.text().style_at(3).font, Font::parse("Georgia"));
    let mut b = RichBody::default();
    b.paste(grey.text()).unwrap();
    assert!(b.drop_pasted_look().unwrap());
    assert!(b.text().style_at(2).is_plain());
}

#[test]
fn letting_go_of_it_is_undone_and_redone() {
    let changes: [fn(&mut RichBody); 4] = [
        |b| b.format(Format::Font(None)).unwrap(),
        |b| b.format(Format::Size(None)).unwrap(),
        |b| b.format(Format::Clear).unwrap(),
        |b| b.clear_formatting().unwrap(),
    ];
    for change in changes {
        let mut b = body("");
        b.type_text("a").unwrap();
        change(&mut b);
        let after = b.base().clone();
        assert_ne!(after, look());
        b.type_text("b").unwrap();
        // The text typed since goes first, then the choice; the text before it stays.
        assert!(b.undo());
        assert_eq!((b.plain().as_str(), b.base()), ("a", &after));
        assert!(b.undo());
        assert_eq!((b.plain().as_str(), b.base()), ("a", &look()));
        b.type_text("c").unwrap();
        let s = b.text().style_at(2);
        assert_eq!((s.font, s.size), (look().font, Some(14)));
        // And forward again.
        assert!(b.undo());
        change(&mut b);
        assert!(b.undo() && b.redo());
        assert_eq!(b.base(), &after);
        // Chosen again, it changes nothing and makes no step.
        let pushes = b.undo_pushes();
        change(&mut b);
        assert_eq!(b.undo_pushes(), pushes);
    }
}

/// Clear Formatting in a bulleted paragraph is one step, the bullet and the font together.
#[test]
fn clear_formatting_of_a_list_is_one_step() {
    let mut b = body("a");
    b.toggle_list(ListKind::Bullet).unwrap();
    let pushes = b.undo_pushes();
    b.clear_formatting().unwrap();
    assert_eq!(b.undo_pushes(), pushes + 1);
    assert!(b.base().is_none());
    assert!(b.undo());
    assert_eq!(b.base(), &look());
}

/// Regression (#2528, second review): Redo of the choice, and Undo of what was typed after it,
/// bring back what the next typed character was to look like, not only the font for new mail.
#[test]
fn what_is_typed_after_redoing_the_choice_is_as_it_was_chosen() {
    let changes: [fn(&mut RichBody); 4] = [
        |b| b.format(Format::Font(None)).unwrap(),
        |b| b.format(Format::Size(None)).unwrap(),
        |b| b.format(Format::Clear).unwrap(),
        |b| b.clear_formatting().unwrap(),
    ];
    for change in changes {
        let mut b = body("");
        b.type_text("a").unwrap();
        change(&mut b);
        let chosen = b.typing_style();
        assert_ne!((chosen.font.clone(), chosen.size), (look().font, Some(14)));
        assert!(b.undo());
        assert_eq!(b.typing_style().font, look().font, "undone, it is the font for new mail again");
        assert_eq!(b.typing_style().size, Some(14));
        assert!(b.redo());
        assert_eq!(b.typing_style(), chosen);
        b.type_text("b").unwrap();
        assert_eq!(b.text().style_at(2), chosen);
        assert!(b.undo());
        assert_eq!((b.plain().as_str(), b.typing_style()), ("a", chosen.clone()), "what was typed after it undone");
        // The caret put elsewhere takes the look of the text there, as it always did.
        b.select(0, 0).unwrap();
        assert_eq!(b.typing_style().font, look().font);
    }
    // In a list, the bullet and the font together.
    let mut b = body("a");
    b.toggle_list(ListKind::Bullet).unwrap();
    b.clear_formatting().unwrap();
    assert!(b.undo() && b.redo());
    assert!(b.typing_style().is_plain());
}

/// The Font menu's Default takes the font for new mail up again: Redo brings that back too.
#[test]
fn taking_the_font_for_new_mail_up_again_is_redone() {
    let mut b = body("");
    b.format(Format::Clear).unwrap();
    b.type_text("a").unwrap();
    b.default_font(look().font).unwrap();
    assert_eq!(b.typing_style().font, look().font);
    assert!(b.undo());
    assert_eq!(b.typing_style().font, None);
    assert!(b.redo());
    assert_eq!(b.typing_style().font, look().font);
}
