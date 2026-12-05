// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The card look's lines of recipients, as the design has them: a line without the keyboard shows
//! each recipient as a chip (its initials, its name, an × that takes it off the line) and is read
//! out as its text; a click gives it the keyboard, and it is its text again. Classic Light keeps
//! its lines as text.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use super::recipient_parts;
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
    assert_eq!(recipient_parts(TO), ["Maya Okafor <maya@lumen.example>", "\"Rivera, Tomás\" <tomas@lumen.example>", "ada@example.org"]);
    assert_eq!(recipient_parts(" ; a@b.c;; "), ["a@b.c"]);
    assert!(recipient_parts("").is_empty());
}

#[test]
fn the_to_line_shows_chips_and_a_click_makes_it_text_again() {
    let mut h = written("light");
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

#[test]
fn keyboard_focus_on_the_chips_opens_the_recipient_editor() {
    let mut h = written("light");
    h.query_all_by_role(Role::TextInput).find(|n| n.value().as_deref() == Some(TO)).expect("the To line").focus();
    h.run_steps(3);
    let field = h.query_all_by_role(Role::TextInput).find(|n| n.value().as_deref() == Some(TO)).expect("the To editor");
    assert!(field.children().any(|c| c.accesskit_node().role() == Role::TextRun));
    crate::people_view::testing::text(&mut h, "; test@example.org");
    assert!(to(&h).contains("test@example.org"));
}

#[test]
fn a_chips_x_takes_its_recipient_off_the_line() {
    let mut h = written("dark");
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
    a.execute("ui.theme", json!({"value": "light"})).unwrap();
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

/// The card look has an empty Cc as a link beside Bcc on the To line, as the design does: a
/// click brings the line with the keyboard. Classic Light keeps its Cc line.
#[test]
fn an_empty_cc_is_a_link_on_the_to_line_in_the_card_look() {
    let mut h = written("light");
    let lines = |h: &Window| h.query_all_by_role(Role::TextInput).count();
    let before = lines(&h);
    let cc = h.state().hit.rect("composeShowCc", 0).expect("the Cc link");
    let bcc = h.state().hit.rect("composeShowBcc", 0).expect("the Bcc link");
    assert!(cc.max.x <= bcc.min.x && (cc.center().y - bcc.center().y).abs() < 1.0, "Cc {cc:?} left of Bcc {bcc:?}");
    crate::people_view::testing::click(&mut h, cc.center(), egui::PointerButton::Primary, 1);
    h.run_steps(3);
    assert_eq!(lines(&h), before + 1, "the Cc line");
    assert!(h.state().hit.rect("composeShowCc", 0).is_none());
    // Classic Light: the line is there from the start.
    let classic = written("classicLight");
    assert!(classic.state().hit.rect("composeShowCc", 0).is_none());
}
