// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

#[test]
fn status_bar_tasks_filters_by_active_task_list() {
    use mailcraft_model::{Account, AccountKind, DavCollectionState, DavServer, Origin, Task};
    use serde_json::json;

    let mut w = crate::people_view::testing::window("view.tasks");
    let s = &mut w.state_mut().session;
    s.dav_enabled = true;
    let acct = Account {
        email: "ada@example.org".into(),
        kind: AccountKind::Imap,
        dav: Some(DavServer {
            collections: vec![
                DavCollectionState { href: "https://dav.example.org/l1/".into(), components: vec!["VTODO".into()], ..Default::default() },
                DavCollectionState { href: "https://dav.example.org/l2/".into(), components: vec!["VTODO".into()], ..Default::default() },
            ],
            ..Default::default()
        }),
        ..Default::default()
    };
    let id = s.mailbox.add_account(acct);
    s.mailbox.add_task(Task {
        title: "L1 open 1".into(),
        list: "https://dav.example.org/l1/".into(),
        origin: Origin { account: id, id: "https://dav.example.org/l1/a.ics#a".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.add_task(Task {
        title: "L1 open 2".into(),
        list: "https://dav.example.org/l1/".into(),
        origin: Origin { account: id, id: "https://dav.example.org/l1/b.ics#b".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.add_task(Task {
        title: "L1 done".into(),
        list: "https://dav.example.org/l1/".into(),
        completed: Some(1),
        origin: Origin { account: id, id: "https://dav.example.org/l1/c.ics#c".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.add_task(Task {
        title: "L2 open".into(),
        list: "https://dav.example.org/l2/".into(),
        origin: Origin { account: id, id: "https://dav.example.org/l2/d.ics#d".into(), ..Default::default() },
        ..Default::default()
    });
    s.run("view.taskList", &json!({"account": id, "value": "https://dav.example.org/l1/"})).unwrap();
    assert_eq!(mailcraft_engine::cmd::tasks::open_count(s), 2);
    w.run();
}
