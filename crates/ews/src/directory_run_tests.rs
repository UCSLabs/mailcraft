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
                let text = text.replacen("</t:Folders>", &format!("{extra}</t:Folders>"), 1);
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

/// A contact that doesn't fit the run's bytes is refused for itself alone: the slots stay for
/// copies that do fit and for a confirmation that hands bytes back, and the room only counts as
/// spent when the bytes left hold no contact at all (#2416, #1270 review round 36).
#[test]
fn a_contact_that_does_not_fit_leaves_the_room_for_the_ones_that_do() {
    let small = RemoteContact::default();
    let big = RemoteContact { notes: "n".repeat(1000), ..Default::default() };
    let mut room = ContactsRoom { contacts: 10, bytes: kept_bytes(&small), ..ContactsRoom::new(0) };
    assert!(!room.spend(&big, true), "a copy bigger than the bytes left fits nowhere");
    assert!(!room.spent(), "and the bytes left still hold the smallest contact");
    assert!(room.spend(&small, true), "the next copy of a fitting size is still kept");
    assert!(room.spent(), "its bytes spent, the room is spent");
    // Room left for no contact at all is spent.
    assert!(ContactsRoom { contacts: 10, bytes: kept_bytes(&small) - 1, ..ContactsRoom::new(0) }.spent());
    assert!(!ContactsRoom { contacts: 10, bytes: kept_bytes(&small), ..ContactsRoom::new(0) }.spent());
}

/// What a handed-back contact leaves shows in `spare`: a retry round that brought no contact of
/// its own sees the room grow and keeps going, so a waiting book whose contact now fits gets
/// its turn in the next round instead of standing behind a room the loop took for gone
/// (#1270 review).
#[test]
fn a_handed_back_contact_grows_the_rooms_spare() {
    let small = RemoteContact::default();
    let big = RemoteContact { notes: "n".repeat(1000), ..Default::default() };
    let mut room = ContactsRoom { contacts: 0, bytes: kept_bytes(&small) - 1, ..ContactsRoom::new(0) };
    assert!(room.spent(), "the round starts with a spent room");
    let before = room.spare();
    room.free(&big);
    let after = room.spare();
    assert!(after > before, "the handed-back bytes stand spare: {before:?} -> {after:?}");
    assert!(!room.spent(), "and a contact fits the room again");
}

/// A replacement that only hands bytes back is progress for the retry rounds too: the slot
/// count stands still and `spare` grows anyway — a loop that only watched the count would stop
/// while a smaller copy was freeing room for a waiting book (#1270 review).
#[test]
fn a_smaller_replacement_grows_the_spare_without_a_slot() {
    let contact = |notes: usize| RemoteContact { id: "c-1".into(), change_key: "k2".into(), notes: "n".repeat(notes), ..Default::default() };
    let mut kept = vec![contact(1_000)];
    let old: std::collections::HashMap<String, usize> = kept.iter().map(|c| (c.id.clone(), kept_bytes(c))).collect();
    let mut room = ContactsRoom { contacts: 0, bytes: 5, ..ContactsRoom::new(0) };
    let before = room.spare();
    room.adopt(&mut kept, &old, vec![contact(10)], true);
    let after = room.spare();
    assert_eq!(after.0, before.0, "no contact slot comes back from a replacement");
    assert!(after.1 > before.1, "the bytes the smaller copy gives back stand spare: {before:?} -> {after:?}");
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

#[test]
fn the_own_books_leave_the_picked_public_books_their_half() {
    // (A run that reads picked public books keeps half its room for them: the account's own
    // books read up to it, no further (#1270 review).)
    let mut room = ContactsRoom::new(1);
    let small = RemoteContact { id: "c-1".into(), ..Default::default() };
    let mut kept = 0usize;
    while room.spend(&small, true) {
        kept = kept.saturating_add(1);
    }
    assert_eq!(kept, MAX_CONTACTS_RUN / 2);
    assert!(!room.spent());
    // (The kept half is the public books' to use.)
    assert!(room.spend(&small, false));
    // (Without picks nothing is kept back.)
    let mut plain = ContactsRoom::new(0);
    assert!(plain.spend(&small, true));
}

#[test]
fn each_picked_book_gets_its_share_of_the_room() {
    let room = ContactsRoom::new(2);
    assert_eq!(room.share(2), (MAX_CONTACTS_RUN / 2, MAX_CONTACT_BYTES_RUN / 2));
    assert_eq!(room.share(1), (MAX_CONTACTS_RUN, MAX_CONTACT_BYTES_RUN));
    // (One book of zero books left still gets what stands, not nothing.)
    assert_eq!(room.share(0), (MAX_CONTACTS_RUN, MAX_CONTACT_BYTES_RUN));
}

#[test]
fn an_own_book_past_the_reserve_knows_it_is_done() {
    // (Once the own books have taken all their books may take, another one must not even be
    // listed: the requests would fetch contacts the run can't keep (#1270 review).)
    let mut room = ContactsRoom::new(1);
    let small = RemoteContact { id: "c-1".into(), ..Default::default() };
    assert!(!room.own_spent());
    while room.spend(&small, true) {}
    assert!(room.own_spent(), "the own reads are done at the reserve");
    assert!(!room.spent(), "the reserve still stands for the picked books");
    // (Without picks the own reads are done only when the room is.)
    let mut plain = ContactsRoom::new(0);
    assert!(!plain.own_spent());
    while plain.spend(&small, true) {}
    assert!(plain.own_spent());
    assert!(plain.spent());
}

/// Full own calendars leave the picked public ones their quarter of the run's events.
#[test]
fn the_own_calendars_leave_the_picked_public_ones_a_quarter() {
    let small = RemoteEvent::default();
    let mut room = EventsRoom::keeping_back(1);
    let mut kept = 0usize;
    while room.spend(&small) {
        kept += 1;
    }
    assert_eq!(kept, MAX_EVENTS_RUN - MAX_EVENTS_RUN / 4);
    assert!(room.spent(), "the own reads are done at the reserve");
    room.release();
    assert!(!room.spent() && room.spend(&small));
    // An own event too big for what isn't kept back doesn't take the reserve with it.
    let mut room = EventsRoom { bytes: MAX_EVENT_BYTES_RUN / 4 + 1, ..EventsRoom::keeping_back(1) };
    assert!(!room.spend(&small) && room.spent());
    room.release();
    assert!(room.spend(&small));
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
    let (mut out, mut gone, mut changed) = (Vec::new(), Vec::new(), Vec::new());
    assert!(took(&ids, items, &mut out, &mut gone, &mut Vec::new(), &mut Vec::new(), &mut changed, &mut room, &[], &[], &|e| e.start < 2_000
        && e.end >= 500));
    assert_eq!(out.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["now"]);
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
    let (mut out, mut gone, mut changed) = (Vec::new(), Vec::new(), Vec::new());
    assert!(took(&ids, items, &mut out, &mut gone, &mut Vec::new(), &mut Vec::new(), &mut changed, &mut room, &known, &known, &|e| e.kind
        == RemoteEventKind::SeriesMaster
        || (e.start < 2_000 && e.end >= 500)));
    assert!(out.is_empty(), "the out-of-window single takes no room of the stretch");
    assert_eq!(changed, ["s-1"]);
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
    let expected = ["s-2".to_owned()];
    let items = vec![directory::Got::Item(Box::new(single))];
    let (mut out, mut gone, mut changed) = (Vec::new(), Vec::new(), Vec::new());
    // (The `by_name` set is empty: the listing named this id, so it wasn't asked about by name.
    // ItemNotFound keeps its narrower rule — `gone` stays gated by `by_name` — while the kind
    // change rides the full expected set.)
    assert!(took(&ids, items, &mut out, &mut gone, &mut Vec::new(), &mut Vec::new(), &mut changed, &mut room, &[], &expected, &|e| e.kind
        == RemoteEventKind::SeriesMaster
        || (e.start < 2_000 && e.end >= 500)));
    assert!(out.is_empty());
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
    let expected = ["s-3".to_owned()];
    let items = vec![directory::Got::Gone];
    let (mut out, mut gone, mut changed) = (Vec::new(), Vec::new(), Vec::new());
    assert!(
        !took(&ids, items, &mut out, &mut gone, &mut Vec::new(), &mut Vec::new(), &mut changed, &mut room, &[], &expected, &|e| e.start < 2_000
            && e.end >= 500),
        "an expected id that isn't `by_name` doesn't answer with a gone of its own"
    );
    assert_eq!(gone, ["s-3"], "it is still told as gone — for the caller that reads a whole answer");
}

/// The own books are done when no contact's bytes fit before the public books' share either.
#[test]
fn the_own_reads_stop_at_the_byte_reserve_too() {
    let small = RemoteContact::default();
    let room = ContactsRoom { bytes: MAX_CONTACT_BYTES_RUN / 2 + kept_bytes(&small) - 1, ..ContactsRoom::new(1) };
    assert!(room.own_spent() && !room.spent());
    assert!(!ContactsRoom { bytes: MAX_CONTACT_BYTES_RUN / 2 + kept_bytes(&small), ..ContactsRoom::new(1) }.own_spent());
}

/// A contact read again takes its old copy's place and room, and no other's.
#[test]
fn a_contact_read_again_takes_its_old_copys_place_only() {
    let contact =
        |id: &str, key: &str, notes: usize| RemoteContact { id: id.into(), change_key: key.into(), notes: "n".repeat(notes), ..Default::default() };
    let mut kept = vec![contact("a", "k1", 0), contact("b", "k1", 0)];
    let old: std::collections::HashMap<String, usize> = kept.iter().map(|c| (c.id.clone(), kept_bytes(c))).collect();
    // One that comes replaces its copy and counts only the difference; one a read with a hole
    // didn't bring keeps its copy and its room.
    let mut room = ContactsRoom { contacts: 0, bytes: 5, ..ContactsRoom::new(0) };
    assert!(!room.adopt(&mut kept, &old, vec![contact("a", "k2", 3)], false));
    assert_eq!((room.contacts, room.bytes), (0, 2));
    assert_eq!(kept.iter().map(|c| c.change_key.as_str()).collect::<Vec<_>>(), ["k2", "k1"]);
    // One too big for what is free keeps the old copy.
    assert!(!room.adopt(&mut kept, &old, vec![contact("b", "k2", 100)], false));
    assert_eq!(kept[1].change_key, "k1");
    // With the read whole, one that didn't come is gone and frees its place.
    let b_bytes = kept_bytes(&kept[1]);
    assert!(room.adopt(&mut kept, &[("b".to_owned(), b_bytes)].into(), Vec::new(), true));
    assert_eq!(kept.len(), 1);
    assert_eq!((room.contacts, room.bytes), (1, 2 + b_bytes));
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

/// A replacement that shrinks makes the room one that grows needs, whatever order they come in.
#[test]
fn a_shrinking_replacement_makes_room_for_a_growing_one() {
    let contact =
        |id: &str, key: &str, notes: usize| RemoteContact { id: id.into(), change_key: key.into(), notes: "n".repeat(notes), ..Default::default() };
    let mut kept = vec![contact("a", "k1", 0), contact("b", "k1", 20)];
    let old: std::collections::HashMap<String, usize> = kept.iter().map(|c| (c.id.clone(), kept_bytes(c))).collect();
    let mut room = ContactsRoom { contacts: 0, bytes: 10, ..ContactsRoom::new(0) };
    assert!(room.adopt(&mut kept, &old, vec![contact("a", "k2", 20), contact("b", "k2", 0)], true));
    assert_eq!(room.bytes, 10);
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
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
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

/// As [`find_ok`], with the server's count of the whole listing alongside.
fn find_ok_total(items: &str, last: bool, total: u32) -> String {
    find_ok_text_total(items, last, &total.to_string())
}

/// As [`find_ok_total`], with the count as the server writes it: also one that isn't a number.
fn find_ok_text_total(items: &str, last: bool, total: &str) -> String {
    crate::standin::response(
        "FindItem",
        &format!(
            r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="{last}" TotalItemsInView="{total}"><t:Items>{items}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#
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
    let mut cut = Vec::new();
    let mut unlisted = Vec::new();
    let Some(Ok(_)) = crate::standin::block_on(run.read_calendars(&request, None, &mut out, &mut room, &mut cut, &mut unlisted)) else {
        panic!("the calendars weren't read")
    };
    let list = out.calendars.unwrap();
    assert!(cut.is_empty(), "nothing was cut short: {}", cut.len());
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
    let mut cut = Vec::new();
    let mut unlisted = Vec::new();
    let Some(Ok(_)) = crate::standin::block_on(run.read_calendars(&request, None, &mut out, &mut room, &mut cut, &mut unlisted)) else {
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

/// The ordinary group isn't only on the list: a kept download names the group its ask came in
/// under, and a calendar the spent room left unread comes back in the retry list under it — so
/// the engine answers both where a mirror of the same server id can't take the retry's days
/// (#1270 review round 21).
#[test]
fn a_generated_cut_and_its_kept_downloads_carry_the_ordinary_group() {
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
    // (Room for exactly the one appointment of the first calendar: the second is cut before its
    // read and waits in the retry list.)
    let mut room = EventsRoom { events: 1, ..EventsRoom::new() };
    let mut cut = Vec::new();
    let mut unlisted = Vec::new();
    let Some(Ok(_)) = crate::standin::block_on(run.read_calendars(&request, None, &mut out, &mut room, &mut cut, &mut unlisted)) else {
        panic!("the calendars weren't read")
    };
    assert_eq!(cut.len(), 1, "the second calendar waits for its read: {:?}", cut.iter().map(|c| &c.calendar).collect::<Vec<_>>());
    assert!(!out.events.is_empty(), "the first calendar keeps its download");
    assert!(
        out.events.iter().all(|d| d.group == "My Calendars"),
        "a kept download names the group its ask came in under: {:?}",
        out.events.iter().map(|d| (&d.calendar, d.group.as_str())).collect::<Vec<_>>()
    );
    assert!(
        cut.iter().all(|c| c.group == "My Calendars"),
        "the retry ask goes out under the ordinary group, not groupless where a mirror could answer: {:?}",
        cut.iter().map(|c| (&c.calendar, c.group.as_str())).collect::<Vec<_>>()
    );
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
    let mut cut = Vec::new();
    let mut unlisted = Vec::new();
    let Some(Ok(_)) = crate::standin::block_on(run.read_calendars(&request, None, &mut out, &mut room, &mut cut, &mut unlisted)) else {
        panic!("the calendars weren't read")
    };
    assert_eq!(cut.len(), 1, "the second calendar waits for its read: {:?}", cut.iter().map(|c| &c.calendar).collect::<Vec<_>>());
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
    let mut cut = Vec::new();
    let mut unlisted = Vec::new();
    let Some(Ok(_)) = crate::standin::block_on(run.read_calendars(&request, None, &mut out, &mut room, &mut cut, &mut unlisted)) else {
        panic!("the calendars weren't read")
    };
    assert!(cut.is_empty(), "both calendars were read: {}", cut.len());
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

/// What the server did to a two-page contacts listing between its pages.
#[derive(Clone, Copy)]
enum Book {
    /// Each page leads with the entry the page before ended with: nothing moved.
    Steady,
    /// The second page leads with the entry after the one the first ended with — what the
    /// listing looks like when a contact was deleted while it was being read.
    Shifted,
    /// The first page ends with a distribution list and the page after leads with it again:
    /// what a group standing at the page boundary looks like on the server.
    GroupAtEdge,
    /// The first page ends with a group the server gave no id and the page after leads with
    /// it: the overlap it stands for can't be checked against anything.
    IdlessTail,
    /// The pages line up, but the page after leads with a group the server gave no id: its
    /// first listed entry can't be named, so the overlap can't be confirmed either.
    IdlessLead,
    /// The first page holds a single entry and isn't the last: it steps whole, and the page
    /// after it starts after that entry with nothing to check it against.
    OneEntry,
    /// The pages line up, but the last one counts the listing fuller than the walk reached:
    /// entries it never put in front of the walk may still stand in the book.
    LyingTotal,
    /// The second page leads with the entry the step back asked for, but lists a contact from
    /// further back again inside itself: the listing moved between the requests and somebody
    /// moved up.
    RepeatInside,
    /// The pages line up, but the last one counts the listing smaller than the walk reached:
    /// the walk read contacts the count doesn't hold, so it says nothing about contacts no
    /// page brought.
    TotalUnder,
    /// The pages line up, but the last one says a count that isn't a number: the walk can't tell
    /// whether the listing holds more than it reached.
    BadTotal,
    /// The first page says a count that isn't a number, the terminal one a good count.
    BadFirstTotal,
}

/// A contacts listing as two pages, answered as `book` plays out between them.
struct PagedContacts {
    book: Book,
}

impl crate::http::HttpExchange for PagedContacts {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        assert!(body.contains("<m:FindItem"), "{body}");
        // (The exact offset asked for: three entries listed means a step back to offset 2 —
        // one page may not quietly ask where it likes. A single-entry page steps whole, so its
        // page after comes at 1; anything else at 2, and a request without a clean offset is a
        // fixture failure, not offset 0 (#1365 review).)
        let offset: u32 = body
            .split(r#"Offset=""#)
            .nth(1)
            .and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok()))
            .expect("every listing asks for an offset");
        let expected = if matches!(self.book, Book::OneEntry) { 1 } else { 2 };
        assert!(
            offset == 0 || offset == expected,
            "the page after is asked for at the overlap offset {expected} — or at 0 where the walk starts — not at {offset}"
        );
        let item = |id: &str| match id {
            "g" => "<t:DistributionList/>".to_string(),
            id if id.starts_with("d-") => format!(r#"<t:DistributionList><t:ItemId Id="{id}" ChangeKey="k"/></t:DistributionList>"#),
            id => format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#),
        };
        let page = |ids: &[&str], last: bool| {
            let items: String = ids.iter().map(|id| item(id)).collect();
            find_ok(&items, last)
        };
        let xml = match (offset, self.book) {
            (0, Book::GroupAtEdge) => page(&["c-1", "c-2", "d-1"], false),
            (0, Book::IdlessTail) => page(&["c-1", "c-2", "g"], false),
            (0, Book::OneEntry) => page(&["c-1"], false),
            (0, Book::BadFirstTotal) => find_ok_text_total(
                r#"<t:Contact><t:ItemId Id="c-1" ChangeKey="k"/></t:Contact><t:Contact><t:ItemId Id="c-2" ChangeKey="k"/></t:Contact><t:Contact><t:ItemId Id="c-3" ChangeKey="k"/></t:Contact>"#,
                false,
                "bad",
            ),
            (0, _) => page(&["c-1", "c-2", "c-3"], false),
            (_, Book::Steady) => page(&["c-3", "c-4"], true),
            (_, Book::Shifted) => page(&["c-4", "c-5"], true),
            (_, Book::GroupAtEdge) => page(&["d-1", "c-3"], true),
            (_, Book::IdlessTail) => page(&["g", "c-3"], true),
            (_, Book::IdlessLead) => page(&["g", "c-3", "c-4"], true),
            // (c-2 is gone from the server's list: whoever took its place is never seen.)
            (_, Book::OneEntry) => page(&["c-3", "c-4"], true),
            // (The seam lines up at the head; inside the page, c-2 stands twice — the listing
            // moved and whoever took its place was stepped over.)
            (_, Book::RepeatInside) => page(&["c-3", "c-2", "c-4"], true),
            // (The pages hold still, but the terminal one counts five entries where the walk
            // ended with four: an entry no page brought may still stand in the book.)
            (_, Book::LyingTotal) => find_ok_total(
                r#"<t:Contact><t:ItemId Id="c-3" ChangeKey="k"/></t:Contact><t:Contact><t:ItemId Id="c-4" ChangeKey="k"/></t:Contact>"#,
                true,
                5,
            ),
            // (The walk ended with four distinct contacts, the terminal page counts two: entries
            // the walk never saw can't be judged gone against a count that doesn't even hold
            // what it brought.)
            (_, Book::BadTotal) => find_ok_text_total(
                r#"<t:Contact><t:ItemId Id="c-3" ChangeKey="k"/></t:Contact><t:Contact><t:ItemId Id="c-4" ChangeKey="k"/></t:Contact>"#,
                true,
                "bad",
            ),
            (_, Book::BadFirstTotal) => find_ok_total(
                r#"<t:Contact><t:ItemId Id="c-3" ChangeKey="k"/></t:Contact><t:Contact><t:ItemId Id="c-4" ChangeKey="k"/></t:Contact>"#,
                true,
                4,
            ),
            (_, Book::TotalUnder) => find_ok_total(
                r#"<t:Contact><t:ItemId Id="c-3" ChangeKey="k"/></t:Contact><t:Contact><t:ItemId Id="c-4" ChangeKey="k"/></t:Contact>"#,
                true,
                2,
            ),
        };
        Ok(crate::http::HttpResponse::new(200, xml.into_bytes()))
    }
}

/// A listing walked page by page is whole only while each page leads with the entry the page
/// before ended with: after a shift the plain step ahead steps over whoever moved up, and a list
/// taken over such a shift must not say a live contact is gone (#1365 review).
#[test]
fn a_shifted_contacts_listing_is_not_whole() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-1").unwrap(),
        change_key: None,
        display_name: "People".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let steady = PagedContacts { book: Book::Steady };
    let mut run = directory_run(&client, &steady);
    let Some(Ok((ids, whole))) = crate::standin::block_on(run.list_book(&folder, None)) else { panic!("the book wasn't listed") };
    assert!(whole, "pages that hold still are whole");
    assert_eq!(ids.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["c-1", "c-2", "c-3", "c-4"], "the stepped-back entry is not kept twice");
    let shifted = PagedContacts { book: Book::Shifted };
    let mut run = directory_run(&client, &shifted);
    let Some(Ok((ids, whole))) = crate::standin::block_on(run.list_book(&folder, None)) else { panic!("the book wasn't listed") };
    assert!(!whole, "a listing that shifted between its pages says nothing: {ids:?}");
}

/// A listing stays whole when a distribution list stands at a page boundary: the step back
/// re-lists the group itself, the raw page-boundary ids line up, and no contact moved — a
/// listing checked against the contacts alone would cry shift on every refresh and leave
/// server-side deletions unapplied (#1365 review).
#[test]
fn a_page_ending_with_a_group_is_still_whole() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-1").unwrap(),
        change_key: None,
        display_name: "People".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let steady = PagedContacts { book: Book::GroupAtEdge };
    let mut run = directory_run(&client, &steady);
    let Some(Ok((ids, whole))) = crate::standin::block_on(run.list_book(&folder, None)) else { panic!("the book wasn't listed") };
    assert!(whole, "a group at the boundary is re-listed, not read as a shift: {ids:?}");
    assert_eq!(ids.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["c-1", "c-2", "c-3"], "the group takes no contact's place");
}

/// A page that ends with a group the server gave no id can't say what its last entry was: the
/// step back overlaps an entry nobody can name, and the page after it could lead with anything —
/// a listing walked over that must not say a live contact is gone (#1365 review).
#[test]
fn a_page_ending_with_an_idless_group_is_not_whole() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-1").unwrap(),
        change_key: None,
        display_name: "People".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let idless = PagedContacts { book: Book::IdlessTail };
    let mut run = directory_run(&client, &idless);
    let Some(Ok((ids, whole))) = crate::standin::block_on(run.list_book(&folder, None)) else { panic!("the book wasn't listed") };
    assert!(!whole, "the overlap with a nameless group can't be checked: {ids:?}");
}

/// A page that leads with a group the server gave no id can't confirm its overlap either: the
/// id of a later item must never stand in for the name of its first listed entry — with one,
/// the run would take a shifted listing for a steady one (#1365 review).
#[test]
fn a_page_leading_with_an_idless_group_is_not_whole() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-1").unwrap(),
        change_key: None,
        display_name: "People".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let idless = PagedContacts { book: Book::IdlessLead };
    let mut run = directory_run(&client, &idless);
    let Some(Ok((ids, whole))) = crate::standin::block_on(run.list_book(&folder, None)) else { panic!("the book wasn't listed") };
    assert!(!whole, "the page's first listed entry stays nameless: {ids:?}");
}

/// A page of a single entry steps whole: the page after it starts after that entry with nothing
/// to check it against. When the server deleted the entry between the two requests, its
/// neighbour moves up and the plain step ahead goes over it — a listing walked over such a
/// boundary must not say a live contact is gone (#1270 review).
#[test]
fn a_page_of_one_entry_leaves_the_next_boundary_unverified() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-1").unwrap(),
        change_key: None,
        display_name: "People".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let one = PagedContacts { book: Book::OneEntry };
    let mut run = directory_run(&client, &one);
    let Some(Ok((ids, whole))) = crate::standin::block_on(run.list_book(&folder, None)) else { panic!("the book wasn't listed") };
    assert_eq!(ids.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["c-1", "c-3", "c-4"], "the walk moves on rather than standing still");
    assert!(!whole, "the page after a one-entry page can't be checked against anything: {ids:?}");
}

/// A terminal page whose count promises entries past where the walk ended: an entry the server
/// counted but never put in front of the walk may still stand in the book unseen, so the listing
/// may not say what became of what it did bring (#1270 review).
#[test]
fn a_terminal_page_counting_more_than_the_walk_reached_is_not_whole() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-1").unwrap(),
        change_key: None,
        display_name: "People".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let lying = PagedContacts { book: Book::LyingTotal };
    let mut run = directory_run(&client, &lying);
    let Some(Ok((ids, whole))) = crate::standin::block_on(run.list_book(&folder, None)) else { panic!("the book wasn't listed") };
    assert_eq!(ids.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["c-1", "c-2", "c-3", "c-4"], "what the pages did bring stands");
    assert!(!whole, "the count promises an entry no page brought: the listing says nothing about deletions: {ids:?}");
}

/// A terminal page whose count can't be read leaves the own book without its completeness: the
/// contacts it named stand, but nothing is taken for gone on a count nobody can check (#1270
/// review).
#[test]
fn an_unreadable_total_on_the_terminal_page_is_not_whole() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-1").unwrap(),
        change_key: None,
        display_name: "People".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let bad = PagedContacts { book: Book::BadTotal };
    let mut run = directory_run(&client, &bad);
    let Some(Ok((ids, whole))) = crate::standin::block_on(run.list_book(&folder, None)) else { panic!("the book wasn't listed") };
    assert_eq!(ids.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["c-1", "c-2", "c-3", "c-4"], "what the pages did bring stands");
    assert!(!whole, "an unreadable count is no evidence of deletions: {ids:?}");
}

