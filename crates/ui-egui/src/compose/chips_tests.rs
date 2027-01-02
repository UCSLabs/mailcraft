// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The card look's lines of recipients, as the design has them: a line without the keyboard shows
//! each recipient as a chip (its initials, its name, an × that takes it off the line) and is read
//! out as its text; a click gives it the keyboard, and it is its text again. The other themes keep
//! their lines as text.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use mailcraft_model::Address;

use super::tests::{Window, app, window};

const TO: &str = "Maya Okafor <maya@lumen.example>; \"Rivera, Tomás\" <tomas@lumen.example>, ada@example.org";

/// A message being written to [`TO`], the keyboard in its body, in `theme`.
fn written(theme: &str) -> Window {
    let mut a = app();
    a.execute("ui.theme", json!({"value": theme})).unwrap();
    a.execute("mail.new", json!({"to": TO, "subject": "Plans"})).unwrap();
    a.want_body_focus();
    let mut h = window(a);
    h.run_steps(3);
    h
}

fn to(h: &Window) -> String {
    h.state().session.compose.as_ref().unwrap().to.clone()
}

#[test]
fn a_line_is_split_into_its_recipients_as_typed() {
    assert_eq!(Address::split_list(TO), ["Maya Okafor <maya@lumen.example>", "\"Rivera, Tomás\" <tomas@lumen.example>", "ada@example.org"]);
    assert_eq!(Address::split_list(" ; a@b.c;; "), ["a@b.c"]);
    assert!(Address::split_list("").is_empty());
    // A backslash at a name's end, written as two, doesn't keep its quotes open.
    assert_eq!(Address::split_list(r#""Smith\\" <smith@example.org>; ada@example.org"#), [r#""Smith\\" <smith@example.org>"#, "ada@example.org"]);
}

#[test]
fn the_to_line_shows_chips_and_a_click_makes_it_text_again() {
    let mut h = written("modernLight");
    // (Wide enough for all three: in a narrower pane the last are counted, "+1".)
    h.set_size(egui::vec2(1800.0, 800.0));
    h.run_steps(3);
    // Read out as its text, with no text run of a field under it: chips, each with its ×.
    let line = h.query_all_by_role(Role::TextInput).find(|n| n.value().as_deref() == Some(TO)).expect("the To line");
    assert!(line.children().all(|c| c.accesskit_node().role() != Role::TextRun), "chips, not a field");
    for name in ["Maya Okafor", "Rivera, Tomás", "ada@example.org"] {
        assert!(h.query_by_label(&format!("Remove {name}")).is_some(), "{name}'s chip");
    }
    // A click on the line: the field, with the whole line in it, and the keyboard.
    let at = h.state().hit.rect("recipientChips", crate::ribbon::hit_id("to")).expect("the chips").right_center() - egui::vec2(4.0, 0.0);
    crate::people_view::testing::click(&mut h, at, egui::PointerButton::Primary, 1);
    h.run_steps(3);
    let field = h.query_all_by_role(Role::TextInput).find(|n| n.value().as_deref() == Some(TO)).expect("the To line");
    assert!(field.children().any(|c| c.accesskit_node().role() == Role::TextRun), "a field again");
    assert!(h.query_by_label("Remove Maya Okafor").is_none(), "no chips while it has the keyboard");
}

/// The keyboard in a line of recipients or in Subject changes no line's height, and the body
/// starts its whole margin under the last line.
#[test]
fn the_lines_keep_their_height_with_the_keyboard_in_them() {
    let mut h = written("modernLight");
    let place = |h: &Window| {
        let subject = h.query_all_by_role(Role::TextInput).find(|n| n.value().as_deref() == Some("Plans")).expect("the Subject line").rect();
        (subject, h.state().hit.rect("composeBody", 0).expect("the body"))
    };
    let before = place(&h);
    for value in [TO, "Plans"] {
        h.query_all_by_role(Role::TextInput).find(|n| n.value().as_deref() == Some(value)).expect("the line").focus();
        h.run_steps(3);
        assert_eq!(place(&h), before, "{value}");
    }
    // Under Subject's text: the rest of its line and the body's margin.
    let (subject, body) = before;
    let line_end = subject.center().y + super::lines(&crate::theme::Tokens::get(&h.ctx)).h / 2.0;
    assert!(body.min.y >= line_end, "the body from {} under the line that ends at {line_end}", body.min.y);
}

#[test]
fn keyboard_focus_on_the_chips_opens_the_recipient_editor() {
    let mut h = written("modernLight");
    h.query_all_by_role(Role::TextInput).find(|n| n.value().as_deref() == Some(TO)).expect("the To line").focus();
    h.run_steps(3);
    let field = h.query_all_by_role(Role::TextInput).find(|n| n.value().as_deref() == Some(TO)).expect("the To editor");
    assert!(field.children().any(|c| c.accesskit_node().role() == Role::TextRun));
    crate::people_view::testing::text(&mut h, "; test@example.org");
    assert!(to(&h).contains("test@example.org"));
}

#[test]
fn a_chips_x_takes_its_recipient_off_the_line() {
    let mut h = written("modernDark");
    h.get_by_label("Remove Rivera, Tomás").click();
    h.run_steps(3);
    assert_eq!(to(&h), "Maya Okafor <maya@lumen.example>; ada@example.org");
    h.get_by_label("Remove ada@example.org").click();
    h.run_steps(3);
    assert_eq!(to(&h), "Maya Okafor <maya@lumen.example>");
}

#[test]
fn control_click_removes_a_cc_chip_without_removing_to() {
    use crate::control::{ControlRequest, Outcome, handle};

    let mut a = app();
    a.execute("ui.theme", json!({"value": "modernLight"})).unwrap();
    a.execute("mail.new", json!({"to": "ada@example.org", "cc": "grace@example.org"})).unwrap();
    a.want_body_focus();
    let mut h = window(a);
    h.run_steps(3);

    assert!(h.state().hit.rect("recipientChipRemove:to:0", 0).is_some());
    let (request, _reply) = ControlRequest::new("ui.click", json!({"kind": "recipientChipRemove:cc:0", "id": 0}));
    let ctx = h.ctx.clone();
    let Outcome::Done(result) = handle(h.state_mut(), &ctx, &request) else { panic!("expected a click response") };
    assert_eq!(result["result"]["queued"], true, "{result}");
    for _ in 0..5 {
        let mut raw = std::mem::take(h.input_mut());
        h.state_mut().raw_input_hook(&mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    let draft = h.state().session.compose.as_ref().unwrap();
    assert_eq!(draft.to, "ada@example.org");
    assert!(draft.cc.is_empty(), "{}", draft.cc);
}

#[test]
fn classic_light_keeps_its_lines_as_text() {
    let h = written("classicLight");
    assert!(h.query_by_label("Remove Maya Okafor").is_none());
    let field = h.query_all_by_role(Role::TextInput).find(|n| n.value().as_deref() == Some(TO)).expect("the To line");
    assert!(field.children().any(|c| c.accesskit_node().role() == Role::TextRun), "a field");
}

/// A first chip as wide as the line leaves room for how many more there are.
#[test]
fn the_count_of_the_rest_has_room_after_a_long_first_chip() {
    let mut h = written("modernLight");
    let long = "a.really.long.address.of.somebody@department.example.org";
    h.state_mut().execute("compose.set", json!({"to": format!("{long}; ada@example.org; bob@example.org")})).unwrap();
    for width in [850.0, 900.0, 1000.0] {
        h.set_size(egui::vec2(width, 760.0));
        h.run_steps(4);
        let line = h.state().hit.rect("recipientChips", crate::ribbon::hit_id("to")).expect("the chips");
        let shapes = &h.output().shapes;
        let count = shapes.iter().find(|c| matches!(&c.shape, egui::Shape::Text(t) if t.galley.text() == "+2")).expect("the count");
        let at = count.shape.visual_bounding_rect();
        assert!(line.contains_rect(at) && count.clip_rect.contains_rect(at), "{width}: {at:?} in {line:?}");
    }
}
