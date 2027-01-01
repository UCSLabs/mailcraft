// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A long message the owner sent to themselves counts once in its conversation (#3690) also while
//! its two texts are on disk, where line ends that differ give each a name of its own.

use mailcraft_model::FolderKind;

use super::*;

/// A mailbox saved at `path` with a message from the owner to themselves, in Sent Items as it was
/// written and in the Inbox as it arrived: `arrived` of its text and HTML. Both ids.
fn saved(path: &Path, arrived: impl Fn(&str) -> String) -> [Id; 2] {
    let mut mb = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    let account = mb.accounts[0].id;
    let me = Address::new("Avery Quinn", "avery@example.org");
    let text = "Milk, bread, a light bulb for the hall.\n".repeat(60);
    let html = format!("<p>{}</p>", text.replace('\n', "<br>\n"));
    assert!(text.len() > INLINE_MAX);
    let ids = [(FolderKind::Sent, text.clone(), html.clone()), (FolderKind::Inbox, arrived(&text), arrived(&html))].map(|(kind, text, html)| {
        let m = Message {
            folder: mb.folder_of_kind(account, kind).unwrap(),
            subject: "Shopping".into(),
            message_id: "q@example.org".into(),
            from: me.clone(),
            to: vec![me.clone()],
            date: 1_000,
            received: 1_000,
            body: mailcraft_model::Body { text, html: Some(html) },
            ..Default::default()
        };
        mb.add_message(m).unwrap()
    });
    save(path, &mb).unwrap();
    clear_cache();
    ids
}

/// What the reading pane and the list (by conversation, in the Inbox) count of it.
fn counted(s: &mut Session, here: Id) -> (Vec<Id>, usize) {
    s.run("view.conversations", &json!({"value": true})).unwrap();
    s.run("folder.select", &json!({"kind": "inbox"})).unwrap();
    (s.conversation(here).to_vec(), s.rows()[0].size())
}

#[test]
fn a_long_message_sent_to_oneself_counts_once_before_its_text_is_read_and_after() {
    let tmp = Temp::new("self-sent");
    let path = tmp.file();
    let [went, here] = saved(&path, |text| format!("{}\r\n", text.trim_end().replace('\n', "\r\n")));
    let mut s = session_without_bodies(&path);
    assert!([went, here].iter().all(|id| s.mailbox.message(*id).unwrap().body_is_kept()));
    assert_eq!(counted(&mut s, here), (vec![here], 1));
    assert!(s.mailbox.message(here).unwrap().body_is_kept(), "nothing was brought into memory for it");
    for loaded in [here, went] {
        s.load_for_display(loaded).unwrap();
        assert_eq!(counted(&mut s, here), (vec![here], 1));
    }
}

/// One that says something else is shown with what the owner sent, and so is one whose text can't be read.
#[test]
fn a_long_message_that_says_something_else_hides_nothing_while_its_text_is_on_disk() {
    let tmp = Temp::new("self-sent-forged");
    let path = tmp.file();
    let [went, here] = saved(&path, |text| text.replacen("Milk", "Wine", 1));
    assert_eq!(counted(&mut session_without_bodies(&path), here), (vec![went, here], 2));
    let [went, here] = saved(&path, |text| text.replace('\n', "\r\n"));
    let mut s = session_without_bodies(&path);
    s.content_source = Some(Arc::new(Unreadable));
    assert_eq!(counted(&mut s, here), (vec![went, here], 2));
}

/// A text too long to be read for it is compared once it is in memory, without anything else changing.
#[test]
fn a_very_long_message_to_oneself_counts_once_as_soon_as_its_text_is_there() {
    let tmp = Temp::new("self-sent-very-long");
    let path = tmp.file();
    let long = |text: &str| format!("{text}{}", "More of the same words.\n".repeat(60_000));
    let mut mb = open_saved(&path, |text| long(&text.replace('\n', "\r\n")), &long);
    let (s, [went, here]) = (&mut mb.0, mb.1);
    assert_eq!(s.conversation(here).to_vec(), [went, here]);
    for id in [went, here] {
        s.load_for_display(id).unwrap();
    }
    assert_eq!(s.conversation(here).to_vec(), [here]);
}

/// [`saved`], the text of the one sent being `sent` of it, and opened without its bodies.
fn open_saved(path: &Path, arrived: impl Fn(&str) -> String, sent: &dyn Fn(&str) -> String) -> (Session, [Id; 2]) {
    let ids = saved(path, arrived);
    let mut mb = whole(path);
    let m = mb.message_mut(ids[0]).unwrap();
    m.body.text = sent(&m.body.text);
    m.body.html = m.body.html.as_deref().map(sent);
    save(path, &mb).unwrap();
    clear_cache();
    (session_without_bodies(path), ids)
}