/// An unreadable count on an early page is not forgotten when the terminal page's count is fine:
/// the own book isn't whole, so nothing is taken for gone from the listing (#1270 review).
#[test]
fn an_unreadable_total_on_an_early_page_is_not_whole() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-1").unwrap(),
        change_key: None,
        display_name: "People".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let bad = PagedContacts { book: Book::BadFirstTotal };
    let mut run = directory_run(&client, &bad);
    let Some(Ok((ids, whole))) = crate::standin::block_on(run.list_book(&folder, None)) else { panic!("the book wasn't listed") };
    assert_eq!(ids.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["c-1", "c-2", "c-3", "c-4"], "what the pages did bring stands");
    assert!(!whole, "the first page's unreadable count is no evidence of deletions: {ids:?}");
}

/// The own-book reader refuses a terminal page whose count falls below the distinct contacts the
/// walk read, like the public reader: a count that doesn't even hold what the pages brought says
/// nothing about the contacts none of them brought (#1270 review).
#[test]
fn a_terminal_page_counting_fewer_contacts_than_the_walk_read_is_not_whole() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-1").unwrap(),
        change_key: None,
        display_name: "People".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let under = PagedContacts { book: Book::TotalUnder };
    let mut run = directory_run(&client, &under);
    let Some(Ok((ids, whole))) = crate::standin::block_on(run.list_book(&folder, None)) else { panic!("the book wasn't listed") };
    assert_eq!(ids.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["c-1", "c-2", "c-3", "c-4"], "what the pages did bring stands");
    assert!(!whole, "the count holds less than the walk read: the listing says nothing about deletions: {ids:?}");
}

/// Answer every `GetItem` with `c-r-1` as the server now has it: a body far beyond the small
/// one the run held.
struct Grower;

impl crate::http::HttpExchange for Grower {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        if body.contains("<m:GetItem") && body.contains("Id=\"c-r-1\"") {
            let notes = "x".repeat(10_000);
            return Ok(crate::http::HttpResponse::new(
                200,
                crate::standin::response(
                    "GetItem",
                    &format!(
                        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                         <m:Items><t:Contact><t:ItemId Id=\"c-r-1\" ChangeKey=\"K2\"/><t:DisplayName>Grower</t:DisplayName>\
                         <t:TextBody>{notes}</t:TextBody></t:Contact></m:Items></m:GetItemResponseMessage>"
                    ),
                )
                .into_bytes(),
            ));
        }
        Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindItem", "").into_bytes()))
    }
}

/// A held contact that outgrew its place says so as a capacity cut, not as a finished read:
/// the listing can be whole while the re-read had no room — and a later round, once other
/// books hand their bytes back, can hold the grown one (#1270 review).
#[test]
fn a_reread_the_room_cannot_hold_reports_a_capacity_cut() {
    let client = calendar_client();
    let mut run = directory_run(&client, &Grower);
    let held = RemoteContact { id: "c-r-1".into(), change_key: "K1".into(), ..Default::default() };
    let changed = [("c-r-1".to_owned(), "K2".to_owned())];
    let mut kept = vec![held.clone()];
    // (Room for the contact as it was held — and nothing for the body it grew.)
    let mut tight = ContactsRoom { contacts: 10, bytes: kept_bytes(&held) + 16, ..ContactsRoom::new(0) };
    let Some(Ok((whole, cut, _))) = crate::standin::block_on(run.reread_contacts(&mut kept, &changed, &mut tight, &mut Vec::new())) else {
        panic!("the re-read didn't answer")
    };
    assert!(!whole, "the grown contact isn't in the run yet");
    assert!(cut, "and the room, not the server, is why: the book is worth another round");
    // (The same re-read where the room has room to spare stands whole and asks for nothing.)
    let mut spare = ContactsRoom::new(0);
    let Some(Ok((whole, cut, _))) = crate::standin::block_on(run.reread_contacts(&mut kept, &changed, &mut spare, &mut Vec::new())) else {
        panic!("the re-read didn't answer")
    };
    assert!(whole && !cut, "with room the re-read stands whole: {whole}, {cut}");
}

