// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a calendar run makes of an upload and of what a server answers.

use std::future::{Future, ready};
use std::sync::Mutex;

use mailcraft_model::Importance;
use mailcraft_model::remote::{EventChangeKind, EventFields, EventOp, EventTime, RemoteContact};

use super::*;

struct RefusedUpdate;

impl crate::http::HttpExchange for RefusedUpdate {
    fn exchange(&self, request: &crate::http::HttpRequest) -> impl Future<Output = Result<crate::http::HttpResponse, crate::http::TransportError>> {
        assert!(String::from_utf8_lossy(request.body()).contains("<m:UpdateItem"));
        let body = crate::standin::response(
            "UpdateItem",
            r#"<m:UpdateItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:UpdateItemResponseMessage>"#,
        );
        ready(Ok(crate::http::HttpResponse::new(200, body.into_bytes())))
    }
}

#[test]
fn an_event_update_refused_inside_http_success_is_denied() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        changes: Some(mailcraft_model::remote::EventsUpload {
            ops: vec![EventOp {
                kind: EventChangeKind::Update,
                remote: "event-id".into(),
                change_key: "key-1".into(),
                fields: EventFields { title: Some("New title".into()), ..Default::default() },
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &RefusedUpdate, &request, &cancel, &mut |_| true)).unwrap();
    assert_eq!(result.uploaded.unwrap().outcomes[0].result, EventResult::Denied);
}

#[test]
fn an_event_to_make_has_the_fields_it_was_sent_with() {
    let op = EventOp {
        kind: EventChangeKind::Create,
        fields: EventFields {
            title: Some("Lunch".into()),
            time: Some(EventTime { start: 1_800, end: 3_600, all_day: false }),
            importance: Some(Importance::High),
            ..Default::default()
        },
        ..Default::default()
    };
    let event = event_from_fields(&op);
    assert_eq!(event.title, "Lunch");
    assert_eq!((event.start, event.end), (1_800, 3_600));
    assert_eq!(event.importance, Importance::High);
    assert!(!event.all_day);
}

#[test]
fn a_stand_in_answers_a_directory_read() {
    let standin = crate::standin::StandIn::new();
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: true,
        from: 1,
        to: 2_000_000_000,
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &standin, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.errors.is_empty(), "{}", result.errors.join("; "));
    assert!(!result.auth_refused);
}

/// The stand-in, with every request it was asked written down.
struct Logged {
    standin: crate::standin::StandIn,
    bodies: Mutex<Vec<String>>,
}

impl crate::http::HttpExchange for Logged {
    fn exchange(&self, request: &crate::http::HttpRequest) -> impl Future<Output = Result<crate::http::HttpResponse, crate::http::TransportError>> {
        self.bodies.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(String::from_utf8_lossy(request.body()).into_owned());
        self.standin.exchange(request)
    }
}

/// A read of the calendar alone (#1274) asks for the calendars and nothing else, and sends nothing.
#[test]
fn a_calendar_read_asks_for_the_calendars_alone() {
    let logged = Logged { standin: crate::standin::StandIn::new(), bodies: Mutex::new(Vec::new()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: true,
        from: 1_791_000_000,
        to: 1_793_000_000,
        background: true,
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &logged, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.errors.is_empty(), "{}", result.errors.join("; "));
    assert!(result.calendars.is_some());
    assert!(result.events.iter().all(|download| (download.from, download.to) == (request.from, request.to)));
    let bodies = logged.bodies.lock().unwrap().clone();
    assert!(bodies.iter().any(|body| body.contains("\"calendar\"")), "{bodies:?}");
    assert!(bodies.iter().all(|body| !body.contains("CreateItem") && !body.contains("UpdateItem") && !body.contains("DeleteItem")));
}

struct TruncatedCalendar(crate::standin::StandIn);

impl crate::http::HttpExchange for TruncatedCalendar {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        let item = |id: &str, start: &str, end: &str| {
            format!(r#"<t:CalendarItem><t:ItemId Id="{id}" /><t:Start>{start}</t:Start><t:End>{end}</t:End></t:CalendarItem>"#)
        };
        // Each item read whole, in the order asked.
        if body.contains("<m:GetItem") {
            let messages: String = ["long", "short"]
                .into_iter()
                .filter(|id| body.contains(&format!(r#"Id="{id}""#)))
                .map(|id| {
                    let whole = if id == "long" {
                        item("long", "2026-11-01T00:00:00Z", "2026-11-03T00:00:00Z")
                    } else {
                        item("short", "2026-11-02T12:00:00Z", "2026-11-02T13:00:00Z")
                    };
                    format!(r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{whole}</m:Items></m:GetItemResponseMessage>"#)
                })
                .collect();
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()));
        }
        if !body.contains("<m:CalendarView") {
            return self.0.exchange(request).await;
        }
        let first = body.contains("StartDate=\"2026-11-01T00:00:00Z\"");
        let second = body.contains("EndDate=\"2026-11-03T00:00:00Z\"");
        let last = !(first && second);
        let mut items = item("long", "2026-11-01T00:00:00Z", "2026-11-03T00:00:00Z");
        if second && last {
            items.push_str(&item("short", "2026-11-02T12:00:00Z", "2026-11-02T13:00:00Z"));
        }
        let reply = crate::standin::response(
            "FindItem",
            &format!(
                r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="{last}"><t:Items>{items}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#
            ),
        );
        Ok(crate::http::HttpResponse::new(200, reply.into_bytes()))
    }
}

#[test]
fn an_overlapping_long_event_does_not_hide_the_next_appointment() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = TruncatedCalendar(crate::standin::StandIn::new());
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        calendars: true,
        from: mailcraft_time::iso_to_timestamp("2026-11-01T00:00:00Z", 0).unwrap(),
        to: mailcraft_time::iso_to_timestamp("2026-11-03T00:00:00Z", 0).unwrap(),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let main = result.events.iter().find(|d| d.calendar.is_empty()).unwrap();
    assert!(main.complete);
    assert_eq!(main.events.iter().filter(|e| e.id == "long").count(), 1);
    assert!(main.events.iter().any(|e| e.id == "short"));
}

/// The stand-in an appointment turns recurring in: the listing still names it single, the view
/// read brings it back a series master.
struct TurnedSeries(crate::standin::StandIn);

impl crate::http::HttpExchange for TurnedSeries {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        if body.contains("<m:GetItem") {
            let whole = r#"<t:CalendarItem><t:ItemId Id="e-1" ChangeKey="k-2"/><t:CalendarItemType>RecurringMaster</t:CalendarItemType>\
             <t:Start>2026-11-02T10:00:00Z</t:Start><t:End>2026-11-02T11:00:00Z</t:End>\
             <t:Recurrence><t:DailyRecurrence><t:DaysInterval>1</t:DaysInterval></t:DailyRecurrence><t:NoEndRecurrence/></t:Recurrence></t:CalendarItem>"#;
            let messages = format!(
                r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{whole}</m:Items></m:GetItemResponseMessage>"#
            );
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()));
        }
        if body.contains("<m:FindItem") && body.contains("000100") {
            // (000100 is this stand-in's Calendar folder id.)
            let items = if body.contains("<m:CalendarView") {
                // The view names the series' master by now.
                r#"<t:CalendarItem><t:ItemId Id="e-1" ChangeKey="k-2"/></t:CalendarItem>"#
            } else {
                // The listing was taken before it turned.
                r#"<t:CalendarItem><t:ItemId Id="e-1" ChangeKey="k-1"/><t:Start>2026-11-02T10:00:00Z</t:Start><t:End>2026-11-02T11:00:00Z</t:End></t:CalendarItem>"#
            };
            let reply = crate::standin::response(
                "FindItem",
                &format!(
                    r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="true"><t:Items>{items}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#
                ),
            );
            return Ok(crate::http::HttpResponse::new(200, reply.into_bytes()));
        }
        self.0.exchange(request).await
    }
}

/// A master that came in between the listing and the view is no part of this download — and
/// dropping it whole may not leave the download complete, or the merge would take the
/// appointment for gone (#1365 review).
#[test]
fn a_master_the_listing_missed_leaves_the_download_incomplete() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = TurnedSeries(crate::standin::StandIn::new());
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        calendars: true,
        from: mailcraft_time::iso_to_timestamp("2026-11-01T00:00:00Z", 0).unwrap(),
        to: mailcraft_time::iso_to_timestamp("2026-11-03T00:00:00Z", 0).unwrap(),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.errors.is_empty(), "{}", result.errors.join("; "));
    let main = result.events.iter().find(|d| d.calendar.is_empty()).expect("the calendar was read");
    assert!(!main.complete, "a master the listing missed would make the merge delete — the download stays incomplete");
    assert!(!main.events.iter().any(|e| e.kind == RemoteEventKind::SeriesMaster), "the master is still the listing's to bring");
}

/// The stand-in, with every request about the calendar refused.
struct CalendarRefused(crate::standin::StandIn);

impl crate::http::HttpExchange for CalendarRefused {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        if !body.contains("Id=\"calendar\"") {
            return self.0.exchange(request).await;
        }
        let operation = ["GetFolder", "FindFolder", "FindItem"].into_iter().find(|op| body.contains(&format!("<m:{op}"))).unwrap_or("GetFolder");
        let reply = crate::standin::response(
            operation,
            &format!(
                r#"<m:{operation}ResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorInvalidRequest</m:ResponseCode></m:{operation}ResponseMessage>"#
            ),
        );
        Ok(crate::http::HttpResponse::new(200, reply.into_bytes()))
    }
}

