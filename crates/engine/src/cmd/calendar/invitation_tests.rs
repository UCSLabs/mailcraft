// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A cancellation in the mail calls a meeting off only when it comes from the meeting's organizer
//! (a local calendar) or from the account that keeps it (a server): what a message says of the
//! organizer is the sender's word.

use mailcraft_model::remote::{CalendarsDownload, EventChangeKind, EventsDownload, RemoteCalendar, RemoteEvent};
use mailcraft_model::{Address, Attachment, Attendee, CalendarOwner, FolderKind, Id, Message, Response, Rights};
use mailcraft_time::{Date, DateTime, Timestamp};
use serde_json::{Value, json};

use crate::agent::{self, Class, Verdict};
use crate::{CmdError, Session, cmd::remote};

fn clock(day: u8, hour: u8) -> DateTime {
    DateTime::new(Date::new(2026, 10, day).unwrap(), hour, 0, 0).unwrap()
}

fn now() -> Timestamp {
    clock(14, 16).to_timestamp(0)
}

fn account(s: &mut Session, email: &str) -> Id {
    let added = s.run("account.add", &json!({"email": email, "name": "Ada", "incoming": {"host": "imap.example.org"}})).unwrap();
    added["id"].as_u64().unwrap()
}

fn session() -> (Session, Id) {
    let mut s = Session::at(crate::sample::mailbox(now(), 0), now(), 0);
    let id = account(&mut s, "ada@example.org");
    (s, id)
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A message with a calendar part for the meeting `uid`, organized by `organizer`, sent from `from`.
fn mail(s: &mut Session, account: Id, from: &str, method: &str, uid: &str, organizer: &str) -> Id {
    let ics = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:{method}\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nSUMMARY:Design review\r\n\
         DTSTART:20261015T140000Z\r\nDTEND:20261015T150000Z\r\nORGANIZER;CN=Org:mailto:{organizer}\r\n\
         ATTENDEE;CN=Ada:mailto:ada@example.org\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let message = Message {
        folder: inbox,
        message_id: format!("{method}-{uid}-{from}-{organizer}@example.org"),
        from: Address::new("Sender", from),
        to: vec![Address::new("Ada", "ada@example.org")],
        subject: "Design review".into(),
        attachments: vec![Attachment::new("invite.ics", "text/calendar", ics.into_bytes())],
        ..Default::default()
    };
    s.mailbox.add_message(message).unwrap()
}

fn removable(s: &mut Session, message: Id) -> bool {
    run(s, "calendar.invitation", json!({"message": message}))["removable"].as_bool().unwrap()
}

fn refused(s: &mut Session, message: Id) -> String {
    match s.run("calendar.removeCancelled", &json!({"message": message})) {
        Err(e @ (CmdError::Failed(_) | CmdError::Said(_))) => e.to_string(),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn only_the_organizer_calls_off_a_meeting_on_a_local_calendar() {
    let (mut s, a) = session();
    let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-bo", "bo@example.org");
    let event = run(&mut s, "calendar.respond", json!({"message": request, "response": "accept"}))["event"].as_u64().unwrap();
    // A cancellation that names another organizer.
    let other = mail(&mut s, a, "mallory@example.org", "CANCEL", "uid-bo", "mallory@example.org");
    assert!(!removable(&mut s, other));
    assert!(refused(&mut s, other).contains("organizer"));
    // One that names the real organizer but is sent from another address.
    let spoofed = mail(&mut s, a, "mallory@example.org", "CANCEL", "uid-bo", "bo@example.org");
    assert!(!removable(&mut s, spoofed));
    assert!(refused(&mut s, spoofed).contains("organizer"));
    assert!(s.mailbox.event(event).is_some());
    // The organizer's own (any case) calls it off.
    let real = mail(&mut s, a, "BO@example.org", "CANCEL", "uid-bo", "bo@example.org");
    assert!(removable(&mut s, real));
    assert_eq!(run(&mut s, "calendar.removeCancelled", json!({"message": real}))["removed"].as_u64(), Some(event));
    assert!(s.mailbox.event(event).is_none());
}

fn serve(s: &mut Session, account: Id, email: &str, events: Vec<RemoteEvent>) {
    let download = EventsDownload {
        account,
        email: email.into(),
        from: clock(1, 0).to_timestamp(0),
        to: clock(31, 0).to_timestamp(0),
        complete: true,
        events,
        ..Default::default()
    };
    remote::apply_events(s, &download).unwrap();
}

#[test]
fn a_cancellation_in_one_account_leaves_a_meeting_another_account_keeps() {
    let (mut s, a) = session();
    let b = account(&mut s, "ada@example.net");
    let start = clock(15, 14).to_timestamp(0);
    let theirs = RemoteEvent {
        id: "g-1".into(),
        change_key: "ck-1".into(),
        uid: "uid-1".into(),
        title: "Design review".into(),
        start,
        end: start + 3_600,
        organizer: Some(Address::new("Bo", "bo@example.org")),
        attendees: vec![Attendee { address: Address::new("Ada", "ada@example.org"), ..Default::default() }],
        is_organizer: Some(false),
        ..Default::default()
    };
    serve(&mut s, a, "ada@example.org", vec![theirs]);
    assert_eq!(s.mailbox.events.values().filter(|e| e.uid == "uid-1").count(), 1);
    // The cancellation arrived in the other account: shown, not offered.
    let stray = mail(&mut s, b, "bo@example.org", "CANCEL", "uid-1", "bo@example.org");
    assert!(!removable(&mut s, stray));
    assert!(refused(&mut s, stray).contains("organizer"));
    assert_eq!(s.mailbox.events.values().filter(|e| e.uid == "uid-1").count(), 1);
    // In the account that keeps it, it is.
    let own = mail(&mut s, a, "bo@example.org", "CANCEL", "uid-1", "bo@example.org");
    assert!(removable(&mut s, own));
}

/// A meeting Bo organizes that Ada attends.
fn guest_meeting() -> RemoteEvent {
    let start = clock(15, 14).to_timestamp(0);
    RemoteEvent {
        id: "g-1".into(),
        change_key: "ck-1".into(),
        uid: "uid-1".into(),
        title: "Design review".into(),
        start,
        end: start + 3_600,
        organizer: Some(Address::new("Bo", "bo@example.org")),
        attendees: vec![Attendee { address: Address::new("Ada", "ada@example.org"), ..Default::default() }],
        is_organizer: Some(false),
        ..Default::default()
    }
}

fn served_guest_meeting(s: &mut Session, a: Id) -> Id {
    let theirs = guest_meeting();
    serve(s, a, "ada@example.org", vec![theirs]);
    s.mailbox.events.values().find(|e| e.uid == "uid-1").map(|e| e.id).unwrap()
}

// #2807: Exchange's GlobalObjectId for "uid-1", including the trailing NUL seen in Graph.
const EXCHANGE_UID: &str =
    concat!("040000008200E00074C5B7101A82E008", "0000000000000000000000000000000000000000", "12000000", "7643616C2D55696401000000", "7569642D3100");

#[test]
fn an_invitation_finds_the_meeting_exchange_already_keeps_and_answers_it_once() {
    let (mut s, a) = session();
    let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
    let meeting = RemoteEvent { uid: EXCHANGE_UID.into(), response: Response::Accepted, ..guest_meeting() };
    let other = RemoteEvent { id: "g-2".into(), uid: "different".into(), ..guest_meeting() };
    serve(&mut s, a, "ada@example.org", vec![other.clone()]);
    // An overlap with the same organizer and title is no reason to make another meeting.
    assert_eq!(run(&mut s, "calendar.invitation", json!({"message": request}))["blocked"], "calendar");
    assert!(s.run("calendar.respond", &json!({"message": request, "response": "accept"})).is_err());

    serve(&mut s, a, "ada@example.org", vec![meeting, other]);
    let event = s.mailbox.events.values().find(|e| e.uid == EXCHANGE_UID).unwrap().id;
    let info = run(&mut s, "calendar.invitation", json!({"message": request}));
    assert_eq!(info["event"], event);
    assert_eq!(info["answerable"], true);
    assert_eq!(info["answered"]["response"], "accepted");
    let conflicts = info["conflicts"].as_array().unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_ne!(conflicts[0]["id"], event);
    assert!(info["day"].as_array().unwrap().iter().any(|o| o["id"] == event && o["self"] == true));

    let count = s.mailbox.events.len();
    let answer = run(&mut s, "calendar.respond", json!({"message": request, "response": "tentative"}));
    assert_eq!(answer["event"], event);
    assert_eq!(s.mailbox.events.len(), count);
    assert_eq!(s.mailbox.event(event).unwrap().uid, EXCHANGE_UID);
    let ops = remote::event_upload(&s, a).unwrap().ops;
    assert_eq!(ops.len(), 1);
    assert_eq!((ops[0].kind, ops[0].remote.as_str(), ops[0].response), (EventChangeKind::Respond, "g-1", Response::Tentative));
}

#[test]
fn an_exchange_uid_requires_the_whole_id_and_the_receiving_account() {
    let (mut s, a) = session();
    let other = account(&mut s, "ada@example.net");
    let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
    let meeting = |uid: String| RemoteEvent { uid, ..guest_meeting() };
    serve(&mut s, other, "ada@example.net", vec![meeting(EXCHANGE_UID.into())]);
    assert!(run(&mut s, "calendar.invitation", json!({"message": request}))["event"].is_null());
    for bad in [
        EXCHANGE_UID.replace("E00800000000", "E00807EA0A0F"), // a dated exception
        EXCHANGE_UID.replace("12000000", "13000000"),         // wrong data size
        EXCHANGE_UID.replace("7643", "7644"),                 // wrong tag
        EXCHANGE_UID.replace("2D31", "2D32"),                 // different UID
        EXCHANGE_UID.replace("2D31", "2D3X"),
        format!("{EXCHANGE_UID}0"),
    ] {
        serve(&mut s, a, "ada@example.org", vec![meeting(bad)]);
        assert_eq!(run(&mut s, "calendar.invitation", json!({"message": request}))["blocked"], "calendar");
    }
    // The specification gives the UTF-8 bytes alone, without a terminator.
    let plain = EXCHANGE_UID.strip_suffix("00").unwrap().replace("12000000", "11000000").to_ascii_lowercase();
    serve(&mut s, a, "ada@example.org", vec![meeting(plain)]);
    assert_eq!(run(&mut s, "calendar.invitation", json!({"message": request}))["answerable"], true);
    let spoofed = mail(&mut s, a, "mallory@example.org", "REQUEST", "uid-1", "bo@example.org");
    assert_eq!(run(&mut s, "calendar.invitation", json!({"message": spoofed}))["blocked"], "mismatch");
    assert!(s.run("calendar.respond", &json!({"message": spoofed, "response": "decline"})).is_err());
    assert!(s.mailbox.event_changes.is_empty());
}

/// CodeRabbit on #2809: two of the owner's accounts were invited, the other listed first. The
/// copy the receiving account's server keeps shows that account's answer, and answering it
/// changes only that account's, under Exchange's wrapped ID as under the plain `UID`.
#[test]
fn a_copy_on_one_accounts_server_reads_and_answers_only_that_accounts_answer() {
    for uid in [EXCHANGE_UID, "uid-1"] {
        let (mut s, a) = session();
        let _other = account(&mut s, "ada@example.net");
        let attendees = vec![
            Attendee { address: Address::new("Ada", "ada@example.net"), response: Response::Accepted, ..Default::default() },
            Attendee { address: Address::new("Ada", "ada@example.org"), ..Default::default() },
        ];
        serve(&mut s, a, "ada@example.org", vec![RemoteEvent { uid: uid.into(), attendees, ..guest_meeting() }]);
        let event = s.mailbox.events.values().find(|e| e.uid == uid).unwrap().id;
        let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
        let said = run(&mut s, "calendar.invitation", json!({"message": request}));
        assert_eq!(said["event"], event, "{uid}");
        assert_eq!(said["response"], json!(Response::None), "{uid}: the receiving account hasn't answered");
        assert!(said["answered"].is_null(), "{uid}");
        run(&mut s, "calendar.respond", json!({"message": request, "response": "tentative"}));
        let answers: Vec<(String, Response)> =
            s.mailbox.event(event).unwrap().attendees.iter().map(|a| (a.address.email.clone(), a.response)).collect();
        assert_eq!(answers, [("ada@example.net".to_string(), Response::Accepted), ("ada@example.org".to_string(), Response::Tentative)], "{uid}");
        // And what is shown reads that same entry: the list, the calendar's answer menu (which
        // reads it through `owners_answer`) and the invitation all say Tentative.
        let calendar = s.mailbox.event(event).unwrap().calendar;
        let listed = run(&mut s, "calendar.list", json!({"from": "2026-10-15", "to": "2026-10-16", "calendars": [calendar]}));
        let shown = listed["events"].as_array().unwrap().iter().find(|e| e["id"] == event).cloned().unwrap_or_else(|| panic!("{uid}: {listed}"));
        assert_eq!(shown["response"], json!(Response::Tentative), "{uid}");
        assert_eq!(crate::cmd::calendar::owners_answer(&s, s.mailbox.event(event).unwrap()), Some(Response::Tentative), "{uid}");
        assert_eq!(run(&mut s, "calendar.invitation", json!({"message": request}))["response"], json!(Response::Tentative), "{uid}");
    }
}

/// CodeRabbit on #2809: a meeting made here with 500 people and the owner after them, as an
/// optional one (a server's copy keeps at most 500). The answer is written to the owner's row
/// wherever it is, and what is shown reads it there too: before, the reader stopped at the 500th
/// and the list said the owner hadn't answered.
#[test]
fn the_owners_answer_is_read_past_the_five_hundredth_person() {
    let (mut s, _) = session();
    let people: Vec<String> = (0..500).map(|n| format!("p{n}@example.com")).collect();
    let made = json!({"title": "All hands", "start": "2026-10-15T10:00", "end": "2026-10-15T11:00", "attendees": people.join(", "), "optional": "ada@example.org"});
    let event = run(&mut s, "calendar.new", made)["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.event(event).unwrap().attendees.len(), 501);
    run(&mut s, "calendar.respond", json!({"id": event, "response": "tentative"}));
    assert_eq!(s.mailbox.event(event).unwrap().attendees.get(500).map(|who| who.response), Some(Response::Tentative));
    assert_eq!(crate::cmd::calendar::owners_answer(&s, s.mailbox.event(event).unwrap()), Some(Response::Tentative));
    let calendar = s.mailbox.event(event).unwrap().calendar;
    let listed = run(&mut s, "calendar.list", json!({"from": "2026-10-15", "to": "2026-10-16", "calendars": [calendar]}));
    let shown = listed["events"].as_array().unwrap().iter().find(|e| e["id"] == event).cloned().unwrap_or_else(|| panic!("{listed}"));
    assert_eq!(shown["response"], json!(Response::Tentative));
}

/// #2807: when the owner and a colleague were both invited, the account may list the colleague's
/// calendar with a copy of the meeting under the same `UID`, wrapped by Exchange or plain. The
/// owner's own copy is the one answered, even when the colleague's came first.
/// Ada's account with her own calendar and Cy's, which Cy shares with her (Graph names an owner
/// for both).
fn with_cys_calendar() -> (Session, Id) {
    let (mut s, a) = session();
    let owner = |address: &str, name: &str| Some(CalendarOwner { address: address.into(), name: name.into() });
    let calendars = vec![
        RemoteCalendar { id: "main".into(), name: "Calendar".into(), main: true, owner: owner("ada@example.org", "Ada"), ..Default::default() },
        RemoteCalendar { id: "cy".into(), name: "Cy".into(), rights: Rights::Edit, owner: owner("cy@example.org", "Cy"), ..Default::default() },
    ];
    let listing = CalendarsDownload { account: a, email: "ada@example.org".into(), complete: true, calendars, ..Default::default() };
    remote::apply_calendars(&mut s, &listing).unwrap();
    (s, a)
}

/// Brings Bo's meeting, under `uid`, into one of account `a`'s calendars ("" for its own main one)
/// as the server's event `id`. The event's id here.
fn bring(s: &mut Session, a: Id, calendar: &str, id: &str, uid: &str) -> Id {
    let copy = RemoteEvent { id: id.into(), uid: uid.into(), ..guest_meeting() };
    let download = EventsDownload {
        account: a,
        email: "ada@example.org".into(),
        calendar: calendar.into(),
        from: clock(1, 0).to_timestamp(0),
        to: clock(31, 0).to_timestamp(0),
        complete: true,
        events: vec![copy],
        ..Default::default()
    };
    remote::apply_events(s, &download).unwrap();
    s.mailbox.events.values().find(|e| e.origin.id == id).unwrap().id
}

#[test]
fn the_owners_own_copy_is_answered_before_one_in_a_colleagues_calendar() {
    for uid in [EXCHANGE_UID, "uid-1"] {
        let (mut s, a) = with_cys_calendar();
        let theirs = bring(&mut s, a, "cy", "g-cy", uid);
        let mine = bring(&mut s, a, "", "g-1", uid);
        assert!(theirs < mine, "{uid}: the colleague's copy comes first");

        let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
        assert_eq!(run(&mut s, "calendar.invitation", json!({"message": request}))["event"], mine, "{uid}");
        let answer = run(&mut s, "calendar.respond", json!({"message": request, "response": "tentative"}));
        assert_eq!(answer["event"], mine, "{uid}");
        let ops = remote::event_upload(&s, a).unwrap().ops;
        assert_eq!(ops.iter().map(|op| op.remote.as_str()).collect::<Vec<_>>(), ["g-1"], "{uid}");

        let cancel = mail(&mut s, a, "bo@example.org", "CANCEL", "uid-1", "bo@example.org");
        assert_eq!(run(&mut s, "calendar.removeCancelled", json!({"message": cancel}))["removed"].as_u64(), Some(mine), "{uid}");
        assert!(s.mailbox.event(theirs).is_some(), "{uid}");
    }
}

/// #2807: Exchange's wrapped ID is looked for only in the account's own calendars. While only
/// the colleague's copy has come down, the invitation finds no meeting: neither the answer nor the
/// organizer's cancellation reaches the colleague's copy.
#[test]
fn a_colleagues_copy_under_the_exchange_uid_is_never_taken_for_the_owners() {
    let (mut s, a) = with_cys_calendar();
    let theirs = bring(&mut s, a, "cy", "g-cy", EXCHANGE_UID);
    let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
    assert!(run(&mut s, "calendar.invitation", json!({"message": request}))["event"].is_null());
    let before = s.mailbox.event(theirs).cloned().unwrap();
    let _ = s.run("calendar.respond", &json!({"message": request, "response": "decline"}));
    let cancel = mail(&mut s, a, "bo@example.org", "CANCEL", "uid-1", "bo@example.org");
    assert!(!removable(&mut s, cancel));
    let _ = s.run("calendar.removeCancelled", &json!({"message": cancel}));
    assert_eq!(s.mailbox.event(theirs), Some(&before));
    assert!(remote::event_upload(&s, a).unwrap().ops.iter().all(|op| op.remote != "g-cy"));
}

/// #2807: a delegated calendar whose owner the server didn't say may be a colleague's, so a copy
/// under Exchange's wrapped ID there is never taken for the owner's: declining the invitation or
/// removing the cancelled meeting leaves it. In a second calendar the server names the account as
/// the owner of, it is found.
#[test]
fn the_exchange_uid_is_looked_for_only_where_the_calendar_is_known_to_be_the_accounts() {
    let ada = CalendarOwner { address: "Ada@example.org".into(), name: "Ada".into() };
    for (owner, known) in [(None, false), (Some(ada), true)] {
        let (mut s, a) = session();
        let calendars = vec![
            RemoteCalendar { id: "main".into(), name: "Calendar".into(), main: true, ..Default::default() },
            RemoteCalendar { id: "second".into(), name: "Second".into(), rights: Rights::Edit, owner, ..Default::default() },
        ];
        let listing = CalendarsDownload { account: a, email: "ada@example.org".into(), complete: true, calendars, ..Default::default() };
        remote::apply_calendars(&mut s, &listing).unwrap();
        let copy = bring(&mut s, a, "second", "g-2", EXCHANGE_UID);
        let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
        assert_eq!(run(&mut s, "calendar.invitation", json!({"message": request}))["event"].as_u64(), known.then_some(copy));
        let cancel = mail(&mut s, a, "bo@example.org", "CANCEL", "uid-1", "bo@example.org");
        assert_eq!(removable(&mut s, cancel), known);
        if !known {
            let before = s.mailbox.event(copy).cloned();
            let _ = s.run("calendar.respond", &json!({"message": request, "response": "decline"}));
            let _ = s.run("calendar.removeCancelled", &json!({"message": cancel}));
            assert_eq!(s.mailbox.event(copy).cloned(), before);
            assert!(remote::event_upload(&s, a).unwrap().ops.iter().all(|op| op.remote != "g-2"));
        }
    }
}

/// #2807: a meeting in another of the owner's calendars, listed under this account with edit
/// rights, is answered for that calendar's owner: the answer shows on the owner's row and in
/// `calendar.list`, and so does the one the server's copy brings. The listing account's own row,
/// when it is invited too, is neither read nor changed there.
#[test]
fn a_meeting_in_a_calendar_listed_under_another_account_shows_its_owners_answer() {
    for ada_too in [false, true] {
        let (mut s, a) = with_cys_calendar();
        account(&mut s, "cy@example.org");
        let people = |cy: Response| {
            let ada =
                ada_too.then(|| Attendee { address: Address::new("Ada", "ada@example.org"), response: Response::Declined, ..Default::default() });
            let cy = Attendee { address: Address::new("Cy", "Cy@example.org"), response: cy, ..Default::default() };
            ada.into_iter().chain([cy]).collect::<Vec<_>>()
        };
        let come_down = |s: &mut Session, change_key: &str, cy: Response| {
            let copy = RemoteEvent { id: "g-cy".into(), change_key: change_key.into(), attendees: people(cy), ..guest_meeting() };
            let download = EventsDownload {
                account: a,
                email: "ada@example.org".into(),
                calendar: "cy".into(),
                from: clock(1, 0).to_timestamp(0),
                to: clock(31, 0).to_timestamp(0),
                complete: true,
                events: vec![copy],
                ..Default::default()
            };
            remote::apply_events(s, &download).unwrap();
            s.mailbox.events.values().find(|e| e.origin.id == "g-cy").unwrap().id
        };
        let listed = |s: &mut Session, event: Id| {
            let calendar = s.mailbox.event(event).unwrap().calendar;
            let list = run(s, "calendar.list", json!({"from": "2026-10-15", "to": "2026-10-16", "calendars": [calendar]}));
            list["events"].as_array().unwrap().iter().find(|e| e["id"] == event).unwrap()["response"].clone()
        };
        let event = come_down(&mut s, "ck-1", Response::None);
        run(&mut s, "calendar.respond", json!({"id": event, "response": "accept", "send": true}));
        assert_eq!(listed(&mut s, event), json!(Response::Accepted), "ada too: {ada_too}");
        assert_eq!(s.mailbox.event(event).unwrap().attendees, people(Response::Accepted), "ada too: {ada_too}");

        // And with nothing answered here: what the server's copy says.
        let (mut s2, _) = with_cys_calendar();
        account(&mut s2, "cy@example.org");
        let event = come_down(&mut s2, "ck-2", Response::Accepted);
        assert_eq!(listed(&mut s2, event), json!(Response::Accepted), "ada too: {ada_too}");
    }
}

/// #2807: a cancellation reaches a meeting kept under Exchange's wrapped ID as it does one kept
/// under its own `UID`: a stranger's, naming the real organizer, changes nothing; the organizer's
/// own removes it.
#[test]
fn a_cancellation_through_the_exchange_uid_calls_a_meeting_off_only_from_its_organizer() {
    let (mut s, a) = session();
    serve(&mut s, a, "ada@example.org", vec![RemoteEvent { uid: EXCHANGE_UID.into(), ..guest_meeting() }]);
    let event = s.mailbox.events.values().find(|e| e.uid == EXCHANGE_UID).unwrap().id;
    let spoofed = mail(&mut s, a, "mallory@example.org", "CANCEL", "uid-1", "bo@example.org");
    assert!(!removable(&mut s, spoofed));
    assert!(refused(&mut s, spoofed).contains("organizer"));
    assert!(s.mailbox.event(event).is_some() && s.mailbox.event_changes.is_empty());

    let cancel = mail(&mut s, a, "bo@example.org", "CANCEL", "uid-1", "bo@example.org");
    assert!(removable(&mut s, cancel));
    assert_eq!(run(&mut s, "calendar.removeCancelled", json!({"message": cancel}))["removed"].as_u64(), Some(event));
    assert!(s.mailbox.event(event).is_none());
}

/// AU3-13: a meeting a server keeps is held to the same organizer checks as a local one. A
/// stranger's cancellation or invitation with its `UID`, naming herself or the real organizer,
/// is shown and changes nothing; the organizer's own still does.
#[test]
fn a_stranger_neither_calls_off_nor_answers_a_meeting_a_server_keeps() {
    for organizer in ["mallory@example.org", "bo@example.org"] {
        let (mut s, a) = session();
        let event = served_guest_meeting(&mut s, a);
        let cancel = mail(&mut s, a, "mallory@example.org", "CANCEL", "uid-1", organizer);
        assert!(!removable(&mut s, cancel), "{organizer}");
        assert!(refused(&mut s, cancel).contains("organizer"));
        assert!(s.mailbox.event(event).is_some() && s.mailbox.event_changes.is_empty());

        let request = mail(&mut s, a, "mallory@example.org", "REQUEST", "uid-1", organizer);
        let info = run(&mut s, "calendar.invitation", json!({"message": request}));
        assert_eq!(info["blocked"], "mismatch", "{organizer}: {info}");
        let answer = s.run("calendar.respond", &json!({"message": request, "response": "decline", "send": true}));
        assert!(matches!(answer, Err(CmdError::Failed(_) | CmdError::Said(_))), "{organizer}: {answer:?}");
        assert!(s.mailbox.event(event).is_some() && s.mailbox.event_changes.is_empty(), "{organizer}");
    }
    // The organizer's own word does what it says.
    let (mut s, a) = session();
    let event = served_guest_meeting(&mut s, a);
    let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
    assert!(run(&mut s, "calendar.invitation", json!({"message": request}))["blocked"].is_null());
    let cancel = mail(&mut s, a, "bo@example.org", "CANCEL", "uid-1", "bo@example.org");
    assert!(removable(&mut s, cancel));
    assert_eq!(run(&mut s, "calendar.removeCancelled", json!({"message": cancel}))["removed"].as_u64(), Some(event));
}

/// #755: a session without the window's settings (`mailcraft-cli run`, headless `mcp`) keeps an
/// answered request where it is; a saved choice, on or off, is read back as it was, and
/// preferences saved without the option leave it off. (A new install's window turns it on:
/// `ui-egui`'s `reading/tests/invitation.rs`.)
#[test]
fn a_session_without_the_windows_settings_keeps_an_answered_request_and_a_saved_choice_is_kept() {
    let (mut s, account) = session();
    assert!(!s.prefs.delete_answered_requests && !crate::Prefs::default().delete_answered_requests);
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let request = mail(&mut s, account, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
    let answer = run(&mut s, "calendar.respond", json!({"message": request, "response": "accept"}));
    assert_eq!((answer["deleted"].as_bool(), s.mailbox.message(request).map(|m| m.folder)), (Some(false), Some(inbox)));

    let saved = |on: bool| serde_json::to_value(crate::Prefs { delete_answered_requests: on, ..Default::default() }).unwrap();
    assert!(!serde_json::from_value::<crate::Prefs>(saved(false)).unwrap().delete_answered_requests);
    assert!(serde_json::from_value::<crate::Prefs>(saved(true)).unwrap().delete_answered_requests);
    assert!(!serde_json::from_value::<crate::Prefs>(json!({"weekNumbers": true})).unwrap().delete_answered_requests);

    // An owner who turned it on: the answered request leaves the Inbox for Deleted Items.
    let (mut s, account) = session();
    s.prefs = serde_json::from_value(saved(true)).unwrap();
    let bin = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    let request = mail(&mut s, account, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
    let answer = run(&mut s, "calendar.respond", json!({"message": request, "response": "accept"}));
    assert_eq!((answer["deleted"].as_bool(), s.mailbox.message(request).map(|m| m.folder)), (Some(true), Some(bin)));
}

/// #755: only the Inbox is cleared, as the option says and as Outlook does: a request in another
/// folder (one a rule filed it in, or a folder under the Inbox) stays where it is, answered.
#[test]
fn an_answered_request_outside_the_inbox_stays_where_it_is() {
    let (mut s, account) = session();
    s.prefs.delete_answered_requests = true;
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let filed = s.mailbox.add_folder(account, None, "Meetings").unwrap();
    let under = s.mailbox.add_folder(account, Some(inbox), "Invitations").unwrap();
    for (n, folder) in [filed, under].into_iter().enumerate() {
        let request = mail(&mut s, account, "bo@example.org", "REQUEST", &format!("uid-{n}"), "bo@example.org");
        s.mailbox.message_mut(request).unwrap().folder = folder;
        s.mailbox_changed();
        let answer = run(&mut s, "calendar.respond", json!({"message": request, "response": "accept"}));
        assert_eq!((answer["deleted"].as_bool(), s.mailbox.message(request).map(|m| m.folder)), (Some(false), Some(folder)));
        assert!(s.mailbox.message(request).unwrap().answered);
    }
    // A cancellation from the organizer outside the Inbox likewise: the meeting goes, the mail stays.
    let cancel = mail(&mut s, account, "bo@example.org", "CANCEL", "uid-0", "bo@example.org");
    s.mailbox.message_mut(cancel).unwrap().folder = filed;
    s.mailbox_changed();
    let removed = run(&mut s, "calendar.removeCancelled", json!({"message": cancel}));
    assert_eq!((removed["deleted"].as_bool(), s.mailbox.message(cancel).map(|m| m.folder)), (Some(false), Some(filed)));
}

/// The calendar of a public folder that account `a`, an Exchange server's, has open: its row, under
/// the number `id`, is the first of the mailbox.
fn mirror_row(s: &mut Session, a: Id, id: Id) {
    use mailcraft_model::{Calendar, Origin, PublicFolder, PublicFolderKind};
    s.mailbox.account_mut(a).unwrap().opened_public.push(PublicFolder { id: "pf-t".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    let row = Calendar {
        id,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account: a, id: "pf-t".into(), ..Default::default() },
        ..Default::default()
    };
    s.mailbox.calendars.insert(0, row);
}

fn exchange(s: &mut Session, email: &str) -> Id {
    let added = json!({"email": email, "kind": "exchange", "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}});
    run(s, "account.add", added)["id"].as_u64().unwrap()
}

/// Bo's meeting as the public folder has it, in the calendar `id` of account `a`.
fn in_public(s: &mut Session, a: Id, id: Id, uid: &str) -> Id {
    use mailcraft_model::{Event, Origin};
    let copy = Event {
        calendar: id,
        title: "Design review".into(),
        uid: uid.into(),
        start: clock(15, 14),
        end: clock(15, 15),
        organizer: Some(Address::new("Bo", "bo@example.org")),
        attendees: vec![Attendee { address: Address::new("Ada", "ada@example.org"), ..Default::default() }],
        origin: Origin { account: a, id: "pf-ev".into(), ..Default::default() },
        ..Default::default()
    };
    s.mailbox.add_event(copy).unwrap()
}

/// A meeting that is in a public folder's calendar too, read before the owner's own copy: the
/// owner's own is the one answered and called off, and the public one stays.
#[test]
fn the_owners_own_copy_is_answered_and_not_a_public_folders() {
    for uid in [EXCHANGE_UID, "uid-1"] {
        let mut s = Session::at(crate::sample::mailbox(now(), 0), now(), 0);
        let a = exchange(&mut s, "ada@example.org");
        mirror_row(&mut s, a, 9_001);
        let public = in_public(&mut s, a, 9_001, uid);
        let mine = bring(&mut s, a, "", "g-1", uid);
        assert!(public < mine, "{uid}: the public copy comes first");

        let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
        let info = run(&mut s, "calendar.invitation", json!({"message": request}));
        assert_eq!((info["event"].as_u64(), &info["answerable"]), (Some(mine), &json!(true)), "{uid}: {info}");
        let answer = run(&mut s, "calendar.respond", json!({"message": request, "response": "tentative"}));
        assert_eq!(answer["event"], mine, "{uid}");
        let cancel = mail(&mut s, a, "bo@example.org", "CANCEL", "uid-1", "bo@example.org");
        assert_eq!(run(&mut s, "calendar.removeCancelled", json!({"message": cancel}))["removed"].as_u64(), Some(mine), "{uid}");
        assert!(s.mailbox.event(public).is_some(), "{uid}");
    }
}

/// An invitation in another account whose meeting only a public folder has: it is answered by
/// mail, as if the public copy weren't there.
#[test]
fn an_invitation_is_answered_though_a_public_folder_has_the_meeting() {
    let (mut s, a) = session();
    let ex = exchange(&mut s, "ada@example.net");
    mirror_row(&mut s, ex, 9_001);
    let public = in_public(&mut s, ex, 9_001, "uid-1");
    let before = s.mailbox.event(public).cloned();
    let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
    let info = run(&mut s, "calendar.invitation", json!({"message": request}));
    assert_eq!((&info["event"], &info["answerable"]), (&Value::Null, &json!(true)), "{info}");
    let answer = run(&mut s, "calendar.respond", json!({"message": request, "response": "accept"}));
    assert_ne!(answer["event"], public);
    assert_eq!(s.mailbox.event(public).cloned(), before);
}

/// A damaged file can leave a public folder's calendar first under the number of another one: the
/// owner's own meeting is found all the same.
#[test]
fn a_public_folder_under_the_same_number_does_not_judge_another_calendars_meeting() {
    let (mut s, a) = with_cys_calendar();
    let ex = exchange(&mut s, "ada@example.net");
    let mine = bring(&mut s, a, "", "g-1", EXCHANGE_UID);
    let number = s.mailbox.event(mine).unwrap().calendar;
    mirror_row(&mut s, ex, number);
    let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
    assert_eq!(run(&mut s, "calendar.invitation", json!({"message": request}))["event"].as_u64(), Some(mine));
}

/// So does a meeting in a colleague's calendar show the colleague's answer.
#[test]
fn a_public_folder_under_a_colleagues_number_does_not_hide_the_colleagues_answer() {
    let (mut s, a) = with_cys_calendar();
    let ex = exchange(&mut s, "ada@example.net");
    let theirs = bring(&mut s, a, "cy", "g-cy", "uid-1");
    let cy = Attendee { address: Address::new("Cy", "cy@example.org"), response: Response::Accepted, ..Default::default() };
    s.mailbox.event_mut(theirs).unwrap().attendees.push(cy);
    let number = s.mailbox.event(theirs).unwrap().calendar;
    mirror_row(&mut s, ex, number);
    assert_eq!(crate::cmd::calendar::owners_answer(&s, s.mailbox.event(theirs).unwrap()), Some(Response::Accepted));
}

/// The public folder's copy of the meeting is the meeting, under Exchange's wrapped ID too: it is
/// no conflict with itself.
#[test]
fn a_public_folders_copy_is_no_conflict_with_the_meeting() {
    for uid in [EXCHANGE_UID, "uid-1"] {
        let (mut s, a) = session();
        let ex = exchange(&mut s, "ada@example.net");
        mirror_row(&mut s, ex, 9_001);
        s.mailbox.calendars[0].visible = true;
        let public = in_public(&mut s, ex, 9_001, uid);
        let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
        let info = run(&mut s, "calendar.invitation", json!({"message": request}));
        assert!(info["day"].as_array().unwrap().iter().any(|o| o["id"] == public), "{uid}: {info}");
        assert!(info["conflicts"].as_array().unwrap().iter().all(|o| o["id"] != public), "{uid}: {info}");
    }
}

/// A mail about one day of a series is about the owner's own copy of that day, and not a public
/// folder's that has the series under the same name (CodeRabbit on #3243).
#[test]
fn one_day_of_a_series_is_the_owners_own_and_not_a_public_folders() {
    let mut s = Session::at(crate::sample::mailbox(now(), 0), now(), 0);
    let a = exchange(&mut s, "ada@example.org");
    mirror_row(&mut s, a, 9_001);
    let day = clock(15, 14).date;
    let public = in_public(&mut s, a, 9_001, "");
    let theirs = s.mailbox.event_mut(public).unwrap();
    (theirs.origin.series, theirs.origin.occurrence) = ("g-1".into(), Some(day));
    let series = bring(&mut s, a, "", "g-1", "uid-1");
    let event = s.mailbox.event_mut(series).unwrap();
    event.recurrence = Some(mailcraft_model::Recurrence::every(mailcraft_model::Freq::Daily));
    let mut mine = mailcraft_model::Event { recurrence: None, uid: String::new(), ..event.clone() };
    (mine.origin.id, mine.origin.series, mine.origin.occurrence) = ("g-2".into(), "g-1".into(), Some(day));
    let mine = s.mailbox.add_event(mine).unwrap();
    assert!(public < mine, "the public copy comes first");
    let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:uid-1\r\nSUMMARY:Design review\r\n\
         RECURRENCE-ID:20261015T140000Z\r\nDTSTART:20261015T140000Z\r\nDTEND:20261015T150000Z\r\nORGANIZER;CN=Org:mailto:bo@example.org\r\n\
         ATTENDEE;CN=Ada:mailto:ada@example.org\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    s.mailbox.message_mut(request).unwrap().attachments = vec![Attachment::new("invite.ics", "text/calendar", ics.as_bytes().to_vec())];
    let info = run(&mut s, "calendar.invitation", json!({"message": request}));
    assert_eq!((info["event"].as_u64(), &info["answerable"]), (Some(mine), &json!(true)), "{info}");
}

/// The public folder's copy of a series is the meeting on the day the mail is about, also when that day
/// was changed there; another day of the series is on beside it (CodeRabbit on #3184).
#[test]
fn a_public_folders_series_is_no_conflict_on_the_day_the_mail_is_about() {
    for uid in [EXCHANGE_UID, "uid-1"] {
        // (The day the mail's meeting is on, and how the public folder has the series: whole, with the 15th
        // changed, or as days of their own, its rule being one that can't be said here.)
        for (on, has) in [(15, "whole"), (15, "changed"), (16, "whole"), (15, "days"), (16, "days")] {
            let (mut s, a) = session();
            let ex = exchange(&mut s, "ada@example.net");
            mirror_row(&mut s, ex, 9_001);
            s.mailbox.calendars[0].visible = true;
            let series = in_public(&mut s, ex, 9_001, uid);
            let event = s.mailbox.event_mut(series).unwrap();
            event.recurrence = Some(mailcraft_model::Recurrence::every(mailcraft_model::Freq::Daily));
            event.origin.id = "pf-series".into();
            let mut public = series;
            if has == "days" {
                event.recurrence = None;
                (event.origin.id, event.origin.series) = ("pf-day".into(), "pf-series".into());
                (event.start, event.end) = (clock(on, 14), clock(on, 15));
            }
            if has == "changed" {
                event.exceptions.push(clock(15, 14).date);
                public = in_public(&mut s, ex, 9_001, "");
                let day = s.mailbox.event_mut(public).unwrap();
                (day.origin.series, day.origin.occurrence) = ("pf-series".into(), Some(clock(15, 14).date));
            }
            let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
            let ics = format!(
                "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:uid-1\r\nSUMMARY:Design review\r\n\
                 RECURRENCE-ID:20261015T140000Z\r\nDTSTART:202610{on}T140000Z\r\nDTEND:202610{on}T150000Z\r\nORGANIZER;CN=Org:mailto:bo@example.org\r\n\
                 ATTENDEE;CN=Ada:mailto:ada@example.org\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
            );
            s.mailbox.message_mut(request).unwrap().attachments = vec![Attachment::new("invite.ics", "text/calendar", ics.into_bytes())];
            let info = run(&mut s, "calendar.invitation", json!({"message": request}));
            let theirs = |list: &str| info[list].as_array().unwrap().iter().filter(|o| o["id"] == public).cloned().collect::<Vec<_>>();
            let beside = usize::from(on == 16);
            assert_eq!(theirs("conflicts").len(), beside, "{uid} {on} {has}: {info}");
            assert_eq!(theirs("day").iter().map(|o| o["self"] == true).collect::<Vec<_>>(), [on == 15], "{uid} {on} {has}: {info}");
            assert_eq!(info["event"], Value::Null, "and it is not the owner's");
        }
    }
}

/// A day of a series that names no series says by the instant it had there which day it is: the one
/// the mail moved is no conflict, and the day it was moved onto is (CodeRabbit on #3243).
#[test]
fn a_day_that_names_no_series_is_told_by_the_instant_it_had() {
    for (had, beside) in [(15, 0), (16, 1)] {
        let (mut s, a) = session();
        let ex = exchange(&mut s, "ada@example.net");
        mirror_row(&mut s, ex, 9_001);
        s.mailbox.calendars[0].visible = true;
        let public = in_public(&mut s, ex, 9_001, "uid-1");
        let day = s.mailbox.event_mut(public).unwrap();
        (day.start, day.end) = (clock(16, 14), clock(16, 15));
        day.origin.original = Some(clock(had, 14).to_timestamp(0));
        let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
        let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:uid-1\r\nSUMMARY:Design review\r\n\
             RECURRENCE-ID:20261015T140000Z\r\nDTSTART:20261016T140000Z\r\nDTEND:20261016T150000Z\r\nORGANIZER;CN=Org:mailto:bo@example.org\r\n\
             ATTENDEE;CN=Ada:mailto:ada@example.org\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        s.mailbox.message_mut(request).unwrap().attachments = vec![Attachment::new("invite.ics", "text/calendar", ics.as_bytes().to_vec())];
        let info = run(&mut s, "calendar.invitation", json!({"message": request}));
        let conflicts = info["conflicts"].as_array().unwrap().iter().filter(|o| o["id"] == public).count();
        assert_eq!(conflicts, beside, "the day of the {had}th: {info}");
    }
}

/// The same of a whole day, whose instant a server names by the midnight of the event's own zone, the
/// evening before in UTC (#3184 review). A day of a series with hours keeps the instant it had.
#[test]
fn a_whole_day_that_names_no_series_is_told_by_its_day() {
    use mailcraft_model::remote::{RemoteEvent, RemoteEventKind};
    let at = |day: u8, hour: u8| clock(day, hour).to_timestamp(0);
    for (had, beside) in [(14, 0), (15, 1)] {
        let (mut s, a) = session();
        let ex = exchange(&mut s, "ada@example.net");
        mirror_row(&mut s, ex, 9_001);
        s.mailbox.calendars[0].visible = true;
        let remote = RemoteEvent {
            id: "pf-ev".into(),
            uid: "uid-1".into(),
            title: "Fair".into(),
            kind: RemoteEventKind::Single,
            all_day: true,
            start: at(15, 22),
            end: at(16, 22),
            start_zone: "Europe/Berlin".into(),
            original: Some(at(had, 22)),
            ..Default::default()
        };
        let mut day = crate::cmd::remote::event_from_remote(&remote, "ada@example.net", &|_| 0);
        assert_eq!((day.start.date, day.origin.original), (clock(16, 0).date, Some(at(had + 1, 0))));
        (day.calendar, day.origin.account) = (9_001, ex);
        let public = s.mailbox.add_event(day).unwrap();
        let hours = RemoteEvent { original: Some(at(15, 14)), ..remote };
        // (Wherever this computer is: 14:00 UTC is midnight ten hours east of it.)
        for offset in [0, 10 * 60] {
            assert_eq!(crate::cmd::remote::event_from_remote(&hours, "", &|_| offset).origin.original, Some(at(15, 14)), "{offset}");
        }
        let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
        // Named by its date, or by the time that is midnight where the meeting is: in UTC, by
        // its own zone's clock or by another's. A time up to noon is of the date it says, and
        // of no other day (CodeRabbit on #3243).
        for named in [
            "RECURRENCE-ID;VALUE=DATE:20261015",
            "RECURRENCE-ID:20261014T220000Z",
            "RECURRENCE-ID;TZID=Europe/Berlin:20261015T000000",
            "RECURRENCE-ID;TZID=America/New_York:20261014T180000",
            "RECURRENCE-ID;TZID=America/New_York:20261015T060000",
            "RECURRENCE-ID:20261015T120000",
        ] {
            let ics = format!(
                "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:uid-1\r\nSUMMARY:Fair\r\n\
                 {named}\r\nDTSTART;VALUE=DATE:20261016\r\nDTEND;VALUE=DATE:20261017\r\n\
                 ORGANIZER;CN=Org:mailto:bo@example.org\r\nATTENDEE;CN=Ada:mailto:ada@example.org\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
            );
            s.mailbox.message_mut(request).unwrap().attachments = vec![Attachment::new("invite.ics", "text/calendar", ics.as_bytes().to_vec())];
            let info = run(&mut s, "calendar.invitation", json!({"message": request}));
            let conflicts = info["conflicts"].as_array().unwrap().iter().filter(|o| o["id"] == public).count();
            assert_eq!(conflicts, beside, "named by the evening of the {had}th, {named}: {info}");
        }
    }
}

/// A damaged file can leave a copy of a calendar on the web first under the number of the owner's: the
/// owner's own meeting is found, and called off, all the same (CodeRabbit on #3184).
#[test]
fn a_calendar_on_the_web_under_the_same_number_does_not_judge_the_owners_meeting() {
    let (mut s, a) = with_cys_calendar();
    let mine = bring(&mut s, a, "", "g-1", "uid-1");
    let number = s.mailbox.event(mine).unwrap().calendar;
    let web = mailcraft_model::Calendar { id: number, name: "Web".into(), subscription: Some(Default::default()), ..Default::default() };
    s.mailbox.calendars.insert(0, web);
    let cancel = mail(&mut s, a, "bo@example.org", "CANCEL", "uid-1", "bo@example.org");
    assert_eq!(run(&mut s, "calendar.removeCancelled", json!({"message": cancel}))["removed"].as_u64(), Some(mine));
}

/// What a public folder's calendar holds is the organisation's: it isn't reminded of, and it goes
/// into no message as the owner's. The owner's own calendar under the same number, which a damaged
/// file can leave, is still the owner's.
#[test]
fn a_public_folders_appointments_neither_remind_nor_go_out_as_the_owners() {
    for shared_number in [false, true] {
        let mut s = Session::at(mailcraft_model::Mailbox::default(), now(), 0);
        let own = run(&mut s, "calendar.addCalendar", json!({"name": "Mine"}))["id"].as_u64().unwrap();
        let mine = json!({"title": "Dentist", "start": "2026-10-15T09:00", "end": "2026-10-15T10:00", "calendar": own, "reminder": 60});
        run(&mut s, "calendar.new", mine);
        let ex = exchange(&mut s, "ada@example.org");
        let number = if shared_number { own } else { 9_001 };
        mirror_row(&mut s, ex, number);
        s.mailbox.calendars[0].visible = true;
        let public = in_public(&mut s, ex, number, "uid-1");
        s.mailbox.event_mut(public).unwrap().reminder_minutes = Some(60);
        // (One of a server's that names no account, which a damaged file can leave there, may be the
        // public folder's as well.)
        let nobodys = in_public(&mut s, 0, number, "uid-2");
        s.mailbox.event_mut(nobodys).unwrap().reminder_minutes = Some(60);
        let day_of_series = in_public(&mut s, 0, number, "uid-3");
        let day = s.mailbox.event_mut(day_of_series).unwrap();
        (day.reminder_minutes, day.origin.series, day.origin.id) = (Some(60), "pf-series".into(), String::new());

        let due: Vec<String> = crate::cmd::view::due_reminders(&s, clock(15, 13)).into_iter().map(|r| r.title).collect();
        assert_eq!(due, ["Dentist"], "shared number: {shared_number}");
        let coming: Vec<String> = crate::cmd::view::upcoming_reminders(&s, now(), 64).into_iter().map(|u| u.title).collect();
        assert_eq!(coming, ["Dentist"], "shared number: {shared_number}");

        for calendar in [None, Some(own)] {
            let mut asked = json!({"from": "2026-10-15", "to": "2026-10-15", "detail": "full"});
            if let Some(id) = calendar {
                asked["calendar"] = json!(id);
            }
            run(&mut s, "calendar.email", asked);
            let said = s.compose.as_ref().unwrap().body.text().text();
            assert!(said.contains("Dentist") && !said.contains("Design review"), "shared number: {shared_number}, {calendar:?}: {said}");
        }
        if !shared_number {
            assert!(s.run("calendar.email", &json!({"calendar": number})).is_err(), "a public folder's calendar can't be named either");
        }
    }
}

/// An appointment that names its server's item but no account of the mailbox, where a public folder's
/// calendar stands under its number: it can't be told from the public folder's, so it is neither
/// changed, deleted, categorized nor moved away, also beside the owner's own calendar under that
/// number. What the owner made there is the owner's (CodeRabbit on #3243).
#[test]
fn an_appointment_that_may_be_a_public_folders_is_not_changed_from_here() {
    for shared_number in [false, true] {
        for account in [0, 9_999] {
            let mut s = Session::at(mailcraft_model::Mailbox::default(), now(), 0);
            let own = run(&mut s, "calendar.addCalendar", json!({"name": "Mine"}))["id"].as_u64().unwrap();
            let side = run(&mut s, "calendar.addCalendar", json!({"name": "Side"}))["id"].as_u64().unwrap();
            let ex = exchange(&mut s, "ada@example.org");
            let number = if shared_number { own } else { 9_001 };
            mirror_row(&mut s, ex, number);
            let nobodys = in_public(&mut s, account, number, "uid-2");
            let before = s.mailbox.event(nobodys).unwrap().clone();
            for (command, params) in [
                ("calendar.edit", json!({"id": nobodys, "title": "Changed"})),
                ("calendar.delete", json!({"id": nobodys})),
                ("calendar.categorize", json!({"id": nobodys, "category": "Red"})),
                ("calendar.paste", json!({"items": [{"id": nobodys}], "cut": true, "start": "2026-10-16T09:00", "calendar": side})),
            ] {
                let refused = s.run(command, &params).expect_err(command).to_string();
                assert!(refused.contains("public folder"), "{command}, shared number: {shared_number}, account {account}: {refused}");
                assert_eq!(s.mailbox.event(nobodys), Some(&before), "{command}");
            }
            // (Nor does a file with the same meeting replace it: what the file has is added beside it.)
            let file = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:uid-2\r\nORGANIZER:mailto:bo@example.org\r\nSUMMARY:From a file\r\nDTSTART:20261015T140000\r\nDTEND:20261015T150000\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
            let read = crate::io::import(&mut s, "meeting.ics", file.as_bytes(), None).unwrap();
            assert_eq!((read["events"].as_u64(), read["updated"].as_u64()), (Some(1), Some(0)), "{read}");
            assert_eq!(s.mailbox.event(nobodys), Some(&before), "import");
        }
    }
    let mut s = Session::at(mailcraft_model::Mailbox::default(), now(), 0);
    let own = run(&mut s, "calendar.addCalendar", json!({"name": "Mine"}))["id"].as_u64().unwrap();
    let made = json!({"title": "Dentist", "start": "2026-10-15T09:00", "end": "2026-10-15T10:00", "calendar": own});
    let mine = run(&mut s, "calendar.new", made)["id"].as_u64().unwrap();
    let ex = exchange(&mut s, "ada@example.org");
    mirror_row(&mut s, ex, own);
    run(&mut s, "calendar.edit", json!({"id": mine, "title": "Dentist, moved"}));
    run(&mut s, "calendar.delete", json!({"id": mine}));
    assert!(s.mailbox.event(mine).is_none());
}

/// A public folder's appointment is copied into the owner's own calendar, also when a damaged file
/// left the two under one number: the copy is a new appointment, and the rights that count are those
/// of the calendar it goes into. It can't be cut from the public folder (CodeRabbit on #3243).
#[test]
fn a_public_folders_appointment_is_copied_into_an_own_calendar_under_its_number() {
    for shared_number in [false, true] {
        let mut s = Session::at(mailcraft_model::Mailbox::default(), now(), 0);
        let own = run(&mut s, "calendar.addCalendar", json!({"name": "Mine"}))["id"].as_u64().unwrap();
        let ex = exchange(&mut s, "ada@example.org");
        let number = if shared_number { own } else { 9_001 };
        mirror_row(&mut s, ex, number);
        let public = in_public(&mut s, ex, number, "uid-1");
        let before = s.mailbox.event(public).unwrap().clone();
        let paste = |cut: bool| json!({"items": [{"id": public}], "cut": cut, "start": "2026-10-16T09:00", "calendar": own});

        assert!(s.run("calendar.paste", &paste(true)).is_err(), "shared number: {shared_number}");
        let made = run(&mut s, "calendar.paste", paste(false))["ids"][0].as_u64().unwrap();
        let copy = s.mailbox.event(made).unwrap();
        assert_eq!((copy.calendar, copy.origin.account, copy.start), (own, 0, clock(16, 9)), "shared number: {shared_number}");
        assert_eq!(s.mailbox.event(public), Some(&before), "the public folder's stays as it was");
        assert!(s.mailbox.event_changes.is_empty(), "and no server is told anything");
    }
}

/// Which of the calendars under one number a reminder is judged by doesn't depend on which comes
/// first: an ordinary one of the appointment's account before that account's public folder, and where
/// two ordinary ones don't agree, neither (CodeRabbit on #3243).
#[test]
fn whose_an_appointment_is_does_not_depend_on_the_order_of_the_calendars() {
    use mailcraft_model::{Calendar, Origin};
    let reminded = |others: &[(&str, Rights)], mirror: bool, turned: bool| {
        let mut s = Session::at(mailcraft_model::Mailbox::default(), now(), 0);
        let ex = exchange(&mut s, "ada@example.org");
        s.mailbox.calendars.clear();
        if mirror {
            mirror_row(&mut s, ex, 9_001);
        }
        for (id, rights) in others {
            let origin = Origin { account: ex, id: (*id).into(), ..Default::default() };
            s.mailbox.calendars.push(Calendar { id: 9_001, name: (*id).into(), rights: *rights, origin, ..Default::default() });
        }
        if turned {
            s.mailbox.calendars.reverse();
        }
        let event = in_public(&mut s, ex, 9_001, "uid-1");
        s.mailbox.event_mut(event).unwrap().reminder_minutes = Some(60);
        let due = !crate::cmd::view::due_reminders(&s, clock(15, 13)).is_empty();
        assert_eq!(due, !crate::cmd::view::upcoming_reminders(&s, now(), 64).is_empty(), "both lists say the same");
        due
    };
    for turned in [false, true] {
        assert!(reminded(&[("work", Rights::Edit)], false, turned), "turned: {turned}");
        assert!(reminded(&[("work", Rights::Edit)], true, turned), "the ordinary one decides, turned: {turned}");
        assert!(!reminded(&[], true, turned), "a public folder's alone, turned: {turned}");
        assert!(!reminded(&[("work", Rights::Edit), ("busy", Rights::FreeBusy)], false, turned), "they don't agree, turned: {turned}");
        let two = [("work", Rights::Edit), ("home", Rights::Edit)];
        assert!(reminded(&two, false, turned), "both are the owner's, turned: {turned}");
        assert!(!reminded(&two, true, turned), "it may be the public folder's, turned: {turned}");
    }
    // Two calendars of this computer's and a public folder's: what was made here is the owner's, what a
    // server named may be the public folder's (CodeRabbit on #3184).
    for turned in [false, true] {
        let mut s = Session::at(mailcraft_model::Mailbox::default(), now(), 0);
        let own = run(&mut s, "calendar.addCalendar", json!({"name": "Mine"}))["id"].as_u64().unwrap();
        s.mailbox.calendars.push(Calendar { id: own, name: "Mine too".into(), ..Default::default() });
        let ex = exchange(&mut s, "ada@example.org");
        mirror_row(&mut s, ex, own);
        if turned {
            s.mailbox.calendars.reverse();
        }
        for (id, due) in [("pf-ev", false), ("", true)] {
            let event = in_public(&mut s, 0, own, "uid-1");
            let e = s.mailbox.event_mut(event).unwrap();
            (e.reminder_minutes, e.origin.id) = (Some(60), id.into());
            assert_eq!(crate::cmd::view::due_reminders(&s, clock(15, 13)).len(), usize::from(due), "{id:?}, turned: {turned}");
        }
    }
    // One that a server named and that names no account may be anybody's under that number: beside a
    // calendar only this computer has, a colleague's counts too. One made here is the owner's.
    for turned in [false, true] {
        let mut s = Session::at(mailcraft_model::Mailbox::default(), now(), 0);
        let own = run(&mut s, "calendar.addCalendar", json!({"name": "Mine"}))["id"].as_u64().unwrap();
        let ex = exchange(&mut s, "ada@example.org");
        let origin = Origin { account: ex, id: "busy".into(), ..Default::default() };
        s.mailbox.calendars.push(Calendar { id: own, name: "Cy".into(), rights: Rights::FreeBusy, origin, ..Default::default() });
        if turned {
            s.mailbox.calendars.reverse();
        }
        for (id, due) in [("pf-ev", false), ("", true)] {
            let event = in_public(&mut s, 0, own, "uid-1");
            let e = s.mailbox.event_mut(event).unwrap();
            (e.reminder_minutes, e.origin.id) = (Some(60), id.into());
            assert_eq!(crate::cmd::view::due_reminders(&s, clock(15, 13)).len(), usize::from(due), "{id:?}, turned: {turned}");
        }
    }
}

/// Of a message of which only the headers and the server's preview are here, nobody knows yet
/// whether it carries an invitation: it isn't said to carry none.
#[test]
fn a_message_that_isnt_downloaded_yet_is_not_said_to_carry_no_invitation() {
    let (mut s, a) = session();
    let invited = mail(&mut s, a, "bob@example.org", "REQUEST", "review-1", "bob@example.org");
    let message = std::sync::Arc::make_mut(s.mailbox.messages.get_mut(&invited).unwrap());
    let whole = std::mem::take(&mut message.attachments);
    message.unfetched = true;
    // (Said the same whatever was asked for: to read it, answer it, take it off or show it.)
    for (command, params) in [
        ("calendar.invitation", json!({"message": invited})),
        ("calendar.respond", json!({"message": invited, "response": "accept", "send": true})),
        ("calendar.removeCancelled", json!({"message": invited})),
        ("calendar.showInvitation", json!({"message": invited})),
    ] {
        let said = s.run(command, &params).unwrap_err().to_string();
        assert_eq!(said, "this message isn't downloaded yet: open it once you're online, then try again", "{command}");
    }
    let message = std::sync::Arc::make_mut(s.mailbox.messages.get_mut(&invited).unwrap());
    (message.attachments, message.unfetched) = (whole, false);
    assert_eq!(run(&mut s, "calendar.invitation", json!({"message": invited}))["title"], "Design review");
    let message = std::sync::Arc::make_mut(s.mailbox.messages.get_mut(&invited).unwrap());
    message.attachments.clear();
    let said = s.run("calendar.invitation", &json!({"message": invited})).unwrap_err().to_string();
    assert_eq!(said, "This message carries no invitation.");
}

fn verdict(s: &Session, id: &str, params: &Value) -> Verdict {
    agent::check(s, id, params, &[])
}

/// A meeting its organizer called off goes from the server that keeps it: a deletion, as Delete's own is.
#[test]
fn taking_out_a_cancelled_meeting_a_server_keeps_asks_as_a_deletion() {
    let (mut s, a) = session();
    let event = served_guest_meeting(&mut s, a);
    let real = mail(&mut s, a, "bo@example.org", "CANCEL", "uid-1", "bo@example.org");
    let stray = mail(&mut s, a, "mallory@example.org", "CANCEL", "uid-1", "bo@example.org");
    let params = json!({"message": real});
    let Verdict::Ask(Class::Delete, what) = verdict(&s, "calendar.removeCancelled", &params) else { panic!("it runs unasked") };
    assert!(what.contains("Design review") && what.contains("ada@example.org"), "{what}");
    // One the command refuses is refused by it, with no question.
    assert_eq!(verdict(&s, "calendar.removeCancelled", &json!({"message": stray})), Verdict::Run);
    refused(&mut s, stray);
    assert_eq!(agent::check(&s, "calendar.removeCancelled", &params, &[Class::Delete]), Verdict::Run);
    run(&mut s, "calendar.removeCancelled", params);
    assert!(s.mailbox.event(event).is_none());
}

/// A decline is said to take the meeting out of the calendar only when it does.
#[test]
fn a_decline_the_command_refuses_is_not_asked_about() {
    for (name, change) in [
        ("the owner's own", (|e| e.origin.guest = false) as fn(&mut mailcraft_model::Event)),
        ("not on the server yet", |e| e.origin.id.clear()),
        ("a guest's", |_| {}),
    ] {
        let (mut s, a) = session();
        let event = served_guest_meeting(&mut s, a);
        change(s.mailbox.event_mut(event).unwrap());
        let params = json!({"id": event, "response": "decline", "send": false});
        let verdict = verdict(&s, "calendar.respond", &params);
        let ran = s.run("calendar.respond", &params);
        assert_eq!(matches!(verdict, Verdict::Ask(Class::Delete, _)), ran.is_ok() && s.mailbox.event(event).is_none(), "{name}: {verdict:?} {ran:?}");
        assert_eq!(ran.is_ok(), name == "a guest's", "{name}: {ran:?}");
    }
    // And for the invitation in the mail.
    for (name, from, organizer) in
        [("its organizer's", "bo@example.org", "bo@example.org"), ("a stranger's", "mallory@example.org", "mallory@example.org")]
    {
        let (mut s, a) = session();
        let event = served_guest_meeting(&mut s, a);
        let request = mail(&mut s, a, from, "REQUEST", "uid-1", organizer);
        let params = json!({"message": request, "response": "decline", "send": false});
        let verdict = verdict(&s, "calendar.respond", &params);
        let ran = s.run("calendar.respond", &params);
        assert_eq!(matches!(verdict, Verdict::Ask(Class::Delete, _)), ran.is_ok() && s.mailbox.event(event).is_none(), "{name}: {verdict:?} {ran:?}");
        assert_eq!(ran.is_ok(), name == "its organizer's", "{name}: {ran:?}");
    }
}

/// An invitation in the mail whose meeting is in a colleague's calendar is answered in that copy: asked
/// about, as the answer to the meeting itself is.
#[test]
fn an_invitation_answered_in_a_colleagues_calendar_is_asked_about() {
    let (mut s, a) = with_cys_calendar();
    let theirs = bring(&mut s, a, "cy", "g-cy", "uid-1");
    let request = mail(&mut s, a, "bo@example.org", "REQUEST", "uid-1", "bo@example.org");
    let params = json!({"message": request, "response": "accept", "send": false});
    let asked = verdict(&s, "calendar.respond", &params);
    assert!(matches!(asked, Verdict::Ask(Class::Send, _)), "{asked:?}");
    s.agent = Some(Vec::new());
    assert!(s.run("calendar.respond", &params).is_err());
    s.agent = Some(vec![Class::Send]);
    assert_eq!(run(&mut s, "calendar.respond", params)["event"].as_u64(), Some(theirs));
}