/// A re-read that confirms one held contact gone while another is refused hands the confirmed
/// removal to its caller — the copy it removes there takes its room back with it — while the
/// refused one keeps its old copy and the read stays incomplete (#1270 review round 26).
#[test]
fn a_reread_hands_the_confirmed_removal_to_its_caller() {
    struct GoneAndDenied;
    impl crate::http::HttpExchange for GoneAndDenied {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let messages: String = ["c-r-1", "c-r-2"]
                .iter()
                .filter(|id| body.contains(&format!(r#"Id="{id}""#)))
                .map(|id| match *id {
                    "c-r-1" => r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Gone.</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:GetItemResponseMessage>"#.to_owned(),
                    _ => r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Not now.</m:MessageText><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:GetItemResponseMessage>"#.to_owned(),
                })
                .collect();
            Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &GoneAndDenied);
    let mut kept = vec![
        RemoteContact { id: "c-r-1".into(), change_key: "K1".into(), ..Default::default() },
        RemoteContact { id: "c-r-2".into(), change_key: "K1".into(), ..Default::default() },
    ];
    let changed = [("c-r-1".to_owned(), "K2".to_owned()), ("c-r-2".to_owned(), "K2".to_owned())];
    let mut room = ContactsRoom::new(0);
    let before = room.spare();
    let Some(Ok((whole, _cut, missing))) = crate::standin::block_on(run.reread_contacts(&mut kept, &changed, &mut room, &mut Vec::new())) else {
        panic!("the re-read didn't answer")
    };
    assert!(!whole, "the refused one keeps the read from standing whole");
    assert_eq!(missing, ["c-r-1".to_owned()], "the confirmed removal rides the answer to its caller");
    assert!(kept.iter().any(|c| c.id == "c-r-1"), "the re-read itself leaves the copy: the caller removes it with its room");
    assert!(kept.iter().any(|c| c.id == "c-r-2"), "and the refused one keeps its old copy");
    assert_eq!(room.spare(), before, "the room moves only where a copy actually leaves");
}

/// The continuation's mailbox: a contacts root whose one book lists `c-1`, `c-2` and `c-3` on
/// one last page, and reads them cleanly. `c-9` stood in the first pass's listing and was never
/// brought — a second listing that steps over it shifted, it did not lose the contact (#1270
/// review).
struct StoodOver;

impl crate::http::HttpExchange for StoodOver {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        if body.contains("<m:GetFolder") {
            let folder = r#"<t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder>"#;
            let answer = format!(
                r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>{folder}</m:Folders></m:GetFolderResponseMessage>"#
            );
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetFolder", &answer).into_bytes()));
        }
        if body.contains("<m:FindFolder") {
            let answer = r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder></m:FindFolderResponseMessage>"#;
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", answer).into_bytes()));
        }
        if body.contains("<m:FindItem") {
            let items: String =
                ["c-1", "c-2", "c-3"].iter().map(|id| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#)).collect();
            return Ok(crate::http::HttpResponse::new(200, find_ok(&items, true).into_bytes()));
        }
        let ids: Vec<String> = body.split(r#"Id="c-"#).skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect()).collect();
        let items: String = ids
            .iter()
            .map(|n| format!(r#"<t:Contact><t:ItemId Id="c-{n}" ChangeKey="k"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"#))
            .collect();
        Ok(crate::http::HttpResponse::new(200, get_ok(&items).into_bytes()))
    }
}

/// A continuation whose second listing drops a contact the first listing named but the first
/// pass never brought must not claim the book whole: the merge would take that contact for gone
/// on the strength of a listing that only shifted (#1270 review).
#[test]
fn a_continuation_listing_that_stepped_over_a_first_listed_contact_is_not_whole() {
    let client = calendar_client();
    let out = |first_listed: Option<Vec<(String, String)>>| {
        let mut run = directory_run(&client, &StoodOver);
        let request =
            mailcraft_model::sync::EwsDirectoryRequest { account: 1, email: "ada@example.org".into(), contacts: true, ..Default::default() };
        let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
        out.contacts.push(mailcraft_model::remote::ContactsDownload {
            account: 1,
            email: "ada@example.org".into(),
            contacts: vec![
                RemoteContact { id: "c-1".into(), change_key: "k".into(), ..Default::default() },
                RemoteContact { id: "c-2".into(), change_key: "k".into(), ..Default::default() },
            ],
            folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
            ..Default::default()
        });
        let mut room = ContactsRoom::new(0);
        let mut listed = std::collections::HashMap::new();
        listed.insert(String::new(), first_listed);
        let short = vec![String::new()];
        let Some(Ok(())) =
            crate::standin::block_on(run.read_own_continuation(&request, None, &mut out, &mut room, &short, Some("people-1"), &listed))
        else {
            panic!("the continuation didn't answer")
        };
        out.contacts.into_iter().next().expect("the own book is told")
    };
    let held = |ids: &[&str]| Some(ids.iter().map(|id| (id.to_string(), "k".to_owned())).collect());
    let shifted = out(held(&["c-1", "c-2", "c-9"]));
    assert!(shifted.contacts.iter().any(|c| c.id == "c-3"), "the contact the first pass didn't reach is read now: {:?}", shifted.contacts);
    assert!(!shifted.complete, "a contact the first listing named that the second stepped over is no deletion the download may authorize");
    let steady = out(held(&["c-1", "c-2", "c-3"]));
    assert!(steady.complete, "a second listing that names what the first one did stands whole: {steady:?}");
    // (The run spent its metadata budget on other books and couldn't retain this listing; the
    // contacts are still read, but nothing may be taken for gone on a check the run can't make.)
    let unretained = out(None);
    assert!(unretained.contacts.iter().any(|c| c.id == "c-3"), "an unretained listing still reads the book on: {:?}", unretained.contacts);
    assert!(!unretained.complete, "a book the continuation can't check against its first listing isn't whole: {unretained:?}");
}

/// As [`StoodOver`], with a book of six contacts in two pages: the inventory shifted between the
/// requests, so the second page leads with the entry the step back asked for and still lets one
/// contact (`c-5`) slip between the pages, the count staying at six (#1270 review).
struct SlippedBetweenPages {
    /// The whole book on one page instead.
    single: bool,
    /// The contact `GetItem` says the server no longer has; empty when it has every one asked
    /// for.
    gone: &'static str,
    /// The contact `GetItem` answers with an error; empty when it answers every ask.
    deny: &'static str,
}

impl crate::http::HttpExchange for SlippedBetweenPages {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        if body.contains("<m:GetFolder") {
            let folder = r#"<t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder>"#;
            let answer = format!(
                r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>{folder}</m:Folders></m:GetFolderResponseMessage>"#
            );
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetFolder", &answer).into_bytes()));
        }
        if body.contains("<m:FindFolder") {
            let answer = r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder></m:FindFolderResponseMessage>"#;
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", answer).into_bytes()));
        }
        if body.contains("<m:FindItem") {
            let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            let item = |id: &str| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#);
            let xml = if self.single {
                find_ok_total(&["c-1", "c-2", "c-3"].map(item).concat(), true, 3)
            } else if offset == 0 {
                find_ok_total(&["c-1", "c-2", "c-3", "c-4"].map(item).concat(), false, 6)
            } else {
                find_ok_total(&["c-4", "c-7", "c-6"].map(item).concat(), true, 6)
            };
            return Ok(crate::http::HttpResponse::new(200, xml.into_bytes()));
        }
        let ids: Vec<String> = body.split(r#"Id="c-"#).skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect()).collect();
        let messages: String = ids
            .iter()
            .map(|n| {
                if format!("c-{n}") == self.gone {
                    // (The server has it no longer: the reader takes the contact for gone.)
                    return r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Gone.</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:GetItemResponseMessage>"#.to_owned();
                }
                if format!("c-{n}") == self.deny {
                    // (The server has it and won't say how: the reader leaves the list not whole.)
                    return r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Not now.</m:MessageText><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:GetItemResponseMessage>"#.to_owned();
                }
                format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-{n}" ChangeKey="k"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#
                )
            })
            .collect();
        Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()))
    }
}

/// A book the first pass never listed has no earlier listing to hold the continuation's to: a
/// listing of several pages that agrees with itself at the seam alone is no evidence of what the
/// book holds — a contact that slipped between the pages stays unasked, and a complete download
/// would have the merge remove its cached copy. One page can't have shifted and stays whole
/// (#1270 review).
#[test]
fn a_continuation_listing_of_several_pages_without_a_first_listing_is_not_whole() {
    let client = calendar_client();
    fn run_with<E: crate::http::HttpExchange>(
        client: &crate::Client,
        server: &E,
        first: Option<Option<Vec<(String, String)>>>,
        held: Option<&[&str]>,
    ) -> mailcraft_model::remote::ContactsDownload {
        let mut run = directory_run(client, server);
        let request = mailcraft_model::sync::EwsDirectoryRequest {
            account: 1,
            email: "ada@example.org".into(),
            contacts: true,
            contact_held: held.map(|ids| {
                vec![mailcraft_model::sync::BookHeld {
                    book: String::new(),
                    public: false,
                    ids: ids.iter().map(|id| (*id).to_owned()).collect(),
                    cursor: 0,
                }]
            }),
            ..Default::default()
        };
        let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
        out.contacts.push(mailcraft_model::remote::ContactsDownload {
            account: 1,
            email: "ada@example.org".into(),
            folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
            ..Default::default()
        });
        let mut room = ContactsRoom::new(0);
        // (None: the first pass skipped this book, no listing of it was kept.)
        let mut listed = std::collections::HashMap::new();
        if let Some(first) = first {
            listed.insert(String::new(), first);
        }
        let short = vec![String::new()];
        let Some(Ok(())) =
            crate::standin::block_on(run.read_own_continuation(&request, None, &mut out, &mut room, &short, Some("people-1"), &listed))
        else {
            panic!("the continuation didn't answer")
        };
        out.contacts.into_iter().next().expect("the own book is told")
    }
    let slipped = run_with(&client, &SlippedBetweenPages { single: false, gone: "", deny: "" }, None, None);
    assert!(slipped.contacts.iter().any(|c| c.id == "c-7"), "what the pages named is read: {:?}", slipped.contacts);
    assert!(!slipped.complete, "a listing that agrees with itself at the seam alone authorizes no removal: {slipped:?}");
    let single = run_with(&client, &SlippedBetweenPages { single: true, gone: "", deny: "" }, None, None);
    assert!(single.complete, "a listing of one page stays whole: {single:?}");
    // (A first listing that the second one contains, in the second one's very order, doesn't make
    // the seams any firmer either: the contact that slipped between the pages was in neither, and
    // a mailbox that holds one the run never saw can't be ruled out when the caller didn't say
    // what it holds.)
    let listed_first: Vec<(String, String)> = ["c-1", "c-2", "c-3", "c-4", "c-7", "c-6"].iter().map(|id| (id.to_string(), "k".to_owned())).collect();
    let contained = run_with(&client, &SlippedBetweenPages { single: false, gone: "", deny: "" }, Some(Some(listed_first.clone())), None);
    assert!(!contained.complete, "first-pass containment is no proof of absence over several pages: {contained:?}");
    // (Say what the mailbox holds, and the same containment stands whole: the contact both
    // listings stepped over is asked for by its id, comes back, and stands in the download —
    // a copy of it in the mailbox is nothing the merge need remove unseen (#1270 review).)
    let told = run_with(
        &client,
        &SlippedBetweenPages { single: false, gone: "", deny: "" },
        Some(Some(listed_first)),
        Some(&["c-1", "c-2", "c-3", "c-4", "c-7", "c-6", "c-5"]),
    );
    assert!(told.contacts.iter().any(|c| c.id == "c-5"), "the contact both listings stepped over was asked for and came back: {:?}", told.contacts);
    assert!(told.complete, "a told mailbox with every omission answered stands whole: {told:?}");
    // (And without a first listing at all the told holdings are enough on their own: every id the
    // mailbox has in the book was named by a page or answered on its own.)
    let told_alone =
        run_with(&client, &SlippedBetweenPages { single: false, gone: "", deny: "" }, None, Some(&["c-1", "c-2", "c-3", "c-4", "c-7", "c-6", "c-5"]));
    assert!(told_alone.contacts.iter().any(|c| c.id == "c-5"), "the held omission is asked for without a first listing: {:?}", told_alone.contacts);
    assert!(told_alone.complete, "the held set alone closes the seam: {told_alone:?}");
    // (The held id answers nothing — the confirmation read fails: every copy stands as it was and
    // the download stays not whole.)
    let refused = run_with(
        &client,
        &SlippedBetweenPages { single: false, gone: "", deny: "c-5" },
        None,
        Some(&["c-1", "c-2", "c-3", "c-4", "c-7", "c-6", "c-5"]),
    );
    assert!(!refused.contacts.iter().any(|c| c.id == "c-5"), "a refused confirmation reads nothing in: {:?}", refused.contacts);
    assert!(!refused.complete, "and the book stays not whole: {refused:?}");
}

/// A listing of one page can't have shifted between its own requests — but it can still leave
/// out a contact the first listing named. The same bounded confirmation asks about it: the
/// server having none of it, the download stands whole and carries no copy of its own; a lookup
/// that can't answer keeps the doubt, and the book stays not whole (#1270 review, round 19).
#[test]
fn a_single_page_continuation_confirms_the_contact_its_listing_left_out() {
    let client = calendar_client();
    let run_with = |server: &SlippedBetweenPages, first: &[&str], held: &[&str]| -> mailcraft_model::remote::ContactsDownload {
        let mut run = directory_run(&client, server);
        let request = mailcraft_model::sync::EwsDirectoryRequest {
            account: 1,
            email: "ada@example.org".into(),
            contacts: true,
            contact_held: Some(vec![mailcraft_model::sync::BookHeld {
                book: String::new(),
                public: false,
                ids: held.iter().map(|id| id.to_string()).collect(),
                cursor: 0,
            }]),
            ..Default::default()
        };
        let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
        out.contacts.push(mailcraft_model::remote::ContactsDownload {
            account: 1,
            email: "ada@example.org".into(),
            folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
            ..Default::default()
        });
        let mut room = ContactsRoom::new(0);
        let mut listed = std::collections::HashMap::new();
        listed.insert(String::new(), Some(first.iter().map(|id| (id.to_string(), "k".to_owned())).collect::<Vec<_>>()));
        let short = vec![String::new()];
        let Some(Ok(())) =
            crate::standin::block_on(run.read_own_continuation(&request, None, &mut out, &mut room, &short, Some("people-1"), &listed))
        else {
            panic!("the continuation didn't answer")
        };
        out.contacts.into_iter().next().expect("the own book is told")
    };
    let gone = run_with(&SlippedBetweenPages { single: true, gone: "c-8", deny: "" }, &["c-8", "c-1", "c-2", "c-3"], &["c-8"]);
    assert!(gone.contacts.iter().all(|c| c.id != "c-8"), "the confirmed gone is not carried: {:?}", gone.contacts);
    assert!(gone.contacts.iter().any(|c| c.id == "c-3"), "the rest of the book was read: {:?}", gone.contacts);
    assert!(gone.complete, "a single page whose one omission the server disowned stands whole: {gone:?}");
    let denied = run_with(&SlippedBetweenPages { single: true, gone: "", deny: "c-8" }, &["c-8", "c-1", "c-2", "c-3"], &["c-8"]);
    assert!(denied.contacts.iter().all(|c| c.id != "c-8"), "a refused confirmation reads nothing in: {:?}", denied.contacts);
    assert!(!denied.complete, "what the confirmation can't answer keeps the book not whole: {denied:?}");
}

/// A contact the second listing still names and the server's own row then disowns: the batch
/// re-asked one-at-a-time says it has the contact no longer, and that one-item answer settles
/// the removal on its own — the download carries the id in `gone` for the merge, and the book
/// still reads whole (#1270 review round 21).
#[test]
fn a_continuation_row_that_disowns_a_listed_contact_names_it_gone() {
    let client = calendar_client();
    let mut run = directory_run(&client, &SlippedBetweenPages { single: true, gone: "c-2", deny: "" });
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, email: "ada@example.org".into(), contacts: true, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    out.contacts.push(mailcraft_model::remote::ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
        ..Default::default()
    });
    let mut room = ContactsRoom::new(0);
    let mut listed = std::collections::HashMap::new();
    listed.insert(String::new(), Some(["c-1", "c-2", "c-3"].iter().map(|id| (id.to_string(), "k".to_owned())).collect::<Vec<_>>()));
    let short = vec![String::new()];
    let Some(Ok(())) = crate::standin::block_on(run.read_own_continuation(&request, None, &mut out, &mut room, &short, Some("people-1"), &listed))
    else {
        panic!("the continuation didn't answer")
    };
    let book = out.contacts.into_iter().next().expect("the own book is told");
    assert!(book.gone.iter().any(|g| g == "c-2"), "the row that disowned the listed contact names its removal: {:?}", book.gone);
    assert!(book.contacts.iter().all(|c| c.id != "c-2"), "and carries no copy of it: {:?}", book.contacts);
    assert!(book.contacts.iter().any(|c| c.id == "c-3"), "the rest of the book was read: {:?}", book.contacts);
    assert!(book.complete, "a disowned contact's one-item answer settles itself; the book stands whole: {book:?}");
}

/// [`SlippedBetweenPages`] with the Deleted Items lookup denied: the run names the books it
/// stands on but can't say the mailbox holds no others (#1270 review, round 19).
struct InventoryBlind;

impl crate::http::HttpExchange for InventoryBlind {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        if body.contains("<m:FindFolder") && body.contains(r#"Id="deleteditems""#) {
            let answer = r#"<m:FindFolderResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:FindFolderResponseMessage>"#;
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", answer).into_bytes()));
        }
        SlippedBetweenPages { single: true, gone: "", deny: "" }.exchange(request).await
    }
}

/// A denied Deleted Items lookup withholds the inventory of books — but says nothing about the
/// book that was read to its end with its listings agreeing: its download stands whole. Which
/// books there are and what became of the contacts of one that was read are two questions
/// answered apart (#1270 review, round 19).
#[test]
fn a_denied_inventory_lookup_withholds_the_books_not_the_read_book() {
    let client = calendar_client();
    let mut run = directory_run(&client, &InventoryBlind);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, email: "ada@example.org".into(), contacts: true, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult {
        contact_listed: vec![mailcraft_model::sync::JmapContactPlace {
            owner: mailcraft_model::contact_sync::FolderOwner::Own,
            state: String::new(),
            books: vec!["somewhere-else".into()],
        }],
        contacts: vec![mailcraft_model::remote::ContactsDownload {
            account: 1,
            email: "ada@example.org".into(),
            folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut room = ContactsRoom::new(0);
    let mut listed = std::collections::HashMap::new();
    listed.insert(String::new(), Some(["c-1", "c-2", "c-3"].iter().map(|id| (id.to_string(), "k".to_owned())).collect::<Vec<_>>()));
    let short = vec![String::new()];
    let Some(Ok(())) = crate::standin::block_on(run.read_own_continuation(&request, None, &mut out, &mut room, &short, Some("people-1"), &listed))
    else {
        panic!("the continuation didn't answer")
    };
    let book = out.contacts.into_iter().next().expect("the own book is told");
    assert!(book.contacts.iter().any(|c| c.id == "c-3"), "the book was read: {:?}", book.contacts);
    assert!(book.complete, "a book read whole stands whole though the inventory is blind: {book:?}");
    assert!(out.contact_listed.is_empty(), "the withheld inventory says nothing of which books there are: {:?}", out.contact_listed);
}

/// A stable own book can fill the run's room exactly and leave no slot for the confirmation of a
/// deleted contact — yet a confirmed Gone needs no slot: the confirmation asks on, and only a
/// live answer that can't be kept marks the read cut, never authorizing a removal (#1270
/// review, round 19).
#[test]
fn a_confirmation_asks_about_a_gone_contact_though_the_room_is_spent() {
    let client = calendar_client();
    let server = SlippedBetweenPages { single: true, gone: "c-9", deny: "" };
    let mut run = directory_run(&client, &server);
    let mut room = ContactsRoom::sized(0, 0);
    // (An ordinary read against the spent room: not asked for, and the read says it was cut.)
    let Some(Ok((found, whole, out_of_room, _hole, _missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &[("c-1".into(), "k".into())],
        &mut room,
        true,
        false,
        false,
        usize::MAX,
        usize::MAX,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the read didn't answer")
    };
    assert!(found.is_empty() && !whole && out_of_room, "an ordinary read stops at the spent room: {found:?}");
    // (The same room before a confirmation: the gone answer needs no slot.)
    let Some(Ok((found, whole, out_of_room, _hole, missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &[("c-9".into(), "k".into())],
        &mut room,
        true,
        true,
        false,
        usize::MAX,
        usize::MAX,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the confirmation didn't answer")
    };
    assert!(found.is_empty() && whole && !out_of_room, "the confirmed Gone costs no slot: {found:?} whole {whole} cut {out_of_room}");
    assert_eq!(missing, ["c-9".to_owned()], "the server's own gone answer names the id for the merge: {missing:?}");
    // (A live answer that can't be kept is no authorized removal: nothing comes in, and the
    // read says the room cut it.)
    let Some(Ok((found, _whole, out_of_room, _hole, _missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &[("c-1".into(), "k".into())],
        &mut room,
        true,
        true,
        false,
        usize::MAX,
        usize::MAX,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the confirmation didn't answer")
    };
    assert!(found.is_empty() && out_of_room, "a live contact that doesn't fit is not kept: {found:?}");
}

/// A batch whose rows say "not found" for one contact and refuse the other identifies neither
/// row; re-read alone, the first says the server no longer has it — and that word is named to
/// the caller by id even though the sibling's refusal leaves the read a hole. With all its
/// siblings standing, the re-read "not found" costs the read nothing at all: the matched
/// success stays and the read stays whole (#1270 review round 21).
#[test]
fn a_confirmed_gone_stands_in_the_answer_though_its_batch_sibling_refused() {
    let client = calendar_client();
    let server = SlippedBetweenPages { single: true, gone: "c-9", deny: "c-1" };
    let mut run = directory_run(&client, &server);
    let mut room = ContactsRoom::new(0);
    let Some(Ok((found, whole, _cut, hole, missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &[("c-9".into(), "k".into()), ("c-1".into(), "k".into())],
        &mut room,
        true,
        true,
        false,
        usize::MAX,
        usize::MAX,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the read didn't answer")
    };
    assert!(found.is_empty(), "neither contact came: {found:?}");
    assert!(!whole && hole, "the refused contact leaves a hole: whole {whole} hole {hole}");
    assert_eq!(missing, ["c-9".to_owned()], "the re-read gone is named for the merge: {missing:?}");
    // (With the batch's other row standing, the settled "not found" is the server's own word:
    // the success stands, the id is named, and the read stays whole.)
    let mut room = ContactsRoom::new(0);
    let Some(Ok((found, whole, _cut, hole, missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &[("c-9".into(), "k".into()), ("c-2".into(), "k".into())],
        &mut room,
        true,
        true,
        false,
        usize::MAX,
        usize::MAX,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the read didn't answer")
    };
    assert_eq!(found.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["c-2"], "the matched success stands: {found:?}");
    assert!(whole && !hole, "a settled not-found is the server's own word, not a hole: whole {whole} hole {hole}");
    assert_eq!(missing, ["c-9".to_owned()], "and the gone id is still named: {missing:?}");
}

/// A contact the first pass brought that the continuation's listings then step over is asked for
/// before the download speaks of it: the server having none of it, the run's copy goes with the
/// room it used — the merge sees no stale copy, and the room is there for the books after (#1270
/// review).
#[test]
fn a_fetched_contact_the_second_listing_steps_over_goes_with_the_room_it_used() {
    let client = calendar_client();
    let mut run = directory_run(&client, &SlippedBetweenPages { single: false, gone: "c-9", deny: "" });
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        contacts: true,
        contact_held: Some(vec![mailcraft_model::sync::BookHeld { book: String::new(), public: false, ids: vec!["c-9".to_owned()], cursor: 0 }]),
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    out.contacts.push(mailcraft_model::remote::ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        contacts: vec![RemoteContact { id: "c-9".into(), change_key: "k".into(), ..Default::default() }],
        folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
        ..Default::default()
    });
    // (Room for exactly the six contacts the pages name and the one copy standing here: the room
    // the dropped copy gives back stands out at the end.)
    let mut room = ContactsRoom::sized(7, 20_000_000);
    // (And the standing copy is charged its place, as the first pass charged it: without the
    // charge the six reads leave a spare slot and the exact-fill case never falls out (#1270
    // review round 28).)
    assert!(
        room.spend(&RemoteContact { id: "c-9".into(), change_key: "k".into(), ..Default::default() }, true),
        "the copy standing here has a place"
    );
    let mut listed = std::collections::HashMap::new();
    let before: Vec<(String, String)> = ["c-1", "c-2", "c-3", "c-4", "c-7", "c-6"].iter().map(|id| (id.to_string(), "k".to_owned())).collect();
    listed.insert(String::new(), Some(before));
    let short = vec![String::new()];
    let Some(Ok(())) = crate::standin::block_on(run.read_own_continuation(&request, None, &mut out, &mut room, &short, Some("people-1"), &listed))
    else {
        panic!("the continuation didn't answer")
    };
    let own = out.contacts.into_iter().next().expect("the own book is told");
    assert!(!own.contacts.iter().any(|c| c.id == "c-9"), "the copy the server lost goes with the download: {:?}", own.contacts);
    assert!(own.complete, "the confirmation said the server has none of it: the book is whole: {own:?}");
    assert_eq!(room.contacts, 1, "the six reads filled the room to the last place, and the dropped copy hands back the one it stood on");
}

/// Two contacts books under the root, the default one holding `c-1` and `c-2` on one last page.
struct TwoBooks;

impl crate::http::HttpExchange for TwoBooks {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        if body.contains("<m:GetFolder") {
            let folder = r#"<t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder>"#;
            let answer = format!(
                r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>{folder}</m:Folders></m:GetFolderResponseMessage>"#
            );
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetFolder", &answer).into_bytes()));
        }
        if body.contains("<m:FindFolder") {
            // (Nothing hides in Deleted Items: the second book is listed, not deleted.)
            let folders = if body.contains("deleteditems") {
                String::new()
            } else {
                r#"<t:ContactsFolder><t:FolderId Id="people-2" ChangeKey="k"/><t:DisplayName>More people</t:DisplayName><t:FolderClass>IPF.Contact</t:FolderClass></t:ContactsFolder>"#.into()
            };
            let total = if folders.is_empty() { 0 } else { 1 };
            let answer = format!(
                r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="{total}" IncludesLastItemInRange="true"><t:Folders>{folders}</t:Folders></m:RootFolder></m:FindFolderResponseMessage>"#
            );
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", &answer).into_bytes()));
        }
        if body.contains("<m:FindItem") {
            let items: String = ["c-1", "c-2"].iter().map(|id| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#)).collect();
            return Ok(crate::http::HttpResponse::new(200, find_ok_total(&items, true, 2).into_bytes()));
        }
        let ids: Vec<String> = body.split(r#"Id="c-"#).skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect()).collect();
        let messages: String = ids
            .iter()
            .map(|n| {
                format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-{n}" ChangeKey="k"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#
                )
            })
            .collect();
        Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()))
    }
}

/// A capped inventory of books withholds the removal of a book, not the deletions of one read to
/// its end: with the account's places all but taken by the picked public books, the default book
/// is still whole when its own listing and reads were, and says no book is gone (#1270 review).
#[test]
fn a_capped_inventory_does_not_unfinish_a_book_read_to_its_end() {
    let client = calendar_client();
    let mut run = directory_run(&client, &TwoBooks);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, email: "ada@example.org".into(), contacts: true, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = ContactsRoom::new(0);
    // (Every place but one is kept back: the inventory of two books doesn't fit.)
    let reserved = mailcraft_model::contact_sync::MAX_CONTACT_FOLDERS - 1;
    let Some(Ok(_)) = crate::standin::block_on(run.read_contacts(&request, None, &mut out, &mut room, false, reserved)) else {
        panic!("the books weren't read")
    };
    let default = out.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id.is_empty())).expect("the default book was read");
    assert_eq!(default.contacts.len(), 2, "its contacts came");
    assert!(default.complete, "the book was read to its end: the capped inventory doesn't undo that: {default:?}");
    assert!(out.contact_listed.is_empty(), "but the inventory says nothing of which books are gone: {:?}", out.contact_listed);
}

/// One contacts book, listed whole; every contact read is refused, so the book stays short.
struct RefusedPeople;

impl crate::http::HttpExchange for RefusedPeople {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        if body.contains("<m:GetFolder") {
            let folder = r#"<t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder>"#;
            let answer = format!(
                r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>{folder}</m:Folders></m:GetFolderResponseMessage>"#
            );
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetFolder", &answer).into_bytes()));
        }
        if body.contains("<m:FindFolder") {
            let answer = r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder></m:FindFolderResponseMessage>"#;
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", answer).into_bytes()));
        }
        if body.contains("<m:FindItem") {
            let items: String =
                ["c-1", "c-2", "c-3"].iter().map(|id| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#)).collect();
            return Ok(crate::http::HttpResponse::new(200, find_ok(&items, true).into_bytes()));
        }
        Ok(crate::http::HttpResponse::new(
            200,
            crate::standin::response(
                "GetItem",
                r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Not now.</m:MessageText><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:GetItemResponseMessage>"#,
            )
            .into_bytes(),
        ))
    }
}

/// A run without picked public books never reaches the continuation, so it keeps the short
/// books' listings for nobody: only a run that can merge against them holds them (#1270
/// review).
#[test]
fn a_run_without_public_books_keeps_no_listings_for_a_continuation_it_cannot_make() {
    let client = calendar_client();
    let listings = |keep_listings: bool| {
        let mut run = directory_run(&client, &RefusedPeople);
        let request =
            mailcraft_model::sync::EwsDirectoryRequest { account: 1, email: "ada@example.org".into(), contacts: true, ..Default::default() };
        let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
        let mut room = ContactsRoom::new(0);
        let Some(Ok((_, listed))) = crate::standin::block_on(run.read_contacts(&request, None, &mut out, &mut room, keep_listings, 0)) else {
            panic!("the book didn't answer")
        };
        assert!(out.contacts.iter().any(|d| !d.complete), "the book stays half-read: {:?}", out.contacts);
        listed
    };
    let with = listings(true);
    assert!(
        with.values().next().is_some_and(|listed| listed.as_ref().is_some_and(|ids| ids.len() == 3)),
        "a run that may continue keeps the short book's listing to check against: {with:?}"
    );
    let without = listings(false);
    assert!(without.is_empty(), "with no public books the listing would only be held to nothing: {without:?}");
}

/// The step back overlaps one entry, so only the page's first row may repeat it: a repeat
/// further inside the page says the listing moved between the requests — the head seam lines up,
/// and only the row-by-row look hears that somebody moved up and was stepped over (#1270,
/// #1365 reviews).
#[test]
fn a_repeat_inside_the_page_is_not_whole() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-1").unwrap(),
        change_key: None,
        display_name: "People".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let shifted = PagedContacts { book: Book::RepeatInside };
    let mut run = directory_run(&client, &shifted);
    let Some(Ok((ids, whole))) = crate::standin::block_on(run.list_book(&folder, None)) else { panic!("the book wasn't listed") };
    assert!(!whole, "a contact listed twice inside the pages says the listing moved: {ids:?}");
    assert_eq!(ids.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["c-1", "c-2", "c-3", "c-4"], "the contacts the walk brought still stand");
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
    let mut room = EventsRoom::keeping_back(0);
    let (mut changed, mut answered) = (Vec::new(), Vec::new());
    let ids = ["s-a".to_owned(), "s-b".to_owned()];
    let by_name = ["s-b".to_owned()];
    let Some(Ok((events, whole, gone))) =
        crate::standin::block_on(run.read_whole(&ids, &mut room, &by_name, &[], &mut changed, &|_| true, &mut answered, &mut Vec::new()))
    else {
        panic!("the read didn't answer")
    };
    assert!(gone.is_empty(), "the batch's not-found is nobody's word while a row names nothing: {gone:?}");
    assert!(events.iter().any(|e| e.id == "s-b"), "asked on its own the server has the appointment: {events:?}");
    assert!(!whole, "the row that named nothing stays unread");
    assert_eq!(server.asked().len(), 2, "the negative was asked again one at a time");
}

/// A contacts book whose listing stands whole, with 1,001 contacts the mailbox holds and the
/// listing leaves out: `gone-1`..`gone-1001`. `GetItem` answers `ErrorItemNotFound` for every
/// `gone-*` and the contact for `c-*`.
struct ManyGoneBook;

impl crate::http::HttpExchange for ManyGoneBook {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        if body.contains("<m:GetFolder") {
            let answer = r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders><t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder></m:Folders></m:GetFolderResponseMessage>"#;
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetFolder", answer).into_bytes()));
        }
        if body.contains("<m:FindFolder") {
            let answer = r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder></m:FindFolderResponseMessage>"#;
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", answer).into_bytes()));
        }
        if body.contains("<m:FindItem") {
            let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            let item = |id: &str| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#);
            let xml = if offset == 0 {
                find_ok_total(&["c-1", "c-2"].map(item).concat(), false, 3)
            } else {
                find_ok_total(&["c-2", "c-3"].map(item).concat(), true, 3)
            };
            return Ok(crate::http::HttpResponse::new(200, xml.into_bytes()));
        }
        let ids: Vec<String> = body
            .split(r#"Id=""#)
            .skip(1)
            .map(|rest| rest.chars().take_while(|c| *c != '"').collect())
            .filter(|id: &String| id.starts_with("gone-") || id.starts_with("c-"))
            .collect();
        let messages: String = ids
            .iter()
            .map(|id| {
                if id.starts_with("gone-") {
                    r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Gone.</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:GetItemResponseMessage>"#.to_owned()
                } else {
                    format!(
                        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="{id}" ChangeKey="k"/><t:DisplayName>Person</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#
                    )
                }
            })
            .collect();
        Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()))
    }
}

/// More deletions to confirm than one run settles: the first `MAX_GONE_CONFIRMED` candidates are
/// asked about, but an answer of nothing but errors can't pair its rows with ids, so each row is
/// only settled by its own one-item answer — and one run settles no more than the one-at-a-time
/// budget. The named ones ride on those own answers, the book stays not whole while candidates
/// stand unverified, and the next refresh finds fewer of them. A first-pass book of several
/// pages and its continuation both go forward this way (#1270 review rounds 20 and 21).
#[test]
fn more_deletions_than_one_run_confirms_go_forward_one_bounded_batch_at_a_time() {
    let client = calendar_client();
    let held: Vec<String> = (1..=1001).map(|n| format!("gone-{n}")).collect();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        contacts: true,
        contact_held: Some(vec![mailcraft_model::sync::BookHeld { book: String::new(), public: false, ids: held.clone(), cursor: 0 }]),
        ..Default::default()
    };
    // (The first pass: a book listed over two pages, whole at its seam.)
    let mut run = directory_run(&client, &ManyGoneBook);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = ContactsRoom::new(0);
    let Some(Ok(_)) = crate::standin::block_on(run.read_contacts(&request, None, &mut out, &mut room, false, 0)) else {
        panic!("the book wasn't read")
    };
    let book = out.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id.is_empty())).expect("the default book was told");
    let settled = crate::run::ONE_AT_A_TIME as usize;
    assert_eq!(book.contacts.len(), 3, "the live contacts came: {:?}", book.contacts);
    assert_eq!(book.gone.len(), settled, "as many candidates as the run could ask about one at a time were named: {:?}", book.gone.len());
    assert!(
        book.gone.contains(&"gone-1".to_owned()) && book.gone.contains(&format!("gone-{settled}")),
        "the asked ones the server disowned are named on their own answers"
    );
    assert!(!book.gone.contains(&format!("gone-{}", settled + 1)), "a candidate whose own answer didn't come isn't named");
    assert!(!book.gone.contains(&"gone-1001".to_owned()), "the candidate nobody asked about is not named");
    assert!(!book.complete, "with a candidate unverified the book isn't whole: {:?}", book.complete);
    // (The continuation pass: the same book read again with the same holdings.)
    let mut run = directory_run(&client, &ManyGoneBook);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    out.contacts.push(mailcraft_model::remote::ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
        ..Default::default()
    });
    let mut room = ContactsRoom::new(0);
    let mut listed = std::collections::HashMap::new();
    let mut first: Vec<(String, String)> = held.iter().map(|id| (id.clone(), "k".to_owned())).collect();
    first.extend(["c-1", "c-2", "c-3"].iter().map(|id| (id.to_string(), "k".to_owned())));
    listed.insert(String::new(), Some(first));
    let short = vec![String::new()];
    let Some(Ok(())) = crate::standin::block_on(run.read_own_continuation(&request, None, &mut out, &mut room, &short, Some("people-1"), &listed))
    else {
        panic!("the continuation didn't answer")
    };
    let book = out.contacts.into_iter().next().expect("the own book is told");
    assert_eq!(book.gone.len(), settled, "the continuation settles its own first budget of candidates too: {:?}", book.gone.len());
    assert!(!book.gone.contains(&"gone-1001".to_owned()), "and names no candidate it left unasked");
    assert!(!book.complete, "the book waits for the candidate that stands unverified: {:?}", book.complete);
}

/// The continuation's mailbox for a run that made a contact itself: its one book lists `c-1`,
/// `c-2` and `c-3` — never the `made-9` the run created — and answers `GetItem` for `made-9`
/// with a whole contact, or with "not there" when `gone_made` (#1270 review round 26).
struct MadeAndListed {
    /// `GetItem` answers `made-9` the way a server does when it has it no longer.
    gone_made: bool,
}

impl crate::http::HttpExchange for MadeAndListed {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        if body.contains("<m:GetFolder") {
            let folder = r#"<t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder>"#;
            let answer = format!(
                r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>{folder}</m:Folders></m:GetFolderResponseMessage>"#
            );
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetFolder", &answer).into_bytes()));
        }
        if body.contains("<m:FindFolder") {
            let answer = r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder></m:FindFolderResponseMessage>"#;
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", answer).into_bytes()));
        }
        if body.contains("<m:FindItem") {
            let items: String =
                ["c-1", "c-2", "c-3"].iter().map(|id| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#)).collect();
            return Ok(crate::http::HttpResponse::new(200, find_ok(&items, true).into_bytes()));
        }
        let ids: Vec<String> = body.split(r#"Id="c-"#).skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect()).collect();
        let mut messages: String = ids
            .iter()
            .map(|n| {
                format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-{n}" ChangeKey="k"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#
                )
            })
            .collect();
        if body.contains(r#"Id="made-9""#) {
            messages += if self.gone_made {
                r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Gone.</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:GetItemResponseMessage>"#
            } else {
                r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="made-9" ChangeKey="mk-9"/><t:DisplayName>New contact</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#
            };
        }
        Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()))
    }
}

