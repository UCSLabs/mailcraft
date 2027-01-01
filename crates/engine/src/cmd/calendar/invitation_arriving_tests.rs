// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Invitations that arrive (#1166).

use mailcraft_model::sync::{FolderDelta, SyncResult};

use super::*;

const NOW: Timestamp = 1_791_993_600; // 2026-10-14 16:00 UTC

struct Arriving {
    s: Session,
    account: Id,
    uid: u32,
}

impl Arriving {
    /// An IMAP account whose Inbox was read before.
    fn new() -> Arriving {
        let mut s = Session::at(mailcraft_model::Mailbox::default(), NOW, 0);
        let added = s.run("account.add", &json!({"email": "ada@example.org", "name": "Ada", "incoming": {"host": "imap.example.org"}}));
        let account = added.unwrap()["id"].as_u64().unwrap();
        let mut a = Arriving { s, account, uid: 0 };
        a.bring(vec![Message { subject: "Old".into(), ..Default::default() }]);
        a
    }

    fn bring(&mut self, new: Vec<Message>) -> Vec<Id> {
        let before = self.s.mailbox.messages.keys().next_back().copied().unwrap_or(0);
        let result = self.result(new, false);
        self.s.run("sync.apply", &json!({"result": result})).unwrap();
        self.s.mailbox.messages.keys().copied().filter(|id| *id > before).collect()
    }

    /// What a run says of these new messages in the Inbox.
    fn result(&mut self, mut new: Vec<Message>, partial: bool) -> SyncResult {
        let inbox = self.s.mailbox.folder_of_kind(self.account, FolderKind::Inbox).unwrap();
        for m in &mut new {
            self.uid += 1;
            (m.uid, m.message_id) = (self.uid, format!("{}@example.org", self.uid));
            if m.date == 0 {
                m.date = NOW - 1_000 + i64::from(self.uid);
            }
        }
        let delta = FolderDelta {
            id: Some(inbox),
            remote: "INBOX".into(),
            kind: FolderKind::Inbox,
            uid_validity: 7,
            uid_seen: self.uid,
            new,
            complete: true,
            ..Default::default()
        };
        SyncResult { account: self.account, folders: vec![delta], partial, ..Default::default() }
    }

    fn one(&mut self, m: Message) -> Id {
        self.bring(vec![m])[0]
    }

    fn events(&self) -> Vec<&Event> {
        self.s.mailbox.events.values().map(Arc::as_ref).collect()
    }

    fn run(&mut self, id: &str, params: Value) -> Value {
        self.s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
    }
}

/// Bo's mail about the meeting `m-1` on October `day` from two to three, with `more` lines.
fn mail(method: &str, day: u8, more: &str) -> Message {
    let ics = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:{method}\r\nBEGIN:VEVENT\r\nUID:m-1\r\nSUMMARY:Design review\r\n\
         DTSTART:202610{day:02}T140000Z\r\nDTEND:202610{day:02}T150000Z\r\nORGANIZER;CN=Bo:mailto:bo@example.org\r\n\
         ATTENDEE;PARTSTAT=NEEDS-ACTION;CN=Ada:mailto:ada@example.org\r\n{more}END:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    Message {
        from: Address::new("Bo", "bo@example.org"),
        to: vec![Address::new("Ada", "ada@example.org")],
        subject: "Design review".into(),
        attachments: vec![Attachment::new("invite.ics", "text/calendar", ics.into_bytes())],
        ..Default::default()
    }
}

#[test]
fn an_invitation_is_on_the_calendar_before_it_is_answered() {
    let mut a = Arriving::new();
    let message = a.one(mail("REQUEST", 15, "BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\n"));
    let events = a.events();
    assert_eq!(events.len(), 1);
    let (event, id) = (events[0].clone(), events[0].id);
    assert_eq!((event.title.as_str(), event.start.date.day, event.show_as), ("Design review", 15, ShowAs::Tentative));
    assert_eq!((listed_answer(&a.s, &event), event.reminder_minutes), (Some(Response::None), None));
    // Nobody is written to, and the message waits for the answer as before.
    let outbox = a.s.mailbox.folder_of_kind(a.account, FolderKind::Outbox).unwrap();
    assert!(!a.s.mailbox.messages.values().any(|m| m.folder == outbox));
    let said = a.run("calendar.invitation", json!({"message": message}));
    assert_eq!((said["answerable"].clone(), said["answered"].clone(), said["event"].clone()), (json!(true), Value::Null, json!(id)));
    assert_eq!(said["conflicts"], json!([]), "the meeting isn't in its own way");
    // It is the one to answer the meeting through, until it is answered.
    assert_eq!(invitation_to_answer(&a.s, id), Some(message));
    a.run("calendar.respond", json!({"message": message, "response": "accept"}));
    let events = a.events();
    assert_eq!((events.len(), events[0].id, events[0].show_as), (1, id, ShowAs::Busy));
    assert_eq!(invitation_to_answer(&a.s, id), None);
}

