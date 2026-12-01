// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the directory operations read: the shapes of `FindItem`, `FindFolder` and the three kinds
//! of item, held to what the model keeps.

use mailcraft_model::remote::{EventFields, RemoteEventKind};

use super::*;
use crate::reply::Reply;
use crate::soap::{MESSAGES, SOAP, TYPES};

fn answer(operation: &str, message: &str) -> Reply {
    let body = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"{SOAP}\" xmlns:m=\"{MESSAGES}\" xmlns:t=\"{TYPES}\"><s:Body><m:{operation}Response>\
         <m:ResponseMessages><m:{operation}ResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>{message}\
         </m:{operation}ResponseMessage></m:ResponseMessages></m:{operation}Response></s:Body></s:Envelope>"
    );
    Reply::parse(body.as_bytes()).unwrap()
}

fn find_items(items: &str) -> ItemsPage {
    let reply = answer(
        "FindItem",
        &format!("<m:RootFolder IncludesLastItemInRange=\"true\" TotalItemsInView=\"1\"><t:Items>{items}</t:Items></m:RootFolder>"),
    );
    FindItems::new(Kind::Calendar, "folder", 0, 100).answer(&reply).unwrap()
}

#[test]
fn a_calendar_item_is_read_as_an_event() {
    let page = find_items(
        "<t:CalendarItem><t:ItemId Id=\"event-1\" ChangeKey=\"key-1\"/><t:Subject>Budget review</t:Subject>\
         <t:Body BodyType=\"Text\">Numbers</t:Body><t:Start>2026-10-12T13:00:00Z</t:Start><t:End>2026-10-12T14:00:00Z</t:End>\
         <t:IsAllDayEvent>false</t:IsAllDayEvent><t:Location>Room 1</t:Location><t:LegacyFreeBusyStatus>Busy</t:LegacyFreeBusyStatus>\
         <t:IsResponseRequested>true</t:IsResponseRequested><t:AllowNewTimeProposal>true</t:AllowNewTimeProposal>\
         <t:CalendarItemType>Single</t:CalendarItemType><t:UID>uid-1</t:UID><t:Categories><t:String>Work</t:String></t:Categories>\
         <t:RequiredAttendees><t:Attendee><t:Mailbox><t:Name>Cy</t:Name><t:EmailAddress>cy@example.org</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType></t:Mailbox><t:ResponseType>Accept</t:ResponseType></t:Attendee></t:RequiredAttendees>\
         </t:CalendarItem>",
    );
    assert!(page.last);
    let Item::Event(event) = &page.items[0] else { panic!("not an event") };
    assert_eq!(event.id, "event-1");
    assert_eq!(event.title, "Budget review");
    assert_eq!(event.start, mailcraft_time::iso_to_timestamp("2026-10-12T13:00:00Z", 0).unwrap());
    assert_eq!(event.end, mailcraft_time::iso_to_timestamp("2026-10-12T14:00:00Z", 0).unwrap());
    assert_eq!(event.organizer, None);
    assert_eq!(event.attendees.len(), 1);
    assert_eq!(event.attendees[0].address.email, "cy@example.org");
    assert_eq!(event.categories, ["Work"]);
    assert_eq!(event.kind, RemoteEventKind::Single);
}

