// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a directory run makes of a calendar, contact and to-do upload, and of a read.

use std::future::{Future, ready};
use std::sync::Mutex;

use mailcraft_model::contact_sync::{ContactChangeKind, ContactField, ContactOp, ContactResult, ContactsUpload};
use mailcraft_model::remote::{EventChangeKind, EventFields, EventOp, EventTime, RemoteContact};
use mailcraft_model::remote_tasks::{TaskOp, TaskOpKind};
use mailcraft_model::{Importance, TaskFields, TaskPatch};

use super::*;

/// An exchange that records the one request and answers a `DeleteItem` with success.
struct Recording {
    body: Mutex<String>,
}

impl crate::http::HttpExchange for Recording {
    fn exchange(&self, request: &crate::http::HttpRequest) -> impl Future<Output = Result<crate::http::HttpResponse, crate::http::TransportError>> {
        *self.body.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = String::from_utf8_lossy(request.body()).into_owned();
        let body = crate::standin::response(
            "DeleteItem",
            "<m:DeleteItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode></m:DeleteItemResponseMessage>",
        );
        ready(Ok(crate::http::HttpResponse::new(200, body.into_bytes())))
    }
}

#[test]
fn a_contact_deletion_goes_as_a_delete_item_and_needs_no_card() {
    let recording = Recording { body: Mutex::new(String::new()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        contact_changes: Some(ContactsUpload {
            account: 1,
            email: "ada@example.org".into(),
            ops: vec![ContactOp { kind: ContactChangeKind::Delete, contact: 7, remote: "contact-id".into(), ..Default::default() }],
        }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &recording, &request, &cancel, &mut |_| true)).unwrap();
    assert_eq!(result.contacts_uploaded.as_ref().unwrap().outcomes[0].result, ContactResult::Done);
    let body = recording.body.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    assert!(body.contains("<m:DeleteItem") && body.contains("contact-id"), "{body}");
}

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
    let event = event_from_fields(&op, "");
    assert_eq!(event.title, "Lunch");
    assert_eq!((event.start, event.end), (1_800, 3_600));
    assert_eq!(event.importance, Importance::High);
    assert!(!event.all_day);
}