#[test]
fn declined_it_goes_and_deleted_it_stays_away() {
    let mut a = Arriving::new();
    let message = a.one(mail("REQUEST", 15, ""));
    a.run("calendar.respond", json!({"message": message, "response": "decline"}));
    assert!(a.events().is_empty());
    let mut a = Arriving::new();
    a.one(mail("REQUEST", 15, ""));
    let id = a.events()[0].id;
    a.run("calendar.delete", json!({"id": id}));
    a.one(Message { subject: "Lunch".into(), ..Default::default() });
    assert!(a.events().is_empty());
}

#[test]
fn an_update_moves_it_and_a_cancellation_takes_it_off_while_it_is_not_answered() {
    let mut a = Arriving::new();
    a.one(mail("REQUEST", 15, ""));
    let id = a.events()[0].id;
    a.s.mailbox.event_mut(id).unwrap().categories = vec!["Work".into()];
    a.one(mail("REQUEST", 16, "SEQUENCE:1\r\n"));
    let events = a.events();
    assert_eq!((events.len(), events[0].id, events[0].start.date.day), (1, id, 16));
    assert_eq!(events[0].categories, ["Work"]);
    a.one(mail("CANCEL", 16, "SEQUENCE:2\r\n"));
    assert!(a.events().is_empty());
    // One the owner answered is changed only by the owner.
    let message = a.one(mail("REQUEST", 15, ""));
    a.run("calendar.respond", json!({"message": message, "response": "accept"}));
    a.one(mail("REQUEST", 17, "SEQUENCE:3\r\n"));
    a.one(mail("CANCEL", 17, "SEQUENCE:4\r\n"));
    assert_eq!((a.events().len(), a.events()[0].start.date.day), (1, 15));
}

