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
fn plain_text_pasted_takes_it_only_where_the_caret_has_none() {
    let b = body("");
    let pasted = b.in_base(RichText::from_plain("one\ntwo"));
    assert!(pasted.all(0, pasted.len(), |s| s.font == look().font && s.size == Some(14)).unwrap());
    let mut b = body("abc");
    b.select(0, 3).unwrap();
    b.format(Format::Size(Some(20))).unwrap();
    b.select(3, 3).unwrap();
    let pasted = b.in_base(RichText::from_plain("x"));
    let s = pasted.style_at(1);
    assert_eq!((s.font, s.size), (look().font, None), "the size there is the text's own, which the paste takes as before");
}