/// A calendar part that fails leaves the mail run whole, and its lines with the calendar's piece
/// (CodeRabbit on #962): a mail run is never held up by the calendar, and a calendar stretch that
/// wasn't read is not taken for read.
#[test]
fn a_calendar_part_that_fails_leaves_the_mail_run_whole() {
    let exchange = CalendarRefused(crate::standin::StandIn::new());
    let client = crate::Client::new("https://mail.example.org/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsMailRequest {
        email: "ada@example.org".into(),
        url: "https://mail.example.org/EWS/Exchange.asmx".into(),
        list_folders: true,
        directory: Some(Box::new(mailcraft_model::sync::EwsDirectoryRequest {
            account: 1,
            email: "ada@example.org".into(),
            calendars: true,
            from: 1_791_000_000,
            to: 1_793_000_000,
            ..Default::default()
        })),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut pieces = Vec::new();
    crate::standin::block_on(crate::sync_mail(&client, &exchange, &request, &cancel, &mut |_| true, &mut |piece| pieces.push(piece))).unwrap();
    let calendar = pieces.iter().find_map(|piece| piece.directory.as_deref()).unwrap();
    assert!(!calendar.errors.is_empty() && !calendar.whole());
    let mail = pieces.last().unwrap();
    assert!(mail.whole && mail.errors.is_empty(), "{:?}", mail.errors);
}

/// Ask the stand-in `operation`: its answer, as text.
fn ask_standin(operation: &Element) -> String {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = client.request(operation).unwrap();
    let answer = crate::standin::block_on(crate::http::HttpExchange::exchange(&crate::standin::StandIn::new(), &request)).unwrap().unwrap();
    String::from_utf8_lossy(answer.body()).into_owned()
}

/// The stand-in pages a folder listing as a server does (CodeRabbit on #962): a page that
/// doesn't reach the end says so, and where the next one starts.
#[test]
fn the_stand_in_says_when_a_folder_listing_goes_on() {
    let first = ask_standin(&FindFolder::new(DistinguishedFolder::MessageRoot, true, 0, 1).element());
    assert!(first.contains(r#"IndexedPagingOffset="1""#) && first.contains(r#"IncludesLastItemInRange="false""#), "{first}");
    let all = ask_standin(&FindFolder::new(DistinguishedFolder::MessageRoot, true, 0, 1000).element());
    assert!(all.contains(r#"IncludesLastItemInRange="true""#), "{all}");
}

/// The stand-in refuses a `FindItem` that names no folder (CodeRabbit on #962), as a server would.
#[test]
fn the_stand_in_refuses_a_find_without_its_folder() {
    let shape = Element::new("m:ItemShape").child(Element::new("t:BaseShape").text("IdOnly"));
    let view = Element::new("m:IndexedPageItemView").attr("MaxEntriesReturned", "10").attr("Offset", "0").attr("BasePoint", "Beginning");
    let answer = ask_standin(&Element::new("m:FindItem").attr("Traversal", "Shallow").child(shape).child(view));
    assert!(answer.contains("ErrorInvalidRequest") || answer.contains("ErrorSchemaValidation"), "{answer}");
    assert!(!answer.contains("NoError"), "{answer}");
}

/// A deep listing under a folder gives what lies under it, not its siblings (CodeRabbit on #962).
#[test]
fn the_stand_in_lists_only_what_lies_under_the_folder() {
    let deep = ask_standin(&FindFolder::new(DistinguishedFolder::Calendar, true, 0, 1000).element());
    assert!(deep.contains("NoError") && !deep.contains("<t:DisplayName>Inbox</t:DisplayName>"), "{deep}");
    let all = ask_standin(&FindFolder::new(DistinguishedFolder::MessageRoot, true, 0, 1000).element());
    assert!(all.contains("<t:DisplayName>Inbox</t:DisplayName>"), "{all}");
}

/// A stand-in that answers the address books as well: one contact in the main contacts folder, a
/// made one answered with its new id, a deletion acknowledged — and it remembers every `UpdateItem`
/// that reaches the server.
struct WithContacts {
    stand_in: crate::standin::StandIn,
    updates: Mutex<Vec<String>>,
}

impl WithContacts {
    fn new() -> WithContacts {
        WithContacts { stand_in: crate::standin::StandIn::new(), updates: Mutex::new(Vec::new()) }
    }
}

impl crate::http::HttpExchange for WithContacts {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        let reply =
            |operation: &str, message: &str| Ok(crate::http::HttpResponse::new(200, crate::standin::response(operation, message).into_bytes()));
        if body.contains("<m:CreateItem") {
            return reply(
                "CreateItem",
                r#"<m:CreateItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="made-1" ChangeKey="mk-1"/></t:Contact></m:Items></m:CreateItemResponseMessage>"#,
            );
        }
        if body.contains("<m:UpdateItem") {
            self.updates.lock().unwrap().push(body.into_owned());
            return reply(
                "UpdateItem",
                r#"<m:UpdateItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-2" ChangeKey="k-2"/></t:Contact></m:Items></m:UpdateItemResponseMessage>"#,
            );
        }
        if body.contains("<m:DeleteItem") {
            return reply(
                "DeleteItem",
                r#"<m:DeleteItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode></m:DeleteItemResponseMessage>"#,
            );
        }
        if body.contains("<m:GetItem") {
            return reply(
                "GetItem",
                r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-1" ChangeKey="k-1"/><t:DisplayName>Grace Hopper</t:DisplayName><t:CompanyName>Navy</t:CompanyName></t:Contact></m:Items></m:GetItemResponseMessage>"#,
            );
        }
        if body.contains("<m:FindItem") && !body.contains("<m:CalendarView") {
            assert!(body.contains("<m:ParentFolderIds><t:FolderId Id="), "the run asks the contacts folder by its id: {body}");
            return reply(
                "FindItem",
                r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="true" TotalItemsInView="1"><t:Items><t:Contact><t:ItemId Id="c-1" ChangeKey="k-1"/></t:Contact></t:Items></m:RootFolder></m:FindItemResponseMessage>"#,
            );
        }
        self.stand_in.exchange(request).await
    }
}

/// A create whose answer was lost may well have been made: it comes back unnamed, which the
/// engine lets a whole read settle — it is never sent again on its own.
#[test]
fn a_contact_create_whose_answer_was_lost_waits_for_a_read() {
    use mailcraft_model::contact_sync::{ContactChangeKind, ContactOp, ContactResult, ContactsUpload};
    struct LostCreate(crate::standin::StandIn);
    impl crate::http::HttpExchange for LostCreate {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            if String::from_utf8_lossy(request.body()).contains("<m:CreateItem") {
                return Err(crate::http::TransportError::TimedOut);
            }
            self.0.exchange(request).await
        }
    }
    let exchange = LostCreate(crate::standin::StandIn::new());
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        contact_changes: Some(ContactsUpload {
            account: 1,
            email: "ada@example.org".into(),
            ops: vec![ContactOp {
                kind: ContactChangeKind::Create,
                contact: 7,
                values: RemoteContact { display_name: "Grace Hopper".into(), ..Default::default() },
                ..Default::default()
            }],
        }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &exchange, &request, &cancel, &mut |_| true)).unwrap();
    let outcomes = &result.contacts_uploaded.expect("the change was answered").outcomes;
    assert_eq!(outcomes[0].result, ContactResult::Done, "the answer was lost: the server may have it");
    assert!(outcomes[0].remote.is_empty(), "unnamed: a read settles it");
}

/// What one run may hold of contacts is bounded: once the notes of what it read spend the
/// run's budget, the folder is not taken as whole — an unread rest removes nothing here.
#[test]
fn a_run_reads_no_more_contact_notes_than_one_run_may_hold() {
    struct BigNotes(crate::standin::StandIn);
    impl crate::http::HttpExchange for BigNotes {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body());
            let reply =
                |operation: &str, message: &str| Ok(crate::http::HttpResponse::new(200, crate::standin::response(operation, message).into_bytes()));
            if body.contains("<m:GetItem") {
                // One response message per contact asked for, as a server answers: the reader
                // takes one contact from each message.
                let messages: String = (1..=500)
                    .filter(|n| body.contains(&format!(r#"Id="c-{n}""#)))
                    .map(|n| format!(r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-{n}" ChangeKey="k-{n}"/><t:DisplayName>Big {n}</t:DisplayName><t:Body BodyType="Text">{}</t:Body></t:Contact></m:Items></m:GetItemResponseMessage>"#, "x".repeat(100_000)))
                    .collect();
                return reply("GetItem", &messages);
            }
            if body.contains("<m:FindItem") && !body.contains("<m:CalendarView") {
                let ids: String = (1..=500).map(|n| format!(r#"<t:Contact><t:ItemId Id="c-{n}" ChangeKey="k-{n}"/></t:Contact>"#)).collect();
                return reply(
                    "FindItem",
                    &format!(
                        r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="true"><t:Items>{ids}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#
                    ),
                );
            }
            self.0.exchange(request).await
        }
    }
    let exchange = BigNotes(crate::standin::StandIn::new());
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        calendars: false,
        contacts: true,
        read_at: 1,
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &exchange, &request, &cancel, &mut |_| true)).unwrap();
    let list = result
        .contacts
        .iter()
        .find(|list| !list.contacts.is_empty() || list.folder.as_ref().is_some_and(|f| f.name == "Contacts"))
        .expect("the contacts folder was read");
    assert!(list.contacts.len() >= 250, "whole batches were read before the budget spent: {}", list.contacts.len());
    assert!(list.contacts.len() < 500, "the run stopped at its budget, not at the server's list: {}", list.contacts.len());
    assert!(!list.complete, "what it didn't read is not taken for read");
    // Every contact it kept is whole of itself: the budget stops reads, it doesn't cut them.
    assert!(list.contacts.iter().all(|c| c.notes.chars().all(|x| x == 'x')), "kept contacts are complete");
}

/// The budget counts everything kept of a contact, not its notes alone: full dictionaries spend
/// it too, so a server can't make one run hold them without end.
#[test]
fn a_run_counts_full_dictionaries_against_its_budget() {
    const LISTED: usize = 300;
    struct BigDictionaries(crate::standin::StandIn);
    impl crate::http::HttpExchange for BigDictionaries {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body());
            let reply =
                |operation: &str, message: &str| Ok(crate::http::HttpResponse::new(200, crate::standin::response(operation, message).into_bytes()));
            if body.contains("<m:GetItem") {
                let long = "x".repeat(500);
                let entries: String = (0..50).map(|k| format!(r#"<t:Entry Key="k{k}">{long}</t:Entry>"#)).collect();
                let addresses: String = (0..50)
                    .map(|_| format!(r#"<t:Entry Key="Home"><t:Street>{long}</t:Street><t:City>{long}</t:City><t:State>{long}</t:State></t:Entry>"#))
                    .collect();
                let messages: String = (1..=LISTED)
                    .filter(|n| body.contains(&format!(r#"Id="c-{n}""#)))
                    .map(|n| format!(r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-{n}" ChangeKey="k-{n}"/><t:EmailAddresses>{entries}</t:EmailAddresses><t:PhoneNumbers>{entries}</t:PhoneNumbers><t:PhysicalAddresses>{addresses}</t:PhysicalAddresses></t:Contact></m:Items></m:GetItemResponseMessage>"#))
                    .collect();
                return reply("GetItem", &messages);
            }
            if body.contains("<m:FindItem") && !body.contains("<m:CalendarView") {
                let ids: String = (1..=LISTED).map(|n| format!(r#"<t:Contact><t:ItemId Id="c-{n}" ChangeKey="k-{n}"/></t:Contact>"#)).collect();
                return reply(
                    "FindItem",
                    &format!(
                        r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="true"><t:Items>{ids}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#
                    ),
                );
            }
            self.0.exchange(request).await
        }
    }
    let exchange = BigDictionaries(crate::standin::StandIn::new());
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        calendars: false,
        contacts: true,
        read_at: 1,
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &exchange, &request, &cancel, &mut |_| true)).unwrap();
    let list = result.contacts.iter().find(|list| !list.contacts.is_empty()).expect("the contacts folder was read");
    assert!(list.contacts.len() < LISTED, "the dictionaries spent the budget: {}", list.contacts.len());
    assert!(!list.complete, "what it didn't read is not taken for read");
    let held: usize = list
        .contacts
        .iter()
        .flat_map(|c| {
            c.emails.iter().chain(&c.phones).map(|e| e.value.len()).chain(c.addresses.iter().map(|a| a.street.len() + a.city.len() + a.region.len()))
        })
        .sum();
    assert!(held <= 32 * 1024 * 1024, "{held}");
}

/// A stand-in's answer whose view counts `more` than it did, for what a test puts in beside.
fn counting_more(answer: &str, more: u32) -> String {
    let (before, after) = answer.split_once("TotalItemsInView=\"").unwrap();
    let (count, after) = after.split_once('"').unwrap();
    format!("{before}TotalItemsInView=\"{}\"{after}", count.parse::<u32>().unwrap() + more)
}

/// A run that listed the address books whole carries the whole set along — a book whose
/// contacts couldn't be read is still listed — so the merge can tell what the server dropped;
/// a listing that didn't come whole says nothing.
#[test]
fn a_run_carries_the_whole_set_of_address_books() {
    struct TwoBooks {
        stand_in: crate::standin::StandIn,
        last: &'static str,
    }
    impl crate::http::HttpExchange for TwoBooks {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body());
            if body.contains("<m:FindFolder") && body.contains(r#"Id="msgfolderroot""#) {
                let reply = self.stand_in.exchange(request).await?;
                let text = String::from_utf8_lossy(reply.body()).into_owned();
                // (A second book the stand-in doesn't itself hold: its item listing will fail.)
                let extra = r#"<t:ContactsFolder><t:FolderId Id="ab-2" ChangeKey="k-9"/><t:DisplayName>Second</t:DisplayName><t:FolderClass>IPF.Contact</t:FolderClass></t:ContactsFolder>"#;
                let text = text.replace("<t:Folders/>", "<t:Folders></t:Folders>");
                if let Some(at) = text.find("</t:Folders>") {
                    let mut text = format!("{}{extra}{}", &text[..at], &text[at..]);
                    text = counting_more(&text, 1);
                    if self.last == "false" {
                        text = text.replace("IncludesLastItemInRange=\"true\"", "IncludesLastItemInRange=\"false\"");
                    }
                    return Ok(crate::http::HttpResponse::new(200, text.into_bytes()));
                }
                return Ok(reply);
            }
            if body.contains("<m:FindItem") && body.contains(r#"Id="ab-2""#) {
                // (The second book isn't one the stand-in holds: its item listing fails.)
                return Ok(crate::http::HttpResponse::new(
                    200,
                    crate::standin::response(
                        "FindItem",
                        r#"<m:FindItemResponseMessage ResponseClass="Error"><m:MessageText>The folder is gone.</m:MessageText><m:ResponseCode>ErrorNonExistentFolder</m:ResponseCode><m:DescriptiveLinkKey>0</m:DescriptiveLinkKey></m:FindItemResponseMessage>"#,
                    )
                    .into_bytes(),
                ));
            }
            self.stand_in.exchange(request).await
        }
    }
    let read = |last: &'static str| {
        let exchange = TwoBooks { stand_in: crate::standin::StandIn::new(), last };
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
        let request = mailcraft_model::sync::EwsDirectoryRequest {
            account: 1,
            email: "ada@example.org".into(),
            calendars: false,
            contacts: true,
            read_at: 1,
            ..Default::default()
        };
        let cancel = std::sync::atomic::AtomicBool::new(false);
        crate::standin::block_on(sync_directory(&client, &exchange, &request, &cancel, &mut |_| true))
    };
    let result = read("true").unwrap();
    let listed = &result.contact_listed;
    assert_eq!(listed.len(), 1, "one owner's books were listed whole");
    assert_eq!(listed[0].books.len(), 2, "both books: {:?}", listed[0].books);
    assert!(listed[0].books.iter().any(|b| b.is_empty()), "the main book by the empty id: {:?}", listed[0].books);
    assert!(listed[0].books.iter().any(|b| b == "ab-2"), "a book whose items couldn't be read is still listed: {:?}", listed[0].books);
    assert!(result.errors.iter().any(|e| e.contains("a folder")), "the failed book read is said: {:?}", result.errors);
    let result = read("false").unwrap();
    assert!(result.contact_listed.is_empty(), "a listing that didn't come whole says nothing about books");
}

/// A connection that died on a create may have died after the request went out: the create is
/// taken like a lost answer — unnamed, waiting for a read — and never sent again on its own.
/// One the run stopped before was never sent at all: it stays queued and tries again.
#[test]
fn a_contact_create_the_connection_died_on_waits_for_a_read() {
    use mailcraft_model::contact_sync::{ContactChangeKind, ContactOp, ContactResult, ContactsUpload};
    struct Dropped(crate::standin::StandIn);
    impl crate::http::HttpExchange for Dropped {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            if String::from_utf8_lossy(request.body()).contains("<m:CreateItem") {
                return Err(crate::http::TransportError::Unreachable);
            }
            self.0.exchange(request).await
        }
    }
    let exchange = Dropped(crate::standin::StandIn::new());
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        contact_changes: Some(ContactsUpload {
            account: 1,
            email: "ada@example.org".into(),
            ops: vec![
                ContactOp {
                    kind: ContactChangeKind::Create,
                    contact: 7,
                    values: RemoteContact { display_name: "Grace Hopper".into(), ..Default::default() },
                    ..Default::default()
                },
                // (Asked second, after the run stopped: never sent, so it waits in the queue —
                // the unnamed wait is only for a create that was actually asked.)
                ContactOp {
                    kind: ContactChangeKind::Create,
                    contact: 8,
                    values: RemoteContact { display_name: "Alan Turing".into(), ..Default::default() },
                    ..Default::default()
                },
            ],
        }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &exchange, &request, &cancel, &mut |_| true)).unwrap();
    let outcomes = &result.contacts_uploaded.expect("the changes were answered").outcomes;
    assert_eq!(outcomes[0].result, ContactResult::Done, "the server may have made it: not retried on its own");
    assert!(outcomes[0].remote.is_empty(), "unnamed: a read settles it");
    assert_eq!(outcomes[1].result, ContactResult::Failed, "never sent: it tries again with the next run");
}

/// A Send/Receive's address-book part: the folder comes with its name and whether it may be
/// written, the contact with the id the server gave it, and the read carries the moment the run
/// made it (a create that waits for an answer is only lost after a read made later).
#[test]
fn the_address_books_come_down_with_their_folder_and_the_moment_they_were_read() {
    let exchange = WithContacts::new();
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: false,
        contacts: true,
        read_at: 1_800_000_000,
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &exchange, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let list = &result.contacts[0];
    assert!(list.complete, "one page said it was the last");
    assert_eq!(list.read_at, 1_800_000_000);
    assert_eq!(list.contacts.len(), 1);
    assert_eq!((list.contacts[0].id.as_str(), list.contacts[0].change_key.as_str()), ("c-1", "k-1"));
    assert_eq!(list.contacts[0].display_name, "Grace Hopper");
    let folder = list.folder.as_ref().expect("the folder the contact came from");
    assert_eq!(folder.id, "", "the main contacts folder is named by nothing");
    assert_eq!(folder.name, "Contacts");
    assert!(folder.writable);
}

/// Contact changes go up: a made one is answered with the id the server gave it; a change that
/// cannot name the server's version is refused here and never reaches the server — never write
/// blind; a deletion with its version is acknowledged.
#[test]
fn contact_changes_go_up_and_a_change_without_a_version_never_reaches_the_server() {
    use mailcraft_model::contact_sync::{ContactChangeKind, ContactOp, ContactResult, ContactsUpload};
    let op = |kind: ContactChangeKind, contact: u64, remote: &str, change_key: &str| ContactOp {
        kind,
        contact,
        remote: remote.into(),
        values: RemoteContact { change_key: change_key.into(), display_name: "Grace Hopper".into(), ..Default::default() },
        ..Default::default()
    };
    let exchange = WithContacts::new();
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        contact_changes: Some(ContactsUpload {
            account: 1,
            email: "ada@example.org".into(),
            ops: vec![
                op(ContactChangeKind::Create, 7, "", ""),
                op(ContactChangeKind::Change, 8, "c-2", ""),
                op(ContactChangeKind::Delete, 9, "c-3", "k-3"),
            ],
        }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &exchange, &request, &cancel, &mut |_| true)).unwrap();
    let outcomes = &result.contacts_uploaded.expect("the changes were answered").outcomes;
    assert_eq!(outcomes.len(), 3);
    assert_eq!(outcomes[0].result, ContactResult::Done);
    assert_eq!((outcomes[0].remote.as_str(), outcomes[0].change_key.as_str()), ("made-1", "mk-1"));
    assert_eq!(outcomes[1].result, ContactResult::Refused, "no version to name: never written blind");
    assert!(!outcomes[1].error.is_empty(), "{:?}", outcomes[1]);
    assert_eq!(outcomes[2].result, ContactResult::Done);
    assert_eq!(outcomes[2].remote, "", "a deleted contact has no id left");
    assert!(exchange.updates.lock().unwrap().is_empty(), "a change without a version never reaches the server");
}

/// What one run may hold of events is bounded across its calendars (#2411): once the notes of
/// what it read spend the run's budget, the rest is not read, and nothing that wasn't read whole
/// is taken as whole — a budget-cut run removes nothing here, neither events nor calendars.
#[test]
fn a_run_reads_no_more_calendar_notes_than_one_run_may_hold_and_deletes_nothing() {
    const CALENDARS: [&str; 3] = ["calendar", "cal-2", "cal-3"];
    const LISTED: usize = 512;
    struct BigCalendars(crate::standin::StandIn);
    impl crate::http::HttpExchange for BigCalendars {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body());
            let reply =
                |operation: &str, message: &str| Ok(crate::http::HttpResponse::new(200, crate::standin::response(operation, message).into_bytes()));
            let item = |id: &str, more: &str| {
                format!(
                    r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k"/><t:Start>2026-10-10T10:00:00Z</t:Start><t:End>2026-10-10T11:00:00Z</t:End>{more}</t:CalendarItem>"#
                )
            };
            if body.contains("<m:FindFolder") && body.contains(r#"Id="msgfolderroot""#) {
                let text = String::from_utf8_lossy(self.0.exchange(request).await?.body()).replace("<t:Folders/>", "<t:Folders></t:Folders>");
                let extra: String = CALENDARS[1..]
                    .iter()
                    .map(|id| format!(r#"<t:CalendarFolder><t:FolderId Id="{id}" ChangeKey="k"/><t:DisplayName>{id}</t:DisplayName><t:FolderClass>IPF.Appointment</t:FolderClass></t:CalendarFolder>"#))
                    .collect();
                let text = counting_more(&text.replacen("</t:Folders>", &format!("{extra}</t:Folders>"), 1), 2);
                return Ok(crate::http::HttpResponse::new(200, text.into_bytes()));
            }
            if body.contains("<m:GetItem") {
                let notes = format!(r#"<t:Body BodyType="Text">{}</t:Body>"#, "x".repeat(100_000));
                let messages: String = CALENDARS
                    .iter()
                    .flat_map(|calendar| (1..=LISTED).map(move |n| format!("{calendar}-{n}")))
                    .filter(|id| body.contains(&format!(r#"Id="{id}""#)))
                    .map(|id| format!(r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{}</m:Items></m:GetItemResponseMessage>"#, item(&id, &notes)))
                    .collect();
                return reply("GetItem", &messages);
            }
            if body.contains("<m:FindItem") {
                // The series listing has none; the view lists the whole calendar in one page.
                // (The main calendar is asked for by the stand-in's own id: whatever isn't another.)
                let calendar = CALENDARS[1..].iter().find(|id| body.contains(&format!(r#"Id="{id}""#))).unwrap_or(&CALENDARS[0]);
                let items: String = if body.contains("<m:CalendarView") {
                    (1..=LISTED).map(|n| item(&format!("{calendar}-{n}"), "")).collect()
                } else {
                    String::new()
                };
                return reply(
                    "FindItem",
                    &format!(
                        r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="true"><t:Items>{items}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#
                    ),
                );
            }
            self.0.exchange(request).await
        }
    }
    let exchange = BigCalendars(crate::standin::StandIn::new());
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        calendars: true,
        from: 1_791_000_000,
        to: 1_793_000_000,
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &exchange, &request, &cancel, &mut |_| true)).unwrap();
    let list = result.calendars.as_ref().expect("the calendars were listed");
    assert_eq!(list.calendars.len(), CALENDARS.len(), "listed is listed, read or not: {:?}", list.calendars);
    assert!(!list.complete, "a budget-cut run takes no calendar for gone");
    let kept: usize = result.events.iter().map(|d| d.events.len()).sum();
    assert!(kept >= LISTED, "whole batches were read before the budget spent: {kept}");
    assert!(kept < CALENDARS.len() * LISTED, "the run stopped at its budget, not at the server's list: {kept}");
    // Nothing missing from a download is taken for deleted unless the download is whole.
    assert!(
        result.events.iter().all(|d| d.events.len() == LISTED || !d.complete),
        "a cut read is never whole: {:?}",
        result.events.iter().map(|d| (&d.calendar, d.events.len(), d.complete)).collect::<Vec<_>>()
    );
    assert!(result.events.iter().any(|d| !d.complete), "the read was cut");
    assert!(result.events.iter().all(|d| d.gone.is_empty()), "no series is said gone");
    // Every event it kept is whole of itself: the budget stops reads, it doesn't cut them.
    assert!(result.events.iter().flat_map(|d| &d.events).all(|e| e.description.len() == 100_000), "kept events are complete");
}

/// The run's event budget counts events as well as bytes, and everything kept of an event —
/// attendees too, not its notes alone.
#[test]
fn the_event_budget_counts_events_and_everything_kept_of_them() {
    let mut room = EventsRoom::new();
    let small = RemoteEvent::default();
    assert!((0..MAX_EVENTS_RUN).all(|_| room.spend(&small)), "a run holds as many small events as it may");
    assert!(room.spent() && !room.spend(&small), "and not one more");
    let invited = |n: usize| RemoteEvent {
        attendees: (0..n)
            .map(|k| mailcraft_model::Attendee {
                address: mailcraft_model::Address::new("n".repeat(200), format!("p{k}@example.org")),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    assert!(event_bytes(&invited(500)) > event_bytes(&invited(0)) + 500 * 200, "attendees spend the budget");
    // One that doesn't fit spends the room whole: nothing more is read in the run.
    let mut room = EventsRoom { events: 10, bytes: event_bytes(&small), ..EventsRoom::new() };
    assert!(!room.spend(&invited(1)) && room.spent() && !room.spend(&small));
    // Room left for no event at all is spent: no more is asked for (CodeRabbit on #2450).
    assert!(EventsRoom { events: 10, bytes: 0, ..EventsRoom::new() }.spent());
    assert!(EventsRoom { events: 10, bytes: event_bytes(&small) - 1, ..EventsRoom::new() }.spent());
    assert!(!EventsRoom { events: 10, bytes: event_bytes(&small), ..EventsRoom::new() }.spent());
}

/// A contact that doesn't fit the run's bytes spends the room whole, as an event does: no later
/// folder is listed, nor a batch fetched, only to be thrown away (#2416).
#[test]
fn a_contact_that_does_not_fit_spends_the_room_whole() {
    let small = RemoteContact::default();
    let big = RemoteContact { notes: "n".repeat(1000), ..Default::default() };
    let mut room = ContactsRoom { contacts: 10, bytes: kept_bytes(&small) };
    assert!(!room.spend(&big) && room.spent() && !room.spend(&small));
    // Room left for no contact at all is spent.
    assert!(ContactsRoom { contacts: 10, bytes: kept_bytes(&small) - 1 }.spent());
    assert!(!ContactsRoom { contacts: 10, bytes: kept_bytes(&small) }.spent());
}

/// A calendar's download cut to what a download is taken with is not whole: what was cut is
/// never taken for deleted (CodeRabbit on #2411).
#[test]
fn a_download_cut_to_size_is_not_whole() {
    let full = |n: usize| EventsDownload { complete: true, events: vec![RemoteEvent::default(); n], ..Default::default() };
    let mut at_cap = full(mailcraft_model::remote::MAX_EVENTS);
    cap_download(&mut at_cap);
    assert!(at_cap.complete && at_cap.events.len() == mailcraft_model::remote::MAX_EVENTS, "a download at its size is left whole");
    let mut over = full(mailcraft_model::remote::MAX_EVENTS + 1);
    cap_download(&mut over);
    assert!(!over.complete && over.events.len() == mailcraft_model::remote::MAX_EVENTS);
}

/// A stand-in whose mailbox has a calendar and an address book of its own, one of each the owner
/// deleted elsewhere (in Deleted Items, one of them in a folder there), and that refuses to list
/// Deleted Items when `refuse_deleted`.
struct WithDeleted {
    stand_in: crate::standin::StandIn,
    refuse_deleted: bool,
}

impl WithDeleted {
    fn new(refuse_deleted: bool) -> Self {
        let stand_in = crate::standin::StandIn::new();
        {
            let mut state = stand_in.state();
            let id_of = |name: &str| state.folders.iter().find(|folder| folder.distinguished == name).map(|folder| folder.id.clone()).unwrap();
            let (top, deleted) = (id_of("msgfolderroot"), id_of("deleteditems"));
            let folder = |id: &str, parent: &str, class: &str| crate::standin::Folder {
                distinguished: String::new(),
                id: format!("AAMk{id}AAA="),
                name: id.to_owned(),
                total: 0,
                unread: 0,
                parent: parent.to_owned(),
                class: class.to_owned(),
            };
            let kept = folder("TeamDiary", &top, "IPF.Appointment");
            let gone = folder("OldDiary", &deleted, "IPF.Appointment");
            let box_of_old = folder("OldStuff", &deleted, "IPF.Note");
            let deep = folder("OldPeople", &box_of_old.id, "IPF.Contact");
            state.folders.extend([kept, gone, box_of_old, deep]);
        }
        Self { stand_in, refuse_deleted }
    }
}

impl crate::http::HttpExchange for WithDeleted {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        if self.refuse_deleted && body.contains("<m:FindFolder") && body.contains(r#"Id="deleteditems""#) {
            let refused = crate::standin::response("FindFolder", &crate::standin::error_message("FindFolder", "ErrorAccessDenied"));
            return Ok(crate::http::HttpResponse::new(200, refused.into_bytes()));
        }
        self.stand_in.exchange(request).await
    }
}

fn read_with_deleted(refuse_deleted: bool) -> mailcraft_model::sync::EwsDirectoryResult {
    let exchange = WithDeleted::new(refuse_deleted);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: true,
        contacts: true,
        from: 1,
        to: 2_000_000_000,
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    crate::standin::block_on(sync_directory(&client, &exchange, &request, &cancel, &mut |_| true)).unwrap()
}

/// A calendar or an address book the owner deleted elsewhere lies in Deleted Items until that is
/// emptied (#2416): it is not listed as live, and the list that leaves it out is whole, so it
/// goes here as it went there.
#[test]
fn a_calendar_or_address_book_in_deleted_items_is_not_listed() {
    let result = read_with_deleted(false);
    let list = result.calendars.unwrap();
    let names: Vec<&str> = list.calendars.iter().map(|calendar| calendar.name.as_str()).collect();
    assert_eq!(names, ["", "TeamDiary"], "the main calendar and the live one");
    assert!(list.complete);
    let books: Vec<&str> = result.contacts.iter().filter_map(|download| download.folder.as_ref()).map(|book| book.name.as_str()).collect();
    assert!(!books.contains(&"OldPeople"), "{books:?}");
    assert_eq!(result.contact_listed.len(), 1, "the books were listed whole");
}

/// When which folders are in Deleted Items can't be told, nothing is left out of the list on a
/// guess, and the list is not whole: nothing goes here for not being in it.
#[test]
fn a_list_that_cant_tell_what_is_deleted_is_not_whole() {
    let result = read_with_deleted(true);
    let list = result.calendars.unwrap();
    assert!(!list.complete);
    assert!(list.calendars.iter().any(|calendar| calendar.name == "TeamDiary"));
    assert!(result.contact_listed.is_empty(), "no whole set of books is said");
}

/// A change to a contact's postal addresses names each part by the dictionary URI the schema has
/// for it ([MS-OXWSCDATA] 2.2.5.8 `DictionaryURIType`): the country's is
/// `contacts:PhysicalAddress:CountryOrRegion`. The shorter `contacts:PhysicalAddress:Country` the
/// `IndexedFieldURI` reference page lists isn't in the schema, and a server that checks requests
/// against it would refuse the whole change.
#[test]
fn an_address_change_names_the_country_by_the_schemas_uri() {
    use mailcraft_model::PostalAddress;
    use mailcraft_model::contact_sync::{ContactChangeKind, ContactField, ContactOp, ContactResult, ContactsUpload};

    use super::rules_tests::{Script, ok};

    /// The schema's URIs for the parts of an address.
    const SCHEMA: [&str; 5] = [
        "contacts:PhysicalAddress:Street",
        "contacts:PhysicalAddress:City",
        "contacts:PhysicalAddress:State",
        "contacts:PhysicalAddress:CountryOrRegion",
        "contacts:PhysicalAddress:PostalCode",
    ];
    let address = PostalAddress {
        label: "business".into(),
        street: "1 Navy Yard".into(),
        city: "Washington".into(),
        region: "DC".into(),
        postal_code: "20374".into(),
        country: "USA".into(),
        ..Default::default()
    };
    let op = ContactOp {
        kind: ContactChangeKind::Change,
        contact: 8,
        remote: "c-1".into(),
        fields: [ContactField::Addresses].into_iter().collect(),
        values: RemoteContact { change_key: "k-1".into(), display_name: "Grace Hopper".into(), addresses: vec![address], ..Default::default() },
        ..Default::default()
    };
    let server = Script::new(&[ok("UpdateItem", r#"<t:Contact><t:ItemId Id="c-1" ChangeKey="k-2"/></t:Contact>"#)]);
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        contact_changes: Some(ContactsUpload { account: 1, email: "ada@example.org".into(), ops: vec![op] }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let outcomes = result.contacts_uploaded.expect("the change was answered").outcomes;
    assert_eq!(outcomes[0].result, ContactResult::Done, "{outcomes:?}");
    let asked = server.asked();
    let sent = asked.iter().find(|body| body.contains("<m:UpdateItem")).expect("the change was sent");
    // The country the address has is set under the schema's URI, in its own element...
    assert!(
        sent.contains(
            r#"<t:SetItemField><t:IndexedFieldURI FieldURI="contacts:PhysicalAddress:CountryOrRegion" FieldIndex="Business"/><t:Contact><t:PhysicalAddresses><t:Entry Key="Business"><t:CountryOrRegion>USA</t:CountryOrRegion></t:Entry></t:PhysicalAddresses></t:Contact></t:SetItemField>"#
        ),
        "{sent}"
    );
    // ...and that of each key the contact leaves unused is deleted under the same URI.
    for key in ["Home", "Other"] {
        assert!(
            sent.contains(&format!(
                r#"<t:DeleteItemField><t:IndexedFieldURI FieldURI="contacts:PhysicalAddress:CountryOrRegion" FieldIndex="{key}"/></t:DeleteItemField>"#
            )),
            "{key}: {sent}"
        );
    }
    // Each key names each of the schema's five URIs once, and no other (CodeRabbit on #2735): the
    // address the contact has is set part by part under Business, and the two keys it leaves unused
    // are deleted part by part. Counts alone would miss Home naming the street twice and Other not
    // at all.
    let mut schema = SCHEMA;
    schema.sort_unstable();
    assert_eq!(uris_under(sent, "SetItemField", "Business"), schema, "{sent}");
    assert!(uris_under(sent, "DeleteItemField", "Business").is_empty(), "{sent}");
    for key in ["Home", "Other"] {
        assert_eq!(uris_under(sent, "DeleteItemField", key), schema, "{key}: {sent}");
        assert!(uris_under(sent, "SetItemField", key).is_empty(), "{key}: {sent}");
    }
    // Nothing else is named: no other key, and no field of another kind.
    assert_eq!(sent.matches(r#" FieldURI=""#).count(), SCHEMA.len() * 3, "{sent}");
}

/// The field URIs `sent` names under the dictionary key `key` in its `op` elements
/// (`SetItemField` or `DeleteItemField`), sorted, each as often as it is named.
fn uris_under<'a>(sent: &'a str, op: &str, key: &str) -> Vec<&'a str> {
    let index = format!(r#" FieldIndex="{key}"/>"#);
    let mut uris: Vec<&str> = sent
        .split(&format!(r#"<t:{op}><t:IndexedFieldURI FieldURI=""#))
        .skip(1)
        .filter_map(|rest| rest.split_once('"').filter(|(_, after)| after.starts_with(&index)).map(|(uri, _)| uri))
        .collect();
    uris.sort_unstable();
    uris
}

/// The picked public calendars' events have a room of their own: own calendars that need every
/// place of theirs are read whole beside a public one, which is read too (#3184 review).
#[test]
fn a_public_calendar_takes_no_room_from_full_own_ones() {
    let exchange = CalendarReads::new(false, false);
    let client = calendar_client();
    let mut run = directory_run(&client, &exchange);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: true,
        from: 1,
        to: 2_000_000_000,
        public: vec![mailcraft_model::PublicFolder {
            id: "pf-SecondDiary".into(),
            name: "Team".into(),
            kind: mailcraft_model::PublicFolderKind::Calendar,
        }],
        ..Default::default()
    };
    // Room for exactly the two appointments of the own calendars and for the public one's, in a
    // room of its own or in what the own ones leave.
    for (own, public) in [(2, 1), (3, 0)] {
        let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
        let (mut own, mut public) = (EventsRoom { events: own, ..EventsRoom::new() }, EventsRoom { events: public, ..EventsRoom::of_public() });
        let Some(Ok(())) = crate::standin::block_on(run.directory_within(&request, &mut out, &mut own, &mut public)) else { panic!("not read") };
        let read: Vec<(&str, bool, usize)> = out.events.iter().map(|d| (d.calendar.as_str(), d.complete, d.events.len())).collect();
        assert!(read.iter().all(|(_, whole, _)| *whole), "{read:?}");
        assert_eq!(read.iter().map(|(_, _, events)| events).sum::<usize>(), 3, "{read:?}");
        assert!(out.calendars.is_some_and(|list| list.complete) && !out.public_unread, "{:?}", out.errors);
    }
    // (And a run stays bounded: theirs is a quarter of the own ones' beside it.)
    let small = RemoteEvent::default();
    let mut room = EventsRoom::of_public();
    assert!((0..MAX_EVENTS_RUN / 4).all(|_| room.spend(&small)) && !room.spend(&small));
}

/// What a plain list's items turn out to be: one that is neither a series nor in the stretch is
/// neither kept nor counted against the run's room.
#[test]
fn an_old_single_item_read_to_know_it_takes_no_room() {
    let old = RemoteEvent { id: "old".into(), start: 10, end: 20, ..Default::default() };
    let now = RemoteEvent { id: "now".into(), start: 1_000, end: 1_100, ..Default::default() };
    let mut room = EventsRoom { events: 1, ..EventsRoom::new() };
    let ids = ["old".to_owned(), "now".to_owned()];
    let items = vec![directory::Got::Item(Box::new(old)), directory::Got::Item(Box::new(now))];
    let (mut out, mut gone, mut changed) = (Kept::default(), Vec::new(), Vec::new());
    assert!(took(
        &ids,
        items,
        &mut out,
        &mut gone,
        &mut BTreeSet::new(),
        &mut BTreeSet::new(),
        &mut changed,
        &mut room,
        &[],
        &BTreeSet::new(),
        &|e| e.start < 2_000 && e.end >= 500
    ));
    assert_eq!(out.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["now"]);
    assert!(gone.is_empty(), "an unknown id the stretch doesn't want is nobody's, not a gone");
    assert!(changed.is_empty(), "and nobody's a kind change");
}

/// A series the engine still holds that the server turned into an out-of-window single: keeping
/// quiet about it would leave the cached occurrences standing forever — a recurring series is
/// never removed for standing outside the stretch. The read says the server no longer has it as
/// a series (#1270 review).
#[test]
fn a_known_series_that_came_back_as_an_out_of_window_single_is_gone() {
    let single = RemoteEvent { id: "s-1".into(), start: 10, end: 20, kind: RemoteEventKind::Single, ..Default::default() };
    let mut room = EventsRoom::new();
    let ids = ["s-1".to_owned()];
    let known = ["s-1".to_owned()];
    let items = vec![directory::Got::Item(Box::new(single))];
    let (mut out, mut gone, mut changed) = (Kept::default(), Vec::new(), Vec::new());
    assert!(took(
        &ids,
        items,
        &mut out,
        &mut gone,
        &mut BTreeSet::new(),
        &mut BTreeSet::new(),
        &mut changed,
        &mut room,
        &known,
        &BTreeSet::from(known.clone()),
        &|e| e.kind == RemoteEventKind::SeriesMaster || (e.start < 2_000 && e.end >= 500)
    ));
    assert!(out.events.is_empty(), "the out-of-window single takes no room of the stretch");
    assert_eq!(changed, ["s-1"]);
}

/// A listing that shifted names an id twice, and between the two reads the series became a single
/// appointment outside the stretch: the later answer stands, also for a series nobody knew before
/// this read. The body read first goes and its room comes back (#3184 review).
#[test]
fn a_series_read_a_moment_ago_that_came_back_as_an_out_of_window_single_is_gone() {
    let master = RemoteEvent { id: "s-1".into(), kind: RemoteEventKind::SeriesMaster, ..Default::default() };
    let single = RemoteEvent { id: "s-1".into(), start: 10, end: 20, kind: RemoteEventKind::Single, ..Default::default() };
    let other = RemoteEvent { id: "s-2".into(), kind: RemoteEventKind::SeriesMaster, ..Default::default() };
    // (Room for two: the retired body's place is the last one's.)
    let mut room = EventsRoom { events: 2, ..EventsRoom::new() };
    let ids = ["s-1".to_owned(), "s-1".to_owned(), "s-2".to_owned(), "s-3".to_owned()];
    let last = RemoteEvent { id: "s-3".into(), ..other.clone() };
    let items = [master, single, other, last].map(|event| directory::Got::Item(Box::new(event))).to_vec();
    let (mut out, mut gone, mut changed) = (Kept::default(), Vec::new(), Vec::new());
    assert!(took(
        &ids,
        items,
        &mut out,
        &mut gone,
        &mut BTreeSet::new(),
        &mut BTreeSet::new(),
        &mut changed,
        &mut room,
        &[],
        &BTreeSet::new(),
        &|e| e.kind == RemoteEventKind::SeriesMaster || (e.start < 2_000 && e.end >= 500)
    ));
    assert_eq!(out.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["s-2", "s-3"]);
    assert_eq!(changed, ["s-1"], "the days the view names of it are no longer linked to it");
}

/// The room a dropped series gives back doesn't undo that a copy was refused before it: the read
/// is still one the budget cut, so the run makes it again with the room there is now (#3184
/// review).
#[test]
fn a_series_dropped_after_a_refused_copy_leaves_the_read_cut_by_the_room() {
    let master = |id: &str| RemoteEvent { id: id.into(), kind: RemoteEventKind::SeriesMaster, ..Default::default() };
    let single = RemoteEvent { id: "s-1".into(), start: 10, end: 20, kind: RemoteEventKind::Single, ..Default::default() };
    let mut room = EventsRoom { events: 1, ..EventsRoom::new() };
    let ids = ["s-1".to_owned(), "s-2".to_owned(), "s-1".to_owned()];
    let items = [master("s-1"), master("s-2"), single].map(|event| directory::Got::Item(Box::new(event))).to_vec();
    let (mut out, mut gone, mut changed) = (Kept::default(), Vec::new(), Vec::new());
    assert!(!took(
        &ids,
        items,
        &mut out,
        &mut gone,
        &mut BTreeSet::new(),
        &mut BTreeSet::new(),
        &mut changed,
        &mut room,
        &[],
        &BTreeSet::new(),
        &|e| e.kind == RemoteEventKind::SeriesMaster
    ));
    assert!(out.events.is_empty());
    assert!(room.spent(), "the second series was refused for want of room");
}

/// A series a later answer brings anew takes its older copy's place, also in a room that refused
/// another one before; the room still says it was full, so the run reads the calendar again
/// (CodeRabbit on #3243).
#[test]
fn a_copy_replaced_after_a_refused_one_leaves_the_read_cut_by_the_room() {
    let master = |id: &str, key: &str| {
        let event = RemoteEvent { id: id.into(), change_key: key.into(), kind: RemoteEventKind::SeriesMaster, ..Default::default() };
        directory::Got::Item(Box::new(event))
    };
    let mut room = EventsRoom { events: 1, ..EventsRoom::new() };
    let (mut out, mut gone, mut changed) = (Kept::default(), Vec::new(), Vec::new());
    let mut answered = BTreeSet::new();
    let mut batch = |ids: &[&str], items: Vec<directory::Got>, room: &mut EventsRoom| {
        let ids: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
        let expected = BTreeSet::new();
        took(&ids, items, &mut out, &mut gone, &mut answered, &mut BTreeSet::new(), &mut changed, room, &[], &expected, &|_| true)
    };
    assert!(!batch(&["s-1", "s-2"], vec![master("s-1", "k1"), master("s-2", "k1")], &mut room), "the second has no room");
    assert!(room.spent());
    batch(&["s-1"], vec![master("s-1", "k2")], &mut room);
    assert!(room.full, "the second series was refused for want of room");
    let kept: Vec<(&str, &str)> = out.events.iter().map(|e| (e.id.as_str(), e.change_key.as_str())).collect();
    assert_eq!(kept, [("s-1", "k2")], "the newer copy stands");
}

/// A picked public calendar is scanned by id first: the id of a known series stands in that
/// listing even after the server turned the series into an out-of-window single, and the read
/// then didn't ask by name. The kind change must still be reported: the merge can't see it, and
/// the cached recurrence would stand forever (#1270 review).
#[test]
fn a_listed_known_series_that_came_back_as_an_out_of_window_single_is_gone_too() {
    let single = RemoteEvent { id: "s-2".into(), start: 10, end: 20, kind: RemoteEventKind::Single, ..Default::default() };
    let mut room = EventsRoom::new();
    let ids = ["s-2".to_owned()];
    let expected = BTreeSet::from(["s-2".to_owned()]);
    let items = vec![directory::Got::Item(Box::new(single))];
    let (mut out, mut gone, mut changed) = (Kept::default(), Vec::new(), Vec::new());
    // (The `by_name` set is empty: the listing named this id, so it wasn't asked about by name.
    // ItemNotFound keeps its narrower rule — `gone` stays gated by `by_name` — while the kind
    // change rides the full expected set.)
    assert!(took(&ids, items, &mut out, &mut gone, &mut BTreeSet::new(), &mut BTreeSet::new(), &mut changed, &mut room, &[], &expected, &|e| e.kind
        == RemoteEventKind::SeriesMaster
        || (e.start < 2_000 && e.end >= 500)));
    assert!(out.events.is_empty());
    assert_eq!(changed, ["s-2"], "the kind change is reported though the listing named the id");
    assert!(gone.is_empty(), "and a plain gone would still not be this id's answer");
}

/// An id the listing named that the server doesn't have any more: `expected` covers it, `by_name`
/// doesn't — the narrower rule stands on `by_name` alone, and a listed id that came back gone
/// means the listing shifted under the read: the read isn't whole (#1270 review).
#[test]
fn a_listed_id_the_server_does_not_have_leaves_the_read_incomplete() {
    let mut room = EventsRoom::new();
    let ids = ["s-3".to_owned()];
    let expected = BTreeSet::from(["s-3".to_owned()]);
    let items = vec![directory::Got::Gone];
    let (mut out, mut gone, mut changed) = (Kept::default(), Vec::new(), Vec::new());
    assert!(
        !took(&ids, items, &mut out, &mut gone, &mut BTreeSet::new(), &mut BTreeSet::new(), &mut changed, &mut room, &[], &expected, &|e| e.start
            < 2_000
            && e.end >= 500),
        "an expected id that isn't `by_name` doesn't answer with a gone of its own"
    );
    assert_eq!(gone, ["s-3"], "it is still told as gone — for the caller that reads a whole answer");
}

/// Each item kept is found by its id also after others were taken out, whose places the last ones
/// took (CodeRabbit on #3243).
#[test]
fn the_items_kept_are_found_by_their_ids_whatever_was_taken_out() {
    let event = |id: &str, start| RemoteEvent { id: id.into(), start, ..Default::default() };
    let mut kept = Kept::default();
    ["a", "b", "c", "d"].into_iter().for_each(|id| kept.push(event(id, 1)));
    assert_eq!(kept.take("a").map(|e| e.id).as_deref(), Some("a"));
    assert!(kept.take("a").is_none());
    assert_eq!(kept.take("d").map(|e| e.id).as_deref(), Some("d"), "which took the first one's place");
    kept.push(event("a", 2));
    assert_eq!(kept.take("c").map(|e| e.id).as_deref(), Some("c"));
    assert_eq!(kept.take("a").map(|e| e.start), Some(2));
    assert_eq!(kept.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["b"]);
}

/// Each picked public calendar gets its share, and what one didn't use is still there.
#[test]
fn each_picked_public_calendar_gets_a_share_of_the_events_left() {
    let mut room = EventsRoom::new();
    let mut share = room.share(2);
    let small = RemoteEvent::default();
    let mut taken = Vec::new();
    while share.spend(&small) {
        taken.push(small.clone());
    }
    assert_eq!(taken.len(), MAX_EVENTS_RUN / 2);
    room.take(&taken);
    assert!(!room.spent(), "the second one's half stands");
}

/// An event too big for the bytes left stops the reading, and takes no event places with it.
#[test]
fn an_event_that_does_not_fit_leaves_the_places_for_later_reads() {
    let small = RemoteEvent::default();
    let mut room = EventsRoom { events: 3, bytes: event_bytes(&small), ..EventsRoom::new() };
    let big = RemoteEvent { description: "n".repeat(10), ..Default::default() };
    assert!(!room.spend(&big) && room.spent() && !room.spend(&small));
    room.give_back(std::slice::from_ref(&small));
    assert!(!room.spent());
    assert_eq!(room.events, 4);
}

/// A directory run over `server`, for reading one account's folders and calendars.
fn directory_run<'a, E: crate::http::HttpExchange>(client: &'a crate::Client, server: &'a E) -> crate::run::Run<'a, E> {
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
    }
}

fn calendar_client() -> crate::Client {
    crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap()
}

fn find_ok(items: &str, last: bool) -> String {
    crate::standin::response(
        "FindItem",
        &format!(
            r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="{last}"><t:Items>{items}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#
        ),
    )
}

fn get_ok(item: &str) -> String {
    crate::standin::response(
        "GetItem",
        &format!(
            r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{item}</m:Items></m:GetItemResponseMessage>"#
        ),
    )
}

/// The series master, with a body of `body` bytes: the tests size the run's room by it.
fn master(body: usize) -> String {
    format!(
        r#"<t:CalendarItem><t:ItemId Id="s-1" ChangeKey="k-1"/><t:UID>uid-1</t:UID><t:Subject>Stand-up</t:Subject><t:Body BodyType="Text">{}</t:Body><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType><t:Recurrence><t:DailyRecurrence><t:Interval>1</t:Interval></t:DailyRecurrence><t:NoEndRecurrence><t:StartDate>2026-10-14Z</t:StartDate></t:NoEndRecurrence></t:Recurrence></t:CalendarItem>"#,
        "m".repeat(body)
    )
}

/// One appointment of a calendar view, read whole, with a body of `body` bytes.
fn appointment(id: &str, body: usize) -> String {
    format!(
        r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k-{id}"/><t:Subject>Review</t:Subject><t:Body BodyType="Text">{}</t:Body><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem>"#,
        "b".repeat(body)
    )
}

/// A stand-in with two calendars of its own: `FirstDiary` holds a series when
/// `first_lists_series` and one appointment in its view, `SecondDiary` one appointment, the
/// account's own calendar nothing; `refuse_first_view` answers the first calendar's view with a
/// refusal the run recovers from. The folders and everything else the stand-in answers.
struct CalendarReads {
    stand_in: crate::standin::StandIn,
    first_lists_series: bool,
    refuse_first_view: bool,
}

impl CalendarReads {
    fn new(first_lists_series: bool, refuse_first_view: bool) -> Self {
        let stand_in = crate::standin::StandIn::new();
        {
            let mut state = stand_in.state();
            let top = state.folders.iter().find(|folder| folder.distinguished == "msgfolderroot").map(|folder| folder.id.clone()).unwrap();
            let folder = |name: &str| crate::standin::Folder {
                distinguished: String::new(),
                id: format!("AAMk{name}AAA="),
                name: name.to_owned(),
                total: 0,
                unread: 0,
                parent: top.clone(),
                class: "IPF.Appointment".to_owned(),
            };
            state.folders.extend([folder("FirstDiary"), folder("SecondDiary")]);
        }
        Self { stand_in, first_lists_series, refuse_first_view }
    }
}

impl crate::http::HttpExchange for CalendarReads {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        let reply = |xml: String| Ok(crate::http::HttpResponse::new(200, xml.into_bytes()));
        if body.contains("<m:FindItem") {
            if body.contains("<m:CalendarView") {
                let items = if body.contains("FirstDiary") {
                    if self.refuse_first_view {
                        return reply(crate::standin::response(
                            "FindItem",
                            r#"<m:FindItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:FindItemResponseMessage>"#,
                        ));
                    }
                    find_ok(&appointment("o-1", 0), true)
                } else if body.contains("SecondDiary") {
                    find_ok(&appointment("o-2", 2_000), true)
                } else {
                    find_ok("", true)
                };
                return reply(items);
            }
            return reply(if self.first_lists_series && body.contains("FirstDiary") { find_ok(&master(1_000), true) } else { find_ok("", true) });
        }
        if body.contains("<m:GetItem") {
            if body.contains(r#"Id="s-1""#) {
                return reply(get_ok(&master(1_000)));
            }
            if body.contains(r#"Id="o-1""#) {
                return reply(get_ok(&appointment("o-1", 0)));
            }
            if body.contains(r#"Id="o-2""#) {
                return reply(get_ok(&appointment("o-2", 2_000)));
            }
        }
        self.stand_in.exchange(request).await
    }
}

/// One calendar item as its `GetItem` answer gives it, in the bytes the run keeps of it.
fn item_bytes(xml: String, id: &str) -> usize {
    let reply = crate::reply::Reply::parse(xml.as_bytes()).unwrap();
    let event = crate::directory::GetCalendarItems::new(&[id.to_owned()])
        .answer(&reply)
        .unwrap()
        .into_iter()
        .next()
        .and_then(crate::directory::Got::event)
        .unwrap();
    event_bytes(&event)
}

/// The last calendar read is complete and the run's room is spent right there: every calendar is
/// on the list and the list is whole — room spent by kept downloads says nothing about the list
/// itself (#1365 review).
#[test]
fn a_last_complete_read_that_spends_the_room_leaves_the_list_whole() {
    let exchange = CalendarReads::new(false, false);
    let client = calendar_client();
    let mut run = directory_run(&client, &exchange);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: true,
        from: 1,
        to: 2_000_000_000,
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    // Room for exactly the two appointments the two calendars hold.
    let mut room = EventsRoom { events: 2, ..EventsRoom::new() };
    let mut unlisted = Vec::new();
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars(&request, None, &mut out, &mut room, &mut unlisted)) else {
        panic!("the calendars weren't read")
    };
    let list = out.calendars.unwrap();
    assert!(list.complete, "a room spent after the last kept read leaves the list whole: {:?}", out.errors);
    assert!(out.events.iter().all(|download| download.complete), "{:?}", out.events.iter().map(|d| (&d.calendar, d.complete)).collect::<Vec<_>>());
    // (The whole claim is about the last read: its download has to stand here, complete, with
    // its appointment in it — a reader that charged the room and then dropped the download
    // would leave the list just as whole and this test just as green (#1270 review).)
    let second = out.events.iter().find(|d| d.calendar == "AAMkSecondDiaryAAA=").expect("the last calendar keeps its download");
    assert!(second.complete, "the last read came whole");
    assert!(
        second.events.iter().any(|e| e.id == "o-2"),
        "and holds the appointment it read: {:?}",
        second.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>()
    );
    assert_eq!(room.events, 0, "and the room stands spent right here: the test read up to the boundary it describes");
}

/// What a read asked for and then lost — the series came down, the view refused — comes back to
/// the run: the next calendar still has the room the failed read had taken (#1365 review).
#[test]
fn a_read_that_keeps_no_download_gives_its_room_back() {
    let exchange = CalendarReads::new(true, true);
    let client = calendar_client();
    let mut run = directory_run(&client, &exchange);
    let series = item_bytes(get_ok(&master(1_000)), "s-1");
    let second = item_bytes(get_ok(&appointment("o-2", 2_000)), "o-2");
    let smallest = event_bytes(&RemoteEvent::default());
    assert!(series > smallest && second > series, "the sizes this test leans on: {series} {second} {smallest}");
    // Room for the second calendar's appointment, the smallest event and a hair more: enough to
    // read the series and still ask the view, but once the series is spent the appointment
    // doesn't fit any more — unless the refused read gives its room back.
    let mut room = EventsRoom { events: 4, bytes: second + smallest + 1, ..EventsRoom::new() };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: true,
        from: 1,
        to: 2_000_000_000,
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut unlisted = Vec::new();
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars(&request, None, &mut out, &mut room, &mut unlisted)) else {
        panic!("the calendars weren't read")
    };
    assert!(out.errors.iter().any(|e| e.contains("calendar")), "{:?}", out.errors);
    assert!(out.events.iter().all(|d| d.calendar != "AAMkFirstDiaryAAA="), "the refused read keeps no download");
    let read = out.events.iter().find(|d| d.calendar == "AAMkSecondDiaryAAA=").expect("the second calendar was read");
    assert!(
        read.complete,
        "the refused read left its charge where it belongs: {:?}",
        out.events.iter().map(|d| (&d.calendar, d.complete, d.events.len())).collect::<Vec<_>>()
    );
    assert!(
        read.events.iter().any(|e| e.id == "o-2"),
        "the room the refused read gave back was usable, not just counted: {:?}",
        read.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>()
    );
}

/// The ordinary group isn't only on the list: a kept download names it too, so a mirror of the
/// same server id can't take its days (#1270 review round 21). The calendar the spent room left
/// unread keeps the list from being whole.
#[test]
fn a_kept_download_carries_the_ordinary_group() {
    let exchange = CalendarReads::new(false, false);
    let client = calendar_client();
    let mut run = directory_run(&client, &exchange);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: true,
        from: 1,
        to: 2_000_000_000,
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    // (Room for exactly the one appointment of the first calendar.)
    let mut room = EventsRoom { events: 1, ..EventsRoom::new() };
    let mut unlisted = Vec::new();
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars(&request, None, &mut out, &mut room, &mut unlisted)) else {
        panic!("the calendars weren't read")
    };
    let groups: Vec<(&str, &str)> = out.events.iter().map(|d| (d.calendar.as_str(), d.group.as_str())).collect();
    assert!(!groups.is_empty() && groups.iter().all(|(_, group)| *group == "My Calendars"), "{groups:?}");
    assert!(groups.iter().all(|(calendar, _)| *calendar != "AAMkSecondDiaryAAA="), "{groups:?}");
    assert!(out.calendars.is_some_and(|list| !list.complete));
}

/// An ordinary ask that comes in with no group is taken by the first read on its kind; the
/// retry of a cut read has to take it the same way: a match that insists on the exact group
/// label leaves the retry without the series the ask knew about, and their by-name checks go
/// unsent (#1270 review round 25).
#[test]
fn a_groupless_ask_still_names_its_series_to_the_retry() {
    struct Noted<E> {
        inner: E,
        bodies: Mutex<Vec<String>>,
    }
    impl<E: crate::http::HttpExchange> crate::http::HttpExchange for Noted<E> {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            self.bodies.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(String::from_utf8_lossy(request.body()).into_owned());
            self.inner.exchange(request).await
        }
    }
    let exchange = Noted { inner: CalendarReads::new(false, false), bodies: Mutex::new(Vec::new()) };
    let client = calendar_client();
    let mut run = directory_run(&client, &exchange);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: true,
        from: 1,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: "AAMkSecondDiaryAAA=".into(),
            group: String::new(),
            series: vec!["s-1".into()],
        }],
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    // (Room for the first calendar's appointment alone: the second calendar's read never
    // starts, and it is the retry that has to know the series.)
    let mut room = EventsRoom { events: 1, ..EventsRoom::new() };
    let mut unlisted = Vec::new();
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars(&request, None, &mut out, &mut room, &mut unlisted)) else {
        panic!("the calendars weren't read")
    };
    let cut = [CutCalendar {
        folder: crate::folder::FolderInfo {
            id: crate::folder::FolderId::new("AAMkSecondDiaryAAA=").unwrap(),
            change_key: None,
            display_name: "SecondDiary".into(),
            total_count: None,
            unread_count: None,
            child_folder_count: None,
            class: String::new(),
            rights: mailcraft_model::Rights::Edit,
        },
        calendar: "AAMkSecondDiaryAAA=".into(),
        group: "My Calendars".into(),
        from: 1,
        to: 2_000_000_000,
        plain: false,
    }];
    let mut again = EventsRoom::new();
    if !matches!(crate::standin::block_on(run.read_calendars_again(&request, &mut out, &mut again, &cut)), Some(Ok(()))) {
        panic!("the retry didn't run through")
    }
    let second = out.events.iter().find(|d| d.calendar == "AAMkSecondDiaryAAA=").expect("the second calendar is told");
    assert!(
        second.events.iter().any(|e| e.id == "s-1" && e.kind == RemoteEventKind::SeriesMaster),
        "the retry asks for the groupless ask's series by name: {:?}",
        second.events.iter().map(|e| (&e.id, format!("{:?}", e.kind))).collect::<Vec<_>>()
    );
    let bodies = exchange.bodies.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    assert!(bodies.iter().any(|body| body.contains("<m:GetItem") && body.contains("Id=\"s-1\"")), "and the by-name request goes out");
}

/// An ordinary calendar's first read never asks a public mirror's series: a mirror ask whose
/// group is only padded names the public group all the same, and its series belong to the
/// mirror's read, not to the ordinary calendar that shares the server id (#1270 review round 33).
#[test]
fn a_padded_public_ask_never_names_its_series_to_the_ordinary_read() {
    struct Noted<E> {
        inner: E,
        bodies: Mutex<Vec<String>>,
    }
    impl<E: crate::http::HttpExchange> crate::http::HttpExchange for Noted<E> {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            self.bodies.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(String::from_utf8_lossy(request.body()).into_owned());
            self.inner.exchange(request).await
        }
    }
    let exchange = Noted { inner: CalendarReads::new(false, false), bodies: Mutex::new(Vec::new()) };
    let client = calendar_client();
    let mut run = directory_run(&client, &exchange);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: true,
        from: 1,
        to: 2_000_000_000,
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: "AAMkSecondDiaryAAA=".into(),
            group: " Public Folders ".into(),
            series: vec!["s-1".into()],
        }],
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = EventsRoom::new();
    let mut unlisted = Vec::new();
    let Some(Ok(())) = crate::standin::block_on(run.read_calendars(&request, None, &mut out, &mut room, &mut unlisted)) else {
        panic!("the calendars weren't read")
    };
    assert!(out.events.iter().all(|d| d.complete), "both calendars were read");
    let bodies = exchange.bodies.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    assert!(
        !bodies.iter().any(|body| body.contains("<m:GetItem") && body.contains("Id=\"s-1\"")),
        "the ordinary read never asks the mirror's series: {:?}",
        bodies.iter().filter(|body| body.contains("<m:GetItem")).collect::<Vec<_>>()
    );
    let second = out.events.iter().find(|d| d.calendar == "AAMkSecondDiaryAAA=").expect("the second calendar is told");
    assert!(second.gone.is_empty(), "and never marks it gone: {:?}", second.gone);
}

/// One day of the series `uid-1`, read whole, with no body: the test sizes the room by it.
fn view_occurrence(id: &str) -> String {
    format!(
        r#"<t:CalendarItem><t:ItemId Id="{id}" ChangeKey="k-{id}"/><t:UID>uid-1</t:UID><t:Subject>Stand-up</t:Subject><t:Body BodyType="Text"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>Occurrence</t:CalendarItemType><t:ExpandedStart>2026-10-14T09:00:00Z</t:ExpandedStart><t:ExpandedEnd>2026-10-14T10:00:00Z</t:ExpandedEnd></t:CalendarItem>"#
    )
}

/// A stand-in for one calendar: the listing brings the series `s-1` (its `uid-1`), the view two
/// occurrences of it, and every `GetItem` answers without a body.
struct SeriesOccurrences;

impl crate::http::HttpExchange for SeriesOccurrences {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        let reply = |xml: String| Ok(crate::http::HttpResponse::new(200, xml.into_bytes()));
        if body.contains("<m:FindItem") {
            let items = if body.contains("<m:CalendarView") { format!("{}{}", view_occurrence("o-1"), view_occurrence("o-2")) } else { master(0) };
            return reply(find_ok(&items, true));
        }
        if body.contains("<m:GetItem") {
            if body.contains(r#"Id="s-1""#) {
                return reply(get_ok(&master(0)));
            }
            // (One response message per asked id, as the schema has it.)
            let message = |id: &str| {
                format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{}</m:Items></m:GetItemResponseMessage>"#,
                    view_occurrence(id)
                )
            };
            let asked: String = ["o-1", "o-2"].into_iter().filter(|id| body.contains(&format!(r#"Id="{id}""#))).map(message).collect();
            return reply(crate::standin::response("GetItem", &asked));
        }
        reply(find_ok("", true))
    }
}

/// When the room runs out while the occurrences get their series id, the ones that are dropped
/// give their room back: what the cut download keeps is exactly what the run paid for, and the
/// discarded occurrences cost the calendars that come after nothing (#1365 review).
#[test]
fn a_cut_occurrence_gives_its_room_back() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("cal-1").unwrap(),
        change_key: None,
        display_name: "Diary".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Appointment".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let m = item_bytes(get_ok(&master(0)), "s-1");
    let a = item_bytes(get_ok(&view_occurrence("o-1")), "o-1");
    let mut run = directory_run(&client, &SeriesOccurrences);
    // (Room for the series and both occurrences — and for the series id of exactly one of them.)
    let mut room = EventsRoom { events: 10, bytes: m + 2 * a + 3, ..EventsRoom::new() };
    let Some(Ok(download)) = crate::standin::block_on(run.read_events(&folder, "cal-1", 0, 2_000_000_000, false, &[], &mut room)) else {
        panic!("the events weren't read")
    };
    assert!(!download.complete, "the second occurrence lost its series id: the read isn't whole");
    assert_eq!(download.events.iter().filter(|event| event.kind == RemoteEventKind::Occurrence).count(), 1, "the one occurrence that fit is kept");
    assert_eq!(room.bytes, a, "the dropped occurrence pays for nothing: {} bytes left, one occurrence costs {a}", room.bytes);
    assert_eq!(room.events, 8, "and gives its event slot back too");
    assert!(room.spent(), "the cut stays a budget cut: the calendars after this one wait for room handed back (#1365 review)");
}

/// A stand-in for one calendar whose appointment `s-2` was read whole already: the listing brings
/// the series `s-1` and `s-2`, the view brings `s-2` again at its old version and two occurrences
/// of the series; every `GetItem` answers without a body.
struct SeriesReused;

impl crate::http::HttpExchange for SeriesReused {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        let reply = |xml: String| Ok(crate::http::HttpResponse::new(200, xml.into_bytes()));
        // (The appointment as listing and view know it: id and version, nothing else.)
        let listed = r#"<t:CalendarItem><t:ItemId Id="s-2" ChangeKey="k-s-2"/></t:CalendarItem>"#;
        if body.contains("<m:FindItem") {
            let items = if body.contains("<m:CalendarView") {
                format!("{listed}{}{}", view_occurrence("o-1"), view_occurrence("o-2"))
            } else {
                format!("{}{listed}", master(0))
            };
            return reply(find_ok(&items, true));
        }
        if body.contains("<m:GetItem") {
            let message = |item: String| {
                format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{item}</m:Items></m:GetItemResponseMessage>"#
                )
            };
            // (One response message per asked id, as the schema has it.)
            let asked: String = ["s-1", "s-2", "o-1", "o-2"]
                .into_iter()
                .filter(|id| body.contains(&format!(r#"Id="{id}""#)))
                .map(|id| {
                    message(match id {
                        "s-1" => master(0),
                        "s-2" => appointment("s-2", 0),
                        _ => view_occurrence(id),
                    })
                })
                .collect();
            return reply(crate::standin::response("GetItem", &asked));
        }
        reply(find_ok("", true))
    }
}

/// A reused event — read already, and unchanged where the view lists it again — is charged just
/// like one read now: when the cut drops it, it gives its room back too (#1365 review).
#[test]
fn a_reused_event_dropped_by_a_cut_gives_its_room_back() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("cal-1").unwrap(),
        change_key: None,
        display_name: "Diary".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Appointment".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let m = item_bytes(get_ok(&master(0)), "s-1");
    let s = item_bytes(get_ok(&appointment("s-2", 0)), "s-2");
    let a = item_bytes(get_ok(&view_occurrence("o-1")), "o-1");
    let mut run = directory_run(&client, &SeriesReused);
    // (Room for the series, the appointment and both occurrences — and for the series id of
    // exactly one of them.)
    let mut room = EventsRoom { events: 10, bytes: m + s + 2 * a + 3, ..EventsRoom::new() };
    // (A plain read: only one that lists every item has appointment `s-2` read before the view.)
    let Some(Ok(download)) = crate::standin::block_on(run.read_events(&folder, "cal-1", 0, 2_000_000_000, true, &[], &mut room)) else {
        panic!("the events weren't read")
    };
    assert!(!download.complete, "the second occurrence lost its series id: the read isn't whole");
    assert_eq!(download.events.iter().filter(|event| event.kind == RemoteEventKind::Occurrence).count(), 1, "the one occurrence that fit is kept");
    assert!(
        download.events.iter().all(|event| event.id != "s-2"),
        "the appointment stands after the cut, and nothing after a cut is kept: {:?}",
        download.events.iter().map(|e| (&e.id, e.kind)).collect::<Vec<_>>()
    );
    assert_eq!(
        room.bytes,
        a + s,
        "the dropped occurrence and the dropped appointment pay for nothing: {} bytes left, an occurrence costs {a} and the appointment {s}",
        room.bytes
    );
    assert_eq!(room.events, 8, "and both give their event slot back too");
    assert!(room.spent(), "the cut stays a budget cut: the calendars after this one wait for room handed back");
}

/// One recurring master as a calendar view brings it: it became one between the listing and
/// the read, and the test sizes the room by it.
fn master_a() -> String {
    r#"<t:CalendarItem><t:ItemId Id="a-1" ChangeKey="k-a"/><t:UID>uid-2</t:UID><t:Subject>Course</t:Subject><t:Body BodyType="Text"/><t:Start>2026-10-14T09:00:00Z</t:Start><t:End>2026-10-14T10:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType><t:Recurrence><t:DailyRecurrence><t:Interval>1</t:Interval></t:DailyRecurrence><t:NoEndRecurrence><t:StartDate>2026-10-14Z</t:StartDate></t:NoEndRecurrence></t:Recurrence></t:CalendarItem>"#.to_string()
}

/// A stand-in for one calendar whose view holds a master `a-1` (a plain appointment when the
/// stretch was listed, a series by the time it is read) and one more appointment; every
/// `GetItem` answers without a body.
struct MasterInViewer;

impl crate::http::HttpExchange for MasterInViewer {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        let reply = |xml: String| Ok(crate::http::HttpResponse::new(200, xml.into_bytes()));
        if body.contains("<m:FindItem") {
            let items = if body.contains("<m:CalendarView") { format!("{}{}", master_a(), appointment("b-1", 0)) } else { master(0) };
            return reply(find_ok(&items, true));
        }
        if body.contains("<m:GetItem") {
            let message = |item: String| {
                format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{item}</m:Items></m:GetItemResponseMessage>"#
                )
            };
            // (One response message per asked id, as the schema has it.)
            let asked: String = ["s-1", "a-1", "b-1"]
                .into_iter()
                .filter(|id| body.contains(&format!(r#"Id="{id}""#)))
                .map(|id| {
                    message(match id {
                        "s-1" => master(0),
                        "a-1" => master_a(),
                        _ => appointment(id, 0),
                    })
                })
                .collect();
            return reply(crate::standin::response("GetItem", &asked));
        }
        reply(find_ok("", true))
    }
}

/// The room can also be spent while the view's items are read — and a master among them is
/// dropped at the end, refunding its bytes. The budget-stop signal must survive that refund
/// too: the readers queue the calendar for its retry on the signal, not on the bytes (#1365
/// review).
#[test]
fn a_view_read_cut_by_the_room_stays_a_budget_cut() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("cal-1").unwrap(),
        change_key: None,
        display_name: "Diary".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Appointment".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let m = item_bytes(get_ok(&master(0)), "s-1");
    let a = item_bytes(get_ok(&master_a()), "a-1");
    let b = item_bytes(get_ok(&appointment("b-1", 0)), "b-1");
    let mut run = directory_run(&client, &MasterInViewer);
    // (Room for the series and the master — but one byte short of the master and the
    // appointment together: the view's read stops at the appointment.)
    let mut room = EventsRoom { events: 10, bytes: m + a + b - 1, ..EventsRoom::new() };
    let Some(Ok(download)) = crate::standin::block_on(run.read_events(&folder, "cal-1", 0, 2_000_000_000, false, &[], &mut room)) else {
        panic!("the events weren't read")
    };
    assert!(!download.complete, "the appointment didn't fit: the read isn't whole");
    assert!(download.events.iter().all(|event| event.id != "a-1"), "the master is not kept, and gives its room back");
    assert_eq!(room.bytes, m + a + b - 1 - m, "the refund still comes through: {} bytes left", room.bytes);
    assert!(room.spent(), "the stop stays a budget cut even though the refunded master left usable room behind");
}

/// A success row whose id can't be read proves nothing about its place: the by-name row beside
/// it that answers "not found" isn't settled until it has been asked for on its own — asked
/// alone, the server says it has the appointment, and no cached series may go on the strength
/// of a pairing the answer can't support (#1270 review).
#[test]
fn a_by_name_negative_in_a_batch_that_names_nobody_is_confirmed_on_its_own() {
    use super::rules_tests::Script;
    use crate::standin::response;
    let client = calendar_client();
    let nameless = r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:Subject>Nameless</t:Subject></t:CalendarItem></m:Items></m:GetItemResponseMessage>"#;
    let not_found =
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#;
    let has_it = r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:ItemId Id="s-b" ChangeKey="k-2"/><t:UID>uid-b</t:UID><t:Start>2026-11-02T10:00:00Z</t:Start><t:End>2026-11-02T11:00:00Z</t:End></t:CalendarItem></m:Items></m:GetItemResponseMessage>"#;
    let server = Script::new(&[response("GetItem", &format!("{nameless}{not_found}")), response("GetItem", has_it)]);
    let mut run = directory_run(&client, &server);
    let mut room = EventsRoom::new();
    let (mut changed, mut answered) = (Vec::new(), BTreeSet::new());
    let ids = ["s-a".to_owned(), "s-b".to_owned()];
    let by_name = ["s-b".to_owned()];
    let Some(Ok((events, whole, gone))) = crate::standin::block_on(run.read_whole(
        &ids,
        &mut room,
        &by_name,
        &BTreeSet::new(),
        &mut changed,
        &|_| true,
        &mut answered,
        &mut BTreeSet::new(),
    )) else {
        panic!("the read didn't answer")
    };
    assert!(gone.is_empty(), "the batch's not-found is nobody's word while a row names nothing: {gone:?}");
    assert!(events.iter().any(|e| e.id == "s-b"), "asked on its own the server has the appointment: {events:?}");
    assert!(!whole, "the row that named nothing stays unread");
    assert_eq!(server.asked().len(), 2, "the negative was asked again one at a time");
}

/// A mail sign-in that's turned down skips the directory phase altogether: a public-folder
/// listing asked in that request is settled as failed with its own token all the same, so the
/// dialog doesn't wait on a result that is never sent. A request that asked no listing gets no
/// directory piece either way (#1270 review round 30).
#[test]
fn a_skipped_directory_phase_still_settles_an_asked_browse() {
    let standin = crate::standin::StandIn::new();
    let wrong = crate::Client::new("https://mail.example.org/EWS/Exchange.asmx", crate::Secret::basic("ada", "not-the-password").unwrap()).unwrap();
    let asked = mailcraft_model::sync::EwsMailRequest {
        email: "ada@example.org".into(),
        url: "https://mail.example.org/EWS/Exchange.asmx".into(),
        list_folders: true,
        directory: Some(Box::new(mailcraft_model::sync::EwsDirectoryRequest {
            account: 1,
            email: "ada@example.org".into(),
            browse_public: true,
            browse_token: 9,
            ..Default::default()
        })),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut pieces = Vec::new();
    crate::standin::block_on(crate::sync_mail(&wrong, &standin, &asked, &cancel, &mut |_| true, &mut |piece| pieces.push(piece))).unwrap();
    let settled =
        pieces.iter().find_map(|piece| piece.directory.as_deref()).expect("the asked browse is settled even though the directory phase never came");
    assert!(
        settled.public_browsed && settled.public_browse_token == 9 && settled.public_listing.is_none(),
        "failed, under the asked request's own token: {settled:?}"
    );
    assert!(!settled.errors.is_empty(), "and said as failed: {:?}", settled.errors);
    // (A browse nobody asked for makes no result of its own.)
    let plain = mailcraft_model::sync::EwsMailRequest {
        directory: Some(Box::new(mailcraft_model::sync::EwsDirectoryRequest {
            account: 1,
            email: "ada@example.org".into(),
            calendars: true,
            ..Default::default()
        })),
        ..asked
    };
    let mut pieces = Vec::new();
    crate::standin::block_on(crate::sync_mail(&wrong, &standin, &plain, &cancel, &mut |_| true, &mut |piece| pieces.push(piece))).unwrap();
    assert!(pieces.iter().all(|piece| piece.directory.is_none()), "no browse asked, no browse settled: {pieces:?}");
}

/// A row that answers an expected series as a kind the stretch doesn't want says the same thing
/// as a "not found" for this read. When a later row-by-row confirmation stops the run — a 401
/// behind it — the stop returns before `took` ever sees the batch, and the caller's own
/// `changed_kind` list dies with it; the `said_gone` sink is what survives, so kind flips ride
/// it too (#1270 review round 36).
#[test]
fn a_kind_flip_is_carried_over_a_stop_in_the_row_by_row_asks() {
    use crate::standin::response;

    /// Answers 200 with its written-down answers and HTTP 401 after they run out.
    struct Until401 {
        answers: Mutex<std::collections::VecDeque<String>>,
    }
    impl crate::http::HttpExchange for Until401 {
        fn exchange(
            &self,
            _request: &crate::http::HttpRequest,
        ) -> impl Future<Output = Result<crate::http::HttpResponse, crate::http::TransportError>> {
            let body = self.answers.lock().unwrap().pop_front();
            ready(match body {
                Some(body) => Ok(crate::http::HttpResponse::new(200, body.into_bytes())),
                None => Ok(crate::http::HttpResponse::new(401, Vec::new())),
            })
        }
    }

    let failed = || {
        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorMailboxStoreUnavailable</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#.to_owned()
    };
    let single = r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:ItemId Id="s-flip" ChangeKey="k"/><t:Start>2026-11-02T10:00:00Z</t:Start><t:End>2026-11-02T11:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem></m:Items></m:GetItemResponseMessage>"#;
    let server = Until401 {
        answers: Mutex::new(std::collections::VecDeque::from([
            response("GetItem", &format!("{}{}", failed(), failed())),
            response("GetItem", single),
        ])),
    };
    let client = calendar_client();
    let mut run = directory_run(&client, &server);
    let mut room = EventsRoom::new();
    let (mut changed, mut answered, mut said_gone) = (Vec::new(), BTreeSet::new(), BTreeSet::new());
    let ids = ["s-flip".to_owned(), "s-stop".to_owned()];
    let by_name = ["s-flip".to_owned(), "s-stop".to_owned()];
    let expected = BTreeSet::from(["s-flip".to_owned(), "s-stop".to_owned()]);
    // (Both rows come back failed, so both are read again one at a time: the first answers as a
    // single appointment where a series was expected, the second's ask meets the 401.)
    let stop = crate::standin::block_on(run.read_whole(
        &ids,
        &mut room,
        &by_name,
        &expected,
        &mut changed,
        &|e| e.kind == RemoteEventKind::SeriesMaster,
        &mut answered,
        &mut said_gone,
    ));
    assert!(matches!(stop, Some(Err(Asked::Stop(Stop::Auth)))), "the second row's ask meets 401");
    assert_eq!(said_gone, BTreeSet::from(["s-flip".to_owned()]), "the kind flip the batch never reached rides the stop: {said_gone:?}");
}

/// A mixed batch: one row answers an expected series whole — as a kind the stretch doesn't
/// want — while the next row fails and, asked about by name, is read again and meets a 401.
/// The stop returns from inside the confirmation loop, before `took` ever sees the batch, so
/// the answered row's kind flip must already stand in the `said_gone` sink the moment its row
/// comes back (#1270 review round 37).
#[test]
fn a_kind_flip_the_batch_answered_is_carried_over_a_stop_in_the_same_batch() {
    use crate::standin::response;

    /// Answers 200 with its written-down answers and HTTP 401 after they run out.
    struct Until401 {
        answers: Mutex<std::collections::VecDeque<String>>,
    }
    impl crate::http::HttpExchange for Until401 {
        fn exchange(
            &self,
            _request: &crate::http::HttpRequest,
        ) -> impl Future<Output = Result<crate::http::HttpResponse, crate::http::TransportError>> {
            let body = self.answers.lock().unwrap().pop_front();
            ready(match body {
                Some(body) => Ok(crate::http::HttpResponse::new(200, body.into_bytes())),
                None => Ok(crate::http::HttpResponse::new(401, Vec::new())),
            })
        }
    }

    let single = r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:ItemId Id="s-mix" ChangeKey="k"/><t:Start>2026-11-02T10:00:00Z</t:Start><t:End>2026-11-02T11:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType></t:CalendarItem></m:Items></m:GetItemResponseMessage>"#;
    let failed = r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorMailboxStoreUnavailable</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#;
    let server = Until401 { answers: Mutex::new(std::collections::VecDeque::from([response("GetItem", &format!("{single}{failed}"))])) };
    let client = calendar_client();
    let mut run = directory_run(&client, &server);
    let mut room = EventsRoom::new();
    let (mut changed, mut answered, mut said_gone) = (Vec::new(), BTreeSet::new(), BTreeSet::new());
    let ids = ["s-mix".to_owned(), "s-stop".to_owned()];
    let by_name = ["s-stop".to_owned()];
    let expected = BTreeSet::from(["s-mix".to_owned(), "s-stop".to_owned()]);
    // (The batch answers `s-mix` as a single where a series was expected and fails `s-stop`'s
    // row; only the failed one is read again, and that ask meets the 401.)
    let stop = crate::standin::block_on(run.read_whole(
        &ids,
        &mut room,
        &by_name,
        &expected,
        &mut changed,
        &|e| e.kind == RemoteEventKind::SeriesMaster,
        &mut answered,
        &mut said_gone,
    ));
    assert!(matches!(stop, Some(Err(Asked::Stop(Stop::Auth)))), "the by-name ask meets 401");
    assert!(changed.is_empty(), "the stop returns before `took` ever sees the batch");
    assert_eq!(said_gone, BTreeSet::from(["s-mix".to_owned()]), "the kind flip the batch answered rides the stop: {said_gone:?}");
}
