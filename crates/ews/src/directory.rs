// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Calendars, address books and to-do lists over Exchange Web Services ([MS-OXWSCORE],
//! [MS-OXWSCAL], [MS-OXWSCONT], [MS-OXWSTASK]): `FindFolder`, `FindItem`, `CreateItem`,
//! `UpdateItem` and `DeleteItem`.
//!
//! The shapes are the service's own: a calendar item is a `t:CalendarItem`, a contact a
//! `t:Contact`, a to-do a `t:Task`. What is read goes into the model's own remote shapes
//! ([`RemoteEvent`], [`RemoteContact`], [`RemoteTask`]) so that the engine merges it exactly as a
//! Microsoft account's calendar, contacts and to-dos are merged.
//!
//! **What the server says is hostile.** Every text is cut as it is read, every list is capped,
//! every id is held to what an id may be, and a folder or item that can't be read is passed over
//! rather than taken for something else. Nothing here runs, fetches or follows anything.
//!
//! A folder is read in the mailbox the request names (another person's calendar shared with the
//! owner, or a shared mailbox's address book): `t:DistinguishedFolderId` carries a `t:Mailbox`
//! and every item is then read in that mailbox with the owner's own sign-in.

use mailcraft_model::contact_sync::ContactField;
use mailcraft_model::remote::{RemoteContact, RemoteEvent, RemoteEventKind};
use mailcraft_model::remote_tasks::{RemoteTask, RemoteTaskList};
use mailcraft_model::{Address, Attendee, Freq, Importance, Labeled, PostalAddress, Recurrence, Response, ResponseOptions, ShowAs};
use mailcraft_time::{Date, DateTime, Timestamp, Weekday};

use crate::error::Error;
use crate::folder::FolderInfo;
use crate::reply::Reply;
use crate::soap::{Element, MESSAGES, TYPES};
use crate::xml::Node;

/// The most items one page asks for.
pub const MAX_PAGE: u32 = 512;
/// The longest text kept in a field that is one line, in characters.
const MAX_LINE: usize = 500;
/// The longest description or note kept.
const MAX_TEXT: usize = 8_000;
const MAX_PEOPLE: usize = 500;
const MAX_ENTRIES: usize = 50;
const MAX_CATEGORIES: usize = 50;
const MAX_CATEGORY: usize = 255;

/// Which kind of item a folder holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Calendar items (appointments and meetings).
    Calendar,
    /// Contacts.
    Contacts,
    /// To-dos.
    Tasks,
}

impl Kind {
    /// The folder class the service gives a folder of this kind.
    pub fn class(self) -> &'static str {
        match self {
            Self::Calendar => "IPF.Appointment",
            Self::Contacts => "IPF.Contact",
            Self::Tasks => "IPF.Task",
        }
    }

    /// The distinguished name of the account's default folder of this kind.
    pub fn distinguished(self) -> crate::folder::DistinguishedFolder {
        match self {
            Self::Calendar => crate::folder::DistinguishedFolder::Calendar,
            Self::Contacts => crate::folder::DistinguishedFolder::Contacts,
            Self::Tasks => crate::folder::DistinguishedFolder::Tasks,
        }
    }
}

/// One item a `FindItem` brought.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// A calendar item.
    Event(Box<RemoteEvent>),
    /// A contact.
    Contact(Box<RemoteContact>),
    /// A to-do.
    Task(Box<RemoteTask>),
}

/// A page of a folder's items.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ItemsPage {
    /// The items of the page.
    pub items: Vec<Item>,
    /// This page reaches the end (`IncludesLastItemInRange`).
    pub last: bool,
    /// An item of this page couldn't be read and was left out: the page says the end is reached,
    /// yet something is missing — a reader must not take what it lacks for a deletion.
    pub dropped: bool,
    /// Where the server says the next page starts (`IndexedPagingOffset`): its own count, which
    /// knows of everything it sent, not just of what could be read here.
    pub next: Option<u32>,
}

impl std::fmt::Debug for ItemsPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ItemsPage").field("items", &self.items.len()).field("last", &self.last).field("dropped", &self.dropped).finish()
    }
}

/// The request `FindItem` for a folder, with all of an item's properties.
#[derive(Clone, PartialEq, Eq)]
pub struct FindItems {
    kind: Kind,
    folder: String,
    /// A calendar stretch (from, up to), as instants: read as a `CalendarView`.
    view: Option<(Timestamp, Timestamp)>,
    offset: u32,
    max: u32,
    /// Ask for no properties beyond the shape's own: a server that answers a calendar view of
    /// another mailbox's folder with nothing when it is asked for added properties (Grommunio
    /// does) still gives the items.
    plain: bool,
    /// Leave the plain text body out: a server answering in a schema older than Exchange 2013
    /// refuses a request naming `item:TextBody` (see [`crate::Version::has_text_body`]). `item:Body`
    /// is in the schema from Exchange 2007 on and is always asked for.
    no_body: bool,
}

impl std::fmt::Debug for FindItems {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FindItems").field("kind", &self.kind).field("view", &self.view.is_some()).field("offset", &self.offset).finish()
    }
}

impl FindItems {
    /// Reads `max` items of `folder` (its server id) from `offset`.
    pub fn new(kind: Kind, folder: &str, offset: u32, max: u32) -> Self {
        Self { kind, folder: folder.to_owned(), view: None, offset, max: max.clamp(1, MAX_PAGE), plain: false, no_body: false }
    }

    /// Whether to ask for the plain text body (`item:TextBody`): only when the server answers in
    /// a schema that has it ([`crate::Version::has_text_body`]) — a server below Exchange 2013
    /// refuses the whole read that names it. `item:Body` is named whatever the version: the
    /// schema has had it since Exchange 2007. A plain body comes through on every version; where
    /// the item only kept an HTML one its text stays empty.
    #[must_use]
    pub fn body(mut self, wants: bool) -> Self {
        self.no_body = !wants;
        self
    }

    /// Asks for nothing beyond `BaseShape` (for a folder of another mailbox, where a server may
    /// answer an added property with an empty page).
    #[must_use]
    pub fn plain(mut self) -> Self {
        self.plain = true;
        self
    }

    /// Reads the calendar stretch `from` to `to` instead of a page: a `CalendarView` expands a
    /// recurring series into the occurrences that fall in it.
    #[must_use]
    pub fn view(mut self, from: Timestamp, to: Timestamp) -> Self {
        self.view = Some((from, to.max(from.saturating_add(1))));
        self.offset = 0;
        self
    }

    /// The operation as the schema has it.
    pub fn element(&self) -> Element {
        let mut shape = Element::new("m:ItemShape").child(Element::new("t:BaseShape").text("AllProperties"));
        // `AllProperties` does not bring everything the mailbox keeps (Grommunio's answer leaves
        // out the body, the people invited and a contact's places): ask for them by name.
        let chosen: &[&str] = match self.kind {
            Kind::Calendar => &[
                "item:Body",
                "item:TextBody",
                "item:Categories",
                "item:ReminderIsSet",
                "item:ReminderMinutesBeforeStart",
                "item:Sensitivity",
                "item:HasAttachments",
                "item:LastModifiedTime",
                "calendar:RequiredAttendees",
                "calendar:OptionalAttendees",
                "calendar:StartTimeZone",
                "calendar:EndTimeZone",
                "calendar:OriginalStart",
                "calendar:Recurrence",
                "calendar:IsResponseRequested",
                "calendar:AllowNewTimeProposal",
                "calendar:MyResponseType",
                "calendar:IsCancelled",
            ],
            Kind::Contacts => &[
                "item:Body",
                "item:TextBody",
                "item:Categories",
                "item:LastModifiedTime",
                "contacts:PhysicalAddresses",
                "contacts:BusinessHomePage",
                "contacts:Birthday",
                "contacts:Department",
                "contacts:Nickname",
            ],
            Kind::Tasks => &[
                "item:Body",
                "item:TextBody",
                "item:Categories",
                "item:ReminderIsSet",
                "item:ReminderDueBy",
                "item:LastModifiedTime",
                "task:IsComplete",
                "task:CompleteDate",
            ],
        };
        let fields = chosen.iter().copied().filter(|uri| !(self.no_body && matches!(*uri, "item:TextBody")));
        if !chosen.is_empty() && !self.plain {
            shape = shape
                .child(fields.fold(Element::new("t:AdditionalProperties"), |list, uri| list.child(Element::new("t:FieldURI").attr("FieldURI", uri))));
        }
        let page = match self.view {
            Some((from, to)) => Element::new("m:CalendarView")
                .attr("StartDate", &mailcraft_time::format_iso_utc(from))
                .attr("EndDate", &mailcraft_time::format_iso_utc(to))
                .attr("MaxEntriesReturned", &self.max.to_string()),
            None => Element::new("m:IndexedPageItemView")
                .attr("MaxEntriesReturned", &self.max.to_string())
                .attr("Offset", &self.offset.to_string())
                .attr("BasePoint", "Beginning"),
        };
        let folder = Element::new("t:FolderId").attr("Id", &self.folder);
        Element::new("m:FindItem").attr("Traversal", "Shallow").child(shape).child(page).child(Element::new("m:ParentFolderIds").child(folder))
    }