/// Its file in memory in one copy and on disk in the other is the same file, and another isn't.
#[test]
fn a_message_to_oneself_counts_once_while_the_file_of_one_copy_is_in_memory() {
    for other in [false, true] {
        let tmp = Temp::new(if other { "self-sent-file-other" } else { "self-sent-file" });
        let path = tmp.file();
        let ids = saved(&path, str::to_string);
        let mut mb = whole(&path);
        for (n, id) in ids.iter().enumerate() {
            let bytes = noise(if other { 7 + n as u64 } else { 7 }, 40_000);
            mb.message_mut(*id).unwrap().attachments.push(Attachment::new("list.bin", "application/octet-stream", bytes));
        }
        save(&path, &mb).unwrap();
        clear_cache();
        let mut s = session_without_bodies(&path);
        let once = |s: &mut Session| counted(s, ids[1]).1 == 1;
        assert_eq!(once(&mut s), !other, "both on disk");
        for id in ids {
            s.load_where(id, |_| true).unwrap();
            assert_eq!(once(&mut s), !other, "{id} in memory");
        }
    }
}

/// Two copies in Sent Items of one message to oneself: none of them counts beside the one that came.
#[test]
fn a_message_to_oneself_copied_in_sent_items_counts_once_in_the_inbox() {
    let tmp = Temp::new("self-sent-twice");
    let path = tmp.file();
    let [went, here] = saved(&path, str::to_string);
    let mut mb = whole(&path);
    let another = |text: Option<&str>, mb: &mut Mailbox| {
        let mut copy = mb.message(went).unwrap().clone();
        copy.id = 0;
        copy.body.text = text.map_or(copy.body.text, str::to_string);
        mb.add_message(copy).unwrap()
    };
    another(None, &mut mb);
    save(&path, &mb).unwrap();
    assert_eq!(counted(&mut session_without_bodies(&path), here), (vec![here], 1));
    // One of them that says something else is shown, wherever it stands among them.
    let odd = another(Some("Something else."), &mut mb);
    another(None, &mut mb);
    save(&path, &mb).unwrap();
    let (thread, n) = counted(&mut session_without_bodies(&path), here);
    assert!(n == 2 && thread.len() == 2 && thread.contains(&odd) && thread.contains(&here), "{thread:?}");
}

/// More of them than are read in a go: the list has the count of one that was opened.
#[test]
fn the_list_counts_as_the_reading_pane_does_once_a_conversation_was_opened() {
    let tmp = Temp::new("self-sent-many");
    let path = tmp.file();
    let ids = saved(&path, |text| text.replace('\n', "\r\n"));
    let mut mb = whole(&path);
    for n in 0..120 {
        for id in ids {
            let mut m = mb.message(id).unwrap().clone();
            (m.id, m.subject, m.message_id) = (0, format!("Shopping {n}"), format!("q{n}@example.org"));
            m.body.text.push_str(&format!("Number {n}."));
            m.body.html = None;
            mb.add_message(m).unwrap();
        }
    }
    save(&path, &mb).unwrap();
    clear_cache();
    let mut s = session_without_bodies(&path);
    s.run("view.conversations", &json!({"value": true})).unwrap();
    s.run("folder.select", &json!({"kind": "inbox"})).unwrap();
    let twice = s.rows().iter().filter(|r| r.size() == 2).map(|r| r.id).next_back().expect("more than are read in a go");
    assert_eq!(s.conversation(twice).len(), 1);
    assert_eq!(s.rows().iter().find(|r| r.id == twice).unwrap().size(), 1);
}

/// Two copies in two Sent Items folders, and none that arrived: neither goes for the other.
#[test]
fn copies_in_two_sent_items_folders_never_hide_each_other() {
    let copy = |id: Id| Message {
        id,
        folder: id,
        subject: "Shopping".into(),
        message_id: "q@example.org".into(),
        from: Address::new("Avery Quinn", "avery@example.org"),
        date: 1_000,
        ..Default::default()
    };
    let (one, two) = (copy(1), copy(2));
    assert!(mailcraft_model::second_copies(&[1, 2].into(), &[&one, &two], |_| false, &|_| None).is_empty());
    assert_eq!(mailcraft_model::second_copies(&[1].into(), &[&one, &two], |_| false, &|_| None), [1].into());
}