/// A run that made a contact itself holds it in the mailbox from the server's answer on, though
/// the request's snapshot of held contacts predates it: a second listing that steps over the new
/// id must send it through the same confirmation as a held contact — found, it stands in the
/// download; the server's own "not there" names it gone one by one; either way the book must not
/// drop it on a whole list the run's own contact never passed (#1270 review round 26).
#[test]
fn a_continuation_confirms_the_contact_the_run_itself_just_made() {
    use mailcraft_model::contact_sync::{ContactChangeKind, ContactOp, ContactOutcome, ContactResult, ContactsUploaded};
    let told = |gone_made: bool| {
        let client = calendar_client();
        let server = MadeAndListed { gone_made };
        let mut run = directory_run(&client, &server);
        let request = mailcraft_model::sync::EwsDirectoryRequest {
            account: 1,
            email: "ada@example.org".into(),
            contacts: true,
            contact_held: Some(vec![mailcraft_model::sync::BookHeld {
                book: String::new(),
                public: false,
                ids: vec!["c-1".into(), "c-2".into()],
                cursor: 0,
            }]),
            ..Default::default()
        };
        let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
        out.contacts.push(mailcraft_model::remote::ContactsDownload {
            account: 1,
            email: "ada@example.org".into(),
            contacts: vec![
                RemoteContact { id: "c-1".into(), change_key: "k".into(), ..Default::default() },
                RemoteContact { id: "c-2".into(), change_key: "k".into(), ..Default::default() },
            ],
            folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
            ..Default::default()
        });
        out.contacts_uploaded = Some(ContactsUploaded {
            account: 1,
            email: "ada@example.org".into(),
            token_refused: false,
            outcomes: vec![ContactOutcome {
                op: ContactOp {
                    kind: ContactChangeKind::Create,
                    contact: 7,
                    values: RemoteContact { display_name: "New contact".into(), ..Default::default() },
                    ..Default::default()
                },
                result: ContactResult::Done,
                remote: "made-9".into(),
                change_key: "mk-9".into(),
                ..Default::default()
            }],
        });
        let mut room = ContactsRoom::new(0);
        let mut listed = std::collections::HashMap::new();
        listed.insert(String::new(), Some(vec![("c-1".to_owned(), "k".to_owned()), ("c-2".to_owned(), "k".to_owned())]));
        let short = vec![String::new()];
        let Some(Ok(())) =
            crate::standin::block_on(run.read_own_continuation(&request, None, &mut out, &mut room, &short, Some("people-1"), &listed))
        else {
            panic!("the continuation didn't answer")
        };
        out.contacts.into_iter().next().expect("the own book is told")
    };
    let kept = told(false);
    assert!(
        kept.contacts.iter().any(|c| c.id == "made-9"),
        "the contact the run made stands in the download where its confirmation read put it: {:?}",
        kept.contacts
    );
    assert!(kept.complete, "with the run's own contact confirmed, the book may speak of what is gone: {kept:?}");
    let said_gone = told(true);
    assert!(said_gone.gone.iter().any(|g| g == "made-9"), "the server's own word names the run's new contact gone one by one: {said_gone:?}");
    assert!(!said_gone.contacts.iter().any(|c| c.id == "made-9"), "and its copy leaves the download with the word: {:?}", said_gone.contacts);
}