    /// The server's answer.
    pub fn answer(&self, reply: &Reply) -> Result<ItemsPage, Error> {
        let messages = reply.messages("FindItem")?;
        let [message] = messages.as_slice() else { return Err(Error::Unexpected) };
        let node = message.ok()?;
        let root = node.child_in(MESSAGES, "RootFolder").ok_or(Error::Unexpected)?;
        let mut page = ItemsPage::default();
        if let Some(items) = root.child_in(TYPES, "Items") {
            for item in &items.children {
                if *item.namespace != *TYPES {
                    continue;
                }
                let read = match self.kind {
                    Kind::Calendar => read_calendar(item).map(|event| Item::Event(Box::new(event))),
                    Kind::Contacts => read_contact(item).map(|contact| Item::Contact(Box::new(contact))),
                    Kind::Tasks => read_task(item).map(|task| Item::Task(Box::new(task))),
                };
                match read {
                    Some(read) => page.items.push(read),
                    // an item of the right kind that couldn't be read: the page is not whole
                    None => page.dropped = true,
                }
            }
        }
        page.last = root.attribute("IncludesLastItemInRange").is_none_or(|last| !last.trim().eq_ignore_ascii_case("false"));
        page.next = root.attribute("IndexedPagingOffset").and_then(|next| next.trim().parse::<u32>().ok());
        Ok(page)
    }
}

/// One page of a `FindFolder`, with the folders of this kind only.
pub fn folders_of_kind(page: &crate::folder::FoldersPage, kind: Kind) -> Vec<FolderInfo> {
    page.folders.iter().filter(|folder| folder.class.eq_ignore_ascii_case(kind.class())).cloned().collect()
}

/// `text` on one line, `most` characters at the most.
fn line(text: &str, most: usize) -> String {
    let mut out = String::new();
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if out.chars().count() >= most {
            break;
        }
    }
    out.chars().take(most).collect()
}

/// `text` with its control characters other than line breaks taken out and cut to `most`
/// characters: a description or a note keeps its lines.
fn text(text: &str, most: usize) -> String {
    text.chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).take(most).collect()
}

/// The text of a child element, trimmed.
fn child_text<'n>(node: &'n Node, name: &str) -> &'n str {
    node.child_in(TYPES, name).map_or("", |child| child.text.trim())
}

/// Whether a child element says true.
fn child_true(node: &Node, name: &str) -> bool {
    node.child_in(TYPES, name).is_some_and(|child| child.text.trim().eq_ignore_ascii_case("true"))
}

/// The first number a child element says.
fn child_number<T: std::str::FromStr>(node: &Node, name: &str) -> Option<T> {
    node.child_in(TYPES, name).and_then(|child| child.text.trim().parse().ok())
}

/// An instant a child element says.
fn child_time(node: &Node, name: &str) -> Option<Timestamp> {
    node.child_in(TYPES, name).and_then(|child| mailcraft_time::iso_to_timestamp(child.text.trim(), 0))
}

/// The day a date-time says, without its time or zone.
fn day_of(text: &str) -> Option<Date> {
    let text = text.trim();
    let mut parts = text.get(..10)?.split('-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    Date::new(year, month, day)
}

/// The day of an all-day event whose `Start` is an instant: the day it is in its own zone when
/// its midnight is that instant there (`2026-11-22T23:00Z` for the 23rd in Europe), else the
/// nearest midnight; without a zone, the day the mailbox's own clock makes of it.
fn all_day_day(text: &str, zone: &str) -> Option<Date> {
    let instant = mailcraft_time::iso_to_timestamp(text, 0)?;
    if let Some(zone) = mailcraft_time::Zone::named(zone) {
        let wall = zone.wall(instant);
        if wall.seconds_of_day() == 0 {
            return Some(wall.date);
        }
        return Some(if wall.hour >= 12 { wall.date.add_days(1) } else { wall.date });
    }
    Some(DateTime::from_timestamp(instant, 0).date)
}

/// A child's day.
fn child_day(node: &Node, name: &str) -> Option<Date> {
    node.child_in(TYPES, name).and_then(|child| day_of(&child.text))
}

/// The name a `Mailbox` element gives, and its address when it is an SMTP one.
fn mailbox_of(node: &Node) -> Option<Address> {
    let name = line(child_text(node, "Name"), 256);
    let routing = node.child_in(TYPES, "RoutingType").map_or("SMTP", |n| n.text.trim());
    let email = if routing.eq_ignore_ascii_case("SMTP") { line(child_text(node, "EmailAddress"), 320) } else { String::new() };
    (!name.is_empty() || !email.is_empty()).then_some(Address { name, email })
}

/// A `t:Mailbox` or `t:SingleRecipient` element's `Mailbox`.
fn recipient(node: &Node) -> Option<Address> {
    if node.is(TYPES, "Mailbox") { mailbox_of(node) } else { node.child_in(TYPES, "Mailbox").and_then(mailbox_of) }
}

/// The one person of `Organizer`.
fn organizer(node: &Node) -> Option<Address> {
    node.child_in(TYPES, "Organizer").and_then(recipient)
}

/// The people in a recipient list (`RequiredAttendees`), with whether each is optional and what
/// they answered.
fn attendees(node: &Node, name: &str, optional: bool) -> Vec<Attendee> {
    let Some(list) = node.child_in(TYPES, name) else { return Vec::new() };
    list.children
        .iter()
        .take(MAX_PEOPLE)
        .filter_map(|holder| {
            let address = recipient(holder)?;
            let response = match holder.child_in(TYPES, "ResponseType").map_or("", |n| n.text.trim()) {
                "Accept" | "Accepted" => Response::Accepted,
                "Tentative" => Response::Tentative,
                "Decline" | "Declined" => Response::Declined,
                _ => Response::None,
            };
            Some(Attendee { address, optional, response })
        })
        .collect()
}

/// The categories a `Categories` element names.
fn categories(node: &Node) -> Vec<String> {
    let Some(list) = node.child_in(TYPES, "Categories") else { return Vec::new() };
    list.children.iter().take(MAX_CATEGORIES).map(|child| line(&child.text, MAX_CATEGORY)).filter(|name| !name.is_empty()).collect()
}

/// The body of an item as plain text.
fn body_text(node: &Node) -> String {
    if let Some(text_body) = node.child_in(TYPES, "TextBody")
        && !text_body.text.trim().is_empty()
    {
        return text(&text_body.text, MAX_TEXT);
    }
    let Some(body) = node.child_in(TYPES, "Body") else { return String::new() };
    let is_html = body.attribute("BodyType").is_some_and(|kind| kind.eq_ignore_ascii_case("HTML"));
    if is_html {
        // (The text of an HTML body is not read here: the engine's calendar keeps plain text, and
        // a message's HTML is nobody's to run. What plain text the server kept is above.)
        String::new()
    } else {
        text(&body.text, MAX_TEXT)
    }
}

/// The importance an item says.
fn importance(node: &Node) -> Importance {
    match child_text(node, "Importance") {
        "Low" => Importance::Low,
        "High" => Importance::High,
        _ => Importance::Normal,
    }
}

/// The id and change key of an item.
fn item_id(node: &Node) -> Option<(String, String)> {
    let id = node.child_in(TYPES, "ItemId")?;
    let value = id.attribute("Id").filter(|id| crate::folder::valid_id(id))?.to_owned();
    let key = id.attribute("ChangeKey").filter(|key| crate::folder::valid_id(key)).unwrap_or_default().to_owned();
    Some((value, key))
}

/// A calendar item as a server has it.
fn read_calendar(node: &Node) -> Option<RemoteEvent> {
    if !node.is(TYPES, "CalendarItem") {
        return None;
    }
    let (id, change_key) = item_id(node)?;
    let all_day = child_true(node, "IsAllDayEvent");
    let start_text = node.child_in(TYPES, "Start").map(|n| n.text.trim()).unwrap_or("");
    let end_text = node.child_in(TYPES, "End").map(|n| n.text.trim()).unwrap_or("");
    let start_zone = node
        .child_in(TYPES, "StartTimeZone")
        .and_then(|zone| zone.attribute("Id"))
        .or_else(|| node.child_in(TYPES, "StartTimeZoneId").map(|n| n.text.trim()))
        .unwrap_or("")
        .to_owned();
    let end_zone = node
        .child_in(TYPES, "EndTimeZone")
        .and_then(|zone| zone.attribute("Id"))
        .or_else(|| node.child_in(TYPES, "EndTimeZoneId").map(|n| n.text.trim()))
        .unwrap_or("")
        .to_owned();
    let (start, end) = if all_day {
        // The instants as the server gives them: an all-day event at midnight in its own zone is
        // often the evening before in UTC (`2026-11-22T23:00Z` for the 23rd), and which day it is
        // is read in its own zone (or here) by the mailbox (`whole_day`), never by UTC's date.
        let start = mailcraft_time::iso_to_timestamp(start_text, 0)?;
        let end = mailcraft_time::iso_to_timestamp(end_text, 0).unwrap_or(start);
        (start, end.max(start))
    } else {
        let start = mailcraft_time::iso_to_timestamp(start_text, 0)?;
        let end = mailcraft_time::iso_to_timestamp(end_text, 0).unwrap_or(start);
        (start, end.max(start))
    };
    let kind = match child_text(node, "CalendarItemType") {
        "Occurrence" => RemoteEventKind::Occurrence,
        "Exception" => RemoteEventKind::Exception,
        "RecurringMaster" => RemoteEventKind::SeriesMaster,
        _ => RemoteEventKind::Single,
    };
    let response = match child_text(node, "MyResponseType") {
        "Accept" | "Accepted" => Response::Accepted,
        "Tentative" => Response::Tentative,
        "Decline" | "Declined" => Response::Declined,
        _ => Response::None,
    };
    let show_as = match child_text(node, "LegacyFreeBusyStatus") {
        "Free" => ShowAs::Free,
        "Tentative" => ShowAs::Tentative,
        "OOF" => ShowAs::OutOfOffice,
        "WorkingElsewhere" => ShowAs::WorkingElsewhere,
        _ => ShowAs::Busy,
    };
    let reminder_minutes = if child_true(node, "ReminderIsSet") {
        child_number::<u32>(node, "ReminderMinutesBeforeStart").map(|minutes| minutes.min(40_320))
    } else {
        None
    };
    let recurrence = child_in_types(node, "Recurrence").and_then(read_recurrence);
    let mut event = RemoteEvent {
        id,
        change_key,
        uid: line(child_text(node, "UID"), 1_024),
        title: line(child_text(node, "Subject"), MAX_LINE),
        location: line(child_text(node, "Location"), MAX_LINE),
        description: body_text(node),
        start,
        end,
        all_day,
        start_zone: line(&start_zone, 64),
        end_zone: line(&end_zone, 64),
        organizer: organizer(node),
        attendees: attendees(node, "RequiredAttendees", false).into_iter().chain(attendees(node, "OptionalAttendees", true)).collect(),
        response,
        show_as,
        private: child_text(node, "Sensitivity") == "Private",
        cancelled: child_true(node, "IsCancelled"),
        kind,
        reminder_minutes,
        modified: child_time(node, "LastModifiedTime").unwrap_or(0),
        is_organizer: Some(child_text(node, "MyResponseType") == "Organizer"),
        recurrence,
        series_day: if all_day { all_day_day(start_text, &start_zone) } else { child_day(node, "Start") },
        original: child_time(node, "OriginalStart"),
        categories: categories(node),
        importance: importance(node),
        options: ResponseOptions {
            request_responses: node.child_in(TYPES, "IsResponseRequested").is_none_or(|n| n.text.trim() != "false"),
            allow_proposals: child_true(node, "AllowNewTimeProposal"),
        },
        attachments: child_true(node, "HasAttachments"),
        ..RemoteEvent::default()
    };
    if event.kind == RemoteEventKind::SeriesMaster {
        event.series_day = event.series_day.or_else(|| day_of(start_text));
    } else {
        event.series_day = None;
    }
    Some(event)
}

/// A child element in the types' namespace.
fn child_in_types<'n>(node: &'n Node, name: &str) -> Option<&'n Node> {
    node.child_in(TYPES, name)
}

