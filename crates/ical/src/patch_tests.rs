// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An event changed here, written into the server's document: only what changed is replaced.
use super::*;
use proptest::prelude::*;

/// A server's document of one event, with what MailCraft doesn't read: an alarm, an attachment,
/// another program's property, a long folded line, and a zone.
const RAW: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Example//Server//EN\r\nBEGIN:VTIMEZONE\r\nTZID:Europe/Berlin\r\nBEGIN:STANDARD\r\nDTSTART:19701025T030000\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:abc-1\r\nDTSTAMP:20261101T080000Z\r\nDTSTART;TZID=Europe/Berlin:20261201T100000\r\nDTEND;TZID=Europe/Berlin:20261201T110000\r\nSUMMARY:Alt\r\nLOCATION:Raum 1\r\nSEQUENCE:3\r\nX-APPLE-TRAVEL-ADVISORY-BEHAVIOR:AUTOMATIC\r\nATTACH;FMTTYPE=application/pdf:https://example.org/a-very-long-address-that-is-folded-over\r\n -two-lines.pdf\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Erinnerung\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

/// What the writer makes of the event as it is now: another title and time, no location, and a
/// zone the server's document doesn't have.
const FRESH: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//MailCraft//MailCraft//EN\r\nBEGIN:VTIMEZONE\r\nTZID:Europe/Berlin\r\nEND:VTIMEZONE\r\nBEGIN:VTIMEZONE\r\nTZID:Asia/Bangkok\r\nBEGIN:STANDARD\r\nDTSTART:19700101T000000\r\nTZOFFSETFROM:+0700\r\nTZOFFSETTO:+0700\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:abc-1\r\nDTSTAMP:20261122T120000Z\r\nDTSTART;TZID=Asia/Bangkok:20261202T090000\r\nDTEND;TZID=Asia/Bangkok:20261202T100000\r\nSUMMARY:Neu\r\nDESCRIPTION:Mit Notiz\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

#[test]
fn only_what_changed_is_replaced_and_everything_else_stays_as_it_came() {
    let out = patch_event(RAW, FRESH, &["SUMMARY", "LOCATION", "DESCRIPTION", "DTSTART", "DTEND", "DURATION"]).unwrap();
    for kept in [
        "X-APPLE-TRAVEL-ADVISORY-BEHAVIOR:AUTOMATIC",
        "ATTACH;FMTTYPE=application/pdf:https://example.org/a-very-long-address-that-is-folded-over\r\n -two-lines.pdf",
        "BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Erinnerung\r\nTRIGGER:-PT15M\r\nEND:VALARM",
        "PRODID:-//Example//Server//EN",
        "UID:abc-1",
    ] {
        assert!(out.contains(kept), "{kept} kept:\n{out}");
    }
    assert!(out.contains("SUMMARY:Neu") && !out.contains("SUMMARY:Alt"));
    assert!(out.contains("DTSTART;TZID=Asia/Bangkok:20261202T090000") && !out.contains("20261201T100000"));
    assert!(out.contains("DESCRIPTION:Mit Notiz"), "the event's own description, not the alarm's");
    assert!(!out.contains("LOCATION:"), "a location taken away is gone");
    assert!(out.contains("SEQUENCE:4") && !out.contains("SEQUENCE:3"));
    assert!(out.contains("DTSTAMP:20261122T120000Z") && !out.contains("DTSTAMP:20261101"));
    // The zone it now names is added once, before the event; the one it had stays as it was.
    assert_eq!(out.matches("TZID:Asia/Bangkok").count(), 1);
    assert_eq!(out.matches("BEGIN:VTIMEZONE").count(), 2);
    assert!(out.contains("TZOFFSETFROM:+0200"), "the server's own zone, not the writer's empty one");
    assert!(out.find("TZID:Asia/Bangkok") < out.find("BEGIN:VEVENT"));
    // And it reads back as the changed event.
    let events = crate::parse(&out, &|_| 0).events;
    assert_eq!(events.len(), 1);
    assert_eq!(events.first().map(|e| e.title.as_str()), Some("Neu"));
}