#[test]
fn a_contact_and_a_to_do_are_read() {
    let reply = answer(
        "FindItem",
        "<m:RootFolder><t:Items><t:Contact><t:ItemId Id=\"c-1\" ChangeKey=\"k\"/><t:DisplayName>Grace Hopper</t:DisplayName>\
         <t:GivenName>Grace</t:GivenName><t:Surname>Hopper</t:Surname><t:CompanyName>Navy</t:CompanyName>\
         <t:EmailAddresses><t:Entry Key=\"EmailAddress1\">grace@example.org</t:Entry></t:EmailAddresses>\
         <t:PhoneNumbers><t:Entry Key=\"MobilePhone\">+1 555 0100</t:Entry></t:PhoneNumbers>\
         <t:PhysicalAddresses><t:Entry Key=\"Business\"><t:Street>1 Navy Way</t:Street><t:City>Arlington</t:City></t:Entry></t:PhysicalAddresses>\
         </t:Contact></t:Items></m:RootFolder>",
    );
    let page = FindItems::new(Kind::Contacts, "folder", 0, 100).answer(&reply).unwrap();
    let Item::Contact(contact) = &page.items[0] else { panic!("not a contact") };
    assert_eq!(contact.display_name, "Grace Hopper");
    assert_eq!(contact.emails[0].value, "grace@example.org");
    assert_eq!(contact.phones[0].label, "mobile");
    assert_eq!(contact.addresses[0].city, "Arlington");

    let reply = answer(
        "FindItem",
        "<m:RootFolder><t:Items><t:Task><t:ItemId Id=\"t-1\" ChangeKey=\"k\"/><t:Subject>Send the report</t:Subject>\
         <t:StartDate>2026-10-01T00:00:00Z</t:StartDate><t:DueDate>2026-10-03T00:00:00Z</t:DueDate>\
         <t:Status>Completed</t:Status><t:CompleteDate>2026-10-02T12:00:00Z</t:CompleteDate><t:Importance>High</t:Importance>\
         </t:Task></t:Items></m:RootFolder>",
    );
    let page = FindItems::new(Kind::Tasks, "folder", 0, 100).answer(&reply).unwrap();
    let Item::Task(task) = &page.items[0] else { panic!("not a to-do") };
    assert_eq!(task.title, "Send the report");
    assert!(task.completed.is_some());
    assert_eq!(task.importance, mailcraft_model::Importance::High);
}

#[test]
fn a_folder_listing_keeps_its_class_and_rights() {
    let reply = answer(
        "FindFolder",
        "<m:RootFolder IncludesLastItemInRange=\"true\"><t:Folders><t:CalendarFolder><t:FolderId Id=\"cal-2\"/><t:DisplayName>Team</t:DisplayName>\
         <t:FolderClass>IPF.Appointment</t:FolderClass><t:EffectiveRights><t:Read>true</t:Read><t:Modify>false</t:Modify></t:EffectiveRights>\
         </t:CalendarFolder></t:Folders></m:RootFolder>",
    );
    let page = crate::folder::FindFolder::new(crate::folder::DistinguishedFolder::MessageRoot, true, 0, 100).answer(&reply).unwrap();
    assert!(page.last);
    assert_eq!(page.folders[0].display_name, "Team");
    assert_eq!(page.folders[0].class, "IPF.Appointment");
    assert_eq!(page.folders[0].rights, mailcraft_model::Rights::Read);
}

#[test]
fn an_empty_answer_has_no_items() {
    let page = find_items("");
    assert!(page.items.is_empty());
    assert!(page.last);
}

/// A whole-day event at midnight in its own zone is the evening before in UTC; the instant is
/// kept as it came and the day is read in that zone, not by UTC's date.
#[test]
fn an_all_day_event_keeps_the_instant_and_the_day_of_its_zone() {
    let page = find_items(
        "<t:CalendarItem><t:ItemId Id=\"event-2\" ChangeKey=\"key-2\"/><t:Subject>Holiday</t:Subject>\
         <t:Start>2026-11-22T23:00:00Z</t:Start><t:End>2026-11-23T23:00:00Z</t:End>\
         <t:IsAllDayEvent>true</t:IsAllDayEvent><t:CalendarItemType>Single</t:CalendarItemType><t:UID>uid-2</t:UID>\
         <t:StartTimeZone Id=\"W. Europe Standard Time\" Name=\"W. Europe Standard Time\"/></t:CalendarItem>",
    );
    let Some(Item::Event(event)) = page.items.first() else { panic!("an event") };
    assert!(event.all_day);
    assert_eq!(event.start_zone, "W. Europe Standard Time");
    assert_eq!((event.start, event.end), (1_795_388_400, 1_795_474_800), "the instants the server gave");
    let day = all_day_day("2026-11-22T23:00:00Z", "W. Europe Standard Time");
    assert_eq!(day.map(|day| (day.year, day.month, day.day)), Some((2026, 11, 23)), "midnight there, not UTC's date");
}

