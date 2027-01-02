// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #3774: a ribbon button with nothing to act on is greyed like its neighbours and says why when
//! hovered, also one that only opens a menu; in each layout, and as an entry behind `…`.

use std::sync::Arc;

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mailcraft_engine::{Registry, Session};
use serde_json::json;

use super::{describe, group_entries, hit_id, more_entries, row, usable};
use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

type Window = Harness<'static, MailApp>;

/// Where the buttons are, which ones (by key), and what each says when it is greyed.
struct Case {
    module: &'static str,
    tab: &'static str,
    keys: &'static [&'static str],
    reason: &'static str,
}

const CASES: [Case; 4] = [
    Case { module: "view.mail", tab: "Home", keys: &["moveMessages", "categorize", "followUp", "file.print"], reason: "select a message first" },
    Case { module: "view.people", tab: "Home", keys: &["categorize"], reason: "select a contact first" },
    Case { module: "view.tasks", tab: "Home", keys: &["followUp", "categorize"], reason: "select a task first" },
    Case {
        module: "view.mail",
        tab: "Folder",
        keys: &["folder.rename", "moveFolder", "folder.delete"],
        reason: "a standard folder can't be renamed, moved or deleted",
    },
];

/// The sample mailbox where `case` is, with something for its buttons to act on or nothing.
fn app(case: &Case, something: bool) -> MailApp {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.execute(case.module, json!({})).unwrap();
    app.execute("ui.tab", json!({"tab": case.tab})).unwrap();
    app.session.sel = Default::default();
    app.session.view.folder = app.session.mailbox.inbox().unwrap();
    if something {
        let first = app.session.rows()[0].id;
        app.session.sel.messages = [first].into_iter().collect();
        app.session.sel.contact = Some(app.session.mailbox.contacts.values().next().unwrap().id);
        app.session.sel.task = Some(app.session.mailbox.tasks.values().next().unwrap().id);
        if case.tab == "Folder" {
            app.session.view.folder = app.session.mailbox.folders.iter().find(|f| !f.fixed()).unwrap().id;
        }
    }
    app
}

fn is_usable(app: &MailApp, key: &str) -> bool {
    let tab = describe(app);
    let item = tab.items().find(|i| i.key == key).unwrap_or_else(|| panic!("no {key}"));
    usable(app, &egui::Context::default(), item)
}

#[test]
fn a_button_with_nothing_to_act_on_is_greyed_and_usable_once_there_is() {
    for case in &CASES {
        for something in [false, true] {
            let app = app(case, something);
            for key in case.keys {
                assert_eq!(is_usable(&app, key), something, "{} › {}: {key}", case.module, case.tab);
            }
        }
    }
}

/// What is of use with nothing selected stays so.
#[test]
fn what_needs_no_selection_is_usable_without_one() {
    for (module, tab, keys) in [
        ("view.mail", "Home", &["mail.new", "newItems", "rules", "filter"][..]),
        ("view.mail", "View", &["preview", "arrangeBy", "readingPane"][..]),
        ("view.people", "Home", &["people.new", "newItems"][..]),
        ("view.tasks", "Home", &["tasks.new", "newItems", "filter"][..]),
        ("view.mail", "Folder", &["folder.new", "folder.favorite", "folder.properties"][..]),
    ] {
        let app = app(&Case { module, tab, keys: &[], reason: "" }, false);
        for key in keys {
            assert!(is_usable(&app, key), "{module} › {tab}: {key}");
        }
    }
}

/// A collapsed group's row stands for no message (#929): with it selected, as with none.
#[test]
fn on_a_collapsed_group_the_mail_buttons_are_greyed() {
    let mut app = app(&CASES[0], true);
    app.execute("view.collapseGroup", json!({})).unwrap();
    let head = app.session.rows().iter().find(|r| r.folded.is_some()).unwrap().id;
    app.execute("mail.select", json!({"id": head})).unwrap();
    assert!(app.session.on_collapsed_group());
    for key in CASES[0].keys {
        assert!(!is_usable(&app, key), "{key}");
    }
}

/// Move holds Copy to Folder too: where the messages selected can't be moved but can be copied,
/// it opens.
#[test]
fn move_opens_while_only_the_copy_can_be_made() {
    let mut app = app(&CASES[0], true);
    let refuse = |app: &mut MailApp, id: &str| {
        let mut specs = app.session.registry.all().to_vec();
        specs.iter_mut().filter(|s| s.id == id).for_each(|s| s.enabled = |_| Some("not now"));
        app.session.registry = Arc::new(Registry::new(specs));
    };
    refuse(&mut app, "mail.move");
    assert!(!app.enabled("mail.move") && is_usable(&app, "moveMessages"));
    refuse(&mut app, "mail.copy");
    assert!(!is_usable(&app, "moveMessages"));
}

/// An appointment's menus go with its other buttons, which are there while one is selected.
#[test]
fn an_appointments_menus_are_usable_while_it_is_selected() {
    let mut app = app(&Case { module: "view.calendar", tab: "Home", keys: &[], reason: "" }, false);
    app.session.sel.event = Some(app.session.mailbox.events.values().next().unwrap().id);
    for key in ["showAs", "reminder", "categorize"] {
        assert!(is_usable(&app, key), "{key}");
    }
}