#[test]
fn what_else_changed_is_taken_too_and_the_reminder_is_set_anew() {
    let fresh = FRESH.replace(
        "END:VEVENT",
        "CATEGORIES:Arbeit\r\nCLASS:PRIVATE\r\nRRULE:FREQ=WEEKLY\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Reminder\r\nTRIGGER:-PT30M\r\nEND:VALARM\r\nEND:VEVENT",
    );
    let raw = RAW.replace("SEQUENCE:3", "SEQUENCE:3\r\nCATEGORIES:Alt\r\nRRULE:FREQ=DAILY");
    let out = patch_event(&raw, &fresh, &["CATEGORIES", "CLASS", "RRULE", "VALARM"]).unwrap();
    for (now, gone) in [("CATEGORIES:Arbeit", "CATEGORIES:Alt"), ("RRULE:FREQ=WEEKLY", "RRULE:FREQ=DAILY"), ("TRIGGER:-PT30M", "TRIGGER:-PT15M")] {
        assert!(out.contains(now) && !out.contains(gone), "{now} instead of {gone}:\n{out}");
    }
    assert!(out.contains("CLASS:PRIVATE"));
    assert_eq!(out.matches("BEGIN:VALARM").count(), 1);
    assert_eq!(out.matches("END:VALARM").count(), 1);
    // Not named: what the server has stays.
    let out = patch_event(&raw, &fresh, &[]).unwrap();
    assert!(out.contains("CATEGORIES:Alt") && out.contains("TRIGGER:-PT15M") && !out.contains("CLASS:"));
    // Taken away: the alarm is gone.
    let out = patch_event(&raw, FRESH, &["VALARM"]).unwrap();
    assert!(!out.contains("VALARM"), "{out}");
}

#[test]
fn a_document_of_more_than_one_event_or_out_of_order_is_not_changed() {
    let two = RAW.replace(
        "END:VEVENT\r\nEND:VCALENDAR",
        "END:VEVENT\r\nBEGIN:VEVENT\r\nUID:abc-1\r\nRECURRENCE-ID:20261208T100000Z\r\nEND:VEVENT\r\nEND:VCALENDAR",
    );
    assert!(patch_event(&two, FRESH, &[]).is_none());
    assert!(patch_event("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nEND:VCALENDAR\r\n", FRESH, &[]).is_none());
    assert!(patch_event(" folded first\r\n", FRESH, &[]).is_none());
    assert!(patch_event(RAW, "", &[]).is_none());
    // An event inside another component, which nothing would be written into.
    let inside = RAW.replace("BEGIN:VEVENT", "BEGIN:X-FOO\r\nBEGIN:VEVENT").replace("END:VEVENT", "END:VEVENT\r\nEND:X-FOO");
    assert!(patch_event(&inside, FRESH, &["SUMMARY"]).is_none());
}

#[test]
fn what_did_not_change_is_not_written_anew() {
    // A title with a joiner, a place and a description with parameters: only the time changed.
    let raw = RAW.replace("SUMMARY:Alt\r\n", "SUMMARY;LANGUAGE=fa:می\u{200c}خواهم 👩\u{200d}🚀\r\nDESCRIPTION;ALTREP=\"cid:x\":Lang\r\n");
    let out = patch_event(&raw, FRESH, &TIMES).unwrap();
    for kept in ["SUMMARY;LANGUAGE=fa:می\u{200c}خواهم 👩\u{200d}🚀", "DESCRIPTION;ALTREP=\"cid:x\":Lang", "LOCATION:Raum 1"] {
        assert!(out.contains(kept), "{kept} kept:\n{out}");
    }
    assert!(out.contains("20261202T090000") && !out.contains("20261201T100000") && !out.contains("SUMMARY:Neu"));
    // Only the title: the times stay as the server wrote them, and no zone is added.
    let out = patch_event(RAW, FRESH, &["SUMMARY"]).unwrap();
    assert!(out.contains("SUMMARY:Neu") && out.contains("DTSTART;TZID=Europe/Berlin:20261201T100000") && !out.contains("Bangkok"), "{out}");
}

