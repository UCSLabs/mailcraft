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
}

impl Script {
    pub(super) fn new(answers: &[String]) -> Self {
        Self { answers: Mutex::new(answers.iter().cloned().collect()), asked: Mutex::new(Vec::new()), repeatable: Mutex::new(Vec::new()) }
    }

    pub(super) fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl crate::http::HttpExchange for Script {
    fn exchange(&self, request: &crate::http::HttpRequest) -> impl Future<Output = Result<crate::http::HttpResponse, crate::http::TransportError>> {
        self.asked.lock().unwrap().push(String::from_utf8_lossy(request.body()).into_owned());
        self.repeatable.lock().unwrap().push(request.is_repeatable());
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
    let Some(Ok(read)) =
        crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &[], &mut crate::directory_run::EventsRoom::new()))
    else {
        panic!("not read")
    };
    assert_eq!(read.events.iter().map(|e| (e.id.as_str(), e.description.as_str())).collect::<Vec<_>>(), [("a-1", "Notes")]);
    assert!(!read.complete);
    let asked = server.asked();
    assert!(asked.iter().take(2).all(|sent| sent.contains("<t:BaseShape>IdOnly</t:BaseShape>") && !sent.contains("item:Body")), "{asked:?}");
    assert!(asked.get(2).is_some_and(|sent| sent.contains("<m:GetItem") && sent.contains("item:Body") && sent.contains(r#"Id="a-2""#)), "{asked:?}");
}

/// A row of a batch that fails alone and is then read one at a time gives the item: the read is
/// whole, and its removals count. Only a row that fails again — or is never asked again — leaves
/// the calendar not whole (CodeRabbit on #3093).
#[test]
fn a_batch_row_recovered_by_its_own_read_leaves_the_calendar_whole() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Subject>{id}</t:Subject><t:Body BodyType="Text">Notes</t:Body><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let listed = format!("{}{}", single("a-1"), single("a-2"));
    let read_with = |answers: &[String]| {
        let server = Script::new(answers);
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
        let mut run = test_run(&client, &server);
        let Some(Ok(read)) = crate::standin::block_on(run.read_events(
            &calendar_folder(),
            "",
            0,
            2_000_000_000,
            false,
            &[],
            &mut crate::directory_run::EventsRoom::new(),
        )) else {
            panic!("not read")
        };
        (read.events.iter().map(|e| e.id.clone()).collect::<Vec<_>>(), read.complete)
    };
    let (ids, complete) = read_with(&[view(""), view(&listed), whole(&[Some(single("a-1")), None]), whole(&[Some(single("a-2"))])]);
    assert_eq!(ids, ["a-1", "a-2"], "the recovered row is kept");
    assert!(complete, "every row was recovered: the read is whole");
    let (ids, complete) = read_with(&[view(""), view(&listed), whole(&[Some(single("a-1")), None]), whole(&[None])]);
    assert_eq!(ids, ["a-1"]);
    assert!(!complete, "a row that fails again leaves the read not whole");
    // (An answer with an item nobody asked for: the asked ones are read again and succeed, but
    // the stranger — maybe a listed-out item that still stands — is settled by nobody.)
    let (ids, complete) = read_with(&[
        view(""),
        view(&listed),
        whole(&[Some(single("a-1")), Some(single("a-2")), Some(single("a-3"))]),
        whole(&[Some(single("a-1"))]),
        whole(&[Some(single("a-2"))]),
    ]);
    assert_eq!(ids, ["a-1", "a-2"], "the asked items are kept, the stranger is not");
    assert!(!complete, "an answer that carried a stranger leaves the read not whole");
}

/// An appointment the server always refuses takes nothing from what the calendars after its own and
/// the address books have for reading one at a time: a row that failed there, and a batch of
/// contacts that can't be used, are still read so (CodeRabbit on #3093).
#[test]
fn a_refused_appointment_leaves_the_others_their_reads_one_at_a_time() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Subject>{id}</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let contact =
        |id: &str| whole(&[Some(format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/><t:DisplayName>{id}</t:DisplayName></t:Contact>"#))]);
    // (Not "not found", which is an answer when it is said of one item alone.)
    let refused = |items: &[Option<String>]| whole(items).replace("ErrorItemNotFound", "ErrorAccessDenied");
    let listed = format!("{}{}", single("a-1"), single("a-2"));
    let server = Script::new(&[
        view(""),
        view(&listed),
        refused(&[Some(single("a-1")), None]),
        refused(&[None]),
        // (Another calendar, whose failed row is there when it is asked for by itself.)
        view(""),
        view(&listed),
        whole(&[Some(single("a-1")), None]),
        whole(&[Some(single("a-2"))]),
        // (An answer to something else for the batch of contacts, and then each.)
        view(""),
        contact("c-1"),
        contact("c-2"),
    ]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let mut events = crate::directory_run::EventsRoom::new();
    let folder = calendar_folder();
    let mut calendar = || {
        let read = run.read_events(&folder, "", 0, 2_000_000_000, false, &[], &mut events);
        let Some(Ok(read)) = crate::standin::block_on(read) else { panic!("not read") };
        (read.events.len(), read.complete)
    };
    assert_eq!(calendar(), (1, false), "the appointment was refused again");
    assert_eq!(calendar(), (2, true), "the next calendar's was read by itself");
    let ids = ["c-1", "c-2"].map(|id| (id.to_owned(), String::new()));
    let mut room = crate::directory_run::ContactsRoom::new();
    let (mut gone, mut stood, mut partial, mut walked) = (Vec::new(), Vec::new(), Vec::new(), 0);
    let read = run.read_contacts_whole_reporting(&ids, &mut room, false, false, &mut gone, &mut stood, &mut partial, &mut walked);
    let Some(Ok((contacts, ..))) = crate::standin::block_on(read) else { panic!("not read") };
    assert_eq!(contacts.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["c-1", "c-2"]);
}

/// Nor does it keep a series asked about by name, in a later batch of the same calendar, from being
/// asked for by itself: only that answer says that it is gone (#3093 review).
#[test]
fn a_refused_series_leaves_one_asked_about_by_name_its_own_read() {
    let series = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Subject>{id}</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let listed: Vec<String> = (0..crate::directory::GET_BATCH).map(|n| series(&format!("s-{n}"))).collect();
    let mut batch: Vec<Option<String>> = listed.iter().cloned().map(Some).collect();
    batch[0] = None;
    let refused = |items: &[Option<String>]| whole(items).replace("ErrorItemNotFound", "ErrorAccessDenied");
    let server = Script::new(&[
        view(&listed.concat()),
        refused(&batch),
        refused(&[None]),
        // (The two asked about by name: one is there, and the other gone.)
        whole(&[Some(series("kept")), None]),
        whole(&[None]),
        view(""),
    ]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let (folder, known) = (calendar_folder(), ["kept".to_owned(), "gone".to_owned()]);
    let mut events = crate::directory_run::EventsRoom::new();
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(&folder, "", 0, 2_000_000_000, false, &known, &mut events)) else {
        panic!("not read")
    };
    assert_eq!(read.gone, ["gone"]);
    assert_eq!((read.events.len(), read.complete), (crate::directory::GET_BATCH, false), "one series was refused");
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
/// when the server says there is no such item, never for any other answer. A batch answered by
/// nothing but errors identifies no item by its rows, so both series are read again one at a
/// time — where a "not found" is the asked series' own word (#1270 review round 20).
#[test]
fn a_series_deleted_on_the_server_goes_here() {
    let refused_one = response(
        "GetItem",
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage><m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#,
    );
    // (Series list, the batch of nothing but errors, the two one-item confirmations, the empty
    // stretch view. The "not found" at s-gone's place may be s-unsure's — only s-gone's own
    // answer settles it; s-unsure stays.)
    let server = Script::new(&[view(""), refused_one, whole(&[None]), refused("GetItem", "ErrorAccessDenied"), view("")]);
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
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert_eq!(read.gone, ["s-gone"], "only the series whose own one-item answer says gone goes");
}

/// A batch asked for S and T answers T's "not found" at S's place and S's refusal at T's: an
/// answer of nothing but errors identifies nothing, so no row is anybody's word — read apart,
/// S comes back alive and only T's own answer sends it away. The positional reading would have
/// taken the living S for gone (#1270 review round 20).
#[test]
fn an_answer_of_nothing_but_errors_settles_no_removal_before_the_items_are_read_apart() {
    let known = ["s".to_owned(), "t".to_owned()];
    let batch = response(
        "GetItem",
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage><m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#,
    );
    let alive = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="ck-1"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    // (Series list, the batch of nothing but errors, s alive on its own, t gone on its own, the
    // empty stretch view.)
    let server = Script::new(&[view(""), batch, whole(&[Some(alive.to_owned())]), whole(&[None]), view("")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &known,
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert_eq!(read.gone, ["t"], "the removal rides on t's own answer, not on the batch's place: {:?}", read.gone);
    assert_eq!(read.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["s"], "the living series stands: {:?}", read.events);
}

/// A batch asked for A, B and C answers A's refusal, B's "not found" and a matching success for
/// C: the success proves only C's place, so B's "not found" is nobody's word — every error row
/// stands Failed, to be settled by its own one-item answer. The matched success stands, and a
/// "not found" that stands alone for one id still settles that id (#1270 review round 21).
#[test]
fn a_mixed_batch_settles_no_item_as_gone_and_keeps_the_matched_success() {
    let rows = r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode><m:Items/></m:GetItemResponseMessage>\
         <m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>\
         <m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:ItemId Id="s-c" ChangeKey="K"/><t:Subject>c</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem></m:Items></m:GetItemResponseMessage>"#.to_string();
    let get = crate::directory::GetCalendarItems::new(&["s-a".to_owned(), "s-b".to_owned(), "s-c".to_owned()]);
    let reply = crate::reply::Reply::parse(response("GetItem", &rows).as_bytes()).unwrap();
    let got = get.answer(&reply).unwrap();
    assert!(matches!(got[0], crate::directory::Got::Failed), "a refusal is a refusal: {got:?}");
    assert!(matches!(got[1], crate::directory::Got::Failed), "a mixed answer can't say whose row the not-found was: {got:?}");
    assert!(matches!(got[2], crate::directory::Got::Item(_)), "the matched success stands: {got:?}");
    // (The same "not found" alone for its id is that id's own word.)
    let lone =
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#;
    let one = crate::directory::GetCalendarItems::new(&["s-b".to_owned()]);
    let reply = crate::reply::Reply::parse(response("GetItem", lone).as_bytes()).unwrap();
    assert!(matches!(one.answer(&reply).unwrap()[0], crate::directory::Got::Gone), "a lone not-found settles its own id");
}

/// A "not found" followed by a success row holding both items asked for, the second one first, is
/// no item's word: the row's first item names the one asked at its place, but the row also names
/// the item the "not found" stands for, so nothing may be taken for gone on its strength
/// (#1270 review).
#[test]
fn a_success_row_holding_several_items_settles_no_calendar_item_as_gone() {
    let not_found =
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#;
    let both = r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:ItemId Id="s-b" ChangeKey="K"/></t:CalendarItem><t:CalendarItem><t:ItemId Id="s-a" ChangeKey="K"/></t:CalendarItem></m:Items></m:GetItemResponseMessage>"#;
    let get = crate::directory::GetCalendarItems::new(&["s-a".to_owned(), "s-b".to_owned()]);
    let reply = crate::reply::Reply::parse(response("GetItem", &format!("{not_found}{both}")).as_bytes()).unwrap();
    assert!(get.misaligned(&reply), "a row of two items is not one item's answer");
    assert!(!matches!(get.answer(&reply).unwrap()[0], crate::directory::Got::Gone), "so the first row is nobody's word");
    // (A row that holds just the item asked for at its place is still aligned.)
    let one = r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:ItemId Id="s-b" ChangeKey="K"/></t:CalendarItem></m:Items></m:GetItemResponseMessage>"#;
    let reply = crate::reply::Reply::parse(response("GetItem", &format!("{not_found}{one}")).as_bytes()).unwrap();
    assert!(!get.misaligned(&reply));
    // (Yet even a well-paired answer of several ids no longer settles a "not found" by its
    // place: a batch's error row asks again on its own, where the word can only be its own
    // (#1270 review round 21).)
    assert!(!matches!(get.answer(&reply).unwrap()[0], crate::directory::Got::Gone), "a batch of two settles nothing per row");
    // (Alone for its id, the same answer is that item's own word.)
    let lone = crate::directory::GetCalendarItems::new(&["s-a".to_owned()]);
    let reply = crate::reply::Reply::parse(response("GetItem", not_found).as_bytes()).unwrap();
    assert!(matches!(lone.answer(&reply).unwrap()[0], crate::directory::Got::Gone), "a lone not-found settles its own id");
}

/// A success row with no item, or with an empty `Items`, can't say which id it stands for: a "not
/// found" beside it settles nothing (#1270 review).
#[test]
fn a_success_row_without_an_item_settles_no_calendar_item_as_gone() {
    let not_found =
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#;
    let get = crate::directory::GetCalendarItems::new(&["s-a".to_owned(), "s-b".to_owned()]);
    for hollow in [
        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#,
        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode></m:GetItemResponseMessage>"#,
        // (An item without a readable id names nobody.)
        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:Subject>Nameless</t:Subject></t:CalendarItem></m:Items></m:GetItemResponseMessage>"#,
    ] {
        let reply = crate::reply::Reply::parse(response("GetItem", &format!("{not_found}{hollow}")).as_bytes()).unwrap();
        assert!(get.misaligned(&reply), "a row with no item is not aligned: {hollow}");
        assert!(!matches!(get.answer(&reply).unwrap()[0], crate::directory::Got::Gone), "so the first row is nobody's word");
    }
}

/// A success row with a second `m:Items` container is two answers in one row: its first item
/// may well name the id asked at its place, yet the row also carries a stranger — so it is no
/// aligned answer, and the read must not call its inventory settled on such an answer's
/// strength (#1270 review round 33).
#[test]
fn a_success_row_with_a_second_container_is_not_aligned() {
    let item = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="K"/></t:CalendarItem>"#);
    let row = |id: &str| {
        format!(
            r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{}</m:Items></m:GetItemResponseMessage>"#,
            item(id)
        )
    };
    let row_two = format!(
        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{}</m:Items><m:Items>{}</m:Items></m:GetItemResponseMessage>"#,
        item("s-a"),
        item("s-c")
    );
    let get = crate::directory::GetCalendarItems::new(&["s-a".to_owned(), "s-b".to_owned()]);
    let reply = crate::reply::Reply::parse(response("GetItem", &format!("{row_two}{}", row("s-b"))).as_bytes()).unwrap();
    assert!(get.misaligned(&reply), "a row with a second container is not one item's answer");
    assert!(get.carries_extra(&reply), "and it carries a stranger the retries will lose");
    // (A plain, well-paired answer of the same length carries nobody extra.)
    let reply = crate::reply::Reply::parse(response("GetItem", &format!("{}{}", row("s-a"), row("s-b"))).as_bytes()).unwrap();
    assert!(!get.misaligned(&reply), "a well-paired answer is aligned");
    assert!(!get.carries_extra(&reply), "and the asked items' own word");
}

/// The batch asked A and B: A's row carries an appointment C in a second container, and the
/// row count still matches the ask. The one-at-a-time retry recovers A, B's row stands — and
/// the window would read whole while C's word is lost, so a cached C in the stretch would be
/// taken away by absence (#1270 review round 33).
#[test]
fn a_calendar_row_with_a_second_container_leaves_the_window_not_whole() {
    let item = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:UID>uid-{id}</t:UID><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let row = |id: &str| {
        format!(
            r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{}</m:Items></m:GetItemResponseMessage>"#,
            item(id)
        )
    };
    let row_two = format!(
        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{}</m:Items><m:Items>{}</m:Items></m:GetItemResponseMessage>"#,
        item("a"),
        item("c")
    );
    let known = ["a".to_owned(), "b".to_owned()];
    // (Series list, the matched-count batch with the hidden stranger, A whole on its own, the
    // empty stretch view.)
    let server = Script::new(&[view(""), response("GetItem", &format!("{row_two}{}", row("b"))), whole(&[Some(item("a"))]), view("")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &known,
        &mut crate::directory_run::EventsRoom::for_tests(8, 1 << 20),
    )) else {
        panic!("not read")
    };
    let ids: Vec<&str> = read.events.iter().map(|e| e.id.as_str()).collect();
    assert!(ids.contains(&"a") && ids.contains(&"b") && ids.len() == 2, "both asked items come through the retries: {:?}", read.events);
    assert!(read.gone.is_empty(), "nothing is said gone on these answers: {:?}", read.gone);
    assert!(!read.complete, "C's word is lost in the retries: the window isn't taken as settled");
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        waits: 0,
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
    let Some(Ok(read)) =
        crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &[], &mut crate::directory_run::EventsRoom::new()))
    else {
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

/// An answer with several lists of folders says nothing about the view, whatever its count, as only
/// the first is read; a single one does, empty or not (CodeRabbit on #3243).
#[test]
fn an_answer_with_two_lists_of_folders_is_no_whole_view() {
    let one = r#"<t:Folders><t:CalendarFolder><t:FolderId Id="f-1" ChangeKey="k"/><t:DisplayName>One</t:DisplayName></t:CalendarFolder></t:Folders>"#;
    for (lists, count, missing) in [
        (format!("{one}<t:Folders/>"), "", true),
        (format!("<t:Folders/>{one}"), r#" TotalItemsInView="0""#, true),
        (one.to_owned(), "", false),
        ("<t:Folders/>".to_owned(), "", false),
        (String::new(), r#" TotalItemsInView="0""#, false),
        (String::new(), "", true),
    ] {
        let message = format!(
            r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="true"{count}>{lists}</m:RootFolder></m:FindFolderResponseMessage>"#
        );
        let reply = crate::reply::Reply::parse(response("FindFolder", &message).as_bytes()).unwrap();
        let find = crate::folder::FindFolder::new(crate::folder::DistinguishedFolder::MessageRoot, true, 0, 10);
        assert_eq!(find.answer(&reply).unwrap().payload_missing, missing, "{lists}{count}");
    }
}

/// A page of folders as a server answers with it: `lists` in it, `count` its `TotalItemsInView`.
fn folders_page(last: bool, lists: &str, count: &str) -> String {
    let count = if count.is_empty() { String::new() } else { format!(r#" TotalItemsInView="{count}""#) };
    response(
        "FindFolder",
        &format!(
            r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="{last}"{count}>{lists}</m:RootFolder></m:FindFolderResponseMessage>"#
        ),
    )
}

/// The calendars with these ids, a space between them, as a page lists them.
fn calendars(ids: &str) -> String {
    let each = |id: &str| {
        format!(
            r#"<t:CalendarFolder><t:FolderId Id="{id}" ChangeKey="k"/><t:FolderClass>IPF.Appointment</t:FolderClass><t:DisplayName>{id}</t:DisplayName></t:CalendarFolder>"#
        )
    };
    format!("<t:Folders>{}</t:Folders>", ids.split_whitespace().map(each).collect::<String>())
}

/// The calendars a run lists where the server gives `pages` (those of Deleted Items first), whether
/// that is all of them, and where each page was asked for from.
fn listed_from(pages: Vec<String>) -> (String, bool, Vec<String>) {
    let mut answers = vec![response(
        "GetFolder",
        r#"<m:GetFolderResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorFolderNotFound</m:ResponseCode><m:Folders/></m:GetFolderResponseMessage>"#,
    )];
    answers.extend(pages);
    let server = Script::new(&answers);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let read = run.folders_of(crate::folder::DistinguishedFolder::Calendar, crate::directory::CALENDAR_CLASS, None);
    let Some(Ok((_, folders, complete))) = crate::standin::block_on(read) else { panic!("not read") };
    let offsets = server.asked().iter().filter_map(|sent| Some(sent.split_once(" Offset=\"")?.1.split_once('"')?.0.to_owned())).collect();
    (folders.iter().map(|f| f.id.as_str()).collect::<Vec<_>>().join(" "), complete, offsets)
}

/// A page that doesn't say what it holds, or that ends before or past the count it or a page before
/// it gives, leaves the list of calendars unfinished, wherever it comes, and so does one of Deleted
/// Items: nothing here goes for not being in such a list (CodeRabbit on #3243).
#[test]
fn a_page_that_holds_something_back_leaves_the_calendar_list_unfinished() {
    let (none, first, second) = ("<t:Folders/>", calendars("c-1 c-2"), calendars("c-2 c-3"));
    let twice = |lists: &str| format!("{lists}{none}");
    for (case, deleted, first, second, whole) in [
        ("clean", (none, ""), (&first, ""), (&second, ""), true),
        ("clean, with counts", (none, "0"), (&first, "3"), (&second, "3"), true),
        ("the count of the page before", (none, ""), (&first, "3"), (&second, ""), true),
        ("two lists on the first page", (none, ""), (&twice(&first), ""), (&second, ""), false),
        ("two lists on the last page", (none, ""), (&first, ""), (&twice(&second), ""), false),
        ("two lists in Deleted Items", (twice(none).as_str(), ""), (&first, ""), (&second, ""), false),
        ("nothing said in Deleted Items", ("", ""), (&first, ""), (&second, ""), false),
        ("an end before the count", (none, ""), (&first, ""), (&second, "4"), false),
        ("an end past the count", (none, ""), (&first, ""), (&second, "2"), false),
        ("an end before the count of the page before", (none, ""), (&first, "4"), (&second, ""), false),
        ("an end before the count in Deleted Items", (none, "1"), (&first, ""), (&second, ""), false),
        ("an end past the count in Deleted Items", (calendars("d-1").as_str(), "0"), (&first, ""), (&second, ""), false),
        ("a count that is none", (none, ""), (&first, "two"), (&second, ""), false),
        ("a last page that counts more than the first", (none, ""), (&first, "3"), (&second, "4"), false),
    ] {
        let pages = vec![folders_page(true, deleted.0, deleted.1), folders_page(false, first.0, first.1), folders_page(true, second.0, second.1)];
        assert_eq!(listed_from(pages), ("c-1 c-2 c-3".to_owned(), whole, vec!["0".to_owned(), "0".to_owned(), "1".to_owned()]), "{case}");
    }
}

/// A list that changed between two pages may have stepped over a calendar that is still there, so it
/// isn't the whole list: each page is asked for from the folder the one before ended with, and must
/// begin with it (CodeRabbit on #3184).
#[test]
fn a_calendar_list_that_moved_between_two_pages_is_not_whole() {
    for (case, first, count, second, count_after, listed, whole) in [
        ("nothing moved", "c-1 c-2", "4", "c-2 c-3 c-4", "4", "c-1 c-2 c-3 c-4", true),
        ("the last page has only the folder before", "c-1 c-2", "2", "c-2", "2", "c-1 c-2", true),
        ("one gone further up, one made further down", "c-1 c-2", "4", "c-3 c-4 c-5", "4", "c-1 c-2 c-3 c-4 c-5", false),
        ("the same without counts", "c-1 c-2", "", "c-3 c-4 c-5", "", "c-1 c-2 c-3 c-4 c-5", false),
        ("one gone further up", "c-1 c-2", "4", "c-3 c-4", "3", "c-1 c-2 c-3 c-4", false),
        ("the folder before gone, nothing after it", "c-1 c-2", "2", "", "1", "c-1 c-2", false),
        ("one listed again", "c-1 c-2", "4", "c-2 c-1 c-3", "4", "c-1 c-2 c-3", false),
        ("a page of one, nothing to hold the next to", "c-1", "3", "c-2 c-3", "3", "c-1 c-2 c-3", false),
    ] {
        let two = [folders_page(false, &calendars(first), count), folders_page(true, &calendars(second), count_after)];
        let (ids, complete, _) = listed_from([folders_page(true, "<t:Folders/>", "0")].into_iter().chain(two.clone()).collect());
        assert_eq!((ids.as_str(), complete), (listed, whole), "{case}");
        // And so in Deleted Items, beside a list that is whole.
        // (Every page of it is read, whole or not: what any of them has isn't listed.)
        let all = calendars(&format!("k-1 {listed}"));
        let pages = two.into_iter().chain([folders_page(true, &all, "")]).collect();
        let (ids, complete, _) = listed_from(pages);
        assert_eq!((ids.as_str(), complete), ("k-1", whole), "{case}, in Deleted Items");
    }
}

/// The folder a page begins with again takes no second place: as many calendars as are kept are the
/// whole list on two pages as well, and so are as many in Deleted Items; one more is not.
#[test]
fn the_folder_two_pages_share_counts_once() {
    let ids = |letter: &str, from: usize, to: usize| calendars(&(from..to).map(|n| format!("{letter}-{n}")).collect::<Vec<_>>().join(" "));
    let most = super::MAX_FOLDERS_LISTED;
    for (many, whole) in [(most, true), (most + 1, false)] {
        let two = |letter: &str| {
            let count = many.to_string();
            [folders_page(false, &ids(letter, 0, most), &count), folders_page(true, &ids(letter, most - 1, many), &count)]
        };
        let (listed, complete, _) = listed_from([folders_page(true, "<t:Folders/>", "0")].into_iter().chain(two("c")).collect());
        assert_eq!((listed.split(' ').count(), complete), (most, whole), "{many}");
        let (listed, complete, _) = listed_from(two("d").into_iter().chain([folders_page(true, &calendars("k-1"), "1")]).collect());
        assert_eq!((listed.as_str(), complete), ("k-1", whole), "{many} in Deleted Items");
    }
}

/// A server may list folders without end: past as many as a run asks for no more are kept to tell
/// one listed twice, and the list isn't whole.
#[test]
fn a_list_of_more_folders_than_are_told_apart_is_not_whole() {
    use crate::folder::{FolderId, FolderInfo, FoldersPage, ListedSoFar, MAX_SEEN};
    let page = |from: usize, to: usize| FoldersPage {
        folders: (from..to)
            .map(|n| FolderInfo {
                id: FolderId::new(&format!("f-{n}")).unwrap(),
                change_key: None,
                display_name: String::new(),
                total_count: None,
                unread_count: None,
                child_folder_count: None,
                class: String::new(),
                rights: mailcraft_model::Rights::Edit,
            })
            .collect(),
        listed: to - from,
        ..Default::default()
    };
    let mut so_far = ListedSoFar::default();
    assert!(!page(0, MAX_SEEN).holds_back(&mut so_far));
    // (The next begins with the last of these.)
    assert!(page(MAX_SEEN - 1, MAX_SEEN + 1).holds_back(&mut so_far));
}

/// A batch the server's answer to can't be used (too big, too many parts) is read again an item
/// at a time: only the item that can't be read fails (#962 review).
#[test]
fn a_batch_that_cant_be_read_is_read_an_item_at_a_time() {
    let listed = format!("{}{}", single_with("a-1", ""), single_with("a-2", ""));
    let server = Script::new(&[view(""), view(&listed), "<not xml".to_owned(), whole(&[Some(single_with("a-1", ""))]), "<not xml".to_owned()]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let Some(Ok(read)) =
        crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &[], &mut crate::directory_run::EventsRoom::new()))
    else {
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
    let Some(Ok(read)) =
        crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, true, &[], &mut crate::directory_run::EventsRoom::new()))
    else {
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
    let Some(Ok(read)) =
        crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &[], &mut crate::directory_run::EventsRoom::new()))
    else {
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
    let Some(Ok(read)) =
        crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &[], &mut crate::directory_run::EventsRoom::new()))
    else {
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
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &[], &mut room)) else {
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
    let Some(Ok(read)) =
        crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &[], &mut crate::directory_run::EventsRoom::new()))
    else {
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
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, true, &[], &mut room)) else {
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

/// A retry that can't replace the cut read may still have confirmed a held series gone by name:
/// that answer stands on its own — it is the server saying the series is gone, whatever else the
/// retry couldn't read. The series leaves the held download and is marked gone; the rest of the
/// cut read stands until a whole retry speaks (#1270 review).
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
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| mailcraft_model::remote::RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s")], ..Default::default() };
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
        ["a"],
        "the series the server disowned leaves; the rest of the cut read stands"
    );
    assert!(out.events[0].gone.iter().any(|said| said == "s"), "the confirmed gone reaches the download: {:?}", out.events[0].gone);
    assert!(!room.spent(), "the leaving copy's place comes back to the run's room, not just the trial one");
}

/// The retry's ask lookup reads the ordinary row's ask: a public mirror's ask answering to the
/// same server id must not be the one the held series are confirmed against — the mirror's
/// series are none of this read's business, and the ordinary calendar's go unconfirmed over it
/// (#1270 review).
#[test]
fn the_retry_confirms_against_the_ordinary_ask_beside_a_mirror_ask() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let server = Script::new(&[view(""), whole(&[None]), view(&format!("{}{}", named("a"), named("z"))), whole(&[Some(single("a")), None])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![
            mailcraft_model::remote::CalendarAsk {
                calendar: String::new(),
                group: mailcraft_model::PUBLIC_GROUP.into(),
                series: vec!["s-mirror".to_owned()],
            },
            // (The ordinary ask carries the group the engine stores ordinary calendars under —
            // the retry matches asks by it, and a cut that doesn't carry it would never find
            // this ask (#1270 review round 21).)
            mailcraft_model::remote::CalendarAsk { calendar: String::new(), group: "My Calendars".to_owned(), series: vec!["s".to_owned()] },
        ],
        ..Default::default()
    };
    let held = |id: &str| mailcraft_model::remote::RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload {
        calendar: String::new(),
        group: "My Calendars".to_owned(),
        events: vec![held("a"), held("s")],
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(8, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: "My Calendars".to_owned(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the ordinary ask's series is the one confirmed gone: {:?}",
        out.events[0]
    );
    assert!(out.events[0].gone.iter().any(|said| said == "s"), "the ordinary series leaves on the ordinary ask's answer: {:?}", out.events[0].gone);
    assert!(!out.events[0].gone.iter().any(|said| said == "s-mirror"), "the mirror's series is nobody's gone here: {:?}", out.events[0].gone);
}

/// The same with the mirror ask's group only padded: the padded label names the public group
/// just the same, and its series stay the mirror's business — a lookup that compares the raw
/// label takes the padded ask for an ordinary one and confirms the wrong series (#1270 review
/// round 33).
#[test]
fn the_retry_confirms_against_the_ordinary_ask_beside_a_padded_mirror_ask() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let server = Script::new(&[view(""), whole(&[None]), view(&format!("{}{}", named("a"), named("z"))), whole(&[Some(single("a")), None])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![
            mailcraft_model::remote::CalendarAsk { calendar: String::new(), group: " Public Folders ".into(), series: vec!["s-mirror".to_owned()] },
            mailcraft_model::remote::CalendarAsk { calendar: String::new(), group: "My Calendars".to_owned(), series: vec!["s".to_owned()] },
        ],
        ..Default::default()
    };
    let held = |id: &str| mailcraft_model::remote::RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload {
        calendar: String::new(),
        group: "My Calendars".to_owned(),
        events: vec![held("a"), held("s")],
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(8, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: "My Calendars".to_owned(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(
        out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the ordinary ask's series is the one confirmed gone: {:?}",
        out.events[0]
    );
    assert!(out.events[0].gone.iter().any(|said| said == "s"), "the ordinary series leaves on the ordinary ask's answer: {:?}", out.events[0].gone);
    assert!(!out.events[0].gone.iter().any(|said| said == "s-mirror"), "the padded mirror's series is nobody's gone here: {:?}", out.events[0].gone);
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
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, true, &[], &mut room)) else {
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
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, true, &[], &mut room)) else {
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
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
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

/// The retry's preliminary read finds the series a master; the view then finds it is a single
/// outside the stretch — the series is retired, a kind change — and an unrelated item fails, so
/// the retry can't replace the first download. Its own later word stands: the retirement is kept
/// even though the series was answered once as a master (#1270 review).
#[test]
fn a_rejected_retry_keeps_its_own_later_retirement_of_a_series() {
    use mailcraft_model::remote::{RemoteEvent, RemoteEventKind};
    let master = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    // (In the view's read the same id is a single far outside the stretch asked for.)
    let single_far = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k2"/><t:Subject>s</t:Subject><t:Start>2040-01-01T09:00:00Z</t:Start><t:End>2040-01-01T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let server = Script::new(&[
        view(""),
        whole(&[Some(master.to_owned())]),
        view(&format!("{}{}", named("s"), named("z"))),
        whole(&[Some(single_far.to_owned()), None]),
    ]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str, kind: RemoteEventKind| RemoteEvent { id: id.to_owned(), kind, ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload {
        events: vec![held("a", RemoteEventKind::Single), held("s", RemoteEventKind::SeriesMaster)],
        ..Default::default()
    };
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
    assert!(
        out.events[0].gone.iter().any(|said| said == "s"),
        "the retirement the retry made stands in the first download: {:?}",
        out.events[0].gone
    );
    assert!(out.events[0].events.iter().all(|e| e.id != "s"), "and the cached series master is gone from it");
}

/// The retry confirms a series gone but can't replace the first read: the occurrences the first
/// read linked to that series go with the master, and every copy that leaves hands its place
/// back. Left linked, the merge would recover the series from an occurrence and skip the removal
/// (#1270 review).
#[test]
fn a_retry_that_confirms_a_series_gone_takes_its_linked_occurrences_too() {
    use mailcraft_model::remote::{RemoteEvent, RemoteEventKind};
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let server = Script::new(&[view(""), whole(&[None]), view(&format!("{}{}", named("a"), named("z"))), whole(&[Some(single("a")), None])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held =
        |id: &str, series: &str, kind: RemoteEventKind| RemoteEvent { id: id.to_owned(), series: series.to_owned(), kind, ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload {
        events: vec![
            held("a", "", RemoteEventKind::Single),
            held("s", "", RemoteEventKind::SeriesMaster),
            held("o", "s", RemoteEventKind::Occurrence),
        ],
        ..Default::default()
    };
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
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a"], "the master and the occurrence linked to it are gone: {ids:?}");
    assert!(out.events[0].gone.iter().any(|said| said == "s"), "the confirmed removal stands: {:?}", out.events[0].gone);
    assert_eq!(room.events, 2, "both copies that left hand their places back: {}", room.events);
}

/// A removal the first read made of a series stands only while the retry has no newer word for
/// it: here the retry's read of the series finds it, but the room can't keep its copy — the
/// server has it, so the cached series stays (#1270 review).
#[test]
fn a_removal_does_not_outlive_a_newer_lookup_that_found_the_series() {
    use mailcraft_model::remote::RemoteEvent;
    let big = "x".repeat(4_000);
    let master = format!(
        r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Body BodyType="Text">{big}</t:Body><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#
    );
    let server = Script::new(&[view(""), whole(&[Some(master)])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    // (The first read kept a, and said s was gone.)
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a")], gone: vec!["s".to_owned()], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    // (Room for little: what a small appointment costs and no more than a thousand bytes beside.)
    let mut room = crate::directory_run::EventsRoom::for_tests(0, 1_000);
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
        "the newer lookup found the series, copy or no copy: the earlier removal doesn't stand: {:?}",
        out.events[0].gone
    );
    // (And the first read's download stands as it was: the retry updated the removal evidence, it
    // didn't replace the held events — a retry that cleared the removal by replacing the
    // download would drop `a` as well.)
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a"], "the held event stands: {ids:?}");
    assert!(!out.events[0].complete, "and the download is still not whole");
}

/// A retry that found a series by its by-name probe, but whose view request then failed, keeps
/// that word: the cut read's removal is no newer than the server saying it has the series, and
/// left standing it would have the engine delete a living series whose copy a later read will
/// bring (#1270 review).
#[test]
fn a_failed_retry_keeps_the_series_its_lookup_found() {
    use mailcraft_model::remote::RemoteEvent;
    let master = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing names nothing, so the probe asks for s by name - and gets it. The view
    // request after that is refused: the retry brings no download at all.)
    let server = Script::new(&[view(""), whole(&[Some(master.to_owned())]), refused("FindItem", "ErrorServerOnMaintenance")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    // (The first read kept a, and said s was gone.)
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a")], gone: vec!["s".to_owned()], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    // (Room for the series' copy besides the one the cut read's credit opens: with the series
    // read, the room spent, the view wouldn't be asked at all.)
    let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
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
        "the lookup found the series: the earlier removal doesn't stand, failed retry or not: {:?}",
        out.events[0].gone
    );
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a"], "the cut read stands as it was: {ids:?}");
    assert!(!out.events[0].complete, "and the retry's failure isn't taken for completion");
    assert_eq!(room.events, 1, "the place the failed retry spent isn't taken from the run: {:?}", room.events);
}

/// [`Script`], answering HTTP 401 once its written-down answers run out: the run stops on
/// authentication.
struct AfterAnswers401 {
    answers: Mutex<VecDeque<String>>,
}

impl crate::http::HttpExchange for AfterAnswers401 {
    fn exchange(&self, _request: &crate::http::HttpRequest) -> impl Future<Output = Result<crate::http::HttpResponse, crate::http::TransportError>> {
        let body = self.answers.lock().unwrap().pop_front();
        ready(match body {
            Some(body) => Ok(crate::http::HttpResponse::new(200, body.into_bytes())),
            None => Ok(crate::http::HttpResponse::new(401, Vec::new())),
        })
    }
}

/// A cut public calendar's known series stand in the public group's ask: the retry of a public
/// row must pick its ask by the group it cut — an ordinary ask under the same server id answers
/// for the ordinary calendar only, and confirming against it would let the retry finish
/// complete while the public series it never checked stays stale (#1270 review, round 19).
#[test]
fn a_cut_public_calendar_retry_confirms_against_the_public_ask() {
    let single = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let named = |id: &str| format!(r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/></t:CalendarItem>"#);
    let server = Script::new(&[view(""), whole(&[None]), view(&format!("{}{}", named("a"), named("z"))), whole(&[Some(single("a")), None])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![
            mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s-ordinary".to_owned()], ..Default::default() },
            mailcraft_model::remote::CalendarAsk {
                calendar: String::new(),
                group: mailcraft_model::PUBLIC_GROUP.into(),
                series: vec!["s".to_owned()],
            },
        ],
        ..Default::default()
    };
    let held = |id: &str| mailcraft_model::remote::RemoteEvent { id: id.to_owned(), ..Default::default() };
    // (The cut row carries the public group: it came from the mirror read.)
    let had = mailcraft_model::remote::EventsDownload {
        events: vec![held("a"), held("s")],
        group: mailcraft_model::PUBLIC_GROUP.into(),
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(8, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert!(out.events[0].gone.iter().any(|said| said == "s"), "the public ask's series is the one confirmed gone: {:?}", out.events[0].gone);
    assert!(!out.events[0].gone.iter().any(|said| said == "s-ordinary"), "the ordinary ask's series is nobody's gone here: {:?}", out.events[0].gone);
    assert_eq!(out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a"], "the public series leaves the download");
}

/// A retry whose by-name probe found the series, and whose next request then answered HTTP 401:
/// the stop ends the run, the trial room stays uncommitted and the download isn't complete —
/// but the probe's word is the server's newer word just as it is after a failed retry, so the
/// first read's removal of that series doesn't travel home with it (#1270 review, round 19).
#[test]
fn a_stopped_retry_clears_the_removal_its_probe_had_answered() {
    use mailcraft_model::remote::RemoteEvent;
    let master = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing names nothing, so the probe asks for s by name — and gets it. The request
    // after that meets a 401: the run stops.)
    let answers = vec![view(""), whole(&[Some(master.to_owned())])];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a")], gone: vec!["s".to_owned()], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 stops the run");
    assert!(
        out.events[0].gone.iter().all(|said| said != "s"),
        "the probe found the series: the older removal doesn't travel home with the stop: {:?}",
        out.events[0].gone
    );
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a"], "the cut read stands as it was: {ids:?}");
    assert!(!out.events[0].complete, "and the stop isn't taken for completion");
    assert_eq!(room.events, 1, "the trial room isn't committed: {:?}", room.events);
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

/// An answer that names the living series at the other's place but with a body the calendar
/// reader won't take (`Start` isn't a time): the id it names still shows the order is wrong, so
/// the "not found" at the living series' place is nobody's word and both are read one at a time
/// (#1270 review).
#[test]
fn an_unreadable_body_still_shows_the_batch_out_of_order() {
    let known = ["a".to_owned(), "b".to_owned()];
    let unreadable = r#"<t:CalendarItem><t:ItemId Id="a" ChangeKey="ck-1"/><t:Start>not-a-time</t:Start></t:CalendarItem>"#;
    let mispaired = whole(&[None, Some(unreadable.to_owned())]);
    let alive = r#"<t:CalendarItem><t:ItemId Id="a" ChangeKey="ck-1"/><t:Subject>a</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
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
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert_eq!(read.gone, ["b"], "the living series isn't taken away on the unreadable answer's account: {:?}", read.gone);
    assert_eq!(read.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a"], "it stands: {:?}", read.events.len());
}

/// A batch asked for two by-name series that answers with a single "not found": which of the two
/// it is for can't be told — nothing is settled by position, and both are read one at a time
/// (#1270 review).
#[test]
fn an_answer_for_fewer_items_than_were_asked_settles_nothing_by_position() {
    let known = ["a".to_owned(), "b".to_owned()];
    let alive = r#"<t:CalendarItem><t:ItemId Id="a" ChangeKey="ck-1"/><t:Subject>a</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    let server = Script::new(&[view(""), whole(&[None]), whole(&[Some(alive.to_owned())]), whole(&[None]), view("")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(
        &calendar_folder(),
        "",
        0,
        2_000_000_000,
        false,
        &known,
        &mut crate::directory_run::EventsRoom::new(),
    )) else {
        panic!("not read")
    };
    assert_eq!(read.gone, ["b"], "only the series whose own answer says gone goes: {:?}", read.gone);
    assert_eq!(read.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a"], "the living series stands");
}

/// A retry whose listing already brought the series back, and whose next request then answered
/// HTTP 401: the batch's own word is the server's newer word too — the individual confirmations
/// were never sent, and must not be what saves the series. The stop leaves the cut read standing,
/// but its removal of the listed series doesn't travel home with it (#1270 review round 20).
#[test]
fn a_stopped_retry_clears_the_removal_its_batch_had_listed() {
    use mailcraft_model::remote::RemoteEvent;
    let master = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing names the series whole — and the very next request, the read of that series,
    // meets a 401: the run stops before any by-name answer exists.)
    let answers = vec![view(master)];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a")], gone: vec!["s".to_owned()], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 stops the run");
    assert!(
        out.events[0].gone.iter().all(|said| said != "s"),
        "the batch listed the series: the older removal doesn't travel home with the stop: {:?}",
        out.events[0].gone
    );
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a"], "the cut read stands as it was — the trial download isn't committed: {ids:?}");
    assert_eq!(room.events, 1, "the trial room isn't committed: {:?}", room.events);
}

/// The listing says a known series is a single appointment now, and the next request answers HTTP
/// 401: one within the stretch stands, so the older removal goes; one outside it says nothing
/// that clears a removal (#3184 review).
#[test]
fn a_stopped_retry_clears_the_removal_of_a_series_listed_as_a_single_of_the_stretch() {
    use mailcraft_model::remote::RemoteEvent;
    // (In the stretch, and years after it: only the first says the item stands in it.)
    for (day, cleared) in [("2026-10-14", true), ("2040-10-14", false)] {
        let single = format!(
            r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>{day}T09:00:00Z</t:Start><t:End>{day}T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#
        );
        let answers = vec![view(&single)];
        let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
        static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let mut run = crate::run::Run {
            client: &client,
            exchange: &server,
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
            rows_at_a_time: crate::run::ONE_AT_A_TIME,
            confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
            stopped_with_hole: false,
            answered: false,
            waits: 0,
            sends: 0,
            send_cap: usize::MAX,
            route: None,
            routes: Default::default(),
            page: crate::run::PAGE,
            page_said: false,
            store: crate::folder::Store::Primary,
            on_screen: &crate::run::no_folder,
        };
        let request = mailcraft_model::sync::EwsDirectoryRequest {
            account: 1,
            from: 0,
            to: 2_000_000_000,
            series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
            ..Default::default()
        };
        let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
        let had = mailcraft_model::remote::EventsDownload { events: vec![held("a")], gone: vec!["s".to_owned()], ..Default::default() };
        let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
        let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
        let cut = [crate::directory_run::CutCalendar {
            folder: calendar_folder(),
            calendar: String::new(),
            group: String::new(),
            from: 0,
            to: 2_000_000_000,
            plain: false,
        }];
        let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
        assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 stops the run");
        assert_eq!(out.events[0].gone.is_empty(), cleared, "{day}: {:?}", out.events[0].gone);
        let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["a"], "the cut read stands as it was");
    }
}

/// A batch asked for known series by name answers only part of it: the row that came back as
/// an item is the server's word the series stands — but the confirmation of the omitted row
/// meets HTTP 401 before `took` ever runs. Were that word lost with the stopped retry, the
/// older removal of the ANSWERED series would travel home. The batch's own positives are
/// recorded before the confirmations go out (#1270 review round 20 follow-up).
#[test]
fn a_stopped_confirmation_clears_the_removal_its_batch_had_answered() {
    use mailcraft_model::remote::RemoteEvent;
    let master = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing omits both known series, so the retry asks for both by name; the batch's
    // answer carries the one ResponseMessage for `s` — the count mismatch puts every row's
    // place in question — and the confirmation of the omitted `t` meets the 401.)
    let answers = vec![view(""), whole(&[Some(master.to_owned())])];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: String::new(),
            series: vec!["s".to_owned(), "t".to_owned()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a")], gone: vec!["s".to_owned(), "t".to_owned()], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 stops the run");
    assert!(
        out.events[0].gone.iter().all(|said| said != "s"),
        "the batch answered the series: the older removal doesn't travel home with the stop: {:?}",
        out.events[0].gone
    );
    assert!(out.events[0].gone.iter().any(|said| said == "t"), "the series nobody answered for keeps its removal: {:?}", out.events[0].gone);
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a"], "the cut read stands as it was — the trial download isn't committed: {ids:?}");
    assert_eq!(room.events, 1, "the trial room isn't committed: {:?}", room.events);
}

/// An all-error batch puts every by-name row's place in question, and a row that comes back
/// live only through its own confirmation is the server's newer word just as much as one the
/// batch itself answered: a later confirmation meeting a 401 must not send the older removal
/// of the confirmed series home. The id is recorded the moment its confirmation returns, before
/// the next one can stop the run (#1270 review round 29).
#[test]
fn a_stopped_confirmation_clears_the_removal_its_own_answer_had_lived() {
    use mailcraft_model::remote::RemoteEvent;
    let master = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing omits both known series; the batch answers "not found" for both — every row
    // is read one at a time — `s` comes back live, and `t`'s confirmation meets the 401.)
    let answers = vec![view(""), whole(&[None, None]), whole(&[Some(master.to_owned())])];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: String::new(),
            series: vec!["s".to_owned(), "t".to_owned()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a")], gone: vec!["s".to_owned(), "t".to_owned()], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 stops the run");
    assert!(
        out.events[0].gone.iter().all(|said| said != "s"),
        "the confirmation answered the series live: the older removal doesn't travel home with the stop: {:?}",
        out.events[0].gone
    );
    assert!(
        out.events[0].gone.iter().any(|said| said == "t"),
        "the series the confirmation couldn't answer for keeps its removal: {:?}",
        out.events[0].gone
    );
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a"], "the cut read stands as it was — the trial download isn't committed: {ids:?}");
    assert_eq!(room.events, 1, "the trial room isn't committed: {:?}", room.events);
}

/// A by-name probe answered "not found" is the server's own word that the series is gone, and
/// that word crosses a stop too: when the next confirmation meets a 401, the held copy leaves
/// the cut read with the room it stood on and the download carries the removal — the trial room
/// of the stopped retry is still thrown away, and the stop still goes up (#1270 review
/// round 30).
#[test]
fn a_stopped_retry_carries_the_removal_its_by_name_probe_had_confirmed() {
    use mailcraft_model::remote::RemoteEvent;
    // (The listing omits both known series, so the retry asks for both by name; the batch's
    // rows settle nothing per row and both are read one at a time: `s` comes back "not there" —
    // the server's own word about a series it still stands named for — and `t`'s confirmation
    // meets the 401.)
    let answers = vec![view(""), whole(&[None, None]), whole(&[None])];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: String::new(),
            series: vec!["s".to_owned(), "t".to_owned()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s")], gone: vec![], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 stops the run");
    assert!(out.events[0].gone.iter().any(|said| said == "s"), "the gone the probe confirmed stands across the stop: {:?}", out.events[0].gone);
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a"], "the confirmed series leaves the cut read: {ids:?}");
    assert_eq!(room.events, 2, "the leaving copy hands its place back to the run: {:?}", room.events);
}

/// A by-name probe said `s` gone, and the view fetch that followed listed it back: its read
/// answers `s` whole — the server's newer word, recorded before the next request can stop the
/// retry — and the very next read meets a 401. The stop may still carry the confirmations
/// nothing newer answered for, but a series the retry's own answers brought back stands:
/// applying the probe's older "not found" would delete a live series the server just showed.
/// The held copy stays, the removal travels nowhere, and nothing is refunded (#1270 review
/// round 32; the standing half — a probe nothing answered for crosses the stop — is
/// `a_stopped_retry_carries_the_removal_its_by_name_probe_had_confirmed`).
#[test]
fn a_stopped_retry_drops_the_removal_a_later_view_answer_contradicts() {
    use mailcraft_model::remote::RemoteEvent;
    let s_item = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let x_item = r#"<t:CalendarItem><t:ItemId Id="x" ChangeKey="k"/><t:Subject>x</t:Subject><t:Start>2026-10-14T11:00:00Z</t:Start><t:End>2026-10-14T12:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    // (The masters list is empty, so `s` is asked by name and answered "not there" — a
    // confirmation. The view then lists `s` and `x`; the batch read of the two can't be read
    // at all and falls back one at a time: `s` comes back whole — the newer word — and `x`'s
    // read meets the 401.)
    let answers = vec![view(""), whole(&[None]), view(&format!("{s_item}{x_item}")), response("FindItem", ""), whole(&[Some(s_item.to_owned())])];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s")], gone: vec![], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    // (Room for both view reads: the read of `x` — the one that meets the 401 — only gets sent
    // while the room stands.)
    let mut room = crate::directory_run::EventsRoom::for_tests(2, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 stops the run");
    assert!(out.events[0].gone.is_empty(), "the view read brought `s` back: the contradicted confirmation travels nowhere: {:?}", out.events[0].gone);
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a", "s"], "the contradicted series keeps its place in the cut read: {ids:?}");
    assert_eq!(room.events, 2, "nothing left, so nothing came back to the run: {:?}", room.events);
}

/// The masters listing named the series — the retry's older word that it stands — and the
/// whole read that followed answered it as a single standing outside the stretch: the series
/// is no more, and that kind change is the newer word. When the view's first item read meets
/// a 401, the stop must carry the retirement: the listing that came before may not beat the
/// kind change that came after it. A view that answers the series as an item the stretch wants
/// still cancels the removal — that half is
/// `a_stopped_retry_drops_the_removal_a_later_view_answer_contradicts` (#1270 review round 37).
#[test]
fn a_stopped_retry_carries_the_removal_a_later_kind_change_confirmed() {
    use mailcraft_model::remote::RemoteEvent;
    let master = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing names `s` as a master; its whole read answers a single dated after the
    // stretch — the series moved away. The view then lists `x`, and that first item read is
    // the one the queue has nothing left for.)
    let moved = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2036-01-02T09:00:00Z</t:Start><t:End>2036-01-02T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let x_item = r#"<t:CalendarItem><t:ItemId Id="x" ChangeKey="k"/><t:Subject>x</t:Subject><t:Start>2026-10-14T11:00:00Z</t:Start><t:End>2026-10-14T12:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let answers = vec![view(master), whole(&[Some(moved.to_owned())]), view(x_item)];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s")], gone: vec![], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 stops the run");
    assert!(
        out.events[0].gone.iter().any(|said| said == "s"),
        "the kind change that came after the listing retires the series across the stop: {:?}",
        out.events[0].gone
    );
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a"], "the retired series leaves the cut read: {ids:?}");
    assert_eq!(room.events, 2, "the leaving copy hands its place back to the run: {:?}", room.events);
}

/// The series read answered `s` as a single outside the stretch, and the view then lists it as a
/// single within: the view's row is the newer word. The read of the view's items meets a 401 before
/// it answers anything, and the stop must not carry the older kind change, whether or not the
/// request knew of the series: one held here without a day in the stretch isn't named (#3184 review).
#[test]
fn a_stopped_retry_drops_the_removal_the_views_own_row_contradicts() {
    use mailcraft_model::remote::RemoteEvent;
    let master = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing names `s` as a master; its whole read answers a single dated after the
    // stretch — the series moved away. The view then lists `s` in the stretch again, with
    // `x`, and the read of the two is the one the queue has nothing left for.)
    let moved = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2036-01-02T09:00:00Z</t:Start><t:End>2036-01-02T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let x_item = r#"<t:CalendarItem><t:ItemId Id="x" ChangeKey="k"/><t:Subject>x</t:Subject><t:Start>2026-10-14T11:00:00Z</t:Start><t:End>2026-10-14T12:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let back = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k2"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let answers = vec![view(master), whole(&[Some(moved.to_owned())]), view(&format!("{back}{x_item}"))];
    for known in [vec!["s".to_owned()], Vec::new()] {
        let server = AfterAnswers401 { answers: Mutex::new(answers.clone().into_iter().collect()) };
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
        static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let mut run = crate::run::Run {
            client: &client,
            exchange: &server,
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
            rows_at_a_time: crate::run::ONE_AT_A_TIME,
            confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
            stopped_with_hole: false,
            answered: false,
            waits: 0,
            sends: 0,
            send_cap: usize::MAX,
            route: None,
            routes: Default::default(),
            page: crate::run::PAGE,
            page_said: false,
            store: crate::folder::Store::Primary,
            on_screen: &crate::run::no_folder,
        };
        let request = mailcraft_model::sync::EwsDirectoryRequest {
            account: 1,
            from: 0,
            to: 2_000_000_000,
            series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: known.clone(), ..Default::default() }],
            ..Default::default()
        };
        let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
        let copies: Vec<&str> = if known.is_empty() { vec!["a"] } else { vec!["a", "s"] };
        let had = mailcraft_model::remote::EventsDownload { events: copies.iter().map(|id| held(id)).collect(), gone: vec![], ..Default::default() };
        let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
        let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
        let cut = [crate::directory_run::CutCalendar {
            folder: calendar_folder(),
            calendar: String::new(),
            group: String::new(),
            from: 0,
            to: 2_000_000_000,
            plain: false,
        }];
        let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
        assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 stops the run");
        assert!(out.events[0].gone.is_empty(), "the view listed `s` in the stretch: the older kind change goes nowhere: {:?}", out.events[0].gone);
        let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, copies, "the series the view named keeps its place in the cut read: {ids:?}");
        assert_eq!(room.events, 1, "nothing left, so nothing came back to the run: {:?}", room.events);
    }
}

/// The view lists `s`, which the read before said is gone, and its own read then finds no such
/// item: the row no longer says it stands, so the older removal does (#3184 review).
#[test]
fn a_series_the_view_listed_and_no_read_finds_keeps_its_older_removal() {
    use mailcraft_model::remote::RemoteEvent;
    let back = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k2"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let answers = vec![view(""), view(back), whole(&[None])];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a")], gone: vec!["s".to_owned()], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let _ = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(server.answers.lock().unwrap().is_empty(), "the listing, the view and the item's own read were asked for");
    assert_eq!(out.events[0].gone, ["s"], "the removal stands: the item isn't there");
}

/// The masters listing named the series and the whole read that followed answered a single
/// standing outside the stretch — the retirement. When the view's listing is the request that
/// meets the 401, the stop must still carry that retirement: the listing's positive word is
/// the older answer, and the kind change that came after it is the one in force. A stop behind
/// the kind change used to leave the listing's word in the answered set and bury the newer one
/// (#1270 review round 38).
#[test]
fn a_stopped_retry_carries_the_kind_change_answered_before_the_view_listing_refused() {
    use mailcraft_model::remote::RemoteEvent;
    let master = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    let moved = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2036-01-02T09:00:00Z</t:Start><t:End>2036-01-02T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing names `s`, its read answers the moved single. The queue ends there: the
    // view's FindItems — the very next request — is the one the server refuses.)
    let answers = vec![view(master), whole(&[Some(moved.to_owned())])];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s")], gone: vec![], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 on the view listing stops the run");
    assert!(
        out.events[0].gone.iter().any(|said| said == "s"),
        "the kind change answered before the refused view listing retires the series across the stop: {:?}",
        out.events[0].gone
    );
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a"], "the retired series leaves the cut read: {ids:?}");
    assert_eq!(room.events, 2, "the leaving copy hands its place back to the run: {:?}", room.events);
}

/// The listing repeated a series on a later page and a later batch answered it whole as the
/// master it is — after an earlier batch had answered it as a single standing outside the
/// stretch. The newest answer is its word: the id stands, and a stop behind the view's read
/// must not let the earlier retirement beat the master answer that came after it. The view's
/// word used to be weighed against a set that only the view's own answers had entered, and a
/// stop inside the view read took the master answer out of it (#1270 review round 38).
#[test]
fn a_stopped_retry_keeps_the_standing_word_a_later_batch_answer_gave_after_a_retirement() {
    use mailcraft_model::remote::RemoteEvent;
    let master_row = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Subject>{id}</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let moved = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2036-01-02T09:00:00Z</t:Start><t:End>2036-01-02T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let x_item = r#"<t:CalendarItem><t:ItemId Id="x" ChangeKey="k"/><t:Subject>x</t:Subject><t:Start>2026-10-14T11:00:00Z</t:Start><t:End>2026-10-14T12:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    // (The first listing page leads with `s` and stands at exactly one read batch; the second
    // page repeats `s` — the listing shifted under the walk. Batch one answers `s` as the moved
    // single (a retirement) and the fillers as masters; batch two, holding only the repeated
    // `s`, answers the master — the newer word. The view lists `x`, and reading `x` whole is
    // the request the queue has nothing left for.)
    let fillers: Vec<String> = (1..=24).map(|i| master_row(&format!("f-{i}"))).collect();
    let page1 = response(
        "FindItem",
        &format!(
            r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="false"><t:Items>{}{}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#,
            master_row("s"),
            fillers.concat()
        ),
    );
    let page2 = view(&master_row("s"));
    let mut first_batch: Vec<Option<String>> = vec![Some(moved.to_owned())];
    first_batch.extend(fillers.into_iter().map(Some));
    let answers = vec![page1, page2, whole(&first_batch), whole(&[Some(master_row("s"))]), view(x_item)];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s")], gone: vec![], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(30, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 inside the view read stops the run");
    assert!(
        out.events[0].gone.iter().all(|said| said != "s"),
        "the master answer that came after the retirement is the word in force: {:?}",
        out.events[0].gone
    );
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a", "s"], "the series the last batch answered as its master keeps its place: {ids:?}");
}

/// A known series the masters listing left out, whose read of its own was refused — neither a
/// body nor a "not found" — and which the view then listed: the view's answer for it is the
/// newest word on its kind just as a held master's would be. When that answer is a single
/// standing outside the stretch, the download says the series is gone as a series. The view
/// only weighed the masters it held, so a refused read took the series out of the set the
/// view's kind word was measured against, and the flip went unrecorded (#1270 review
/// round 38).
#[test]
fn the_views_answer_for_a_series_whose_own_read_was_refused_carries_its_kind_change() {
    use mailcraft_model::remote::RemoteEvent;
    let moved = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2036-01-02T09:00:00Z</t:Start><t:End>2036-01-02T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let refused = response(
        "GetItem",
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorMailboxStoreUnavailable</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#,
    );
    // (The masters list names nothing, so `s` is asked by name — and the server refuses to
    // say. The view then lists `s` as a single outside the stretch, and its whole read
    // confirms the kind.)
    let answers = vec![view(""), refused, view(moved), whole(&[Some(moved.to_owned())])];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s")], gone: vec![], ..Default::default() };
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
    let result = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(result, Some(Ok(()))), "the read finished, refusal and all");
    assert!(
        out.events[0].gone.iter().any(|said| said == "s"),
        "the view's out-of-window single retires the series the refused read left open: {:?}",
        out.events[0].gone
    );
    assert!(!out.events[0].complete, "the refused read of its own keeps the download from vouching for the rest");
}

/// The retry's listing named the series, and its batch answered that listed id as a single
/// standing outside the stretch — a retirement behind the listing's word. The same batch asked
/// another series by name, and that confirmation's lookup of its own is the request that meets
/// the 401: the stop must carry the kind change the batch rows answered before it, or the
/// listing's positive word from before the batch beats the kind change that came after it and
/// the cached recurrence stands (#1270 review round 38 follow-up).
#[test]
fn a_stopped_by_name_confirmation_carries_the_kind_change_of_a_listed_series_in_its_batch() {
    use mailcraft_model::remote::RemoteEvent;
    let master = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    let moved = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2036-01-02T09:00:00Z</t:Start><t:End>2036-01-02T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    // (The listing names `s` as a master — the positive word the retirement must supersede.
    // The batch answers `s` as the moved single and leaves `t` an error row; `t` is asked by
    // name, and its lookup of its own is the request the queue has nothing left for.)
    let answers = vec![view(master), whole(&[Some(moved.to_owned()), None])];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: String::new(),
            series: vec!["s".to_owned(), "t".to_owned()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s")], gone: vec![], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 on the by-name confirmation stops the run");
    assert!(
        out.events[0].gone.iter().any(|said| said == "s"),
        "the batch's kind change supersedes the listing's earlier positive word across the stop in the same batch: {:?}",
        out.events[0].gone
    );
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a"], "the retired series leaves the cut read: {ids:?}");
}

/// The retry had no download before it: the listing names neither of the two known series, so
/// the retry asks both by name, `s` comes back "not there" — the server's own word — and the
/// next lookup is refused. The failure ends the retry, not the run, and the confirmed removal
/// rides out on a download of its own: no copies, nothing committed from the trial room — the
/// cut read's silence would keep a series the server no longer has (#1270 review round 39).
#[test]
fn a_failed_retry_with_no_download_before_it_publishes_the_removal_it_confirmed() {
    let server = Script::new(&[
        view(""),
        whole(&[None, None]),
        whole(&[None]),
        refused("GetItem", "ErrorServerOnMaintenance"),
        refused("FindItem", "ErrorServerOnMaintenance"),
    ]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: String::new(),
            series: vec!["s".to_owned(), "t".to_owned()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else {
        panic!("the refused retry ends itself, not the run")
    };
    assert_eq!(out.events.len(), 1, "the confirmed word rides out on a download of its own: {:?}", out.events);
    let said = &out.events[0];
    assert!(said.gone.iter().any(|g| g == "s"), "the probe's word crosses the failure: {:?}", said.gone);
    assert!(said.events.is_empty(), "nothing was read whole into it: {:?}", said.events);
    assert!(!said.complete, "and it vouches for nothing else");
    assert_eq!((said.calendar.as_str(), said.group.as_str()), ("", ""), "it belongs to the cut calendar's row");
    assert_eq!(room.events, 1, "the trial room stays discarded: {:?}", room.events);
}

/// The same without a first-pass download as over the failure: `s` is answered "not there" by
/// its own lookup, the lookup after it meets the 401 that stops the run — and the stop may not
/// swallow what the server's own row had already said (#1270 review round 39; the half with a
/// download to carry the word is
/// `a_stopped_retry_carries_the_removal_its_by_name_probe_had_confirmed`).
#[test]
fn a_stopped_retry_with_no_download_before_it_publishes_the_removal_it_confirmed() {
    let answers = vec![view(""), whole(&[None, None]), whole(&[None])];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: String::new(),
            series: vec!["s".to_owned(), "t".to_owned()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = crate::directory_run::EventsRoom::for_tests(1, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 stops the run");
    assert_eq!(out.events.len(), 1, "the confirmed word rides out on a download of its own: {:?}", out.events);
    let said = &out.events[0];
    assert!(said.gone.iter().any(|g| g == "s"), "the probe's word crosses the stop: {:?}", said.gone);
    assert!(said.events.is_empty(), "nothing was read whole into it: {:?}", said.events);
    assert!(!said.complete, "and it vouches for nothing else");
    assert_eq!(room.events, 1, "no held copy, nothing to refund: {:?}", room.events);
}

/// The listing repeated `s` on a second page, and the batches answered the two occurrences
/// differently: the first read the master whole and kept it, the later one found the same id as
/// a single that moved out of the stretch — the newer word retires the series. The view names
/// neither repeat and the read finishes whole. The kept master may not vouch over its own newer
/// retirement: the download carries the removal, not the obsolete body — the stopped path
/// already carried that word, and a whole read was the one path that lost it to a retained copy
/// (#1270 review round 39; the mirrored order, retirement first and the master answer after,
/// stands in `a_stopped_retry_keeps_the_standing_word_a_later_batch_answer_gave_after_a_retirement`).
#[test]
fn a_whole_read_retires_the_master_a_later_batch_answer_moved_outside() {
    use mailcraft_model::remote::RemoteEvent;
    let master_row = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Subject>{id}</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let moved = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/><t:Subject>s</t:Subject><t:Start>2036-01-02T09:00:00Z</t:Start><t:End>2036-01-02T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    let x_item = r#"<t:CalendarItem><t:ItemId Id="x" ChangeKey="k"/><t:Subject>x</t:Subject><t:Start>2026-10-14T11:00:00Z</t:Start><t:End>2026-10-14T12:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#;
    // (The first listing page leads with `s` and stands at exactly one read batch; the second
    // page repeats `s` — the listing shifted under the walk. Batch one answers `s` as the
    // master it looked like — kept — and the fillers as masters; batch two, holding only the
    // repeated `s`, answers the moved single: the newest word retires the series. The view
    // lists `x`, which reads whole: the read ends normally.)
    let fillers: Vec<String> = (1..=24).map(|i| master_row(&format!("f-{i}"))).collect();
    let page1 = response(
        "FindItem",
        &format!(
            r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="false"><t:Items>{}{}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#,
            master_row("s"),
            fillers.concat()
        ),
    );
    let page2 = view(&master_row("s"));
    let mut first_batch: Vec<Option<String>> = vec![Some(master_row("s"))];
    first_batch.extend(fillers.into_iter().map(Some));
    let server = Script::new(&[page1, page2, whole(&first_batch), whole(&[Some(moved.to_owned())]), view(x_item), whole(&[Some(x_item.to_owned())])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s")], gone: vec![], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(30, 1 << 20);
    let cut = [crate::directory_run::CutCalendar {
        folder: calendar_folder(),
        calendar: String::new(),
        group: String::new(),
        from: 0,
        to: 2_000_000_000,
        plain: false,
    }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    let ids: Vec<&str> = out.events[0].events.iter().map(|e| e.id.as_str()).collect();
    assert!(!ids.contains(&"s"), "the retired master doesn't stand over its own newer answer: {ids:?}");
    assert!(out.events[0].gone.iter().any(|said| said == "s"), "the whole read carries the retirement out: {:?}", out.events[0].gone);
    assert!(out.events[0].complete, "the read finished whole even so");
}

/// A shifted series list can name the same master twice at two versions. The newer answer
/// replaces the older copy in the download — the room the older one spent comes back first,
/// and if the newer one doesn't fit, the older copy stands and the window says so rather
/// than dropping the series; either way the master rides once, never twice (#1270 review
/// round 40).
#[test]
fn a_master_listed_twice_at_two_versions_rides_once_and_in_its_newest() {
    let series_row = |key: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="{key}"/><t:UID>uid-1</t:UID><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let known: Vec<String> = Vec::new();
    let drive = |room: crate::directory_run::EventsRoom| {
        let server = Script::new(&[
            view(&format!("{}{}", series_row("k1"), series_row("k2"))),
            whole(&[Some(series_row("k1")), Some(series_row("k2"))]),
            view(""),
        ]);
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
        let mut run = test_run(&client, &server);
        let Some(Ok(read)) = crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &known, &mut { room })) else {
            panic!("not read")
        };
        read
    };
    let read = drive(crate::directory_run::EventsRoom::for_tests(8, 1 << 20));
    let masters: Vec<&str> = read.events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(masters, ["s-1"], "the series rides once, not twice: {:?}", read.events);
    assert_eq!(read.events[0].change_key, "k2", "and at the version the later row answered");
    assert!(read.complete, "every asked id settled — the window stands whole");
    assert!(read.gone.is_empty(), "a replaced copy is no gone word: {:?}", read.gone);
    // (A room that can hold one of the two versions: the older copy keeps its place and the
    // window says it isn't settled, rather than losing the series to the refund. The bytes
    // are this copy's own size plus less than the title the newer answer carries.)
    // (The parser caps a single text line; a list of categories carries the newer version
    // past the room all the same.)
    let huge = format!(
        r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="k2"/><t:UID>uid-1</t:UID><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:Categories>{}</t:Categories><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#,
        (0..24).map(|n| format!(r#"<t:String>{}{n}</t:String>"#, "C".repeat(400))).collect::<String>()
    );
    let server = Script::new(&[view(&format!("{}{}", series_row("k1"), series_row("k2"))), whole(&[Some(series_row("k1")), Some(huge)]), view("")]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let held = mailcraft_model::remote::RemoteEvent {
        id: "s-1".into(),
        change_key: "k1".into(),
        uid: "uid-1".into(),
        kind: mailcraft_model::remote::RemoteEventKind::SeriesMaster,
        ..Default::default()
    };
    let mut room = crate::directory_run::EventsRoom::for_tests(5, crate::directory_run::event_bytes(&held).saturating_add(800));
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &known, &mut room)) else {
        panic!("not read")
    };
    assert_eq!(read.events.len(), 1, "the series rides once even when its newer version doesn't fit: {:?}", read.events);
    assert_eq!(read.events[0].change_key, "k1", "the copy that fits keeps its place");
    assert!(!read.complete, "the refused version keeps the window from standing whole");
    assert!(read.gone.is_empty(), "a refund is no gone word: {:?}", read.gone);
}

/// A known series the matched-count batch answers "not there" is taken gone — until the
/// calendar view itself brings the master back: the view's own answer outranks the older
/// "not there", the master isn't said gone, and its occurrences link to it rather than
/// riding as appointments of their own (#1270 review round 40).
#[test]
fn a_master_the_view_brought_back_is_not_left_said_gone_by_an_older_row() {
    let master_row = r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="k"/><t:UID>uid-1</t:UID><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#;
    let listed = occurrence("o-14", "k-14", "uid-1", "2026-10-14T09:00:00Z");
    let known = ["s-1".to_owned()];
    let server =
        Script::new(&[view(""), whole(&[None]), view(&format!("{master_row}{listed}")), whole(&[Some(master_row.to_owned()), Some(listed.clone())])]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let mut room = crate::directory_run::EventsRoom::for_tests(8, 1 << 20);
    let Some(Ok(read)) = crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &known, &mut room)) else {
        panic!("not read")
    };
    assert!(!read.gone.iter().any(|g| g == "s-1"), "the view's own answer outranks the older \"not there\": {:?}", read.gone);
    let occurrence = read.events.iter().find(|e| e.id == "o-14").expect("the occurrence rides in the download");
    assert_eq!(occurrence.kind, mailcraft_model::remote::RemoteEventKind::Occurrence);
    assert_eq!(occurrence.series, "s-1", "the occurrence links to the master the view brought back");
    // (The master itself is the listing's to bring — it stands in no list this download is
    // checked against, and the read says it isn't whole until a listing settles it. Nothing
    // is removed for absence on that strength.)
    assert!(!read.complete, "the settling listing is owed: the read says it isn't whole");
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
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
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

/// What a retry's answers say of series the request didn't know, when HTTP 401 stops it: one
/// listed, or read, stands against the removal the first read had found by itself, and one read
/// as a series and then as an appointment outside the stretch is retired (#3184 review).
#[test]
fn a_stopped_retry_carries_its_word_on_series_the_request_did_not_know() {
    use mailcraft_model::remote::RemoteEvent;
    let item = |id: &str, year: u32, kind: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>{year}-10-14T09:00:00Z</t:Start><t:End>{year}-10-14T10:00:00Z</t:End><t:CalendarItemType>{kind}</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let master = item("s", 2026, "RecurringMaster");
    let (single, moved) = (item("s", 2026, "Single"), item("s", 2040, "Single"));
    let unsaid = r#"<t:CalendarItem><t:ItemId Id="s" ChangeKey="k"/></t:CalendarItem>"#;
    let twice = format!("{master}{master}");
    // (The request knows `t` alone, which the listing doesn't bring: it is asked for by name in the
    // same batch, not found among several, and asked for again by itself: that meets the 401.)
    let read = |first: &str, items: &[&String]| {
        let items: Vec<Option<String>> = items.iter().map(|item| Some((*item).clone())).chain([None]).collect();
        vec![view(first), whole(&items)]
    };
    let cases = [
        ("listed", vec![view(&master)], false, true, false),
        ("listed as a single", vec![view(&single)], false, true, false),
        ("listed with nothing said of it", vec![view(unsaid)], true, true, true),
        ("listed with nothing said of it, and read", read(unsaid, &[&single]), true, true, false),
        ("listed with nothing said of it, and read outside", read(unsaid, &[&moved]), true, true, true),
        ("listed as a series, and read outside", read(&master, &[&moved]), false, false, true),
        ("read as a series, then outside", read(&twice, &[&master, &moved]), false, false, true),
        // (An answer that can't be used: each item is asked for by itself.)
        ("listed as a series, and read outside by itself", vec![view(&master), view(""), whole(&[Some(moved.clone())])], false, false, true),
        ("read outside, then as a series", read(&twice, &[&moved, &master]), false, true, false),
    ];
    for (what, answers, plain, removed, gone) in cases {
        let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
        static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let mut run = crate::run::Run {
            client: &client,
            exchange: &server,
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
            rows_at_a_time: crate::run::ONE_AT_A_TIME,
            confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
            stopped_with_hole: false,
            answered: false,
            waits: 0,
            sends: 0,
            send_cap: usize::MAX,
            route: None,
            routes: Default::default(),
            page: crate::run::PAGE,
            page_said: false,
            store: crate::folder::Store::Primary,
            on_screen: &crate::run::no_folder,
        };
        let series = vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["t".to_owned()], ..Default::default() }];
        let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from: 0, to: 2_000_000_000, series, ..Default::default() };
        let gone_before = if removed { vec!["s".to_owned()] } else { Vec::new() };
        // (Its days alone, where the room had no place for the series itself.)
        let events = vec![RemoteEvent { id: "d".to_owned(), series: "s".to_owned(), ..Default::default() }];
        let had = mailcraft_model::remote::EventsDownload { events, gone: gone_before, ..Default::default() };
        let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
        let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
        let (from, to) = (0, 2_000_000_000);
        let cut = [crate::directory_run::CutCalendar { folder: calendar_folder(), calendar: String::new(), group: String::new(), from, to, plain }];
        let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
        assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "{what}");
        assert_eq!(out.events[0].gone.iter().any(|said| said == "s"), gone, "{what}: {:?}", out.events[0].gone);
    }
}

/// A retry that ends without having read everything is turned down, and what it was told of a
/// series the request didn't know is kept all the same: listed as a series and then read as an
/// appointment outside the stretch, it leaves the first read's copy too (#3184 review).
#[test]
fn a_rejected_retry_retires_a_listed_series_the_request_did_not_know() {
    let item = |id: &str, year: u32, kind: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>{year}-10-14T09:00:00Z</t:Start><t:End>{year}-10-14T10:00:00Z</t:End><t:CalendarItemType>{kind}</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    // (The stretch lists `x`, which can't be read: the retry isn't whole, and brings no more.)
    let server = Script::new(&[
        view(&item("s", 2026, "RecurringMaster")),
        whole(&[Some(item("s", 2040, "Single"))]),
        view(&item("x", 2026, "Single")),
        whole(&[None]),
    ]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let mut run = test_run(&client, &server);
    let (from, to) = (0, 2_000_000_000);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from, to, ..Default::default() };
    let held = |id: &str| mailcraft_model::remote::RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a"), held("s")], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut =
        [crate::directory_run::CutCalendar { folder: calendar_folder(), calendar: String::new(), group: String::new(), from, to, plain: false }];
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut)) else { panic!("not read") };
    assert_eq!(out.events[0].gone, ["s"]);
    assert_eq!(out.events[0].events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a"]);
}

/// A series listed twice, whose first answer is an appointment outside the stretch and whose
/// second is the series, stands: its days stay linked to it, known before or not (#3184 review).
#[test]
fn a_series_whose_last_answer_is_the_series_keeps_its_days() {
    let item = |id: &str, year: u32, kind: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:UID>u</t:UID><t:Start>{year}-10-14T09:00:00Z</t:Start><t:End>{year}-10-14T10:00:00Z</t:End><t:CalendarItemType>{kind}</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let (master, day) = (item("s", 2026, "RecurringMaster"), item("d", 2026, "Occurrence"));
    for known in [vec![], vec!["s".to_owned()]] {
        let server = Script::new(&[
            view(&format!("{master}{master}")),
            whole(&[Some(item("s", 2040, "Single")), Some(master.clone())]),
            view(&day),
            whole(&[Some(day.clone())]),
        ]);
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
        let mut run = test_run(&client, &server);
        let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
        let Some(Ok(read)) = crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &known, &mut room)) else {
            panic!("not read")
        };
        assert!(read.gone.is_empty() && read.complete, "{known:?}: {:?}", read.gone);
        let events: Vec<(&str, &str)> = read.events.iter().map(|e| (e.id.as_str(), e.series.as_str())).collect();
        assert_eq!(events, [("s", ""), ("d", "s")], "{known:?}");
    }
}

/// A series this read holds that the stretch then answers as an appointment within it is no
/// series any more: its days stand on their own, whatever was said of it before (#3184 review).
#[test]
fn a_series_whose_last_answer_is_an_appointment_loses_its_days() {
    let item = |id: &str, key: &str, year: u32, kind: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="{key}"/><t:UID>u</t:UID><t:Start>{year}-10-14T09:00:00Z</t:Start><t:End>{year}-10-14T10:00:00Z</t:End><t:CalendarItemType>{kind}</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let (master, day) = (item("s", "k", 2026, "RecurringMaster"), item("d", "k", 2026, "Occurrence"));
    let (moved, single) = (item("s", "k", 2040, "Single"), item("s", "k2", 2026, "Single"));
    for first in [vec![Some(moved), Some(master.clone())], vec![Some(master.clone())]] {
        let listed = view(&master.repeat(first.len()));
        let server = Script::new(&[listed, whole(&first), view(&format!("{single}{day}")), whole(&[Some(single.clone()), Some(day.clone())])]);
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
        let mut run = test_run(&client, &server);
        let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
        let known = ["s".to_owned()];
        let Some(Ok(read)) = crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &known, &mut room)) else {
            panic!("not read")
        };
        let events: Vec<(&str, &str)> = read.events.iter().map(|e| (e.id.as_str(), e.series.as_str())).collect();
        assert_eq!(events, [("s", ""), ("d", "")]);
        assert!(read.events.iter().all(|e| e.kind == mailcraft_model::remote::RemoteEventKind::Single));
    }
}

/// However many series nobody asked about the listing names first, its word on one the older
/// read removed is told when the retry is stopped (#3184 review).
#[test]
fn a_listed_series_clears_its_removal_behind_thousands_of_others() {
    let master = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let page = |items: &str, last: bool| {
        response(
            "FindItem",
            &format!(
                r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="{last}"><t:Items>{items}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#
            ),
        )
    };
    let mut pages: VecDeque<String> = (0..51).map(|p| page(&(0..100).map(|n| master(&format!("o{p}-{n}"))).collect::<String>(), false)).collect();
    pages.push_back(page(&master("s"), true));
    let server = AfterAnswers401 { answers: Mutex::new(pages) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let (from, to) = (0, 2_000_000_000);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, from, to, ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { gone: vec!["s".to_owned()], ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult { events: vec![had], ..Default::default() };
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    let cut =
        [crate::directory_run::CutCalendar { folder: calendar_folder(), calendar: String::new(), group: String::new(), from, to, plain: false }];
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))));
    assert!(server.answers.lock().unwrap().is_empty(), "the whole listing was read");
    assert!(out.events[0].gone.is_empty(), "{:?}", out.events[0].gone);
}

/// A series this read holds that the stretch then answers as an appointment the room has no
/// place for comes back, so that the read brings one of the two, and its days stay with it
/// (#3184 review).
#[test]
fn a_series_that_comes_back_for_an_appointment_too_big_to_keep_has_its_days() {
    let item = |id: &str, key: &str, kind: &str, title: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="{key}"/><t:UID>u</t:UID><t:Subject>{title}</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>{kind}</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let (master, day) = (item("s", "k", "RecurringMaster", "S"), item("d", "k", "Occurrence", "S"));
    let single = item("s", "k2", "Single", &"S".repeat(200));
    let read = |second: &str, items: &[Option<String>], room: &mut crate::directory_run::EventsRoom| {
        let server = Script::new(&[view(&master), whole(&[Some(master.clone())]), view(second), whole(items)]);
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
        let mut run = test_run(&client, &server);
        crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &[], room)).unwrap().ok().unwrap()
    };
    // (Room for the series and its day, not for the longer appointment beside the day.)
    let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
    read(&day, &[Some(day.clone())], &mut room);
    let both = (1 << 20) - room.bytes;
    let mut room = crate::directory_run::EventsRoom::for_tests(4, both + 20);
    let read = read(&format!("{day}{single}"), &[Some(day.clone()), Some(single.clone())], &mut room);
    let events: Vec<(&str, &str, &str)> = read.events.iter().map(|e| (e.id.as_str(), e.change_key.as_str(), e.series.as_str())).collect();
    assert_eq!(events, [("s", "k", ""), ("d", "k", "s")]);
    assert!(!read.complete, "which it is waits for the next read");
}

/// A series that became an appointment while another's day runs out of room: the appointment
/// keeps its place, and the older series doesn't come back beside its day (#3184 review).
#[test]
fn a_cut_read_keeps_the_appointment_a_series_became() {
    let item = |id: &str, key: &str, uid: &str, kind: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="{key}"/><t:UID>{uid}</t:UID><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>{kind}</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let long = "t".repeat(60);
    let masters = [item("s", "k", "u", "RecurringMaster"), item(&long, "k", "v", "RecurringMaster")];
    let shown = [item("d", "k", "u", "Occurrence"), item("e", "k", "v", "Occurrence"), item("s", "k2", "u", "Single")];
    let read = |room: &mut crate::directory_run::EventsRoom| {
        let server =
            Script::new(&[view(&masters.concat()), whole(&masters.clone().map(Some)), view(&shown.concat()), whole(&shown.clone().map(Some))]);
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
        let mut run = test_run(&client, &server);
        let read = crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &[], room)).unwrap().ok().unwrap();
        read.events.into_iter().map(|e| (e.id, e.change_key, e.series)).collect::<Vec<_>>()
    };
    let mut room = crate::directory_run::EventsRoom::for_tests(8, 1 << 20);
    let own = |id: &str, key: &str, series: &str| (id.to_owned(), key.to_owned(), series.to_owned());
    assert_eq!(read(&mut room), [own(&long, "k", ""), own("s", "k2", ""), own("d", "k", ""), own("e", "k", &long)]);
    // (Room for all of it but the series id of the other series' day.)
    let mut room = crate::directory_run::EventsRoom::for_tests(8, (1 << 20) - room.bytes - 10);
    assert_eq!(read(&mut room), [own(&long, "k", ""), own("s", "k2", ""), own("d", "k", "")]);
}

/// A series the listing names that the request didn't know, read as an appointment outside the
/// stretch: the read says it is gone as a series, as the mailbox may hold it with no day in the
/// stretch. So it is where only the stretch's own read answers for it (#3184 review).
#[test]
fn a_listed_series_nobody_asked_about_that_changed_its_kind_is_told() {
    let item = |id: &str, year: u32, kind: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>{year}-10-14T09:00:00Z</t:Start><t:End>{year}-10-14T10:00:00Z</t:End><t:CalendarItemType>{kind}</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let (master, single) = (item("s", 2026, "RecurringMaster"), item("s", 2040, "Single"));
    let (shown, moved) = (item("a", 2026, "Single"), item("a", 2040, "Single"));
    for answers in [
        vec![view(&master), whole(&[Some(single.clone())]), view("")],
        vec![view(&master), whole(&[None]), view(&item("s", 2026, "Single")), whole(&[Some(single.clone())])],
        // (An appointment that was never listed as a series is no change of kind.)
        vec![view(""), view(&shown), whole(&[Some(moved)])],
    ] {
        let told = answers.len() != 3 || answers[0].contains("RecurringMaster");
        let server = Script::new(&answers);
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
        let mut run = test_run(&client, &server);
        let mut room = crate::directory_run::EventsRoom::for_tests(4, 1 << 20);
        let read = crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &[], &mut room)).unwrap().ok().unwrap();
        assert!(read.events.is_empty());
        assert_eq!(read.gone.iter().any(|id| id == "s"), told, "{:?}", read.gone);
        assert!(!read.gone.iter().any(|id| id == "a"), "{:?}", read.gone);
    }
}