/// A change writes only the fields it names, sends every dictionary entry through its indexed
/// URI, clears the entries the contact leaves empty, and names the item by its change key.
#[test]
fn a_contact_update_writes_only_the_fields_it_names() {
    let values = RemoteContact {
        id: "contact-id".into(),
        display_name: "Grace Hopper".into(),
        notes: "a note".into(),
        emails: vec![mailcraft_model::Labeled::new("work", "grace@example.org")],
        phones: vec![mailcraft_model::Labeled::new("mobile", "+1 555 0100"), mailcraft_model::Labeled::new("home", "+1 555 0200")],
        change_key: "key-1".into(),
        ..Default::default()
    };
    let fields = [ContactField::DisplayName, ContactField::Emails, ContactField::Phones].into_iter().collect();
    let body = directory::update_contact(&fields, &values, "contact-id", "key-1").write();
    assert!(body.contains(r#"<t:ItemId Id="contact-id" ChangeKey="key-1"/>"#), "{body}");
    assert!(body.contains(r#"ConflictResolution="NeverOverwrite""#), "a stale key is refused, not written over: {body}");
    assert!(body.contains(r#"<t:FieldURI FieldURI="contacts:DisplayName"/>"#), "{body}");
    // the note was not named: the server's copy of it is left alone
    assert!(!body.contains("item:Body"), "{body}");
    assert!(!body.contains("contacts:Nickname"), "{body}");
    assert!(body.contains(r#"<t:IndexedFieldURI FieldURI="contacts:EmailAddress" FieldIndex="EmailAddress1"/>"#), "{body}");
    // the second address slot is named too: it is cleared, not left standing
    assert!(body.contains(r#"<t:IndexedFieldURI FieldURI="contacts:EmailAddress" FieldIndex="EmailAddress2"/>"#), "{body}");
    assert!(body.contains(r#"<t:IndexedFieldURI FieldURI="contacts:PhoneNumber" FieldIndex="MobilePhone"/>"#), "{body}");
    assert!(body.contains(r#"<t:IndexedFieldURI FieldURI="contacts:PhoneNumber" FieldIndex="HomePhone"/>"#), "{body}");
    assert!(body.contains(r#"<t:IndexedFieldURI FieldURI="contacts:PhoneNumber" FieldIndex="Pager"/>"#), "{body}");
    // no business number here: the server's BusinessPhone is set empty, not left standing
    assert!(
        body.contains(r#"<t:IndexedFieldURI FieldURI="contacts:PhoneNumber" FieldIndex="BusinessPhone"/><t:Contact><t:PhoneNumbers><t:Entry Key="BusinessPhone"/></t:PhoneNumbers></t:Contact>"#),
        "{body}"
    );
}

/// A field the owner emptied is cleared on the server, not skipped: the notes with a delete, the
/// categories the server once listed with one, and the birthday.
#[test]
fn emptied_contact_fields_are_cleared_not_skipped() {
    let values = RemoteContact { id: "contact-id".into(), categories: Some(Vec::new()), ..Default::default() };
    let fields = [ContactField::Notes, ContactField::Categories, ContactField::Birthday, ContactField::Websites].into_iter().collect();
    let body = directory::update_contact(&fields, &values, "contact-id", "").write();
    assert!(body.contains(r#"<t:DeleteItemField><t:FieldURI FieldURI="item:Body"/>"#), "{body}");
    assert!(body.contains(r#"<t:DeleteItemField><t:FieldURI FieldURI="item:Categories"/>"#), "{body}");
    assert!(body.contains(r#"<t:DeleteItemField><t:FieldURI FieldURI="contacts:Birthday"/>"#), "{body}");
    assert!(body.contains(r#"<t:DeleteItemField><t:FieldURI FieldURI="contacts:BusinessHomePage"/>"#), "{body}");
    // without a change key the item is named by its id alone — and nothing can be held to it,
    // so the server isn't asked to refuse on a key it was never given
    assert!(body.contains(r#"<t:ItemId Id="contact-id"/>"#), "{body}");
    assert!(body.contains(r#"ConflictResolution="AlwaysOverwrite""#), "no key, no never-overwrite: {body}");
    // categories the server never listed stay as they are
    let values = RemoteContact { id: "contact-id".into(), categories: None, ..Default::default() };
    let body = directory::update_contact(&fields, &values, "contact-id", "").write();
    assert!(!body.contains("item:Categories"), "{body}");
}

/// An exchange that answers one request with a made contact.
struct Made;

impl crate::http::HttpExchange for Made {
    fn exchange(&self, request: &crate::http::HttpRequest) -> impl Future<Output = Result<crate::http::HttpResponse, crate::http::TransportError>> {
        assert!(String::from_utf8_lossy(request.body()).contains("<m:CreateItem"));
        let body = crate::standin::response(
            "CreateItem",
            r#"<m:CreateItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="made-id" ChangeKey="key-2"/></t:Contact></m:Items></m:CreateItemResponseMessage>"#,
        );
        ready(Ok(crate::http::HttpResponse::new(200, body.into_bytes())))
    }
}

/// A new contact comes back with the id and the mark the server made it under — the answer that
/// says "made" without saying "which" is what makes duplicates.
#[test]
fn a_new_contact_comes_back_with_the_id_the_server_gave_it() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        contact_changes: Some(ContactsUpload {
            account: 1,
            email: "ada@example.org".into(),
            ops: vec![ContactOp {
                kind: ContactChangeKind::Create,
                contact: 9,
                values: RemoteContact { display_name: "Grace Hopper".into(), ..Default::default() },
                ..Default::default()
            }],
        }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &Made, &request, &cancel, &mut |_| true)).unwrap();
    let outcome = &result.contacts_uploaded.unwrap().outcomes[0];
    assert_eq!(outcome.result, ContactResult::Done);
    assert_eq!(outcome.remote, "made-id");
    assert_eq!(outcome.change_key, "key-2");
}

/// The server's copy changed since it was read here: the change comes back refused, so the
/// engine puts the server's version back instead of writing over it.
struct Stale;

impl crate::http::HttpExchange for Stale {
    fn exchange(&self, request: &crate::http::HttpRequest) -> impl Future<Output = Result<crate::http::HttpResponse, crate::http::TransportError>> {
        assert!(String::from_utf8_lossy(request.body()).contains("<m:UpdateItem"));
        let body = crate::standin::response(
            "UpdateItem",
            r#"<m:UpdateItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorStaleObject</m:ResponseCode></m:UpdateItemResponseMessage>"#,
        );
        ready(Ok(crate::http::HttpResponse::new(200, body.into_bytes())))
    }
}

#[test]
fn a_stale_contact_change_comes_back_refused() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new("test")).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        contact_changes: Some(ContactsUpload {
            account: 1,
            email: "ada@example.org".into(),
            ops: vec![ContactOp {
                kind: ContactChangeKind::Change,
                contact: 9,
                remote: "contact-id".into(),
                fields: [ContactField::Last].into_iter().collect(),
                values: RemoteContact { change_key: "old-key".into(), ..Default::default() },
                ..Default::default()
            }],
        }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &Stale, &request, &cancel, &mut |_| true)).unwrap();
    assert_eq!(result.contacts_uploaded.unwrap().outcomes[0].result, ContactResult::Refused);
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
        contacts: true,
        tasks: true,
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

/// A read of the calendar alone (#1274) asks for the calendars and nothing else: no contacts,
/// no to-do list.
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
    assert!(result.calendars.is_some() && result.contacts.is_empty() && result.tasks.is_none());
    assert!(result.events.iter().all(|download| (download.from, download.to) == (request.from, request.to)));
    let bodies = logged.bodies.lock().unwrap().clone();
    assert!(bodies.iter().any(|body| body.contains("\"calendar\"")), "{bodies:?}");
    assert!(bodies.iter().all(|body| !body.contains("\"contacts\"") && !body.contains("\"tasks\"")), "{bodies:?}");
    assert!(bodies.iter().all(|body| !body.contains("CreateItem") && !body.contains("UpdateItem") && !body.contains("DeleteItem")));
}

#[test]
fn a_task_patch_becomes_a_to_do() {
    let op = TaskOp {
        kind: TaskOpKind::Create,
        patch: TaskPatch { title: Some("Send it".into()), importance: Some(Importance::Low), ..Default::default() },
        ..Default::default()
    };
    let task = task_from_patch(&op);
    assert_eq!(task.title, "Send it");
    assert_eq!(task.importance, Importance::Low);
    let _ = TaskFields::default();
}

struct TruncatedCalendar(crate::standin::StandIn);

impl crate::http::HttpExchange for TruncatedCalendar {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        if !body.contains("<m:CalendarView") {
            return self.0.exchange(request).await;
        }
        let first = body.contains("StartDate=\"2026-11-01T00:00:00Z\"");
        let second = body.contains("EndDate=\"2026-11-03T00:00:00Z\"");
        let last = !(first && second);
        let item = |id: &str, start: &str, end: &str| {
            format!(r#"<t:CalendarItem><t:ItemId Id="{id}" /><t:Start>{start}</t:Start><t:End>{end}</t:End></t:CalendarItem>"#)
        };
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

/// Shared folders alone still can't describe the account's own calendars — but every contacts
/// folder read there comes as a list of its own, said to be the shared person's. The stand-in
/// takes the `t:Mailbox` qualifier as it comes: the shared requests reach it in their true shape.
#[test]
fn shared_folders_alone_cannot_replace_the_account_directory() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = crate::standin::StandIn::new();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        shared: vec![mailcraft_model::sync::EwsSharedMailbox {
            address: "shared@example.org".into(),
            calendar: true,
            contacts: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    assert!(!result.calendars.unwrap().complete);
    assert!(!result.contacts.is_empty());
    assert!(result.contacts.iter().all(|list| list.folder.as_ref().is_some_and(|f| f.owner == FolderOwner::Person("shared@example.org".into()))));
}

/// The stand-in's contacts page, with one card that can't be read in it. The page's own
/// `IndexedPagingOffset` counts every entry the server sent, so it — not the count of what
/// could be read — must carry the next request.
struct DroppingContacts {
    standin: crate::standin::StandIn,
    offsets: Mutex<Vec<String>>,
}

impl crate::http::HttpExchange for DroppingContacts {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        if !body.contains("<m:FindItem") {
            return self.pass_through(request).await;
        }
        let offset = body.find("Offset=\"").map(|at| body[at + 8..].chars().take_while(|c| *c != '"').collect::<String>()).unwrap_or_default();
        self.offsets.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(offset.clone());
        let card = |id: &str| format!(r#"<t:Contact><t:ItemId Id="{id}" ChangeKey="c" /><t:DisplayName>{id}</t:DisplayName></t:Contact>"#);
        let reply = match offset.as_str() {
            // one page of three cards, the middle one unreadable: the server counted three.
            "0" => crate::standin::response(
                "FindItem",
                &format!(
                    r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="false" IndexedPagingOffset="3"><t:Items>{}<t:Contact><t:DisplayName>unreadable</t:DisplayName></t:Contact>{}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#,
                    card("one"),
                    card("two"),
                ),
            ),
            "3" => crate::standin::response(
                "FindItem",
                &format!(
                    r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="true"><t:Items>{}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#,
                    card("four"),
                ),
            ),
            other => panic!("asked for offset {other}: the page's own offset was not carried over"),
        };
        Ok(crate::http::HttpResponse::new(200, reply.into_bytes()))
    }
}

impl DroppingContacts {
    async fn pass_through(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        self.standin.exchange(request).await
    }
}

#[test]
fn a_dropped_card_neither_hides_the_rest_nor_looks_complete() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = DroppingContacts { standin: crate::standin::StandIn::new(), offsets: Mutex::new(Vec::new()) };
    let request = mailcraft_model::sync::EwsDirectoryRequest { contacts: true, from: 1, to: 2_000_000_000, ..Default::default() };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    // One snapshot: a failure message that locks the log twice would deadlock before telling.
    let asked = server.offsets.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    assert!(asked.iter().any(|offset| offset == "0") && asked.iter().any(|offset| offset == "3"), "asked for {} pages: {asked:?}", asked.len());
    assert_eq!(result.contacts.len(), 1, "the one contacts folder");
    let download = &result.contacts[0];
    assert!(!download.complete, "a card was left out — what follows must not look like all there is");
    for id in ["one", "two", "four"] {
        assert_eq!(download.contacts.iter().filter(|c| c.id == id).count(), 1, "{id} exactly once");
    }
    assert_eq!(download.contacts.iter().filter(|c| c.display_name == "unreadable").count(), 0);
}

/// A meeting sent on: the note goes in as the new body (the forwarded item keeps its own), the
/// parts follow the schema's order, and an empty recipient list is never sent empty.
#[test]
fn a_forward_carries_the_note_as_its_new_body() {
    let to = [mailcraft_model::Address::new("Cy", "cy@example.org")];
    let sent = forward_item("item-7", &to, "Look at this", true).write();
    assert!(sent.contains("MessageDisposition=\"SendAndSaveCopy\""), "a sent forward goes out: {sent}");
    let to_at = sent.find("<t:ToRecipients>").unwrap();
    let item_at = sent.find("Id=\"item-7\"").unwrap();
    let body_at = sent.find("<t:NewBodyContent").unwrap();
    assert!(to_at < item_at && item_at < body_at, "ToRecipients, ReferenceItemId, NewBodyContent: {sent}");
    assert!(!sent.contains("<t:Body>"), "the note is the new body, not a replacement: {sent}");
    let held = forward_item("item-7", &to, "  ", false).write();
    assert!(held.contains("MessageDisposition=\"SaveOnly\""), "not sent, so saved: {held}");
    assert!(!held.contains("NewBodyContent"), "no note, no body: {held}");
    let nobody = forward_item("item-7", &[], "hi", true).write();
    assert!(!nobody.contains("<t:ToRecipients>"), "a recipient list needs at least one mailbox: {nobody}");
}

/// The stand-in's folder pages, with one folder that can't be read in the first. The second
/// page is clean and last: completeness must be decided over all pages, not the last one alone.
struct DroppingFolders {
    standin: crate::standin::StandIn,
    offsets: Mutex<Vec<String>>,
}

impl crate::http::HttpExchange for DroppingFolders {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        if !body.contains("<m:FindFolder") {
            return self.standin.exchange(request).await;
        }
        let offset = body.find("Offset=\"").map(|at| body[at + 8..].chars().take_while(|c| *c != '"').collect::<String>()).unwrap_or_default();
        self.offsets.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(offset.clone());
        let folder = |id: &str| {
            format!(
                r#"<t:Folder><t:FolderId Id="{id}" ChangeKey="f" /><t:DisplayName>{id}</t:DisplayName><t:FolderClass>IPF.Contact</t:FolderClass><t:EffectiveRights><t:Read>true</t:Read><t:Modify>true</t:Modify></t:EffectiveRights></t:Folder>"#
            )
        };
        let reply = match offset.as_str() {
            // two folders, the second unreadable: the server counted two.
            "0" => crate::standin::response(
                "FindFolder",
                &format!(
                    r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="false" IndexedPagingOffset="2"><t:Folders>{}<t:Folder><t:DisplayName>unreadable</t:DisplayName></t:Folder></t:Folders></m:RootFolder></m:FindFolderResponseMessage>"#,
                    folder("books")
                ),
            ),
            "2" => crate::standin::response(
                "FindFolder",
                &format!(
                    r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="true"><t:Folders>{}</t:Folders></m:RootFolder></m:FindFolderResponseMessage>"#,
                    folder("more")
                ),
            ),
            other => panic!("asked for folder offset {other}: the page's own offset was not carried over"),
        };
        Ok(crate::http::HttpResponse::new(200, reply.into_bytes()))
    }
}

#[test]
fn a_dropped_folder_on_an_early_page_is_not_forgotten_by_a_clean_last_page() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = DroppingFolders { standin: crate::standin::StandIn::new(), offsets: Mutex::new(Vec::new()) };
    let request = mailcraft_model::sync::EwsDirectoryRequest { contacts: true, from: 1, to: 2_000_000_000, ..Default::default() };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    assert!(!result.contacts.is_empty(), "the readable folders still came in");
    assert!(
        result.contacts.iter().all(|list| !list.complete),
        "one folder was left out unreadable — no list of this run may claim to be all there is"
    );
}

/// A rule that repeats every other year: neither yearly pattern in the EWS schema has an
/// interval, and sending it as a yearly one would quietly repeat too often. It is refused
/// without the server ever seeing the change.
#[test]
fn a_rule_every_other_year_is_refused_rather_than_sent_annual() {
    struct NoWrites;
    impl crate::http::HttpExchange for NoWrites {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            panic!("the server must not see a change it can't keep: {}", String::from_utf8_lossy(request.body()));
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        changes: Some(mailcraft_model::remote::EventsUpload {
            account: 1,
            email: "ada@example.org".into(),
            ops: vec![EventOp {
                kind: EventChangeKind::Update,
                remote: "event-9".into(),
                fields: EventFields {
                    repeat: Some(mailcraft_model::remote::EventRepeat {
                        rule: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Yearly, interval: 2, ..Default::default() }),
                        first: mailcraft_time::Date::new(2026, 11, 30).unwrap(),
                    }),
                    ..Default::default()
                },
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &NoWrites, &request, &cancel, &mut |_| true)).unwrap();
    let outcome = &result.uploaded.unwrap().outcomes[0];
    assert_eq!(outcome.result, mailcraft_model::remote::EventResult::Refused, "an every-two-years rule has no EWS shape");
    assert!(outcome.error.contains("every 2 years"), "the refusal says what can't be kept: {}", outcome.error);
}

/// A server that only knows the Exchange 2010 schema: the client steps its version down and the
/// directory read must then leave `item:TextBody` out — that schema hasn't it, and a read naming
/// it fails whole. `item:Body` it has and the read keeps naming it.
#[test]
fn a_2010_server_reads_the_directory_without_the_plain_text_body() {
    let standin = crate::standin::StandIn::new();
    standin.state().exchange2010 = true;
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request =
        mailcraft_model::sync::EwsDirectoryRequest { calendars: true, contacts: true, tasks: true, from: 1, to: 2_000_000_000, ..Default::default() };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &standin, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.errors.is_empty(), "the 2010 server answers the directory read: {:?}", result.errors);
    assert!(result.calendars.unwrap().complete, "the calendar listing is whole");
}

/// `FindItem` without a view answers with the mailbox's series masters, paged as
/// a server pages them; a `CalendarView` stays empty; everything else the stand-in answers.
struct TooManyMasters {
    standin: crate::standin::StandIn,
    /// How many masters this stub has handed out so far, in pages of 512.
    handed: std::sync::Mutex<usize>,
    /// How many masters the mailbox has in all.
    total: usize,
}

impl crate::http::HttpExchange for TooManyMasters {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        if body.contains("<m:FindItem") && body.contains("<m:CalendarView") {
            let reply = crate::standin::response(
                "FindItem",
                r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="true"><t:Items /></m:RootFolder></m:FindItemResponseMessage>"#,
            );
            return Ok(crate::http::HttpResponse::new(200, reply.into_bytes()));
        }
        if body.contains("<m:FindItem") {
            let mut handed = self.handed.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            // A page is only handed out against the offset last advertised: a reader stuck at
            // its first offset would otherwise reach the bound and pass on a broken loop.
            let asked = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next()).and_then(|text| text.parse::<usize>().ok());
            assert_eq!(asked, Some(*handed), "the masters reader asks for the offset it was sent");
            let offset = *handed;
            let total = self.total;
            let end = (offset + 512).min(total);
            *handed = end;
            let master = |n: usize| {
                format!(
                    concat!(
                        r#"<t:CalendarItem><t:ItemId Id="master-{n}" /><t:CalendarItemType>RecurringMaster</t:CalendarItemType>"#,
                        r#"<t:Start>2026-11-02T09:00:00Z</t:Start><t:End>2026-11-02T10:00:00Z</t:End>"#,
                        r#"<t:Recurrence><t:DailyRecurrence><t:Interval>1</t:Interval></t:DailyRecurrence>"#,
                        r#"<t:NoEndRecurrence><t:StartDate>2026-11-02</t:StartDate></t:NoEndRecurrence></t:Recurrence></t:CalendarItem>"#
                    ),
                    n = n
                )
            };
            let items: String = (offset..end).map(master).collect();
            let last = end >= total;
            let reply = crate::standin::response(
                "FindItem",
                &format!(
                    r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IncludesLastItemInRange="{last}" IndexedPagingOffset="{end}"><t:Items>{items}</t:Items></m:RootFolder></m:FindItemResponseMessage>"#
                ),
            );
            return Ok(crate::http::HttpResponse::new(200, reply.into_bytes()));
        }
        self.standin.exchange(request).await
    }
}

/// A server that lists more series than this device can keep must leave a cut list behind, said
/// to be cut — not a whole list over the bound, which the apply side would throw away entire.
#[test]
fn more_series_than_the_bound_are_kept_cut_rather_than_refused_whole() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    // A few pages more than the bound, 512 to a page.
    let server = TooManyMasters { standin: crate::standin::StandIn::new(), handed: std::sync::Mutex::new(0), total: MAX_ITEMS + 512 };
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
    let result = crate::standin::block_on(sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let big = result.events.iter().find(|d| d.events.len() >= MAX_ITEMS).expect("the folder whose masters were cut");
    assert_eq!(big.events.len(), MAX_ITEMS, "the list stops at the bound");
    assert!(!big.complete, "a cut list says it is not whole");
    assert!(result.check().is_ok(), "the cut list is one the apply side can take: {:?}", result.check());
}

/// A mailbox whose last page fills the bound to the last place: nothing was left out, so the
/// list may call itself whole — the bound was met, not crossed.
#[test]
fn a_last_page_exactly_at_the_series_bound_stays_whole() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = TooManyMasters { standin: crate::standin::StandIn::new(), handed: std::sync::Mutex::new(0), total: MAX_ITEMS };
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
    let result = crate::standin::block_on(sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let full = result.events.iter().find(|d| d.events.len() >= MAX_ITEMS).expect("the folder that ran to the bound");
    assert_eq!(full.events.len(), MAX_ITEMS, "the list ends at the bound");
    assert!(full.complete, "the last page was read whole and nothing was skipped, so the list is whole");
    assert!(result.check().is_ok(), "a list at the bound is one the apply side can take: {:?}", result.check());
}

/// A sign-in the server turns down during the upload ends the whole directory run: the
/// outcomes made so far stand, the result says the sign-in was refused, and the reads that
/// would only meet the same refusal don't start.
struct TurnsSignInDown {
    standin: crate::standin::StandIn,
}

impl crate::http::HttpExchange for TurnsSignInDown {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        if String::from_utf8_lossy(request.body()).contains("<m:CreateItem") {
            return Ok(crate::http::HttpResponse::new(401, b"no".to_vec()));
        }
        self.standin.exchange(request).await
    }
}

#[test]
fn a_refused_sign_in_during_an_upload_ends_the_directory_run() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = TurnsSignInDown { standin: crate::standin::StandIn::new() };
    let op = |n: i64| EventOp {
        kind: EventChangeKind::Create,
        fields: EventFields { time: Some(EventTime { start: 1_795_010_400 + n, end: 1_795_014_000 + n, all_day: false }), ..Default::default() },
        ..Default::default()
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        changes: Some(mailcraft_model::remote::EventsUpload {
            account: 1,
            email: "ada@example.org".into(),
            ops: vec![op(0), op(100)],
            ..Default::default()
        }),
        calendars: true,
        from: 1,
        to: 2_000_000_000,
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.auth_refused, "an upload-only refusal still says the sign-in was refused");
    let uploaded = result.uploaded.expect("the outcomes made before the stop stands");
    assert_eq!(uploaded.outcomes.len(), 1, "the second change is not sent to a server that refused the first");
    assert_eq!(uploaded.outcomes[0].result, mailcraft_model::remote::EventResult::Failed);
    assert!(result.calendars.is_none(), "the read that would only meet the refusal didn't start");
}

/// A busy server past its retries ends the run too: the result carries its wait, so the next
/// attempt honours it instead of a fresh counter hammering on with the next upload.
struct AlwaysBusy;

impl crate::http::HttpExchange for AlwaysBusy {
    async fn exchange(&self, _request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let reply = crate::standin::response(
            "CreateItem",
            r#"<m:CreateItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorServerBusy</m:ResponseCode></m:CreateItemResponseMessage>"#,
        );
        Ok(crate::http::HttpResponse::new(200, reply.into_bytes()))
    }
}

#[test]
fn a_busy_server_past_its_retries_stops_the_next_upload_from_banging_on() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let op = EventOp {
        kind: EventChangeKind::Create,
        fields: EventFields { time: Some(EventTime { start: 1_795_010_400, end: 1_795_014_000, all_day: false }), ..Default::default() },
        ..Default::default()
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        changes: Some(mailcraft_model::remote::EventsUpload {
            account: 1,
            email: "ada@example.org".into(),
            ops: vec![op.clone(), op],
            ..Default::default()
        }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &AlwaysBusy, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.busy_for.is_some(), "the run says how long the server asked to wait");
    let uploaded = result.uploaded.expect("the outcome made before the stop stands");
    assert_eq!(uploaded.outcomes.len(), 1, "the second change waits for the backoff, it isn't sent into it");
    assert!(uploaded.outcomes[0].retry_after.is_some(), "the outcome carries the wait too");
}

/// The appointment is made, the organizer's follow-up meets a busy server: the create's `Done`
/// stands with the server's id, yet the run reports the wait and sends no further change into it.
#[derive(Default)]
struct MadeThenBusy {
    /// How many creates this stub has answered — a second one is a bug, not a retry.
    creates: std::sync::atomic::AtomicUsize,
}

impl crate::http::HttpExchange for MadeThenBusy {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        if body.contains("<m:CreateItem") {
            // The panic below can't see a second create: the success branch would answer it.
            let made = self.creates.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            assert_eq!(made, 0, "the appointment is not made a second time: {body}");
            let reply = crate::standin::response(
                "CreateItem",
                r#"<m:CreateItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:ItemId Id="made-event" ChangeKey="key-1"/></t:CalendarItem></m:Items></m:CreateItemResponseMessage>"#,
            );
            return Ok(crate::http::HttpResponse::new(200, reply.into_bytes()));
        }
        if body.contains("<m:UpdateItem") {
            let reply = crate::standin::response(
                "UpdateItem",
                r#"<m:UpdateItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorServerBusy</m:ResponseCode></m:UpdateItemResponseMessage>"#,
            );
            return Ok(crate::http::HttpResponse::new(200, reply.into_bytes()));
        }
        panic!("the next change must not be sent into the stop: {body}");
    }
}

#[test]
fn a_busy_server_at_the_sender_follow_up_keeps_the_create_and_stops_the_run() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let op = |n: i64| EventOp {
        kind: EventChangeKind::Create,
        fields: EventFields { time: Some(EventTime { start: 1_795_010_400 + n, end: 1_795_014_000 + n, all_day: false }), ..Default::default() },
        ..Default::default()
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        changes: Some(mailcraft_model::remote::EventsUpload {
            account: 1,
            email: "ada@example.org".into(),
            ops: vec![op(0), op(100)],
            ..Default::default()
        }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &MadeThenBusy::default(), &request, &cancel, &mut |_| true)).unwrap();
    let uploaded = result.uploaded.expect("the made appointment stays reported");
    assert_eq!(uploaded.outcomes[0].result, mailcraft_model::remote::EventResult::Done);
    assert_eq!(uploaded.outcomes[0].remote, "made-event", "the create's id survives the follow-up's stop");
    assert_eq!(uploaded.outcomes[0].change_key, "key-1", "the create's key stands when the follow-up confirmed nothing");
    assert_eq!(uploaded.outcomes.len(), 1, "the second change waits for the backoff, it isn't sent into it");
    assert!(result.busy_for.is_some(), "the run says how long the server asked to wait");
}

/// The organizer's follow-up is confirmed with a new version of the item: that version is the
/// one kept, so the next change doesn't start from a key the server already turned.
struct MadeThenUpdated;

impl crate::http::HttpExchange for MadeThenUpdated {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        if body.contains("<m:CreateItem") {
            let reply = crate::standin::response(
                "CreateItem",
                r#"<m:CreateItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:ItemId Id="made-event" ChangeKey="key-1"/></t:CalendarItem></m:Items></m:CreateItemResponseMessage>"#,
            );
            return Ok(crate::http::HttpResponse::new(200, reply.into_bytes()));
        }
        if body.contains("<m:UpdateItem") {
            let reply = crate::standin::response(
                "UpdateItem",
                r#"<m:UpdateItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:ItemId Id="made-event" ChangeKey="key-2"/></t:CalendarItem></m:Items></m:UpdateItemResponseMessage>"#,
            );
            return Ok(crate::http::HttpResponse::new(200, reply.into_bytes()));
        }
        panic!("only the create and its sender follow-up are sent: {body}");
    }
}

#[test]
fn a_confirmed_sender_follow_up_leaves_its_own_key_behind() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let op = EventOp {
        kind: EventChangeKind::Create,
        fields: EventFields { time: Some(EventTime { start: 1_795_010_400, end: 1_795_014_000, all_day: false }), ..Default::default() },
        ..Default::default()
    };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        changes: Some(mailcraft_model::remote::EventsUpload { account: 1, email: "ada@example.org".into(), ops: vec![op], ..Default::default() }),
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &MadeThenUpdated, &request, &cancel, &mut |_| true)).unwrap();
    let uploaded = result.uploaded.expect("the made appointment is reported");
    assert_eq!(uploaded.outcomes.len(), 1);
    assert_eq!(uploaded.outcomes[0].result, mailcraft_model::remote::EventResult::Done);
    assert_eq!(uploaded.outcomes[0].remote, "made-event");
    assert_eq!(uploaded.outcomes[0].change_key, "key-2", "the version the follow-up confirmed is the one kept");
    assert!(result.busy_for.is_none(), "nothing stopped the run");
}

/// Both the account's own mailbox and one opened to it hold more calendar folders than one
/// account may bring: the two reads share the account's one bound, so the answer stays within
/// what the apply side takes — and the list says it isn't whole.
struct WideDirectory {
    standin: crate::standin::StandIn,
}

impl crate::http::HttpExchange for WideDirectory {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body = String::from_utf8_lossy(request.body());
        if body.contains("<m:FindFolder") {
            // Sixty calendars a mailbox; the stand-in's own default folder is counted on top
            // of the own mailbox's sixty.
            let base = if body.contains("<t:Mailbox") { "shared-cal" } else { "own-cal" };
            let folders: String = (0..60)
                .map(|n| {
                    format!(
                        concat!(
                            r#"<t:Folder><t:FolderId Id="{base}-{n}" ChangeKey="AQAAAA=="/><t:ParentFolderId Id="root"/>"#,
                            r#"<t:DisplayName>Calendar {n}</t:DisplayName><t:FolderClass>IPF.Appointment</t:FolderClass>"#,
                            r#"<t:EffectiveRights><t:Read>true</t:Read><t:Modify>true</t:Modify></t:EffectiveRights></t:Folder>"#
                        ),
                        base = base,
                        n = n
                    )
                })
                .collect();
            let message = format!(
                r#"<m:FindFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder IndexedPagingOffset="60" TotalItemsInView="60" IncludesLastItemInRange="true"><t:Folders>{folders}</t:Folders></m:RootFolder></m:FindFolderResponseMessage>"#
            );
            return Ok(crate::http::HttpResponse::new(200, crate::standin::response("FindFolder", &message).into_bytes()));
        }
        self.standin.exchange(request).await
    }
}

#[test]
fn calendars_across_mailboxes_stay_within_the_accounts_one_bound() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = WideDirectory { standin: crate::standin::StandIn::new() };
    let request = mailcraft_model::sync::EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: true,
        from: 1,
        to: 2_000_000_000,
        shared: vec![mailcraft_model::sync::EwsSharedMailbox { address: "shared@example.org".into(), calendar: true, ..Default::default() }],
        ..Default::default()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.errors.is_empty(), "both mailboxes were read: {:?}", result.errors);
    assert!(result.events.len() > 60, "the account keeps what comes from both mailboxes: {}", result.events.len());
    assert!(result.events.len() <= mailcraft_model::remote::MAX_REMOTE_CALENDARS, "and stays within the account's one bound");
    assert!(result.check().is_ok(), "the combined answer is one the apply side can take: {:?}", result.check());
    let list = result.calendars.expect("the calendar list came back");
    assert_eq!(list.calendars.len(), result.events.len(), "the list names each folder whose events were read");
    assert!(!list.complete, "the folders the budget left out make the list not whole");
}