#[test]
fn a_changed_reminder_leaves_the_other_alarms() {
    let alarm = |action: &str, rest: &str| format!("BEGIN:VALARM\r\nACTION:{action}\r\n{rest}END:VALARM\r\n");
    // A placeholder and one after the start (the reader takes neither), the reminder, an e-mail.
    let none = alarm("NONE", "TRIGGER;VALUE=DATE-TIME:19760401T005545Z\r\n");
    let late = alarm("DISPLAY", "TRIGGER:PT5M\r\n");
    let mail = alarm("EMAIL", "TRIGGER:-P1D\r\nATTENDEE:mailto:ada@example.org\r\n");
    let own = alarm("AUDIO", "ACKNOWLEDGED:20261101T080000Z\r\nTRIGGER:-PT15M\r\nX-OWN:kept\r\n");
    let start = RAW.find("BEGIN:VALARM").unwrap();
    let end = RAW.find("END:VEVENT").unwrap();
    let with = |alarms: &str| format!("{}{alarms}{}", &RAW[..start], &RAW[end..]);
    let raw = with(&format!("{none}{late}{own}{mail}"));
    let minutes = |doc: &str| crate::parse(doc, &|_| 0).events[0].reminder_minutes;
    assert_eq!(minutes(&raw), Some(15));
    let fresh = FRESH.replace("END:VEVENT", "BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Reminder\r\nTRIGGER:-PT30M\r\nEND:VALARM\r\nEND:VEVENT");
    let out = patch_event(&raw, &fresh, &["VALARM"]).unwrap();
    assert!(out.contains(&format!("{none}{late}")) && out.contains(&mail), "{out}");
    assert!(out.contains("BEGIN:VALARM\r\nACTION:AUDIO\r\nTRIGGER:-PT30M\r\nX-OWN:kept\r\nEND:VALARM\r\n"), "{out}");
    assert_eq!((out.matches("BEGIN:VALARM").count(), minutes(&out)), (4, Some(30)));
    // Taken away: that one alone goes.
    let out = patch_event(&raw, FRESH, &["VALARM"]).unwrap();
    assert!(out.contains(&format!("{none}{late}{mail}")) && !out.contains("X-OWN"), "{out}");
    // None to change: a new one is added, and is what is read.
    let out = patch_event(&with(&format!("{none}{late}")), &fresh, &["VALARM"]).unwrap();
    assert!(out.contains(&format!("{none}{late}")), "{out}");
    assert_eq!(minutes(&out), Some(30));
    assert_eq!(minutes(&patch_event(&with(""), &fresh, &["VALARM"]).unwrap()), Some(30));
}

proptest! {
    #[test]
    fn any_text_never_panics(raw in ".{0,400}", fresh in ".{0,400}") {
        let _ = patch_event(&raw, &fresh, &[]);
        let _ = patch_event(&raw, FRESH, &[]);
        let _ = patch_event(RAW, &fresh, &["VALARM"]);
        let _ = patch_event(&RAW.replace("TRIGGER:-PT15M", &raw), FRESH, &["VALARM", "DTSTART"]);
    }
}

#[test]
fn a_skipped_day_named_in_a_zone_the_document_lacks_brings_that_zone_and_the_rule_stays() {
    // The server's series is by UTC; MailCraft names its skipped day in the zone it keeps it in.
    let raw = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:s\r\nDTSTART:20261201T090000Z\r\nDTEND:20261201T100000Z\r\nRRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY:S\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let fresh = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTIMEZONE\r\nTZID:Asia/Bangkok\r\nBEGIN:STANDARD\r\nDTSTART:19700101T000000\r\nTZOFFSETFROM:+0700\r\nTZOFFSETTO:+0700\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:s\r\nDTSTART;TZID=Asia/Bangkok:20261201T160000\r\nDTEND;TZID=Asia/Bangkok:20261201T170000\r\nRRULE:FREQ=DAILY;COUNT=5;X-WRITTEN=HERE\r\nEXDATE;TZID=Asia/Bangkok:20261203T160000\r\nSUMMARY:S\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let out = patch_event(raw, fresh, &["EXDATE"]).unwrap();
    assert!(out.contains("EXDATE;TZID=Asia/Bangkok:20261203T160000") && out.contains("TZID:Asia/Bangkok\r\n"), "{out}");
    assert!(out.contains("RRULE:FREQ=DAILY;COUNT=5\r\n") && out.contains("DTSTART:20261201T090000Z"), "{out}");
    assert_eq!(crate::parse(&out, &|_| 0).events.first().map(|e| e.exceptions.len()), Some(1));
}

/// A weekly series in Berlin with its 16 November changed there, and something of another program's.
const SERIES: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Example//Server//EN\r\nBEGIN:VTIMEZONE\r\nTZID:Europe/Berlin\r\nBEGIN:STANDARD\r\nDTSTART:19701025T030000\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:s\r\nDTSTART;TZID=Europe/Berlin:20261102T090000\r\nDTEND;TZID=Europe/Berlin:20261102T093000\r\nRRULE:FREQ=WEEKLY;COUNT=8\r\nSUMMARY:Jour fixe\r\nX-OTHER:kept\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:s\r\nRECURRENCE-ID;TZID=Europe/Berlin:20261116T090000\r\nDTSTART;TZID=Europe/Berlin:20261116T100000\r\nDTEND;TZID=Europe/Berlin:20261116T103000\r\nSUMMARY:Später\r\nX-OTHER:day\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