/// Only the people a server can name go in a meeting: an address in SMTP form, or a directory
/// name as `EX`. A blank field or a bare name is not sent (a server answers that the people
/// couldn't be resolved, as Grommunio does).
#[test]
fn only_the_people_a_server_can_name_are_written() {
    let people = vec![
        Attendee { address: Address::new("Ada", "ada@example.org"), optional: false, response: Response::None },
        Attendee { address: Address::new("No Address", ""), optional: false, response: Response::None },
        Attendee {
            address: Address::new("Directory", "/o=example/ou=Exchange Administrative Group/cn=Someone"),
            optional: true,
            response: Response::None,
        },
    ];
    let event = RemoteEvent { title: "Review".into(), start: 1_795_000_000, end: 1_795_001_800, attendees: people, ..Default::default() };
    let written = calendar_item(&event, "", None).write();
    assert!(written.contains("<t:EmailAddress>ada@example.org</t:EmailAddress>"), "the address: {written}");
    assert!(written.contains("<t:RoutingType>SMTP</t:RoutingType>"), "as SMTP: {written}");
    assert!(written.contains("<t:RoutingType>EX</t:RoutingType>"), "the directory name as EX: {written}");
    assert!(!written.contains("<t:EmailAddress></t:EmailAddress>"), "no blank invitee: {written}");
    assert!(!written.contains("No Address"), "nothing of one without an address: {written}");
}

/// The same for a change: only the people the server can name are set, and a list that has none
/// of them is cleared rather than written half.
#[test]
fn a_change_writes_only_the_people_a_server_can_name() {
    let fields = EventFields {
        attendees: Some(vec![
            Attendee { address: Address::new("Ada", "ada@example.org"), optional: false, response: Response::None },
            Attendee { address: Address::new("No Address", ""), optional: false, response: Response::None },
        ]),
        ..Default::default()
    };
    let written = update_event(&fields, "event-1", "key-1", false, "").write();
    assert!(written.contains("calendar:RequiredAttendees"), "the list is set: {written}");
    assert!(written.contains("ada@example.org"), "the address: {written}");
    assert!(!written.contains("No Address"), "nothing of one without an address: {written}");
    let none = EventFields { attendees: Some(vec![people_without_an_address()]), ..Default::default() };
    let written = update_event(&none, "event-1", "key-1", false, "").write();
    assert!(written.contains("calendar:RequiredAttendees") && written.contains("DeleteItemField"), "cleared, not half written: {written}");
}

fn people_without_an_address() -> Attendee {
    Attendee { address: Address::new("No Address", ""), optional: false, response: Response::None }
}

/// An appointment made here names this account as its sender (`PR_SENT_REPRESENTING_*`), so that
/// the server keeps an organizer: Grommunio keeps none for a plain appointment made over EWS,
/// and then its window says the participants can't be resolved.
#[test]
fn an_appointment_made_here_names_this_account_as_its_sender() {
    let event = RemoteEvent { title: "Review".into(), start: 1_795_000_000, end: 1_795_001_800, ..Default::default() };
    let written = calendar_item(&event, "", Some(&Address::new("", "ada@example.org"))).write();
    assert!(written.contains("PropertyTag=\"0x0042\""), "the name: {written}");
    assert!(written.contains("PropertyTag=\"0x0065\""), "the address: {written}");
    assert!(written.contains("PropertyTag=\"0x0064\""), "how it is named: {written}");
    assert!(written.contains("<t:Value>ada@example.org</t:Value>"), "the account: {written}");
    let plain = calendar_item(&event, "", None).write();
    assert!(!plain.contains("0x0042") && !plain.contains("0x0065"), "nothing of the sender when there is none: {plain}");
}

/// A plain appointment says it is not a meeting (`PidLidAppointmentStateFlags` = 0): a server
/// keeps no such value for one made over EWS, and an older Grommunio reads it with
/// `getItemProp`, fails with E-3127 when it is absent, and then leaves the item out of
/// `FindItem` (the event seems to vanish). A meeting leaves the value to the server.
#[test]
fn a_plain_appointment_says_it_is_not_a_meeting() {
    let plain = RemoteEvent { title: "Lunch".into(), start: 1_795_000_000, end: 1_795_001_800, ..Default::default() };
    let written = calendar_item(&plain, "", None).write();
    assert!(written.contains("PropertyId=\"33303\""), "the appointment state flags: {written}");
    assert!(written.contains("PropertySetId=\"00062002-0000-0000-C000-000000000046\""), "in the appointment's own set: {written}");
    // Before Start, where the item's own part of the schema puts extended properties.
    let flags = written.find("33303").unwrap_or(usize::MAX);
    let start = written.find("<t:Start>").unwrap_or(0);
    assert!(flags < start, "before the calendar's own fields: {written}");

    let meeting = RemoteEvent {
        title: "Review".into(),
        start: 1_795_000_000,
        end: 1_795_001_800,
        attendees: vec![Attendee { address: Address::new("Ada", "ada@example.org"), optional: false, response: Response::None }],
        ..Default::default()
    };
    let written = calendar_item(&meeting, "", None).write();
    assert!(!written.contains("33303"), "the server sets the flags of a meeting: {written}");
}