/// A create answered by the server holds its contact in the mailbox from that answer on, though
/// the request's snapshot predates it: a first listing of several pages that steps over the new
/// id must ask about it like about a held contact before the book may claim to be whole — found,
/// it stands in the download; the book never drops the contact the run itself just made
/// (#1270 review round 26).
#[test]
fn a_first_pass_asks_about_the_contact_the_run_itself_just_made() {
    use mailcraft_model::contact_sync::{ContactChangeKind, ContactOp, ContactsUpload};
    struct MadeFirstPass;
    impl crate::http::HttpExchange for MadeFirstPass {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let reply =
                |operation: &str, message: &str| Ok(crate::http::HttpResponse::new(200, crate::standin::response(operation, message).into_bytes()));
            if body.contains("<m:CreateItem") {
                return reply(
                    "CreateItem",
                    r#"<m:CreateItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="made-1" ChangeKey="mk-1"/></t:Contact></m:Items></m:CreateItemResponseMessage>"#,
                );
            }
            if body.contains("<m:GetFolder") {
                let folder =
                    r#"<t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder>"#;
                return reply(
                    "GetFolder",
                    &format!(
                        r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>{folder}</m:Folders></m:GetFolderResponseMessage>"#
                    ),
                );
            }
            if body.contains("<m:FindFolder") {
                return reply(
                    "FindFolder",
                    r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder></m:FindFolderResponseMessage>"#,
                );
            }
            if body.contains("<m:FindItem") {
                // (Three contacts in two pages; neither names `made-1`: the create is newer than
                // the listing's walk, as a contact moved in while the walk runs would be.)
                let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
                let item = |id: &str| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#);
                let xml = if offset == 0 {
                    find_ok_total(&[item("c-1"), item("c-2")].concat(), false, 3)
                } else {
                    find_ok_total(&[item("c-2"), item("c-3")].concat(), true, 3)
                };
                return Ok(crate::http::HttpResponse::new(200, xml.into_bytes()));
            }
            let ids: Vec<String> = body.split(r#"Id="c-"#).skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect()).collect();
            let mut messages: String = ids
                .iter()
                .map(|n| {
                    format!(
                        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-{n}" ChangeKey="k"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#
                    )
                })
                .collect();
            if body.contains(r#"Id="made-1""#) {
                messages += r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="made-1" ChangeKey="mk-1"/><t:DisplayName>New contact</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#;
            }
            Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()))
        }
    }
    let exchange = MadeFirstPass;
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        calendars: false,
        contacts: true,
        read_at: 1,
        contact_changes: Some(ContactsUpload {
            account: 1,
            email: "ada@example.org".into(),
            ops: vec![ContactOp {
                kind: ContactChangeKind::Create,
                contact: 7,
                values: RemoteContact { display_name: "New contact".into(), ..Default::default() },
                ..Default::default()
            }],
        }),
        contact_held: Some(vec![mailcraft_model::sync::BookHeld {
            book: String::new(),
            public: false,
            ids: vec!["c-1".into(), "c-2".into()],
            cursor: 0,
        }]),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &exchange, &request, &cancel, &mut |_| true)).unwrap();
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.name == "Contacts")).expect("the own book is told");
    assert!(
        book.contacts.iter().any(|c| c.id == "made-1"),
        "the contact the run made stands in the download its confirmation read brought: {:?}",
        book.contacts
    );
    assert!(book.complete, "with the run's own contact confirmed, the two-page listing may claim the book whole: {book:?}");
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

/// A two-page book whose pages report their counts as the server writes them.
struct ShiftingTotals {
    /// The count the first page reports.
    first: &'static str,
    /// The count the last page reports; none when it says nothing.
    last: Option<&'static str>,
    /// The contacts the last page lists.
    last_rows: &'static [&'static str],
}

impl crate::http::HttpExchange for ShiftingTotals {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
        let item = |id: &str| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#);
        let xml = if offset == 0 {
            find_ok_text_total(&[item("c-1"), item("c-2")].concat(), false, self.first)
        } else {
            let rows: String = self.last_rows.iter().map(|id| item(id)).collect();
            match self.last {
                Some(total) => find_ok_text_total(&rows, true, total),
                None => find_ok(&rows, true),
            }
        };
        Ok(crate::http::HttpResponse::new(200, xml.into_bytes()))
    }
}

/// A listing is held to the count its pages report: two pages counting one listing differently
/// contradict each other the way a mid-walk shift does, even when the last page's count is
/// exactly backed by what the walk came with — and a last page that says no count at all must
/// not erase the count an earlier page gave (#1270 review round 28).
#[test]
fn a_listing_whose_pages_report_different_totals_is_not_whole() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-1").unwrap(),
        change_key: None,
        display_name: "Contacts".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    fn listed_with<E: crate::http::HttpExchange>(client: &crate::Client, server: &E, folder: &crate::folder::FolderInfo) -> (Vec<String>, bool) {
        let mut run = directory_run(client, server);
        let Some(Ok((ids, listed, _pages))) = crate::standin::block_on(run.list_book_paged(folder, None)) else { panic!("the book wasn't listed") };
        (ids.into_iter().map(|(id, _)| id).collect(), listed)
    }
    // (Pages that agree about the count of four: the walk holds four contacts and the count
    // backs that up - the listing is whole.)
    let (ids, listed) = listed_with(&client, &ShiftingTotals { first: "4", last: Some("4"), last_rows: &["c-2", "c-3", "c-4"] }, &folder);
    assert_eq!(ids, ["c-1", "c-2", "c-3", "c-4"]);
    assert!(listed, "pages that agree about the count leave the listing whole");
    // (The last page counts four and the walk holds four - its word settles nothing by itself.
    // The first page counted two: the pages contradict each other, which is what a listing
    // that moved mid-walk looks like.)
    let (_ids, listed) = listed_with(&client, &ShiftingTotals { first: "2", last: Some("4"), last_rows: &["c-2", "c-3", "c-4"] }, &folder);
    assert!(!listed, "two pages counting one listing differently say the listing moved: {_ids:?}");
    // (The first page counted three; the last page brings one contact and says no count at all:
    // its silence must not erase the count the walk is held to - one short of three, somebody
    // moved.)
    let (_ids, listed) = listed_with(&client, &ShiftingTotals { first: "3", last: None, last_rows: &["c-2"] }, &folder);
    assert!(!listed, "a last page without a count must not erase the first page's: {_ids:?}");
}

/// A two-page book whose pages come with distribution lists among their rows.
struct ListsAcrossSeam;

impl crate::http::HttpExchange for ListsAcrossSeam {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
        let list = |id: &str| format!(r#"<t:DistributionList><t:ItemId Id="{id}" ChangeKey="k"/></t:DistributionList>"#);
        let contact = |id: &str| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#);
        // (The step back re-lists the entry the page before ended with — the second page leading
        // with the same distribution list is the seam working. Its other lead: the first page's
        // first list, returned where it stood before nothing: the listing moved.)
        let xml = if offset == 0 {
            find_ok_text_total(&[list("g-1"), list("g-2")].concat(), false, "4")
        } else {
            find_ok_text_total(&[list("g-2"), list("g-1"), contact("c-3")].concat(), true, "4")
        };
        Ok(crate::http::HttpResponse::new(200, xml.into_bytes()))
    }
}

/// The own book's walk checks its page seams by the raw rows, not only by the contacts it keeps:
/// a distribution list back again away from the step-back row shows the listing moved between the
/// two requests — a contact moved up with it, and the walk that trusts its kept contacts alone
/// would call the shifted listing whole (#1270 review round 28).
#[test]
fn a_relisted_distribution_list_away_from_the_seam_cuts_the_own_listing() {
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-9").unwrap(),
        change_key: None,
        display_name: "Contacts".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let mut run = directory_run(&client, &ListsAcrossSeam);
    let Some(Ok((ids, listed, _pages))) = crate::standin::block_on(run.list_book_paged(&folder, None)) else { panic!("the book wasn't listed") };
    assert_eq!(ids.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["c-3"], "the contact the pages brought stands");
    assert!(!listed, "a distribution list back away from the step back says the listing moved");
}