/// What the writer makes of one event titled `title` (the series' own or a day's).
fn fresh(title: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:s\r\nDTSTART;TZID=Europe/Berlin:20261123T090000\r\nDTEND;TZID=Europe/Berlin:20261123T100000\r\nSUMMARY:{title}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

#[test]
fn a_day_of_a_series_is_named_as_the_series_starts() {
    assert_eq!(recurrence_id(SERIES, 21).as_deref(), Some("RECURRENCE-ID;TZID=Europe/Berlin:20261123T090000"));
    let utc = SERIES.replace("DTSTART;TZID=Europe/Berlin:20261102T090000", "DTSTART:20261102T080000Z");
    assert_eq!(recurrence_id(&utc, 30).as_deref(), Some("RECURRENCE-ID:20261202T080000Z"), "into the next month");
    let days = SERIES.replace("DTSTART;TZID=Europe/Berlin:20261102T090000", "DTSTART;VALUE=DATE:20261230");
    assert_eq!(recurrence_id(&days, 3).as_deref(), Some("RECURRENCE-ID;VALUE=DATE:20270102"), "into the next year");
    assert_eq!(recurrence_id("BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n", 1), None);
}

#[test]
fn a_series_and_its_days_are_changed_kept_dropped_and_added_with_the_rest_as_it_came() {
    let master = fresh("Wochenrunde");
    let day = fresh("Nur heute");
    // The series renamed, its changed day kept, and one added.
    let added = [(day.as_str(), "RECURRENCE-ID;TZID=Europe/Berlin:20261123T090000".to_string())];
    let out = patch_series(SERIES, (&master, &["SUMMARY"]), &|_| Instance::Keep, &added).unwrap();
    for kept in [
        "SUMMARY:Wochenrunde",
        "X-OTHER:kept",
        "RRULE:FREQ=WEEKLY;COUNT=8",
        "SUMMARY:Später",
        "X-OTHER:day",
        "SUMMARY:Nur heute",
        "RECURRENCE-ID;TZID=Europe/Berlin:20261123T090000",
    ] {
        assert!(out.contains(kept), "{kept}:\n{out}");
    }
    assert_eq!(out.matches("BEGIN:VEVENT").count(), 3);
    assert!(out.trim_end().ends_with("END:VCALENDAR"));
    // The changed day changed there, the series as it was.
    let changed = fresh("Später, anders");
    let patch = |rid: &str| if rid == "20261116T090000" { Instance::Patch { fresh: &changed, changed: vec!["SUMMARY"] } } else { Instance::Keep };
    let out = patch_series(SERIES, (&master, &[]), &patch, &[]).unwrap();
    assert!(out.contains("SUMMARY:Später, anders") && out.contains("X-OTHER:day") && out.contains("SUMMARY:Jour fixe"), "{out}");
    assert!(out.contains("RECURRENCE-ID;TZID=Europe/Berlin:20261116T090000"));
    // Dropped.
    let out = patch_series(SERIES, (&master, &[]), &|_| Instance::Drop, &[]).unwrap();
    assert!(!out.contains("RECURRENCE-ID") && !out.contains("X-OTHER:day") && out.contains("X-OTHER:kept"), "{out}");
}

#[test]
fn a_document_without_exactly_one_series_is_not_patched() {
    let master = fresh("x");
    let two = SERIES.replace("RECURRENCE-ID;TZID=Europe/Berlin:20261116T090000\r\n", "");
    assert_eq!(patch_series(&two, (&master, &[]), &|_| Instance::Keep, &[]), None);
    assert_eq!(patch_series("not a calendar", (&master, &[]), &|_| Instance::Keep, &[]), None);
}

proptest! {
    #[test]
    fn junk_never_panics_the_series_patch(raw in ".{0,400}", apart in -1000i64..1000) {
        let master = fresh("x");
        let _ = recurrence_id(&raw, apart);
        let added = [(master.as_str(), "RECURRENCE-ID:20261123T090000Z".to_string())];
        let _ = patch_series(&raw, (&master, &["SUMMARY"]), &|_| Instance::Patch { fresh: &master, changed: vec!["SUMMARY"] }, &added);
    }
}