/// A series twice in one batch, asked about by name or named by a listing that shifted: the first
/// row fails, the second answers a single outside the stretch, and the ask of its own for the first
/// then answers the series. That answer came last, so the series stands (CodeRabbit on #3243).
#[test]
fn a_rows_own_ask_is_newer_than_the_batch_it_failed_in() {
    let row = |key: &str, kind: &str, day: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="{key}"/><t:UID>uid-1</t:UID><t:Start>{day}T09:00:00Z</t:Start><t:End>{day}T10:00:00Z</t:End><t:CalendarItemType>{kind}</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let series = |key: &str| row(key, "RecurringMaster", "2026-10-14");
    let twice = format!("{}{}", series("k1"), series("k1"));
    for (listed, known) in [(String::new(), vec!["s-1".to_owned(), "s-1".to_owned()]), (twice, Vec::new())] {
        let server = Script::new(&[view(&listed), whole(&[None, Some(row("k2", "Single", "2036-01-02"))]), whole(&[Some(series("k3"))]), view("")]);
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
        let mut run = test_run(&client, &server);
        let mut room = crate::directory_run::EventsRoom::for_tests(8, 1 << 20);
        let Some(Ok(read)) = crate::standin::block_on(run.read_events(&calendar_folder(), "", 0, 2_000_000_000, false, &known, &mut room)) else {
            panic!("not read")
        };
        assert!(read.gone.is_empty(), "the older row takes nothing away: {:?}", read.gone);
        let kept: Vec<(&str, &str)> = read.events.iter().map(|e| (e.id.as_str(), e.change_key.as_str())).collect();
        assert_eq!(kept, [("s-1", "k3")], "the series rides as its own ask answered it");
    }
}

