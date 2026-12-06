// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A series on a calendar server changed from here (#209 D6): the whole of it, and a day of it
//! skipped, written into the server's own document; what can't be yet is refused.

use mailcraft_model::Id;
use serde_json::json;

use super::*;
use crate::Session;

const ZONE: &str = "BEGIN:VTIMEZONE\r\nTZID:Europe/Berlin\r\nBEGIN:STANDARD\r\nDTSTART:19701025T030000\r\nRRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nTZNAME:CET\r\nEND:STANDARD\r\nBEGIN:DAYLIGHT\r\nDTSTART:19700329T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nTZNAME:CEST\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\n";

/// Mondays at nine in Berlin from 2 November 2026, eight of them, the 9th skipped.
const RULE: &str = "RRULE:FREQ=WEEKLY;BYDAY=MO;COUNT=8";

fn weekly() -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Example//EN\r\n{ZONE}BEGIN:VEVENT\r\nUID:s\r\nDTSTART;TZID=Europe/Berlin:20261102T090000\r\nDTEND;TZID=Europe/Berlin:20261102T093000\r\n{RULE}\r\nEXDATE;TZID=Europe/Berlin:20261109T090000\r\nSUMMARY:Jour fixe\r\nX-OTHER-PROGRAM:kept\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

/// The series `doc` read in as `s.ics`, with a mailbox file (so its document is kept): the
/// session, the account, the series and the folder.
fn kept(tag: &str, doc: &str) -> (Session, Id, Id, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("mc-dav-series-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (mut s, id) = session();
    s.path = Some(dir.join("mailbox.mailcraft"));
    apply(&mut s, id, Some(listing()), vec![read(vec![change("s.ics", "\"1\"", doc)], true, true, "t1")]);
    let series = s.mailbox.events.values().find(|e| e.recurrence.is_some()).unwrap().id;
    (s, id, series, dir)
}

fn day(iso: &str) -> mailcraft_time::Date {
    mailcraft_time::Date::parse_iso(iso).unwrap()
}

/// What is put is taken, and read back as the server would have it: the series here is as it went.
fn read_back(s: &mut Session, id: Id, body: &str) -> mailcraft_model::Event {
    let server = server_of(s, id);
    let updated = vec![mailcraft_model::DavUpdated { href: format!("{COLLECTION}s.ics"), outcome: mailcraft_model::DavPutOver::Done }];
    let download = mailcraft_model::DavDownload { account: id, email: "ada@example.org".into(), server, updated, ..Default::default() };
    s.run("sync.applyDav", &json!({"result": download})).unwrap();
    apply(s, id, None, vec![read(vec![change("s.ics", "\"2\"", body)], false, true, "t2")]);
    assert!(updates(s, id).is_empty(), "nothing more to send");
    (**s.mailbox.events.values().find(|e| e.recurrence.is_some()).unwrap()).clone()
}

#[test]
fn a_whole_series_is_changed_there_and_its_rule_stays_as_the_server_wrote_it() {
    let (mut s, id, series, dir) = kept("whole-series", &weekly());
    s.run("calendar.edit", &json!({"id": series, "title": "Wochenrunde"})).unwrap();
    let up = updates(&mut s, id);
    assert_eq!(up.len(), 1);
    let body = &up[0].body;
    assert_eq!((up[0].href.as_str(), up[0].etag.as_str()), (format!("{COLLECTION}s.ics").as_str(), "\"1\""));
    for kept in [RULE, "EXDATE;TZID=Europe/Berlin:20261109T090000", "X-OTHER-PROGRAM:kept", "SUMMARY:Wochenrunde", "TZID:Europe/Berlin"] {
        assert!(body.contains(kept), "{kept}:\n{body}");
    }
    assert!(!body.contains("Jour fixe"));
    let back = read_back(&mut s, id, body);
    assert_eq!((back.title.as_str(), back.exceptions.as_slice()), ("Wochenrunde", [day("2026-11-09")].as_slice()));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_day_deleted_is_skipped_by_the_series_there_and_nothing_else_changes() {
    let (mut s, id, series, dir) = kept("skip", &weekly());
    s.run("calendar.delete", &json!({"id": series, "occurrence": "2026-11-23"})).unwrap();
    let up = updates(&mut s, id);
    assert_eq!(up.len(), 1, "the series is changed, not deleted");
    assert!(super::deletes(&mut s, id).is_empty());
    let body = &up[0].body;
    for kept in [RULE, "SUMMARY:Jour fixe", "X-OTHER-PROGRAM:kept", "DTSTART;TZID=Europe/Berlin:20261102T090000"] {
        assert!(body.contains(kept), "{kept}:\n{body}");
    }
    let back = read_back(&mut s, id, body);
    assert_eq!(back.exceptions, [day("2026-11-09"), day("2026-11-23")]);
    assert_eq!(s.mailbox.events.values().filter(|e| e.origin.account == id).count(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn days_deleted_together_go_up_in_one_change_of_the_series() {
    let (mut s, id, series, dir) = kept("batch", &weekly());
    s.run("calendar.delete", &json!({"items": [{"id": series, "day": "2026-11-16"}, {"id": series, "day": "2026-11-30"}]})).unwrap();
    let up = updates(&mut s, id);
    assert_eq!(up.len(), 1);
    let back = read_back(&mut s, id, &up[0].body);
    assert_eq!(back.exceptions, [day("2026-11-09"), day("2026-11-16"), day("2026-11-30")]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_series_moved_is_written_with_its_rule_and_skipped_days_anew() {
    // Ending at the last one's start: moved later, the rule as the server wrote it would end
    // before the last one (an end is an instant, RFC 5545 section 3.3.10).
    let until = "RRULE:FREQ=WEEKLY;BYDAY=MO;UNTIL=20261221T080000Z";
    let (mut s, id, series, dir) = kept("moved", &weekly().replace(RULE, until));
    let before = s.mailbox.event(series).unwrap().clone();
    // An hour later (the calendar here is by UTC: nine in Berlin is eight).
    let (start, end) = (before.start.add_minutes(60), before.end.add_minutes(60));
    s.run("calendar.edit", &json!({"id": series, "start": start.iso(), "end": end.iso()})).unwrap();
    let up = updates(&mut s, id);
    assert_eq!(up.len(), 1);
    assert!(!up[0].body.contains("EXDATE;TZID=Europe/Berlin:20261109T090000") && !up[0].body.contains(until), "{}", up[0].body);
    let back = read_back(&mut s, id, &up[0].body);
    assert_eq!((back.start, back.end), (start, end));
    assert_eq!(back.exceptions, [day("2026-11-09")], "the skipped day is still skipped at its new time");
    assert_eq!(back.recurrence, before.recurrence);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_day_of_a_series_of_whole_days_or_by_utc_is_skipped_as_the_server_names_it() {
    let whole = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:w\r\nDTSTART;VALUE=DATE:20261102\r\nDTEND;VALUE=DATE:20261103\r\nRRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY:Urlaub\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let utc = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:u\r\nDTSTART:20261102T100000Z\r\nDTEND:20261102T110000Z\r\nRRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY:Stand-up\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    for (tag, doc, said) in [("whole", whole, "EXDATE;VALUE=DATE:20261104"), ("utc", utc, "EXDATE:20261104T100000Z")] {
        let (mut s, id, series, dir) = kept(tag, doc);
        s.run("calendar.delete", &json!({"id": series, "occurrence": "2026-11-04"})).unwrap();
        let up = updates(&mut s, id);
        assert!(up[0].body.contains(said), "{tag}:\n{}", up[0].body);
        assert_eq!(read_back(&mut s, id, &up[0].body).exceptions, [day("2026-11-04")], "{tag}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// The weekly series with its 16 November moved to ten, there.
fn with_a_changed_day() -> String {
    weekly().replace(
        "END:VEVENT\r\nEND:VCALENDAR",
        "END:VEVENT\r\nBEGIN:VEVENT\r\nUID:s\r\nRECURRENCE-ID;TZID=Europe/Berlin:20261116T090000\r\nDTSTART;TZID=Europe/Berlin:20261116T100000\r\nDTEND;TZID=Europe/Berlin:20261116T103000\r\nSUMMARY:Jour fixe (später)\r\nEND:VEVENT\r\nEND:VCALENDAR",
    )
}

#[test]
fn what_cant_be_written_yet_is_refused_and_nothing_waits() {
    let (mut s, id, series, dir) = kept("refused", &weekly());
    // One day changed on its own.
    let one = s.run("calendar.edit", &json!({"id": series, "occurrence": "2026-11-16", "title": "Nur heute"}));
    assert!(one.unwrap_err().to_string().contains("can't be changed on its own"));
    assert!(s.mailbox.event_changes.is_empty());
    let _ = std::fs::remove_dir_all(dir);
    // A series with a day changed on its own there: neither it nor a day of it, nor that day;
    // the whole of it can be deleted.
    let (mut s, id2, series, dir) = kept("changed-day", &with_a_changed_day());
    let moved = s.mailbox.events.values().find(|e| !e.origin.series.is_empty()).unwrap().id;
    let skipped = s.mailbox.event(series).unwrap().exceptions.clone();
    for (n, v) in [
        json!({"id": series, "title": "Anders"}),
        json!({"id": series, "occurrence": "2026-11-23"}),
        json!({"items": [{"id": series, "day": "2026-11-23"}]}),
        json!({"id": moved, "title": "Anders"}),
        json!({"id": moved}),
    ]
    .into_iter()
    .enumerate()
    {
        let cmd = if n == 0 || n == 3 { "calendar.edit" } else { "calendar.delete" };
        let r = s.run(cmd, &v);
        assert!(r.is_err(), "{n}");
    }
    assert!(s.mailbox.event_changes.is_empty() && s.mailbox.event(series).unwrap().exceptions == skipped);
    s.run("calendar.delete", &json!({"id": series})).unwrap();
    assert_eq!(super::deletes(&mut s, id2).len(), 1);
    let _ = id;
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_change_waiting_when_another_program_changes_a_day_there_is_given_up_and_the_series_read_again() {
    let (mut s, id, series, dir) = kept("their-day", &weekly());
    s.run("calendar.edit", &json!({"id": series, "title": "Wochenrunde"})).unwrap();
    assert_eq!(updates(&mut s, id).len(), 1);
    // Before it goes, a read brings the series with a day changed on its own: the change can't
    // be written into that document, so it would wait for good.
    let out = apply(&mut s, id, None, vec![read(vec![change("s.ics", "\"2\"", &with_a_changed_day())], false, true, "t2")]);
    assert!(updates(&mut s, id).is_empty());
    assert!(s.mailbox.event_changes.is_empty(), "nothing waits");
    assert_eq!(out["kept"], json!(["Jour fixe"]), "the owner is told");
    // Read whole again, which brings the server's version.
    let dav = s.mailbox.account(id).unwrap().dav.as_ref().unwrap();
    assert!(dav.collections.iter().all(|c| c.sync_token.is_empty() && c.ctag.is_empty()));
    assert_eq!(s.mailbox.event(series).unwrap().origin.change_key, "");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_series_made_whole_days_has_its_rule_written_anew_to_end_on_a_day() {
    let doc = weekly().replace(RULE, "RRULE:FREQ=WEEKLY;BYDAY=MO;UNTIL=20261221T080000Z");
    let (mut s, id, series, dir) = kept("whole-days", &doc);
    let first = s.mailbox.event(series).unwrap().start.date;
    s.run("calendar.edit", &json!({"id": series, "allDay": true, "start": first.iso(), "end": first.iso()})).unwrap();
    let up = updates(&mut s, id);
    assert_eq!(up.len(), 1);
    // A rule of whole days ends on a date, as its start is one (RFC 5545 section 3.3.10).
    let rule = up[0].body.lines().find(|l| l.starts_with("RRULE:")).unwrap();
    assert!(!rule.contains("T080000Z"), "{}", up[0].body);
    let back = read_back(&mut s, id, &up[0].body);
    assert!(back.all_day && back.recurrence.is_some());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_day_deleted_while_the_last_change_was_on_its_way_goes_up_after_it() {
    let (mut s, id, series, dir) = kept("while-out", &weekly());
    s.run("calendar.delete", &json!({"id": series, "occurrence": "2026-11-16"})).unwrap();
    let sent = updates(&mut s, id);
    // Another day, while the first went: the server takes the first, and the second waits over it.
    s.run("calendar.delete", &json!({"id": series, "occurrence": "2026-11-30"})).unwrap();
    let server = server_of(&s, id);
    let updated = vec![mailcraft_model::DavUpdated { href: format!("{COLLECTION}s.ics"), outcome: mailcraft_model::DavPutOver::Done }];
    let download = mailcraft_model::DavDownload { account: id, email: "ada@example.org".into(), server, updated, ..Default::default() };
    s.run("sync.applyDav", &json!({"result": download})).unwrap();
    apply(&mut s, id, None, vec![read(vec![change("s.ics", "\"2\"", &sent[0].body)], false, true, "t2")]);
    assert_eq!(s.mailbox.event(series).unwrap().exceptions, [day("2026-11-09"), day("2026-11-16"), day("2026-11-30")]);
    let up = updates(&mut s, id);
    assert_eq!(up.len(), 1, "the second day isn't lost");
    assert_eq!(up[0].etag, "\"2\"");
    let back = {
        let server = server_of(&s, id);
        let updated = vec![mailcraft_model::DavUpdated { href: format!("{COLLECTION}s.ics"), outcome: mailcraft_model::DavPutOver::Done }];
        let download = mailcraft_model::DavDownload { account: id, email: "ada@example.org".into(), server, updated, ..Default::default() };
        s.run("sync.applyDav", &json!({"result": download})).unwrap();
        apply(&mut s, id, None, vec![read(vec![change("s.ics", "\"3\"", &up[0].body)], false, true, "t3")]);
        s.mailbox.event(series).unwrap().exceptions.clone()
    };
    assert_eq!(back, [day("2026-11-09"), day("2026-11-16"), day("2026-11-30")]);
    assert!(updates(&mut s, id).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}
