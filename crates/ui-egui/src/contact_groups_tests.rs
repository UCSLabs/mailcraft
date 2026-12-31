// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use mailcraft_model::{Contact, Labeled};
use serde_json::json;

use super::*;
use crate::dialogs::Dialog;

fn app() -> MailApp {
    let mut app = MailApp::new(
        mailcraft_engine::Session::at(mailcraft_engine::sample::mailbox(1_791_990_000, 0), 1_791_990_000, 0),
        crate::Services::default(),
    );
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    app
}

#[test]
fn the_commands_open_the_dialog_when_the_owner_runs_them() {
    let mut app = app();
    assert_eq!(app.run("people.groups", json!({})).unwrap(), json!({"pending": "contactGroups"}));
    assert!(matches!(&app.dialog, Some(Dialog::ContactGroups(d)) if d.form.is_none()));
    app.dialog = None;
    app.run("people.newGroup", json!({})).unwrap();
    assert!(matches!(&app.dialog, Some(Dialog::ContactGroups(d)) if d.form.is_some()));
    assert!(app.session.mailbox.contact_groups.is_empty());
}

#[test]
fn a_typed_address_becomes_its_contact_and_what_is_no_address_stays() {
    let mut app = app();
    let rowan = app.session.mailbox.add_contact(Contact {
        display_name: "Rowan, Ash".into(),
        emails: vec![Labeled::new("work", "rowan@dup.example")],
        ..Contact::default()
    });
    let mut form = Form { name: "Team".into(), adding: "ROWAN@dup.example; Bo <bo@example.org>; bo@example.org; Nobody".into(), ..Form::default() };
    assert!(!form.add(&app.session));
    assert_eq!(form.members.iter().map(|m| m.contact).collect::<Vec<_>>(), [rowan, 0]);
    assert!(form.adding.contains("Nobody") && !form.adding.contains('@'), "{}", form.adding);
    let id = app.execute("people.newGroup", form.params(&app.session.mailbox)).unwrap()["id"].as_u64().unwrap();
    // Opened again and saved as it is, the group stays as it was.
    let before = app.session.mailbox.contact_groups.clone();
    let again = Form::of(app.session.mailbox.contact_group(id));
    app.execute("people.editGroup", again.params(&app.session.mailbox)).unwrap();
    assert_eq!(app.session.mailbox.contact_groups, before);
    // A contact that is gone leaves its address in the group.
    app.session.mailbox.remove_contact(rowan).unwrap();
    app.execute("people.editGroup", Form::of(app.session.mailbox.contact_group(id)).params(&app.session.mailbox)).unwrap();
    assert_eq!(app.session.mailbox.contact_groups[0].members[0].name, "Rowan, Ash");
}

#[test]
fn a_name_is_looked_up_and_one_nobody_has_stays_as_it_was_typed() {
    let mut app = app();
    let mut add = |name: &str, email: &str| {
        app.session.mailbox.add_contact(Contact { display_name: name.into(), emails: vec![Labeled::new("work", email)], ..Contact::default() })
    };
    let ash = add("Ash Zither", "ash@zither.example");
    let mut form = Form { name: "Team".into(), adding: "ash zither; \"Smith, Nobody\"".into(), ..Form::default() };
    assert!(!form.add(&app.session) && !form.add(&app.session));
    assert_eq!((form.members.len(), form.members[0].contact, form.adding.as_str()), (1, ash, "\"Smith, Nobody\""));
    // A contact that lost its address leaves the group's own, and the group can be saved.
    let id = app.execute("people.newGroup", form.params(&app.session.mailbox)).unwrap()["id"].as_u64().unwrap();
    app.session.mailbox.contact_mut(ash).unwrap().emails.clear();
    app.execute("people.editGroup", Form::of(app.session.mailbox.contact_group(id)).params(&app.session.mailbox)).unwrap();
    assert_eq!(app.session.mailbox.contact_groups[0].members[0].email, "ash@zither.example");
}

