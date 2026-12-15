// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The rules a calendar change keeps on its way to an Exchange server: it names the version it
//! was made to, says only what changed, sends mail only with the owner's yes, and a change the
//! server refuses because the item changed there leaves the server's version.

use std::collections::VecDeque;
use std::future::{Future, ready};
use std::sync::Mutex;

use mailcraft_model::remote::{EventChangeKind, EventFields, EventOp, EventOutcome, EventRepeat, EventResult, EventsUpload};
use mailcraft_model::{Freq, Recurrence, Response};
use mailcraft_time::Date;

use crate::directory_run::sync_directory;
use crate::standin::response;

/// A server that answers each request with the next of its answers, and writes the requests down.
pub(super) struct Script {
    answers: Mutex<VecDeque<String>>,
    asked: Mutex<Vec<String>>,
    /// Whether each request may be sent again after a lost connection.
    repeatable: Mutex<Vec<bool>>,
    /// From this many requests left to be scripted on, answer busy instead (#1365 review).
    busy_from: Mutex<usize>,
}

impl Script {
    pub(super) fn new(answers: &[String]) -> Self {
        Self {
            answers: Mutex::new(answers.iter().cloned().collect()),
            asked: Mutex::new(Vec::new()),
            repeatable: Mutex::new(Vec::new()),
            busy_from: Mutex::new(usize::MAX),
        }
    }

    /// Answer every request after the first `n` scripted ones with a busy one-second
    /// Retry-After, as a server working its queue down does.
    pub(super) fn busy_from(self, n: usize) -> Self {
        *self.busy_from.lock().unwrap() = n;
        self
    }