#[test]
fn one_day_of_a_series_not_answered_yet_moves_and_is_called_off() {
    let mut a = Arriving::new();
    a.one(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=4\r\n"));
    a.one(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n"));
    a.one(mail("CANCEL", 17, "RECURRENCE-ID:20261017T140000Z\r\n"));
    let days = |a: &Arriving| {
        let on = |day| Date::new(2026, 10, day).unwrap();
        super::super::occurrences(&a.s, on(1), on(31)).iter().map(|o| o.start.date.day).collect::<Vec<_>>()
    };
    assert_eq!(days(&a), [15, 18, 20]);
    assert!(a.events().iter().all(|event| event.show_as == ShowAs::Tentative));
}

#[test]
fn what_nobody_should_find_on_the_calendar_is_left_in_the_mail() {
    let left = |m: Message| {
        let mut a = Arriving::new();
        a.one(m);
        assert!(a.events().is_empty());
    };
    // Not from the organizer it names; from the owner; over; without a UID; a mere file.
    left(Message { from: Address::new("Eve", "eve@example.net"), ..mail("REQUEST", 15, "") });
    left(mail("REQUEST", 13, ""));
    left(mail("PUBLISH", 15, ""));
    let mut own = mail("REQUEST", 15, "");
    own.attachments[0] =
        Attachment::new("i.ics", "text/calendar", String::from_utf8_lossy(&own.attachments[0].data).replace("bo@", "ada@").into_bytes());
    own.from = Address::new("Ada", "ada@example.org");
    left(own);
    let mut nameless = mail("REQUEST", 15, "");
    nameless.attachments[0] =
        Attachment::new("i.ics", "text/calendar", String::from_utf8_lossy(&nameless.attachments[0].data).replace("UID:m-1\r\n", "").into_bytes());
    left(nameless);
    // The receiving server says the sender is not who it says.
    let forged = "mx.example.org; dmarc=fail header.from=example.org";
    left(Message { headers: vec![("Authentication-Results".into(), forged.into())], ..mail("REQUEST", 15, "") });
    // Junk; the option off; a calendar the account's server keeps.
    let mut a = Arriving::new();
    a.run("junk.add", json!({"list": "blocked", "entry": "bo@example.org", "account": a.account}));
    a.one(mail("REQUEST", 15, ""));
    assert!(a.events().is_empty());
    let mut a = Arriving::new();
    a.run("calendar.previewInvitations", json!({"value": false}));
    a.one(mail("REQUEST", 15, ""));
    assert!(a.events().is_empty());
    let mut a = Arriving::new();
    let origin = Origin { account: a.account, id: "https://dav.example.org/c/".into(), ..Origin::default() };
    a.s.mailbox.calendars.push(Calendar { id: 900, name: "Work".into(), visible: true, origin, ..Default::default() });
    a.one(mail("REQUEST", 15, ""));
    assert!(a.events().is_empty());
}

/// An account whose server keeps its calendar gets the meeting from there, also before the
/// calendar first came down.
#[test]
fn a_calendar_that_has_not_come_down_yet_is_left_to_its_server() {
    use mailcraft_model::{OAuth, OAuthProvider};
    for (provider, there) in [(OAuthProvider::Microsoft, 0), (OAuthProvider::Google, 1)] {
        let mut a = Arriving::new();
        a.s.mailbox.account_mut(a.account).unwrap().oauth = Some(OAuth { provider, ..Default::default() });
        a.one(mail("REQUEST", 15, ""));
        assert_eq!(a.events().len(), there);
    }
}

/// Asked to tell the organizer, an answer in the calendar goes through the invitation or is refused.
#[test]
fn an_answer_in_the_calendar_that_is_to_be_sent_is_mailed_or_refused() {
    let sent = |a: &Arriving| {
        let outbox = a.s.mailbox.folder_of_kind(a.account, FolderKind::Outbox).unwrap();
        a.s.mailbox.messages.values().filter(|m| m.folder == outbox).count()
    };
    for (code, left) in [("accept", 1), ("decline", 0)] {
        let mut a = Arriving::new();
        a.one(mail("REQUEST", 15, ""));
        let id = a.events()[0].id;
        let said = a.run("calendar.respond", json!({"id": id, "response": code, "send": true, "comment": "See you"}));
        assert_eq!((&said["id"], &said["sent"], sent(&a), a.events().len()), (&json!(id), &json!(true), 1, left));
    }
    // Its invitation is gone: nobody is told, so nothing is said to be.
    let mut a = Arriving::new();
    let message = a.one(mail("REQUEST", 15, ""));
    let id = a.events()[0].id;
    a.s.mailbox.remove_message(message).unwrap();
    assert!(a.s.run("calendar.respond", &json!({"id": id, "response": "accept", "send": true})).is_err());
    assert_eq!(a.events()[0].show_as, ShowAs::Tentative);
    assert_eq!(a.run("calendar.respond", json!({"id": id, "response": "accept"}))["sent"], json!(false));
    // One day of a series can't be told.
    let mut a = Arriving::new();
    a.one(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=3\r\n"));
    let id = a.events()[0].id;
    let day = json!({"id": id, "response": "accept", "send": true, "scope": "occurrence", "occurrence": "2026-10-16"});
    assert!(a.s.run("calendar.respond", &day).is_err());
    assert_eq!((a.events().len(), sent(&a)), (1, 0));
}

#[test]
fn a_first_download_and_a_flood_put_little_on_the_calendar() {
    // What the Inbox had before MailCraft read it may have been answered elsewhere.
    let mut s = Session::at(mailcraft_model::Mailbox::default(), NOW, 0);
    let added = s.run("account.add", &json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}})).unwrap();
    let mut a = Arriving { s, account: added["id"].as_u64().unwrap(), uid: 0 };
    a.one(mail("REQUEST", 15, ""));
    assert!(a.events().is_empty());
    let mut a = Arriving::new();
    let many = (0..arriving::MAX_LOOKED_AT + 20).map(|n| {
        let mut m = mail("REQUEST", 15, "");
        let ics = String::from_utf8_lossy(&m.attachments[0].data).replace("m-1", &format!("m-{n}"));
        m.attachments[0] = Attachment::new("i.ics", "text/calendar", ics.into_bytes());
        m
    });
    a.bring(many.collect());
    assert_eq!(a.events().len(), arriving::MAX_LOOKED_AT);
}