/// Enter on a member's × takes that one out and leaves the form open; in an empty line it saves.
#[test]
fn enter_on_a_members_cross_only_takes_that_one_out() {
    use egui_kittest::kittest::Queryable;
    let mut w = crate::people_view::testing::window("view.people");
    let members = json!(["Bo <bo@example.org>", "Cy <cy@example.org>"]);
    w.state_mut().execute("people.newGroup", json!({"name": "Team", "members": members})).unwrap();
    let form = Form::of(w.state().session.mailbox.contact_groups.first());
    w.state_mut().dialog = Some(Dialog::ContactGroups(Box::new(ContactGroups { form: Some(form), ..ContactGroups::default() })));
    w.run_steps(4);
    let left = |w: &crate::people_view::testing::Window| match &w.state().dialog {
        Some(Dialog::ContactGroups(d)) => d.form.as_ref().map(|f| f.members.len()),
        _ => None,
    };
    for (name, then) in [("Bo", 1), ("Cy", 0)] {
        w.get_by_label(&crate::i18n::fmt(tl!("Remove {name}"), &[("name", name)])).focus();
        w.run_steps(2);
        w.key_press(egui::Key::Enter);
        w.run_steps(4);
        assert_eq!(left(&w), Some(then), "{name}");
    }
    assert_eq!(w.state().session.mailbox.contact_groups[0].members.len(), 2, "nothing is saved yet");
}

#[test]
fn every_button_of_the_list_is_inside_the_dialog_in_every_language() {
    use egui_kittest::kittest::Queryable;
    let _language = crate::i18n::RestoreLanguage::hold();
    let mut w = crate::people_view::testing::window("view.people");
    w.state_mut().execute("people.newGroup", json!({"name": "Family", "members": ["bo@example.org"]})).unwrap();
    for lang in crate::i18n::Lang::ALL {
        w.state_mut().execute("ui.language", json!({"language": lang.code()})).unwrap();
        w.state_mut().execute("ui.dialog", json!({"name": "contactGroups"})).unwrap();
        w.run_steps(6);
        let row = w.get_by_label_contains("Family (").rect();
        for label in [tl!("New Contact Group"), tl!("New Email"), tl!("Edit"), tl!("Delete"), tl!("Close")] {
            // (The ribbon has some of these names too; the dialog's is under or over the list, within its width.)
            let inside = w.query_all_by_label(label).any(|b| {
                let r = b.rect();
                r.min.x >= row.min.x - 1.0 && r.max.x <= row.max.x + 1.0 && (r.center().y - row.center().y).abs() < 90.0
            });
            assert!(inside, "{} {label}", lang.code());
        }
    }
}

#[test]
fn enter_adds_who_is_typed_and_the_line_keeps_the_keyboard() {
    let mut w = crate::people_view::testing::window("view.people");
    let form = Form { name: "Team".into(), adding: "bo@example.org".into(), ..Form::default() };
    w.state_mut().dialog = Some(Dialog::ContactGroups(Box::new(ContactGroups { form: Some(form), ..ContactGroups::default() })));
    w.run_steps(4);
    let line = egui::Id::unique("contact_group_add");
    w.ctx.memory_mut(|m| m.request_focus(line));
    w.run_steps(2);
    w.key_press(egui::Key::Enter);
    w.run_steps(4);
    assert!(matches!(&w.state().dialog, Some(Dialog::ContactGroups(d)) if d.form.as_ref().is_some_and(|f| f.members.len() == 1)));
    assert_eq!(w.ctx.memory(|m| m.focused()), Some(line));
}

#[test]
fn a_refusal_is_said_in_the_windows_language() {
    use egui_kittest::kittest::Queryable;
    let _language = crate::i18n::RestoreLanguage::hold();
    let mut w = crate::people_view::testing::window("view.people");
    w.state_mut().execute("ui.language", json!({"language": "de"})).unwrap();
    w.state_mut().execute("people.newGroup", json!({"name": "Team", "members": ["bo@example.org"]})).unwrap();
    let form = Form { name: "Team".into(), ..Form::default() };
    w.state_mut().dialog = Some(Dialog::ContactGroups(Box::new(ContactGroups { form: Some(form), ..ContactGroups::default() })));
    w.run_steps(4);
    w.get_by_label(tl!("Save")).click();
    w.run_steps(4);
    let Some(Dialog::ContactGroups(d)) = &w.state().dialog else { panic!("closed") };
    assert!(!d.error.is_empty() && !d.error.starts_with("there is already"), "{}", d.error);
}
