// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Superscript and subscript in a message being written: kept with the text, not typed on.

use super::*;

fn ordinal() -> RichText {
    let up = Style { raised: Some(Raised::Super), size: Some(8), ..Style::default() };
    let line = Style { bold: true, size: Some(12), ..Style::default() };
    RichText::from_paragraphs(vec![Paragraph::new(vec![Run::new("the 5", line), Run::new("th", up)], ListKind::None)])
}

#[test]
fn typing_after_a_superscript_goes_on_in_the_line() {
    let text = ordinal();
    assert_eq!(text.style_at(7).raised, Some(Raised::Super));
    let after = text.typing_style_at(7);
    assert_eq!((after.raised, after.size, after.bold), (None, Some(12), true));
    // Inside it, it is still the superscript that is written.
    assert_eq!(text.typing_style_at(6).raised, Some(Raised::Super));
    // At the start of the line, or with nothing on the line before it.
    assert_eq!(text.typing_style_at(0).size, Some(12));
    let alone = RichText::from_paragraphs(vec![Paragraph::new(
        vec![Run::new("1", Style { raised: Some(Raised::Sub), size: Some(8), italic: true, ..Style::default() })],
        ListKind::None,
    )]);
    assert_eq!(alone.typing_style_at(1), Style { italic: true, ..Style::default() });
    assert_eq!(alone.typing_style_at(0), Style { italic: true, ..Style::default() });
}

#[test]
fn a_superscript_is_saved_and_an_older_text_loads() {
    let text = ordinal();
    let saved = serde_json::to_string(&text).unwrap();
    assert!(saved.contains("\"raised\":\"super\""), "{saved}");
    assert_eq!(serde_json::from_str::<RichText>(&saved).unwrap(), text);
    let older: Style = serde_json::from_str("{\"bold\":true}").unwrap();
    assert_eq!(older, Style { bold: true, ..Style::default() });
    assert!(!serde_json::to_string(&older).unwrap().contains("raised"));
}

#[test]
fn a_slight_shift_is_no_superscript() {
    assert_eq!(
        [33, 20, 19, 0, -14, -15, i8::MIN].map(Raised::of),
        [Some(Raised::Super), Some(Raised::Super), None, None, None, Some(Raised::Sub), Some(Raised::Sub)]
    );
}