/// That the named tags come in `xml` in the order given, each opening before the next. The
/// schema is a sequence: a server that validates turns a different order away.
fn in_order(xml: &str, order: &[&str]) {
    let mut at = 0usize;
    for tag in order {
        let open = format!("<t:{tag}");
        let found = xml[at..].find(&open).unwrap_or_else(|| panic!("`{tag}` missing after byte {at} of:\n{xml}"));
        at += found + open.len();
    }
}

/// The whole of a calendar item, in the order the schema has: the item's inherited parts first —
/// where the sender's properties and the appointment flags belong too — then the calendar's.
#[test]
fn the_parts_of_a_full_calendar_item_follow_the_schema() {
    let event = RemoteEvent {
        title: "Review".into(),
        description: "Numbers".into(),
        private: true,
        start: 1_795_000_000,
        end: 1_795_001_800,
        location: "Room 1".into(),
        categories: vec!["Work".into()],
        reminder_minutes: Some(15),
        recurrence: Some(Recurrence { freq: Freq::Weekly, interval: 1, by_day: vec![mailcraft_time::Weekday::Mon], ..Default::default() }),
        attendees: vec![
            Attendee { address: Address::new("Ada", "ada@example.org"), optional: false, response: Response::None },
            Attendee { address: Address::new("Cy", "cy@example.org"), optional: true, response: Response::None },
        ],
        ..Default::default()
    };
    let written = calendar_item(&event, "W. Europe Standard Time", Some(&Address::new("", "ada@example.org"))).write();
    in_order(
        &written,
        &[
            "Subject",
            "Sensitivity",
            "Body",
            "Categories",
            "Importance",
            "ReminderIsSet",
            "ExtendedProperty",
            "Start",
            "End",
            "IsAllDayEvent",
            "LegacyFreeBusyStatus",
            "Location",
            "IsResponseRequested",
            "RequiredAttendees",
            "OptionalAttendees",
            "Recurrence",
            "StartTimeZone",
            "EndTimeZone",
            "AllowNewTimeProposal",
        ],
    );
    // The days of a weekly rule travel with it — and the pattern's start is a day, not a clock.
    assert!(written.contains("<t:DaysOfWeek>Monday</t:DaysOfWeek>"), "the week says which days: {written}");
    assert!(written.contains("<t:StartDate>2026-11-18</t:StartDate>"), "xs:date, none of the clock: {written}");
}

/// A contact in the order the schema has: body and categories (inherited), the names, the ways
/// to reach them, birthday and web page, then the rest of the labels.
#[test]
fn the_parts_of_a_full_contact_follow_the_schema() {
    let contact = RemoteContact {
        id: "c-1".into(),
        change_key: "k".into(),
        display_name: "Grace Hopper".into(),
        first: "Grace".into(),
        middle: "Brewster".into(),
        last: "Hopper".into(),
        nickname: "Amazing Grace".into(),
        company: "Navy".into(),
        title: "Rear Admiral".into(),
        department: "Computer Land".into(),
        notes: "Compiler pioneer".into(),
        emails: vec![Labeled { label: "work".into(), value: "grace@example.org".into() }],
        phones: vec![Labeled { label: "mobile".into(), value: "+1 555 0100".into() }],
        addresses: vec![PostalAddress { label: "work".into(), street: "1 Navy Way".into(), ..Default::default() }],
        websites: vec!["https://example.org/grace".into()],
        birthday: Some(mailcraft_time::Date { year: 1906, month: 12, day: 9 }),
        categories: Some(vec!["Pioneer".into()]),
        ..Default::default()
    };
    let written = contact_item(&contact).write();
    in_order(
        &written,
        &[
            "Body",
            "Categories",
            "DisplayName",
            "GivenName",
            "MiddleName",
            "Nickname",
            "CompanyName",
            "EmailAddresses",
            "PhysicalAddresses",
            "PhoneNumbers",
            "Birthday",
            "BusinessHomePage",
            "Department",
            "JobTitle",
            "Surname",
        ],
    );
}

