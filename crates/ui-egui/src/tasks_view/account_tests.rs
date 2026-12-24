// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Each account's tasks apart in Tasks (#632).

use egui_kittest::Harness;
use serde_json::json;

use super::*;
use crate::people_view::testing;

fn add(w: &mut Harness<'_, MailApp>, email: &str) -> Id {
    let params = json!({"email": email, "incoming": {"host": "outlook.example.org"}, "auth": "oauth2"});
    w.state_mut().execute("account.add", params).unwrap()["id"].as_u64().unwrap()
}

#[test]
fn the_counts_and_the_list_follow_the_choice() {
    let mut w = testing::window("view.tasks");
    let work = add(&mut w, "work@example.org");
    let ctx = w.state().ctx.clone().unwrap();
    // The tasks alone: the flagged messages of the To-Do List are tested in `todo_tests` (#2369).
    w.state_mut().execute("view.todoList", json!({"value": false})).unwrap();
    w.state_mut().execute("view.taskFilter", json!({"value": "all"})).unwrap();
    let everything = lists(w.state(), &ctx).counts[4];
    let params = json!({"title": "For work", "account": work});
    w.state_mut().execute("tasks.new", params).unwrap();
    w.state_mut().execute("view.taskAccount", json!({"value": work})).unwrap();
    let one = lists(w.state(), &ctx);
    assert_eq!((one.counts[4], listed(&one.layout)), (1, 1));
    w.state_mut().execute("view.taskAccount", json!({"value": "here"})).unwrap();
    assert_eq!(lists(w.state(), &ctx).counts[4], everything);
    w.state_mut().execute("view.taskAccount", json!({"value": "all"})).unwrap();
    assert_eq!(lists(w.state(), &ctx).counts[4], everything + 1);
    // Every way of showing them paints.
    w.run();
}

#[test]
fn the_field_above_the_list_says_where_a_task_goes() {
    let mut w = testing::window("view.tasks");
    // With no account that keeps tasks there is nothing to say.
    assert_eq!(add_hint(w.state(), false), "Add a task");
    let work = add(&mut w, "work@example.org");
    assert_eq!(add_hint(w.state(), false), "Add a task on this computer for now");
    assert_eq!(add_hint(w.state(), true), "Add a task due today on this computer for now");
    w.state_mut().execute("view.taskAccount", json!({"value": work})).unwrap();
    assert_eq!(add_hint(w.state(), false), "Add a task to work@example.org");
    assert_eq!(add_hint(w.state(), true), "Add a task due today to work@example.org");
    // An account that hasn't let tasks through yet: they wait here, and the field says so.
    w.state_mut().session.driver.tasks.perm.insert(work, crate::task_sync::Permission::Needed);
    let waits = "Add a task to work@example.org (it waits here until To Do is allowed)";
    assert_eq!(add_hint(w.state(), false), waits);
    w.state_mut().session.driver.tasks.perm.insert(work, crate::task_sync::Permission::Given);
    assert_eq!(add_hint(w.state(), false), "Add a task to work@example.org");
}

#[test]
fn the_choice_is_remembered_with_the_other_view_choices() {
    let mut w = testing::window("view.tasks");
    let work = add(&mut w, "work@example.org");
    w.state_mut().execute("view.taskAccount", json!({"value": work})).unwrap();
    let saved = serde_json::to_value(&w.state().session.view).unwrap();
    let back: mailcraft_engine::ViewState = serde_json::from_value(saved).unwrap();
    assert_eq!(back.task_account, AccountChoice::Account(work));
}