/// The rule a `Recurrence` element says, when the mailbox can keep it.
fn read_recurrence(node: &Node) -> Option<Recurrence> {
    let pattern = node.children.first()?;
    let range = node.children.get(1);
    let interval = |p: &Node| p.child_in(TYPES, "Interval").and_then(|n| n.text.trim().parse::<u32>().ok()).unwrap_or(1).clamp(1, 999);
    let mut rule = Recurrence { interval: interval(pattern), ..Recurrence::default() };
    let mut named = false;
    match pattern.name.as_str() {
        "DailyRecurrence" => {
            rule.freq = Freq::Daily;
            named = true;
        }
        "WeeklyRecurrence" => {
            rule.freq = Freq::Weekly;
            rule.by_day = days_of_week(child_text(pattern, "DaysOfWeek"));
            named = true;
        }
        "AbsoluteMonthlyRecurrence" => {
            rule.freq = Freq::Monthly;
            named = true;
        }
        "AbsoluteYearlyRecurrence" => {
            rule.freq = Freq::Yearly;
            named = true;
        }
        "RelativeMonthlyRecurrence" | "RelativeYearlyRecurrence" => {
            rule.freq = if pattern.name == "RelativeYearlyRecurrence" { Freq::Yearly } else { Freq::Monthly };
            rule.by_day = days_of_week(child_text(pattern, "DaysOfWeek"));
            rule.nth = Some(match child_text(pattern, "DayOfWeekIndex") {
                "First" => 1,
                "Second" => 2,
                "Third" => 3,
                "Fourth" => 4,
                "Last" => -1,
                _ => return None,
            });
            named = true;
        }
        _ => {}
    }
    if !named {
        return None;
    }
    if let Some(range) = range {
        match range.name.as_str() {
            "EndDateRecurrence" => rule.until = child_day(range, "EndDate"),
            "NumberedRecurrence" => {
                rule.count = range.child_in(TYPES, "NumberOfOccurrences").and_then(|n| n.text.trim().parse::<u32>().ok()).filter(|n| *n > 0)
            }
            _ => {}
        }
    }
    Some(rule)
}

/// The weekdays a `DaysOfWeek` text names (`Monday Wednesday`, or `Monday,Wednesday`).
fn days_of_week(text: &str) -> Vec<Weekday> {
    text.split([' ', ',', ';'])
        .filter_map(|day| match day.trim() {
            "Sunday" => Some(Weekday::Sun),
            "Monday" => Some(Weekday::Mon),
            "Tuesday" => Some(Weekday::Tue),
            "Wednesday" => Some(Weekday::Wed),
            "Thursday" => Some(Weekday::Thu),
            "Friday" => Some(Weekday::Fri),
            "Saturday" => Some(Weekday::Sat),
            _ => None,
        })
        .collect()
}