fn window(app: MailApp) -> Window {
    let mut h = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(2400.0, 700.0)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    // (The sample has reminders due, and their window would lie over the ribbon.)
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.run_steps(3);
    h
}

/// In both layouts a greyed button says why under the pointer, and a click on it opens nothing.
#[test]
fn a_greyed_button_says_why_and_opens_nothing_in_each_layout() {
    for case in &CASES {
        for mode in ["simplified", "classic"] {
            for key in case.keys {
                // (Tasks' Follow Up gathers the due dates for the simplified row alone.)
                if mode == "classic" && case.module == "view.tasks" && *key == "followUp" {
                    continue;
                }
                let at = format!("{} › {}, {mode}: {key}", case.module, case.tab);
                let mut app = app(case, false);
                app.execute("ui.ribbonMode", json!({"value": mode})).unwrap();
                let mut h = window(app);
                let pos = h.state().hit.rect("ribbon", hit_id(key)).unwrap_or_else(|| panic!("{at} isn't shown")).center();
                h.event(egui::Event::PointerMoved(pos));
                for _ in 0..40 {
                    h.step();
                }
                let why = format!("Not available: {}", case.reason);
                assert!(h.query_by_label_contains(&why).is_some(), "{at} doesn't say why");
                for pressed in [true, false] {
                    h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
                    h.step();
                }
                h.run_steps(3);
                assert!(h.state().hit.rect("ribbonPopup", 0).is_none() && h.state().dialog.is_none(), "{at} opened something");
            }
        }
    }
}

/// Behind `…`, in the simplified row and in the classic groups, the same buttons are entries greyed
/// the same way.
#[test]
fn behind_a_more_menu_they_are_greyed_entries() {
    for case in &CASES {
        for classic in [false, true] {
            for something in [false, true] {
                for key in case.keys.iter().copied() {
                    if classic && case.module == "view.tasks" && key == "followUp" {
                        continue;
                    }
                    let name = describe(&app(case, something)).items().find(|i| i.key == key).unwrap().name();
                    let mut h = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().build_ui_state(
                        move |ui, app: &mut MailApp| {
                            let tab = describe(app);
                            if classic {
                                tab.groups.iter().filter(|g| g.items.iter().any(|i| i.key == key)).for_each(|g| group_entries(ui, app, g));
                            } else {
                                row(&tab).iter().filter(|b| b.item.key == key).for_each(|b| more_entries(ui, app, b));
                            }
                        },
                        app(case, something),
                    );
                    h.run_steps(2);
                    let at = format!("{} › {}, classic {classic}: {key}", case.module, case.tab);
                    let entry = h.get_by(|n| n.label().is_some_and(|l| l.starts_with(&name)));
                    let (greyed, pos) = (entry.accesskit_node().is_disabled(), entry.rect().center());
                    assert_eq!(greyed, !something, "{at}");
                    h.event(egui::Event::PointerMoved(pos));
                    for _ in 0..40 {
                        h.step();
                    }
                    let why = format!("Not available: {}", case.reason);
                    assert_eq!(h.query_by_label_contains(&why).is_some(), greyed, "{at}: the reason");
                }
            }
        }
    }
}

/// Print on a message that is named opens its dialog though none is selected, and Rename Folder
/// on a folder that is named though the Inbox is in view.
#[test]
fn what_is_named_is_asked_about_with_nothing_selected() {
    let mut a = app(&CASES[0], false);
    let message = a.session.rows()[0].id;
    a.run("file.print", json!({"id": message})).unwrap();
    assert_eq!(a.dialog.as_ref().map(|d| d.name()), Some("print"));
    let mut a = app(&CASES[0], false);
    assert!(a.run("file.print", json!({})).is_err() && a.dialog.as_ref().map(|d| d.name()) != Some("print"));
    let mut a = app(&CASES[3], false);
    let own = a.session.mailbox.folders.iter().find(|f| !f.fixed()).unwrap().id;
    a.run("folder.rename", json!({"id": own})).unwrap();
    assert!(matches!(a.dialog, Some(crate::dialogs::Dialog::Folder { mode: crate::dialogs::FolderMode::Rename { id }, .. }) if id == own));
}

/// Rename Folder on a folder that isn't there, or that keeps its name, is refused: no question is
/// said to be waiting, whichever folder is in view.
#[test]
fn a_folder_that_cant_be_renamed_is_refused_not_asked_about() {
    for own_in_view in [false, true] {
        let mut a = app(&CASES[3], own_in_view);
        let inbox = a.session.mailbox.folders.iter().find(|f| f.kind == mailcraft_model::FolderKind::Inbox).unwrap().id;
        let mut named = vec![json!(999_999)];
        if !own_in_view {
            named.push(json!(inbox));
        }
        for id in named {
            let said = a.run("folder.rename", json!({"id": id}));
            assert!(said.is_err() && a.dialog.is_none(), "own folder in view {own_in_view}, {id}: {said:?}");
        }
    }
}