    pub(super) fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl crate::http::HttpExchange for Script {
    fn exchange(&self, request: &crate::http::HttpRequest) -> impl Future<Output = Result<crate::http::HttpResponse, crate::http::TransportError>> {
        self.asked.lock().unwrap().push(String::from_utf8_lossy(request.body()).into_owned());
        self.repeatable.lock().unwrap().push(request.is_repeatable());
        let mut left = self.busy_from.lock().unwrap();
        if *left != usize::MAX {
            if *left == 0 {
                return ready(Ok(crate::http::HttpResponse::new(429, Vec::new()).with_field("Retry-After", "1")));
            }
            *left = left.saturating_sub(1);
        }
        drop(left);
        let body = self.answers.lock().unwrap().pop_front().unwrap_or_else(|| response("Nothing", ""));
        ready(Ok(crate::http::HttpResponse::new(200, body.into_bytes())))
    }
}

pub(super) fn ok(operation: &str, items: &str) -> String {
    response(
        operation,
        &format!(
            r#"<m:{operation}ResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{items}</m:Items></m:{operation}ResponseMessage>"#
        ),
    )
}

fn refused(operation: &str, code: &str) -> String {
    response(
        operation,
        &format!(r#"<m:{operation}ResponseMessage ResponseClass="Error"><m:ResponseCode>{code}</m:ResponseCode></m:{operation}ResponseMessage>"#),
    )
}

fn deleted() -> String {
    response(
        "DeleteItem",
        r#"<m:DeleteItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode></m:DeleteItemResponseMessage>"#,
    )
}

/// Send `op` up through `server`: its outcome.
fn push(server: &Script, op: EventOp) -> EventOutcome {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        changes: Some(EventsUpload { ops: vec![op], ..Default::default() }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, server, &request, &cancel, &mut |_| true)).unwrap();
    result.uploaded.unwrap().outcomes.into_iter().next().unwrap()
}

fn update(fields: EventFields) -> EventOp {
    EventOp { kind: EventChangeKind::Update, remote: "e-1".into(), change_key: "ck-1".into(), fields, ..Default::default() }
}

#[test]
fn a_change_names_the_version_it_was_made_to_and_only_what_changed() {
    let server = Script::new(&[ok("UpdateItem", r#"<t:CalendarItem><t:ItemId Id="e-1" ChangeKey="ck-2"/></t:CalendarItem>"#)]);
    let outcome = push(&server, update(EventFields { title: Some("Board".into()), ..Default::default() }));
    assert_eq!((outcome.result, outcome.change_key.as_str()), (EventResult::Done, "ck-2"));
    let asked = server.asked();
    let [sent] = asked.as_slice() else { panic!("{asked:?}") };
    assert!(sent.contains(r#"Id="e-1" ChangeKey="ck-1""#), "{sent}");
    // (Never `AutoResolve`, which overwrites most of what changed there.)
    assert!(sent.contains(r#"ConflictResolution="NeverOverwrite""#), "{sent}");
    assert!(sent.contains("item:Subject"), "{sent}");
    // Nothing else is set, and nothing is cleared.
    assert_eq!(sent.matches("<t:SetItemField>").count(), 1, "{sent}");
    assert!(!sent.contains("DeleteItemField"), "{sent}");
    // Not a meeting the owner said to tell anybody about.
    assert!(sent.contains(r#"SendMeetingInvitationsOrCancellations="SendToNone""#), "{sent}");
}

#[test]
fn a_change_without_a_version_to_name_is_not_sent() {
    let server = Script::new(&[]);
    let op = EventOp { change_key: String::new(), ..update(EventFields { title: Some("Board".into()), ..Default::default() }) };
    let outcome = push(&server, op);
    assert_eq!(outcome.result, EventResult::Refused);
    assert!(server.asked().iter().all(|sent| !sent.contains("UpdateItem")));
}

#[test]
fn a_change_to_an_item_changed_on_the_server_leaves_the_server_s_version() {
    for code in ["ErrorIrresolvableConflict", "ErrorStaleObject"] {
        let server = Script::new(&[refused("UpdateItem", code)]);
        let outcome = push(&server, update(EventFields { title: Some("Board".into()), ..Default::default() }));
        // Refused: the engine puts the server's version back and tells the owner.
        assert_eq!((outcome.result, outcome.error.as_str()), (EventResult::Refused, "it was changed on the server meanwhile"), "{code}");
    }
}

#[test]
fn a_series_rule_changed_without_its_time_counts_from_its_own_first_day() {
    let server = Script::new(&[ok("UpdateItem", r#"<t:CalendarItem><t:ItemId Id="e-1" ChangeKey="ck-2"/></t:CalendarItem>"#)]);
    let rule = Recurrence { freq: Freq::Monthly, interval: 1, ..Recurrence::default() };
    let first = Date { year: 2026, month: 10, day: 15 };
    push(&server, update(EventFields { repeat: Some(EventRepeat { rule: Some(rule), first }), ..Default::default() }));
    let sent = server.asked().concat();
    assert!(sent.contains("<t:DayOfMonth>15</t:DayOfMonth>"), "{sent}");
    assert!(sent.contains("<t:StartDate>2026-10-15</t:StartDate>"), "{sent}");
    assert!(!sent.contains("1970"), "{sent}");
}

#[test]
fn a_deletion_names_its_version_and_cancels_only_with_the_owner_s_yes() {
    let server = Script::new(&[deleted()]);
    let op = EventOp { kind: EventChangeKind::Delete, remote: "e-1".into(), change_key: "ck-1".into(), ..Default::default() };
    assert_eq!(push(&server, op).result, EventResult::Done);
    let sent = server.asked().concat();
    assert!(sent.contains(r#"ChangeKey="ck-1""#) && sent.contains(r#"SendMeetingCancellations="SendToNone""#), "{sent}");
}

fn answer(send: bool) -> EventOp {
    EventOp {
        kind: EventChangeKind::Respond,
        remote: "e-1".into(),
        change_key: "ck-1".into(),
        response: Response::Declined,
        send,
        comment: "Away that week".into(),
        ..Default::default()
    }
}

#[test]
fn an_answer_is_sent_by_the_server_only_with_the_owner_s_yes() {
    // Sent: the server sends it, with the note.
    let server = Script::new(&[ok("CreateItem", "")]);
    assert_eq!(push(&server, answer(true)).result, EventResult::Done);
    let asked = server.asked();
    // (Then the version the answer left the item, for what else waits for it.)
    let [sent, _version] = asked.as_slice() else { panic!("{asked:?}") };
    assert!(sent.contains(r#"MessageDisposition="SendAndSaveCopy""#) && sent.contains("Away that week"), "{sent}");
    assert!(sent.contains(r#"<t:ReferenceItemId Id="e-1" ChangeKey="ck-1""#), "{sent}");

    // Not sent: only saved, without the note, and what the server saved is deleted again.
    let draft = r#"<t:MeetingResponseMessage><t:ItemId Id="d-1" ChangeKey="dk-1"/></t:MeetingResponseMessage>"#;
    let server = Script::new(&[ok("CreateItem", draft), deleted()]);
    assert_eq!(push(&server, answer(false)).result, EventResult::Done);
    let asked = server.asked();
    let [made, gone, _version] = asked.as_slice() else { panic!("{asked:?}") };
    assert!(made.contains(r#"MessageDisposition="SaveOnly""#) && !made.contains("SendAndSaveCopy"), "{made}");
    assert!(!made.contains("Away that week"), "{made}");
    assert!(gone.contains("<m:DeleteItem") && gone.contains(r#"Id="d-1""#) && gone.contains("SoftDelete"), "{gone}");
}

#[test]
fn an_answer_to_an_older_version_of_the_meeting_leaves_the_server_s() {
    let server = Script::new(&[refused("CreateItem", "ErrorIrresolvableConflict")]);
    let outcome = push(&server, answer(true));
    assert_eq!((outcome.result, outcome.error.as_str()), (EventResult::Refused, "it was changed on the server meanwhile"));
}

#[test]
fn a_meeting_forwarded_without_the_owner_s_yes_writes_to_nobody() {
    let server = Script::new(&[]);
    let op = EventOp {
        kind: EventChangeKind::Forward,
        remote: "e-1".into(),
        to: vec![mailcraft_model::Address::new("Bo", "bo@example.org")],
        send: false,
        ..Default::default()
    };
    assert_ne!(push(&server, op).result, EventResult::Done);
    assert!(server.asked().is_empty());
}

/// The series' master, as `GetItem` of its UID gives it, at the version `key`.
fn master(key: &str) -> String {
    ok("GetItem", &format!(r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="{key}"/><t:UID>uid-1</t:UID></t:CalendarItem>"#))
}

/// One occurrence of a series, as a calendar view gives it.
fn occurrence(id: &str, key: &str, uid: &str, start: &str) -> String {
    format!(
        r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="{key}"/><t:Start>{start}</t:Start><t:End>{start}</t:End><t:UID>{uid}</t:UID><t:CalendarItemType>Occurrence</t:CalendarItemType></t:CalendarItem>"#
    )
}

/// A `GetItem` answer: one message for each of `items`, the item whole, or (`None`) an error.
fn whole(items: &[Option<String>]) -> String {
    let messages: String = items
        .iter()
        .map(|item| match item {
            Some(item) => format!(
                r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{item}</m:Items></m:GetItemResponseMessage>"#
            ),
            None => r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#.to_owned(),
        })
        .collect();
    response("GetItem", &messages)
}

fn view(items: &str) -> String {
    response(
        "FindItem",
        &format!(
            r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="true"><t:Items>{items}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#
        ),
    )
}

#[test]
fn one_occurrence_of_a_series_is_found_by_its_time_and_deleted_alone() {
    let at = mailcraft_time::iso_to_timestamp("2026-10-14T09:00:00Z", 0).unwrap();
    let items = [
        occurrence("o-13", "k-13", "uid-1", "2026-10-13T09:00:00Z"),
        occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z"),
        // Another series at the same time.
        occurrence("x-14", "k-x", "uid-2", "2026-10-14T09:00:00Z"),
    ]
    .concat();
    let read = whole(&[
        Some(occurrence("o-13", "k-13", "uid-1", "2026-10-13T09:00:00Z")),
        Some(occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z")),
    ]);
    let server = Script::new(&[master("sk-1"), view(&items), read, deleted()]);
    let op = EventOp { kind: EventChangeKind::Delete, series: "s-1".into(), change_key: "sk-1".into(), occurrence: at, ..Default::default() };
    assert_eq!(push(&server, op).result, EventResult::Done);
    let asked = server.asked();
    let [uid, listed, read, gone, _version] = asked.as_slice() else { panic!("{asked:?}") };
    // The list asks for nothing a list can't give; the occurrences of that series are read whole.
    assert!(!listed.contains("item:Body") && !listed.contains("calendar:Recurrence"), "{listed}");
    assert!(read.contains(r#"Id="o-14""#) && !read.contains(r#"Id="x-14""#), "{read}");
    assert!(uid.contains(r#"<t:ItemId Id="s-1""#), "{uid}");
    assert!(gone.contains(r#"Id="o-14" ChangeKey="k-14""#), "{gone}");

    // The day is no longer there: gone, and nothing is deleted.
    let server = Script::new(&[master("sk-1"), view("")]);
    let op = EventOp { kind: EventChangeKind::Delete, series: "s-1".into(), change_key: "sk-1".into(), occurrence: at, ..Default::default() };
    assert_eq!(push(&server, op).result, EventResult::Gone);
    assert!(server.asked().iter().all(|sent| !sent.contains("<m:DeleteItem")));
}

#[test]
fn one_occurrence_changed_becomes_the_series_exception_under_its_own_name() {
    let at = mailcraft_time::iso_to_timestamp("2026-10-14T09:00:00Z", 0).unwrap();
    let server = Script::new(&[
        master("sk-1"),
        view(&occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z")),
        whole(&[Some(occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z"))]),
        ok("UpdateItem", r#"<t:CalendarItem><t:ItemId Id="o-14" ChangeKey="k-15"/></t:CalendarItem>"#),
    ]);
    let op = EventOp {
        kind: EventChangeKind::Update,
        series: "s-1".into(),
        change_key: "sk-1".into(),
        occurrence: at,
        fields: EventFields { location: Some("Room 2".into()), ..Default::default() },
        ..Default::default()
    };
    let outcome = push(&server, op);
    assert_eq!((outcome.result, outcome.remote.as_str(), outcome.change_key.as_str()), (EventResult::Done, "o-14", "k-15"));
    let asked = server.asked();
    assert!(asked.get(3).is_some_and(|sent| sent.contains(r#"Id="o-14" ChangeKey="k-14""#) && sent.contains("calendar:Location")), "{asked:?}");
}

#[test]
fn a_new_event_carries_its_mark_and_a_read_brings_it_back() {
    let server =
        Script::new(&[view(""), ok("CreateItem", r#"<t:CalendarItem><t:ItemId Id="e-9" ChangeKey="ck-9"/></t:CalendarItem>"#), ok("UpdateItem", "")]);
    let op = EventOp {
        kind: EventChangeKind::Create,
        token: "mc-token-1".into(),
        fields: EventFields { title: Some("Lunch".into()), ..Default::default() },
        ..Default::default()
    };
    assert_eq!(push(&server, op).result, EventResult::Done);
    let made = server.asked().into_iter().nth(1).unwrap();
    assert!(made.contains(r#"PropertyName="MailCraftToken""#) && made.contains("<t:Value>mc-token-1</t:Value>"), "{made}");
    // And a read brings it back.
    let read = format!(
        r#"<t:CalendarItem><t:ItemId Id="e-9" ChangeKey="ck-9"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:ExtendedProperty><t:ExtendedFieldURI PropertySetId="{}" PropertyName="MailCraftToken" PropertyType="String"/><t:Value>mc-token-1</t:Value></t:ExtendedProperty></t:CalendarItem>"#,
        "6F1C3D2E-8A4B-4C5D-9E7F-1A2B3C4D5E6F"
    );
    let find = crate::directory::FindItems::new("f-1", 0, 10);
    let reply = crate::reply::Reply::parse(view(&read).as_bytes()).unwrap();
    let page = find.answer(&reply).unwrap();
    assert_eq!(page.items[0].token, "mc-token-1");
    // Asked for when items are read whole, not in a list.
    assert!(crate::directory::GetCalendarItems::new(&["e-9".to_owned()]).element().write().contains("MailCraftToken"));
}

/// A calendar is read as a list of what is in it, then each item whole, a batch to a request: an
/// item the server can't give fails that item alone, and the read is then not taken for whole
/// (so nothing missing from it is taken for gone).
#[test]
fn a_calendar_is_listed_then_read_whole_and_an_item_that_fails_fails_alone() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Subject>{id}</t:Subject><t:Body BodyType="Text">Notes</t:Body><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let listed = format!("{}{}", single("a-1"), single("a-2"));
    let server = Script::new(&[view(""), view(&listed), whole(&[Some(single("a-1")), None])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &[],
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert_eq!(read.events.iter().map(|e| (e.id.as_str(), e.description.as_str())).collect::<Vec<_>>(), [("a-1", "Notes")]);
    assert!(!read.complete);
    let asked = server.asked();
    assert!(asked.iter().take(2).all(|sent| sent.contains("<t:BaseShape>IdOnly</t:BaseShape>") && !sent.contains("item:Body")), "{asked:?}");
    assert!(asked.get(2).is_some_and(|sent| sent.contains("<m:GetItem") && sent.contains("item:Body") && sent.contains(r#"Id="a-2""#)), "{asked:?}");
}

/// Send `ops` up through `server`, in one run: their outcomes.
fn push_all(server: &Script, ops: Vec<EventOp>) -> Vec<EventOutcome> {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        changes: Some(EventsUpload { ops, ..Default::default() }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, server, &request, &cancel, &mut |_| true)).unwrap();
    result.uploaded.unwrap().outcomes
}

fn at_14() -> i64 {
    mailcraft_time::iso_to_timestamp("2026-10-14T09:00:00Z", 0).unwrap()
}

/// A change to one occurrence is made to the version of the series the owner saw: a series that
/// was changed on the server since (its master's version is another) keeps the server's, and the
/// owner is told; nothing is changed, deleted or answered.
#[test]
fn a_change_to_one_occurrence_of_a_series_changed_there_since_leaves_the_server_s() {
    for kind in [EventChangeKind::Update, EventChangeKind::Delete, EventChangeKind::Respond] {
        let server = Script::new(&[
            master("sk-2"),
            view(&occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z")),
            whole(&[Some(occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z"))]),
            ok("UpdateItem", r#"<t:CalendarItem><t:ItemId Id="o-14" ChangeKey="k-15"/></t:CalendarItem>"#),
            deleted(),
            ok("CreateItem", ""),
        ]);
        let op = EventOp {
            kind,
            series: "s-1".into(),
            change_key: "sk-1".into(),
            occurrence: at_14(),
            response: if kind == EventChangeKind::Respond { Response::Accepted } else { Response::None },
            fields: EventFields { location: Some("Room 2".into()), ..Default::default() },
            ..Default::default()
        };
        let outcome = push(&server, op);
        assert_eq!((outcome.result, outcome.error.as_str()), (EventResult::Refused, "it was changed on the server meanwhile"), "{kind:?}");
        let asked = server.asked();
        assert!(
            asked.iter().all(|sent| !sent.contains("<m:UpdateItem") && !sent.contains("<m:DeleteItem") && !sent.contains("<m:CreateItem")),
            "{asked:?}"
        );
        // Nor without a version of the series to name.
        let server = Script::new(&[master("sk-1")]);
        let op = EventOp { kind, series: "s-1".into(), occurrence: at_14(), response: Response::Accepted, ..Default::default() };
        assert_eq!(push(&server, op).result, EventResult::Refused, "{kind:?}");
    }
}

/// Two occurrences of one series changed here go up in one run: the second is not refused for
/// the change the first made to the series there.
#[test]
fn two_occurrences_of_one_series_go_up_in_one_run() {
    let server = Script::new(&[
        master("sk-1"),
        view(&occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z")),
        whole(&[Some(occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z"))]),
        deleted(),
        // (The series' version once this run's own change was made, then as the next change finds it.)
        master("sk-2"),
        master("sk-2"),
        view(&occurrence("o-15", "k-15", "uid-1", "2026-10-15T09:00:00Z")),
        whole(&[Some(occurrence("o-15", "k-15", "uid-1", "2026-10-15T09:00:00Z"))]),
        deleted(),
        master("sk-3"),
    ]);
    let one =
        |at: i64| EventOp { kind: EventChangeKind::Delete, series: "s-1".into(), change_key: "sk-1".into(), occurrence: at, ..Default::default() };
    let outcomes = push_all(&server, vec![one(at_14()), one(at_14().saturating_add(86_400))]);
    assert_eq!(outcomes.iter().map(|o| o.result).collect::<Vec<_>>(), [EventResult::Done, EventResult::Done], "{outcomes:?}");
    // And each says the series' version it left, for what else waits for that series.
    assert_eq!(outcomes.iter().map(|o| o.series_key.as_str()).collect::<Vec<_>>(), ["sk-2", "sk-3"]);

    // Somebody else changed the series after this run's own change: the second is refused.
    let server = Script::new(&[
        master("sk-1"),
        view(&occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z")),
        whole(&[Some(occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z"))]),
        deleted(),
        master("sk-2"),
        master("sk-3"),
    ]);
    let outcomes = push_all(&server, vec![one(at_14()), one(at_14().saturating_add(86_400))]);
    assert_eq!(outcomes.iter().map(|o| o.result).collect::<Vec<_>>(), [EventResult::Done, EventResult::Refused], "{outcomes:?}");
}

/// A change or a deletion that writes to the people invited is sent once: should its answer be
/// lost, it is not sent again by itself (the people would have it twice).
#[test]
fn a_change_that_writes_to_people_is_never_sent_twice() {
    let server = Script::new(&[ok("UpdateItem", r#"<t:CalendarItem><t:ItemId Id="e-1" ChangeKey="ck-2"/></t:CalendarItem>"#)]);
    let op = EventOp { send: true, ..update(EventFields { title: Some("Board".into()), ..Default::default() }) };
    assert_eq!(push(&server, op).result, EventResult::Done);
    assert_eq!(*server.repeatable.lock().unwrap(), [false]);
    let server = Script::new(&[deleted()]);
    let op =
        EventOp { kind: EventChangeKind::Delete, remote: "e-1".into(), change_key: "ck-1".into(), cancel: true, send: true, ..Default::default() };
    assert_eq!(push(&server, op).result, EventResult::Done);
    assert_eq!(*server.repeatable.lock().unwrap(), [false]);
}

fn lunch(token: &str) -> EventOp {
    EventOp {
        kind: EventChangeKind::Create,
        token: token.into(),
        fields: EventFields { title: Some("Lunch".into()), ..Default::default() },
        ..Default::default()
    }
}

/// A new event whose making may have reached the server (an answer lost) is looked for by its
/// mark first, in the whole calendar: found, it is not made again.
#[test]
fn a_new_event_already_on_the_server_is_not_made_twice() {
    let found = r#"<t:CalendarItem><t:ItemId Id="e-9" ChangeKey="ck-9"/></t:CalendarItem>"#;
    let server = Script::new(&[view(found)]);
    let outcome = push(&server, lunch("mc-token-1"));
    assert_eq!((outcome.result, outcome.remote.as_str(), outcome.change_key.as_str()), (EventResult::Done, "e-9", "ck-9"));
    let asked = server.asked();
    let [looked] = asked.as_slice() else { panic!("{asked:?}") };
    assert!(looked.contains("<m:Restriction>") && looked.contains("mc-token-1") && !looked.contains("CalendarView"), "{looked}");

    // Not there: made.
    let server =
        Script::new(&[view(""), ok("CreateItem", r#"<t:CalendarItem><t:ItemId Id="e-9" ChangeKey="ck-9"/></t:CalendarItem>"#), ok("UpdateItem", "")]);
    assert_eq!(push(&server, lunch("mc-token-1")).result, EventResult::Done);
    assert!(server.asked().get(1).is_some_and(|sent| sent.contains("<m:CreateItem")));

    // Tried before, and the server can't be asked for it by its mark: not made again blind, and
    // tried again later; after a few tries the owner is told.
    let server = Script::new(&[refused("FindItem", "ErrorInvalidRestriction")]);
    let outcome = push(&server, EventOp { tries: 1, ..lunch("mc-token-1") });
    assert_eq!(outcome.result, EventResult::Failed);
    assert!(server.asked().iter().all(|sent| !sent.contains("<m:CreateItem")));
    let server = Script::new(&[refused("FindItem", "ErrorInvalidRestriction")]);
    let outcome = push(&server, EventOp { tries: 5, ..lunch("mc-token-1") });
    assert_eq!((outcome.result, outcome.error.as_str()), (EventResult::Refused, "the server can't say whether it has this event already"));
    assert!(server.asked().iter().all(|sent| !sent.contains("<m:CreateItem")));
    // So too when its answer can't be read at all.
    let server = Script::new(&["<not xml".to_owned()]);
    let outcome = push(&server, EventOp { tries: 5, ..lunch("mc-token-1") });
    assert_eq!((outcome.result, outcome.error.as_str()), (EventResult::Refused, "the server can't say whether it has this event already"));
    assert!(server.asked().iter().all(|sent| !sent.contains("<m:CreateItem")));
}

fn single_with(id: &str, extra: &str) -> String {
    format!(
        r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="ck-1"/><t:Subject>{id}</t:Subject>{extra}<t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
    )
}

/// Notes longer than a line of XML text are read whole, up to what the mailbox keeps.
#[test]
fn long_notes_are_read_whole() {
    let notes = "Agenda. ".repeat(2_500);
    let item = single_with("a-1", &format!(r#"<t:Body BodyType="Text">{notes}</t:Body>"#));
    let reply = crate::reply::Reply::parse(whole(&[Some(item)]).as_bytes()).unwrap();
    let got = crate::directory::GetCalendarItems::new(&["a-1".to_owned()]).answer(&reply).unwrap();
    let Some(Some(event)) = got.first().map(|g| g.clone().event()) else { panic!("{got:?}") };
    assert_eq!(event.description, notes);
}

/// The notes or the people of an event that the mailbox couldn't keep whole (notes longer than
/// it keeps, somebody with no address it can write, more people than it keeps) are never
/// written back: what is here is less than the server has.
#[test]
fn notes_or_people_not_kept_whole_are_never_written_back() {
    let long = single_with("e-1", &format!(r#"<t:Body BodyType="Text">{}</t:Body>"#, "x".repeat(120_000)));
    let directory_person = single_with(
        "e-1",
        r#"<t:RequiredAttendees><t:Attendee><t:Mailbox><t:Name>Bo</t:Name><t:EmailAddress>/o=Example/ou=Admin/cn=Recipients/cn=bo</t:EmailAddress><t:RoutingType>EX</t:RoutingType></t:Mailbox></t:Attendee></t:RequiredAttendees>"#,
    );
    let many: String = (0..501).map(|n| format!(r#"<t:Attendee><t:Mailbox><t:EmailAddress>p{n}@example.org</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType></t:Mailbox></t:Attendee>"#)).collect();
    let crowd = single_with("e-1", &format!("<t:OptionalAttendees>{many}</t:OptionalAttendees>"));
    let people =
        vec![mailcraft_model::Attendee { address: mailcraft_model::Address::new("Cy", "cy@example.org"), optional: false, response: Response::None }];
    for (server_has, fields) in [
        (long, EventFields { description: Some("Shorter".into()), ..Default::default() }),
        (directory_person, EventFields { attendees: Some(people.clone()), ..Default::default() }),
        (crowd, EventFields { attendees: Some(people.clone()), ..Default::default() }),
    ] {
        let server = Script::new(&[whole(&[Some(server_has)]), ok("UpdateItem", "")]);
        let outcome = push(&server, update(fields));
        assert_eq!(outcome.result, EventResult::Refused, "{outcome:?}");
        assert!(server.asked().iter().all(|sent| !sent.contains("<m:UpdateItem")));
    }
    // What can be kept whole goes.
    let server = Script::new(&[
        whole(&[Some(single_with("e-1", r#"<t:Body BodyType="Text">Short</t:Body>"#))]),
        ok("UpdateItem", r#"<t:CalendarItem><t:ItemId Id="e-1" ChangeKey="ck-2"/></t:CalendarItem>"#),
    ]);
    assert_eq!(push(&server, update(EventFields { description: Some("Shorter".into()), ..Default::default() })).result, EventResult::Done);
}

/// A series the mailbox has that the server no longer has goes: asked for by name, and gone only
/// when the server says there is no such item, never for any other answer.
#[test]
fn a_series_deleted_on_the_server_goes_here() {
    let refused_one = response(
        "GetItem",
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage><m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#,
    );
    let server = Script::new(&[view(""), refused_one, view("")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let known = ["s-gone".to_owned(), "s-unsure".to_owned()];
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &known,
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert_eq!(read.gone, ["s-gone"]);
}

fn calendar_folder() -> crate::folder::FolderInfo {
    crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("f-1").unwrap(),
        change_key: None,
        display_name: "Calendar".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Appointment".into(),
        rights: mailcraft_model::Rights::Edit,
    }
}

/// A run over `server`, for reading one calendar.
fn test_run<'a>(client: &'a crate::Client, server: &'a Script) -> crate::run::Run<'a, Script> {
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    crate::run::Run {
        client,
        exchange: server,
        cancel: &CANCEL,
        wait: Box::leak(Box::new(|_| true)),
        shape: crate::items::Shape::Full,
        flag_lacking: false,
        preview_lacking: false,
        read_unsaid: false,
        own: Default::default(),
        reread_folders: false,
        needs_change_key: false,
        recipients_unsaid: false,
        one_at_a_time: crate::run::ONE_AT_A_TIME,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        route_retry_spent: 0,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    }
}

/// An occurrence that couldn't be looked for in full (its item unreadable, or the view cut
/// short) is not taken for gone: the change waits and is tried again (CodeRabbit on #962).
#[test]
fn an_occurrence_not_looked_for_in_full_is_not_gone() {
    let listed = occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z");
    let unread = whole(&[None]);
    let cut = response(
        "FindItem",
        r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="false"><t:Items/></m:RootFolder></m:FindItemResponseMessage>"#,
    );
    for answers in [vec![master("sk-1"), view(&listed), unread], vec![master("sk-1"), cut]] {
        let server = Script::new(&answers);
        let op =
            EventOp { kind: EventChangeKind::Delete, series: "s-1".into(), change_key: "sk-1".into(), occurrence: at_14(), ..Default::default() };
        assert_eq!(push(&server, op).result, EventResult::Failed);
    }
}

/// A listed item that can't be read leaves the read not whole, so nothing is taken for gone for
/// not being in it (CodeRabbit on #962).
#[test]
fn a_listed_item_that_cant_be_read_leaves_the_read_not_whole() {
    let odd = r#"<t:CalendarItem><t:ItemId Id="a-1" ChangeKey="k"/><t:Start>not a time</t:Start></t:CalendarItem>"#;
    let server = Script::new(&[view(""), view(odd)]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &[],
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert!(!read.complete);
}

/// A timed series' first day is the day its rule starts on, in its own zone, not the day of its
/// start in UTC (CodeRabbit on #962): a Monday evening series in New York is on Mondays.
#[test]
fn a_timed_series_starts_on_its_own_day_not_utc_s() {
    let item = r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="k"/><t:Start>2027-01-12T01:00:00Z</t:Start><t:End>2027-01-12T02:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType><t:Recurrence><t:WeeklyRecurrence><t:Interval>1</t:Interval><t:DaysOfWeek>Monday</t:DaysOfWeek></t:WeeklyRecurrence><t:NoEndRecurrence><t:StartDate>2027-01-11-05:00</t:StartDate></t:NoEndRecurrence></t:Recurrence><t:StartTimeZone Id="Eastern Standard Time"/></t:CalendarItem>"#;
    let reply = crate::reply::Reply::parse(whole(&[Some(item.to_owned())]).as_bytes()).unwrap();
    let got = crate::directory::GetCalendarItems::new(&["s-1".to_owned()]).answer(&reply).unwrap();
    let event = got.into_iter().next().and_then(crate::directory::Got::event).unwrap();
    assert_eq!(event.series_day, Date::new(2027, 1, 11));
}

/// A folder a listing gives that can't be read is counted, so that a list missing it is not
/// taken for the whole list of calendars (CodeRabbit on #962).
#[test]
fn a_folder_that_cant_be_read_is_counted() {
    let reply = response(
        "FindFolder",
        r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="true"><t:Folders><t:CalendarFolder><t:DisplayName>No id</t:DisplayName><t:FolderClass>IPF.Appointment</t:FolderClass></t:CalendarFolder></t:Folders></m:RootFolder></m:FindFolderResponseMessage>"#,
    );
    let reply = crate::reply::Reply::parse(reply.as_bytes()).unwrap();
    let find = crate::folder::FindFolder::new(crate::folder::DistinguishedFolder::MessageRoot, true, 0, 10);
    let page = find.answer(&reply).unwrap();
    assert_eq!((page.folders.len(), page.listed), (0, 1));
}

/// A batch the server's answer to can't be used (too big, too many parts) is read again an item
/// at a time: only the item that can't be read fails (#962 review).
#[test]
fn a_batch_that_cant_be_read_is_read_an_item_at_a_time() {
    let listed = format!("{}{}", single_with("a-1", ""), single_with("a-2", ""));
    let server = Script::new(&[view(""), view(&listed), "<not xml".to_owned(), whole(&[Some(single_with("a-1", ""))]), "<not xml".to_owned()]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &[],
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert_eq!(read.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a-1"]);
    assert!(!read.complete);
}

/// A read that lists without properties (another mailbox's calendar) reads each item whole once,
/// not again for the stretch when its version is the same (#962 review).
#[test]
fn an_item_read_whole_for_the_series_is_not_read_again_for_the_stretch() {
    let bare = r#"<t:CalendarItem><t:ItemId Id="a-1" ChangeKey="ck-1"/></t:CalendarItem>"#;
    let server = Script::new(&[view(bare), whole(&[Some(single_with("a-1", ""))]), view(bare)]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        true,
        &[],
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert_eq!(read.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a-1"]);
    assert!(read.complete);
    assert_eq!(server.asked().iter().filter(|sent| sent.contains("<m:GetItem")).count(), 1);
}

/// A server that won't take the request at all isn't asked an item at a time for every batch:
/// once every item of one batch failed so, the rest of the run reads in batches only (#962
/// review). The read is not whole, so nothing is taken for gone.
#[test]
fn a_server_that_reads_no_item_alone_is_not_asked_item_by_item_again() {
    let listed: String = (0..50).map(|n| single_with(&format!("a-{n}"), "")).collect();
    let mut answers = vec![view(""), view(&listed)];
    answers.extend(std::iter::repeat_n("<not xml".to_owned(), 1 + 25 + 1));
    let server = Script::new(&answers);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &[],
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert!(read.events.is_empty() && !read.complete && read.gone.is_empty());
    assert_eq!(server.asked().iter().filter(|sent| sent.contains("<m:GetItem")).count(), 27);
}

/// A batch read again an item at a time that read every item is whole (#962 review).
#[test]
fn a_batch_read_whole_an_item_at_a_time_is_whole() {
    let listed = format!("{}{}", single_with("a-1", ""), single_with("a-2", ""));
    let server = Script::new(&[
        view(""),
        view(&listed),
        "<not xml".to_owned(),
        whole(&[Some(single_with("a-1", ""))]),
        whole(&[Some(single_with("a-2", ""))]),
    ]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &[],
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert_eq!(read.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a-1", "a-2"]);
    assert!(read.complete);
}

/// The series id each occurrence is given is spent from the run's budget too: a run never holds
/// more than its budget, however long the series id a server gives (CodeRabbit on #2450).
#[test]
fn the_series_id_an_occurrence_is_given_spends_the_budget() {
    let id = format!("s-{}", "x".repeat(400));
    let rule = r#"<t:Recurrence><t:DailyRecurrence><t:Interval>1</t:Interval></t:DailyRecurrence><t:NoEndRecurrence><t:StartDate>2026-10-14Z</t:StartDate></t:NoEndRecurrence></t:Recurrence>"#;
    let series = format!(
        r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:UID>uid-1</t:UID><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType>{rule}</t:CalendarItem>"#
    );
    let day = occurrence("o-1", "k-1", "uid-1", "2026-10-14T09:00:00Z");
    let read_as = |item: &str, id: &str| {
        let reply = crate::reply::Reply::parse(whole(&[Some(item.to_owned())]).as_bytes()).unwrap();
        let got = crate::directory::GetCalendarItems::new(&[id.to_owned()]).answer(&reply).unwrap();
        got.into_iter().next().and_then(crate::directory::Got::event).unwrap()
    };
    // Room for the series and its day as the server gives them, and not a byte more.
    let budget = crate::directory_run::event_bytes(&read_as(&series, &id)) + crate::directory_run::event_bytes(&read_as(&day, "o-1"));
    let server = Script::new(&[view(&series), whole(&[Some(series.clone())]), view(&day), whole(&[Some(day.clone())])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let mut room = crate::directory_run::EventsRoom { events: 10, bytes: budget, ..crate::directory_run::EventsRoom::new() };
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &[],
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut room,
    )) else {
        panic!("not read")
    };
    let held: usize = read.events.iter().map(crate::directory_run::event_bytes).sum();
    assert!(held <= budget, "{held} held in {budget}: {:?}", read.events.iter().map(|e| (&e.id, &e.series)).collect::<Vec<_>>());
    assert!(!read.complete, "what the budget left out is not whole");
}

/// A rule the schema can't say as it is (#2415): the change is refused with the reason, and
/// nothing is sent, so the series on the server and the people invited are left as they are.
#[test]
fn a_series_rule_the_server_cant_keep_is_refused_before_anything_is_sent() {
    let first = Date { year: 2026, month: 10, day: 30 };
    let fifth = Recurrence { freq: Freq::Monthly, interval: 1, by_day: vec![mailcraft_time::Weekday::Fri], nth: Some(5), ..Recurrence::default() };
    let repeat = Some(EventRepeat { rule: Some(fifth), first });
    let server = Script::new(&[]);
    let outcome = push(&server, update(EventFields { repeat: repeat.clone(), ..Default::default() }));
    assert_eq!((outcome.result, outcome.error.as_str()), (EventResult::Refused, "it repeats in a way the server has no way of keeping"));
    let server = Script::new(&[]);
    let create = EventOp {
        kind: EventChangeKind::Create,
        remote: String::new(),
        change_key: String::new(),
        token: "tok-1".into(),
        ..update(EventFields { title: Some("Board".into()), repeat, ..Default::default() })
    };
    let outcome = push(&server, create);
    assert_eq!((outcome.result, outcome.error.as_str()), (EventResult::Refused, "it repeats in a way the server has no way of keeping"));
    for sent in server.asked() {
        assert!(!sent.contains("UpdateItem") && !sent.contains("CreateItem") && !sent.contains("FindItem"), "{sent}");
    }
}
/// A server that answers a list in another mailbox that asks for added properties with an empty
/// page, as Grommunio does; anything else as `script` says.
struct EmptyWhenAsked(Script);

impl crate::http::HttpExchange for EmptyWhenAsked {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        if body.contains("<m:FindItem") && body.contains("<t:AdditionalProperties>") {
            self.0.asked.lock().unwrap().push(body.into_owned());
            return Ok(crate::http::HttpResponse::new(200, view("").into_bytes()));
        }
        self.0.exchange(request).await
    }
}

/// Send `op` up through `server`, for the calendar of the shared mailbox `team@example.org`.
fn push_shared(server: &EmptyWhenAsked, op: EventOp) -> EventOutcome {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        mailbox: "team@example.org".into(),
        changes: Some(EventsUpload { ops: vec![op], ..Default::default() }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, server, &request, &cancel, &mut |_| true)).unwrap();
    result.uploaded.unwrap().outcomes.into_iter().next().unwrap()
}

/// In a shared mailbox's calendar (#2416), one day of a series is looked for plain, as the
/// calendar is read: a server that answers a richer view there with an empty page doesn't have
/// the change taken for "no such day" and lost.
#[test]
fn one_day_of_a_series_in_a_shared_mailbox_is_looked_for_plain() {
    let at = mailcraft_time::iso_to_timestamp("2026-10-14T09:00:00Z", 0).unwrap();
    let listed = r#"<t:CalendarItem><t:ItemId Id="o-14" ChangeKey="k-14"/></t:CalendarItem>"#;
    let read = whole(&[Some(occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z"))]);
    let server = EmptyWhenAsked(Script::new(&[master("sk-1"), view(listed), read, deleted()]));
    let op = EventOp { kind: EventChangeKind::Delete, series: "s-1".into(), change_key: "sk-1".into(), occurrence: at, ..Default::default() };
    assert_eq!(push_shared(&server, op).result, EventResult::Done);
    let asked = server.0.asked();
    assert!(asked.iter().any(|sent| sent.contains(r#"<m:DeleteItem"#) && sent.contains(r#"Id="o-14""#)), "{asked:?}");
    assert!(asked.iter().filter(|sent| sent.contains("<m:FindItem")).all(|sent| !sent.contains("AdditionalProperties")), "{asked:?}");
}

/// A new event tried before in a shared mailbox's calendar is looked for by its mark plain: found,
/// it is not made a second time.
#[test]
fn a_new_event_in_a_shared_mailbox_is_found_by_its_mark_and_not_made_twice() {
    let found = r#"<t:CalendarItem><t:ItemId Id="e-9" ChangeKey="ck-9"/></t:CalendarItem>"#;
    let server = EmptyWhenAsked(Script::new(&[view(found)]));
    let outcome = push_shared(&server, EventOp { tries: 1, ..lunch("mc-token-1") });
    assert_eq!((outcome.result, outcome.remote.as_str()), (EventResult::Done, "e-9"));
    assert!(server.0.asked().iter().all(|sent| !sent.contains("<m:CreateItem")));
}

/// A series whose rule on the server can't be kept here comes down with no rule (CodeRabbit on
/// #2471): the merge then drops the rule kept here, and its occurrences are events of their own.
/// Left out, a series known here would keep its old rule, and its old days with it.
#[test]
fn a_series_whose_rule_cant_be_kept_comes_down_with_no_rule() {
    let master = r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="sk-2"/><t:Subject>Stand-up</t:Subject><t:Start>2026-10-05T09:00:00Z</t:Start><t:End>2026-10-05T09:30:00Z</t:End><t:UID>uid-1</t:UID><t:CalendarItemType>RecurringMaster</t:CalendarItemType><t:Recurrence><t:RelativeMonthlyRecurrence><t:Interval>1</t:Interval><t:DaysOfWeek>Weekday</t:DaysOfWeek><t:DayOfWeekIndex>Last</t:DayOfWeekIndex></t:RelativeMonthlyRecurrence><t:NoEndRecurrence><t:StartDate>2026-10-05</t:StartDate></t:NoEndRecurrence></t:Recurrence></t:CalendarItem>"#;
    let listed = r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="sk-2"/><t:Start>2026-10-05T09:00:00Z</t:Start><t:End>2026-10-05T09:30:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    let days = [occurrence("o-30", "k-30", "uid-1", "2026-10-30T09:00:00Z")];
    let server = Script::new(&[view(listed), whole(&[Some(master.to_owned())]), view(&days.concat()), whole(&[Some(days[0].clone())])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &[],
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    let series = read.events.iter().find(|e| e.id == "s-1").expect("the series comes down");
    assert_eq!((series.kind, series.recurrence.is_none()), (mailcraft_model::remote::RemoteEventKind::SeriesMaster, true));
    let day = read.events.iter().find(|e| e.id == "o-30").expect("its occurrence comes down");
    assert_eq!(day.series, "s-1");
    assert!(read.complete);
}

/// A plain list's own reads can spend the room before the stretch is listed: the events of the
/// stretch read by then are kept.
#[test]
fn events_of_the_stretch_read_before_the_room_ran_out_are_kept() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let server = Script::new(&[view(&format!("{}{}", named("a"), named("b"))), whole(&[Some(single("a")), Some(single("b"))])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let mut room = crate::directory_run::EventsRoom { events: 1, ..crate::directory_run::EventsRoom::new() };
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        true,
        &[],
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut room,
    )) else {
        panic!("not read")
    };
    assert_eq!(read.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a"]);
    assert!(!read.complete);
}

/// An own calendar the public calendars' share cut short is read again with what they left.
#[test]
fn a_cut_own_calendar_is_read_again_with_what_the_public_ones_left() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let both = format!("{}{}", single("a"), single("b"));
    let server = Script::new(&[view(""), view(&both), whole(&[Some(single("a")), Some(single("b"))])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    // One event kept by the cut read, and room for one more: only with the first one's place
    // given back do both fit.
    let had = mailcraft_model::remote::EventsDownload { events: vec![mailcraft_model::remote::RemoteEvent::default()], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom { events: 1, ..crate::directory_run::EventsRoom::new() };
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(out.events[0].events.len(), 2);
    assert!(out.events[0].complete);
}

/// The room the public calendars filled is no reason to skip an own calendar's retry: the read
/// first credits the partial download it would replace, and a smaller copy on the server fits in
/// the old charge's place. A calendar with nothing to credit still goes unread in a full room -
/// the retry's own check says so, which is why the directory run needn't (#1365 review).
#[test]
fn a_retry_in_a_room_the_public_ones_filled_credits_its_old_charge() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = r#"<t:CalendarItem><t:ItemId Id="a" ChangeKey="k"/></t:CalendarItem>"#;
    let server = Script::new(&[view(""), view(named), whole(&[Some(single("a"))])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    // The cut download holds one place; the room is spent to the last one. The credit for it
    // opens the way for the read - which takes that place right back, so the calendar with
    // nothing to credit is still kept out.
    let had = mailcraft_model::remote::EventsDownload { events: vec![mailcraft_model::remote::RemoteEvent::default()], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(0, 1 << 20);
    assert!(room.spent(), "the public phase took the run's last place");
    let cut = [
        crate::directory_run::CutCalendar {
            folder: calendar_folder(),
            calendar: String::new(),
            group: String::new(),
            from: 0,
            to: 2_000_000_000,
            plain: false,
        },
        // The own calendar with no download here: nothing to credit, so the full room keeps its retry unasked.
        crate::directory_run::CutCalendar {
            folder: calendar_folder(),
            calendar: "c-none".to_owned(),
            group: String::new(),
            from: 0,
            to: 2_000_000_000,
            plain: false,
        },
    ];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(
        server.asked().iter().filter(|sent| sent.contains("<m:FindItem")).count(),
        2,
        "the retry with a credit to make is asked for; the one without isn't"
    );
    assert_eq!(out.events.len(), 1);
    assert_eq!(out.events[0].events.len(), 1, "the smaller copy stands in the old charge's place");
    assert!(out.events[0].complete);
}

/// A retry can bring more events than the cut read kept and still have lost one of them: its
/// answer says nothing about where that one went, so the events fetched stand until a complete
/// read speaks - the first sync would otherwise lose an event the same run had fetched (#1365
/// review).
#[test]
fn an_incomplete_retry_that_dropped_a_held_event_keeps_the_old_download() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let three = format!("{}{}{}", named("a"), named("b"), named("c"));
    // The retry's view names all three; the answer gives b and c - a comes back as gone, so the
    // read is incomplete even though two events stand where the cut read had one.
    let server = Script::new(&[view(""), view(&three), whole(&[None, Some(single("b")), Some(single("c"))])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(2, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert!(server.asked().iter().any(|sent| sent.contains("<m:FindItem")), "the retry was made");
    assert_eq!(out.events.len(), 1);
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the event the retry lost stands until a complete read speaks"
    );
    assert!(!out.events[0].complete);
}

/// A retry that answers the by-name ask for a held series with "no such item" has accounted
/// for it - an explicit deletion is evidence, not an unexplained omission. The retry's fresh
/// events and its deletion stand (#1365 review).
#[test]
fn an_incomplete_retry_that_says_a_held_series_gone_replaces_the_cut_read() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    // (The listing is empty - a is gone from it and asked about by name, which answers
    // ItemNotFound; the view brings b and c, which are read whole.)
    let server =
        Script::new(&[view(""), whole(&[None]), view(&format!("{}{}", named("b"), named("c"))), whole(&[Some(single("b")), Some(single("c"))])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["a".to_owned()] }],
        ..Default::default()
    };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["b", "c"],
        "the retry stands: the held series it named gone is accounted for"
    );
    assert_eq!(out.events[0].gone, ["a"], "the deletion travels with the retry");
    // (#1270 head: a by-name lookup that confirmed a series gone is accounted for - the listing
    // stayed whole and the view was read whole, so the retry says the stretch whole as well.)
    assert!(out.events[0].complete, "a read that accounted for every series it asked about stands whole");
}

/// A capacity-cut retry that brings nothing but a confirmed deletion replaces the cut read:
/// the count didn't grow, yet the answer accounts for the held series by saying it gone, and
/// the merge is there to act on such a deletion (#1365 review).
#[test]
fn a_retry_that_bring_nothing_but_a_confirmed_deletion_replaces_the_cut_read() {
    // (The stretch's view doesn't reach its end and its window is too small to split: the read
    // can't say the stretch whole. The one expected series isn't in the listing and is asked
    // about by name - the answer says "no such item".)
    let view_not_last = response(
        "FindItem",
        r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="false"><t:Items/></m:RootFolder></m:FindItemResponseMessage>"#,
    );
    let server = Script::new(&[view(""), whole(&[None]), view_not_last]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 1,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["a".to_owned()] }],
        ..Default::default()
    };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 1,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert!(out.events[0].events.is_empty(), "the retry's answer stands, empty as it is: {:?}", out.events[0].events);
    assert_eq!(out.events[0].gone, ["a"], "the confirmed deletion reaches the merge");
    assert!(!out.events[0].complete, "the cut listing keeps the read from saying the stretch whole");
}

/// A by-name lookup that answered "no such item" stands as that id's answer even where the
/// view still names the id: the whole read is the later word on the item, and a listing that
/// shifted says the read isn't whole without withdrawing the deletion it confirmed (#1270
/// review; supersedes the #1365 rule that let such a deletion wait).
#[test]
fn a_view_that_still_lists_a_gone_series_does_not_withdraw_the_deletion() {
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let server = Script::new(&[view(""), whole(&[None]), view(&named("a")), whole(&[None])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["a".to_owned()] }],
        ..Default::default()
    };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(out.events[0].gone, ["a"], "the whole read twice disowned the id: the deletion travels whatever the view listed");
    assert!(out.events[0].events.is_empty(), "the retry speaks for the stretch: {:?}", out.events[0].events);
    assert!(!out.events[0].complete, "the view still named the id the read couldn't bring: the stretch isn't whole");
}

/// A by-name lookup answered "no such item", the view still lists the id — and the read behind
/// that listing couldn't speak about the item: it failed. The disowning has no newer word
/// behind it and the listing says the server shows the id: the deletion waits for a read that
/// answers for it, and the cached copy stands. Only a second "no such item" from the view read
/// re-confirms it (the fixture above) (#1365 review).
#[test]
fn a_view_that_lists_a_gone_series_without_reading_it_defers_the_deletion() {
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let denied_item =
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#;
    let server = Script::new(&[view(""), whole(&[None]), view(&named("a")), response("GetItem", denied_item)]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["a".to_owned()] }],
        ..Default::default()
    };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert!(out.events[0].gone.is_empty(), "the disowning waits: the view listed the id and its read said nothing of it: {:?}", out.events[0].gone);
    assert_eq!(out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a"], "the held copy stands while the deletion waits");
    assert!(!out.events[0].complete);
}

/// The first pass ran out of its share before it ever emitted a download for the calendar, and
/// the retry heard "no such item" for a held series by name before the view was refused. The
/// confirmation is the server's word on that id and travels with the calendar's identity as an
/// incomplete read — it stands on its own, with no earlier download to update (#1365 review).
#[test]
fn a_refused_retry_carries_a_confirmation_even_with_no_earlier_download() {
    let denied_view = response(
        "FindItem",
        r#"<m:FindItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:FindItemResponseMessage>"#,
    );
    let server = Script::new(&[view(""), whole(&[None]), denied_view]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["a".to_owned()] }],
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1, "the confirmation goes out as a download of its own: {:?}", out.events);
    let carried = &out.events[0];
    assert_eq!(carried.gone, ["a"], "the engine gets the explicit deletion");
    assert!(carried.events.is_empty(), "the read brought nothing else");
    assert!(!carried.complete, "it vouches for the deletion only, not the stretch");
    assert_eq!(carried.account, 1);
    assert!(carried.calendar.is_empty() && carried.group.is_empty(), "the main calendar's identity travels with it");
}

/// The by-name probe heard "no such item", the view still names the id — and the read queue
/// had no slot left when the view reached it. The sighting counts even though the id never
/// reached the whole read: the server showed the appointment, so the older deletion waits for
/// a read that speaks for it (#1365 review).
#[test]
fn a_gone_series_the_view_names_beyond_the_read_limit_waits_too() {
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    // (A view of one more item than a download may queue, the gone series last: the limit is
    // reached before the view reaches "a", so it is sighted but never queued.)
    let mut listed_items = String::new();
    for i in 0..mailcraft_model::remote::MAX_EVENTS {
        listed_items.push_str(&named(&format!("x-{i}")));
    }
    listed_items.push_str(&named("a"));
    let mut script = vec![view(""), whole(&[None]), view(&listed_items)];
    let none25: Vec<Option<String>> = (0..crate::directory::GET_BATCH).map(|_| None).collect();
    for _ in 0..mailcraft_model::remote::MAX_EVENTS.div_ceil(crate::directory::GET_BATCH) {
        script.push(whole(&none25));
    }
    let server = Script::new(&script);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["a".to_owned()] }],
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = crate::directory_run::EventsRoom::for_tests(1 << 14, 1 << 24);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert!(out.events[0].gone.is_empty(), "the view named the id beyond the read limit: the deletion waits: {:?}", out.events[0].gone);
    assert!(!out.events[0].complete, "the stretch wasn't read to its end: the read limit stepped in");
}

/// A master the by-name probe held came back from the view as a master again: the listing
/// agrees the series stands and the copy the view brought is the newer version the server has -
/// it stands in the stepped-aside copy's place, and the day the view read beside it stands with
/// it (#1270 review).
#[test]
fn an_occurrence_stands_with_the_master_the_view_brought_back() {
    let master_at = |key: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="{key}"/><t:Start>2026-10-05T09:00:00Z</t:Start><t:End>2026-10-05T09:30:00Z</t:End><t:UID>uid-1</t:UID><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let day = occurrence("o-1", "k-o", "uid-1", "2026-10-14T09:00:00Z");
    let listed = format!("{}{}", day, {
        let named_master = r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="K3"/></t:CalendarItem>"#;
        named_master.to_owned()
    });
    let server = Script::new(&[view(""), whole(&[Some(master_at("K1"))]), view(&listed), whole(&[Some(day.clone()), Some(master_at("K3"))])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s-1".to_owned()] }],
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = crate::directory_run::EventsRoom::for_tests(8, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    let read = out.events.iter().find(|d| d.calendar.is_empty()).expect("the calendar is told");
    assert_eq!(
        read.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["o-1", "s-1"],
        "the day stands with the newer master the view brought back"
    );
    assert!(
        read.complete,
        "the listing, the series read and the view agree on the series: {:?}",
        read.events.iter().map(|e| (&e.id, e.change_key.as_str())).collect::<Vec<_>>()
    );
}

/// The first read confirmed a series gone; the retry couldn't determine that item's status.
/// Silence is not a retraction: the confirmed deletion stands while the retry's events
/// replace the cut read (#1365 review).
#[test]
fn a_confirmed_deletion_survives_a_retry_that_couldnt_determine_the_item() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let success = |item: String| {
        format!(
            r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{item}</m:Items></m:GetItemResponseMessage>"#
        )
    };
    // (The view names a, b and d; a and b come whole, d answers AccessDenied - its status
    // isn't determined, and the read stays incomplete.)
    let answer = format!(
        "{}{}{}",
        success(single("a")),
        success(single("b")),
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#
    );
    // (The batch with the refused item is read again one at a time: b comes whole, d refuses
    // again - its status is undetermined and the read stays incomplete.)
    let denied_item =
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#;
    let server = Script::new(&[
        view(""),
        view(&format!("{}{}{}", named("a"), named("b"), named("d"))),
        answer,
        whole(&[Some(single("a"))]),
        whole(&[Some(single("b"))]),
        denied_item.to_owned(),
    ]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    assert_eq!(out.events[0].gone, ["m"], "the confirmed deletion stands through a silent retry");
    assert!(!out.events[0].complete);
}

/// The first read confirmed a series gone; the retry's view names that very id, only its whole
/// read fails. The later sighting vetoes the carried deletion: the server has shown the item
/// again, so the earlier "gone" isn't the newest word — carrying it would delete a cached series
/// on an incomplete answer whose own listing says the server still has it (#1365 review).
#[test]
fn a_confirmed_deletion_does_not_outrun_a_later_sighting() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let success = |item: String| {
        format!(
            r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{item}</m:Items></m:GetItemResponseMessage>"#
        )
    };
    // (The view names a, b and m; a and b come whole, m answers AccessDenied — the server has
    // shown it again this read, even though the read couldn't bring it.)
    let answer = format!(
        "{}{}{}",
        success(single("a")),
        success(single("b")),
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#
    );
    let denied_item =
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#;
    let server = Script::new(&[
        view(""),
        view(&format!("{}{}{}", named("a"), named("b"), named("m"))),
        answer,
        whole(&[Some(single("a"))]),
        whole(&[Some(single("b"))]),
        denied_item.to_owned(),
    ]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    assert!(out.events[0].gone.is_empty(), "the retry saw m again: the deletion waits for a read that leaves it out of every listing and view");
    assert!(!out.events[0].complete);
}

/// A cached series that turned into a single outside the stretch can still be named by the plain
/// listing; the reader queues it from the listing, not by name, and `GetItem` answers with
/// something that isn't a series any more. The kind change is reported for every expected id —
/// left quiet, the merge keeps the old series forever, since it never removes a series for
/// standing outside the stretch (#1365 review).
#[test]
fn a_listed_expected_series_that_turned_single_is_reported_gone() {
    let listed = r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="k-1"/></t:CalendarItem>"#;
    let single = r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="k-2"/><t:UID>uid-1</t:UID><t:Start>2033-01-02T09:00:00Z</t:Start><t:End>2033-01-02T09:30:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let server = Script::new(&[view(listed), whole(&[Some(single.to_owned())]), view("")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 1_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s-1".to_owned()] }],
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 1_000_000_000,
        plain: true,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events[0].gone, ["s-1"], "the whole read has the item and it isn't a series any more");
    assert!(out.events[0].events.is_empty(), "the out-of-window single takes no place of the stretch");
    assert!(out.events[0].complete, "the read is settled: the item, the listing and an empty view agree");
}

/// The first read confirmed a series gone; the retry's plain listing names that very id, only
/// as a single outside the stretch — the series selector leaves it out of its queue. A sighting
/// is a sighting whatever the listing calls the item: the carried deletion waits for a read
/// that keeps the id out of every listing and view (#1365 review).
#[test]
fn a_listed_out_of_window_single_of_a_carried_deletion_vetoes_the_carry() {
    let late = r#"<t:CalendarItem><t:ItemId Id="m" ChangeKey="k"/><t:Start>2035-01-02T09:00:00Z</t:Start><t:End>2035-01-02T09:30:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing names m, far outside the stretch; the view says nothing.)
    let server = Script::new(&[view(late), view("")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: true,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert!(out.events[0].gone.is_empty(), "the listing named m again: the deletion waits: {:?}", out.events[0].gone);
}

/// The first read confirmed a series gone and kept one event; the retry's fetches answer for
/// nothing, so its answer can't replace the cut read — but its view named the gone id on the
/// way. A discarded retry still saw the server: its sighting withdraws the cut read's
/// deletion (the engine applies deletions even to an incomplete download), while the bodies
/// kept here stand (#1365 review).
#[test]
fn a_rejected_retry_withdraws_a_deletion_it_saw_without_confirming() {
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let denied =
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#;
    // (The listing brings nothing; the view names m, and m's whole read is refused.)
    let server = Script::new(&[view(""), view(&named("m")), denied.to_owned()]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the cut read's bodies stand: the retry spoke for nothing"
    );
    assert!(out.events[0].gone.is_empty(), "the retry saw m: the deletion waits for a read that speaks for the calendar");
    assert!(!out.events[0].complete);
}

/// The first read confirmed a series gone and kept one event; the retry asks that id by name and
/// the server answers with an in-window body that no longer fits the run's room. The answer is
/// the newest word about the id whatever became of its body: the carried deletion waits, while
/// the bodies kept here stand and the read says it isn't whole (#1365 review).
#[test]
fn a_whole_answer_that_doesnt_fit_still_sights_a_carried_deletion() {
    // (A plain-text body of its full 4096 characters: the subject would be cut to `MAX_LINE`
    // before the room costs it, and the answer would fit after all.)
    let big = format!(
        r#"<t:CalendarItem><t:ItemId Id="m" ChangeKey="k"/><t:UID>uid-m</t:UID><t:Body BodyType="Text">{}</t:Body><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T09:30:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#,
        "s".repeat(4096)
    );
    // (The listing names nothing; the by-name read answers for m with a body too big for the
    // room; the view says nothing.)
    let server = Script::new(&[view(""), whole(&[Some(big)]), view("")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["m".to_owned()] }],
        ..Default::default()
    };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(2, 1000);
    // (The cost of the answer alone outgrows the room's budget even with the held event's room
    // given back to the retry: the assertion below really is about an answer that can't fit.)
    let cost = crate::directory_run::event_bytes(&mailcraft_model::remote::RemoteEvent {
        id: "m".to_owned(),
        uid: "uid-m".to_owned(),
        description: "s".repeat(4096),
        ..Default::default()
    });
    let held_cost = crate::directory_run::event_bytes(&mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() });
    assert!(cost > 1000 + held_cost, "the answer costs {cost} bytes; the retry holds at most {}", 1000 + held_cost);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: true,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the body that didn't fit takes no place, and the cut read's bodies stand"
    );
    assert!(out.events[0].gone.is_empty(), "the server answered for m: the deletion waits, whatever became of the body");
    assert!(!out.events[0].complete);
}

/// The retry asks two series by name and one answer brings both: the first body no longer fits
/// the room, and the read stops taking — but the answer still names the second, and the server
/// has what it names. A stopped read sights every item its answer brought, kept or not; the
/// carried deletion of the second waits for a read that speaks for the calendar (#1365 review).
#[test]
fn a_stopped_whole_read_sights_the_items_after_the_one_that_didnt_fit() {
    let big = format!(
        r#"<t:CalendarItem><t:ItemId Id="b" ChangeKey="k"/><t:UID>uid-b</t:UID><t:Body BodyType="Text">{}</t:Body><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T09:30:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#,
        "s".repeat(4096)
    );
    let small = r#"<t:CalendarItem><t:ItemId Id="m" ChangeKey="k"/><t:UID>uid-m</t:UID><t:Start>2026-10-15T09:00:00Z</t:Start><t:End>2026-10-15T09:30:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    // (The listing names b; the whole read answers for b and m in one batch, b too big for the
    // room; the view says nothing.)
    let server = Script::new(&[view(&named("b")), whole(&[Some(big), Some(small.to_owned())]), view("")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["b".to_owned(), "m".to_owned()] }],
        ..Default::default()
    };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(2, 1000);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: true,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "nothing of the batch fits, and the cut read's bodies stand"
    );
    assert!(out.events[0].gone.is_empty(), "the batch answered for m too: the deletion waits, kept or not");
    assert!(!out.events[0].complete);
}

/// The retry's listing names a carried deletion, and its next request falls: the read brings
/// nothing, but it did see the server. The failed read's sightings still withdraw the carried
/// deletion — the engine applies a download's deletions whatever else the read brought — while
/// the bodies kept here stand and deletions the retry saw nothing about wait on (#1365 review).
#[test]
fn a_failed_retry_withdraws_a_deletion_its_listing_named_before_it_fell() {
    let late = r#"<t:CalendarItem><t:ItemId Id="m" ChangeKey="k"/><t:Start>2035-01-02T09:00:00Z</t:Start><t:End>2035-01-02T09:30:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing names m; the view request is refused: the read falls apart.)
    let server = Script::new(&[view(late), refused("FindItem", "ErrorServerBusy")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: true,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the failed read brings nothing: the cut read's bodies stand"
    );
    assert!(out.events[0].gone.is_empty(), "the listing named m before the read fell: the deletion waits");
}

/// The retry's listing named a carried deletion, its by-name read then answered "no such item"
/// for it, and the next request fell. The failed read saw m twice and the later sight is the
/// newest word: a by-name "no such item" the retry heard holds the deletion even though the
/// read fell afterwards and its sightings would otherwise withdraw it (#1365 review).
#[test]
fn a_confirmation_before_the_fall_holds_the_deletion() {
    let late = r#"<t:CalendarItem><t:ItemId Id="m" ChangeKey="k"/><t:Start>2035-01-02T09:00:00Z</t:Start><t:End>2035-01-02T09:30:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing names m; the by-name read says there is no such item; the view request falls.)
    let server = Script::new(&[view(late), whole(&[None]), refused("FindItem", "ErrorServerBusy")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["m".to_owned()] }],
        ..Default::default()
    };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: true,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the failed read brings nothing: the cut read's bodies stand"
    );
    assert_eq!(out.events[0].gone, ["m"], "the retry heard 'no such item' for m before it fell: the newest word on m holds the deletion");
}

/// The retry's by-name read answered "no such item" for a carried deletion; the view then
/// listed the id anyway, and the request after that page fell. The view sighting is later than
/// the confirmation - two readings of one read that conflict, and the later stands, exactly as
/// on the whole answer: the deletion waits (#1365 review).
#[test]
fn a_view_that_names_the_id_after_the_confirmation_withdraws_it() {
    let single = r#"<t:CalendarItem><t:ItemId Id="m" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T09:30:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    // (A view page that isn't the last one: the walk splits and asks again.)
    let page = response(
        "FindItem",
        &format!(
            r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="false"><t:Items>{single}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#
        ),
    );
    // (The listing names nothing; the by-name read says there is no such item; the view lists
    // m on a page that isn't last; the next window's request falls.)
    let server = Script::new(&[view(""), whole(&[None]), page]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["m".to_owned()] }],
        ..Default::default()
    };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: true,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert!(out.events[0].gone.is_empty(), "the view listed m after the by-name miss: the later word withdraws the deletion");
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the failed walk brings nothing: the cut read's bodies stand"
    );
}

/// The retry's probe already listed the carried deletion, so the view adds no first sighting
/// for it, and a doubled by-name ask confirmed "no such item" twice over. The view that names
/// the id clears every confirmation anyway, independent of the sighting dedup: the deletion is
/// withdrawn before the request after the page falls (#1365 review).
#[test]
fn a_view_naming_a_probe_sighted_id_clears_every_confirmation() {
    let single = r#"<t:CalendarItem><t:ItemId Id="m" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T09:30:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let page = response(
        "FindItem",
        &format!(
            r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="false"><t:Items>{single}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#
        ),
    );
    // (The probe lists m as a single item; the doubled by-name ask answers it gone twice over;
    // the view lists m on a page that isn't last; the next window's request falls.)
    let server = Script::new(&[view(single), whole(&[None, None]), page]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["m".to_owned(), "m".to_owned()] }],
        ..Default::default()
    };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: true,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert!(
        out.events[0].gone.is_empty(),
        "the view names m though the probe sighted it first and it was confirmed twice: every confirmation clears"
    );
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the failed walk brings nothing: the cut read's bodies stand"
    );
}

/// The retry's plain listing named a carried deletion and its whole read then answered "no such
/// item" for it - a listing that shifted, not a by-name lookup: the whole answer keeps such a
/// miss out of `gone`, and so must the failed read. The listing's sighting withdraws the
/// deletion; the miss confirms nothing that outlives the fall (#1365 review).
#[test]
fn a_probe_listed_miss_confirms_nothing_when_the_read_falls() {
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    // (The listing names m; the whole read answers it gone; the view request falls.)
    let server = Script::new(&[view(&named("m")), whole(&[None])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: true,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert!(
        out.events[0].gone.is_empty(),
        "a probe-listed miss is a shifted listing, not a by-name confirmation: the listing's sighting withdraws the deletion"
    );
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the failed read brings nothing: the cut read's bodies stand"
    );
}

/// The retry's listing names a carried deletion, then the server turns busy and stays busy: the
/// read stops and hands its results on as they are. Stopping is no reason to forget what the
/// read saw — the sighting withdraws the carried deletion before the stop goes up, and the held
/// bodies stand (#1365 review).
#[test]
fn a_stopped_retry_withdraws_a_deletion_its_listing_named_before_it_stopped() {
    let late = r#"<t:CalendarItem><t:ItemId Id="m" ChangeKey="k"/><t:Start>2035-01-02T09:00:00Z</t:Start><t:End>2035-01-02T09:30:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing names m; the view request is refused busy until the read stops.)
    let busy = || refused("FindItem", "ErrorServerBusy");
    let server = Script::new(&[view(late), busy(), busy(), busy(), busy()]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: true,
    }];
    let Some(Err(crate::run::Asked::Stop(_))) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else {
        panic!("not stopped")
    };
    assert_eq!(out.events.len(), 1);
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the stopped read brings nothing: the cut read's bodies stand"
    );
    assert!(out.events[0].gone.is_empty(), "the listing named m before the read stopped: the sighting stands through the stop");
}

/// The retry asks twenty-six series by name; the first batch of whole reads answers, the request
/// for the last one is refused busy until the read stops. Sightings fill as each batch answers,
/// so what the first batch sighted stands whatever came after: the id it answered for withdraws
/// its carried deletion even though the stop throws the batch's bodies away (#1365 review).
#[test]
fn a_stopped_later_batch_sights_the_items_an_earlier_batch_answered() {
    let small = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:UID>uid-{id}</t:UID><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T09:30:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let known: Vec<String> = std::iter::once("m".to_owned()).chain((1..=25).map(|n| format!("s-{n}"))).collect();
    // (Two whole-read batches: the first answers, the second is refused busy until the read
    // stops.)
    let answers: Vec<Option<String>> = known.iter().take(25).map(|id| Some(small(id))).collect();
    let busy = || refused("GetItem", "ErrorServerBusy");
    let server = Script::new(&[view(""), whole(&answers), busy(), busy(), busy(), busy()]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: known }],
        ..Default::default()
    };
    let held = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held], gone: vec!["m".to_owned()], complete: false, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(30, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: true,
    }];
    let Some(Err(crate::run::Asked::Stop(_))) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else {
        panic!("not stopped")
    };
    assert_eq!(out.events.len(), 1);
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the stopped read brings nothing: the cut read's bodies stand"
    );
    assert!(out.events[0].gone.is_empty(), "the first batch answered for m: the deletion waits through the stop that followed");
}

/// A listing that names one item twice - a page that shifted between reads - must not spend
/// the probe's places on the same appointment and leave the series behind it unasked
/// (#1365 review).
#[test]
fn a_duplicated_listing_id_leaves_its_place_to_the_series_behind_it() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    // (The plain listing names a twice and b once; room for two whole reads.)
    let server = Script::new(&[view(&format!("{}{}{}", named("a"), named("a"), named("b"))), whole(&[Some(single("a")), Some(single("b"))])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = crate::directory_run::EventsRoom::for_tests(2, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: true,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    let get = server.asked().into_iter().find(|sent| sent.contains("<m:GetItem")).expect("the probe asked");
    assert_eq!(get.matches(r#"Id="a""#).count(), 1, "the duplicated listing id asks once: {get}");
    assert!(get.contains(r#"Id="b""#), "the series behind it gets its place: {get}");
    assert_eq!(out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
}

/// A series that turned from recurring to single between the listing's read and the view
/// keeps its single copy and says the read isn't whole - and a day of that series read in
/// the same stretch waits for the next read with it, rather than standing alone here
/// (#1365 review).
#[test]
fn a_day_of_a_series_that_turned_single_waits_for_the_next_read() {
    let rule = r#"<t:Recurrence><t:WeeklyRecurrence><t:Interval>1</t:Interval><t:DaysOfWeek>Monday</t:DaysOfWeek></t:WeeklyRecurrence><t:NoEndRecurrence><t:StartDate>2026-10-05</t:StartDate></t:NoEndRecurrence></t:Recurrence>"#;
    let listed_master = r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="sk-1"/><t:Start>2026-10-05T09:00:00Z</t:Start><t:End>2026-10-05T09:30:00Z</t:End><t:UID>uid-1</t:UID><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    let master = r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="sk-1"/><t:UID>uid-1</t:UID><t:Start>2026-10-05T09:00:00Z</t:Start><t:End>2026-10-05T09:30:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType>"#.to_owned() + rule + "</t:CalendarItem>";
    let single = r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="k-2"/><t:UID>uid-1</t:UID><t:Start>2026-10-12T09:00:00Z</t:Start><t:End>2026-10-12T09:30:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let server = Script::new(&[
        view(listed_master),
        whole(&[Some(master.clone())]),
        view(&(single.to_owned() + &occurrence("o-2", "k-2", "uid-1", "2026-10-12T09:00:00Z"))),
        whole(&[Some(single.to_owned()), Some(occurrence("o-2", "k-2", "uid-1", "2026-10-12T09:00:00Z"))]),
    ]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = crate::directory_run::EventsRoom::for_tests(3, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    let download = &out.events[0];
    // The single copy stands; the day of the unsettled series waits for the next read.
    assert_eq!(download.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["s-1"]);
    let kept = &download.events[0];
    assert!(
        matches!(kept.kind, mailcraft_model::remote::RemoteEventKind::Single),
        "the copy under the series id is the single, not a stale master: {:?}",
        kept.kind
    );
    assert_eq!(kept.change_key, "k-2", "and it carries the single's version");
    assert!(!download.complete, "the flip is not settled yet");
}

/// A master the read already held comes back from the view as a master again: the listing
/// agrees the series stands and the copy read now is the newer version the server has — it
/// stands in the stepped-aside copy's place, and the read is settled on it (#1270 review).
#[test]
fn a_master_returning_as_a_newer_master_stands() {
    let rule = r#"<t:Recurrence><t:WeeklyRecurrence><t:Interval>1</t:Interval><t:DaysOfWeek>Monday</t:DaysOfWeek></t:WeeklyRecurrence><t:NoEndRecurrence><t:StartDate>2026-10-05</t:StartDate></t:NoEndRecurrence></t:Recurrence>"#;
    let listed_master = r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="sk-1"/><t:Start>2026-10-05T09:00:00Z</t:Start><t:End>2026-10-05T09:30:00Z</t:End><t:UID>uid-1</t:UID><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    let master = |key: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="{key}"/><t:UID>uid-1</t:UID><t:Start>2026-10-05T09:00:00Z</t:Start><t:End>2026-10-05T09:30:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType>{rule}</t:CalendarItem>"#
        )
    };
    let server = Script::new(&[view(listed_master), whole(&[Some(master("sk-1"))]), view(listed_master), whole(&[Some(master("k-3"))])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = crate::directory_run::EventsRoom::for_tests(3, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    let download = &out.events[0];
    // (The view's copy is the newer version of the series: it stands in the stepped copy's
    // place and the read settles on it - the listing agreed the series stands.)
    assert_eq!(download.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["s-1"], "{:?}", download.events);
    assert_eq!(download.events[0].change_key, "k-3", "the newer version stands, not the stepped copy");
    assert!(download.complete, "the listing, the series read and the view agree on the series");
    assert!(download.gone.is_empty());
}

/// A retry that can't replace the cut read — one held event it never answered stands in the way
/// — may still have confirmed another held series gone by name: that answer stands on its own,
/// it is the server saying the series is gone, whatever else the retry couldn't read. The series
/// leaves the held download and is marked gone; the unanswerd event and the rest of the cut read
/// stand until a whole retry speaks (#1270 review, #1365 review).
#[test]
fn a_retry_that_confirms_a_held_series_gone_reaches_the_old_download() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    // The listing doesn't bring the series s: asked by name, the server says it is gone. The
    // view read stops incomplete — z was listed and couldn't be read — so the retry can't
    // replace; s's answer is not held back with the rest.
    let server = Script::new(&[view(""), whole(&[None]), view(&format!("{}{}", named("a"), named("z"))), whole(&[Some(single("a")), None])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()] }],
        ..Default::default()
    };
    let held = |id: &str| mailcraft_model::remote::RemoteEvent { id: id.to_owned(), ..Default::default() };
    // (q is held too and the retry never answers it — present, gone, nothing: the retry can't
    // stand for the stretch, and the answer about s travels through the rejection path, the one
    // the round this fixture was written for believed it had reached (#1365 review).)
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s"), held("q")], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    // (The run's room holds no free place: the cut read's charges stand in it. What the retry
    // rejects is thrown away with its trial room — so the gone copy's place must come back to
    // this room itself, or its slot would go to waste (#1270 review).)
    let mut room = crate::directory_run::EventsRoom::for_tests(0, 1 << 20);
    assert!(room.spent(), "the shared room carries the cut read's charges");
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a", "q"],
        "the series the server disowned leaves; what the retry didn't answer and the rest of the cut read stand"
    );
    assert!(out.events[0].gone.iter().any(|said| said == "s"), "the confirmed gone reaches the download: {:?}", out.events[0].gone);
    assert!(!room.spent(), "the leaving copy's place comes back to the run's room, not just the trial one");
}

/// A rejection travels the by-name confirmations the same way without a held copy: the cut read
/// may have said nothing about an id and the retry's probe was the first to hear the server
/// disown it. The engine applies a download's deletions whatever else the read brought, so the
/// confirmation rides along; only a copy actually leaving refunds its place (#1365 review).
#[test]
fn a_rejected_retry_carries_a_confirmation_no_held_copy_names() {
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    // (The retry lists z but can't read it: it can't stand for the stretch and is rejected.)
    let server = Script::new(&[view(""), whole(&[None, None]), view(&named("z")), whole(&[None])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned(), "m".to_owned()] }],
        ..Default::default()
    };
    let held = |id: &str| mailcraft_model::remote::RemoteEvent { id: id.to_owned(), ..Default::default() };
    // (The cut read held a, s and q and said nothing of m. The retry disowns s and m by name;
    // its own view read stops incomplete, so it can't stand for the stretch, and is rejected.)
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s"), held("q")], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(0, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a", "q"], "what the retry didn't answer stands");
    let gone: Vec<&str> = out.events[0].gone.iter().map(String::as_str).collect();
    assert!(gone.contains(&"s"), "the held series the server disowned leaves: {gone:?}");
    assert!(gone.contains(&"m"), "the disowning of an id no held copy names travels too: {gone:?}");
    assert!(!room.spent(), "only the copy actually leaving refunded its place");
}

/// A retry that fell entirely still stands as the server's word on the ids it disowned by name:
/// the engine applies a download's deletions whatever else the read brought, so a confirmation
/// the retry heard travels with the results gathered so far — even one the cut read said nothing
/// about. Deletions the retry saw nothing about stand (#1365 review).
#[test]
fn a_fell_retry_still_carries_the_gone_it_heard() {
    let denied_view = response(
        "FindItem",
        r#"<m:FindItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:FindItemResponseMessage>"#,
    );
    let server = Script::new(&[view(""), whole(&[None, None]), denied_view]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned(), "m".to_owned()] }],
        ..Default::default()
    };
    let held = |id: &str| mailcraft_model::remote::RemoteEvent { id: id.to_owned(), ..Default::default() };
    // (The probe disowns s and m by name; the view read then fails the retry outright. m was
    // never in the cut read — the confirmation is new to the download, and it must ride along.)
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s")], gone: vec!["s".to_owned()], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    let gone: Vec<&str> = out.events[0].gone.iter().map(String::as_str).collect();
    assert!(gone.contains(&"s"), "the cut read's confirmation stands — the retry confirmed it again: {gone:?}");
    assert!(gone.contains(&"m"), "a by-name disowning the cut read never heard of travels with the fell retry: {gone:?}");
    // (The held copy of a confirmed id goes with the confirmation: the merge rebuilds a shape
    // from the retained body and ignores the deletion for it, so leaving it would keep the
    // cached series alive through the very download that says it's gone (#1365 review).)
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the copy of the confirmed id leaves, the other stands"
    );
}

/// The first download held a recurring master and one of its days; the fell retry's probe
/// confirmed the master gone by name. The master leaves the retained download with the day that
/// refers to it — the merge would rebuild its shape from the copy and ignore the deletion — and
/// only the bodies that actually leave hand their places back to the run's room; the failed
/// trial's charges stay uncommitted (#1365 review).
#[test]
fn a_fell_retry_takes_the_confirmed_master_and_its_days_out_of_the_retained_download() {
    let denied_view = response(
        "FindItem",
        r#"<m:FindItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:FindItemResponseMessage>"#,
    );
    let server = Script::new(&[view(""), whole(&[None]), denied_view]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()] }],
        ..Default::default()
    };
    let master = mailcraft_model::remote::RemoteEvent {
        id: "s".to_owned(),
        uid: "uid-s".to_owned(),
        kind: mailcraft_model::remote::RemoteEventKind::SeriesMaster,
        ..Default::default()
    };
    let day = mailcraft_model::remote::RemoteEvent {
        id: "s-1".to_owned(),
        uid: "uid-s".to_owned(),
        series: "s".to_owned(),
        kind: mailcraft_model::remote::RemoteEventKind::Occurrence,
        ..Default::default()
    };
    let other = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![master, day, other], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    // (A room with nothing left: only the bodies actually leaving can hand a place back.)
    let mut room = crate::directory_run::EventsRoom::for_tests(0, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the confirmed master and its day leave the retained download; the unrelated copy stands"
    );
    assert!(out.events[0].gone.iter().any(|said| said == "s"), "the confirmation travels: {:?}", out.events[0].gone);
    assert!(!room.spent(), "the leaving bodies handed their places back to the run's room");
}

/// A fell retry with no first-pass download: the view's page ran out of read slots before its
/// last row, and the row behind the stop named the very id the probe had just confirmed gone.
/// The page keeps being walked against the ids this read came to settle — the later sighting
/// contradicts the confirmation, and no deletion goes out with the busy stop; no item body is
/// queued from the stop on (#1365 review).
#[test]
fn a_busy_stop_after_the_view_ran_out_of_slots_sends_no_deletion_the_page_contradicted() {
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    // (One row more than the queue may take before the gone id: the slot check stops the walk
    // there, so only a walk that keeps checking the page ever reaches "a".)
    let mut listed_items = String::new();
    for i in 0..=mailcraft_model::remote::MAX_EVENTS {
        listed_items.push_str(&named(&format!("x-{i}")));
    }
    listed_items.push_str(&named("a"));
    let server = Script::new(&[view(""), whole(&[None]), view(&listed_items)]).busy_from(3);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["a".to_owned()] }],
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = crate::directory_run::EventsRoom::for_tests(1 << 14, 1 << 24);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let read = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(read, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Busy(_))))), "the busy answer past the retries stops the run");
    assert!(
        out.events.iter().all(|made| !made.gone.iter().any(|said| said == "a")),
        "the page sighted the id itself: no deletion goes out: {:?}",
        out.events.iter().map(|made| &made.gone).collect::<Vec<_>>()
    );
}

/// The probe listed the cached series as a single and its by-name read then answered "no such
/// item". The probe's own listing is no newer word on the id — it came before the read that
/// settled it — so an empty view leaves the confirmation standing. Only a view sighting vetoes
/// it, and only until a view read confirms the id gone again (#1365 review).
#[test]
fn the_probes_own_listing_does_not_veto_the_confirmation_it_settled() {
    let single = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let server = Script::new(&[view(single), whole(&[None]), view("")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let known = ["s".to_owned()];
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &known,
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert_eq!(read.gone, ["s"], "the listing came before the by-name \"no such item\": the confirmation stands");
    assert!(read.sighted.iter().any(|said| said == "s"), "the listing stands as a sighting for the carries that settle elsewhere");
}

/// The retained download held two masters sharing one uid and a day explicitly linked to the
/// one that stands; the fell retry's probe disowned the other by name. The day's own series
/// link decides: a uid another master shares must not pull it out of the download while its
/// series stands. The disowned master leaves, the day and its master stay (#1365 review).
#[test]
fn a_day_linked_to_a_standing_master_keeps_its_place_when_a_uid_sharing_master_is_disowned() {
    let denied_view = response(
        "FindItem",
        r#"<m:FindItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:FindItemResponseMessage>"#,
    );
    let server = Script::new(&[view(""), whole(&[None]), denied_view]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()] }],
        ..Default::default()
    };
    let master = |id: &str| mailcraft_model::remote::RemoteEvent {
        id: id.to_owned(),
        uid: "shared-uid".to_owned(),
        kind: mailcraft_model::remote::RemoteEventKind::SeriesMaster,
        ..Default::default()
    };
    let day = mailcraft_model::remote::RemoteEvent {
        id: "o".to_owned(),
        uid: "shared-uid".to_owned(),
        series: "t".to_owned(),
        kind: mailcraft_model::remote::RemoteEventKind::Occurrence,
        ..Default::default()
    };
    let other = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    // (s and t share the uid; the day carries its link to t. The probe disowns s.)
    let had = mailcraft_model::remote::EventsDownload { events: vec![master("t"), master("s"), day, other], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(0, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["t", "o", "a"],
        "the disowned master leaves; the day linked to the standing one keeps its place"
    );
    assert!(out.events[0].gone.iter().any(|said| said == "s"), "the confirmation travels: {:?}", out.events[0].gone);
    assert!(!room.spent(), "the leaving body handed its place back to the run's room");
}

/// A rejected retry confirmed a master gone by name. The same rule as for a retry that fell
/// outright applies to the retained download: the master leaves with the day that refers to it
/// — a kept day would rebuild its master's shape in the merge and swallow the deletion the
/// retry just confirmed — and each leaving body hands its place back exactly once (#1365
/// review).
#[test]
fn a_rejected_retry_takes_a_confirmed_masters_day_out_of_the_retained_download_too() {
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    // (The probe disowns s by name; the retry's own view lists z and can't read it: it can't
    // stand for the stretch and is rejected.)
    let server = Script::new(&[view(""), whole(&[None]), view(&named("z")), whole(&[None])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()] }],
        ..Default::default()
    };
    let master = mailcraft_model::remote::RemoteEvent {
        id: "s".to_owned(),
        uid: "uid-s".to_owned(),
        kind: mailcraft_model::remote::RemoteEventKind::SeriesMaster,
        ..Default::default()
    };
    let day = mailcraft_model::remote::RemoteEvent {
        id: "o".to_owned(),
        uid: "uid-s".to_owned(),
        series: "s".to_owned(),
        kind: mailcraft_model::remote::RemoteEventKind::Occurrence,
        ..Default::default()
    };
    let a = mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() };
    let q = mailcraft_model::remote::RemoteEvent { id: "q".to_owned(), ..Default::default() };
    // (What the two leaving bodies owe the run's room back, to the byte.)
    let refund = crate::directory_run::event_bytes(&master) + crate::directory_run::event_bytes(&day);
    // (q is what the retry couldn't account for: the reason it stands rejected.)
    let had = mailcraft_model::remote::EventsDownload { events: vec![master, day, a, q], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(0, 1 << 20);
    let (places_before, bytes_before) = (room.events, room.bytes);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a", "q"],
        "the confirmed master and its day leave; the rest of the cut read stands"
    );
    assert!(out.events[0].gone.iter().any(|said| said == "s"), "the confirmation travels: {:?}", out.events[0].gone);
    // (Exactly the two leaving bodies, each once — a partial refund would leave the room
    // looking unspent while slots went to waste (#1365 review).)
    assert_eq!(room.events - places_before, 2, "both leaving bodies handed their places back");
    assert_eq!(room.bytes - bytes_before, refund, "and their bytes to the byte");
}

/// The same id came back twice in one by-name read: "no such item" at one position and a live
/// copy at the next — one the room couldn't pay for. The live answer is this read's word on the
/// id as much as the view's sightings are: the cached series may not be deleted on the strength
/// of the disowning the same read contradicted (#1365 review).
#[test]
fn a_live_by_name_answer_keeps_the_cached_series_even_when_the_copy_cant_be_paid_for() {
    let master = |extra: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject>{extra}<t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let big = "z".repeat(10_000);
    // (The engine asks about s twice: one answer disowns it, the next says the server has it —
    // too large for the room left, read but not kept.)
    let server = Script::new(&[view(""), whole(&[None, Some(master(&format!(r#"<t:Body BodyType="Text">{big}</t:Body>"#)))]), view("")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let known = ["s".to_owned(), "s".to_owned()];
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &known,
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut crate::directory_run::EventsRoom::for_tests(2, 4096),
    )) else {
        panic!("not read")
    };
    // (The veto must come from the answer, not a kept body: nothing under s was retained
    // and the refusal is why the read is not whole (#1365 review).)
    assert!(read.events.iter().all(|made| made.id != "s"), "the live copy was read and not kept: the room refused it");
    assert!(!read.complete, "the refused copy leaves the read incomplete");
    assert!(read.gone.iter().all(|said| said != "s"), "the same read answered the id alive: the disowning is not its newest word: {:?}", read.gone);
}

/// A fell retry whose probe answered one series both ways: "no such item" at one position and
/// a live master at the next. The view read then failed. The failure path reads the
/// confirmations without the final filter — the live answer must have retired the disowning
/// before it gets there, or the fell retry publishes a deletion its own probe contradicted and
/// the cached series disappears until a later read restores it (#1365 review).
#[test]
fn a_fell_retry_publishes_no_disowning_its_own_probe_answered_alive() {
    let master = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    let denied_view = response(
        "FindItem",
        r#"<m:FindItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:FindItemResponseMessage>"#,
    );
    // (s is asked twice by name: one position disowns it, the next answers a live master;
    // the view read then fails and the retry falls.)
    let server = Script::new(&[view(""), whole(&[None, Some(master.to_owned())]), denied_view]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned(), "s".to_owned()] }],
        ..Default::default()
    };
    let held = |id: &str| mailcraft_model::remote::RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a")], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(2, 4096);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert!(
        out.events[0].gone.iter().all(|said| said != "s"),
        "the probe answered s alive: the fell retry publishes no deletion for it: {:?}",
        out.events[0].gone
    );
}

/// The cut read confirmed a series gone; the retry finds it again — the server answers it, but
/// the copy doesn't fit the room left. The retry replaces the cut read, yet its answer beats the
/// older removal: the removal may not ride along into the accepted download, and the series
/// waits for a later read instead of being deleted from the cache (#2753).
#[test]
fn a_retry_that_found_a_removed_series_but_couldnt_pay_for_it_beats_the_removal() {
    let master = |id: &str, extra: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Subject>{id}</t:Subject>{extra}<t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let big = "z".repeat(10_000);
    // (The listing brings a and b; s, held for gone, is asked by name. All three answer, but s
    // is too large for the room left: it is read, and not kept.)
    let server = Script::new(&[
        view(&format!("{}{}", master("a", ""), master("b", ""))),
        whole(&[Some(master("a", "")), Some(master("b", "")), Some(master("s", &format!(r#"<t:Body BodyType="Text">{big}</t:Body>"#)))]),
    ]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()] }],
        ..Default::default()
    };
    let had = mailcraft_model::remote::EventsDownload {
        events: vec![mailcraft_model::remote::RemoteEvent { id: "a".to_owned(), ..Default::default() }],
        gone: vec!["s".to_owned()],
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    // (Room for the small copies and no more: s's answer can be read but not paid for.)
    let mut room = crate::directory_run::EventsRoom::for_tests(2, 4096);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a", "b"], "the retry stands in the cut read's place");
    assert!(
        out.events[0].gone.iter().all(|said| said != "s"),
        "the retry saw the series on the server: the older removal does not ride along: {:?}",
        out.events[0].gone
    );
    assert!(!out.events[0].complete, "the series the room couldn't pay for leaves the read not whole");
}

/// A server that names no versions: an event read to know what it is is read again for the
/// stretch, as it may have changed, and still takes one place.
#[test]
fn an_event_without_a_version_is_read_again_and_counted_once() {
    let single = |hour: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="a"/><t:Start>2026-10-14T{hour}:00:00Z</t:Start><t:End>2026-10-14T12:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = r#"<t:CalendarItem><t:ItemId Id="a"/></t:CalendarItem>"#;
    let server = Script::new(&[view(named), whole(&[Some(single("09"))]), view(named), whole(&[Some(single("10"))])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let mut room = crate::directory_run::EventsRoom { events: 2, ..crate::directory_run::EventsRoom::new() };
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        true,
        &[],
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut room,
    )) else {
        panic!("not read")
    };
    assert_eq!(read.events.len(), 1);
    assert!(read.complete);
    assert_eq!(read.events[0].start % 86_400, 10 * 3600);
    assert_eq!(room.events, 1);
}

/// One read to know what it is that the stretch no longer lists leaves its place to the others.
#[test]
fn an_event_the_stretch_no_longer_lists_takes_no_place() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let server = Script::new(&[
        view(&named("a")),
        whole(&[Some(single("a"))]),
        view(&format!("{}{}", named("b"), named("c"))),
        whole(&[Some(single("b")), Some(single("c"))]),
    ]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let mut room = crate::directory_run::EventsRoom { events: 2, ..crate::directory_run::EventsRoom::new() };
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        true,
        &[],
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut room,
    )) else {
        panic!("not read")
    };
    assert_eq!(read.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["b", "c"]);
    assert!(read.complete);
}

/// The by-name confirmation doesn't need a first-pass copy to refund: a series the cut read
/// never kept — the first pass missed it while the engine still holds it — is just as gone when
/// the retry's probe finds it gone, and the engine removes it by the `gone` entry alone. The
/// refund stays conditional on a copy actually taken out (#1270 review).
#[test]
fn a_retry_that_confirms_an_unheld_series_gone_still_records_it() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    // The same rejected retry as the held case: s's by-name probe says gone, and the view read
    // comes back incomplete; the cut read kept only a.
    let server = Script::new(&[view(""), whole(&[None]), view(&format!("{}{}", named("a"), named("z"))), whole(&[Some(single("a")), None])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()] }],
        ..Default::default()
    };
    let held = |id: &str| mailcraft_model::remote::RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a")], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(0, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events.len(), 1);
    assert_eq!(out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a"], "the rest of the cut read stands");
    assert!(out.events[0].gone.iter().any(|said| said == "s"), "the missed series' confirmation reaches the old download: {:?}", out.events[0].gone);
    assert!(!out.events[0].complete, "and the retry's incompleteness stands too");
}

/// A batch asked for two by-name series answered out of order: the "not found" stands at the
/// living one's place and a success names it at the other's. No row of such an answer is any
/// one item's word — least of all the "not found", which would take a living series away on
/// its neighbour's account. The by-name rows are read again one at a time, where an answer
/// can't be mispaired: the living series stands, the gone one goes by its own word (#1270
/// review).
#[test]
fn a_batch_answered_out_of_order_settles_nothing_before_its_items_are_read_apart() {
    let known = ["a".to_owned(), "b".to_owned()];
    // (At b's place stands a success naming a — the server answered out of order; at a's place
    // stands a "not found" that may be anybody's.)
    let mispaired = whole(&[None, Some(single_with("a", ""))]);
    // (A known series confirmed alive answers in that kind: a one-item answer of another kind
    // isn't the series the merge holds.)
    let alive = r#"<t:CalendarItem><t:ItemId Id="a" ChangeKey="ck-1"/><t:Subject>a</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    // (Series list, the batch, the two one-item confirmations, the empty stretch view.)
    let server = Script::new(&[view(""), mispaired, whole(&[Some(alive.to_owned())]), whole(&[None]), view("")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &known,
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert_eq!(read.gone, ["b"], "only the item whose own one-item answer says gone goes: {:?}", read.gone);
    assert_eq!(read.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a"], "the living series stands: {:?}", read.events.len());
    assert!(read.complete, "one-item answers settle both: {:?}", read);
    let apart = server.asked().iter().filter(|sent| sent.contains("<m:GetItem") && sent.contains("Id=\"b\"") && !sent.contains("Id=\"a\"")).count();
    assert_eq!(apart, 1, "b's own confirmation is asked once: {apart}");
}
