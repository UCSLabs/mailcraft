// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Two rules of an IMAP account that would move one message to different folders aren't kept on
//! its server together (#2058): the Rules dialog says so under each, naming the other rule and
//! both folders, and the builder says it of a new one. The account and its server are synthetic.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

use super::*;
use crate::{MailApp, Services};

/// 2026-09-21T13:46:40Z.
const NOW: i64 = 1_790_000_000;

/// A window with an IMAP account whose server runs MailCraft's script (none yet), its folders
/// INBOX/Lists and INBOX/Reports, and the rules "Lists" and "Weekly", each moving mail to one of
/// them. The window, the account and the two folders.
fn window() -> (MailApp, Id, Id, Id) {
    let mut app = MailApp::new(Session::at(mailcraft_model::Mailbox::with_local_account("", ""), NOW, 0), Services::default());
    app.autosave = false;
    let account =
        app.execute("account.add", json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}})).unwrap()["id"].as_u64().unwrap();
    let inbox = app.session.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    app.session.mailbox.folder_mut(inbox).unwrap().remote = "INBOX".into();
    let mut folder = |name: &str| {
        let id = app.execute("folder.new", json!({"name": name, "parent": inbox})).unwrap()["id"].as_u64().unwrap();
        app.session.mailbox.folder_mut(id).unwrap().remote = format!("INBOX/{name}");
        id
    };
    let (lists, reports) = (folder("Lists"), folder("Reports"));
    let state = json!({"extensions": ["fileinto", "imap4flags", "vacation"], "scripts": [], "script": null});
    app.execute("sync.applySieve", json!({"account": account, "state": state})).unwrap();
    for (name, word, to) in [("Lists", "list", lists), ("Weekly", "report", reports)] {
        let rule = json!({"name": name, "account": account, "conditions": [{"type": "subjectContains", "value": word}], "actions": [{"type": "moveTo", "value": to}]});
        app.execute("rules.add", rule).unwrap();
    }
    (app, account, lists, reports)
}

fn harness(app: MailApp) -> Harness<'static, MailApp> {
    let mut h = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1100.0, 1400.0)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

#[test]
fn each_rule_says_which_other_rule_and_folders_keep_both_off_the_server() {
    let (mut app, account, _, reports) = window();
    app.execute("ui.dialog", json!({"name": "rules", "account": account})).unwrap();
    let mut h = harness(app);
    // Under each rule, as its row says it (and its tooltip shows it whole).
    for (row, said) in [
        "Only on this computer for now: it and the rule \"Weekly\" can both match one message and move it to different folders (\"Lists\" and \"Reports\"): the server would file it into both, and MailCraft into one",
        "Only on this computer for now: it and the rule \"Lists\" can both match one message and move it to different folders (\"Reports\" and \"Lists\"): the server would file it into both, and MailCraft into one",
    ]
    .into_iter()
    .enumerate()
    {
        let pencil = h.get_all_by_label("Change this rule").nth(row).unwrap_or_else(|| panic!("row {row}")).rect();
        h.event(egui::Event::PointerMoved(egui::pos2(pencil.min.x - 260.0, pencil.center().y)));
        h.run_steps(40);
        assert!(h.query_by_label_contains(said).is_some(), "not shown under row {row}: {said}");
    }
    h.event(egui::Event::PointerGone);
    h.run_steps(2);
    // Neither offers Keep on Server, which would be refused.
    assert!(h.query_by_label_contains("Keep this rule on the server").is_none());
    // A new rule moving mail elsewhere is said to clash with the last of them, by name.
    {
        let Some(crate::dialogs::Dialog::Form(crate::forms::Form::Rules(f))) = &mut h.state_mut().dialog else { panic!("the Rules dialog is open") };
        f.open = true;
        f.name = "Monthly".into();
        f.conds[0].text = "monthly".into();
        let lists = f.folders.iter().find(|(_, p)| p.ends_with("Lists")).map(|(id, _)| *id).unwrap();
        f.acts[0] = Act { kind: Do::Move, folder: lists, ..f.fresh_action() };
    }
    h.run_steps(3);
    let said = "This rule can't be kept on the server: it and the rule \"Weekly\" can both match one message and move it to different folders (\"Lists\" and \"Reports\")";
    assert!(h.query_by_label_contains(said).is_some(), "not shown: {said}");
    let _ = reports;
}