/// `m` of the same meeting, sent when `m` was and `later` seconds.
fn sent(m: Message, later: i64) -> Message {
    Message { date: NOW - 5_000 + later, ..m }
}

#[test]
fn a_run_that_brings_the_newest_first_ends_with_the_latest_word() {
    for (last, on) in [(mail("CANCEL", 15, "SEQUENCE:1\r\n"), None), (mail("REQUEST", 16, "SEQUENCE:1\r\n"), Some(16))] {
        let mut a = Arriving::new();
        let mut run = crate::cmd::account::SyncTotals::default();
        for (m, partial) in [(sent(last, 60), true), (sent(mail("REQUEST", 15, ""), 0), false)] {
            let result = a.result(vec![m], partial);
            crate::cmd::account::apply_sync_part(&mut a.s, &mut run, result).unwrap();
        }
        assert_eq!(a.events().first().map(|event| event.start.date.day), on);
    }
}

/// The day that was moved comes before its series: it is still that day of it, not one more.
#[test]
fn a_moved_day_that_comes_down_before_its_series_is_there_once() {
    let mut a = Arriving::new();
    let mut run = crate::cmd::account::SyncTotals::default();
    let moved = sent(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n"), 60);
    let series = sent(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=2\r\n"), 0);
    for (m, partial) in [(moved, true), (series, false)] {
        let result = a.result(vec![m], partial);
        crate::cmd::account::apply_sync_part(&mut a.s, &mut run, result).unwrap();
    }
    let on = |day| Date::new(2026, 10, day).unwrap();
    let days: Vec<_> = super::super::occurrences(&a.s, on(1), on(31)).iter().map(|o| o.start.date.day).collect();
    assert_eq!(days, [15, 20]);
}

#[test]
fn an_older_invitation_that_comes_late_changes_nothing() {
    let mut a = Arriving::new();
    let update = a.one(sent(mail("REQUEST", 16, "SEQUENCE:1\r\n"), 60));
    a.one(sent(mail("REQUEST", 15, ""), 0));
    assert_eq!((a.events().len(), a.events()[0].start.date.day), (1, 16));
    assert_eq!(invitation_to_answer(&a.s, a.events()[0].id), Some(update));
}

#[test]
fn a_meeting_is_never_answered_through_somebody_elses_message() {
    let mut a = Arriving::new();
    let real = a.one(mail("REQUEST", 15, ""));
    let id = a.events()[0].id;
    a.one(Message { from: Address::new("Eve", "eve@example.net"), ..mail("REQUEST", 16, "SEQUENCE:9\r\n") });
    let failed = vec![("Authentication-Results".into(), "mx.example.org; dmarc=fail header.from=example.org".into())];
    a.one(Message { headers: failed, ..mail("REQUEST", 17, "SEQUENCE:9\r\n") });
    assert_eq!((a.events().len(), a.events()[0].start.date.day), (1, 15));
    assert_eq!(invitation_to_answer(&a.s, id), Some(real));
}

#[test]
fn an_answer_given_for_another_of_the_owners_addresses_counts() {
    let mut a = Arriving::new();
    a.run("account.add", json!({"email": "b@example.org", "incoming": {"host": "imap.example.org"}}));
    // (The other address is listed first.)
    let both = |method: &str, day: u8, more: &str| {
        let mut m = mail(method, day, more);
        let line = "ATTENDEE;PARTSTAT=NEEDS-ACTION;CN=Ada:mailto:ada@example.org\r\n";
        let ics = String::from_utf8_lossy(&m.attachments[0].data).replace(line, &format!("ATTENDEE:mailto:b@example.org\r\n{line}"));
        m.attachments[0] = Attachment::new("i.ics", "text/calendar", ics.into_bytes());
        m
    };
    let message = a.one(both("REQUEST", 15, ""));
    a.run("calendar.respond", json!({"message": message, "response": "accept"}));
    a.one(both("REQUEST", 16, "SEQUENCE:1\r\n"));
    a.one(both("CANCEL", 16, "SEQUENCE:2\r\n"));
    assert_eq!((a.events().len(), a.events()[0].start.date.day, a.events()[0].show_as), (1, 15, ShowAs::Busy));
}

#[test]
fn what_the_owner_and_the_organizer_did_to_a_series_stays_when_it_is_accepted() {
    let mut a = Arriving::new();
    let series = a.one(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=4\r\n"));
    let id = a.events()[0].id;
    a.one(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n"));
    a.one(mail("CANCEL", 17, "RECURRENCE-ID:20261017T140000Z\r\n"));
    let event = a.s.mailbox.event_mut(id).unwrap();
    (event.categories, event.private, event.reminder_minutes) = (vec!["Work".into()], true, Some(45));
    a.run("calendar.respond", json!({"message": series, "response": "accept"}));
    let event = a.s.mailbox.event(id).unwrap();
    assert_eq!(event.exceptions, [16, 17].map(|day| Date::new(2026, 10, day).unwrap()));
    assert_eq!((event.categories.as_slice(), event.private, event.reminder_minutes), (&["Work".to_string()][..], true, Some(45)));
}

#[test]
fn a_series_called_off_takes_its_moved_days_along() {
    let mut a = Arriving::new();
    a.one(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=4\r\n"));
    a.one(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n"));
    assert_eq!(a.events().len(), 2);
    // (Another meeting whose name begins as the series' does is no day of it.)
    a.one(of_dentist(mail("REQUEST", 22, "")));
    a.one(mail("CANCEL", 15, "SEQUENCE:1\r\n"));
    assert_eq!(days(&a), [22]);
}

fn days(a: &Arriving) -> Vec<u8> {
    let on = |day| Date::new(2026, 10, day).unwrap();
    super::super::occurrences(&a.s, on(1), on(31)).iter().map(|o| o.start.date.day).collect()
}

#[test]
fn a_series_declined_or_at_another_time_leaves_no_moved_day_behind() {
    let series = "RRULE:FREQ=DAILY;COUNT=3\r\n";
    let mut a = Arriving::new();
    let message = a.one(mail("REQUEST", 15, series));
    a.one(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n"));
    assert_eq!(days(&a), [15, 17, 20]);
    a.run("calendar.respond", json!({"message": message, "response": "decline"}));
    assert!(a.events().is_empty());
    let mut a = Arriving::new();
    a.one(mail("REQUEST", 15, series));
    a.one(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n"));
    a.one(mail("REQUEST", 22, &format!("SEQUENCE:1\r\n{series}")));
    assert_eq!(days(&a), [22, 23, 24]);
}

#[test]
fn an_undo_does_not_bring_back_the_time_before_an_update() {
    let mut a = Arriving::new();
    a.one(mail("REQUEST", 15, ""));
    let id = a.events()[0].id;
    a.run("calendar.edit", json!({"id": id, "private": true}));
    a.one(mail("REQUEST", 16, "SEQUENCE:1\r\n"));
    let _ = a.s.run("edit.undo", &json!({}));
    assert_eq!((a.events()[0].start.date.day, a.events()[0].private), (16, true));
}

#[test]
fn one_day_of_a_series_answered_in_the_calendar_leaves_the_others_waiting() {
    let mut a = Arriving::new();
    a.one(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=4\r\n"));
    let id = a.events()[0].id;
    a.run("calendar.respond", json!({"id": id, "response": "decline", "scope": "occurrence", "occurrence": "2026-10-16"}));
    let series = a.s.mailbox.event(id).unwrap();
    assert_eq!((series.show_as, listed_answer(&a.s, series)), (ShowAs::Tentative, Some(Response::None)));
    let day = a.events().into_iter().find(|event| event.id != id).unwrap();
    assert_eq!((day.start.date.day, day.show_as, listed_answer(&a.s, day)), (16, ShowAs::Free, Some(Response::Declined)));
    assert_eq!(day.uid, "m-1#20261016T140000Z");
    // The organizer moves that day: it is the one that was answered, not another meeting.
    a.one(mail("REQUEST", 20, "RECURRENCE-ID;TZID=UTC:20261016T140000\r\n"));
    let days: Vec<_> = a.events().iter().map(|event| event.start.date.day).collect();
    assert_eq!(days, [15, 16]);
}

#[test]
fn an_invitation_that_comes_after_its_cancellation_or_its_answer_stays_in_the_mail() {
    let mut a = Arriving::new();
    a.one(sent(mail("CANCEL", 15, "SEQUENCE:1\r\n"), 60));
    a.one(sent(mail("REQUEST", 15, ""), 0));
    assert!(a.events().is_empty());
    // Declined while the run that brought it still goes on.
    let mut a = Arriving::new();
    let mut run = crate::cmd::account::SyncTotals::default();
    let piece = a.result(vec![mail("REQUEST", 15, "")], true);
    crate::cmd::account::apply_sync_part(&mut a.s, &mut run, piece).unwrap();
    let message = a.s.mailbox.messages.keys().next_back().copied().unwrap();
    a.run("calendar.respond", json!({"message": message, "response": "decline"}));
    let last = a.result(Vec::new(), false);
    crate::cmd::account::apply_sync_part(&mut a.s, &mut run, last).unwrap();
    assert!(a.events().is_empty());
}

#[test]
fn a_series_that_goes_on_longer_keeps_the_day_that_was_moved() {
    let mut a = Arriving::new();
    a.one(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=2\r\n"));
    a.one(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n"));
    a.one(mail("REQUEST", 15, "SEQUENCE:1\r\nRRULE:FREQ=DAILY;COUNT=3\r\n"));
    let on = |day| Date::new(2026, 10, day).unwrap();
    let days: Vec<_> = super::super::occurrences(&a.s, on(1), on(31)).iter().map(|o| o.start.date.day).collect();
    assert_eq!(days, [15, 17, 20]);
}

/// Bo's mail about another meeting, whose name begins as that of `m-1` does.
fn of_dentist(mut m: Message) -> Message {
    let ics = String::from_utf8_lossy(&m.attachments[0].data).replace("m-1", "m-1#dentist");
    m.attachments[0] = Attachment::new("i.ics", "text/calendar", ics.into_bytes());
    m
}

#[test]
fn an_update_that_was_filed_still_counts() {
    let mut a = Arriving::new();
    a.one(sent(mail("REQUEST", 15, ""), 0));
    let update = a.one(sent(mail("REQUEST", 16, "SEQUENCE:1\r\n"), 60));
    let id = a.events()[0].id;
    let filed = a.run("folder.new", json!({"name": "Filed", "account": a.account}))["id"].clone();
    a.run("mail.move", json!({"id": update, "folder": filed}));
    // Answered in the calendar, it is not put back to the time before.
    assert_eq!(invitation_to_answer(&a.s, id), Some(update));
    // Nor is it by an older one that comes late.
    a.one(sent(mail("REQUEST", 15, ""), 30));
    assert_eq!(days(&a), [16]);
}

#[test]
fn a_moved_day_without_its_series_is_called_off_with_it_and_left_out_of_it() {
    let moved = || mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n");
    let mut a = Arriving::new();
    a.one(moved());
    assert_eq!(days(&a), [20]);
    a.one(mail("CANCEL", 15, "SEQUENCE:1\r\n"));
    assert!(a.events().is_empty());
    // The series comes in a run of its own, or was sent after the day was moved.
    let mut a = Arriving::new();
    a.one(moved());
    a.one(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=2\r\n"));
    assert_eq!(days(&a), [15, 20]);
    // One of whole days.
    let whole = |mut m: Message| {
        let ics = String::from_utf8_lossy(&m.attachments[0].data).replace("DTSTART:", "DTSTART;VALUE=DATE:").replace("DTEND:", "DTEND;VALUE=DATE:");
        let ics = ics.replace("T140000Z", "");
        let ics = ics.lines().filter(|line| !line.starts_with("DTEND")).collect::<Vec<_>>().join("\r\n") + "\r\n";
        m.attachments[0] = Attachment::new("i.ics", "text/calendar", ics.into_bytes());
        m
    };
    let mut a = Arriving::new();
    a.one(whole(mail("REQUEST", 20, "RECURRENCE-ID;VALUE=DATE:20261016\r\n")));
    a.one(whole(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=2\r\n")));
    assert_eq!(days(&a), [15, 20]);
}

#[test]
fn a_day_called_off_is_never_another_meetings() {
    let mut a = Arriving::new();
    a.one(of_dentist(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n")));
    a.one(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=2\r\n"));
    assert_eq!(days(&a), [15, 16, 20]);
    a.one(mail("CANCEL", 16, "RECURRENCE-ID:20261016T140000Z\r\n"));
    assert_eq!(days(&a), [15, 20]);
}

#[test]
fn a_run_that_was_stopped_still_puts_what_it_brought_on_the_calendar() {
    let mut a = Arriving::new();
    let mut run = crate::cmd::account::SyncTotals::default();
    let piece = a.result(vec![mail("REQUEST", 15, "")], true);
    crate::cmd::account::apply_sync_part(&mut a.s, &mut run, piece).unwrap();
    let last = SyncResult { account: a.account, stopped: true, ..Default::default() };
    crate::cmd::account::apply_sync_part(&mut a.s, &mut run, last).unwrap();
    assert_eq!(days(&a), [15]);
}

#[test]
fn a_day_called_off_before_its_series_came_stays_off() {
    let series = "RRULE:FREQ=DAILY;COUNT=3\r\n";
    let off = || sent(mail("CANCEL", 16, "RECURRENCE-ID:20261016T140000Z\r\n"), 60);
    let mut a = Arriving::new();
    a.one(off());
    a.one(sent(mail("REQUEST", 15, series), 0));
    assert_eq!(days(&a), [15, 17]);
    // Nor does it come back when it had been moved first.
    let mut a = Arriving::new();
    a.one(sent(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n"), 30));
    a.one(off());
    assert!(a.events().is_empty());
    a.one(sent(mail("REQUEST", 15, series), 0));
    assert_eq!(days(&a), [15, 17]);
    // Somebody else calls nothing off, and a series sent later has the day again.
    let mut a = Arriving::new();
    a.one(Message { from: Address::new("Eve", "eve@example.net"), ..off() });
    a.one(sent(mail("REQUEST", 15, series), 0));
    assert_eq!(days(&a), [15, 16, 17]);
    let mut a = Arriving::new();
    a.one(off());
    a.one(sent(mail("REQUEST", 15, series), 90));
    assert_eq!(days(&a), [15, 16, 17]);
}

#[test]
fn an_invitation_is_taken_in_however_much_the_run_brought_elsewhere() {
    let mut a = Arriving::new();
    let filed = a.run("folder.new", json!({"name": "Filed", "account": a.account}))["id"].as_u64().unwrap();
    let mut run = crate::cmd::account::SyncTotals::default();
    let piece = a.result(vec![mail("REQUEST", 15, "")], true);
    crate::cmd::account::apply_sync_part(&mut a.s, &mut run, piece).unwrap();
    let mut rest = a.result((0..arriving::MAX_LOOKED_AT).map(|_| of_dentist(mail("REQUEST", 22, ""))).collect(), false);
    rest.folders[0].id = Some(filed);
    (rest.folders[0].remote, rest.folders[0].kind) = ("Filed".into(), FolderKind::Custom);
    crate::cmd::account::apply_sync_part(&mut a.s, &mut run, rest).unwrap();
    assert_eq!(a.s.mailbox.messages.values().filter(|m| m.folder == filed).count(), arriving::MAX_LOOKED_AT);
    assert_eq!(days(&a), [15]);
    // And it can be answered through the mail.
    let (id, mail) = (a.events()[0].id, a.s.mailbox.messages.values().find(|m| m.folder != filed && !m.attachments.is_empty()).unwrap().id);
    assert_eq!(invitation_to_answer(&a.s, id), Some(mail));
}

/// The day called off may be moved later by a message that names it another way: by a clock, not
/// by its instant.
#[test]
fn a_day_moved_after_it_was_called_off_stays_however_it_is_named() {
    for name in ["RECURRENCE-ID:20261016T140000Z\r\n", "RECURRENCE-ID;TZID=Europe/Berlin:20261016T160000\r\n"] {
        let mut a = Arriving::new();
        a.one(sent(mail("CANCEL", 16, "RECURRENCE-ID:20261016T140000Z\r\n"), 60));
        a.one(sent(mail("REQUEST", 20, name), 90));
        a.one(sent(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=3\r\n"), 0));
        assert_eq!(days(&a), [15, 17, 20], "{name}");
    }
}

/// Nor is a day moved twice there twice, or answered through the message from before.
#[test]
fn a_moved_day_named_another_way_is_the_same_one() {
    let mut a = Arriving::new();
    a.one(sent(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n"), 0));
    let clock = "SEQUENCE:1\r\nRECURRENCE-ID;TZID=Europe/Berlin:20261016T160000\r\n";
    let update = a.one(sent(mail("REQUEST", 21, clock), 60));
    assert_eq!(days(&a), [21]);
    assert_eq!(invitation_to_answer(&a.s, a.events()[0].id), Some(update));
    // Also when the update came into another folder, where it isn't taken in.
    let mut a = Arriving::new();
    a.one(sent(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n"), 0));
    let filed = a.run("folder.new", json!({"name": "Filed", "account": a.account}))["id"].as_u64().unwrap();
    let mut result = a.result(vec![sent(mail("REQUEST", 21, clock), 60)], false);
    result.folders[0].id = Some(filed);
    (result.folders[0].remote, result.folders[0].kind) = ("Filed".into(), FolderKind::Custom);
    a.run("sync.apply", json!({"result": result}));
    assert_eq!(days(&a), [20]);
    let update = a.s.mailbox.messages.values().find(|m| m.folder == filed).unwrap().id;
    assert_eq!(invitation_to_answer(&a.s, a.events()[0].id), Some(update));
}

/// The owner's yes to an agent's answer is to the invitation there was: not to an update that came meanwhile.
#[test]
fn a_yes_to_an_answer_is_not_one_to_a_later_update() {
    let mut a = Arriving::new();
    a.one(mail("REQUEST", 15, ""));
    let params = json!({"id": a.events()[0].id, "response": "accept", "send": true});
    let what = crate::agent::describe(&a.s, "calendar.respond", &params);
    let shown = crate::agent::bind::Shown::new(&a.s, "calendar.respond", &params, &what).unwrap();
    assert!(shown.check(&a.s, "calendar.respond", &params).is_ok());
    a.one(mail("REQUEST", 16, "SEQUENCE:1\r\n"));
    assert_eq!(a.events()[0].start.date.day, 16);
    assert!(shown.check(&a.s, "calendar.respond", &params).is_err());
}

/// An update whose `UID` is in capitals is about the same meeting, and answered through.
#[test]
fn an_update_with_its_uid_in_capitals_is_of_the_same_meeting() {
    let capitals = |mut m: Message| {
        let ics = String::from_utf8(m.attachments[0].data.to_vec()).unwrap().replace("UID:m-1", "UID:M-1");
        m.attachments = vec![Attachment::new("invite.ics", "text/calendar", ics.into_bytes())];
        m
    };
    let mut a = Arriving::new();
    a.one(sent(mail("REQUEST", 15, ""), 0));
    let update = a.one(sent(capitals(mail("REQUEST", 16, "SEQUENCE:1\r\n")), 60));
    assert_eq!(days(&a), [16]);
    assert_eq!(a.events()[0].uid, "m-1", "written as it was");
    assert_eq!(invitation_to_answer(&a.s, a.events()[0].id), Some(update));
    // Called off in capitals before the invitation came.
    let mut a = Arriving::new();
    a.one(sent(capitals(mail("CANCEL", 15, "SEQUENCE:1\r\n")), 60));
    a.one(sent(mail("REQUEST", 15, ""), 0));
    assert!(a.events().is_empty());
    // A day of a series is its series' by its name too.
    let mut a = Arriving::new();
    a.one(sent(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=3\r\n"), 0));
    a.one(sent(capitals(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n")), 60));
    assert!(a.events().iter().any(|event| event.uid.starts_with("m-1#")), "{:?}", a.events().iter().map(|e| &e.uid).collect::<Vec<_>>());
}

#[test]
fn an_update_of_a_declined_meeting_stays_in_the_mail() {
    let mut a = Arriving::new();
    let first = a.one(sent(mail("REQUEST", 15, ""), 0));
    a.run("calendar.respond", json!({"message": first, "response": "decline"}));
    let update = a.one(sent(mail("REQUEST", 16, "SEQUENCE:1\r\n"), 60));
    assert!(a.events().is_empty());
    // Said yes to in the mail, it is there, and another update is the owner's to answer again.
    a.run("calendar.respond", json!({"message": update, "response": "accept"}));
    assert_eq!(days(&a), [16]);
}

#[test]
fn a_declined_day_of_a_series_says_nothing_of_the_others() {
    let mut a = Arriving::new();
    a.one(sent(mail("REQUEST", 15, "RRULE:FREQ=DAILY;COUNT=5\r\n"), 0));
    let day = a.one(sent(mail("REQUEST", 20, "RECURRENCE-ID:20261016T140000Z\r\n"), 60));
    a.run("calendar.respond", json!({"message": day, "response": "decline"}));
    let before = days(&a);
    a.one(sent(mail("REQUEST", 21, "RECURRENCE-ID:20261016T140000Z\r\nSEQUENCE:1\r\n"), 120));
    assert_eq!(days(&a), before, "the day that was declined");
    a.one(sent(mail("REQUEST", 22, "RECURRENCE-ID:20261017T140000Z\r\nSEQUENCE:1\r\n"), 180));
    assert!(days(&a).contains(&22), "{:?}", days(&a));
}