/// A to-do in the order the schema has, and never a word about `IsComplete`: the server derives
/// it from `Status` and `CompleteDate`.
#[test]
fn the_parts_of_a_full_task_follow_the_schema() {
    let task = RemoteTask {
        id: "t-1".into(),
        change_key: "k".into(),
        title: "Send it".into(),
        notes: "Before noon".into(),
        start: Some(mailcraft_time::Date { year: 2026, month: 11, day: 20 }),
        due: Some(mailcraft_time::Date { year: 2026, month: 11, day: 24 }),
        completed: Some(1_795_000_000),
        importance: Importance::High,
        categories: vec!["Post".into()],
        reminder: Some(1_795_000_000),
        list: String::new(),
    };
    let written = task_item(&task).write();
    in_order(
        &written,
        &[
            "Subject",
            "Body",
            "Categories",
            "Importance",
            "ReminderDueBy",
            "ReminderIsSet",
            "CompleteDate",
            "DueDate",
            "PercentComplete",
            "StartDate",
            "Status",
        ],
    );
    assert!(!written.contains("IsComplete"), "the server derives it: {written}");
}

/// An answer to an invitation reaches the organizer only with a disposition to send — and the
/// tentative one is named as the schema names it.
#[test]
fn answers_are_sent_and_named_as_the_schema_has_them() {
    let accept = meeting_answer(Answer::Accept, "item-1", "Gladly.", true, None).write();
    assert!(accept.contains(r#"m:CreateItem MessageDisposition="SendAndSaveCopy""#), "sent: {accept}");
    assert!(accept.contains("<t:AcceptItem>"), "the yes: {accept}");
    let note = accept.find("<t:Body").unwrap_or(usize::MAX);
    let reference = accept.find("<t:ReferenceItemId").unwrap_or(0);
    assert!(note < reference, "what is said before the item answered: {accept}");

    let held = meeting_answer(Answer::Tentative, "item-1", "", true, None).write();
    assert!(held.contains("<t:TentativelyAcceptItem>"), "the schema's name, not `TentativeItem`: {held}");

    let saved = meeting_answer(Answer::Accept, "item-1", "Gladly.", false, None).write();
    assert!(saved.contains(r#"m:CreateItem MessageDisposition="SaveOnly""#), "kept here, not sent: {saved}");

    let proposed = meeting_answer(
        Answer::Decline,
        "item-1",
        "Busy.",
        true,
        Some(mailcraft_model::remote::EventTime { start: 1_795_010_400, end: 1_795_014_000, all_day: false }),
    )
    .write();
    assert!(proposed.contains("<t:DeclineItem>"), "the no: {proposed}");
    let reference = proposed.find("<t:ReferenceItemId").unwrap_or(usize::MAX);
    let start = proposed.find("<t:ProposedStart>2026-11-18T14:00:00Z</t:ProposedStart>").unwrap_or(0);
    let end = proposed.find("<t:ProposedEnd>2026-11-18T15:00:00Z</t:ProposedEnd>").unwrap_or(0);
    assert!(reference < start && start < end, "the proposal follows the item answered: {proposed}");

    // A yes proposes nothing, and nothing at all goes out when nothing is sent.
    let kept_proposal = meeting_answer(
        Answer::Accept,
        "item-1",
        "",
        true,
        Some(mailcraft_model::remote::EventTime { start: 1_795_010_400, end: 1_795_014_000, all_day: false }),
    )
    .write();
    assert!(!kept_proposal.contains("ProposedStart"), "a yes proposes nothing: {kept_proposal}");
    let unsent = meeting_answer(
        Answer::Tentative,
        "item-1",
        "",
        false,
        Some(mailcraft_model::remote::EventTime { start: 1_795_010_400, end: 1_795_014_000, all_day: false }),
    )
    .write();
    assert!(!unsent.contains("ProposedStart"), "nothing proposed that nobody would read: {unsent}");
}

/// The days of a weekly rule come back with it, and a server's yearly rule reads as yearly —
/// not as nothing at all, which is what an unknown pattern read as.
#[test]
fn weekly_days_and_yearly_patterns_are_read() {
    let page = answer(
        "FindItem",
        "<m:RootFolder IncludesLastItemInRange=\"true\"><t:Items><t:CalendarItem><t:ItemId Id=\"r-1\" ChangeKey=\"k\"/>\
         <t:CalendarItemType>RecurringMaster</t:CalendarItemType><t:Start>2026-11-23T09:00:00Z</t:Start><t:End>2026-11-23T10:00:00Z</t:End>\
         <t:Recurrence><t:WeeklyRecurrence><t:Interval>2</t:Interval><t:DaysOfWeek>Tuesday Thursday</t:DaysOfWeek></t:WeeklyRecurrence>\
         <t:NoEndRecurrence><t:StartDate>2026-11-23</t:StartDate></t:NoEndRecurrence></t:Recurrence>\
         </t:CalendarItem></t:Items></m:RootFolder>",
    );
    let page = FindItems::new(Kind::Calendar, "folder", 0, 10).answer(&page).unwrap();
    let Item::Event(event) = &page.items[0] else { panic!("an event") };
    let rule = event.recurrence.clone().unwrap_or_else(|| panic!("the weekly rule comes back"));
    assert_eq!((rule.freq, rule.interval), (Freq::Weekly, 2));
    assert_eq!(rule.by_day, vec![mailcraft_time::Weekday::Tue, mailcraft_time::Weekday::Thu], "the days it names");

    let page = answer(
        "FindItem",
        "<m:RootFolder IncludesLastItemInRange=\"true\"><t:Items><t:CalendarItem><t:ItemId Id=\"r-2\" ChangeKey=\"k\"/>\
         <t:CalendarItemType>RecurringMaster</t:CalendarItemType><t:Start>2026-12-06T09:00:00Z</t:Start><t:End>2026-12-06T10:00:00Z</t:End>\
         <t:Recurrence><t:AbsoluteYearlyRecurrence><t:Interval>1</t:Interval><t:DayOfMonth>6</t:DayOfMonth><t:Month>December</t:Month></t:AbsoluteYearlyRecurrence>\
         <t:NumberedRecurrence><t:StartDate>2026-12-06</t:StartDate><t:NumberOfOccurrences>10</t:NumberOfOccurrences></t:NumberedRecurrence></t:Recurrence>\
         </t:CalendarItem></t:Items></m:RootFolder>",
    );
    let Item::Event(event) = &FindItems::new(Kind::Calendar, "folder", 0, 10).answer(&page).unwrap().items[0] else { panic!("an event") };
    let rule = event.recurrence.clone().unwrap_or_else(|| panic!("the yearly rule reads as yearly, not as nothing"));
    assert_eq!((rule.freq, rule.count), (Freq::Yearly, Some(10)));
}

/// A page hands on the server's own next offset: it counts everything it sent, while this side
/// counts only what it could read.
#[test]
fn a_page_hands_on_the_servers_next_offset() {
    let page = answer(
        "FindItem",
        "<m:RootFolder IncludesLastItemInRange=\"false\" IndexedPagingOffset=\"7\" TotalItemsInView=\"9\"><t:Items/></m:RootFolder>",
    );
    let page = FindItems::new(Kind::Calendar, "folder", 0, 2).answer(&page).unwrap();
    assert_eq!(page.next, Some(7));
    assert!(!page.last);
    let bare = answer("FindItem", "<m:RootFolder><t:Items/></m:RootFolder>");
    let bare = FindItems::new(Kind::Calendar, "folder", 0, 2).answer(&bare).unwrap();
    assert_eq!(bare.next, None, "a server that says nothing leaves the count to us");
}

/// The plain text body came with Exchange 2013's schema; a read that names it against an older
/// server fails whole, so it is only asked for when the version has it. `item:Body` is in the
/// schema from Exchange 2007 on and is named either way ([MS-OXWSCORE] Appendix C).
#[test]
fn the_plain_text_body_comes_only_with_a_schema_that_has_it() {
    let with = FindItems::new(Kind::Tasks, "folder", 0, 100).body(true).element().write();
    assert!(with.contains("FieldURI=\"item:Body\"") && with.contains("FieldURI=\"item:TextBody\""), "{with}");
    let without = FindItems::new(Kind::Tasks, "folder", 0, 100).body(false).element().write();
    assert!(without.contains("FieldURI=\"item:Body\""), "the body is in the 2007 schema and stays asked for: {without}");
    assert!(!without.contains("item:TextBody"), "no plain text body for a 2010 schema: {without}");
    assert!(without.contains("item:ReminderIsSet") && without.contains("task:CompleteDate"), "the rest is still asked for: {without}");
    let calendar = FindItems::new(Kind::Calendar, "folder", 0, 100).body(false).element().write();
    assert!(calendar.contains("FieldURI=\"item:Body\"") && !calendar.contains("item:TextBody"), "{calendar}");
    assert!(calendar.contains("calendar:Recurrence"), "{calendar}");
}

/// The schema's `AbsoluteYearlyRecurrence` has only the day and the month — an `Interval` in it
/// is a fault, and a yearly rule is annual by definition here.
#[test]
fn an_annual_yearly_rule_needs_no_interval() {
    let event = RemoteEvent {
        start: 1_795_010_400,
        end: 1_795_014_000,
        recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Yearly, interval: 1, ..Default::default() }),
        ..Default::default()
    };
    let xml = calendar_item(&event, "", None).write();
    let pattern = &xml[xml.find("<t:AbsoluteYearlyRecurrence>").unwrap()..xml.find("</t:AbsoluteYearlyRecurrence>").unwrap()];
    assert!(!pattern.contains("Interval"), "the yearly pattern carries no interval in the schema: {pattern}");
    assert!(pattern.contains("<t:DayOfMonth>") && pattern.contains("<t:Month>"), "{pattern}");
}

/// The schema's address entry: the country stands before the postal code.
#[test]
fn an_address_entry_keeps_the_schema_order() {
    let contact = RemoteContact {
        display_name: "Grace Hopper".into(),
        addresses: vec![mailcraft_model::PostalAddress {
            label: "work".into(),
            street: "1 Navy Way".into(),
            city: "Arlington".into(),
            region: "VA".into(),
            postal_code: "22201".into(),
            country: "USA".into(),
        }],
        ..Default::default()
    };
    let xml = contact_item(&contact).write();
    in_order(&xml, &["PhysicalAddresses", "Entry", "Street", "City", "State", "CountryOrRegion", "PostalCode"]);
    assert!(xml.contains("<t:CountryOrRegion>USA</t:CountryOrRegion>"), "{xml}");
}

/// An event that starts in one zone and ends in another keeps both: writing the start's zone
/// into both elements quietly moves the end.
#[test]
fn an_event_that_ends_in_another_zone_keeps_both() {
    let event = RemoteEvent {
        start: 1_795_010_400,
        end: 1_795_014_000,
        start_zone: "Hawaiian Standard Time".into(),
        end_zone: "Eastern Standard Time".into(),
        ..Default::default()
    };
    let xml = calendar_item(&event, "Pacific Standard Time", None).write();
    assert!(xml.contains(r#"<t:StartTimeZone Id="Hawaiian Standard Time""#), "{xml}");
    assert!(xml.contains(r#"<t:EndTimeZone Id="Eastern Standard Time""#), "{xml}");
    // Without zones of its own the event is read by the mailbox's clock, both ends.
    let plain = RemoteEvent { start: 1_795_010_400, end: 1_795_014_000, ..Default::default() };
    let xml = calendar_item(&plain, "Pacific Standard Time", None).write();
    assert!(xml.contains(r#"<t:StartTimeZone Id="Pacific Standard Time""#), "{xml}");
    assert!(xml.contains(r#"<t:EndTimeZone Id="Pacific Standard Time""#), "{xml}");
    let fields = EventFields {
        time: Some(mailcraft_model::remote::EventTime { start: 1_795_010_400, end: 1_795_014_000, all_day: false }),
        zones: Some(mailcraft_model::remote::EventZones { start: "Hawaiian Standard Time".into(), end: "Eastern Standard Time".into() }),
        ..Default::default()
    };
    let xml = update_event(&fields, "event-3", "", false, "Pacific Standard Time").write();
    assert!(xml.contains(r#"<t:StartTimeZone Id="Hawaiian Standard Time""#), "{xml}");
    assert!(xml.contains(r#"<t:EndTimeZone Id="Eastern Standard Time""#), "{xml}");
}

/// A folder the server says nothing about gets the benefit of the doubt; one that names rights
/// and none of them a write is not editable — even when adding, not changing, would be allowed.
#[test]
fn rights_come_only_from_rights_that_write() {
    let rights_of = |inside: &str| {
        let reply = answer(
            "FindFolder",
            &format!(
                "<m:RootFolder IncludesLastItemInRange=\"true\"><t:Folders><t:ContactsFolder><t:FolderId Id=\"c\"/><t:DisplayName>B</t:DisplayName>\
                 <t:FolderClass>IPF.Contact</t:FolderClass>{inside}</t:ContactsFolder></t:Folders></m:RootFolder>"
            ),
        );
        crate::folder::FindFolder::new(crate::folder::DistinguishedFolder::MessageRoot, false, 0, 100).answer(&reply).unwrap().folders[0].rights
    };
    // A write of any kind — changing, adding, deleting — is what `Edit` holds the engine to.
    assert_eq!(
        rights_of("<t:EffectiveRights><t:Read>true</t:Read><t:CreateContents>true</t:CreateContents></t:EffectiveRights>"),
        mailcraft_model::Rights::Edit
    );
    // Rights said, none of them a write: nothing may change here.
    assert_eq!(rights_of("<t:EffectiveRights><t:Read>true</t:Read><t:Modify>false</t:Modify></t:EffectiveRights>"), mailcraft_model::Rights::Read);
    // Nothing said at all: the folder came from the account's own mailbox; get the benefit.
    assert_eq!(rights_of(""), mailcraft_model::Rights::Edit);
}

/// A rule repeats by the event's own clock: 00:30 on the 30th in `W. Europe Standard Time` is
/// the 29th evening in UTC, and the server is to keep the series on the day the owner sees.
#[test]
fn a_rule_repeats_on_the_day_the_start_is_told_by() {
    let start = mailcraft_time::iso_to_timestamp("2026-11-29T23:30:00Z", 0).unwrap();
    let event_of = |zone: &str, freq: Freq| RemoteEvent {
        start,
        end: start + 1800,
        start_zone: zone.into(),
        recurrence: Some(Recurrence { freq, interval: 1, ..Default::default() }),
        ..Default::default()
    };
    let xml = calendar_item(&event_of("W. Europe Standard Time", Freq::Monthly), "UTC", None).write();
    assert!(xml.contains("<t:DayOfMonth>30</t:DayOfMonth>"), "{xml}");
    assert!(xml.contains("<t:StartDate>2026-11-30</t:StartDate>"), "{xml}");
    // Without a zone of its own the mailbox's clock decides; for a UTC mailbox that is the UTC
    // day, same as ever.
    let xml = calendar_item(&event_of("", Freq::Monthly), "UTC", None).write();
    assert!(xml.contains("<t:DayOfMonth>29</t:DayOfMonth>"), "{xml}");
    assert!(xml.contains("<t:StartDate>2026-11-29</t:StartDate>"), "{xml}");
    // And when no clock is named at all — neither the event's nor the mailbox's — the
    // start instant's UTC day decides, same reading as the UTC fallback.
    let xml = calendar_item(&event_of("", Freq::Monthly), "", None).write();
    assert!(xml.contains("<t:DayOfMonth>29</t:DayOfMonth>"), "{xml}");
    assert!(xml.contains("<t:StartDate>2026-11-29</t:StartDate>"), "{xml}");
    // The default weekday of a weekly rule comes from the same clock: the 29th is Sunday in
    // UTC, the 30th Monday in the zone.
    let xml = calendar_item(&event_of("W. Europe Standard Time", Freq::Weekly), "UTC", None).write();
    assert!(xml.contains("<t:DaysOfWeek>Monday</t:DaysOfWeek>"), "{xml}");
    let xml = calendar_item(&event_of("", Freq::Weekly), "UTC", None).write();
    assert!(xml.contains("<t:DaysOfWeek>Sunday</t:DaysOfWeek>"), "{xml}");
    // A change sends the rule by the zone its fields give, not by UTC.
    let fields = EventFields {
        time: Some(mailcraft_model::remote::EventTime { start, end: start + 1800, all_day: false }),
        zones: Some(mailcraft_model::remote::EventZones { start: "W. Europe Standard Time".into(), end: "W. Europe Standard Time".into() }),
        repeat: Some(mailcraft_model::remote::EventRepeat {
            rule: Some(Recurrence { freq: Freq::Monthly, interval: 1, ..Default::default() }),
            first: mailcraft_time::Date::new(2026, 11, 30).unwrap(),
        }),
        ..Default::default()
    };
    let xml = update_event(&fields, "event-9", "", false, "UTC").write();
    assert!(xml.contains("<t:DayOfMonth>30</t:DayOfMonth>"), "{xml}");
    assert!(xml.contains("<t:StartDate>2026-11-30</t:StartDate>"), "{xml}");
}