/// The series listing of a retry still names a series the cut read had found gone, and the
/// series' own ask then answers "not found" before a 401 stops the retry: that answer is newer
/// than the listing, so the removal stays (#3243 review).
#[test]
fn a_stopped_retry_keeps_the_removal_a_listed_series_own_ask_confirms() {
    use mailcraft_model::remote::RemoteEvent;
    let master = |id: &str| {
        format!(
            r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Subject>{id}</t:Subject><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>"#
        )
    };
    let answers = vec![view(&format!("{}{}", master("s"), master("t"))), whole(&[None, None]), whole(&[None])];
    let server = AfterAnswers401 { answers: Mutex::new(answers.into_iter().collect()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut run = crate::run::Run {
        client: &client,
        exchange: &server,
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
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        answered: false,
        waits: 0,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        from: 0,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk { calendar: String::new(), series: vec!["s".to_owned()], ..Default::default() }],
        ..Default::default()
    };
    let held = |id: &str| RemoteEvent { id: id.to_owned(), ..Default::default() };
    let had = mailcraft_model::remote::EventsDownload { events: vec![held("a")], gone: vec!["s".to_owned()], ..Default::default() };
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
    let stopped = crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut room, &cut));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the 401 stops the run");
    assert!(server.answers.lock().unwrap().is_empty(), "every answer was asked for");
    assert_eq!(out.events[0].gone, ["s"], "the removal stays");
}