/// The raw rows of a listing live under a byte budget: a book of page on page of 1,024-byte
/// distribution-list ids could else make one walk hold a hundred megabytes of ids it keeps
/// nothing of. Past the budget the walk stops retaining rows - and says the listing isn't
/// whole, so no absence follows from it (#1270 review round 32). The distinct ids cross the
/// budget here, without counting the seam's repeats (#1270 review round 33).
#[test]
fn rows_past_the_raw_budget_leave_the_own_listing_incomplete() {
    struct RowsPastTheBudget;
    impl crate::http::HttpExchange for RowsPastTheBudget {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
            // (Ids of exactly the longest the reader takes: the two full pages of distinct ids
            // leave one place in the budget, and the last page's new rows cross it.)
            let row = |n: u32| format!(r#"<t:DistributionList><t:ItemId Id="g-{:04x}{}" ChangeKey="k"/></t:DistributionList>"#, n, "0".repeat(1_018));
            let xml = if offset == 0 {
                find_ok_text_total(&(0..512).map(row).collect::<String>(), false, "1024")
            } else if offset == 511 {
                // (Leading with the page before's last, as the step back asks.)
                find_ok_text_total(&(511..1_023).map(row).collect::<String>(), false, "1024")
            } else {
                find_ok_text_total(
                    &[row(1_022), row(1_023), row(1_024), r#"<t:Contact><t:ItemId Id="c-3" ChangeKey="k"/></t:Contact>"#.to_owned()].concat(),
                    true,
                    "1024",
                )
            };
            Ok(crate::http::HttpResponse::new(200, xml.into_bytes()))
        }
    }
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-9").unwrap(),
        change_key: None,
        display_name: "Contacts".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let mut run = directory_run(&client, &RowsPastTheBudget);
    let Some(Ok((ids, listed, _pages))) = crate::standin::block_on(run.list_book_paged(&folder, None)) else { panic!("the book wasn't listed") };
    assert_eq!(ids.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["c-3"], "the contact the pages brought stands");
    assert!(!listed, "a walk that stopped retaining raw rows says nothing of what the book holds");
}

/// The seam's expected repeat is a row the walk already holds: it costs no byte of the raw
/// budget, so a stable listing whose distinct ids fit stays whole however many pages it
/// steps back across (#1270 review round 33).
#[test]
fn a_stable_seam_repeat_spends_no_raw_budget() {
    struct SeamRepeatsWithinBudget;
    impl crate::http::HttpExchange for SeamRepeatsWithinBudget {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
            // (1,023 distinct 1,024-byte ids and the short contact fit the 1 MiB budget with
            // one id spare; the two seam repeats are what an over-charging walk would trip on.)
            let row = |n: u32| format!(r#"<t:DistributionList><t:ItemId Id="g-{:04x}{}" ChangeKey="k"/></t:DistributionList>"#, n, "0".repeat(1_018));
            let xml = if offset == 0 {
                find_ok_text_total(&(0..512).map(row).collect::<String>(), false, "1024")
            } else if offset == 511 {
                find_ok_text_total(&(511..1_023).map(row).collect::<String>(), false, "1024")
            } else {
                find_ok_text_total(&[row(1_022), r#"<t:Contact><t:ItemId Id="c-3" ChangeKey="k"/></t:Contact>"#.to_owned()].concat(), true, "1024")
            };
            Ok(crate::http::HttpResponse::new(200, xml.into_bytes()))
        }
    }
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-9").unwrap(),
        change_key: None,
        display_name: "Contacts".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let mut run = directory_run(&client, &SeamRepeatsWithinBudget);
    let Some(Ok((ids, listed, _pages))) = crate::standin::block_on(run.list_book_paged(&folder, None)) else { panic!("the book wasn't listed") };
    assert_eq!(ids.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["c-3"], "the contact the pages brought stands");
    assert!(listed, "the distinct ids fit the budget and the seam's repeats cost nothing");
}

/// The raw-id budget withholds what the pages could say about their steadiness - and the next
/// refresh hits the very same cutoff, so a deleted contact would never get its confirmation
/// from a listing that must stay no authority on absence. The ids the walk left out are asked
/// for by their own id anyway: each one-item answer is that id's word, and its "not found"
/// carries the deletion forward while the book stays not whole (#1270 review round 33).
#[test]
fn a_raw_budget_cut_walk_still_confirms_the_left_out_contacts() {
    struct BudgetCutWalk;
    impl crate::http::HttpExchange for BudgetCutWalk {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetItem") {
                let contact = |id: &str| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/><t:DisplayName>{id}</t:DisplayName></t:Contact>"#);
                let row = |inner: String| {
                    format!(
                        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{inner}</m:Items></m:GetItemResponseMessage>"#
                    )
                };
                let gone_row = r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#;
                let messages = if body.contains(r#"Id="c-gone""#) && body.contains(r#"Id="c-stands""#) {
                    format!("{gone_row}{}", row(contact("c-stands")))
                } else if body.contains(r#"Id="c-gone""#) {
                    gone_row.to_owned()
                } else if body.contains(r#"Id="c-stands""#) {
                    row(contact("c-stands"))
                } else {
                    row(contact("c-3"))
                };
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()));
            }
            let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
            let row = |n: u32| format!(r#"<t:DistributionList><t:ItemId Id="g-{:04x}{}" ChangeKey="k"/></t:DistributionList>"#, n, "0".repeat(1_018));
            let xml = if offset == 0 {
                find_ok_text_total(&(0..512).map(row).collect::<String>(), false, "1024")
            } else if offset == 511 {
                find_ok_text_total(&(511..1_023).map(row).collect::<String>(), false, "1024")
            } else {
                // (Distinct ids crossing the budget on the last page, as in the walk test above.)
                find_ok_text_total(
                    &[row(1_022), row(1_023), row(1_024), r#"<t:Contact><t:ItemId Id="c-3" ChangeKey="k"/></t:Contact>"#.to_owned()].concat(),
                    true,
                    "1024",
                )
            };
            Ok(crate::http::HttpResponse::new(200, xml.into_bytes()))
        }
    }
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-9").unwrap(),
        change_key: None,
        display_name: "Contacts".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let mut run = directory_run(&client, &BudgetCutWalk);
    let mut room = ContactsRoom::new(50);
    let held = ["c-3".to_owned(), "c-gone".to_owned(), "c-stands".to_owned()];
    let Some(Ok((_contacts, whole, _ids, gone))) = crate::standin::block_on(run.read_book(&folder, None, &mut room, Some(&held), &mut None)) else {
        panic!("the book wasn't read")
    };
    assert!(!whole, "the budget still withholds the listing's word: the book isn't whole");
    assert!(gone.iter().any(|g| g == "c-gone"), "the contacts the walk left out are asked about on their own: {gone:?}");
    assert!(!gone.iter().any(|g| g == "c-stands"), "and one the server has is not gone: {gone:?}");
}

/// A middle of the walk says its piece: the first page splits its payload over two `Items`
/// containers and the walk never returns to it — a later clean last page must not make the
/// listing whole again. The flag is told per page; only the last one's accumulation made a split
/// first page invisible once its own answer came clean (#1270 review round 34).
#[test]
fn a_split_first_page_is_not_mended_by_a_clean_last_page() {
    struct SplitFirstPage;
    impl crate::http::HttpExchange for SplitFirstPage {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let contact = |id: &str| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#);
            if body.contains("<m:GetItem") {
                let row = |id: &str| {
                    format!(
                        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="{id}" ChangeKey="k"/><t:DisplayName>{id}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#
                    )
                };
                let id = ["c-a", "c-b", "c-c", "c-hidden"].into_iter().find(|id| body.contains(&format!(r#"Id="{id}""#))).unwrap_or("c-a");
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &row(id)).into_bytes()));
            }
            let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
            let xml = if offset == 0 {
                // (Two containers in one answer: the walk reads one of them and can't tell which
                // one holds the listing.)
                crate::standin::response(
                    "FindItem",
                    &format!(
                        r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="false" TotalItemsInView="3"><t:Items>{}{}</t:Items><t:Items>{}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#,
                        contact("c-a"),
                        contact("c-b"),
                        contact("c-hidden"),
                    ),
                )
            } else {
                find_ok_total(&format!("{}{}", contact("c-b"), contact("c-c")), true, 3)
            };
            Ok(crate::http::HttpResponse::new(200, xml.into_bytes()))
        }
    }
    let client = calendar_client();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("people-9").unwrap(),
        change_key: None,
        display_name: "Contacts".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let mut run = directory_run(&client, &SplitFirstPage);
    let mut room = ContactsRoom::new(50);
    // (c-hidden stands in the split page's unread container; the by-id question answers it alive.)
    let held = ["c-hidden".to_owned()];
    let Some(Ok((contacts, whole, _ids, gone))) = crate::standin::block_on(run.read_book(&folder, None, &mut room, Some(&held), &mut None)) else {
        panic!("the book wasn't read")
    };
    assert!(!whole, "the clean last page doesn't mend the split first one: whole {whole}");
    let kept: Vec<&str> = contacts.iter().map(|c| c.id.as_str()).collect();
    assert!(kept.contains(&"c-a") && kept.contains(&"c-c"), "the contacts the walk did bring stand: {kept:?}");
    assert!(!gone.iter().any(|g| g == "c-hidden"), "the confirmed live contact is not gone: {gone:?}");
}