#[test]
fn one_accounts_tasks_are_remembered_for_that_account_only() {
    let app = |email: &str| {
        let now = 1_791_993_600;
        let mut a = MailApp::new(mailcraft_engine::Session::at(mailcraft_engine::sample::mailbox(now, 0), now, 0), crate::Services::default());
        let params = json!({"email": email, "incoming": {"host": "outlook.example.org"}, "auth": "oauth2"});
        let id = a.execute("account.add", params).unwrap()["id"].as_u64().unwrap();
        (a, id)
    };
    let (mut a, work) = app("work@example.org");
    a.execute("view.taskAccount", json!({"value": work})).unwrap();
    let saved = serde_json::to_string(&a.prefs()).unwrap();
    // The same mailbox next time: that account's tasks.
    let (mut same, _) = app("work@example.org");
    same.apply_prefs(serde_json::from_str(&saved).unwrap());
    assert_eq!(same.session.view.task_account, AccountChoice::Account(work));
    // Another, where the same id is somebody else's account: every account's.
    let (mut other, theirs) = app("someone@example.org");
    assert_eq!(theirs, work);
    other.apply_prefs(serde_json::from_str(&saved).unwrap());
    assert_eq!(other.session.view.task_account, AccountChoice::All);
}

#[test]
fn dav_task_lists_filter_label_and_render_in_light_and_dark() {
    use mailcraft_model::{Account, AccountKind, DavCollectionState, DavServer, Origin};

    const LIST_A: &str = "https://cloud.example.org/dav/ada/personnel/";
    const LIST_B: &str = "https://cloud.example.org/dav/ada/courses/";
    const EVENTS_ONLY: &str = "https://cloud.example.org/dav/ada/events/";

    let mut w = testing::window("view.tasks");
    w.state_mut().session.switch_dav(None);
    w.state_mut().execute("view.todoList", json!({"value": false})).unwrap();
    w.state_mut().execute("view.taskFilter", json!({"value": "all"})).unwrap();

    let dav_id = w.state_mut().session.mailbox.add_account(Account {
        kind: AccountKind::Imap,
        name: "Nextcloud".into(),
        dav: Some(DavServer {
            calendar_homes: vec!["https://cloud.example.org/dav/ada/".into()],
            collections: vec![
                DavCollectionState {
                    href: LIST_A.into(),
                    name: "Personnel".into(),
                    components: vec!["VTODO".into()],
                    read_only: true,
                    ..Default::default()
                },
                DavCollectionState {
                    href: LIST_B.into(),
                    name: "Courses".into(),
                    components: vec!["VTODO".into()],
                    read_only: true,
                    ..Default::default()
                },
                DavCollectionState {
                    href: EVENTS_ONLY.into(),
                    name: "Calendar".into(),
                    components: vec!["VEVENT".into()],
                    read_only: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }),
        ..Default::default()
    });
    let nameless_dav_id = w.state_mut().session.mailbox.add_account(Account {
        kind: AccountKind::Imap,
        name: String::new(),
        dav: Some(DavServer {
            calendar_homes: vec!["https://tasks.example.net/dav/".into()],
            collections: vec![DavCollectionState {
                href: "https://tasks.example.net/dav/work/".into(),
                name: "Travail".into(),
                components: vec![],
                read_only: true,
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    });
    w.state_mut().session.mailbox.account_mut(nameless_dav_id).unwrap().name.clear();

    // 1. place_name falls back to the connection name when email is empty.
    assert_eq!(widgets::place_name(&w.state().session.mailbox, dav_id), "Nextcloud");

    // 2. <List> (<Connection>) formatting + host fallback + VTODO filtering by AccountChoice.
    let all_lists = visible_vtodo_lists(&w.state().session.mailbox, true, AccountChoice::All);
    assert_eq!(
        all_lists,
        vec![
            (LIST_A.into(), "Personnel (Nextcloud)".into()),
            (LIST_B.into(), "Courses (Nextcloud)".into()),
            ("https://tasks.example.net/dav/work/".into(), "Travail (tasks.example.net)".into()),
        ]
    );
    assert_eq!(
        visible_vtodo_lists(&w.state().session.mailbox, true, AccountChoice::Account(dav_id)),
        vec![(LIST_A.into(), "Personnel (Nextcloud)".into()), (LIST_B.into(), "Courses (Nextcloud)".into())]
    );
    assert!(visible_vtodo_lists(&w.state().session.mailbox, true, AccountChoice::Here).is_empty());
    assert!(visible_vtodo_lists(&w.state().session.mailbox, true, AccountChoice::Account(nameless_dav_id)).len() == 1);
    assert!(visible_vtodo_lists(&w.state().session.mailbox, false, AccountChoice::All).is_empty());

    // 3. Filtering by view.taskList invalidates lists() cache, updates add_hint (read-only fallback) and task_place_label.
    let task_a = w.state_mut().session.mailbox.add_task(Task {
        title: "Payer loyer".into(),
        origin: Origin { account: dav_id, id: "uid-a".into(), ..Default::default() },
        list: LIST_A.into(),
        ..Default::default()
    });
    w.state_mut().session.mailbox.add_task(Task {
        title: "Acheter lait".into(),
        origin: Origin { account: dav_id, id: "uid-b".into(), ..Default::default() },
        list: LIST_B.into(),
        ..Default::default()
    });
    assert_eq!(task_place_label(&w.state().session.mailbox, w.state().session.mailbox.task(task_a).unwrap()), "Personnel (Nextcloud)");

    let ctx = w.state().ctx.clone().unwrap();
    w.state_mut().execute("view.taskAccount", json!({"value": dav_id})).unwrap();
    let both = lists(w.state(), &ctx);
    assert_eq!((both.counts[4], listed(&both.layout)), (2, 2));

    w.state_mut().execute("view.taskList", json!({"value": LIST_A})).unwrap();
    let only_a = lists(w.state(), &ctx);
    assert_eq!((only_a.counts[4], listed(&only_a.layout)), (1, 1));
    assert_eq!(add_hint(w.state(), false), "Add a task on this computer");
    assert_eq!(add_hint(w.state(), true), "Add a task due today on this computer");

    w.state_mut().execute("view.taskList", json!({"value": null})).unwrap();
    let cleared = lists(w.state(), &ctx);
    assert_eq!((cleared.counts[4], listed(&cleared.layout)), (2, 2));

    // 4. Render filter_pane + task list in light and dark themes.
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        w.ctx.set_theme(theme);
        w.run();
    }
}

#[test]
fn dav_task_lists_scroll_area_handles_100_lists_and_read_only_ui() {
    use mailcraft_model::{Account, AccountKind, DavCollectionState, DavServer, Origin};

    let mut w = testing::window("view.tasks");
    w.state_mut().session.switch_dav(None);
    w.state_mut().execute("view.todoList", json!({"value": false})).unwrap();
    w.state_mut().execute("view.taskFilter", json!({"value": "all"})).unwrap();

    let mut collections = Vec::new();
    for i in 0..100 {
        collections.push(DavCollectionState {
            href: format!("https://cloud.example.org/dav/ada/list-{i}/"),
            name: format!("List {i}"),
            components: vec!["VTODO".into()],
            read_only: true,
            ..Default::default()
        });
    }
    let dav_id = w.state_mut().session.mailbox.add_account(Account {
        kind: AccountKind::Imap,
        dav: Some(DavServer { calendar_homes: vec!["https://cloud.example.org/dav/ada/".into()], collections, ..Default::default() }),
        ..Default::default()
    });
    w.state_mut().session.mailbox.account_mut(dav_id).unwrap().name.clear();
    assert!(!crate::widgets::place_name(&w.state().session.mailbox, dav_id).is_empty());
    assert_eq!(visible_vtodo_list_entries(&w.state().session.mailbox, true, AccountChoice::All).len(), 100);

    let dav_task = w.state_mut().session.mailbox.add_task(Task {
        title: "Read-only DAV task".into(),
        origin: Origin { account: dav_id, id: "https://cloud.example.org/dav/ada/list-0/t1.ics".into(), ..Default::default() },
        list: "https://cloud.example.org/dav/ada/list-0/".into(),
        ..Default::default()
    });
    w.state_mut().session.sel.task = Some(dav_task);

    assert!(!w.state().enabled("tasks.edit"));
    assert!(!w.state().enabled("tasks.complete"));
    assert!(!w.state().enabled("tasks.delete"));
    assert!(!w.state().enabled("tasks.categorize"));
    assert!(w.state().enabled("tasks.statusReport"));
    assert_eq!(crate::ribbon::Menu::CategorizeTask.command(), Some("tasks.categorize"));

    let mut form = crate::forms::task::TaskForm::edit(&w.state().session, &json!({"id": dav_task})).unwrap();
    assert_eq!(form.editing(), Some(dav_task));
    assert_eq!(form.subject(), "Read-only DAV task");

    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        w.ctx.set_theme(theme);
        w.run();
    }
    let ctx = w.ctx.clone();
    let app = w.state_mut();
    ctx.run_ui(egui::RawInput::default(), |ui| {
        egui::Window::new("task_ro").show(ui.ctx(), |ui| {
            let _ = form.show(app, ui);
        });
    })
    .drop_without_applying_deltas();

    // W2.2.13: add_hint never says "for now" when no Microsoft To Do account exists.
    assert_eq!(add_hint(w.state(), false), "Add a task on this computer");
    assert_eq!(add_hint(w.state(), true), "Add a task due today on this computer");

    // W2.2.14: widgets::place_name uses host_shown for DAV account without email/name,
    // TaskForm::new ignores CalDAV account, and short window (< 450px) renders left pane scrollable.
    assert_eq!(crate::widgets::place_name(&w.state().session.mailbox, dav_id), "cloud.example.org");
    let form_new = crate::forms::task::TaskForm::new(&w.state().session, &json!({"account": dav_id}));
    assert_ne!(form_new.category_account(), dav_id);
    let ctx = w.ctx.clone();
    let app = w.state_mut();
    ctx.run_ui(
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 320.0))), ..Default::default() },
        |ui| {
            app.ui(ui);
        },
    )
    .drop_without_applying_deltas();
}