/// A contact as a server has it.
fn read_contact(node: &Node) -> Option<RemoteContact> {
    if !node.is(TYPES, "Contact") {
        return None;
    }
    let (id, change_key) = item_id(node)?;
    let labeled = |name: &str, key: &str, map: &dyn Fn(&str) -> String| -> Vec<Labeled> {
        let Some(dict) = node.child_in(TYPES, name) else { return Vec::new() };
        dict.children
            .iter()
            .take(MAX_ENTRIES)
            .filter_map(|entry| {
                let value = line(entry.text.trim(), MAX_LINE);
                if value.is_empty() {
                    return None;
                }
                let key = entry.attribute(key).unwrap_or("");
                Some(Labeled { label: map(key), value })
            })
            .collect()
    };
    let email_label = |key: &str| {
        match key {
            "EmailAddress1" => "work",
            "EmailAddress2" => "home",
            "EmailAddress3" => "other",
            _ => "other",
        }
        .to_string()
    };
    let phone_label = |key: &str| {
        match key {
            "BusinessPhone" | "BusinessPhone2" => "business",
            "HomePhone" | "HomePhone2" => "home",
            "MobilePhone" => "mobile",
            "BusinessFax" => "business fax",
            "HomeFax" => "home fax",
            "OtherFax" => "other fax",
            "Pager" => "pager",
            "AssistantPhone" => "assistant",
            "CompanyMainPhone" => "company",
            "CarPhone" => "car",
            _ => "other",
        }
        .to_string()
    };
    let addresses = node
        .child_in(TYPES, "PhysicalAddresses")
        .map(|dict| {
            dict.children
                .iter()
                .take(MAX_ENTRIES)
                .map(|entry| PostalAddress {
                    label: match entry.attribute("Key").unwrap_or("") {
                        "Business" => "business",
                        "Home" => "home",
                        _ => "other",
                    }
                    .to_string(),
                    street: text(child_text(entry, "Street"), MAX_LINE),
                    city: line(child_text(entry, "City"), MAX_LINE),
                    region: line(child_text(entry, "State"), MAX_LINE),
                    postal_code: line(child_text(entry, "PostalCode"), MAX_LINE),
                    country: line(child_text(entry, "CountryOrRegion"), MAX_LINE),
                })
                .filter(|address| !address.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let websites: Vec<String> =
        node.child_in(TYPES, "BusinessHomePage").map(|n| line(&n.text, MAX_LINE)).filter(|site| !site.is_empty()).into_iter().collect();
    Some(RemoteContact {
        id,
        change_key,
        uid: String::new(),
        display_name: line(child_text(node, "DisplayName"), MAX_LINE),
        first: line(child_text(node, "GivenName"), MAX_LINE),
        middle: line(child_text(node, "MiddleName"), MAX_LINE),
        last: line(child_text(node, "Surname"), MAX_LINE),
        nickname: line(child_text(node, "Nickname"), MAX_LINE),
        company: line(child_text(node, "CompanyName"), MAX_LINE),
        title: line(child_text(node, "JobTitle"), MAX_LINE),
        department: line(child_text(node, "Department"), MAX_LINE),
        emails: labeled("EmailAddresses", "Key", &email_label),
        phones: labeled("PhoneNumbers", "Key", &phone_label),
        addresses,
        websites,
        birthday: child_day(node, "Birthday"),
        notes: body_text(node),
        modified: child_time(node, "LastModifiedTime").unwrap_or(0),
        categories: Some(categories(node)),
    })
}

/// A to-do as a server has it.
fn read_task(node: &Node) -> Option<RemoteTask> {
    if !node.is(TYPES, "Task") {
        return None;
    }
    let (id, change_key) = item_id(node)?;
    let completed =
        if child_true(node, "IsComplete") || child_text(node, "Status") == "Completed" { child_time(node, "CompleteDate").or(Some(1)) } else { None };
    let reminder = child_true(node, "ReminderIsSet").then(|| child_time(node, "ReminderDueBy")).flatten();
    Some(RemoteTask {
        id,
        list: String::new(),
        change_key,
        title: line(child_text(node, "Subject"), MAX_LINE),
        notes: body_text(node),
        start: child_day(node, "StartDate"),
        due: child_day(node, "DueDate"),
        completed,
        importance: importance(node),
        categories: categories(node),
        reminder,
    })
}

/// The to-do lists a folder listing names.
pub fn task_lists(folders: &[FolderInfo]) -> Vec<RemoteTaskList> {
    folders
        .iter()
        .take(mailcraft_model::remote_tasks::MAX_TASK_LISTS)
        .map(|folder| RemoteTaskList { id: folder.id.as_str().to_owned(), complete: true, shared: false })
        .collect()
}

// ---- what goes up ----

/// The `t:CalendarItem` element of an event: the whole of it, for a new one or a change.
pub fn calendar_item(event: &RemoteEvent, zone: &str, sender: Option<&Address>) -> Element {
    // The parts come in the order the schema has them: what an item inherits (subject, body,
    // categories, importance, reminder, extended properties) before what a calendar adds (start,
    // attendees, recurrence, zones) — a server that validates says so in its answer.
    let mut item = Element::new("t:CalendarItem").child(Element::new("t:Subject").text(&line(&event.title, MAX_LINE)));
    if event.private {
        item = item.child(Element::new("t:Sensitivity").text("Private"));
    }
    item = item.child(Element::new("t:Body").attr("BodyType", "Text").text(&text(&event.description, MAX_TEXT)));
    if !event.categories.is_empty() {
        item = item.child(
            event
                .categories
                .iter()
                .take(MAX_CATEGORIES)
                .fold(Element::new("t:Categories"), |list, name| list.child(Element::new("t:String").text(&line(name, MAX_CATEGORY)))),
        );
    }
    let importance = match event.importance {
        Importance::Low => "Low",
        Importance::Normal => "Normal",
        Importance::High => "High",
    };
    item = item.child(Element::new("t:Importance").text(importance));
    if let Some(minutes) = event.reminder_minutes {
        item =
            item.child(Element::new("t:ReminderIsSet").text("true")).child(Element::new("t:ReminderMinutesBeforeStart").text(&minutes.to_string()));
    }
    // The sender's properties are extended properties, which the schema puts among the item's own,
    // before the calendar's (`Start`, `End`, …).
    if let Some(sender) = sender {
        for property in sender_properties(sender) {
            item = item.child(property);
        }
    }
    // An appointment with nobody invited is not a meeting, and says so: a server does not set
    // the flag by itself for one made over EWS, and older Grommunio versions throw when they
    // read it back (see `appointment_state_flags`).
    if !event.attendees.iter().any(|attendee| routing(&attendee.address).is_some()) {
        item = item.child(appointment_state_flags());
    }
    item = item
        .child(Element::new("t:Start").text(&mailcraft_time::format_iso_utc(event.start)))
        .child(Element::new("t:End").text(&mailcraft_time::format_iso_utc(event.end.max(event.start))))
        .child(Element::new("t:IsAllDayEvent").text(if event.all_day { "true" } else { "false" }));
    let show = match event.show_as {
        ShowAs::Free => "Free",
        ShowAs::Tentative => "Tentative",
        ShowAs::OutOfOffice => "OOF",
        ShowAs::WorkingElsewhere => "WorkingElsewhere",
        ShowAs::Busy => "Busy",
    };
    item = item.child(Element::new("t:LegacyFreeBusyStatus").text(show)).child(Element::new("t:Location").text(&line(&event.location, MAX_LINE)));
    item = item.child(Element::new("t:IsResponseRequested").text(if event.options.request_responses { "true" } else { "false" }));
    let required: Vec<&Attendee> = event.attendees.iter().filter(|a| !a.optional).collect();
    let optional: Vec<&Attendee> = event.attendees.iter().filter(|a| a.optional).collect();
    for (name, people) in [("t:RequiredAttendees", required), ("t:OptionalAttendees", optional)] {
        let list: Vec<Element> = people.iter().filter_map(|attendee| attendee_element(&attendee.address)).collect();
        if !list.is_empty() {
            item = item.child(list.into_iter().fold(Element::new(name), |list, attendee| list.child(attendee)));
        }
    }
    // An event may end in another zone than it starts in; the mailbox's own zone is the last
    // word only when the event names none of its own. A rule repeats by the start's clock.
    let start_zone = if event.start_zone.trim().is_empty() { zone.trim() } else { event.start_zone.trim() };
    if let Some(rule) = &event.recurrence {
        item = item.child(recurrence_element(rule, event, start_zone));
    }
    let end_zone = if event.end_zone.trim().is_empty() { start_zone } else { event.end_zone.trim() };
    if !start_zone.is_empty() {
        item = item.child(Element::new("t:StartTimeZone").attr("Id", start_zone)).child(Element::new("t:EndTimeZone").attr("Id", end_zone));
    }
    item = item.child(Element::new("t:AllowNewTimeProposal").text(if event.options.allow_proposals { "true" } else { "false" }));
    item
}

/// How a name goes to a server as one of the people invited: an address in SMTP form, or a
/// directory name (Exchange's `/o=…`), which goes as `EX`. Anything else — an empty field, a bare
/// name — is not sent: a server would answer that the people couldn't be resolved (Grommunio
/// says so in its window).
fn routing(address: &Address) -> Option<(&'static str, &str)> {
    let email = address.email.trim();
    if email.is_empty() {
        return None;
    }
    if Address::new("", email).is_valid() {
        return Some(("SMTP", email));
    }
    if email.starts_with('/') {
        return Some(("EX", email));
    }
    None
}

/// One of the people invited, when the server can name them.
fn attendee_element(address: &Address) -> Option<Element> {
    let (kind, email) = routing(address)?;
    let mut mailbox = Element::new("t:Mailbox");
    if !address.name.trim().is_empty() {
        mailbox = mailbox.child(Element::new("t:Name").text(&line(&address.name, 256)));
    }
    mailbox = mailbox.child(Element::new("t:EmailAddress").text(email)).child(Element::new("t:RoutingType").text(kind));
    Some(Element::new("t:Attendee").child(mailbox))
}

/// The `PR_SENT_REPRESENTING_*` properties, saying whose appointment it is: the account's own
/// address. A server that keeps an organizer for it (as Grommunio keeps none for a plain
/// appointment made over EWS, and then its window says the participants can't be resolved).
fn sender_properties(sender: &Address) -> Vec<Element> {
    sender_values(sender)
        .into_iter()
        .map(|(tag, value)| {
            Element::new("t:ExtendedProperty")
                .child(Element::new("t:ExtendedFieldURI").attr("PropertyTag", tag).attr("PropertyType", "String"))
                .child(Element::new("t:Value").text(value))
        })
        .collect()
}

/// The tags and values of the sender's properties ([`sender_properties`]).
fn sender_values(sender: &Address) -> [(&'static str, &str); 8] {
    let email = sender.email.trim();
    let name = if sender.name.trim().is_empty() { email } else { sender.name.trim() };
    let _ = name;
    // Who sent it and whom it represents: the same account. A server that keeps no organizer of
    // its own for a plain appointment over EWS (Grommunio) then has both, as one made in its
    // window has.
    [
        ("0x0042", name),
        ("0x0065", email),
        ("0x0064", "SMTP"),
        ("0x5D02", email),
        ("0x0C1A", name),
        ("0x0C1F", email),
        ("0x0C1E", "SMTP"),
        ("0x5D01", email),
    ]
}

/// `UpdateItem` setting only the sender's properties on the item the server just made: a server
/// that ignored them in the create (some Grommunio versions do) still takes them here.
pub fn sender_change(id: &str, change_key: &str, sender: &Address) -> Element {
    let mut updates = Element::new("t:Updates");
    for (tag, value) in sender_values(sender) {
        let property = Element::new("t:ExtendedProperty")
            .child(Element::new("t:ExtendedFieldURI").attr("PropertyTag", tag).attr("PropertyType", "String"))
            .child(Element::new("t:Value").text(value));
        updates = updates.child(
            Element::new("t:SetItemField")
                .child(Element::new("t:ExtendedFieldURI").attr("PropertyTag", tag).attr("PropertyType", "String"))
                .child(Element::new("t:CalendarItem").child(property)),
        );
    }
    let id = match change_key.trim().is_empty() {
        true => Element::new("t:ItemId").attr("Id", id),
        false => Element::new("t:ItemId").attr("Id", id).attr("ChangeKey", change_key),
    };
    Element::new("m:UpdateItem")
        .attr("SendMeetingInvitationsOrCancellations", "SendToNone")
        .child(Element::new("m:ItemChanges").child(Element::new("t:ItemChange").child(id).child(updates)))
}

/// `PidLidAppointmentStateFlags` (0x8217 in `PSETID_Appointment`), an appointment that is not a
/// meeting. A server keeps no such value for a plain appointment made over EWS, and Grommunio
/// before gromox commit 0029bc246 reads it with `getItemProp`, which fails with
/// `E-3127: failed to get item property` when it is absent — the item is then left out of
/// `FindItem` ("FindItem skipped an item"), and the event seems to have vanished.
fn appointment_state_flags() -> Element {
    Element::new("t:ExtendedProperty")
        .child(
            Element::new("t:ExtendedFieldURI")
                .attr("PropertySetId", "00062002-0000-0000-C000-000000000046")
                .attr("PropertyId", "33303")
                .attr("PropertyType", "Integer"),
        )
        .child(Element::new("t:Value").text("0"))
}

/// The `t:Recurrence` element of a rule, when the mailbox can say it. `zone` is the zone the
/// event's clock runs by: a rule repeats on the days that clock names, so its day, month and
/// weekday come from there — a monthly series that starts 00:30 on the 30th in `W. Europe
/// Standard Time` is on the 30th there and on the 29th in UTC, and the server is to keep it on
/// the day the owner sees.
fn recurrence_element(rule: &Recurrence, event: &RemoteEvent, zone: &str) -> Element {
    let start = if event.all_day {
        day_of(&mailcraft_time::format_iso_utc(event.start)).map(|day| DateTime::at_midnight(day).to_timestamp(0)).unwrap_or(event.start)
    } else {
        event.start
    };
    // The day `start` falls on where that clock runs. An all-day event's start is the day's own
    // midnight already taken at UTC midnight, and converting it would move the day; without a
    // named zone there is no clock but UTC's.
    let day = if event.all_day || zone.trim().is_empty() {
        day_of(&mailcraft_time::format_iso_utc(start))
    } else {
        match mailcraft_time::Zone::named(zone) {
            Some(named) => Some(named.wall(start).date),
            None => day_of(&mailcraft_time::format_iso_utc(start)),
        }
    };
    let interval = rule.interval.clamp(1, 999).to_string();
    let mut pattern = match rule.freq {
        Freq::Daily => Element::new("t:DailyRecurrence").child(Element::new("t:Interval").text(&interval)),
        Freq::Weekly => Element::new("t:WeeklyRecurrence")
            .child(Element::new("t:Interval").text(&interval))
            .child(Element::new("t:DaysOfWeek").text(&weekdays(rule, day))),
        Freq::Monthly if rule.nth.is_some() => Element::new("t:RelativeMonthlyRecurrence")
            .child(Element::new("t:Interval").text(&interval))
            .child(Element::new("t:DaysOfWeek").text(&weekdays(rule, day)))
            .child(Element::new("t:DayOfWeekIndex").text(nth_name(rule.nth.unwrap_or(1)))),
        Freq::Yearly if rule.nth.is_some() => Element::new("t:RelativeYearlyRecurrence")
            .child(Element::new("t:DaysOfWeek").text(&weekdays(rule, day)))
            .child(Element::new("t:DayOfWeekIndex").text(nth_name(rule.nth.unwrap_or(1))))
            .child(Element::new("t:Month").text(month_name(day))),
        Freq::Monthly => Element::new("t:AbsoluteMonthlyRecurrence")
            .child(Element::new("t:Interval").text(&interval))
            .child(Element::new("t:DayOfMonth").text(&day.map_or(1, |d| d.day).to_string())),
        // Neither of the yearly patterns has an `Interval` in the schema, and the relative one no
        // cadence at all: a caller must refuse a rule that repeats every other year before it
        // gets here (`directory_run::yearly_cadence_refused`) — silently sending an annual rule
        // would change what repeats.
        Freq::Yearly => Element::new("t:AbsoluteYearlyRecurrence")
            .child(Element::new("t:DayOfMonth").text(&day.map_or(1, |d| d.day).to_string()))
            .child(Element::new("t:Month").text(month_name(day))),
    };
    if pattern.name().is_empty() {
        pattern = Element::new("t:DailyRecurrence").child(Element::new("t:Interval").text(&interval));
    }
    // `StartDate` and `EndDate` are `xs:date`: the day alone, none of the clock.
    let day_text = |when: Timestamp| mailcraft_time::format_iso_utc(when).chars().take(10).collect::<String>();
    let start_day = day.map(|d| d.iso()).unwrap_or_else(|| day_text(start));
    let range = if let Some(count) = rule.count {
        Element::new("t:NumberedRecurrence")
            .child(Element::new("t:StartDate").text(&start_day))
            .child(Element::new("t:NumberOfOccurrences").text(&count.to_string()))
    } else if let Some(until) = rule.until {
        Element::new("t:EndDateRecurrence").child(Element::new("t:StartDate").text(&start_day)).child(Element::new("t:EndDate").text(&until.iso()))
    } else {
        Element::new("t:NoEndRecurrence").child(Element::new("t:StartDate").text(&start_day))
    };
    Element::new("t:Recurrence").child(pattern).child(range)
}

fn weekdays(rule: &Recurrence, day: Option<Date>) -> String {
    let mut days = rule.by_day.clone();
    if days.is_empty()
        && let Some(day) = day
    {
        days.push(day.weekday());
    }
    days.iter()
        .map(|day| match day {
            Weekday::Sun => "Sunday",
            Weekday::Mon => "Monday",
            Weekday::Tue => "Tuesday",
            Weekday::Wed => "Wednesday",
            Weekday::Thu => "Thursday",
            Weekday::Fri => "Friday",
            Weekday::Sat => "Saturday",
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn nth_name(nth: i8) -> &'static str {
    match nth {
        1 => "First",
        2 => "Second",
        3 => "Third",
        4 => "Fourth",
        -1 => "Last",
        _ => "First",
    }
}

fn month_name(day: Option<Date>) -> &'static str {
    match day.map_or(1, |d| d.month) {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        _ => "December",
    }
}

/// The `t:Contact` element of a contact.
pub fn contact_item(contact: &RemoteContact) -> Element {
    let places = mailcraft_model::contact_sync::ews_places(&contact.emails, &contact.phones, &contact.addresses, &contact.websites);
    // `Body` and `Categories` are inherited item fields: a server that validates the schema wants
    // them before the contact's own.
    let mut item = Element::new("t:Contact");
    if !contact.notes.trim().is_empty() {
        item = item.child(Element::new("t:Body").attr("BodyType", "Text").text(&text(&contact.notes, MAX_TEXT)));
    }
    if let Some(list) = contact.categories.as_ref().filter(|list| !list.is_empty()) {
        item = item.child(
            list.iter()
                .take(MAX_CATEGORIES)
                .fold(Element::new("t:Categories"), |list, name| list.child(Element::new("t:String").text(&line(name, MAX_CATEGORY)))),
        );
    }
    // The contact's own fields in the order the schema has them: the names, the ways to reach
    // them, birthday and web page, then the rest of the labels.
    item = item
        .child(Element::new("t:DisplayName").text(&line(&contact.display_name, MAX_LINE)))
        .child(Element::new("t:GivenName").text(&line(&contact.first, MAX_LINE)))
        .child(Element::new("t:MiddleName").text(&line(&contact.middle, MAX_LINE)))
        .child(Element::new("t:Nickname").text(&line(&contact.nickname, MAX_LINE)))
        .child(Element::new("t:CompanyName").text(&line(&contact.company, MAX_LINE)));
    if !places.emails.is_empty() {
        item = item.child(places.emails.iter().fold(Element::new("t:EmailAddresses"), |list, (at, key)| match contact.emails.get(*at) {
            Some(email) => list.child(Element::new("t:Entry").attr("Key", key).text(&line(&email.value, MAX_LINE))),
            None => list,
        }));
    }
    if !places.addresses.is_empty() {
        item = item.child(places.addresses.iter().fold(Element::new("t:PhysicalAddresses"), |list, (at, key)| match contact.addresses.get(*at) {
            Some(address) => list.child(address_entry(key, address)),
            None => list,
        }));
    }
    if !places.phones.is_empty() {
        item = item.child(places.phones.iter().fold(Element::new("t:PhoneNumbers"), |list, (at, key)| match contact.phones.get(*at) {
            Some(phone) => list.child(Element::new("t:Entry").attr("Key", key).text(&line(&phone.value, MAX_LINE))),
            None => list,
        }));
    }
    if let Some(day) = contact.birthday {
        item = item.child(Element::new("t:Birthday").text(&format!("{}T00:00:00Z", day.iso())));
    }
    if let Some(site) = places.website.and_then(|at| contact.websites.get(at)) {
        item = item.child(Element::new("t:BusinessHomePage").text(&line(site, MAX_LINE)));
    }
    item = item
        .child(Element::new("t:Department").text(&line(&contact.department, MAX_LINE)))
        .child(Element::new("t:JobTitle").text(&line(&contact.title, MAX_LINE)))
        .child(Element::new("t:Surname").text(&line(&contact.last, MAX_LINE)));
    item
}

/// One postal address of the dictionary, under its server key.
fn address_entry(key: &str, address: &mailcraft_model::PostalAddress) -> Element {
    Element::new("t:Entry")
        .attr("Key", key)
        .child(Element::new("t:Street").text(&text(&address.street, MAX_LINE)))
        .child(Element::new("t:City").text(&line(&address.city, MAX_LINE)))
        .child(Element::new("t:State").text(&line(&address.region, MAX_LINE)))
        // The schema's order in an address entry: the country stands before the postal code.
        .child(Element::new("t:CountryOrRegion").text(&line(&address.country, MAX_LINE)))
        .child(Element::new("t:PostalCode").text(&line(&address.postal_code, MAX_LINE)))
}
/// The `t:Task` element of a to-do.
pub fn task_item(task: &RemoteTask) -> Element {
    // Inherited item fields first (importance, categories, reminder), then the task's own — the
    // order the schema has them in.
    // The schema's order: what an item inherits (body, categories, importance, reminder) before
    // the task's own (complete, due, percent, start, status).
    let mut item = Element::new("t:Task")
        .child(Element::new("t:Subject").text(&line(&task.title, MAX_LINE)))
        .child(Element::new("t:Body").attr("BodyType", "Text").text(&text(&task.notes, MAX_TEXT)));
    if !task.categories.is_empty() {
        item = item.child(
            task.categories
                .iter()
                .take(MAX_CATEGORIES)
                .fold(Element::new("t:Categories"), |list, name| list.child(Element::new("t:String").text(&line(name, MAX_CATEGORY)))),
        );
    }
    let importance = match task.importance {
        Importance::Low => "Low",
        Importance::Normal => "Normal",
        Importance::High => "High",
    };
    item = item.child(Element::new("t:Importance").text(importance));
    if let Some(when) = task.reminder {
        item = item
            .child(Element::new("t:ReminderDueBy").text(&mailcraft_time::format_iso_utc(when)))
            .child(Element::new("t:ReminderIsSet").text("true"));
    }
    // `IsComplete` is read-only: the server derives it from `Status` and `CompleteDate`.
    if let Some(when) = task.completed {
        item = item.child(Element::new("t:CompleteDate").text(&mailcraft_time::format_iso_utc(when)));
    }
    if let Some(due) = task.due {
        item = item.child(Element::new("t:DueDate").text(&format!("{}T00:00:00Z", due.iso())));
    }
    item = item.child(Element::new("t:PercentComplete").text(if task.completed.is_some() { "100" } else { "0" }));
    if let Some(start) = task.start {
        item = item.child(Element::new("t:StartDate").text(&format!("{}T00:00:00Z", start.iso())));
    }
    item = item.child(Element::new("t:Status").text(if task.completed.is_some() { "Completed" } else { "NotStarted" }));
    item
}

/// `CreateItem` with one item in `folder` (`None`: the server's default folder for its kind),
/// in another mailbox when `mailbox` names one ([MS-OXWSFOLD]: the default folder of a mailbox
/// the owner was let into is named by a `t:Mailbox`; an id found by reading that mailbox needs
/// none).
pub fn create_item(kind: Kind, folder: Option<&str>, mailbox: Option<&str>, item: Element, send: bool) -> Element {
    let mut operation = Element::new("m:CreateItem");
    if kind == Kind::Calendar {
        operation = operation.attr("SendMeetingInvitations", if send { "SendToAllAndSaveCopy" } else { "SendToNone" });
    }
    let target = match folder {
        Some(id) => Element::new("t:FolderId").attr("Id", id),
        None => {
            let mut distinguished = Element::new("t:DistinguishedFolderId").attr("Id", default_folder(kind));
            if let Some(address) = mailbox {
                distinguished = distinguished.child(crate::folder::mailbox(address));
            }
            distinguished
        }
    };
    operation.child(Element::new("m:SavedItemFolderId").child(target)).child(Element::new("m:Items").child(item))
}

fn default_folder(kind: Kind) -> &'static str {
    match kind {
        Kind::Calendar => "calendar",
        Kind::Contacts => "contacts",
        Kind::Tasks => "tasks",
    }
}

/// A `SetItemField` of the item's own type.
fn set_field(holder: &str, uri: &str, field: Element) -> Element {
    Element::new("t:SetItemField").child(Element::new("t:FieldURI").attr("FieldURI", uri)).child(Element::new(holder).child(field))
}

/// A `DeleteItemField`.
fn delete_field(uri: &str) -> Element {
    Element::new("t:DeleteItemField").child(Element::new("t:FieldURI").attr("FieldURI", uri))
}

/// The keys an Exchange server has for one contact's phone numbers.
const PHONE_KEYS: &[&str] = &[
    "BusinessPhone",
    "BusinessPhone2",
    "HomePhone",
    "HomePhone2",
    "MobilePhone",
    "OtherTelephone",
    "BusinessFax",
    "HomeFax",
    "OtherFax",
    "Pager",
    "AssistantPhone",
    "CompanyMainPhone",
    "CarPhone",
];
/// The keys an Exchange server has for one contact's e-mail addresses.
const EMAIL_KEYS: &[&str] = &["EmailAddress1", "EmailAddress2", "EmailAddress3"];
/// The keys an Exchange server has for one contact's postal addresses.
const ADDRESS_KEYS: &[&str] = &["Business", "Home", "Other"];

/// A `SetItemField` of one dictionary member, written through its indexed field URI. An empty
/// value clears the member; an entry all of whose parts are empty doesn't stay on the server.
fn set_indexed(uri: &str, index: &str, holder: Element) -> Element {
    Element::new("t:SetItemField")
        .child(Element::new("t:IndexedFieldURI").attr("FieldURI", uri).attr("FieldIndex", index))
        .child(Element::new("t:Contact").child(holder))
}

/// The five parts of a postal address: the dictionary URI the server writes each under, and the
/// element it is named in the entry.
const ADDRESS_PARTS: [(&str, &str); 5] = [
    ("contacts:PhysicalAddress:Street", "t:Street"),
    ("contacts:PhysicalAddress:City", "t:City"),
    ("contacts:PhysicalAddress:State", "t:State"),
    ("contacts:PhysicalAddress:PostalCode", "t:PostalCode"),
    ("contacts:PhysicalAddress:Country", "t:CountryOrRegion"),
];

/// `UpdateItem` of a contact, with only the fields the change names: a field it doesn't name is
/// never written, so a value MailCraft never read stays as the server has it. The phone numbers,
/// e-mail addresses and postal addresses go through their indexed field URIs entry by entry, and
/// a named dictionary clears the keys its contact leaves empty — so writing one number never
/// touches the others. The item is named with its change key when MailCraft has one, and a stale
/// key is refused by the server (`ErrorStaleObject`) rather than written over.
pub fn update_contact(
    fields: &std::collections::BTreeSet<mailcraft_model::contact_sync::ContactField>,
    contact: &RemoteContact,
    id: &str,
    change_key: &str,
) -> Element {
    let places = mailcraft_model::contact_sync::ews_places(&contact.emails, &contact.phones, &contact.addresses, &contact.websites);
    let mut updates = Element::new("t:Updates");
    let mut put = |field: Element| updates = std::mem::take(&mut updates).child(field);
    let named = |field: mailcraft_model::contact_sync::ContactField| fields.contains(&field);
    let mut simple = |field: mailcraft_model::contact_sync::ContactField, uri: &str, name: &str, value: &str| {
        if named(field) {
            match value.trim().is_empty() {
                true => put(delete_field(uri)),
                false => put(set_field("t:Contact", uri, Element::new(name).text(&line(value, MAX_LINE)))),
            }
        }
    };
    simple(ContactField::DisplayName, "contacts:DisplayName", "t:DisplayName", &contact.display_name);
    simple(ContactField::First, "contacts:GivenName", "t:GivenName", &contact.first);
    simple(ContactField::Middle, "contacts:MiddleName", "t:MiddleName", &contact.middle);
    simple(ContactField::Last, "contacts:Surname", "t:Surname", &contact.last);
    simple(ContactField::Nickname, "contacts:Nickname", "t:Nickname", &contact.nickname);
    simple(ContactField::Company, "contacts:CompanyName", "t:CompanyName", &contact.company);
    simple(ContactField::Title, "contacts:JobTitle", "t:JobTitle", &contact.title);
    simple(ContactField::Department, "contacts:Department", "t:Department", &contact.department);
    if named(ContactField::Notes) {
        match contact.notes.trim().is_empty() {
            true => put(delete_field("item:Body")),
            false => put(set_field("t:Contact", "item:Body", Element::new("t:Body").attr("BodyType", "Text").text(&text(&contact.notes, MAX_TEXT)))),
        }
    }
    if named(ContactField::Categories) {
        match &contact.categories {
            // the server never said what its categories are: leave them as they are
            None => {}
            Some(list) if list.is_empty() => put(delete_field("item:Categories")),
            Some(list) => put(set_field(
                "t:Contact",
                "item:Categories",
                list.iter()
                    .take(MAX_CATEGORIES)
                    .fold(Element::new("t:Categories"), |list, name| list.child(Element::new("t:String").text(&line(name, MAX_CATEGORY)))),
            )),
        }
    }
    if named(ContactField::Birthday) {
        match contact.birthday {
            Some(day) => put(set_field("t:Contact", "contacts:Birthday", Element::new("t:Birthday").text(&format!("{}T00:00:00Z", day.iso())))),
            None => put(delete_field("contacts:Birthday")),
        }
    }
    if named(ContactField::Websites) {
        match places.website.and_then(|at| contact.websites.get(at)).filter(|site| !site.trim().is_empty()) {
            Some(site) => put(set_field("t:Contact", "contacts:BusinessHomePage", Element::new("t:BusinessHomePage").text(&line(site, MAX_LINE)))),
            None => put(delete_field("contacts:BusinessHomePage")),
        }
    }
    let email_holder =
        |key: &str, value: &str| Element::new("t:EmailAddresses").child(Element::new("t:Entry").attr("Key", key).text(&line(value, MAX_LINE)));
    let phone_holder =
        |key: &str, value: &str| Element::new("t:PhoneNumbers").child(Element::new("t:Entry").attr("Key", key).text(&line(value, MAX_LINE)));
    if named(ContactField::Emails) {
        for (at, key) in &places.emails {
            if let Some(email) = contact.emails.get(*at) {
                put(set_indexed("contacts:EmailAddress", key, email_holder(key, &email.value)));
            }
        }
        for key in EMAIL_KEYS {
            if !places.emails.iter().any(|(_, place)| place == key) {
                put(set_indexed("contacts:EmailAddress", key, email_holder(key, "")));
            }
        }
    }
    if named(ContactField::Phones) {
        for (at, key) in &places.phones {
            if let Some(phone) = contact.phones.get(*at) {
                put(set_indexed("contacts:PhoneNumber", key, phone_holder(key, &phone.value)));
            }
        }
        for key in PHONE_KEYS {
            if !places.phones.iter().any(|(_, place)| place == key) {
                put(set_indexed("contacts:PhoneNumber", key, phone_holder(key, "")));
            }
        }
    }
    if named(ContactField::Addresses) {
        for (at, key) in &places.addresses {
            let Some(address) = contact.addresses.get(*at) else { continue };
            let parts =
                [address.street.as_str(), address.city.as_str(), address.region.as_str(), address.postal_code.as_str(), address.country.as_str()];
            for ((uri, element), value) in ADDRESS_PARTS.into_iter().zip(parts) {
                let holder = Element::new("t:PhysicalAddresses")
                    .child(Element::new("t:Entry").attr("Key", key).child(Element::new(element).text(&text(value, MAX_LINE))));
                put(set_indexed(uri, key, holder));
            }
        }
        for key in ADDRESS_KEYS {
            if !places.addresses.iter().any(|(_, place)| place == key) {
                for (uri, element) in ADDRESS_PARTS {
                    let holder = Element::new("t:PhysicalAddresses").child(Element::new("t:Entry").attr("Key", key).child(Element::new(element)));
                    put(set_indexed(uri, key, holder));
                }
            }
        }
    }
    let keyed = !change_key.trim().is_empty();
    let item_id = match keyed {
        true => Element::new("t:ItemId").attr("Id", id).attr("ChangeKey", change_key),
        false => Element::new("t:ItemId").attr("Id", id),
    };
    // `NeverOverwrite`: the change key we carry is the promise that nobody else wrote in between.
    // A conflict reaches the run's `IrresolvableConflict` handler, which puts the server's copy
    // back here instead of silently burying the other client's change. Without a key there is
    // nothing to hold the write to — the server then asks for one instead of writing.
    Element::new("m:UpdateItem")
        .attr("ConflictResolution", if keyed { "NeverOverwrite" } else { "AlwaysOverwrite" })
        .child(Element::new("m:ItemChanges").child(Element::new("t:ItemChange").child(item_id).child(updates)))
}

/// `UpdateItem` of an event, with only the fields the upload says (`None` leaves a field as the
/// server has it).
pub fn update_event(fields: &mailcraft_model::remote::EventFields, id: &str, change_key: &str, send: bool, zone: &str) -> Element {
    let mut updates = Element::new("t:Updates");
    let mut put = |field: Element| updates = std::mem::take(&mut updates).child(field);
    if let Some(title) = &fields.title {
        put(set_field("t:CalendarItem", "item:Subject", Element::new("t:Subject").text(&line(title, MAX_LINE))));
    }
    if let Some(location) = &fields.location {
        put(set_field("t:CalendarItem", "calendar:Location", Element::new("t:Location").text(&line(location, MAX_LINE))));
    }
    if let Some(description) = &fields.description {
        put(set_field("t:CalendarItem", "item:Body", Element::new("t:Body").attr("BodyType", "Text").text(&text(description, MAX_TEXT))));
    }
    if let Some(time) = fields.time {
        put(set_field("t:CalendarItem", "calendar:Start", Element::new("t:Start").text(&mailcraft_time::format_iso_utc(time.start))));
        put(set_field("t:CalendarItem", "calendar:End", Element::new("t:End").text(&mailcraft_time::format_iso_utc(time.end.max(time.start)))));
        put(set_field("t:CalendarItem", "calendar:IsAllDayEvent", Element::new("t:IsAllDayEvent").text(if time.all_day { "true" } else { "false" })));
        // The event's own zones first, the mailbox's as the fallback; an event may end in
        // another zone than it starts in, and that one must not be lost.
        let start_zone = fields.zones.as_ref().map(|zones| zones.start.as_str()).filter(|zone| !zone.trim().is_empty()).unwrap_or(zone);
        let end_zone = fields.zones.as_ref().map(|zones| zones.end.as_str()).filter(|zone| !zone.trim().is_empty()).unwrap_or(start_zone);
        if !start_zone.trim().is_empty() {
            put(set_field("t:CalendarItem", "calendar:StartTimeZone", Element::new("t:StartTimeZone").attr("Id", start_zone.trim())));
            put(set_field("t:CalendarItem", "calendar:EndTimeZone", Element::new("t:EndTimeZone").attr("Id", end_zone.trim())));
        }
    }
    if let Some(show_as) = fields.show_as {
        let show = match show_as {
            ShowAs::Free => "Free",
            ShowAs::Tentative => "Tentative",
            ShowAs::OutOfOffice => "OOF",
            ShowAs::WorkingElsewhere => "WorkingElsewhere",
            ShowAs::Busy => "Busy",
        };
        put(set_field("t:CalendarItem", "calendar:LegacyFreeBusyStatus", Element::new("t:LegacyFreeBusyStatus").text(show)));
    }
    if let Some(private) = fields.private {
        put(set_field("t:CalendarItem", "item:Sensitivity", Element::new("t:Sensitivity").text(if private { "Private" } else { "Normal" })));
    }
    if let Some(reminder) = &fields.reminder {
        if reminder.on {
            put(set_field("t:CalendarItem", "item:ReminderIsSet", Element::new("t:ReminderIsSet").text("true")));
            put(set_field(
                "t:CalendarItem",
                "item:ReminderMinutesBeforeStart",
                Element::new("t:ReminderMinutesBeforeStart").text(&reminder.minutes.min(40_320).to_string()),
            ));
        } else {
            put(delete_field("item:ReminderIsSet"));
            put(delete_field("item:ReminderMinutesBeforeStart"));
        }
    }
    if let Some(repeat) = &fields.repeat {
        match &repeat.rule {
            Some(rule) => {
                let (start, end, all_day) = fields.time.map_or((0, 0, false), |time| (time.start, time.end, time.all_day));
                let event = RemoteEvent { start, end, all_day, ..RemoteEvent::default() };
                // The rule repeats by the clock of the zone the new start is told by.
                let start_zone = fields.zones.as_ref().map(|zones| zones.start.as_str()).filter(|zone| !zone.trim().is_empty()).unwrap_or(zone);
                put(set_field("t:CalendarItem", "calendar:Recurrence", recurrence_element(rule, &event, start_zone)));
            }
            None => put(delete_field("calendar:Recurrence")),
        }
    }
    if let Some(people) = &fields.attendees {
        for (name, uri, optional) in
            [("t:RequiredAttendees", "calendar:RequiredAttendees", false), ("t:OptionalAttendees", "calendar:OptionalAttendees", true)]
        {
            let list: Vec<Element> =
                people.iter().filter(|a| a.optional == optional).filter_map(|attendee| attendee_element(&attendee.address)).collect();
            let field = if list.is_empty() {
                delete_field(uri)
            } else {
                set_field("t:CalendarItem", uri, list.into_iter().fold(Element::new(name), |list, attendee| list.child(attendee)))
            };
            put(field);
        }
    }
    if let Some(categories) = &fields.categories {
        if categories.is_empty() {
            put(delete_field("item:Categories"));
        } else {
            put(set_field(
                "t:CalendarItem",
                "item:Categories",
                categories
                    .iter()
                    .take(MAX_CATEGORIES)
                    .fold(Element::new("t:Categories"), |list, name| list.child(Element::new("t:String").text(&line(name, MAX_CATEGORY)))),
            ));
        }
    }
    if let Some(importance) = fields.importance {
        let name = match importance {
            Importance::Low => "Low",
            Importance::Normal => "Normal",
            Importance::High => "High",
        };
        put(set_field("t:CalendarItem", "item:Importance", Element::new("t:Importance").text(name)));
    }
    if let Some(request) = fields.request_responses {
        put(set_field(
            "t:CalendarItem",
            "calendar:IsResponseRequested",
            Element::new("t:IsResponseRequested").text(if request { "true" } else { "false" }),
        ));
    }
    if let Some(allow) = fields.allow_proposals {
        put(set_field(
            "t:CalendarItem",
            "calendar:AllowNewTimeProposal",
            Element::new("t:AllowNewTimeProposal").text(if allow { "true" } else { "false" }),
        ));
    }
    let item_id = match change_key.trim().is_empty() {
        true => Element::new("t:ItemId").attr("Id", id),
        false => Element::new("t:ItemId").attr("Id", id).attr("ChangeKey", change_key),
    };
    Element::new("m:UpdateItem")
        .attr("SendMeetingInvitationsOrCancellations", if send { "SendToAllAndSaveCopy" } else { "SendToNone" })
        .attr("ConflictResolution", "AlwaysOverwrite")
        .child(Element::new("m:ItemChanges").child(Element::new("t:ItemChange").child(item_id).child(updates)))
}

/// `UpdateItem` of a to-do, with only the fields its patch says.
pub fn update_task(patch: &mailcraft_model::TaskPatch, id: &str, change_key: &str) -> Element {
    let mut updates = Element::new("t:Updates");
    let mut put = |field: Element| updates = std::mem::take(&mut updates).child(field);
    if let Some(title) = &patch.title {
        put(set_field("t:Task", "item:Subject", Element::new("t:Subject").text(&line(title, MAX_LINE))));
    }
    if let Some(notes) = &patch.notes {
        put(set_field("t:Task", "item:Body", Element::new("t:Body").attr("BodyType", "Text").text(&text(notes, MAX_TEXT))));
    }
    for (field, name, uri) in [(patch.start, "t:StartDate", "task:StartDate"), (patch.due, "t:DueDate", "task:DueDate")] {
        match field {
            Some(Some(day)) => put(set_field("t:Task", uri, Element::new(name).text(&format!("{}T00:00:00Z", day.iso())))),
            Some(None) => put(delete_field(uri)),
            None => {}
        }
    }
    if let Some(completed) = patch.completed {
        match completed {
            // `IsComplete` is read-only: the server derives it from `Status` and `CompleteDate`.
            Some(when) => {
                put(set_field("t:Task", "task:Status", Element::new("t:Status").text("Completed")));
                put(set_field("t:Task", "task:PercentComplete", Element::new("t:PercentComplete").text("100")));
                put(set_field("t:Task", "task:CompleteDate", Element::new("t:CompleteDate").text(&mailcraft_time::format_iso_utc(when))));
            }
            None => {
                put(set_field("t:Task", "task:Status", Element::new("t:Status").text("NotStarted")));
                put(set_field("t:Task", "task:PercentComplete", Element::new("t:PercentComplete").text("0")));
                put(delete_field("task:CompleteDate"));
            }
        }
    }
    if let Some(importance) = patch.importance {
        let name = match importance {
            Importance::Low => "Low",
            Importance::Normal => "Normal",
            Importance::High => "High",
        };
        put(set_field("t:Task", "item:Importance", Element::new("t:Importance").text(name)));
    }
    if let Some(categories) = &patch.categories {
        if categories.is_empty() {
            put(delete_field("item:Categories"));
        } else {
            put(set_field(
                "t:Task",
                "item:Categories",
                categories
                    .iter()
                    .take(MAX_CATEGORIES)
                    .fold(Element::new("t:Categories"), |list, name| list.child(Element::new("t:String").text(&line(name, MAX_CATEGORY)))),
            ));
        }
    }
    if let Some(reminder) = patch.reminder {
        match reminder {
            Some(when) => {
                put(set_field("t:Task", "item:ReminderIsSet", Element::new("t:ReminderIsSet").text("true")));
                put(set_field("t:Task", "item:ReminderDueBy", Element::new("t:ReminderDueBy").text(&mailcraft_time::format_iso_utc(when))));
            }
            None => {
                put(delete_field("item:ReminderIsSet"));
                put(delete_field("item:ReminderDueBy"));
            }
        }
    }
    let item_id = match change_key.trim().is_empty() {
        true => Element::new("t:ItemId").attr("Id", id),
        false => Element::new("t:ItemId").attr("Id", id).attr("ChangeKey", change_key),
    };
    Element::new("m:UpdateItem")
        .attr("ConflictResolution", "AlwaysOverwrite")
        .child(Element::new("m:ItemChanges").child(Element::new("t:ItemChange").child(item_id).child(updates)))
}

/// `DeleteItem` of an item: to Deleted Items, or (a calendar item) with a cancellation.
pub fn delete_item(kind: Kind, id: &str, change_key: &str, send: bool, soft: bool) -> Element {
    let delete_type = if soft { "SoftDelete" } else { "MoveToDeletedItems" };
    let mut operation = Element::new("m:DeleteItem").attr("DeleteType", delete_type);
    if kind == Kind::Calendar {
        operation = operation.attr("SendMeetingCancellations", if send { "SendToAllAndSaveCopy" } else { "SendToNone" });
    }
    let item_id = match change_key.trim().is_empty() {
        true => Element::new("t:ItemId").attr("Id", id),
        false => Element::new("t:ItemId").attr("Id", id).attr("ChangeKey", change_key),
    };
    operation.child(Element::new("m:ItemIds").child(item_id))
}

/// The id a `CreateItem`/`UpdateItem` answer gives the item.
pub fn saved(reply: &Reply, operation: &str) -> Result<(String, String), Error> {
    let messages = reply.messages(operation)?;
    let [message] = messages.as_slice() else { return Err(Error::Unexpected) };
    let node = message.ok()?;
    let items = node.child_in(MESSAGES, "Items").ok_or(Error::Unexpected)?;
    let item = items.children.iter().find(|c| *c.namespace == *TYPES).ok_or(Error::Unexpected)?;
    item_id(item).ok_or(Error::Unexpected)
}

/// Check the single response to a write that need not return an item.
pub fn acknowledged(reply: &Reply, operation: &str) -> Result<(), Error> {
    let messages = reply.messages(operation)?;
    let [message] = messages.as_slice() else { return Err(Error::Unexpected) };
    message.ok().map(|_| ())
}

/// Whether a `DeleteItem` answer says it was done.
pub fn deleted(reply: &Reply) -> Result<(), Error> {
    acknowledged(reply, "DeleteItem")
}

/// The response the owner makes to somebody else's invitation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Accept it.
    Accept,
    /// Accept it tentatively.
    Tentative,
    /// Decline it.
    Decline,
}

/// `CreateItem` with an `AcceptItem`/`TentativelyAcceptItem`/`DeclineItem` for a meeting the
/// owner was invited to, with the note that goes to its organizer.
pub fn meeting_answer(answer: Answer, id: &str, comment: &str, send: bool, proposed: Option<mailcraft_model::remote::EventTime>) -> Element {
    let name = match answer {
        Answer::Accept => "AcceptItem",
        Answer::Tentative => "TentativelyAcceptItem",
        Answer::Decline => "DeclineItem",
    };
    // The parts in the schema's order: what is said (the note), the item answered, the proposal.
    let mut item = Element::new(&format!("t:{name}"));
    if !comment.trim().is_empty() {
        item = item.child(Element::new("t:Body").attr("BodyType", "Text").text(&text(comment, 2_000)));
    }
    item = item.child(Element::new("t:ReferenceItemId").attr("Id", id));
    // Only an answer that is sent proposes, and only a maybe or a no — like Graph's `proposedNewTime`.
    if let Some(time) = proposed.filter(|_| send && matches!(answer, Answer::Tentative | Answer::Decline)) {
        item = item
            .child(Element::new("t:ProposedStart").text(&mailcraft_time::format_iso_utc(time.start)))
            .child(Element::new("t:ProposedEnd").text(&mailcraft_time::format_iso_utc(time.end.max(time.start))));
    }
    // Without a disposition a `CreateItem` is saved and never sent: the answer would sit in the
    // mailbox unseen by the organizer.
    Element::new("m:CreateItem")
        .attr("MessageDisposition", if send { "SendAndSaveCopy" } else { "SaveOnly" })
        .child(Element::new("m:Items").child(item))
}

/// The id a response to an invitation was saved under (some servers answer with none).
pub fn answered(reply: &Reply) -> Result<(), Error> {
    acknowledged(reply, "CreateItem")
}

#[cfg(test)]
#[path = "directory_tests.rs"]
mod tests;