/// An answer that carries a contact nobody asked for leaves a gap the retries can't close:
/// every asked id may settle on its own afterwards, yet the stranger's word - maybe the very
/// contact the listing left out while it still stands on the server - is lost in them, and the
/// read isn't whole (#1270 review round 32).
#[test]
fn an_answer_with_a_stranger_row_leaves_the_read_not_whole() {
    struct BatchWithStranger;
    impl crate::http::HttpExchange for BatchWithStranger {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let contact = |id: &str| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/><t:DisplayName>{id}</t:DisplayName></t:Contact>"#);
            let row = |inner: String| {
                format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{inner}</m:Items></m:GetItemResponseMessage>"#
                )
            };
            let messages = if body.contains(r#"Id="c-1""#) && body.contains(r#"Id="c-2""#) {
                // (Both asked ones - and a third the read didn't ask for.)
                format!("{}{}{}", row(contact("c-1")), row(contact("c-2")), row(contact("c-9")))
            } else if body.contains(r#"Id="c-1""#) {
                row(contact("c-1"))
            } else {
                row(contact("c-2"))
            };
            Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &BatchWithStranger);
    let ids = [("c-1".to_owned(), "k".to_owned()), ("c-2".to_owned(), "k".to_owned())];
    let mut room = ContactsRoom::new(10);
    let Some(Ok((found, whole, _cut, _hole, _missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &ids,
        &mut room,
        true,
        false,
        false,
        usize::MAX,
        usize::MAX,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the read didn't answer")
    };
    assert_eq!(found.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["c-1", "c-2"], "both asked contacts came");
    assert!(!whole, "the stranger's word is lost in the retries: the book isn't taken as settled");
}

/// The same gap hides in an answer whose row count matches the ask: c-1's row carries c-9 in a
/// second `m:Items` container. `sole_items` rejects the row and the one-at-a-time retry brings
/// c-1 clean — every asked id settles on its own, and only the extra-payload flag remembers
/// that c-9's word went unread (#1270 review round 33).
#[test]
fn a_second_items_container_in_a_contact_row_leaves_the_read_not_whole() {
    struct BatchWithHiddenStranger;
    impl crate::http::HttpExchange for BatchWithHiddenStranger {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let contact = |id: &str| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/><t:DisplayName>{id}</t:DisplayName></t:Contact>"#);
            let row = |inner: String| {
                format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{inner}</m:Items></m:GetItemResponseMessage>"#
                )
            };
            let messages = if body.contains(r#"Id="c-1""#) && body.contains(r#"Id="c-2""#) {
                // (One row per asked contact - and c-1's row carries c-9 in a second
                // container, so the count still matches the ask.)
                format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{}</m:Items><m:Items>{}</m:Items></m:GetItemResponseMessage>{}"#,
                    contact("c-1"),
                    contact("c-9"),
                    row(contact("c-2"))
                )
            } else if body.contains(r#"Id="c-1""#) {
                row(contact("c-1"))
            } else {
                row(contact("c-2"))
            };
            Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &BatchWithHiddenStranger);
    let ids = [("c-1".to_owned(), "k".to_owned()), ("c-2".to_owned(), "k".to_owned())];
    let mut room = ContactsRoom::new(10);
    let Some(Ok((found, whole, _cut, _hole, _missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &ids,
        &mut room,
        true,
        false,
        false,
        usize::MAX,
        usize::MAX,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the read didn't answer")
    };
    // (c-2 settles on the batch, c-1 only through its retry — order is the read's, not the ask's.)
    let ids: Vec<&str> = found.iter().map(|c| c.id.as_str()).collect();
    assert!(ids.contains(&"c-1") && ids.contains(&"c-2") && ids.len() == 2, "both asked contacts came: {ids:?}");
    assert!(!whole, "the count matched, yet a second container hid a stranger: the book isn't taken as settled");
}

/// A batch whose rows settle nothing gets read again one at a time - and a confirmation read
/// spends the allowance held apart for confirmations: the run's ordinary one-at-a-time budget
/// can be spent before this book gets its turn (the calendars' reads take it), which must not
/// leave the book's deletions unconfirmable. The ordinary read with no allowance left says the
/// hole plainly instead of walking past the allowance (#1270 review round 28).
#[test]
fn a_confirmation_read_spends_its_own_one_at_a_time_allowance() {
    struct BatchRefusedSinglesGone;
    impl crate::http::HttpExchange for BatchRefusedSinglesGone {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let messages: String = if body.contains("Id=\"c-42-1\"") && body.contains("Id=\"c-42-2\"") {
                // (A batch that settles nothing per row: neither row's word can be trusted.)
                ["c-42-1", "c-42-2"]
                    .iter()
                    .map(|_| r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Not now.</m:MessageText><m:ResponseCode>ErrorInternalServerError</m:ResponseCode></m:GetItemResponseMessage>"#)
                    .collect()
            } else {
                // (Alone, the server says plainly it has neither contact.)
                ["c-42-1", "c-42-2"]
                    .iter()
                    .filter(|id| body.contains(&format!(r#"Id="{id}""#)))
                    .map(|_| r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Gone.</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:GetItemResponseMessage>"#)
                    .collect()
            };
            Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &BatchRefusedSinglesGone);
    // (The ordinary allowance is spent - the calendars' reads took it before this book's turn.
    // The confirmation allowance stands whole.)
    run.one_at_a_time = 0;
    let ids = [("c-42-1".to_owned(), "k".to_owned()), ("c-42-2".to_owned(), "k".to_owned())];
    let mut room = ContactsRoom::new(10);
    let Some(Ok((found, whole, cut, hole, missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &ids,
        &mut room,
        true,
        true,
        false,
        usize::MAX,
        usize::MAX,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the confirmation didn't answer")
    };
    assert!(
        found.is_empty() && whole && !cut && !hole,
        "the confirmation settles both gone on its own allowance: whole {whole} cut {cut} hole {hole}"
    );
    assert_eq!(missing, ["c-42-1".to_owned(), "c-42-2".to_owned()], "both gone answers are the server's own word: {missing:?}");
    assert_eq!(run.one_at_a_time, 0, "the confirmation spent the allowance held apart, not the run's");
    // (The same book read ordinarily with no allowance left: the failed rows can't be settled
    // one at a time, and the read says so - a hole, not a budget silently walked past.)
    let mut room = ContactsRoom::new(10);
    let Some(Ok((found, whole, _cut, hole, missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &ids,
        &mut room,
        true,
        false,
        false,
        usize::MAX,
        usize::MAX,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the read didn't answer")
    };
    assert!(found.is_empty() && !whole && hole, "no ordinary allowance left is said as a hole: whole {whole} hole {hole}");
    assert!(missing.is_empty(), "a settled nothing is no gone word: {missing:?}");
    assert_eq!(run.confirm_at_a_time, crate::run::CONFIRM_ONE_AT_A_TIME - 2, "the confirmation spent two of its own: {}", run.confirm_at_a_time);
}

/// A re-read that stops mid-fallback keeps the gone word it already heard: the batch settled
/// nothing, the first contact came back "not found", and the sign-in was refused at the second -
/// the stop takes the read's answers with it, and a caller carrying partial results into the
/// merge still gets the server's word about the first id (#1270 review round 30).
#[test]
fn a_re_read_stopped_mid_fallback_keeps_the_gone_it_confirmed() {
    struct GoneThenRefused;
    impl crate::http::HttpExchange for GoneThenRefused {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("Id=\"c-45-1\"") && body.contains("Id=\"c-45-2\"") {
                let messages: String = ["c-45-1", "c-45-2"]
                    .iter()
                    .map(|_| r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Not now.</m:MessageText><m:ResponseCode>ErrorInternalServerError</m:ResponseCode></m:GetItemResponseMessage>"#)
                    .collect();
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()));
            }
            if body.contains("Id=\"c-45-1\"") {
                return Ok(crate::http::HttpResponse::new(
                    200,
                    crate::standin::response(
                        "GetItem",
                        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Gone.</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:GetItemResponseMessage>"#,
                    )
                    .into_bytes(),
                ));
            }
            // (The sign-in is refused before the second contact's word comes.)
            Ok(crate::http::HttpResponse::new(401, vec![]))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &GoneThenRefused);
    let mut kept = vec![
        RemoteContact { id: "c-45-1".into(), change_key: "K1".into(), ..Default::default() },
        RemoteContact { id: "c-45-2".into(), change_key: "K1".into(), ..Default::default() },
    ];
    let changed = [("c-45-1".to_owned(), "K2".to_owned()), ("c-45-2".to_owned(), "K2".to_owned())];
    let mut room = ContactsRoom::new(0);
    let mut said_gone: Vec<String> = Vec::new();
    let stopped = crate::standin::block_on(run.reread_contacts(&mut kept, &changed, &mut room, &mut said_gone));
    assert!(matches!(stopped, Some(Err(Asked::Stop(Stop::Auth)))), "the refusal stops the read");
    assert_eq!(said_gone, ["c-45-1".to_owned()], "the gone the stop overtook is still named: {said_gone:?}");
}

/// A continuation that re-reads its held contacts, hears the server say one is gone and then has
/// its sign-in refused at the next one keeps that word in the download it leaves behind: the
/// engine applies the incomplete download of the stopped run, and the stale copy must not stand
/// against the server's own row about the id it answered (#1270 review round 32).
#[test]
fn a_continuation_stopped_mid_reread_keeps_the_gone_it_confirmed() {
    struct HeldGoneThenRefused;
    impl crate::http::HttpExchange for HeldGoneThenRefused {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetFolder") {
                let folder =
                    r#"<t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder>"#;
                let answer = format!(
                    r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>{folder}</m:Folders></m:GetFolderResponseMessage>"#
                );
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetFolder", &answer).into_bytes()));
            }
            if body.contains("<m:FindFolder") {
                let answer = r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder></m:FindFolderResponseMessage>"#;
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", answer).into_bytes()));
            }
            if body.contains("<m:FindItem") {
                // (Both held contacts carry newer keys: the continuation re-reads them.)
                let items: String =
                    ["c-1", "c-2"].iter().map(|id| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k2"/></t:Contact>"#)).collect();
                return Ok(crate::http::HttpResponse::new(200, find_ok(&items, true).into_bytes()));
            }
            if body.contains(r#"Id="c-1""#) && body.contains(r#"Id="c-2""#) {
                // (The batch settles nothing per row: neither row's word can be trusted.)
                let messages: String = ["c-1", "c-2"]
                    .iter()
                    .map(|_| r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Not now.</m:MessageText><m:ResponseCode>ErrorInternalServerError</m:ResponseCode></m:GetItemResponseMessage>"#)
                    .collect();
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()));
            }
            if body.contains(r#"Id="c-1""#) {
                return Ok(crate::http::HttpResponse::new(
                    200,
                    crate::standin::response(
                        "GetItem",
                        r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Gone.</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:GetItemResponseMessage>"#,
                    )
                    .into_bytes(),
                ));
            }
            // (The sign-in is refused before the second contact's word comes.)
            Ok(crate::http::HttpResponse::new(401, vec![]))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &HeldGoneThenRefused);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, email: "ada@example.org".into(), contacts: true, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    out.contacts.push(mailcraft_model::remote::ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        contacts: vec![
            RemoteContact { id: "c-1".into(), change_key: "k".into(), ..Default::default() },
            RemoteContact { id: "c-2".into(), change_key: "k".into(), ..Default::default() },
        ],
        folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
        ..Default::default()
    });
    let mut room = ContactsRoom::new(10);
    let mut listed = std::collections::HashMap::new();
    listed.insert(String::new(), Some(vec![("c-1".to_string(), "k".to_owned()), ("c-2".to_string(), "k".to_owned())]));
    let short = vec![String::new()];
    let stopped = crate::standin::block_on(run.read_own_continuation(&request, None, &mut out, &mut room, &short, Some("people-1"), &listed));
    assert!(matches!(stopped, Some(Err(Asked::Stop(Stop::Auth)))), "the refusal still stops the continuation");
    let book = out.contacts.into_iter().next().expect("the own book is told");
    assert_eq!(book.gone, ["c-1".to_owned()], "the gone the stop overtook rides on the download: {:?}", book.gone);
    assert!(book.contacts.iter().any(|c| c.id == "c-2"), "the refused one keeps its copy: {:?}", book.contacts);
    assert!(!book.contacts.iter().any(|c| c.id == "c-1"), "the gone one leaves the download with the stop: {:?}", book.contacts);
    assert!(!book.complete, "a stopped continuation is no whole book");
}

/// A continuation fetch whose row brings back a contact an earlier word placed among the gone,
/// yet the byte budget refuses the copy, still carries the server's word: the row says the id
/// stands, and that cancels the older "no longer there" — an engine acting on both words would
/// remove a contact the server just said it has, while the refused copy keeps the book from
/// claiming to be whole (#1270 review round 33).
#[test]
fn a_continuation_row_that_brought_a_gone_contact_back_cancels_its_gone_word() {
    struct BroughtBack;
    impl crate::http::HttpExchange for BroughtBack {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetFolder") {
                let folder =
                    r#"<t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder>"#;
                let answer = format!(
                    r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>{folder}</m:Folders></m:GetFolderResponseMessage>"#
                );
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetFolder", &answer).into_bytes()));
            }
            if body.contains("<m:FindFolder") {
                let answer = r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder></m:FindFolderResponseMessage>"#;
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", answer).into_bytes()));
            }
            if body.contains("<m:FindItem") {
                let items: String =
                    ["c-2", "c-3"].iter().map(|id| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#)).collect();
                return Ok(crate::http::HttpResponse::new(200, find_ok(&items, true).into_bytes()));
            }
            if body.contains("<m:GetItem") {
                // (Each brought contact carries a long name: the room below is free at the start
                // yet too small for one of these copies.)
                let contact = |id: &str| {
                    format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/><t:DisplayName>{id}{}</t:DisplayName></t:Contact>"#, "0".repeat(4_000))
                };
                let row = |inner: String| {
                    format!(
                        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{inner}</m:Items></m:GetItemResponseMessage>"#
                    )
                };
                let messages = if body.contains(r#"Id="c-2""#) && body.contains(r#"Id="c-3""#) {
                    format!("{}{}", row(contact("c-2")), row(contact("c-3")))
                } else if body.contains(r#"Id="c-2""#) {
                    row(contact("c-2"))
                } else {
                    row(contact("c-3"))
                };
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()));
            }
            Ok(crate::http::HttpResponse::new(400, vec![]))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &BroughtBack);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, email: "ada@example.org".into(), contacts: true, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    out.contacts.push(mailcraft_model::remote::ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        gone: vec!["c-2".to_owned()],
        folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
        ..Default::default()
    });
    // (One slot and room for a plain contact alone: the fetch asks on its confirmation word,
    // yet every one of these fat copies is refused.)
    let mut room = ContactsRoom::sized(1, 512);
    let mut listed = std::collections::HashMap::new();
    listed.insert(String::new(), Some(vec![("c-2".to_string(), "k".to_owned()), ("c-3".to_string(), "k".to_owned())]));
    let short = vec![String::new()];
    let Some(Ok(())) = crate::standin::block_on(run.read_own_continuation(&request, None, &mut out, &mut room, &short, Some("people-1"), &listed))
    else {
        panic!("the continuation didn't answer")
    };
    let book = out.contacts.into_iter().next().expect("the own book is told");
    assert!(!book.gone.iter().any(|g| g == "c-2"), "the row that brought the contact back cancels the older word that it was gone: {:?}", book.gone);
    assert!(book.contacts.is_empty(), "the byte budget refused every copy: {:?}", book.contacts);
    assert!(!book.complete, "and a refused live copy keeps the book from claiming to be whole");
}

/// The omission confirmation's answers are evidence too: a candidate the listing left out comes
/// back alive, and only the slot is full so its copy is refused — the server still has it, and
/// an older "no longer there" for that id is the word that loses. A confirmation whose stood
/// words went into a buffer nobody read let the merge remove the clean cached copy the server
/// had just answered for (#1270 review round 34).
#[test]
fn a_confirmation_that_refused_a_left_out_contact_cancels_its_gone_word() {
    struct LeftOutStands;
    impl crate::http::HttpExchange for LeftOutStands {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetFolder") {
                let folder =
                    r#"<t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder>"#;
                let answer = format!(
                    r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>{folder}</m:Folders></m:GetFolderResponseMessage>"#
                );
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetFolder", &answer).into_bytes()));
            }
            if body.contains("<m:FindFolder") {
                let answer = r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder></m:FindFolderResponseMessage>"#;
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", answer).into_bytes()));
            }
            if body.contains("<m:FindItem") {
                // (The second listing: c-8, which the first one named, stepped over.)
                let items: String =
                    ["c-1", "c-2", "c-3"].iter().map(|id| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#)).collect();
                return Ok(crate::http::HttpResponse::new(200, find_ok(&items, true).into_bytes()));
            }
            if body.contains("<m:GetItem") {
                let thin = |id: &str| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/><t:DisplayName>{id}</t:DisplayName></t:Contact>"#);
                let row = |inner: String| {
                    format!(
                        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{inner}</m:Items></m:GetItemResponseMessage>"#
                    )
                };
                let messages = if body.contains(r#"Id="c-8""#) {
                    // (Alive - the server answered its body for the confirmation's ask.)
                    row(thin("c-8"))
                } else {
                    ["c-1", "c-2", "c-3"].iter().filter(|id| body.contains(&format!(r#"Id="{id}""#))).map(|id| row(thin(id))).collect()
                };
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()));
            }
            Ok(crate::http::HttpResponse::new(400, vec![]))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &LeftOutStands);
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        contacts: true,
        contact_held: Some(vec![mailcraft_model::sync::BookHeld { book: String::new(), public: false, ids: vec!["c-8".to_owned()], cursor: 0 }]),
        ..Default::default()
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    out.contacts.push(mailcraft_model::remote::ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        // (The older word: an earlier read's row said the server no longer had c-8.)
        gone: vec!["c-8".to_owned()],
        folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
        ..Default::default()
    });
    // (Three slots: the listed contacts fill them, and the confirmation's live copy finds no
    // place - a refusal of the copy, never a word about the contact.)
    let mut room = ContactsRoom::sized(3, usize::MAX);
    let mut listed = std::collections::HashMap::new();
    listed.insert(String::new(), Some(vec![("c-8".to_string(), "k".to_owned()), ("c-1".to_string(), "k".to_owned())]));
    let short = vec![String::new()];
    let Some(Ok(())) = crate::standin::block_on(run.read_own_continuation(&request, None, &mut out, &mut room, &short, Some("people-1"), &listed))
    else {
        panic!("the continuation didn't answer")
    };
    let book = out.contacts.into_iter().next().expect("the own book is told");
    assert!(!book.gone.iter().any(|g| g == "c-8"), "the confirmation's live answer cancels the older gone word: {:?}", book.gone);
    assert!(!book.complete, "the refused copy still keeps the book from claiming to be whole: {book:?}");
}

/// A batch whose first copy doesn't fit swallows the decoded rows behind it: the retention loop
/// breaks at the refusal and never reaches A's row, whose body is the server's word that A
/// stands. Every stood row of a decoded answer is reported before any copy is kept — keeping
/// asks for nothing more after a capacity stop (#1270 review round 34).
#[test]
fn a_batch_refused_at_one_contact_reports_the_contacts_behind_it_as_standing() {
    struct BigThenSmall;
    impl crate::http::HttpExchange for BigThenSmall {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            assert!(body.contains("<m:GetItem"), "only the batch read is asked for here");
            let fat = format!(
                r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-x" ChangeKey="k"/><t:DisplayName>{}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#,
                "0".repeat(8_000)
            );
            let thin = r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-a" ChangeKey="k"/><t:DisplayName>c-a</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#;
            Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &format!("{fat}{thin}")).into_bytes()))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &BigThenSmall);
    let ids = [("c-x".to_owned(), "k".to_owned()), ("c-a".to_owned(), "k".to_owned())];
    let mut room = ContactsRoom::new(0);
    let mut stood: Vec<String> = Vec::new();
    // (Room for the smallest contact a book could hold and no more: the fat copy is refused.)
    let cap_bytes = kept_bytes(&RemoteContact::default());
    let Some(Ok((found, _whole, cut, _hole, _missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &ids,
        &mut room,
        true,
        false,
        false,
        usize::MAX,
        cap_bytes,
        &mut Vec::new(),
        &mut stood,
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the read didn't answer")
    };
    assert!(found.is_empty() && cut, "the batch stopped at the copy that wouldn't fit: {found:?}");
    assert!(stood.iter().any(|s| s == "c-x"), "the refused row itself said the server has it: {stood:?}");
    assert!(stood.iter().any(|s| s == "c-a"), "and so did the row behind it, though no copy of it was kept: {stood:?}");
}

/// A stopped confirmation request must not take the book's finished fetches with it: the
/// listing walked, its contacts read, and then the sign-in is refused at the by-id question
/// about the contact the listing left out. The book goes into the result as the incomplete read
/// it is — its copies and its removal words intact — and the stop still ends the run; before,
/// the whole book vanished with the answer and the merge kept whatever the mailbox happened to
/// hold, the fetched copies least of all (#1270 review round 34).
#[test]
fn a_stop_in_the_confirmation_publishes_the_book_it_already_read() {
    struct StopsInConfirm;
    impl crate::http::HttpExchange for StopsInConfirm {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetFolder") {
                let folder =
                    r#"<t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder>"#;
                let answer = format!(
                    r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>{folder}</m:Folders></m:GetFolderResponseMessage>"#
                );
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetFolder", &answer).into_bytes()));
            }
            if body.contains("<m:FindFolder") {
                let answer = r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder></m:FindFolderResponseMessage>"#;
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", answer).into_bytes()));
            }
            if body.contains("<m:FindItem") {
                let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
                let contact = |id: &str| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="k"/></t:Contact>"#);
                // (Two pages, meeting at c-2; the held c-8 stands in neither.)
                let xml = if offset == 0 {
                    find_ok_total(&format!("{}{}", contact("c-1"), contact("c-2")), false, 2)
                } else {
                    find_ok_total(&contact("c-2"), true, 2)
                };
                return Ok(crate::http::HttpResponse::new(200, xml.into_bytes()));
            }
            if body.contains("<m:GetItem") {
                if body.contains(r#"Id="c-8""#) {
                    // (The sign-in is refused at the by-id question.)
                    return Ok(crate::http::HttpResponse::new(401, vec![]));
                }
                let row = |id: &str| {
                    format!(
                        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="{id}" ChangeKey="k"/><t:DisplayName>{id}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#
                    )
                };
                let messages: String = ["c-1", "c-2"].iter().filter(|id| body.contains(&format!(r#"Id="{id}""#))).map(|id| row(id)).collect();
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()));
            }
            Ok(crate::http::HttpResponse::new(400, vec![]))
        }
    }
    let client = calendar_client();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        contacts: true,
        contact_held: Some(vec![mailcraft_model::sync::BookHeld { book: String::new(), public: false, ids: vec!["c-8".to_owned()], cursor: 0 }]),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let Some(result) = crate::standin::block_on(sync_directory(&client, &StopsInConfirm, &request, &cancel, &mut |_| true)) else {
        panic!("the refused sign-in is told, not thrown");
    };
    assert!(result.auth_refused, "the refusal still ends the run");
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id.is_empty())).expect("the stopped book is published");
    assert!(!book.complete, "a book the stop overtook is never whole");
    let ids: Vec<&str> = book.contacts.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["c-1", "c-2"], "the contacts the book did read ride with it: {ids:?}");
    assert!(book.gone.iter().all(|g| g != "c-8"), "the refused question says nothing about c-8: {:?}", book.gone);
}