#[test]
fn dav_connection_name_strips_control_and_format_chars_before_fallback() {
    use mailcraft_model::{Account, AccountKind, DavServer};
    let a = Account {
        kind: AccountKind::Imap,
        name: "\u{200b}\u{202e}".into(),
        email: "\u{200b}".into(),
        dav: Some(DavServer { calendar_homes: vec!["https://cloud.example.org/dav/".into()], ..Default::default() }),
        ..Default::default()
    };
    assert_eq!(dav_connection_name(&a), "cloud.example.org");
}

#[test]
fn duplicate_dav_account_names_are_disambiguated_in_list_labels() {
    use mailcraft_model::{Account, AccountKind, DavCollectionState, DavServer, Mailbox};
    let mut m = Mailbox::default();
    let a1 = m.add_account(Account {
        kind: AccountKind::Imap,
        name: "Work".into(),
        email: "alice@example.com".into(),
        dav: Some(DavServer {
            collections: vec![DavCollectionState {
                href: "https://dav1.example.com/tasks/".into(),
                name: "Tasks".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    });
    let a2 = m.add_account(Account {
        kind: AccountKind::Imap,
        name: "Work".into(),
        email: "bob@example.org".into(),
        dav: Some(DavServer {
            collections: vec![DavCollectionState {
                href: "https://dav2.example.org/tasks/".into(),
                name: "Tasks".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    });
    let a3 = m.add_account(Account {
        kind: AccountKind::Imap,
        name: "Personal".into(),
        email: "me@home.org".into(),
        dav: Some(DavServer {
            collections: vec![DavCollectionState {
                href: "https://dav3.example.org/tasks/".into(),
                name: "Home".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    });

    let lists = visible_vtodo_lists(&m, true, AccountChoice::All);
    assert_eq!(lists.len(), 3);
    assert_eq!(lists[0].1, "Tasks (Work · alice@example.com)");
    assert_eq!(lists[1].1, "Tasks (Work · bob@example.org)");
    assert_eq!(lists[2].1, "Home (Personal)");
    let _ = (a1, a2, a3);
}
