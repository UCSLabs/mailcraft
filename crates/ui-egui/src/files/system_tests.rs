// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the system hands MailCraft (#505): the command line, a later start, the Finder. A
//! `mailto:` link starts a message with what it says and nothing else; a message file opens in a
//! window of its own; a calendar or contact file is imported only once the owner says so, one
//! question at a time.

use std::path::PathBuf;

use mailcraft_engine::Session;

use crate::dialogs::Dialog;
use crate::{MailApp, Services};

const NOW: i64 = 1_791_993_600;

fn app() -> MailApp {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    a.autosave = false;
    a
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mailcraft-system-open-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const ICS: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Example//EN\r\nBEGIN:VEVENT\r\nUID:handed-1@lumen.example\r\nDTSTAMP:20261014T100000Z\r\nDTSTART:20261020T090000Z\r\nDTEND:20261020T100000Z\r\nSUMMARY:Handed over meeting\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
const VCF: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Robin Handed\r\nN:Handed;Robin;;;\r\nEMAIL:robin@lumen.example\r\nEND:VCARD\r\n";

/// RFC 6068: the recipients (to, cc, bcc), the subject and the body, and nothing that can carry a
/// line break into a header.
#[test]
fn a_mailto_link_from_the_system_starts_a_message_with_what_it_says() {
    let mut a = app();
    a.open_from_system("mailto:maya@lumen.example,sam@lumen.example?cc=lee@lumen.example&bcc=kim@lumen.example&subject=Lunch%20on%20Friday&body=Shall%20we%3F%0D%0ASee%20you");
    let c = a.session.compose.clone().unwrap();
    assert_eq!(c.to, "maya@lumen.example; sam@lumen.example");
    assert_eq!((c.cc.as_str(), c.bcc.as_str(), c.subject.as_str()), ("lee@lumen.example", "kim@lumen.example", "Lunch on Friday"));
    assert!(c.body.plain().starts_with("Shall we?\nSee you"), "{:?}", c.body.plain());

    // A header of the link's own choosing, and line breaks in the subject and the addresses, go
    // nowhere.
    let mut b = app();
    b.open_from_system(
        "MAILTO:x@lumen.example%0D%0ABcc:%20spy@evil.example?subject=Hi%0D%0ABcc:%20spy@evil.example&from=boss@evil.example&in-reply-to=%3Cx%3E",
    );
    let c = b.session.compose.clone().unwrap();
    for field in [&c.to, &c.cc, &c.bcc, &c.subject] {
        assert!(!field.contains('\r') && !field.contains('\n'), "{field:?}");
    }
    assert!(c.bcc.is_empty(), "{:?}", c.bcc);
    assert!(!c.to.contains("boss@") && !c.cc.contains("boss@"));
}

#[test]
fn calendar_and_contact_files_from_the_system_are_imported_only_on_the_owners_word() {
    let dir = scratch("ask");
    let (ics, vcf) = (dir.join("meeting.ics"), dir.join("robin.vcf"));
    std::fs::write(&ics, ICS).unwrap();
    std::fs::write(&vcf, VCF).unwrap();
    let mut a = app();
    let (events, contacts) = (a.session.mailbox.events.len(), a.session.mailbox.contacts.len());
    a.open_from_system(&ics.to_string_lossy());
    // The same file twice is asked about once; the contact file waits its turn.
    a.open_from_system(&ics.to_string_lossy());
    a.open_from_system(&format!("file://{}", vcf.to_string_lossy().replace(' ', "%20")));
    assert_eq!(a.session.mailbox.events.len(), events, "nothing is imported before the owner says so");
    assert!(matches!(&a.dialog, Some(Dialog::CalendarFile(file)) if file.is_of(&ics.to_string_lossy())), "what it holds is shown first");
    assert_eq!(a.opened_waiting.len(), 1);
    // (Add: `calendar_file_tests`.)
    a.dialog = None;

    // The next one is asked once nothing else is; Cancel leaves it.
    super::ask_next(&mut a);
    let Some(Dialog::Confirm { command, params, ask }) = &a.dialog else { panic!("the contact file is asked about next") };
    assert!(command == "file.import" && params["path"].as_str().is_some_and(|path| path.ends_with("robin.vcf")), "{params}");
    assert!(ask.title == "Import Contacts" && ask.text.contains("robin.vcf"), "{}", ask.text);
    a.dialog = None;
    super::ask_next(&mut a);
    assert!(a.dialog.is_none() && a.opened_waiting.is_empty());
    assert_eq!(a.session.mailbox.contacts.len(), contacts);
    let _ = std::fs::remove_dir_all(dir);
}

/// A name that doesn't tell the kind changes nothing: the file's first bytes do, as they would for
/// the import.
#[test]
fn a_file_whose_name_says_no_kind_is_treated_as_what_it_holds() {
    let dir = scratch("nameless");
    let eml = "From: Maya <maya@lumen.example>\r\nSubject: Nameless\r\n\r\nHello.\r\n";
    let mbox = "From maya@lumen.example Wed Oct 14 10:00:00 2026\nFrom: Maya <maya@lumen.example>\nSubject: Nameless\n\nHello.\n";
    // Each with the title of the question it has to wait for; a message opens in a window instead.
    for (name, text, title) in [
        ("meeting", ICS, Some("Import Calendar File")),
        ("meeting.txt", ICS, Some("Import Calendar File")),
        ("robin", VCF, Some("Import Contacts")),
        ("letters", mbox, Some("Import Mail")),
        ("note", eml, None),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        let plain = path.to_string_lossy().into_owned();
        // (`file:///tmp/…`, and on Windows `file:///C:/…`.)
        let url = format!("file:///{}", plain.replace('\\', "/").trim_start_matches('/'));
        for handed in [plain, url] {
            let mut a = app();
            let held = |a: &MailApp| {
                let mb = &a.session.mailbox;
                (mb.events.len(), mb.contacts.len(), mb.messages.len())
            };
            let before = held(&a);
            a.open_from_system(&handed);
            assert_eq!(held(&a), before, "{name}: nothing is imported before the owner says so");
            let asked = match &a.dialog {
                Some(Dialog::Confirm { command, ask, .. }) if command == "file.import" => Some(ask.title.as_str()),
                _ => None,
            };
            assert_eq!(asked, title, "{name}");
            assert_eq!(a.windows.is_empty(), title.is_some(), "{name}: a message is read in a window of its own");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn files_waiting_to_be_asked_about_are_bounded() {
    let mut a = app();
    for i in 0..super::MOST_WAITING + 20 {
        a.open_from_system(&format!("/nowhere/{i}.vcf"));
    }
    // One on screen, the rest waiting, no more than the bound.
    assert!(a.dialog.is_some());
    assert!(a.opened_waiting.len() <= super::MOST_WAITING);
    // The rest are left out, and it says how many.
    let said = |a: &MailApp| a.status_msg.clone().map(|(said, _)| said).unwrap_or_default();
    assert_eq!(said(&a), "19 more were left out: at most 32 files at a time");
    // (One that waits already isn't left out.)
    a.open_from_system("/nowhere/5.vcf");
    assert_eq!(said(&a), "19 more were left out: at most 32 files at a time");
    // With room again, they are counted anew.
    a.dialog = None;
    super::ask_next(&mut a);
    a.open_from_system("/nowhere/a.vcf");
    a.open_from_system("/nowhere/b.vcf");
    assert_eq!(said(&a), "1 more was left out: at most 32 files at a time");
}

/// The same of those that come as bytes, as in the browser.
#[test]
fn files_handed_over_past_the_most_that_wait_are_said_to_be_left_out() {
    let inbox = crate::Inbox::default();
    let mut a =
        MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services { inbox: Some(inbox.clone()), ..Default::default() });
    a.autosave = false;
    for i in 0..40 {
        inbox.lock().unwrap().push(crate::Delivered { name: format!("{i}.ics"), bytes: Ok(ICS.as_bytes().to_vec()), asked: None, pick: 0 });
    }
    super::drain_inbox(&mut a);
    assert!(matches!(a.dialog, Some(Dialog::CalendarFile(_))));
    assert_eq!(a.delivered_waiting.len(), super::MOST_WAITING);
    let said = a.status_msg.clone().map(|(said, _)| said).unwrap_or_default();
    assert_eq!(said, "7 more were left out: at most 32 files at a time");
}

/// A calendar file that isn't there says so and holds nothing up.
#[test]
fn a_calendar_file_that_cannot_be_read_says_so() {
    let mut a = app();
    a.open_from_system("/nowhere/a.ics");
    assert!(a.dialog.is_none() && a.opened_waiting.is_empty());
    assert!(a.status_msg.as_ref().is_some_and(|(said, _)| said.starts_with("a.ics: ")), "{:?}", a.status_msg);
}

/// One too large to look into is asked about unseen, as before.
#[test]
fn a_calendar_file_too_large_to_look_into_is_asked_about() {
    let dir = scratch("large");
    let ics = dir.join("large.ics");
    std::fs::write(&ics, vec![b' '; mailcraft_engine::cmd::calendar::MAX_CALENDAR_FILE + 1]).unwrap();
    let mut a = app();
    a.open_from_system(&ics.to_string_lossy());
    assert!(matches!(&a.dialog, Some(Dialog::Confirm { command, ask, .. }) if command == "file.import" && ask.title == "Import Calendar File"));
    let _ = std::fs::remove_dir_all(dir);
}

/// A drop on the window shows what the file holds, as a file from the system does.
#[test]
fn a_calendar_file_dropped_on_the_window_is_shown_first() {
    let dir = scratch("drop");
    let ics = dir.join("dropped.ics");
    std::fs::write(&ics, ICS).unwrap();
    let mut a = app();
    let events = a.session.mailbox.events.len();
    a.open_path(&ics.to_string_lossy());
    assert!(matches!(&a.dialog, Some(Dialog::CalendarFile(_))));
    assert_eq!(a.session.mailbox.events.len(), events);
    let _ = std::fs::remove_dir_all(dir);
}

/// What waits as bytes is bounded together: one of any size waits when nothing else does.
#[test]
fn bytes_that_wait_are_bounded_and_what_is_left_out_is_said() {
    let inbox = crate::Inbox::default();
    let mut a =
        MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services { inbox: Some(inbox.clone()), ..Default::default() });
    a.autosave = false;
    let hand = |a: &mut MailApp, name: &str, bytes: Vec<u8>| {
        inbox.lock().unwrap().push(crate::Delivered { name: name.into(), bytes: Ok(bytes), asked: None, pick: 0 });
        super::drain_inbox(a);
        (a.delivered_waiting.len(), a.status_msg.clone().map(|(said, _)| said).unwrap_or_default())
    };
    let large = |mb: usize| vec![b' '; mb << 20];
    assert_eq!(hand(&mut a, "shown.ics", ICS.into()).0, 0);
    // (Allocated, never read: the calendar file on screen isn't answered.)
    assert_eq!(hand(&mut a, "1.ics", large(30)).0, 1);
    assert_eq!(hand(&mut a, "2.ics", large(30)), (2, String::new()));
    assert_eq!(hand(&mut a, "3.ics", large(30)), (2, "1 more was left out: at most 64 MB at a time".into()));
    // A small one still finds room, and what was left out stays said.
    assert_eq!(hand(&mut a, "4.ics", ICS.into()).0, 3);
    assert_eq!(hand(&mut a, "5.ics", large(30)), (3, "2 more were left out: at most 64 MB at a time".into()));
    for n in 0..super::MOST_WAITING - 3 {
        hand(&mut a, &format!("small {n}.ics"), ICS.into());
    }
    let both = "1 more was left out: at most 32 files at a time \u{b7} 2 more were left out: at most 64 MB at a time";
    assert_eq!(hand(&mut a, "6.ics", ICS.into()), (super::MOST_WAITING, both.into()));

    a.delivered_waiting.clear();
    assert_eq!(hand(&mut a, "whole.ics", large(70)).0, 1);
}

/// Each file that can't be read is told, beside what was said of the one before, and one that can is shown.
#[test]
fn every_waiting_file_that_cannot_be_read_is_told_and_the_next_is_shown() {
    let dir = scratch("unread");
    let good = dir.join("good.ics");
    std::fs::write(&good, ICS).unwrap();
    let said = |a: &MailApp| a.status_msg.clone().map(|(said, _)| said).unwrap_or_default();
    let mut a = app();
    // (Behind an open dialog.)
    a.open_from_system(&good.to_string_lossy());
    let shown = a.dialog.take();
    assert!(matches!(shown, Some(Dialog::CalendarFile(_))));
    a.set_dialog(shown);
    a.open_from_system("/nowhere/one.ics");
    a.open_from_system("/nowhere/two.ics");
    let next = dir.join("next.ics");
    std::fs::write(&next, ICS.replace("handed-1", "handed-2")).unwrap();
    a.open_from_system(&next.to_string_lossy());
    // The shown one is imported: that stays said too.
    let Some(Dialog::CalendarFile(mut file)) = a.dialog.take() else { panic!("no file is shown") };
    assert!(file.add(&mut a));
    let imported = said(&a);
    assert!(!imported.is_empty());
    super::ask_next(&mut a);
    assert!(matches!(&a.dialog, Some(Dialog::CalendarFile(file)) if file.is_of(&next.to_string_lossy())));
    let all = said(&a);
    assert!(all.starts_with(&imported) && all.contains("one.ics: ") && all.contains("two.ics: "), "{all}");
    assert_eq!(all.matches(" \u{b7} ").count(), imported.matches(" \u{b7} ").count() + 2, "{all}");

    // One after the other, with nothing open; the same one twice is told once.
    let mut a = app();
    for name in ["one", "two", "one"] {
        a.open_from_system(&format!("/nowhere/{name}.ics"));
    }
    let both = said(&a);
    assert!(both.starts_with("one.ics: ") && both.matches("one.ics: ").count() == 1 && both.contains(" \u{b7} two.ics: "), "{both}");
    // What was said of something else is not theirs to keep.
    a.status("Something else");
    a.open_from_system("/nowhere/three.ics");
    assert!(said(&a).starts_with("three.ics: "), "{}", said(&a));
    let _ = std::fs::remove_dir_all(dir);
}

/// How many are left out is said once, as it is now, whatever else is said of files meanwhile.
#[test]
fn how_many_are_left_out_is_said_once() {
    let mut a = app();
    super::no_room_for_one(&mut a, super::NoRoom::Files);
    super::say_of_file(&mut a, "Imported 1 contact");
    super::no_room_for_one(&mut a, super::NoRoom::Files);
    let said = a.status_msg.clone().map(|(said, _)| said).unwrap_or_default();
    assert_eq!(said, "Imported 1 contact \u{b7} 2 more were left out: at most 32 files at a time");
}
