// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Action Shortcuts in the window (#2335): the dialogs open by name and from the commands, save
//! through `quickSteps.new` and `quickSteps.edit`, lay out with hostile names in both themes; the
//! ribbon's menu and Ctrl+Shift+1 to 9 run a shortcut.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use mailcraft_engine::Session;
use mailcraft_model::{ActionShortcut, ShortcutStep};
use serde_json::{Map, Value, json};

use super::Form;
use super::action_shortcuts::{Draft, STEP_CHOICES, ShortcutsForm, step_label};
use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

fn app() -> MailApp {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app
}

fn harness(a: MailApp, dark: bool) -> Harness<'static, MailApp> {
    Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
        move |ui, app: &mut MailApp| {
            ui.ctx().set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        a,
    )
}

fn step(command: &str, params: Value) -> ShortcutStep {
    let params = match params {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    ShortcutStep { command: command.into(), params }
}

#[test]
fn the_dialogs_open_by_name_and_from_the_commands() {
    let a = app();
    let f = Form::open("quickSteps", &a, &json!({})).unwrap();
    assert_eq!((f.name(), f.title().as_str()), ("quickSteps", "Manage Action Shortcuts"));
    let f = Form::open("quickStep", &a, &json!({})).unwrap();
    assert_eq!((f.name(), f.title().as_str()), ("quickStep", "Create Action Shortcut"));
    let first = a.session.mailbox.action_shortcuts[0].clone();
    let Some(Form::Shortcuts(f)) = Form::open("quickStep", &a, &json!({"id": first.id})) else { panic!("edit") };
    assert_eq!(f.title(), "Edit Action Shortcut");
    assert_eq!(f.draft.as_ref().map(|d| (d.id, d.name.as_str(), d.steps.len())), Some((Some(first.id), first.name.as_str(), first.steps.len())));
    // An id that names no shortcut, or isn't one: nothing to edit.
    for id in [json!(9_999), json!("1"), json!(-1), json!(1.5)] {
        assert!(Form::open("quickStep", &a, &json!({"id": id})).is_none(), "{id}");
    }
    // From the command search or the menu: the dialog, when the command lacks what it needs.
    use crate::dialogs::input_dialog;
    assert_eq!(input_dialog("quickSteps.manage", &json!({})), Some("quickSteps"));
    assert_eq!(input_dialog("quickSteps.new", &json!({})), Some("quickStep"));
    assert_eq!(input_dialog("quickSteps.new", &json!({"name": "x", "steps": []})), None);
    assert_eq!(input_dialog("quickSteps.edit", &json!({"id": 1})), Some("quickStep"));
    assert_eq!(input_dialog("quickSteps.edit", &json!({"id": 1, "name": "x"})), None);
    assert_eq!(input_dialog("quickSteps.run", &json!({"shortcut": 1})), None);
}

#[test]
fn the_editor_offers_every_step_the_engine_takes() {
    let offered: Vec<&str> = STEP_CHOICES.iter().map(|(id, _)| *id).collect();
    let taken: Vec<&str> = mailcraft_engine::cmd::action_shortcuts::STEPS.iter().map(|(id, ..)| *id).collect();
    assert_eq!(offered, taken);
    assert_eq!(step_label("mail.markRead"), "Mark as Read");
    // A command a file named that isn't one: shown as it is, cleaned.
    assert_eq!(step_label("\u{202e}x.y"), "x.y");
}

#[test]
fn saving_runs_the_commands() {
    let mut a = app();
    let inbox = a.session.mailbox.folders.iter().find(|f| f.name == "Inbox").unwrap().id;
    let mut draft = ShortcutsForm::editor(&a.session, &json!({})).unwrap().draft.unwrap();
    assert!(draft.lacks().is_some());
    draft.name = " To the inbox ".into();
    assert_eq!(draft.lacks(), Some("Add at least one step"));
    draft.steps.push(step("mail.move", json!({})));
    assert_eq!(draft.lacks(), Some("Choose a folder for each Move or Copy step"));
    draft.steps[0].params.insert("folder".into(), json!(inbox));
    draft.steps.push(step("mail.categorize", json!({})));
    assert_eq!(draft.lacks(), Some("Choose a category for each Categorize step"));
    draft.steps[1].params.insert("category".into(), json!("Red category"));
    draft.icon = "folder".into();
    draft.key = 4;
    assert_eq!(draft.lacks(), None);
    let (command, params) = draft.save_command();
    assert_eq!(command, "quickSteps.new");
    let made = a.execute(command, params).unwrap();
    let id = made["id"].as_u64().unwrap();
    let s = a.session.mailbox.action_shortcuts.iter().find(|s| u64::from(s.id) == id).unwrap().clone();
    assert_eq!((s.name.as_str(), s.icon.as_str(), s.key, s.steps.len()), ("To the inbox", "folder", 4, 2));
    // Changed: the edit command, the key taken away.
    let Some(Form::Shortcuts(f)) = Form::open("quickStep", &a, &json!({"id": id})) else { panic!("edit") };
    let mut draft: Draft = f.draft.unwrap();
    draft.key = 0;
    draft.steps.remove(1);
    let (command, params) = draft.save_command();
    assert_eq!(command, "quickSteps.edit");
    a.execute(command, params).unwrap();
    let s = a.session.mailbox.action_shortcuts.iter().find(|s| u64::from(s.id) == id).unwrap();
    assert_eq!((s.key, s.steps.len()), (0, 1));
    // What the engine refuses (a step that writes before a reply started) is its to say.
    draft.steps = vec![step("compose.highImportance", json!({}))];
    let (command, params) = draft.save_command();
    assert!(a.execute(command, params).is_err());
}

#[test]
fn the_dialogs_lay_out_with_hostile_shortcuts_in_both_themes() {
    for dark in [false, true] {
        for name in ["quickSteps", "quickStep"] {
            let mut a = app();
            let list = &mut a.session.mailbox.action_shortcuts;
            for i in 0..40u32 {
                list.push(ActionShortcut {
                    id: 10 + i,
                    name: format!("\u{202e}{}{i}\n\u{0}", "Long name ".repeat(usize::try_from(i).unwrap_or(0) % 12 + 1)),
                    icon: "<svg>".into(),
                    key: 0,
                    steps: vec![
                        step("mail.move", json!({"folder": 9_999_999})),
                        step("mail.categorize", json!({"category": "x".repeat(300)})),
                        step("mail.reply", json!({})),
                        step("compose.set", json!({"to": "a@example.org", "body": "\u{202e}".repeat(500)})),
                        step("nonsense.command", json!({"deep": [[[[]]]]})),
                    ],
                });
            }
            let params = if name == "quickStep" { json!({"name": name, "id": 12}) } else { json!({"name": name}) };
            a.execute("ui.dialog", params).unwrap();
            let mut h = harness(a, dark);
            h.run_steps(6);
            assert_eq!(h.state().dialog.as_ref().map(crate::dialogs::Dialog::name), Some(name));
        }
    }
}

#[test]
fn ctrl_shift_and_a_digit_run_the_shortcut_that_has_it() {
    let mut a = app();
    let first = a.session.mailbox.action_shortcuts[0].id;
    a.execute("quickSteps.edit", json!({"id": first, "steps": [{"command": "mail.flag"}], "key": 3})).unwrap();
    let message = a.execute("mail.list", json!({})).unwrap()["messages"][0]["id"].as_u64().unwrap();
    a.execute("mail.select", json!({"id": message})).unwrap();
    let flagged = |a: &MailApp| a.session.mailbox.message(message).is_some_and(|m| m.flag != mailcraft_model::FlagStatus::None);
    assert!(!flagged(&a));
    let mut h = harness(a, false);
    h.run_steps(2);
    // A key no shortcut has does nothing.
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Num5);
    h.run_steps(2);
    assert!(!flagged(h.state()));
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Num3);
    h.run_steps(2);
    assert!(flagged(h.state()));
    // One Undo takes it back.
    h.state_mut().execute("edit.undo", json!({})).unwrap();
    assert!(!flagged(h.state()));
    assert_eq!(crate::keys::shortcut_digit(Key::Num0), None);
    assert_eq!(crate::keys::shortcut_digit(Key::Num9), Some(9));
}
