// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! View › Open in New Window (#287): the calendar and the contacts in windows of their own, each
//! with its own place and selection. (The windows are inside the main one here, as in a browser.)

use egui::{Key, Modifiers};
use mailcraft_engine::{CalView, Module, Session};
use mailcraft_model::Id;
use serde_json::{Value, json};

use crate::dialogs::Dialog;
use crate::windows::{DialogOwner, MAX_WINDOWS};
use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

type Harness = egui_kittest::Harness<'static, MailApp>;

fn window() -> Harness {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let mut harness = egui_kittest::Harness::builder()
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .with_size(egui::vec2(1600.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut MailApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    harness.run_steps(3);
    harness
}

fn run(h: &mut Harness, command: &str, params: Value) -> Value {
    let answer = h.state_mut().execute(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
    h.run_steps(3);
    answer
}

/// `view.newWindow`: the number of the window.
fn open(h: &mut Harness, module: &str) -> u64 {
    let answer = run(h, "view.newWindow", json!({"module": module}));
    assert_eq!(answer["module"], module);
    answer["window"].as_u64().expect("a window")
}

fn click(h: &mut Harness, pos: egui::Pos2) {
    press(h, pos, egui::PointerButton::Primary);
}

fn press(h: &mut Harness, pos: egui::Pos2, button: egui::PointerButton) {
    h.event(egui::Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
}

/// What `ui.inspect` says of the window.
fn says(h: &mut Harness, window: u64) -> Value {
    let ctx = h.ctx.clone();
    let all = crate::control::inspect(h.state_mut(), &ctx)["windows"].clone();
    all.as_array().unwrap().iter().find(|w| w["id"] == window).cloned().unwrap_or(Value::Null)
}

/// Where something drawn in a window is (`window` 0: the main one).
fn rect(h: &Harness, window: u64, kind: &str, id: Id) -> Option<egui::Rect> {
    h.state().hit.rect_in(window, kind, id)
}

/// An event with a block in the window, and a point in it.
fn an_event(h: &Harness, window: u64) -> (Id, egui::Pos2) {
    let mut all: Vec<Id> = h.state().session.mailbox.events.values().map(|e| e.id).collect();
    all.sort_unstable();
    let seen = |id| rect(h, window, "event", id).filter(|r| r.width() > 8.0 && r.height() > 8.0);
    let found = all.into_iter().find_map(|id| seen(id).map(|r| (id, r.left_top() + egui::vec2(5.0, 5.0))));
    found.expect("the sample's week has appointments")
}

#[test]
fn both_open_beside_mail() {
    let mut h = window();
    let mail = h.state().session.sel.messages.clone();
    let people = open(&mut h, "people");
    let calendar = open(&mut h, "calendar");
    assert_ne!(people, calendar);
    assert_eq!((h.state().session.view.module, h.state().session.sel.messages.clone()), (Module::Mail, mail));
    let (c, p) = (says(&mut h, calendar), says(&mut h, people));
    assert_eq!((&c["kind"], &c["module"], &c["title"]), (&json!("module"), &json!("calendar"), &json!("Calendar - MailCraft")));
    assert_eq!((&p["kind"], &p["module"], &p["title"]), (&json!("module"), &json!("people"), &json!("People - MailCraft")));
    // What each has is drawn in it, and the message list is still the main window's.
    an_event(&h, calendar);
    let contact = *h.state().session.mailbox.contacts.keys().find(|id| rect(&h, people, "contact", **id).is_some()).expect("contacts are listed");
    assert!(rect(&h, 0, "contact", contact).is_none());
    let listed: Vec<Id> = h.state_mut().session.rows().iter().map(|row| row.id).collect();
    assert!(listed.iter().any(|id| rect(&h, 0, "message", *id).is_some()));
}

/// A right-click on Calendar or People where the modules are, down the edge or at the foot of the
/// pane, offers it; Mail and Tasks have no window of their own to offer.
#[test]
fn a_right_click_on_the_module_opens_it() {
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    const ITEM: &str = "Open in New Window";
    for (place, kind) in [("bar", "module"), ("foot", "moduleFoot")] {
        let mut h = window();
        run(&mut h, "ui.dismissReminder", json!({"all": true}));
        run(&mut h, "view.navigationBar", json!({"value": place}));
        for (n, module) in [(0, None), (1, Some("calendar")), (2, Some("people")), (3, None)] {
            let before = h.state().windows.len();
            let at = rect(&h, 0, kind, n).expect("the module's button").center();
            press(&mut h, at, egui::PointerButton::Secondary);
            let item = h.query_by_label_contains(ITEM).map(|item| item.accesskit_node().raw_bounds().expect("its place"));
            assert_eq!(item.is_some(), module.is_some(), "{place} {n}");
            let (Some(item), Some(module)) = (item, module) else { continue };
            click(&mut h, egui::pos2(((item.x0 + item.x1) / 2.0) as f32, ((item.y0 + item.y1) / 2.0) as f32));
            assert!(h.query_by_label_contains(ITEM).is_none(), "the menu is shut");
            assert_eq!(h.state().windows.len(), before + 1);
            let ctx = h.ctx.clone();
            let all = crate::control::inspect(h.state_mut(), &ctx)["windows"].clone();
            let window = all.as_array().unwrap().iter().find(|w| w["module"] == module).cloned().expect("its window");
            assert_eq!(h.state().session.view.module, Module::Mail, "the main window stays where it was");
            run(&mut h, "ui.closeWindow", json!({"window": window["id"]}));
        }
    }
}

#[test]
fn the_main_window_and_a_calendar_go_to_days_of_their_own() {
    let mut h = window();
    run(&mut h, "view.calendar", json!({}));
    run(&mut h, "view.month", json!({}));
    let w = open(&mut h, "calendar");
    let (start, view) = (says(&mut h, w)["date"].clone(), says(&mut h, w)["view"].clone());
    assert_eq!(view, "month");
    // The main window moves; the other stays.
    run(&mut h, "view.week", json!({}));
    run(&mut h, "view.next", json!({}));
    let main = h.state().session.view.date;
    assert_ne!(json!(main.iso()), start);
    let now = says(&mut h, w);
    assert_eq!((&now["view"], &now["date"]), (&view, &start));
    // The window moves, by its own date navigator; the main one stays.
    let at = rect(&h, w, "miniStep", 1).expect("a date navigator").center();
    click(&mut h, at);
    let day = (20_000..25_000).find(|id| rect(&h, w, "miniDay", *id).is_some()).expect("days in it");
    let at = rect(&h, w, "miniDay", day).unwrap().center();
    click(&mut h, at);
    assert_ne!(says(&mut h, w)["date"], start);
    assert_eq!((h.state().session.view.calendar, h.state().session.view.date), (CalView::Week, main));
    // And by the keyboard: Ctrl+Alt+1 is the Day view, of the window that has it.
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::Num1);
    h.run_steps(3);
    assert_eq!((says(&mut h, w)["view"].clone(), h.state().session.view.calendar), (json!("day"), CalView::Week));
}

#[test]
fn what_is_selected_in_one_is_not_in_the_other() {
    let mut h = window();
    let w = open(&mut h, "calendar");
    let (event, at) = an_event(&h, w);
    let mail = h.state().session.sel.messages.clone();
    click(&mut h, at);
    assert_eq!(says(&mut h, w)["event"], event);
    assert_eq!((h.state().session.sel.event, h.state().session.sel.messages.clone()), (None, mail));
    // Deleted from elsewhere, it is selected nowhere.
    run(&mut h, "calendar.delete", json!({"id": event, "scope": "series"}));
    assert_eq!(says(&mut h, w)["event"], Value::Null);
}

#[test]
fn a_contact_picked_in_people_leaves_the_main_windows_alone() {
    let mut h = window();
    run(&mut h, "view.people", json!({}));
    let main = h.state().session.sel.contact;
    let w = open(&mut h, "people");
    let ids: Vec<Id> = h.state().session.mailbox.contacts.keys().copied().collect();
    let (other, at) = ids.into_iter().filter(|id| Some(*id) != main).find_map(|id| rect(&h, w, "contact", id).map(|r| (id, r.center()))).unwrap();
    click(&mut h, at);
    assert_eq!(says(&mut h, w)["contact"], other);
    assert_eq!(h.state().session.sel.contact, main);
    // A search in the main window filters its own list.
    run(&mut h, "people.search", json!({"query": "nobody has this name"}));
    assert!(rect(&h, w, "contact", other).is_some(), "the window's list was filtered too");
}

#[test]
fn a_dialog_opened_in_it_acts_on_what_it_shows() {
    let mut h = window();
    let main = h.state().session.view.date;
    let w = open(&mut h, "calendar");
    let (_, at) = an_event(&h, w);
    click(&mut h, at);
    // Ctrl+G, Go to Date: its answer moves the window, not the main one.
    h.key_press_modifiers(Modifiers::COMMAND, Key::G);
    h.run_steps(3);
    assert!(h.state().dialog.is_some(), "Go to Date didn't open");
    assert_eq!(crate::windows::dialog_owner(h.state()), Some(DialogOwner::Module(w)));
    let Some(Dialog::GoToDate { text, .. }) = &mut h.state_mut().dialog else { panic!("another dialog") };
    *text = "2027-03-05".into();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    assert_eq!(says(&mut h, w)["date"], "2027-03-05");
    assert_eq!((h.state().session.view.module, h.state().session.view.date), (Module::Mail, main));
    // Its window closed under it, the dialog goes too.
    h.key_press_modifiers(Modifiers::COMMAND, Key::G);
    h.run_steps(3);
    assert!(h.state().dialog.is_some());
    run(&mut h, "ui.closeWindow", json!({"window": w}));
    assert!(h.state().dialog.is_none() && h.state().windows.is_empty());
}

#[test]
fn going_to_another_module_takes_the_main_window_there() {
    let mut h = window();
    let w = open(&mut h, "calendar");
    let (_, at) = an_event(&h, w);
    click(&mut h, at);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num3);
    h.run_steps(3);
    assert_eq!((h.state().session.view.module, says(&mut h, w)["module"].clone()), (Module::People, json!("calendar")));
    an_event(&h, w);
}

#[test]
fn closing() {
    let mut h = window();
    let w = open(&mut h, "calendar");
    let (_, at) = an_event(&h, w);
    click(&mut h, at);
    // Escape is the calendar's; Ctrl+W closes the window.
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_ne!(says(&mut h, w), Value::Null);
    h.key_press_modifiers(Modifiers::COMMAND, Key::W);
    h.run_steps(3);
    assert_eq!((says(&mut h, w), h.state().session.view.module), (Value::Null, Module::Mail));
    // Another mailbox closes them: what they showed was the old one's.
    open(&mut h, "people");
    h.state_mut().session.replace_mailbox(mailcraft_engine::sample::mailbox(NOW, 0), None);
    h.run_steps(3);
    assert!(h.state().windows.is_empty());
}

#[test]
fn there_is_a_bound() {
    let mut h = window();
    for _ in 0..MAX_WINDOWS {
        open(&mut h, "people");
    }
    assert!(h.state_mut().execute("view.newWindow", json!({})).is_err());
}