/// A batch that refused one row and answered another with a contact too big for the room: the
/// refused row's one-at-a-time retry used to win a fresh request after the room had said it was
/// done with, and a contact standing there was even kept — a copy the read had just refused
/// room for. A row refused for size stops the asking for its siblings too: nothing of this run
/// could keep what they answer, and the budget belongs to a book that still has room
/// (#1270 review round 35).
#[test]
fn a_row_is_not_asked_alone_after_a_sibling_refused_for_size() {
    struct RefusedAndOversized {
        asked: std::sync::Mutex<usize>,
    }
    impl crate::http::HttpExchange for RefusedAndOversized {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            *self.asked.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) += 1;
            if body.contains(r#"Id="c-fat""#) {
                let big = "0".repeat(8_000);
                let refused = r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Not now.</m:MessageText><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:GetItemResponseMessage>"#;
                let fat = format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-fat" ChangeKey="k"/><t:DisplayName>Heavy</t:DisplayName><t:TextBody>{big}</t:TextBody></t:Contact></m:Items></m:GetItemResponseMessage>"#
                );
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &format!("{refused}{fat}")).into_bytes()));
            }
            // (Alone, the refused row's contact stands and would fit: the stop must keep the
            // question from being asked at all.)
            Ok(crate::http::HttpResponse::new(
                200,
                crate::standin::response(
                    "GetItem",
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-8" ChangeKey="k"/><t:DisplayName>Standing</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#,
                )
                .into_bytes(),
            ))
        }
    }
    let client = calendar_client();
    let server = RefusedAndOversized { asked: std::sync::Mutex::new(0) };
    let mut run = directory_run(&client, &server);
    // (The room stands free; the read's own byte share is what the oversized contact
    // outgrows - the stop comes from the share, not from a room spent whole.)
    let mut room = ContactsRoom::sized(10, 1_000_000);
    let Some(Ok((found, whole, out_of_room, hole, _missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &[("c-8".into(), "k".into()), ("c-fat".into(), "k".into())],
        &mut room,
        false,
        false,
        false,
        usize::MAX,
        6_000,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the read didn't answer")
    };
    assert!(out_of_room && !whole && !hole, "the oversized sibling cut the read: cut {out_of_room} whole {whole} hole {hole}");
    assert!(found.is_empty(), "the refused row isn't asked alone after the stop, let alone kept: {found:?}");
    assert_eq!(*server.asked.lock().unwrap_or_else(|poisoned| poisoned.into_inner()), 1, "one batch, and no fresh request behind the capacity stop");
}

/// A confirmation read that finds a live copy too big to keep stops retaining — but not asking:
/// the rows behind it are owed their word, and a "not found" among them costs no slot. Cutting
/// the read at the unkeepable copy left that deletion unconfirmed, and the engine removed
/// nothing (#1270 review round 35).
#[test]
fn a_confirmation_keeps_asking_past_a_live_copy_it_cannot_keep() {
    struct FatThenGone;
    impl crate::http::HttpExchange for FatThenGone {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let big = "0".repeat(8_000);
            let mut rows = String::new();
            if body.contains(r#"Id="c-fat""#) {
                rows.push_str(&format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-fat" ChangeKey="k"/><t:DisplayName>Heavy</t:DisplayName><t:TextBody>{big}</t:TextBody></t:Contact></m:Items></m:GetItemResponseMessage>"#
                ));
            }
            if body.contains(r#"Id="c-g""#) {
                rows.push_str(r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Gone.</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:GetItemResponseMessage>"#);
            }
            if body.contains(r#"Id="c-s""#) {
                rows.push_str(r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-s" ChangeKey="k"/><t:DisplayName>Small</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#);
            }
            Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &rows).into_bytes()))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &FatThenGone);
    // (Room for one minimal copy: the fat answer behind it can't be kept, and neither can the
    // small one after it — but both of their words are owed.)
    let mut room = ContactsRoom::sized(1, 6_000);
    let mut said_gone = Vec::new();
    let mut stood = Vec::new();
    let Some(Ok((found, whole, out_of_room, hole, missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &[("c-fat".into(), "k".into()), ("c-g".into(), "k".into()), ("c-s".into(), "k".into())],
        &mut room,
        false,
        true,
        false,
        usize::MAX,
        usize::MAX,
        &mut said_gone,
        &mut stood,
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the confirmation didn't answer")
    };
    assert!(found.is_empty(), "nothing fits this room: {found:?}");
    assert!(!whole && out_of_room && !hole, "the read says the room cut it, not the server: whole {whole} cut {out_of_room} hole {hole}");
    assert_eq!(missing, ["c-g".to_owned()], "the gone behind the unkeepable copy was asked all the same: {missing:?}");
    assert_eq!(said_gone, ["c-g".to_owned()], "and named for the caller carrying partial results: {said_gone:?}");
    assert!(stood.contains(&"c-fat".to_owned()) && stood.contains(&"c-s".to_owned()), "both live rows said the server has them: {stood:?}");
}

/// A continuation fetch had kept newly listed contacts when a request refused the sign-in: the
/// stopped continuation publishes them on the download it leaves behind — the engine applies
/// that incomplete download as the book stands, and fetches the server had already answered for
/// must not vanish with the error (#1270 review round 35).
#[test]
fn a_continuation_fetch_that_stops_publishes_what_it_kept() {
    struct ThirtyThenRefused;
    impl crate::http::HttpExchange for ThirtyThenRefused {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetFolder") {
                let folder =
                    r#"<t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder>"#;
                let answer = format!(
                    r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>{folder}</m:Folders></m:GetFolderResponseMessage>"#
                );
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetFolder", &answer).into_bytes()));
            }
            if body.contains("<m:FindFolder") {
                let answer = r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder></m:FindFolderResponseMessage>"#;
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", answer).into_bytes()));
            }
            if body.contains("<m:FindItem") {
                let items: String = (0..30).map(|i| format!(r#"<t:Contact><t:ItemId Id="c-{i}" ChangeKey="k"/></t:Contact>"#)).collect();
                return Ok(crate::http::HttpResponse::new(200, find_ok_total(&items, true, 30).into_bytes()));
            }
            let ids: Vec<usize> = body
                .split(r#"Id="c-"#)
                .skip(1)
                .map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0))
                .collect();
            if ids.iter().any(|n| *n >= 25) {
                // (The sign-in is refused before the second batch's answers come.)
                return Ok(crate::http::HttpResponse::new(401, vec![]));
            }
            let messages: String = ids
                .iter()
                .map(|n| format!(r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-{n}" ChangeKey="k"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#))
                .collect();
            Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &ThirtyThenRefused);
    let request = mailcraft_model::sync::EwsDirectoryRequest { account: 1, email: "ada@example.org".into(), contacts: true, ..Default::default() };
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    out.contacts.push(mailcraft_model::remote::ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
        ..Default::default()
    });
    let mut room = ContactsRoom::sized(1_000, 8_000_000);
    let short = vec![String::new()];
    let stopped = crate::standin::block_on(run.read_own_continuation(
        &request,
        None,
        &mut out,
        &mut room,
        &short,
        Some("people-1"),
        &std::collections::HashMap::new(),
    ));
    assert!(matches!(stopped, Some(Err(Asked::Stop(Stop::Auth)))), "the refusal stops the continuation");
    let book = out.contacts.into_iter().next().expect("the own book is told");
    assert_eq!(book.contacts.len(), 25, "the first batch's fetches ride the stop onto the download: {}", book.contacts.len());
    assert!(!book.complete, "a stopped continuation is no whole book");
}

/// A continuation's confirmation kept a candidate's newer copy when a later request refused the
/// sign-in: the newer copy rides into the book in place of the older one, whose room comes back
/// — the read spent its place on the fetch, and a stop that dropped it left the book with the
/// stale copy the server had already answered past (#1270 review round 35).
#[test]
fn a_stopped_continuation_confirmation_replaces_the_copy_it_kept() {
    struct RenewedThenRefused;
    impl crate::http::HttpExchange for RenewedThenRefused {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetFolder") {
                let folder =
                    r#"<t:ContactsFolder><t:FolderId Id="people-1" ChangeKey="k"/><t:DisplayName>Contacts</t:DisplayName></t:ContactsFolder>"#;
                let answer = format!(
                    r#"<m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>{folder}</m:Folders></m:GetFolderResponseMessage>"#
                );
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetFolder", &answer).into_bytes()));
            }
            if body.contains("<m:FindFolder") {
                let answer = r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder></m:FindFolderResponseMessage>"#;
                return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", answer).into_bytes()));
            }
            if body.contains("<m:FindItem") {
                // (The second listing names nothing: everything the book held is a candidate.)
                return Ok(crate::http::HttpResponse::new(200, find_ok_total("", true, 0).into_bytes()));
            }
            if body.contains(r#"Id="c-z25""#) {
                // (The sign-in is refused with the last candidate still unasked.)
                return Ok(crate::http::HttpResponse::new(401, vec![]));
            }
            let mut messages = String::new();
            if body.contains(r#"Id="c-1""#) {
                messages.push_str(r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-1" ChangeKey="k2"/><t:DisplayName>Renewed one</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#);
            }
            for n in 1..=25 {
                if body.contains(&format!(r#"Id="c-z{n}""#)) {
                    messages.push_str(&format!(r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-z{n}" ChangeKey="k"/><t:DisplayName>Person z{n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#));
                }
            }
            Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &messages).into_bytes()))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &RenewedThenRefused);
    let mut request =
        mailcraft_model::sync::EwsDirectoryRequest { account: 1, email: "ada@example.org".into(), contacts: true, ..Default::default() };
    let mut held_ids = vec!["c-1".to_owned()];
    held_ids.extend((1..=25).map(|n| format!("c-z{n}")));
    request.contact_held = Some(vec![mailcraft_model::sync::BookHeld { book: String::new(), ids: held_ids, public: false, cursor: 0 }]);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    out.contacts.push(mailcraft_model::remote::ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        contacts: vec![RemoteContact { id: "c-1".into(), change_key: "k".into(), display_name: "Old one".into(), ..Default::default() }],
        folder: Some(mailcraft_model::contact_sync::RemoteContactFolder { id: String::new(), name: "Contacts".into(), ..Default::default() }),
        ..Default::default()
    });
    let mut room = ContactsRoom::sized(1_000, 8_000_000);
    let mut listed = std::collections::HashMap::new();
    listed.insert(String::new(), Some(vec![("c-1".to_string(), "k".to_owned())]));
    let short = vec![String::new()];
    let stopped = crate::standin::block_on(run.read_own_continuation(&request, None, &mut out, &mut room, &short, Some("people-1"), &listed));
    assert!(matches!(stopped, Some(Err(Asked::Stop(Stop::Auth)))), "the refusal stops the confirmation");
    let book = out.contacts.into_iter().next().expect("the own book is told");
    let renewed = book.contacts.iter().find(|c| c.id == "c-1").expect("the candidate stands with the copy the confirmation kept");
    assert_eq!(renewed.display_name, "Renewed one", "the newer copy took the older one's place: {}", renewed.display_name);
    assert!(
        book.contacts.iter().any(|c| c.id == "c-z1"),
        "the other kept fetches ride the stop too: {:?}",
        book.contacts.iter().map(|c| c.id.as_str()).collect::<Vec<_>>()
    );
    assert!(!book.complete, "a stopped confirmation vouches for nothing beyond its answers");
}

/// A copy bigger than the bytes left stops this read from keeping more, but says nothing about
/// the room itself: the slots stay for the next book, where a confirmation that carries a gone
/// contact frees bytes again. A refusal that erased the whole slot count left later books
/// without room a freed contact had handed back (#1270 review round 36).
#[test]
fn a_too_big_copy_refused_for_bytes_leaves_the_rooms_slots() {
    let small = RemoteContact { id: "c-1".into(), ..Default::default() };
    let big = RemoteContact { id: "c-2".into(), display_name: "N".repeat(8_000), ..Default::default() };
    let mut room = ContactsRoom::sized(3, kept_bytes(&small) * 3);
    assert!(room.spend(&small, true), "the first copy fits");
    assert!(!room.spend(&big, true), "the oversized copy is refused for its bytes");
    assert!(!room.spent(), "the refusal leaves the other slots where they are: {:?}", room.spare());
    assert!(room.spend(&small, true), "the next copy of its size still has room");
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
    let mut room = EventsRoom::keeping_back(0);
    let (mut changed, mut answered, mut said_gone) = (Vec::new(), Vec::new(), Vec::new());
    let ids = ["s-flip".to_owned(), "s-stop".to_owned()];
    let by_name = ["s-flip".to_owned(), "s-stop".to_owned()];
    let expected = ["s-flip".to_owned(), "s-stop".to_owned()];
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
    assert_eq!(said_gone, ["s-flip".to_owned()], "the kind flip the batch never reached rides the stop: {said_gone:?}");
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
    let mut room = EventsRoom::keeping_back(0);
    let (mut changed, mut answered, mut said_gone) = (Vec::new(), Vec::new(), Vec::new());
    let ids = ["s-mix".to_owned(), "s-stop".to_owned()];
    let by_name = ["s-stop".to_owned()];
    let expected = ["s-mix".to_owned(), "s-stop".to_owned()];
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
    assert_eq!(said_gone, ["s-mix".to_owned()], "the kind flip the batch answered rides the stop: {said_gone:?}");
}

/// The confirmation asks presence and absence only: a live copy the room could hold is kept
/// nowhere and charges nothing — its standing alone is the answer, and the room stays whole
/// for the books behind it (#1270 review round 34).
#[test]
fn an_ask_only_confirmation_keeps_nothing_it_could_hold() {
    struct LiveAndGone;
    impl crate::http::HttpExchange for LiveAndGone {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let mut rows = String::new();
            if body.contains(r#"Id="c-ask-live""#) {
                rows.push_str(r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-ask-live" ChangeKey="k"/><t:DisplayName>Standing</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#);
            }
            if body.contains(r#"Id="c-ask-gone""#) {
                rows.push_str(r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Gone.</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:GetItemResponseMessage>"#);
            }
            Ok(crate::http::HttpResponse::new(200, crate::standin::response("GetItem", &rows).into_bytes()))
        }
    }
    let client = calendar_client();
    let mut run = directory_run(&client, &LiveAndGone);
    let mut room = ContactsRoom::sized(5, 60_000);
    let before = room.spare();
    let mut said_gone = Vec::new();
    let mut stood = Vec::new();
    let Some(Ok((found, _whole, _out_of_room, _hole, _missing))) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &[("c-ask-live".into(), "k".into()), ("c-ask-gone".into(), "k".into())],
        &mut room,
        false,
        true,
        true,
        usize::MAX,
        usize::MAX,
        &mut said_gone,
        &mut stood,
        &mut Vec::new(),
        &mut 0u32,
    )) else {
        panic!("the confirmation didn't answer")
    };
    assert!(found.is_empty(), "the confirmation keeps no copy, even one the room could hold: {found:?}");
    assert_eq!(room.spare(), before, "and it charges nothing for the standing one");
    assert!(stood.iter().any(|s| s == "c-ask-live"), "the live row still says it stands: {stood:?}");
    assert!(said_gone.iter().any(|g| g == "c-ask-gone"), "and the gone row still says it is gone: {said_gone:?}");
}
