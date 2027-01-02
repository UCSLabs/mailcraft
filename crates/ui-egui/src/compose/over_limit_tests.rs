// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The boxes round the files that are more than the account's mail server takes: which show, what
//! they say to the pointer and to a screen reader, and that they follow the message, its From and
//! what the server said. Invented people, files of nothing, and no server.

use egui::{Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mailcraft_model::Attachment;
use mailcraft_model::send_limit::SendLimit;
use serde_json::json;

use crate::MailApp;
use crate::people_view::testing::window;

const MB: usize = 1024 * 1024;

/// The account its server said takes messages of `most` MB, a message being written in it with
/// `files` (each a name and how many MB it has).
fn writing(h: &mut Harness<'_, MailApp>, most: Option<usize>, files: &[(&str, usize)]) -> u64 {
    let app = h.state_mut();
    app.services.open_file = Some(Box::new(|_, _| Ok(())));
    let compose = app
        .run("mail.new", json!({"to": "maya@lumen.example", "subject": "The east entrance", "body": "The plans and the film, as promised."}))
        .unwrap()["compose"]
        .as_u64()
        .unwrap();
    let account = app.session.compose.as_ref().unwrap().account;
    says(app, account, most);
    for (name, size) in files {
        app.session.compose.as_mut().unwrap().attachments.push(Attachment::new(*name, "application/octet-stream", vec![7; size * MB]));
    }
    app.execute("ui.dismissReminder", json!({"all": true})).unwrap();
    h.run_steps(5);
    compose
}

fn says(app: &mut MailApp, account: u64, most: Option<usize>) {
    let a = app.session.mailbox.account_mut(account).unwrap();
    a.kind = mailcraft_model::AccountKind::Imap;
    a.outgoing = Some(mailcraft_model::Server { host: format!("smtp{account}.lumen.example"), port: 587, ..Default::default() });
    let said = SendLimit::said(a, most.map(|n| (n * MB) as u64), None, 100).unwrap();
    mailcraft_engine::cmd::send_limit::note(&mut app.session, account, said);
}

fn at(h: &Harness<'_, MailApp>, kind: &str, index: u64) -> Option<Rect> {
    h.state().hit.rect_in(0, kind, index)
}

/// Which files are marked, and whether the box round them all is there.
fn marked(h: &Harness<'_, MailApp>, files: u64) -> (Vec<bool>, bool) {
    ((0..files).map(|n| at(h, "draftAttachmentTooLarge", n).is_some()).collect(), at(h, "draftAttachmentsTooLarge", 0).is_some())
}

fn point(h: &mut Harness<'_, MailApp>, to: Pos2) {
    h.input_mut().events.push(egui::Event::PointerMoved(to));
    h.run_steps(60);
}

/// The texts drawn that say what is too large.
fn facts(h: &Harness<'_, MailApp>) -> Vec<String> {
    h.output()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text().contains("Too large") => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_file_over_the_limit_is_marked_and_says_so() {
    let mut h = window("view.mail");
    writing(&mut h, Some(10), &[("East entrance.mp4", 9), ("Plans.pdf", 1)]);
    assert_eq!(marked(&h, 2), (vec![true, false], false));
    assert!(facts(&h).is_empty(), "no sentence in the window");
    let fact = "Too large for this account: 12.3 MB when sent, limit 10.0 MB";
    let chip = at(&h, "draftAttachmentTooLarge", 0).unwrap();
    point(&mut h, chip.center());
    assert_eq!(facts(&h), [format!("{fact}\nDouble-click to open East entrance.mp4")]);
    // And to a screen reader, with the file.
    let label = format!("East entrance.mp4  (9.0 MB), {fact}");
    assert!(h.query_all_by_label_contains(&label).next().is_some());
    // It is a warning: Send is as it was, and asks nothing.
    assert!(h.state().session.enabled("compose.send"));
    h.state_mut().run("compose.send", json!({})).unwrap();
    assert!(h.state().session.compose.is_none() && h.state().dialog.is_none());
}

/// A server that limits the files alone counts them as they are, and so does what is said.
#[test]
fn a_limit_of_the_files_alone_says_their_own_size() {
    let mut h = window("view.mail");
    writing(&mut h, None, &[("East entrance.mp4", 9)]);
    let app = h.state_mut();
    let account = app.session.compose.as_ref().unwrap().account;
    let said = SendLimit::said(app.session.mailbox.account(account).unwrap(), None, Some(5 * MB as u64), 200).unwrap();
    mailcraft_engine::cmd::send_limit::note(&mut app.session, account, said);
    h.run_steps(3);
    let label = "East entrance.mp4  (9.0 MB), Too large for this account: 9.0 MB, limit 5.0 MB";
    assert!(h.query_all_by_label_contains(label).next().is_some());
}

/// The text goes with the files, and what it comes to isn't said by how many characters it has.
#[test]
fn a_text_of_the_same_length_that_takes_more_room_counts() {
    let mut h = window("view.mail");
    writing(&mut h, None, &[]);
    let app = h.state_mut();
    app.session.compose.as_mut().unwrap().attachments.push(Attachment::new("plan.bin", "application/octet-stream", vec![7; 1000]));
    let account = app.session.compose.as_ref().unwrap().account;
    let said = SendLimit::said(app.session.mailbox.account(account).unwrap(), Some(64 * 1024), None, 200).unwrap();
    mailcraft_engine::cmd::send_limit::note(&mut app.session, account, said);
    for (letter, over) in [("a", false), ("\u{e9}", true), ("a", false)] {
        h.state_mut().run("compose.set", json!({"body": vec![letter.repeat(100); 200].join("\n")})).unwrap();
        h.run_steps(3);
        assert_eq!(marked(&h, 1), (vec![false], over), "{letter}");
    }
}

/// So does the line of who replies go to, which nothing else of the message says.
#[test]
fn a_change_of_who_replies_go_to_alone_counts() {
    let mut h = window("view.mail");
    writing(&mut h, None, &[]);
    let app = h.state_mut();
    app.session.compose.as_mut().unwrap().attachments.push(Attachment::new("plan.bin", "application/octet-stream", vec![7; 1000]));
    let account = app.session.compose.as_ref().unwrap().account;
    let said = SendLimit::said(app.session.mailbox.account(account).unwrap(), Some(64 * 1024), None, 200).unwrap();
    mailcraft_engine::cmd::send_limit::note(&mut app.session, account, said);
    let many: Vec<String> = (0..2500).map(|n| format!("someone.with.a.name{n}@example.org")).collect();
    for (line, over) in [("", false), (many.join("; ").as_str(), true), ("", false)] {
        h.state_mut().run("compose.set", json!({"replyTo": line})).unwrap();
        h.run_steps(3);
        assert_eq!(marked(&h, 1), (vec![false], over), "{}", line.len());
    }
}

#[test]
fn files_over_it_together_have_one_box_round_them() {
    let mut h = window("view.mail");
    let compose = writing(&mut h, Some(10), &[("East entrance.mp4", 4), ("West entrance.mp4", 4), ("Plans.pdf", 1)]);
    assert_eq!(marked(&h, 3), (vec![false; 3], true));
    let all = at(&h, "draftAttachmentsTooLarge", 0).unwrap();
    for n in 0..3 {
        assert!(all.contains_rect(at(&h, "draftAttachment", n).unwrap()), "{n}");
    }
    let fact = "Too large for this account: 12.3 MB when sent, limit 10.0 MB";
    point(&mut h, all.left_center() + egui::vec2(10.0, 0.0));
    assert_eq!(facts(&h), [fact]);
    let read = |h: &Harness<'_, MailApp>| h.query_all_by_label_contains(fact).filter(|n| n.accesskit_node().label().as_deref() == Some(fact)).count();
    assert_eq!(read(&h), 1);
    // Over a file, the file says its own.
    let file = at(&h, "draftAttachment", 1).unwrap().center();
    point(&mut h, file);
    assert!(facts(&h).is_empty());
    // One file less, and the box is gone at once.
    h.state_mut().execute("compose.removeAttachment", json!({"compose": compose, "index": 0})).unwrap();
    h.step();
    h.step();
    assert_eq!(marked(&h, 2), (vec![false; 2], false));
    assert_eq!(read(&h), 0);
}

#[test]
fn another_from_and_what_its_server_says_count_at_once_and_an_unknown_limit_shows_nothing() {
    let mut h = window("view.mail");
    writing(&mut h, None, &[("East entrance.mp4", 9)]);
    assert_eq!(marked(&h, 1), (vec![false], false));
    let app = h.state_mut();
    let other = app.run("account.add", json!({"email": "ada@corvid.example"})).unwrap()["id"].as_u64().unwrap();
    says(app, other, Some(10));
    h.run_steps(3);
    assert_eq!(marked(&h, 1), (vec![false], false), "another account's limit");
    h.state_mut().run("compose.set", json!({"account": other})).unwrap();
    h.run_steps(2);
    assert_eq!(marked(&h, 1), (vec![true], false));
    says(h.state_mut(), other, Some(50));
    h.run_steps(2);
    assert_eq!(marked(&h, 1), (vec![false], false));
}

/// The least limit there is, and a file with a long name in a narrow window: the boxes stay in it.
#[test]
fn the_boxes_stay_in_the_window_whatever_the_limit() {
    let mut h = window("view.mail");
    writing(&mut h, None, &[]);
    let app = h.state_mut();
    let account = app.session.compose.as_ref().unwrap().account;
    let said = SendLimit::said(app.session.mailbox.account(account).unwrap(), Some(64 * 1024), None, 100).unwrap();
    mailcraft_engine::cmd::send_limit::note(&mut app.session, account, said);
    for n in 0..12 {
        let name = format!("The minutes of the meeting about the long corridor on floor {n}.docx");
        let size = if n == 0 { 90 * 1024 } else { 30 * 1024 };
        app.session.compose.as_mut().unwrap().attachments.push(Attachment::new(name, "application/octet-stream", vec![7; size]));
    }
    h.set_size(egui::vec2(760.0, 600.0));
    h.run_steps(5);
    let (files, all) = marked(&h, 12);
    assert!(files.iter().filter(|f| **f).count() == 1 && all);
    let outer = at(&h, "draftAttachmentsTooLarge", 0).unwrap();
    assert!(outer.max.x <= 760.0, "{outer:?}");
    for n in 0..12 {
        assert!(outer.contains_rect(at(&h, "draftAttachment", n).unwrap()), "{n}");
    }
}

/// Pictures for the eye: nothing over, one over, together over, and both, light and dark.
#[test]
fn pictures_of_the_boxes() {
    let Ok(dir) = std::env::var("MAILCRAFT_SHOTS_DIR") else { return };
    let film = ("East entrance.mp4", 9);
    for theme in ["light", "dark"] {
        for (name, files) in [
            ("none", vec![("Plans.pdf", 1), ("Survey.xlsx", 2)]),
            ("one", vec![film, ("Plans.pdf", 1)]),
            ("together", vec![("East entrance.mp4", 4), ("West entrance.mp4", 4), ("Plans.pdf", 1)]),
            ("both", vec![film, ("West entrance.mp4", 4), ("North entrance.mp4", 4), ("Plans.pdf", 1)]),
        ] {
            for tip in [false, true] {
                let mut h = window("view.mail");
                h.state_mut().execute("ui.theme", json!({"value": theme})).unwrap();
                writing(&mut h, Some(10), &files);
                if tip {
                    let Some(target) = at(&h, "draftAttachmentTooLarge", 0)
                        .map(|r| r.center())
                        .or(at(&h, "draftAttachmentsTooLarge", 0).map(|r| r.left_center() + egui::vec2(10.0, 0.0)))
                    else {
                        continue;
                    };
                    point(&mut h, target);
                }
                let file = format!("limit-{name}{}-{theme}.png", if tip { "-tip" } else { "" });
                h.render().unwrap().save(std::path::Path::new(&dir).join(file)).unwrap();
            }
        }
    }
}
