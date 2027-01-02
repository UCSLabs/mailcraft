// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The public folders' part of a directory run (#1263): what is listed, what is read, and that
//! nothing of them is asked for unless the owner picked or asked, and nothing is written.

use std::future::{Future, ready};
use std::sync::Mutex;

use mailcraft_model::sync::{EwsDirectoryRequest, EwsDirectoryResult};
use mailcraft_model::{PublicFolder, PublicFolderKind, Rights};

use super::*;
use crate::http::{HttpExchange, HttpRequest, HttpResponse, TransportError};
use crate::standin::{StandIn, error_message, response};

#[path = "public_books_tests.rs"]
mod books;

/// The account's own mailbox is the stand-in's; the public folders are answered here: a folder
/// Team (mail) holding the calendar Holidays and the folder Archive, which the owner may not look
/// into, and the address book Phone list at the top.
struct PublicServer {
    standin: StandIn,
    /// Every request's body, in order.
    asked: Mutex<Vec<String>>,
    /// Answer `FindFolder` below any folder with one more folder, without end (a hostile server).
    endless: bool,
    /// Answer `FindFolder` with full pages of two hundred folders that each hold more (a wide tree).
    wide: bool,
    /// Answer the root's first `FindFolder` page with entries that aren't folders at all, and the
    /// pages after it with one real calendar folder.
    junk_pages: bool,
    /// Answer every `FindFolder` with a full page of entries without a folder id that says it goes
    /// on, without end: nothing to look at and no last page.
    junk_forever: bool,
    /// Answer the public folders' root with one last page whose only entry carries no folder id:
    /// a walk that ends on entries it couldn't read.
    junk_last: bool,
    /// Answer the account's own calendar root with 100 calendars, leaving no place in the list.
    full: bool,
    /// Answer the public folders with one chain of folders down to the last level, where the
    /// folder is a leaf calendar.
    deep_whole: bool,
    /// Answer the public folders' root with 301 calendar folders over two pages.
    cap_full: bool,
    /// Answer the picked books pf-big (600 contacts), pf-small (two) and pf-m-* (none).
    shares: bool,
    /// Answer the picked book pf-fat with 200 contacts of full-length notes each: too many
    /// bytes for one share of the run's room, few enough contacts for its count.
    fat: bool,
    /// List pf-fat a second time in another order, as a server that keeps none is free to.
    reorder: bool,
    /// Leave c-f-5 out of pf-fat's second listing: the contact was deleted between the passes.
    gone: bool,
    /// Answer the public folders' root with a page that lists nothing and reports no end.
    empty_page: bool,
    /// Answer the account's own contacts root with 250 empty books: the folder cap's full.
    own_books: bool,
    /// Answer pf-many1 with 6500 and pf-many2 with 3400 contacts, listed 512 to a page.
    many: bool,
    /// Answer pf-shift's first page with ten contacts and every later page with nothing: the
    /// server lost an item between the two requests, so the second page can't lead with the
    /// first one's last.
    shift: bool,
    /// Answer the picked book pf-split with one page whose payload is split over two `Items`
    /// containers; `c-q-held`, which the listing never names, is answered as gone.
    split_held: bool,
    /// Answer pf-t1 and pf-t2 with 3334 contacts, pf-t2's listings after the first with one
    /// item fewer (deleted between the passes), pf-t3 with 3333: the run's room leaves exactly
    /// one contact over — only a round that frees pf-t2 without spending it gets it to pf-t1.
    tight: bool,
    /// Answer the account's own contacts folder with this many contacts of its own, 512 to a
    /// page: enough to show the run reading past its public reservation into them.
    own_big: usize,
    /// Answer pf-one with three contacts, one to a page: partial pages that are not the last
    /// are allowed, and the walk must step over them rather than stand still.
    onepager: bool,
    /// Answer pf-one with two pages over three entries whose seam is a distribution list: the
    /// step back re-lists the group, and only the raw page bounds tell that from a shift.
    edge_group: bool,
    /// Answer pf-one like `edge_group`, only the distribution list at the seam carries no id:
    /// the boundary there can't be checked at all.
    edge_groupless: bool,
    /// Answer pf-held with two pages over two contacts, the second leading with the first
    /// one's last at a newer version than the caller holds.
    held_overlap: bool,
    /// Name one more own book, `pf-late`, once the picked book pf-m-0 has been listed: made
    /// between the two inventories of the own books.
    late_book: bool,
    /// As `late_book`'s first inventory, but a second one that names the same books: the first
    /// is whole and nothing is added to it.
    late_same: bool,
    /// Say it is busy to every other listing of the public folders, so that the
    /// last request the cap allows finds a busy server.
    busy: bool,
    /// Refuse the listing of the mailbox's folders the run makes for its own books after the
    /// picked public ones had their turn: the continuation's second inventory.
    deny_contact_root: bool,
    /// Answer the second lookup of the Contacts folder, and the listing after the picked books,
    /// with a different physical folder `pf-main2` standing under the Contacts name.
    moved_default: bool,
    /// Answer the read of `ev-1` with an item under another id: `ev-x` in its response place.
    wrong_item: bool,
    /// Answer the picked calendar `pf-stale` so a later view window names `ev-s` at a newer
    /// version than the first one lists and the probe read.
    stale_reuse: bool,
    /// Say it is denied to every listing of the picked book `pf-m-0`.
    deny_book: bool,
    /// Say it is denied to every view of the picked calendar `pf-holidays`.
    deny_calendar: bool,
    /// On `pf-turn`: the listing's read finds a series master, the view and the second read
    /// find the same id as a single appointment - it turned between the reads.
    turned_single: bool,
    /// Answer the second page of the branch `pf-team` as denied, after the first one answered.
    denied_child_page: bool,
    /// On `pf-turn` beside `turned_single`: the view names another appointment before the
    // turned one, so the room left after the first copy is exactly the master's charge.
    turned_tight: bool,
    /// On `pf-shift`: a contact is deleted while the book is read - the second page shifts
    /// back past the seam and names an entry again from further back than its last one.
    shifted_book: bool,
    /// On `pf-mid`: the listing shifts between the two requests and the second page leads with
    /// the expected entry all the same - the repeats only show further down the page.
    reshuffled_mid: bool,
    /// Answer the root listing as a view of nine that ends at once and brings no folder at all.
    empty_promises_more: bool,
    /// Answer the root listing as a view of two that ends at once and brings one calendar.
    full_promises_more: bool,
    /// Answer pf-one like `edge_group`, only the second page repeats the contact that stands
    /// behind the group at the seam: the raw lead matches, the contact does not.
    group_repeat: bool,
    /// Answer pf-d1 with 6001 contacts waiting out their share behind pf-d0's 3000, and its
    /// listings after the first with `c-d1-3` repeated as page two's second entry where
    /// `c-d1-513` stood: a shift the lead alone doesn't show, among contacts it holds.
    held_dup: bool,
    /// Answer pf-sp1 and pf-sp2 with 6000 contacts each — their first reads fill the run's
    /// room to the last contact — and pf-sp2's listings after the first without `c-sp2-5`.
    spent_count: bool,
    /// Answer pf-q1 and pf-q2 with 3334 contacts, pf-q3 with 3300: the first retry round
    /// spends the room that's left between q1 and q2, and q1's listings after the first lack
    /// `c-q1-5` — a deletion the book that never got its turn should still learn of.
    spent_mid: bool,
    /// Answer pf-h1 with 20100 contacts (its listings after the first lack `c-h1-5`) and pf-h2
    /// with 20100: longer than a reconciliation listing may be trusted for.
    huge_reconcile: bool,
    /// Answer pf-silent's listings with a success that carries neither an `Items` container
    /// nor a `TotalItemsInView`: nothing listed, nothing counted.
    silent_page: bool,
    /// Answer pf-lt1 and pf-lt2 with 6000 contacts each — their first reads fill the room —
    /// and pf-lt2's listings after the first with one terminal page naming one entry while it
    /// counts two: a page that promises more than it names is no evidence of the book.
    total_lie: bool,
    /// Answer pf-ct1 with six contacts, its one terminal page counting them as a listing of
    /// 999: the contradiction is where the walk stands still, and sends the book no more
    /// rounds on its own account (#1270 review).
    contradiction_stops: bool,
    /// Answer pf-ts1 with one terminal page naming three contacts while counting the book at
    /// two: a count below the rows the walk reached contradicts the listing the same way a
    /// fuller one does (#1270 review).
    total_small: bool,
    /// Answer pf-su1 with two pages whose seam is a distribution list, the terminal one counting
    /// the book below the distinct contacts the walk read: the floor measures contacts, not raw
    /// rows with groups subtracted again (#1270 review).
    seam_under: bool,
    /// On `pf-turn` beside `turned_single`: the turned single is so big that its copy fails
    /// the byte budget - the master that stepped aside must still come back if it fits.
    turned_big: bool,
    /// Answer any `GetItem` for `c-b2-<n>` with those contacts: a read over many ids, so a
    /// room smaller than their count stops at a batch boundary.
    batch_two_pages: bool,
    /// Answer a batch `GetItem` of `c-x-<n>` with an answer the reader won't take, and a
    /// single one with the contact: the read falls back to one at a time.
    fallback_share: bool,
    /// `pf-stall` lists no entries and never says it is the last page.
    stalled_book: bool,
    /// The own book `o-shift`: the second page shifts back past the seam and names two
    /// entries again - one of them at a newer version.
    own_shift: bool,
    /// The book `pf-cap`: every page names the same 499 entries again and one new one -
    /// repeats must not fill the listing cap, so every new entry still gets its place.
    shifted_cap: bool,
    /// Answer the 200th listing of the public folders as a version the server doesn't know.
    old_at_cap: bool,
    /// Say it is busy to the 197th to 200th listing of the public folders.
    busy_at_cap: bool,
    /// Name no version of any item.
    keyless: bool,
    /// Say where public folder requests go: the hierarchy through Autodiscover's settings, each
    /// folder's items through its replica list and a second Autodiscover request.
    routing: bool,
    /// Answer the replica lookup's `GetFolder` with a sign-in refusal, while the account's own
    /// EWS reads go through.
    replica_auth: bool,
    /// Answer the replica lookup's `GetFolder` with 403, while the account's own reads go
    /// through.
    replica_line: bool,
    /// Turn the replica lookup's transport down on TLS, while the account's own reads go
    /// through.
    replica_tls: bool,
    /// The own book's listing after the public turn leaves its last contact out; asked for on
    /// its own, the server says it no longer has it.
    own_gone: bool,
    /// Answer pf-ta and pf-tb with 6000 contacts each — together more than one run holds — and
    /// answer the mailbox-cached `c-z-gone` as gone: the room runs out between the picks, both
    /// books leave the rounds waiting, and the cached id no walk ever listed is still asked by
    /// its own id before the run reports (#1270 review round 35).
    tail_confirm: bool,
    /// Answer a `GetItem` for `c-h9-<n>` with those contacts standing, and `c-h9-1000` as gone:
    /// behind a live prefix of a thousand, the deletion only comes into the confirmation's
    /// window when the session's directory-read number slides it (#1270 review round 35).
    rotate: bool,
    /// Answer any `GetItem` for `c-h9-<n>` with a refusal, a batch of many ids and a lookup of
    /// its own alike: the walk hears nothing anywhere, and its window can only advance by the
    /// positions whose lookups it really put to the server (#1270 review round 39).
    refuse_held: bool,
    /// Answer the picked books pf-s1 and pf-s2 like `split_held`: one split page each, so the
    /// first pass asks about each book's cached contacts right after the other
    /// (#1270 review round 39).
    split_two: bool,
    /// Every request's address, body and `X-AnchorMailbox` and `X-PublicFolderMailbox`.
    sent: Mutex<Vec<(String, String, String, String)>>,
    /// Whether each request sent was one the run treats as optional, in the order of `sent`.
    optional: Mutex<Vec<bool>>,
    /// How often the picked books have been listed — the reorder and gone flags answer the
    /// second time differently.
    listings: Mutex<usize>,
}

impl PublicServer {
    fn new() -> Self {
        Self {
            standin: StandIn::new(),
            asked: Mutex::new(Vec::new()),
            endless: false,
            wide: false,
            junk_pages: false,
            junk_forever: false,
            junk_last: false,
            full: false,
            deep_whole: false,
            cap_full: false,
            shares: false,
            fat: false,
            reorder: false,
            gone: false,
            empty_page: false,
            own_books: false,
            many: false,
            shift: false,
            split_held: false,
            tight: false,
            own_big: 0,
            onepager: false,
            edge_group: false,
            edge_groupless: false,
            held_overlap: false,
            late_book: false,
            late_same: false,
            busy: false,
            deny_contact_root: false,
            moved_default: false,
            wrong_item: false,
            stale_reuse: false,
            deny_book: false,
            deny_calendar: false,
            turned_single: false,
            denied_child_page: false,
            turned_tight: false,
            turned_big: false,
            batch_two_pages: false,
            fallback_share: false,
            stalled_book: false,
            own_shift: false,
            shifted_cap: false,
            shifted_book: false,
            reshuffled_mid: false,
            empty_promises_more: false,
            full_promises_more: false,
            group_repeat: false,
            held_dup: false,
            spent_count: false,
            spent_mid: false,
            huge_reconcile: false,
            silent_page: false,
            total_lie: false,
            contradiction_stops: false,
            total_small: false,
            seam_under: false,
            old_at_cap: false,
            busy_at_cap: false,
            keyless: false,
            routing: false,
            replica_auth: false,
            replica_line: false,
            replica_tls: false,
            own_gone: false,
            tail_confirm: false,
            rotate: false,
            refuse_held: false,
            split_two: false,
            sent: Mutex::new(Vec::new()),
            optional: Mutex::new(Vec::new()),
            listings: Mutex::new(0),
        }
    }

    /// How many listings of the public folders were asked for.
    fn listed_public(&self) -> usize {
        self.asked().iter().filter(|b| b.contains("<m:FindFolder") && (b.contains("publicfoldersroot") || b.contains("Id=\"pf-"))).count()
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }
}

fn folder(id: &str, name: &str, class: &str, children: u32) -> String {
    format!(
        "<t:Folder><t:FolderId Id=\"{id}\" ChangeKey=\"AQ==\"/><t:DisplayName>{name}</t:DisplayName><t:ChildFolderCount>{children}</t:ChildFolderCount>\
         <t:FolderClass>{class}</t:FolderClass></t:Folder>"
    )
}

/// A `FindFolder` answer with a given view size and last-page flag.
fn folders_raw(xml: &str, total: u32, last: bool) -> String {
    response(
        "FindFolder",
        &format!(
            "<m:FindFolderResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
             <m:RootFolder IndexedPagingOffset=\"0\" TotalItemsInView=\"{total}\" IncludesLastItemInRange=\"{last}\"><t:Folders>{xml}</t:Folders></m:RootFolder>\
             </m:FindFolderResponseMessage>"
        ),
    )
}

fn folders(xml: &str) -> String {
    // (The view's size is the number of rows it carries: a terminal page counting another number
    // says the listing moved (#1270 review).)
    folders_raw(xml, xml.matches("<t:Folder>").count() as u32, true)
}

/// A `FindItem` answer with a given item count and last-page flag.
fn items_raw(xml: &str, total: u32, last: bool) -> String {
    items_raw_text(xml, &total.to_string(), last)
}

/// As [`items_raw`], with the count as the server writes it: also one that isn't a number.
fn items_raw_text(xml: &str, total: &str, last: bool) -> String {
    response(
        "FindItem",
        &format!(
            "<m:FindItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
             <m:RootFolder IndexedPagingOffset=\"0\" TotalItemsInView=\"{total}\" IncludesLastItemInRange=\"{last}\"><t:Items>{xml}</t:Items></m:RootFolder>\
             </m:FindItemResponseMessage>"
        ),
    )
}

/// A `GetItem` answer with these contacts: one message each, as a batch answers.
fn contacts_whole(contacts: &[String]) -> String {
    response(
        "GetItem",
        &contacts
            .iter()
            .map(|contact| {
                format!(
                    "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{contact}</m:Items></m:GetItemResponseMessage>"
                )
            })
            .collect::<String>(),
    )
}

fn items(xml: &str) -> String {
    response(
        "FindItem",
        &format!(
            "<m:FindItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
             <m:RootFolder IndexedPagingOffset=\"0\" TotalItemsInView=\"1\" IncludesLastItemInRange=\"true\"><t:Items>{xml}</t:Items></m:RootFolder>\
             </m:FindItemResponseMessage>"
        ),
    )
}

fn refused(operation: &str, code: &str) -> String {
    response(operation, &error_message(operation, code))
}

/// The answer's message that brings the calendar's one event whole.
fn event_whole() -> String {
    "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
     <m:Items><t:CalendarItem><t:ItemId Id=\"ev-1\" ChangeKey=\"AQ==\"/><t:Subject>Summer break</t:Subject>\
     <t:Start>2026-07-01T08:00:00Z</t:Start><t:End>2026-07-01T09:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType>\
     <t:UID>uid-1</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>"
        .into()
}

impl HttpExchange for PublicServer {
    fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        self.asked.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(body.clone());
        let field = |name: &str| request.field(name).unwrap_or_default().to_owned();
        self.optional.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(request.is_optional());
        self.sent.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push((
            request.url().to_owned(),
            body.clone(),
            field("X-AnchorMailbox"),
            field("X-PublicFolderMailbox"),
        ));
        if self.routing && self.replica_auth && body.contains("0x6698") {
            // (The replica lookup is the one request the routed hierarchy answers; the account's
            // own EWS reads keep going through.)
            return std::future::ready(Ok(HttpResponse::new(401, Vec::new())));
        }
        if self.routing && self.replica_line && body.contains("0x6698") {
            return std::future::ready(Ok(HttpResponse::new(403, Vec::new())));
        }
        if self.routing && self.replica_tls && body.contains("0x6698") {
            return std::future::ready(Err(crate::TransportError::Tls));
        }
        if self.routing
            && let Some(answer) = routing_answer(&body)
        {
            return std::future::ready(Ok(HttpResponse::new(200, answer.into_bytes())));
        }
        let find_folder = body.contains("<m:FindFolder");
        let find_item = body.contains("<m:FindItem");
        let answer = if find_folder && self.denied_child_page && body.contains("Id=\"pf-team\"") {
            // (The branch answers one page of its children and won't have anything to do with
            // the next.)
            let n = self.asked().iter().filter(|b| b.contains("<m:FindFolder") && b.contains("Id=\"pf-team\"")).count();
            if n <= 1 {
                Some(folders_raw(&folder("pf-holidays", "Holidays", "IPF.Appointment", 0), 2, false))
            } else {
                Some(refused("FindFolder", "ErrorAccessDenied"))
            }
        } else if find_folder && self.endless && (body.contains("publicfoldersroot") || body.contains("Id=\"pf-")) {
            let n = self.asked().len();
            Some(folders(&folder(&format!("pf-{n}"), &format!("Level {n}"), "IPF.Appointment", 1)))
        } else if find_folder && self.empty_page && body.contains("publicfoldersroot") {
            // (A page with nothing on it that doesn't say it's the last one.)
            Some(folders_raw("", 999_999, false))
        } else if find_folder
            && self.busy
            && (body.contains("publicfoldersroot") || body.contains("Id=\"pf-"))
            && self.asked().iter().filter(|b| b.contains("<m:FindFolder") && (b.contains("publicfoldersroot") || b.contains("Id=\"pf-"))).count() % 2
                == 0
        {
            Some(refused("FindFolder", "ErrorServerBusy"))
        } else if find_folder && self.old_at_cap && body.contains("publicfoldersroot") && self.listed_public() == 200 {
            Some(format!(
                "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"{}\"><s:Body><s:Fault><faultcode>a:ErrorInvalidServerVersion</faultcode><faultstring>No.</faultstring>\
                 <detail><e:ResponseCode xmlns:e=\"{}\">ErrorInvalidServerVersion</e:ResponseCode></detail></s:Fault></s:Body></s:Envelope>",
                crate::soap::SOAP,
                crate::soap::ERRORS
            ))
        } else if find_folder && self.busy_at_cap && body.contains("publicfoldersroot") && self.listed_public() == 1 {
            Some(folders_raw(&folder("pf-early", "Early", "IPF.Appointment", 0), 999_999, false))
        } else if find_folder && self.busy_at_cap && body.contains("publicfoldersroot") && (197..=200).contains(&self.listed_public()) {
            Some(refused("FindFolder", "ErrorServerBusy"))
        } else if find_folder
            && self.deny_contact_root
            && body.contains("Id=\"msgfolderroot\"")
            && self.asked().iter().any(|earlier| earlier.contains("<m:FindItem") && earlier.contains("Id=\"pf-m-0\""))
        {
            // (The second inventory, made once the picked books have had their turn: the server
            // turns the mailbox listing away.)
            Some(refused("FindFolder", "ErrorAccessDenied"))
        } else if find_item
            && ((self.deny_book && body.contains("Id=\"pf-m-0\""))
                || (self.deny_calendar && body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"")))
        {
            Some(refused("FindItem", "ErrorAccessDenied"))
        } else if find_item && self.silent_page && body.contains("Id=\"pf-silent\"") {
            // (A success that lists nothing and counts nothing: not the server's word that
            // the book is empty (#1270 review round 32).)
            Some(response(
                "FindItem",
                "<m:FindItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                 <m:RootFolder IncludesLastItemInRange=\"true\"/></m:FindItemResponseMessage>",
            ))
        } else if find_item && self.stale_reuse && body.contains("Id=\"pf-stale\"") && !body.contains("<m:CalendarView") {
            // (The plain list, id and version only.)
            Some(items("<t:CalendarItem><t:ItemId Id=\"ev-s\" ChangeKey=\"K1\"/></t:CalendarItem>"))
        } else if find_item && self.stale_reuse && body.contains("<m:CalendarView") && body.contains("Id=\"pf-stale\"") {
            // (The first view page isn't the last and names the item at its old version; the
            // first half-window after it names it at a newer one — an edit between the reads.)
            let views = self.asked().iter().filter(|b| b.contains("<m:CalendarView") && b.contains("Id=\"pf-stale\"")).count();
            let page = |key: &str| {
                format!(
                    "<t:CalendarItem><t:ItemId Id=\"ev-s\" ChangeKey=\"{key}\"/><t:Start>2026-07-01T08:00:00Z</t:Start>\
                     <t:End>2026-07-01T09:00:00Z</t:End></t:CalendarItem>"
                )
            };
            if views == 1 {
                Some(items_raw(&page("K1"), 1, false))
            } else if views == 2 {
                Some(items_raw(&page("K2"), 1, true))
            } else {
                Some(items_raw("", 0, true))
            }
        } else if body.contains("<m:GetItem") && self.stale_reuse && body.contains("Id=\"ev-s\"") {
            // (The first read finds the old version, the second — after the newer listing — the
            // edited one.)
            let n = self.asked().iter().filter(|b| b.contains("<m:GetItem") && b.contains("Id=\"ev-s\"")).count();
            let key = if n <= 1 { "K1" } else { "K2" };
            Some(response(
                "GetItem",
                &format!(
                    "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:Items><t:CalendarItem><t:ItemId Id=\"ev-s\" ChangeKey=\"{key}\"/><t:Subject>Stand</t:Subject>\
                     <t:Start>2026-07-01T08:00:00Z</t:Start><t:End>2026-07-01T09:00:00Z</t:End>\
                     <t:CalendarItemType>Single</t:CalendarItemType><t:UID>uid-s</t:UID></t:CalendarItem></m:Items>\
                     </m:GetItemResponseMessage>"
                ),
            ))
        } else if find_item && self.shifted_book && body.contains("Id=\"pf-shift\"") {
            // (Three to a page, six named in all: the second page, after the shift, names its
            // first two entries again from the first page and brings one new one.)
            let n = self.asked().iter().filter(|b| b.contains("<m:FindItem") && b.contains("Id=\"pf-shift\"")).count();
            if n <= 1 {
                Some(items_raw(
                    "<t:Contact><t:ItemId Id=\"c-s-a\" ChangeKey=\"AQ==\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-s-b\" ChangeKey=\"AQ==\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-s-c\" ChangeKey=\"AQ==\"/></t:Contact>",
                    6,
                    false,
                ))
            } else {
                Some(items_raw(
                    "<t:Contact><t:ItemId Id=\"c-s-b\" ChangeKey=\"AQ==\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-s-c\" ChangeKey=\"AQ==\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-s-d\" ChangeKey=\"AQ==\"/></t:Contact>",
                    6,
                    true,
                ))
            }
        } else if body.contains("<m:GetItem") && self.shifted_book && body.contains("Id=\"c-s-") {
            let names: Vec<&str> = ["a", "b", "c", "d"].into_iter().filter(|k| body.contains(&format!("Id=\"c-s-{k}\""))).collect();
            let xml: Vec<String> = names
                .iter()
                .map(|k| format!("<t:Contact><t:ItemId Id=\"c-s-{k}\" ChangeKey=\"AQ==\"/><t:DisplayName>Shifty {k}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if find_item && self.reshuffled_mid && body.contains("Id=\"pf-mid\"") {
            // (Three to a page, five named in all: the second page leads with the first one's
            // last entry as a steady listing would, and names another of its entries again
            // further down - the order moved behind the intact seam.)
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            if off == 0 {
                Some(items_raw(
                    "<t:Contact><t:ItemId Id=\"c-m-a\" ChangeKey=\"AQ==\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-m-b\" ChangeKey=\"AQ==\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-m-c\" ChangeKey=\"AQ==\"/></t:Contact>",
                    5,
                    false,
                ))
            } else {
                Some(items_raw(
                    "<t:Contact><t:ItemId Id=\"c-m-c\" ChangeKey=\"AQ==\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-m-b\" ChangeKey=\"AQ==\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-m-e\" ChangeKey=\"AQ==\"/></t:Contact>",
                    5,
                    true,
                ))
            }
        } else if body.contains("<m:GetItem") && self.reshuffled_mid && body.contains("Id=\"c-m-") {
            let names: Vec<&str> = ["a", "b", "c", "e"].into_iter().filter(|k| body.contains(&format!("Id=\"c-m-{k}\""))).collect();
            let xml: Vec<String> = names
                .iter()
                .map(|k| format!("<t:Contact><t:ItemId Id=\"c-m-{k}\" ChangeKey=\"AQ==\"/><t:DisplayName>Middle {k}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if body.contains("<m:GetItem") && self.batch_two_pages && body.contains("Id=\"c-b2-") {
            let ids: Vec<String> =
                body.split("Id=\"c-b2-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-b2-{n}\" ChangeKey=\"K1\"/><t:DisplayName>Batchy {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if body.contains("<m:GetItem") && self.fallback_share && body.contains("Id=\"c-x-") {
            let ids: Vec<String> =
                body.split("Id=\"c-x-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            if ids.len() > 1 {
                // (The batch's answer is one the reader won't take: the read falls back to one
                // at a time.)
                Some("<broken".to_owned())
            } else {
                let n = ids.first().map(String::as_str).unwrap_or("?");
                Some(contacts_whole(&[format!(
                    "<t:Contact><t:ItemId Id=\"c-x-{n}\" ChangeKey=\"K1\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"
                )]))
            }
        } else if find_item && self.stalled_book && body.contains("Id=\"pf-stall\"") {
            // (A page that lists nothing and never says it is the last: the walk can't advance.)
            Some(items_raw("", 0, false))
        } else if find_item && self.own_shift && body.contains("Id=\"o-shift\"") {
            // (The own book, three to a page: the second page shifts back past the seam and
            // names o-1 and o-2 again, o-2 at a newer version.)
            let off: u32 = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
            if off == 0 {
                let page: String = (0..3).map(|i| format!("<t:Contact><t:ItemId Id=\"o-{i}\" ChangeKey=\"K1\"/></t:Contact>")).collect();
                Some(items_raw(&page, 4, false))
            } else {
                let page = "<t:Contact><t:ItemId Id=\"o-1\" ChangeKey=\"K1\"/></t:Contact>\
                            <t:Contact><t:ItemId Id=\"o-2\" ChangeKey=\"K2\"/></t:Contact>\
                            <t:Contact><t:ItemId Id=\"o-3\" ChangeKey=\"K1\"/></t:Contact>";
                Some(items_raw(page, 4, true))
            }
        } else if find_item && self.shifted_cap && body.contains("Id=\"pf-cap\"") {
            // (Forty-five pages of five hundred: the same 499 entries on each and one new at
            // the end - every page shifts back and names the earlier ones again. Five hundred
            // forty-four distinct ids, far under the listing cap of twenty thousand.)
            let off: u32 = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
            let page_no = off / 499;
            let mut page: String = (0..499).map(|i| format!("<t:Contact><t:ItemId Id=\"c-{i}\" ChangeKey=\"K1\"/></t:Contact>")).collect();
            page.push_str(&format!("<t:Contact><t:ItemId Id=\"new-{page_no}\" ChangeKey=\"K1\"/></t:Contact>"));
            Some(items_raw(&page, 544, page_no >= 44))
        } else if body.contains("<m:GetItem") && self.turned_tight && body.contains("Id=\"ev-u\"") {
            // (The view's batch: the new appointment, and the turned one as a single.)
            Some(response(
                "GetItem",
                "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                 <m:Items><t:CalendarItem><t:ItemId Id=\"ev-u\" ChangeKey=\"K1\"/><t:Subject>Phone</t:Subject>\
                 <t:Start>2026-07-02T08:00:00Z</t:Start><t:End>2026-07-02T09:00:00Z</t:End>\
                 <t:CalendarItemType>Single</t:CalendarItemType><t:UID>uid-u</t:UID></t:CalendarItem></m:Items>\
                 </m:GetItemResponseMessage>\
                 <m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                 <m:Items><t:CalendarItem><t:ItemId Id=\"ev-t\" ChangeKey=\"K2\"/><t:Subject>Stand</t:Subject>\
                 <t:Start>2026-07-01T08:00:00Z</t:Start><t:End>2026-07-01T09:00:00Z</t:End>\
                 <t:CalendarItemType>Single</t:CalendarItemType><t:UID>uid-t</t:UID></t:CalendarItem></m:Items>\
                 </m:GetItemResponseMessage>",
            ))
        } else if find_item && self.turned_tight && body.contains("<m:CalendarView") && body.contains("Id=\"pf-turn\"") {
            Some(items(
                "<t:CalendarItem><t:ItemId Id=\"ev-u\" ChangeKey=\"K1\"/><t:Start>2026-07-02T08:00:00Z</t:Start>\
                 <t:End>2026-07-02T09:00:00Z</t:End></t:CalendarItem>\
                 <t:CalendarItem><t:ItemId Id=\"ev-t\" ChangeKey=\"K2\"/><t:Start>2026-07-01T08:00:00Z</t:Start>\
                 <t:End>2026-07-01T09:00:00Z</t:End></t:CalendarItem>",
            ))
        } else if body.contains("<m:GetItem") && self.turned_big && body.contains("Id=\"ev-t\"") {
            // (The first read finds the series; every read after finds the same id as a single
            // so big that its copy fails the byte budget. Whether the master that stepped aside
            // comes back then depends on the room's capacity, not on its stop flag - and the
            // run's re-read, which meets the same oversize answer, may not settle the download
            // whole over it.)
            let n = self.asked().iter().filter(|b| b.contains("<m:GetItem") && b.contains("Id=\"ev-t\"")).count();
            if n <= 1 {
                Some(response(
                    "GetItem",
                    "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:Items><t:CalendarItem><t:ItemId Id=\"ev-t\" ChangeKey=\"K1\"/><t:Subject>Stand</t:Subject>\
                     <t:Start>2026-06-01T08:00:00Z</t:Start><t:End>2026-06-01T09:00:00Z</t:End>\
                     <t:CalendarItemType>RecurringMaster</t:CalendarItemType><t:UID>uid-t</t:UID>\
                     <t:Recurrence><t:DailyRecurrence><t:Interval>1</t:Interval><t:DaysOfWeek>Monday</t:DaysOfWeek></t:DailyRecurrence>\
                     <t:NoEndRecurrence><t:StartDate>2026-06-01T00:00:00Z</t:StartDate></t:NoEndRecurrence></t:Recurrence>\
                     </t:CalendarItem></m:Items></m:GetItemResponseMessage>",
                ))
            } else {
                let big = "S".repeat(10_000);
                Some(response(
                    "GetItem",
                    &format!(
                        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                         <m:Items><t:CalendarItem><t:ItemId Id=\"ev-t\" ChangeKey=\"K2\"/><t:Subject>Stand</t:Subject>\
                         <t:Start>2026-07-01T08:00:00Z</t:Start><t:End>2026-07-01T09:00:00Z</t:End>\
                         <t:CalendarItemType>Single</t:CalendarItemType><t:UID>uid-t</t:UID>\
                         <t:Body BodyType=\"Text\">{big}</t:Body></t:CalendarItem></m:Items>\
                         </m:GetItemResponseMessage>"
                    ),
                ))
            }
        } else if find_item && self.turned_single && body.contains("Id=\"pf-turn\"") && !body.contains("<m:CalendarView") {
            // (The plain list, id and version only.)
            Some(items("<t:CalendarItem><t:ItemId Id=\"ev-t\" ChangeKey=\"K1\"/></t:CalendarItem>"))
        } else if find_item && self.turned_single && body.contains("<m:CalendarView") && body.contains("Id=\"pf-turn\"") {
            // (The view lists it as a plain appointment at a newer version: the rule is gone.)
            Some(items(
                "<t:CalendarItem><t:ItemId Id=\"ev-t\" ChangeKey=\"K2\"/><t:Start>2026-07-01T08:00:00Z</t:Start>\
                 <t:End>2026-07-01T09:00:00Z</t:End></t:CalendarItem>",
            ))
        } else if body.contains("<m:GetItem") && self.turned_single && body.contains("Id=\"ev-t\"") {
            // (The first read finds the series; the second finds it turned to a single; a
            // third - a re-read in the same run, after the turn was noticed - still answers the
            // master, so only the run's own accounting may settle which face stands.)
            let n = self.asked().iter().filter(|b| b.contains("<m:GetItem") && b.contains("Id=\"ev-t\"")).count();
            if n != 2 {
                Some(response(
                    "GetItem",
                    "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:Items><t:CalendarItem><t:ItemId Id=\"ev-t\" ChangeKey=\"K1\"/><t:Subject>Stand</t:Subject>\
                     <t:Start>2026-06-01T08:00:00Z</t:Start><t:End>2026-06-01T09:00:00Z</t:End>\
                     <t:CalendarItemType>RecurringMaster</t:CalendarItemType><t:UID>uid-t</t:UID>\
                     <t:Recurrence><t:DailyRecurrence><t:Interval>1</t:Interval><t:DaysOfWeek>Monday</t:DaysOfWeek></t:DailyRecurrence>\
                     <t:NoEndRecurrence><t:StartDate>2026-06-01T00:00:00Z</t:StartDate></t:NoEndRecurrence></t:Recurrence>\
                     </t:CalendarItem></m:Items></m:GetItemResponseMessage>",
                ))
            } else {
                Some(response(
                    "GetItem",
                    "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:Items><t:CalendarItem><t:ItemId Id=\"ev-t\" ChangeKey=\"K2\"/><t:Subject>Stand</t:Subject>\
                     <t:Start>2026-07-01T08:00:00Z</t:Start><t:End>2026-07-01T09:00:00Z</t:End>\
                     <t:CalendarItemType>Single</t:CalendarItemType><t:UID>uid-t</t:UID></t:CalendarItem></m:Items>\
                     </m:GetItemResponseMessage>",
                ))
            }
        } else if body.contains("<m:GetItem") && self.wrong_item && body.contains("Id=\"ev-1\"") {
            // (The answer's response place brings another item than was asked.)
            Some(response("GetItem", &event_whole().replace("Id=\"ev-1\"", "Id=\"ev-x\"")))
        } else if body.contains("<m:GetFolder")
            && self.moved_default
            && body.contains("Id=\"contacts\"")
            && self.asked().iter().filter(|earlier| earlier.contains("<m:GetFolder") && earlier.contains("Id=\"contacts\"")).count() > 1
        {
            // (The name now stands for another folder: `pf-main2` answers where the stand-in's
            // own contacts folder did.)
            Some(response(
                "GetFolder",
                "<m:GetFolderResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Folders>\
                 <t:Folder><t:FolderId Id=\"pf-main2\" ChangeKey=\"AQAAAA==\"/><t:DisplayName>Contacts</t:DisplayName><t:TotalCount>0</t:TotalCount>\
                 <t:ChildFolderCount>0</t:ChildFolderCount><t:UnreadCount>0</t:UnreadCount><t:FolderClass>IPF.Contact</t:FolderClass>\
                 <t:EffectiveRights><t:Read>true</t:Read><t:Modify>true</t:Modify></t:EffectiveRights></t:Folder></m:Folders>\
                 </m:GetFolderResponseMessage>",
            ))
        } else if find_folder
            && self.moved_default
            && body.contains("Id=\"msgfolderroot\"")
            && self.asked().iter().any(|earlier| earlier.contains("<m:FindItem") && earlier.contains("Id=\"pf-m-0\""))
        {
            Some(folders_raw(&folder("pf-main2", "Contacts", "IPF.Contact", 0), 1, true))
        } else if find_item && self.moved_default && body.contains("Id=\"pf-main2\"") {
            Some(items_raw("<t:Contact><t:ItemId Id=\"c-z-1\" ChangeKey=\"AQ==\"/></t:Contact>", 1, true))
        } else if body.contains("<m:GetItem") && self.moved_default && body.contains("Id=\"c-z-") {
            Some(contacts_whole(&[
                "<t:Contact><t:ItemId Id=\"c-z-1\" ChangeKey=\"AQ==\"/><t:DisplayName>Stranger</t:DisplayName></t:Contact>".to_owned()
            ]))
        } else if find_folder && self.own_books && body.contains("Id=\"msgfolderroot\"") {
            // (Two hundred fifty own books, each empty: the folder cap of one run's lists is full.)
            // (With `late_book` one named book makes way for `pf-late` once the own contacts have
            // been read: each inventory then fits a listing on its own, and only the two together
            // are over the cap — a reader that dropped the first and capped the second alone
            // would still call the whole thing whole (#1365 review).)
            let late = self.late_book && self.asked().iter().any(|earlier| earlier.contains("Id=\"c-w-"));
            // (With `late_book` or `late_same` the first inventory fits the places a picked book
            // leaves — 248 named books and the default are the 249 of them — so the first pass
            // holds a whole inventory for the continuation to extend: the second one names two
            // books the first lacks, and the two together are 251 (#1270 review).)
            let count = if self.late_book || self.late_same { 248 } else { 250 };
            let named = if late { count - 2 } else { count };
            let mut many: String = (0..named).map(|i| folder(&format!("pf-o-{i}"), &format!("Own book {i}"), "IPF.Contact", 0)).collect();
            if late {
                many.push_str(&folder("pf-late", "Late book", "IPF.Contact", 0));
                many.push_str(&folder("pf-late-2", "Second late book", "IPF.Contact", 0));
            }
            Some(folders_raw(&many, count, true))
        } else if find_folder
            && self.late_book
            && body.contains("Id=\"msgfolderroot\"")
            && self.asked().iter().any(|earlier| earlier.contains("Id=\"pf-m-0\""))
        {
            Some(folders_raw(&folder("pf-late", "Late book", "IPF.Contact", 0), 1, true))
        } else if find_item && self.own_books && body.contains("Id=\"pf-o-") {
            Some(items_raw("", 0, true))
        } else if find_folder && self.wide && (body.contains("publicfoldersroot") || body.contains("Id=\"pf-")) {
            // (Full pages of two hundred folders, each holding another, on every page, without end.)
            let n = self.asked().len();
            let many: String = (0..200).map(|i| folder(&format!("pf-{n}-{i}"), &format!("Cal {n}-{i}"), "IPF.Appointment", 1)).collect();
            Some(response(
                "FindFolder",
                &format!(
                    "<m:FindFolderResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:RootFolder IndexedPagingOffset=\"0\" TotalItemsInView=\"999999\" IncludesLastItemInRange=\"false\"><t:Folders>{many}</t:Folders></m:RootFolder>\
                     </m:FindFolderResponseMessage>"
                ),
            ))
        } else if find_folder && self.junk_forever && (body.contains("publicfoldersroot") || body.contains("Id=\"pf-")) {
            let junk = "<t:Folder><t:DisplayName>?</t:DisplayName></t:Folder>".repeat(200);
            Some(response(
                "FindFolder",
                &format!(
                    "<m:FindFolderResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:RootFolder IndexedPagingOffset=\"0\" TotalItemsInView=\"999999\" IncludesLastItemInRange=\"false\"><t:Folders>{junk}</t:Folders></m:RootFolder>\
                     </m:FindFolderResponseMessage>"
                ),
            ))
        } else if find_folder && self.full && body.contains("msgfolderroot") {
            // (The mailbox holds 100 calendars, the main one with them: the list is full before the
            // public one is asked for, and the deep search of the mailbox finds them all at once.)
            let many: String = (0..99).map(|i| folder(&format!("own-{i}"), &format!("Own {i}"), "IPF.Appointment", 0)).collect();
            Some(folders_raw(&many, 99, true))
        } else if find_folder && self.empty_promises_more && body.contains("publicfoldersroot") {
            // (A view of nine, ended at once, empty: the folders it counts stand behind a page
            // that brought nothing.)
            Some(folders_raw("", 9, true))
        } else if find_folder && self.full_promises_more && body.contains("publicfoldersroot") {
            // (A view of two, ended at once, with one folder in its page: the folder it counts
            // beyond its reach stays unseen — a page that ends the view while counting more
            // than it brought isn't the whole tree (#1270 review).)
            Some(folders_raw(&folder("pf-over", "Over", "IPF.Appointment", 0), 2, true))
        } else if find_folder && self.cap_full && body.contains("publicfoldersroot") {
            // (301 calendar folders over two pages: one more than a listing keeps. The page is a
            // slice of the fixed set at the asked offset: a walk that steps to a wrong offset
            // sees the folders around it shift, not a fresh block that fills the listing the
            // same way (#1365 review).)
            let off: usize = body
                .split("Offset=\"")
                .nth(1)
                .and_then(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok())
                .unwrap_or(0);
            let end = off.saturating_add(200).min(301);
            let many: String = (off..end).map(|i| folder(&format!("pf-cap-{i}"), &format!("Cal {i}"), "IPF.Appointment", 0)).collect();
            Some(folders_raw(&many, 301, end >= 301))
        } else if find_folder && self.deep_whole && (body.contains("publicfoldersroot") || body.contains("Id=\"pf-w-")) {
            // (One chain down to the last level, where the folder is a calendar without children.)
            if body.contains("publicfoldersroot") {
                Some(folders(&folder("pf-w-1", "One", "IPF.Note", 1)))
            } else {
                let n: usize = body
                    .split("Id=\"pf-w-")
                    .nth(1)
                    .and_then(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok())
                    .unwrap_or(99);
                if n >= 7 {
                    Some(folders(&folder("pf-deep-cal", "Deep calendar", "IPF.Appointment", 0)))
                } else {
                    Some(folders(&folder(&format!("pf-w-{}", n + 1), &format!("Level {}", n + 1), "IPF.Note", 1)))
                }
            }
        } else if find_folder && self.junk_pages && body.contains("publicfoldersroot") && body.contains("Offset=\"0\"") {
            // (The first page lists three entries that carry no folder id at all — nothing here can
            // be read, yet they are a page, and the walk must step over them.)
            let junk = "<t:Folder><t:DisplayName>?</t:DisplayName></t:Folder>".repeat(3);
            Some(response(
                "FindFolder",
                &format!(
                    "<m:FindFolderResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:RootFolder IndexedPagingOffset=\"0\" TotalItemsInView=\"99\" IncludesLastItemInRange=\"false\"><t:Folders>{junk}</t:Folders></m:RootFolder>\
                     </m:FindFolderResponseMessage>"
                ),
            ))
        } else if find_folder && self.junk_last && body.contains("publicfoldersroot") {
            // (The only page is the last, and its single entry carries no folder id: the walk
            // ends having read nothing it could keep.)
            Some(folders_raw("<t:Folder><t:DisplayName>?</t:DisplayName></t:Folder>", 1, true))
        } else if find_folder && self.junk_pages && body.contains("publicfoldersroot") {
            // (After the junk page the walk must step to exactly offset 3 — three entries were
            // listed, whoever they were. Any other offset steps over entries a server may have
            // shifted up, so it gets an empty last page here and the test sees the loss
            // (#1365 review).)
            if body.contains("Offset=\"3\"") {
                Some(folders(&(folder("pf-team", "Team", "IPF.Note", 2) + &folder("pf-phones", "Phone list", "IPF.Contact", 0))))
            } else {
                Some(folders_raw("", 0, true))
            }
        } else if find_folder && body.contains("publicfoldersroot") {
            Some(folders(&(folder("pf-team", "Team", "IPF.Note", 2) + &folder("pf-phones", "Phone list", "IPF.Contact", 0))))
        } else if find_folder && body.contains("Id=\"pf-team\"") {
            Some(folders(&(folder("pf-holidays", "Holidays", "IPF.Appointment", 0) + &folder("pf-archive", "Archive", "IPF.Note", 1))))
        } else if find_folder && body.contains("Id=\"pf-archive\"") {
            Some(refused("FindFolder", "ErrorAccessDenied"))
        } else if find_item && !body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
            // (A list says only which items there are; each comes whole with `GetItem` below.)
            Some(items("<t:CalendarItem><t:ItemId Id=\"ev-1\" ChangeKey=\"AQ==\"/></t:CalendarItem>"))
        } else if find_item && body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
            Some(items(
                "<t:CalendarItem><t:ItemId Id=\"ev-1\" ChangeKey=\"AQ==\"/><t:Start>2026-07-01T08:00:00Z</t:Start>\
                 <t:End>2026-07-01T09:00:00Z</t:End></t:CalendarItem>",
            ))
        } else if body.contains("<m:GetItem") && body.contains("Id=\"s-gone\"") {
            // (The batch reads the listed event and asks the known series by name: the server has
            // it no longer and says so. Asked on its own — as a mixed batch's error row is after
            // round 21 — it says so with the one row that stands for that id alone.)
            let answer = if body.contains("Id=\"ev-1\"") {
                event_whole() + &error_message("GetItem", "ErrorItemNotFound")
            } else {
                error_message("GetItem", "ErrorItemNotFound")
            };
            Some(response("GetItem", &answer))
        } else if body.contains("<m:GetItem") && body.contains("Id=\"ev-1\"") {
            Some(response("GetItem", &event_whole()))
        } else if find_item && self.shares && body.contains("Id=\"pf-big\"") {
            // (A book fuller than one share of the run's room — six hundred contacts.)
            let many: String = (0..600).map(|i| format!("<t:Contact><t:ItemId Id=\"c-b-{i}\" ChangeKey=\"AQ==\"/></t:Contact>")).collect();
            Some(items_raw(&many, 600, true))
        } else if find_item && self.shares && body.contains("Id=\"pf-small\"") {
            Some(items_raw(
                "<t:Contact><t:ItemId Id=\"c-s-1\" ChangeKey=\"AQ==\"/></t:Contact><t:Contact><t:ItemId Id=\"c-s-2\" ChangeKey=\"AQ==\"/></t:Contact>",
                2,
                true,
            ))
        } else if find_item && self.shares && body.contains("Id=\"pf-m-") {
            Some(items_raw("", 0, true))
        } else if find_item && self.fat && body.contains("Id=\"pf-fat") {
            // (Two hundred contacts with full-length notes each: their bytes overrun one share
            // of the run's room long before their count does. With `reorder`, the second listing
            // hands them out in another order, as a server that keeps none is free to; with
            // `gone`, the second listing lacks c-f-5, deleted between the passes.)
            let second = {
                let mut n = self.listings.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                *n += 1;
                *n > 1
            };
            let order: Vec<usize> = if second && self.reorder {
                (30..200).chain(0..30).collect()
            } else if second && self.gone {
                (0..200).filter(|i| *i != 5).collect()
            } else {
                (0..200).collect()
            };
            let many: String = order.iter().map(|i| format!("<t:Contact><t:ItemId Id=\"c-f-{i}\" ChangeKey=\"AQ==\"/></t:Contact>")).collect();
            Some(items_raw(&many, order.len() as u32, true))
        } else if find_item && self.many && body.contains("Id=\"pf-many") {
            // (A large book listed 512 to a page, as a server pages: 6500 contacts in pf-many1,
            // 3400 in pf-many2.)
            let one = body.contains("Id=\"pf-many1\"");
            let total: usize = if one { 6500 } else { 3400 };
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            let end = off.saturating_add(512).min(total);
            let page: String = (off..end)
                .map(|i| format!("<t:Contact><t:ItemId Id=\"c-m{}-{i}\" ChangeKey=\"AQ==\"/></t:Contact>", if one { 1 } else { 2 }))
                .collect();
            Some(items_raw(&page, total as u32, end >= total))
        } else if find_item && self.split_held && body.contains("Id=\"pf-split\"") {
            // (One page, two `Items` containers: the walk reads one and can't tell which — the
            // book can't be taken as whole however the count reads.)
            Some(response(
                "FindItem",
                &format!(
                    "<m:FindItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                         <m:RootFolder TotalItemsInView=\"2\" IncludesLastItemInRange=\"true\"><t:Items>{}{}</t:Items><t:Items><t:Contact><t:ItemId Id=\"c-q-hidden\" ChangeKey=\"AQ==\"/></t:Contact></t:Items></m:RootFolder>\
                         </m:FindItemResponseMessage>",
                    "<t:Contact><t:ItemId Id=\"c-q-0\" ChangeKey=\"AQ==\"/></t:Contact>",
                    "<t:Contact><t:ItemId Id=\"c-q-1\" ChangeKey=\"AQ==\"/></t:Contact>",
                ),
            ))
        } else if body.contains("<m:GetItem") && self.split_held && body.contains("Id=\"c-q-") {
            let alive: Vec<String> = ["c-q-0", "c-q-1"]
                .into_iter()
                .filter(|id| body.contains(&format!("Id=\"{id}\"")))
                .map(|id| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {id}</t:DisplayName></t:Contact>"))
                .collect();
            let mut rows: String = alive
                .iter()
                .map(|c| format!("<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items>{c}</m:Items></m:GetItemResponseMessage>"))
                .collect();
            if body.contains("Id=\"c-q-held\"") {
                rows.push_str(r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#);
            }
            Some(response("GetItem", &rows))
        } else if find_item && self.tail_confirm && (body.contains("Id=\"pf-ta\"") || body.contains("Id=\"pf-tb\"")) {
            // (Six thousand contacts each: together more than one run may hold, so both books
            // wait for room they never get (#1270 review round 35).)
            let a = body.contains("Id=\"pf-ta\"");
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            let end = off.saturating_add(512).min(6_000);
            let page: String = (off..end)
                .map(|i| format!("<t:Contact><t:ItemId Id=\"c-r{}-{i}\" ChangeKey=\"AQ==\"/></t:Contact>", if a { 'a' } else { 'b' }))
                .collect();
            Some(items_raw(&page, 6_000, end >= 6_000))
        } else if body.contains("<m:GetItem") && self.tail_confirm && body.contains("Id=\"c-r") {
            let ids: Vec<String> = body
                .split("Id=\"c-r")
                .skip(1)
                .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
                .collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-r{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if body.contains("<m:GetItem") && self.tail_confirm && body.contains("Id=\"c-z-gone\"") {
            Some(refused("GetItem", "ErrorItemNotFound"))
        } else if find_item && self.shift && body.contains("Id=\"pf-shift\"") {
            // (Ten contacts on the first page; every later page comes back empty: an item went
            // between the two requests, so the second page can't lead with the first one's
            // last.)
            let off: u32 = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            if off == 0 {
                let page: String = (0..10).map(|i| format!("<t:Contact><t:ItemId Id=\"c-sh-{i}\" ChangeKey=\"AQ==\"/></t:Contact>")).collect();
                Some(items_raw(&page, 10, false))
            } else {
                Some(items_raw("", 9, true))
            }
        } else if body.contains("<m:GetItem") && self.shift && body.contains("Id=\"c-sh") {
            let ids: Vec<String> =
                body.split("Id=\"c-sh-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-sh-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if find_item && self.own_big > 0 && !body.contains("Id=\"pf-") && !body.contains("000100") {
            // (The account's own contacts book, listed 512 to a page: the run's own reads, so the
            // continuation after the public turn has something to come back to. The calendar
            // folder — this stand-in's id carries 000100 — keeps its own answers (#1270 review).)
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            let end = off.saturating_add(512).min(self.own_big);
            // (With `reorder`, the listing after the public turn comes back to front.)
            let after_turn = self.asked().iter().any(|earlier| earlier.contains("Id=\"pf-m-0\""));
            let turned = self.reorder && after_turn;
            // (With `own_gone`, the listing after the public turn leaves the last contact out —
            // the server deleted it — and counts one fewer (#1270 review).)
            let gone = self.own_gone && after_turn;
            let page: String = (off..end)
                .map(|i| if turned { self.own_big - 1 - i } else { i })
                .filter(|i| !(gone && *i + 1 == self.own_big))
                .map(|i| format!("<t:Contact><t:ItemId Id=\"c-w-{i}\" ChangeKey=\"AQ==\"/></t:Contact>"))
                .collect();
            Some(items_raw(&page, self.own_big.saturating_sub(usize::from(gone)) as u32, end >= self.own_big))
        } else if body.contains("<m:GetItem") && self.own_big > 0 && body.contains("Id=\"c-w-") {
            let ids: Vec<String> =
                body.split("Id=\"c-w-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            // (After the public turn the deleted one is no longer there: asked for — alone, as
            // the continuation's confirmation asks — the server says as much.)
            let gone = self.own_gone && self.asked().iter().any(|earlier| earlier.contains("Id=\"pf-m-0\""));
            let xml: Vec<String> = ids
                .iter()
                .filter(|n| !(gone && n.parse::<usize>().ok() == Some(self.own_big - 1)))
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-w-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Own {n}</t:DisplayName></t:Contact>"))
                .collect();
            if xml.is_empty() { Some(refused("GetItem", "ErrorItemNotFound")) } else { Some(contacts_whole(&xml)) }
        } else if find_item && self.onepager && body.contains("Id=\"pf-one") {
            // (One entry to a page, three in all: every nonfinal page holds a single entry,
            // and each must move the walk on (#1270 review).)
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            let end = off.saturating_add(1).min(3);
            let page: String = (off..end).map(|i| format!("<t:Contact><t:ItemId Id=\"c-o-{i}\" ChangeKey=\"AQ==\"/></t:Contact>")).collect();
            Some(items_raw(&page, 3, end >= 3))
        } else if body.contains("<m:GetItem") && self.onepager && body.contains("Id=\"c-o-") {
            let ids: Vec<String> =
                body.split("Id=\"c-o-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-o-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Single {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if find_item && self.edge_group && body.contains("Id=\"pf-one") {
            // (Two pages over three entries with a distribution list at their seam: the step
            // back re-lists the group, so the second page leads with it and not with a
            // contact — only the raw page bounds match here (#1270 review). The seam page
            // stands at one offset only: a walk that steps elsewhere sees it vanish (#1365
            // review).)
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            if off == 0 {
                Some(items_raw(
                    "<t:Contact><t:ItemId Id=\"c-e-1\" ChangeKey=\"K1\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-e-2\" ChangeKey=\"K1\"/></t:Contact>\
                     <t:Grouped><t:ItemId Id=\"g-e-1\" ChangeKey=\"K1\"/></t:Grouped>",
                    3,
                    false,
                ))
            } else if off == 2 {
                Some(items_raw(
                    "<t:Grouped><t:ItemId Id=\"g-e-1\" ChangeKey=\"K1\"/></t:Grouped>\
                     <t:Contact><t:ItemId Id=\"c-e-3\" ChangeKey=\"K1\"/></t:Contact>",
                    3,
                    true,
                ))
            } else {
                Some(items_raw("", 3, true))
            }
        } else if body.contains("<m:GetItem") && self.edge_group && body.contains("Id=\"c-e-") {
            let ids: Vec<String> =
                body.split("Id=\"c-e-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-e-{n}\" ChangeKey=\"K1\"/><t:DisplayName>Edge {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if find_item && self.edge_groupless && body.contains("Id=\"pf-one") {
            // (The same seam as `edge_group`, only this distribution list carries no id: the
            // page after leads with an entry the walk can't name, so the boundary can't be
            // checked (#1270 review). As there, the seam page stands at one offset only.)
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            if off == 0 {
                Some(items_raw(
                    "<t:Contact><t:ItemId Id=\"c-g-1\" ChangeKey=\"K1\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-g-2\" ChangeKey=\"K1\"/></t:Contact>\
                     <t:Grouped><t:DisplayName>Sales team</t:DisplayName></t:Grouped>",
                    3,
                    false,
                ))
            } else if off == 2 {
                Some(items_raw(
                    "<t:Grouped><t:DisplayName>Sales team</t:DisplayName></t:Grouped>\
                     <t:Contact><t:ItemId Id=\"c-g-3\" ChangeKey=\"K1\"/></t:Contact>",
                    3,
                    true,
                ))
            } else {
                Some(items_raw("", 3, true))
            }
        } else if body.contains("<m:GetItem") && self.edge_groupless && body.contains("Id=\"c-g-") {
            let ids: Vec<String> =
                body.split("Id=\"c-g-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-g-{n}\" ChangeKey=\"K1\"/><t:DisplayName>Groupless {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if find_item && self.group_repeat && body.contains("Id=\"pf-one") {
            // (The `edge_group` seam again — only this time the second page leads with the
            // contact behind the group rather than with the group itself: the raw bounds
            // match, and the repeat one entry down shows the listing moved (#1270 review).)
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            if off == 0 {
                Some(items_raw(
                    "<t:Contact><t:ItemId Id=\"c-e-1\" ChangeKey=\"K1\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-e-2\" ChangeKey=\"K1\"/></t:Contact>\
                     <t:Grouped><t:ItemId Id=\"g-e-1\" ChangeKey=\"K1\"/></t:Grouped>",
                    3,
                    false,
                ))
            } else if off == 2 {
                Some(items_raw(
                    "<t:Grouped><t:ItemId Id=\"g-e-1\" ChangeKey=\"K1\"/></t:Grouped>\
                     <t:Contact><t:ItemId Id=\"c-e-2\" ChangeKey=\"K1\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-e-3\" ChangeKey=\"K1\"/></t:Contact>",
                    3,
                    true,
                ))
            } else {
                Some(items_raw("", 3, true))
            }
        } else if body.contains("<m:GetItem") && self.group_repeat && body.contains("Id=\"c-e-") {
            let ids: Vec<String> =
                body.split("Id=\"c-e-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-e-{n}\" ChangeKey=\"K1\"/><t:DisplayName>Repeat {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if find_item && self.held_dup && body.contains("Id=\"pf-d") {
            // (pf-d1's share runs out after 5000 of its 6001 contacts behind pf-d0's 3000, so
            // its retry listing is read over contacts it holds; listings after the first name
            // `c-d1-3` again as page two's second entry where `c-d1-513` stood — held, at the
            // version it holds, and so of no interest to the old checks (#1270 review).)
            let one = body.contains("Id=\"pf-d1");
            let total: usize = if one { 6_001 } else { 3_000 };
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            let second = if one {
                let mut n = self.listings.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if off == 0 {
                    *n += 1;
                }
                *n > 1
            } else {
                false
            };
            let end = off.saturating_add(512).min(total);
            let page: String = (off..end)
                .map(|i| {
                    let n = if second && i == 513 { 3 } else { i };
                    format!("<t:Contact><t:ItemId Id=\"c-d{}-{n}\" ChangeKey=\"AQ==\"/></t:Contact>", if one { 1 } else { 0 })
                })
                .collect();
            Some(items_raw(&page, total as u32, end >= total))
        } else if body.contains("<m:GetItem") && self.held_dup && body.contains("Id=\"c-d") {
            let ids: Vec<String> = body
                .split("Id=\"c-d")
                .skip(1)
                .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
                .collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-d{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if find_item && self.spent_count && body.contains("Id=\"pf-sp") {
            // (Two books whose first reads fill the run's room to the last contact: the room
            // stands spent before any retry round, and only the listing that costs no room can
            // read on — pf-sp2's listings after the first no longer name `c-sp2-5` (#1270
            // review).)
            let two = body.contains("Id=\"pf-sp2");
            let total: usize = 6_000;
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            let second = if two {
                let mut n = self.listings.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if off == 0 {
                    *n += 1;
                }
                *n > 1
            } else {
                false
            };
            let shown = if two && second { total - 1 } else { total };
            let end = off.saturating_add(512).min(shown);
            let page: String = (off..end)
                .map(|i| {
                    let n = if i < 5 { i } else { i + 1 };
                    let n = if two && second { n } else { i };
                    format!("<t:Contact><t:ItemId Id=\"c-sp{}-{n}\" ChangeKey=\"AQ==\"/></t:Contact>", if two { 2 } else { 1 })
                })
                .collect();
            Some(items_raw(&page, shown as u32, end >= shown))
        } else if find_item && self.total_lie && body.contains("Id=\"pf-lt") {
            // (Two books fill the room to the last contact; pf-lt2's listings after the first
            // are one terminal page that names a single entry while counting a listing of two:
            // the entry it didn't put in front of the walk is no evidence of what the book
            // holds, and nothing may leave the book or refund its place (#1270 review).)
            let two = body.contains("Id=\"pf-lt2");
            let total: usize = 6_000;
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            let second = if two {
                let mut n = self.listings.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if off == 0 {
                    *n += 1;
                }
                *n > 1
            } else {
                false
            };
            if two && second {
                let page = "<t:Contact><t:ItemId Id=\"c-lt2-1\" ChangeKey=\"AQ==\"/></t:Contact>";
                Some(items_raw(page, 2, true))
            } else {
                let end = off.saturating_add(512).min(total);
                let page: String = (off..end)
                    .map(|i| format!("<t:Contact><t:ItemId Id=\"c-lt{}-{i}\" ChangeKey=\"AQ==\"/></t:Contact>", if two { 2 } else { 1 }))
                    .collect();
                Some(items_raw(&page, total as u32, end >= total))
            }
        } else if body.contains("<m:GetItem") && self.total_lie && body.contains("Id=\"c-lt") {
            let ids: Vec<String> = body
                .split("Id=\"c-lt")
                .skip(1)
                .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
                .collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-lt{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if find_item && self.contradiction_stops && body.contains("Id=\"pf-ct") {
            // (One terminal page naming six contacts while counting the book at 999.)
            let page: String = (0..6).map(|i| format!("<t:Contact><t:ItemId Id=\"c-ct-{i}\" ChangeKey=\"AQ==\"/></t:Contact>")).collect();
            Some(items_raw(&page, 999, true))
        } else if body.contains("<m:GetItem") && self.contradiction_stops && body.contains("Id=\"c-ct") {
            let ids: Vec<String> =
                body.split("Id=\"c-ct-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-ct-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if find_item && self.total_small && body.contains("Id=\"pf-ts") {
            // (One terminal page naming three contacts while counting the book at two: a count
            // under the rows the walk reached says nothing of what the book holds (#1270
            // review).)
            let page: String = (1..=3).map(|i| format!("<t:Contact><t:ItemId Id=\"c-ts-{i}\" ChangeKey=\"AQ==\"/></t:Contact>")).collect();
            Some(items_raw(&page, 2, true))
        } else if body.contains("<m:GetItem") && self.total_small && body.contains("Id=\"c-ts") {
            let ids: Vec<String> =
                body.split("Id=\"c-ts-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-ts-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if find_item && self.seam_under && body.contains("Id=\"pf-su") {
            // (A group at the seam: the page after the step back leads with it again, so the
            // walk saw its rows twice while the raw seam still matches. The terminal page
            // counts the book at two — while the walk read three distinct contacts. A floor
            // that took groups off the reached rows again couldn't see this count contradict
            // the listing; the floor is the contacts the walk holds (#1270 review).)
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            if off == 0 {
                Some(items_raw(
                    "<t:Contact><t:ItemId Id=\"c-su-1\" ChangeKey=\"AQ==\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-su-2\" ChangeKey=\"AQ==\"/></t:Contact>\
                     <t:Grouped><t:ItemId Id=\"d-su-1\" ChangeKey=\"AQ==\"/></t:Grouped>",
                    2,
                    false,
                ))
            } else if off == 2 {
                Some(items_raw(
                    "<t:Grouped><t:ItemId Id=\"d-su-1\" ChangeKey=\"AQ==\"/></t:Grouped>\
                     <t:Contact><t:ItemId Id=\"c-su-3\" ChangeKey=\"AQ==\"/></t:Contact>",
                    2,
                    true,
                ))
            } else {
                Some(items_raw("", 2, true))
            }
        } else if body.contains("<m:GetItem") && self.seam_under && body.contains("Id=\"c-su") {
            let ids: Vec<String> =
                body.split("Id=\"c-su-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-su-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if body.contains("<m:GetItem") && self.spent_count && body.contains("Id=\"c-sp") {
            let ids: Vec<String> = body
                .split("Id=\"c-sp")
                .skip(1)
                .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
                .collect();
            // (The one contact the second listing left out really is gone: the walk's absence
            // is no longer taken for a deletion on its own — the by-id question the left-out
            // id provokes gets the server's own "not there" (#1270 review round 39).)
            let mut rows = String::new();
            let mut gone = String::new();
            for n in &ids {
                if n.as_str() == "2-5" {
                    gone = error_message("GetItem", "ErrorItemNotFound");
                    continue;
                }
                rows.push_str(
                    &format!(
                        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-sp{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"
                    ),
                );
            }
            Some(response("GetItem", &(rows + &gone)))
        } else if find_item && self.spent_mid && body.contains("Id=\"pf-q") {
            // (q1 and q2 wait out their first shares behind q3's whole 3300; the first retry
            // round spends what's left of the room on its last book's turn and q1 never gets
            // another — its listings after the first lack `c-q1-5` (#1270 review).)
            let one = body.contains("Id=\"pf-q1");
            let total: usize = if one || body.contains("Id=\"pf-q2") { 3_351 } else { 3_300 };
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            let second = if one {
                let mut n = self.listings.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if off == 0 {
                    *n += 1;
                }
                *n > 1
            } else {
                false
            };
            let shown = if one && second { total - 1 } else { total };
            let end = off.saturating_add(512).min(shown);
            let book = body.split("Id=\"pf-q").nth(1).and_then(|rest| rest.chars().next()).unwrap_or('1');
            let page: String = (off..end)
                .map(|i| {
                    let n = if one && second && i >= 5 { i + 1 } else { i };
                    format!("<t:Contact><t:ItemId Id=\"c-q{book}-{n}\" ChangeKey=\"AQ==\"/></t:Contact>")
                })
                .collect();
            Some(items_raw(&page, shown as u32, end >= shown))
        } else if body.contains("<m:GetItem") && self.spent_mid && body.contains("Id=\"c-q") {
            let ids: Vec<String> = body
                .split("Id=\"c-q")
                .skip(1)
                .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
                .collect();
            // (The contact the later listings leave out stands gone by the server's own row
            // when its left-out id is asked one on one — the walk's absence alone no longer
            // speaks for it (#1270 review round 39).)
            let mut rows = String::new();
            let mut gone = String::new();
            for n in &ids {
                if n.as_str() == "1-5" {
                    gone = error_message("GetItem", "ErrorItemNotFound");
                    continue;
                }
                rows.push_str(
                    &format!(
                        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-q{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"
                    ),
                );
            }
            Some(response("GetItem", &(rows + &gone)))
        } else if find_item && self.huge_reconcile && body.contains("Id=\"pf-h") {
            // (Two books far longer than the id cap a reconciliation listing may hold: pf-h1's
            // listings after the first lack `c-h1-5` — a deletion the capped pass must not
            // stand as evidence of (#1270 review).)
            let one = body.contains("Id=\"pf-h1");
            let total: usize = 20_100;
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            let second = if one {
                let mut n = self.listings.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if off == 0 {
                    *n += 1;
                }
                *n > 1
            } else {
                false
            };
            let shown = if one && second { total - 1 } else { total };
            let end = off.saturating_add(512).min(shown);
            let page: String = (off..end)
                .map(|i| {
                    let n = if one && second && i >= 5 { i + 1 } else { i };
                    format!("<t:Contact><t:ItemId Id=\"c-h{}-{n}\" ChangeKey=\"AQ==\"/></t:Contact>", if one { 1 } else { 2 })
                })
                .collect();
            Some(items_raw(&page, shown as u32, end >= shown))
        } else if body.contains("<m:GetItem") && self.rotate && body.contains("Id=\"c-h9-") {
            // (A thousand standing contacts and the deletion behind them: only a window that
            // rotates past the prefix ever asks the gone one (#1270 review round 35).)
            let ids: Vec<String> =
                body.split("Id=\"c-h9-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            let mut rows = String::new();
            for n in &ids {
                if n == "1000" {
                    rows.push_str(r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#);
                } else {
                    rows.push_str(&format!(
                        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-h9-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"
                    ));
                }
            }
            Some(response("GetItem", &rows))
        } else if body.contains("<m:GetItem") && self.refuse_held && body.contains("Id=\"c-h9-") {
            // (An answer the reader can't use at all, batch and lookup of its own alike: the
            // fallback's singles fail one by one, and the spent allowance is spent (#1270
            // review round 39).)
            Some(response("Nothing", ""))
        } else if find_item && self.split_two && (body.contains("Id=\"pf-s1\"") || body.contains("Id=\"pf-s2\"")) {
            // (Both picks answer like `split_held`: one page, two `Items` containers — neither
            // book can be taken as whole, and both come to the first pass's by-id question.)
            Some(response(
                "FindItem",
                r#"<m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:RootFolder TotalItemsInView="2" IncludesLastItemInRange="true"><t:Items><t:Contact><t:ItemId Id="c-q-0" ChangeKey="AQ=="/></t:Contact><t:Contact><t:ItemId Id="c-q-1" ChangeKey="AQ=="/></t:Contact></t:Items><t:Items><t:Contact><t:ItemId Id="c-q-hidden" ChangeKey="AQ=="/></t:Contact></t:Items></m:RootFolder></m:FindItemResponseMessage>"#,
            ))
        } else if body.contains("<m:GetItem") && self.split_two && body.contains("Id=\"c-q-") {
            let alive: Vec<String> = ["c-q-0", "c-q-1"]
                .into_iter()
                .filter(|id| body.contains(&format!("Id=\"{id}\"")))
                .map(|id| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {id}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&alive))
        } else if body.contains("<m:GetItem") && self.split_two && body.contains("Id=\"c-a2-gone\"") {
            Some(refused("GetItem", "ErrorItemNotFound"))
        } else if body.contains("<m:GetItem") && self.split_two && body.contains("Id=\"c-a1-") {
            // (A batch of them the reader can't use at all: the fallback reads one at a time,
            // and each lookup of its own answers the contact standing (#1270 review round 39).)
            if body.matches("Id=\"c-a1-").count() > 1 {
                Some(response("Nothing", ""))
            } else {
                let n: String = body.split("Id=\"c-a1-").nth(1).unwrap_or_default().chars().take_while(|c| c.is_ascii_digit()).collect();
                let xml = format!("<t:Contact><t:ItemId Id=\"c-a1-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>");
                Some(contacts_whole(&[xml]))
            }
        } else if body.contains("<m:GetItem") && self.huge_reconcile && body.contains("Id=\"c-h") {
            let ids: Vec<String> = body
                .split("Id=\"c-h")
                .skip(1)
                .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
                .collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-h{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if find_item && self.held_overlap && body.contains("Id=\"pf-held") {
            // (Two contacts over two pages, the second leading with the first page's last —
            // the step back — and naming that overlap at a newer version (#1365 review). The
            // overlap page stands at the step-back offset alone: elsewhere it vanishes.)
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            if off == 0 {
                Some(items_raw(
                    "<t:Contact><t:ItemId Id=\"c-h-1\" ChangeKey=\"K1\"/></t:Contact><t:Contact><t:ItemId Id=\"c-h-2\" ChangeKey=\"K1\"/></t:Contact>",
                    2,
                    false,
                ))
            } else if off == 1 {
                Some(items_raw("<t:Contact><t:ItemId Id=\"c-h-2\" ChangeKey=\"K2\"/></t:Contact>", 2, true))
            } else {
                Some(items_raw("", 2, true))
            }
        } else if find_item && self.tight && body.contains("Id=\"pf-t") {
            // (Three books against the run's room: the first two fill their share exactly and
            // wait, the third comes whole out of the first pass. pf-t2 answers its second
            // listing with one item fewer — deleted between the passes, so a round finds that
            // book already whole without reading anything more, leaving the one contact of
            // room over for pf-t1's last.)
            let book = body.split("Id=\"pf-t").nth(1).and_then(|rest| rest.chars().next()).unwrap_or('1');
            let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
            let second = if book == '2' {
                // (The pass counts listings, not pages: a book changes between the passes, not
                // between two pages of one listing — and the pass number holds for every
                // continuation page of its listing (#1270 review).)
                let mut n = self.listings.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if off == 0 {
                    *n += 1;
                }
                *n > 1
            } else {
                false
            };
            let total: usize = match (book, second) {
                ('2', true) => 3333,
                ('3', _) => 3333,
                _ => 3334,
            };
            let end = off.saturating_add(512).min(total);
            let page: String = (off..end).map(|i| format!("<t:Contact><t:ItemId Id=\"c-t{book}-{i}\" ChangeKey=\"AQ==\"/></t:Contact>")).collect();
            Some(items_raw(&page, total as u32, end >= total))
        } else if body.contains("<m:GetItem") && self.tight && body.contains("Id=\"c-t") {
            let ids: Vec<String> = body
                .split("Id=\"c-t")
                .skip(1)
                .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
                .collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-t{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if body.contains("<m:GetItem") && self.many && body.contains("Id=\"c-m") {
            let ids: Vec<String> = body
                .split("Id=\"c-m")
                .skip(1)
                .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
                .collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-m{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if body.contains("<m:GetItem") && self.fat && body.contains("Id=\"c-f-") {
            let ids: Vec<String> =
                body.split("Id=\"c-f-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            let notes = "x".repeat(100_000);
            let xml: Vec<String> = ids
                .iter()
                .map(|n| {
                    format!(
                        "<t:Contact><t:ItemId Id=\"c-f-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Heavy {n}</t:DisplayName><t:TextBody>{notes}</t:TextBody></t:Contact>"
                    )
                })
                .collect();
            Some(contacts_whole(&xml))
        } else if body.contains("<m:GetItem") && self.shares && body.contains("Id=\"c-b-") {
            // (Each batch's contacts, echoed whole: the room, not the server, decides how many.)
            let ids: Vec<String> =
                body.split("Id=\"c-b-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-b-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"))
                .collect();
            Some(contacts_whole(&xml))
        } else if body.contains("<m:GetItem") && self.shares && body.contains("Id=\"c-s-") {
            Some(contacts_whole(&[
                "<t:Contact><t:ItemId Id=\"c-s-1\" ChangeKey=\"AQ==\"/><t:DisplayName>Ada Small</t:DisplayName></t:Contact>".to_owned(),
                "<t:Contact><t:ItemId Id=\"c-s-2\" ChangeKey=\"AQ==\"/><t:DisplayName>Bo Small</t:DisplayName></t:Contact>".to_owned(),
            ]))
        } else if find_item && body.contains("Id=\"pf-phones\"") {
            Some(items("<t:Contact><t:ItemId Id=\"c-1\" ChangeKey=\"AQ==\"/></t:Contact>"))
        } else if body.contains("<m:GetItem") && body.contains("Id=\"c-1\"") {
            Some(response(
                "GetItem",
                "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                 <m:Items><t:Contact><t:ItemId Id=\"c-1\" ChangeKey=\"AQ==\"/><t:DisplayName>Front desk</t:DisplayName>\
                 <t:EmailAddresses><t:Entry Key=\"EmailAddress1\">desk@example.org</t:Entry></t:EmailAddresses></t:Contact></m:Items>\
                 </m:GetItemResponseMessage>",
            ))
        } else if find_item && body.contains("Id=\"pf-junk\"") {
            // (One contact with an id and one entry the client can't ask for by anything.)
            Some(items(
                "<t:Contact><t:ItemId Id=\"c-2\" ChangeKey=\"AQ==\"/></t:Contact><t:Contact><t:DisplayName>Kept apart</t:DisplayName></t:Contact>",
            ))
        } else if body.contains("<m:GetItem") && body.contains("Id=\"c-2\"") {
            Some(response(
                "GetItem",
                "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                 <m:Items><t:Contact><t:ItemId Id=\"c-2\" ChangeKey=\"AQ==\"/><t:DisplayName>Front desk two</t:DisplayName>\
                 <t:EmailAddresses><t:Entry Key=\"EmailAddress1\">desk2@example.org</t:Entry></t:EmailAddresses></t:Contact></m:Items>\
                 </m:GetItemResponseMessage>",
            ))
        } else if find_item && body.contains("Id=\"pf-gone\"") {
            Some(refused("FindItem", "ErrorFolderNotFound"))
        } else {
            None
        };
        let answered = match answer {
            Some(body) => {
                let body = if self.keyless { body.replace(" ChangeKey=\"AQ==\"", "") } else { body };
                Ok(HttpResponse::new(200, body.into_bytes()))
            }
            None => crate::standin::block_on(self.standin.exchange(request)).unwrap_or(Err(TransportError::Other)),
        };
        ready(answered)
    }
}

fn request() -> EwsDirectoryRequest {
    EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: true,
        contacts: true,
        from: 1,
        to: 2_000_000_000,
        ..Default::default()
    }
}

fn run(server: &PublicServer, request: &EwsDirectoryRequest) -> EwsDirectoryResult {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    crate::standin::block_on(crate::sync_directory(&client, server, request, &cancel, &mut |_| true)).unwrap()
}

fn picked(id: &str, name: &str, kind: PublicFolderKind) -> PublicFolder {
    PublicFolder { id: id.into(), name: name.into(), kind }
}

fn public_run<'a, E: crate::http::HttpExchange>(client: &'a crate::Client, server: &'a E) -> crate::run::Run<'a, E> {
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
        book_stood: Vec::new(),
        answered: false,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        waits: 0,
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    }
}

/// Nothing that makes, changes, deletes, moves or sends anything was asked.
fn nothing_written(server: &PublicServer) {
    for body in server.asked() {
        for write in [
            "CreateItem",
            "UpdateItem",
            "DeleteItem",
            "MoveItem",
            "CopyItem",
            "SendItem",
            "CreateFolder",
            "UpdateFolder",
            "DeleteFolder",
            "EmptyFolder",
        ] {
            assert!(!body.contains(&format!("<m:{write}")), "{write} was asked");
        }
    }
    assert!(server.standin.state().writes.is_empty());
}

#[test]
fn the_public_folders_calendars_and_address_books_are_listed_with_the_folders_they_lie_in() {
    let server = PublicServer::new();
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, browse_token: 9, ..request() });
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert!(result.public_browsed);
    assert_eq!(result.public_browse_token, 9, "the listing comes back with the browse's number (#1270 review round 29)");
    let listing = result.public_listing.unwrap();
    let seen: Vec<(&str, &str, PublicFolderKind)> = listing.iter().map(|f| (f.id.as_str(), f.name.as_str(), f.kind)).collect();
    // (The mail folders are walked through and not listed; the one the owner may not look into
    // is passed over without a word.)
    assert_eq!(seen, vec![("pf-phones", "Phone list", PublicFolderKind::Contacts), ("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)]);
    // The listing asks one level at a time, and never in another mailbox.
    let public: Vec<String> = server.asked().into_iter().filter(|b| b.contains("publicfoldersroot") || b.contains("Id=\"pf-")).collect();
    assert!(public.iter().all(|b| b.contains("Traversal=\"Shallow\"") && !b.contains("<t:Mailbox>")), "{public:?}");
    nothing_written(&server);
}

#[test]
fn nothing_of_the_public_folders_is_asked_for_unless_the_owner_picked_one_or_asked_for_the_list() {
    let server = PublicServer::new();
    let result = run(&server, &request());
    assert!(!result.public_browsed && result.public_listing.is_none());
    // (The Autodiscover body names neither the root nor a folder — an unconditional hierarchy
    // lookup would slip past a body filter alone (#1365 review).)
    assert!(
        server.asked().iter().all(|b| !b.contains("publicfoldersroot") && !b.contains("Id=\"pf-") && !b.contains("GetUserSettingsRequestMessage")),
        "{:?}",
        server.asked()
    );
}

/// A picked public calendar and a picked address book are read beside the account's own, read-only.
#[test]
fn a_public_calendar_and_address_book_picked_are_read_beside_the_accounts_own_and_read_only() {
    let server = PublicServer::new();
    let public =
        vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar), picked("pf-phones", "Phone list", PublicFolderKind::Contacts)];
    let result = run(&server, &EwsDirectoryRequest { public, ..request() });
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let calendars = result.calendars.unwrap();
    let holidays = calendars.calendars.iter().find(|c| c.id == "pf-holidays").unwrap();
    assert_eq!(
        (holidays.name.as_str(), holidays.group.as_str(), holidays.rights, holidays.main),
        ("Team / Holidays", "Public Folders", Rights::Read, false)
    );
    assert!(calendars.calendars.iter().any(|c| c.main), "the account's own calendar is listed with it");
    let events = result.events.iter().find(|d| d.calendar == "pf-holidays").unwrap();
    assert_eq!(events.account, 1);
    assert_eq!(events.events.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), vec!["Summer break"]);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-phones")).unwrap();
    let folder = book.folder.as_ref().unwrap();
    assert_eq!((folder.name.as_str(), &folder.owner, folder.writable), ("Phone list", &FolderOwner::Public, false), "read-only, and told as public");
    assert!(book.complete && book.contacts.iter().any(|c| c.display_name == "Front desk"), "{book:?}");
    assert!(result.contacts.iter().any(|d| d.folder.as_ref().is_some_and(|f| f.owner.is_own())), "the account's own contacts come beside it");
    assert!(result.contact_listed.iter().all(|place| place.owner.is_own() && !place.books.iter().any(|b| b == "pf-phones")), "and are listed alone");
    nothing_written(&server);
}

/// A contact of a public address book that the server lists and won't give: the book isn't whole, and the
/// owner is told, though nothing was left out for want of room (CodeRabbit on #3243).
#[test]
fn a_public_book_with_a_contact_the_server_wont_give_is_said_to_be_short() {
    let server = Instead {
        inner: PublicServer::new(),
        instead: |body: &str| {
            (body.contains("<m:GetItem") && body.contains("Id=\"c-1\""))
                .then(|| Ok(HttpResponse::new(200, refused("GetItem", "ErrorAccessDenied").into_bytes())))
        },
    };
    let (result, _) = holidays_run(&server, |request| request.public = vec![picked("pf-phones", "Phone list", PublicFolderKind::Contacts)]);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-phones")).unwrap();
    assert!(!book.complete && book.contacts.is_empty(), "{book:?}");
    let said: Vec<&String> = result.errors.iter().filter(|e| e.contains("address book")).collect();
    assert!(matches!(said.as_slice(), [one] if one.contains("1 address book(s)") && one.contains("all the way")), "{:?}", result.errors);
}

/// A run that reads no contacts (the days on screen) asks nothing about a picked address book: not
/// even where the folder tree lives, since a busy Autodiscover would stop the run for a book it
/// doesn't read.
#[test]
fn a_run_without_contacts_asks_nothing_of_a_picked_address_book() {
    let server = PublicServer::new();
    let public = vec![picked("pf-phones", "Phone list", PublicFolderKind::Contacts)];
    let result = run(&server, &EwsDirectoryRequest { public, contacts: false, ..request() });
    assert!(result.errors.is_empty() && result.contacts.is_empty(), "{:?}", result.errors);
    assert!(server.asked().iter().all(|b| !b.contains("GetUserSettingsRequestMessage") && !b.contains("pf-phones")), "{:?}", server.asked());
}

#[test]
fn a_public_folder_that_cant_be_read_says_so_and_takes_nothing_away() {
    let server = PublicServer::new();
    let public = vec![picked("pf-gone", "Old calendar", PublicFolderKind::Calendar), picked("pf-gone", "Old book", PublicFolderKind::Contacts)];
    let result = run(&server, &EwsDirectoryRequest { public, ..request() });
    assert_eq!(result.errors.len(), 2, "{:?}", result.errors);
    // The calendar is still listed (so it isn't removed) and neither has a download (so none of
    // their events and contacts are).
    assert!(result.calendars.unwrap().calendars.iter().any(|c| c.id == "pf-gone"));
    assert!(!result.events.iter().any(|d| d.calendar == "pf-gone"));
    assert!(!result.contacts.iter().any(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-gone")));
}

#[test]
fn a_public_folder_tree_without_end_is_walked_only_so_far() {
    let server = PublicServer { endless: true, ..PublicServer::new() };
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    let listing = result.public_listing.unwrap();
    assert!(listing.len() <= MAX_DEPTH, "{}", listing.len());
    // (The last level held folders with children the depth cap won't reach: the listing says it
    // isn't the whole tree (#1365 review).)
    assert!(result.public_partial);
    let public = server.asked().iter().filter(|b| b.contains("publicfoldersroot") || b.contains("Id=\"pf-")).count();
    assert!(public <= MAX_DEPTH, "{public} requests");
}

#[test]
fn a_folder_class_is_a_calendar_or_an_address_book_only_by_its_whole_name_or_a_kind_of_it() {
    assert_eq!(kind_of("IPF.Appointment"), Some(PublicFolderKind::Calendar));
    assert_eq!(kind_of(" ipf.appointment.Birthday "), Some(PublicFolderKind::Calendar));
    assert_eq!(kind_of("IPF.Contact"), Some(PublicFolderKind::Contacts));
    assert_eq!(kind_of("IPF.Contactish"), None);
    assert_eq!(kind_of("IPF.Note"), None);
    assert_eq!(kind_of("IPF.Task"), None);
    assert_eq!(kind_of(""), None);
    assert_eq!(kind_of("IPF.Appointmentäöü"), None);
}

#[test]
fn a_public_folders_name_is_one_line_and_capped() {
    assert_eq!(path_label::<String>(&[], "  Holidays\r\n"), "Holidays");
    assert_eq!(path_label(&["Team".to_owned()], "Holi\u{0}days"), "Team / Holi days");
    assert_eq!(path_label(&["Team".to_owned()], ""), "Team / Public folder");
    // (A parent that doesn't fit whole is dropped, not cut: half an ancestor name tells the
    // owner nothing. The folder's own name is what they pick by (#1365 review). When not even
    // the nearest parent fits, its end stays, marked as cut (#1270 review).)
    let lone = path_label(&["ä".repeat(500)], "x");
    assert!(lone.starts_with('…') && lone.ends_with(" / x"), "{lone}");
    assert!(lone.chars().count() <= mailcraft_model::MAX_PUBLIC_NAME);
    let deep = "ä".repeat(300);
    let holidays = path_label(std::slice::from_ref(&deep), "Holidays");
    let on_call = path_label(std::slice::from_ref(&deep), "On call");
    assert!(holidays.ends_with("Holidays") && on_call.ends_with("On call"), "{holidays}\n{on_call}");
    assert!(holidays.chars().count() <= mailcraft_model::MAX_PUBLIC_NAME);
    // (Two "Holidays" under one long ancestor, in different parents: the parents tell them
    // apart, so the cap keeps the nearest parent whole and drops the ancestor (#1365 review).)
    let ancestor = "The shared folders of the whole organisation, kept under one roof".repeat(2);
    let finance = path_label(&[ancestor.clone(), "Finance".to_owned()], "Holidays");
    let legal = path_label(&[ancestor, "Legal".to_owned()], "Holidays");
    assert!(finance.ends_with("Finance / Holidays"), "{finance}");
    assert!(legal.ends_with("Legal / Holidays"), "{legal}");
    assert_ne!(finance, legal);
    assert!(finance.chars().count() <= mailcraft_model::MAX_PUBLIC_NAME);
}

/// A slash is a character a folder's name may hold: two parents that differ only before it are not
/// cut at it into one label, so the picker never shows two folders under one name (#1270 review).
#[test]
fn folder_names_holding_a_slash_keep_their_boundaries_when_the_label_is_cut() {
    let one = path_label(&[format!("{}/Operations", "A".repeat(220))], "Holidays");
    let two = path_label(&[format!("{}/Operations", "B".repeat(220))], "Holidays");
    assert_ne!(one, two, "the two parents are two folders: {one}\n{two}");
    assert!(one.ends_with("/Operations / Holidays"), "{one}");
    assert!(one.chars().count() <= mailcraft_model::MAX_PUBLIC_NAME);
}

#[test]
fn a_known_public_series_the_listing_no_longer_holds_is_asked_about_and_said_gone() {
    let server = PublicServer::new();
    let public = vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)];
    let request = EwsDirectoryRequest {
        public,
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: "pf-holidays".into(),
            group: mailcraft_model::PUBLIC_GROUP.into(),
            series: vec!["s-gone".into()],
        }],
        ..request()
    };
    let result = run(&server, &request);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let events = result.events.iter().find(|d| d.calendar == "pf-holidays").unwrap();
    assert_eq!(events.events.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), vec!["Summer break"]);
    assert!(events.gone.iter().any(|id| id == "s-gone"), "asked about by id and not there: {events:?}");
    nothing_written(&server);
}

/// The public read answers the public row's ask, not an ordinary calendar's ask answering to
/// the same server id: an ordinary ask standing ahead of its own must not put the ordinary
/// calendar's series on the mirror's gone list (#1270 review).
#[test]
fn the_public_read_answers_its_own_ask_when_an_ordinary_ask_shares_the_server_id() {
    let server = PublicServer::new();
    let public = vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)];
    let request = EwsDirectoryRequest {
        public,
        series: vec![
            mailcraft_model::remote::CalendarAsk { calendar: "pf-holidays".into(), series: vec!["s-own".into()], ..Default::default() },
            mailcraft_model::remote::CalendarAsk {
                calendar: "pf-holidays".into(),
                group: mailcraft_model::PUBLIC_GROUP.into(),
                series: vec!["s-gone".into()],
            },
        ],
        ..request()
    };
    let result = run(&server, &request);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let events = result.events.iter().find(|d| d.calendar == "pf-holidays").unwrap();
    assert!(events.gone.iter().any(|id| id == "s-gone"), "the public ask is the one this read answers: {events:?}");
    assert!(!events.gone.iter().any(|id| id == "s-own"), "the ordinary calendar's series is none of this read's business: {events:?}");
    nothing_written(&server);
}

/// A public row's ask saved with a padded label is still the public row's ask: a read that
/// matched the group by its exact spelling would let such an ask travel as an ordinary one and
/// skip the by-id lookups, leaving a master the server deleted in the cache — the merge never
/// removes recurring masters by absence (#1270 review round 32).
#[test]
fn a_padded_public_ask_is_answered_like_the_labelled_one() {
    let server = PublicServer::new();
    let public = vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)];
    let request = EwsDirectoryRequest {
        public,
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: "pf-holidays".into(),
            group: " Public Folders ".into(),
            series: vec!["s-gone".into()],
        }],
        ..request()
    };
    let result = run(&server, &request);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let events = result.events.iter().find(|d| d.calendar == "pf-holidays").unwrap();
    assert!(events.gone.iter().any(|id| id == "s-gone"), "the padded ask is the public read's own: {events:?}");
    nothing_written(&server);
}

/// The retry of a cut calendar reads the padded ask as its own too: the first read's share is
/// filled by the listed masters and leaves the known deleted series unprobed; when the retry
/// gets room, an exact group comparison would reject the padded ask, the retry would read
/// without the by-name check, and the deleted master would stand — a complete window alone
/// never removes recurring masters by absence (#1270 review round 33).
#[test]
fn the_retry_of_a_cut_padded_ask_probes_its_known_series() {
    struct CutThenShort {
        inner: PublicServer,
        long_listing: std::sync::atomic::AtomicBool,
    }
    impl HttpExchange for CutThenShort {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem")
                && !body.contains("<m:CalendarView")
                && body.contains("Id=\"pf-holidays\"")
                && self.long_listing.swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                // (Twenty-five masters - one GetItem batch, exactly the room the run gives.)
                let masters = (0..25)
                    .map(|n| {
                        format!(
                            "<t:CalendarItem><t:ItemId Id=\"m-{n}\" ChangeKey=\"K1\"/><t:Subject>M {n}</t:Subject>\
                             <t:Start>2026-07-01T08:00:00Z</t:Start><t:End>2026-07-01T09:00:00Z</t:End>\
                             <t:CalendarItemType>RecurringMaster</t:CalendarItemType><t:UID>uid-m-{n}</t:UID></t:CalendarItem>"
                        )
                    })
                    .collect::<String>();
                return Ok(HttpResponse::new(200, items_raw(&masters, 25, true).into_bytes()));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"m-") {
                // (The long listing's masters come whole: they fill the first read's share,
                // and its batch for the known series is never sent.)
                let rows = (0..25)
                    .map(|n| {
                        format!(
                            "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                             <m:Items><t:CalendarItem><t:ItemId Id=\"m-{n}\" ChangeKey=\"K1\"/><t:Subject>M {n}</t:Subject>\
                             <t:Start>2026-07-01T08:00:00Z</t:Start><t:End>2026-07-01T09:00:00Z</t:End>\
                             <t:CalendarItemType>RecurringMaster</t:CalendarItemType><t:UID>uid-m-{n}</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>"
                        )
                    })
                    .collect::<String>();
                return Ok(HttpResponse::new(200, response("GetItem", &rows).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = CutThenShort { inner: PublicServer::new(), long_listing: std::sync::atomic::AtomicBool::new(true) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut request = request();
    request.public = vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)];
    request.series = vec![mailcraft_model::remote::CalendarAsk {
        calendar: "pf-holidays".into(),
        group: " Public Folders ".into(),
        series: vec!["s-gone".into()],
    }];
    let mut run = public_run(&client, &server);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    // (Room for exactly the twenty-five listed masters: the first read spends it on them and
    // the known series' batch is never sent - the calendar enters the retry queue.)
    let mut events = crate::directory_run::EventsRoom::for_tests(25, 1 << 20);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut events, &mut crate::directory_run::ContactsRoom::of_public(), &[]))
        .unwrap()
        .ok()
        .unwrap();
    let download = out.events.iter().find(|d| d.calendar == "pf-holidays").unwrap();
    assert!(download.gone.iter().any(|id| id == "s-gone"), "the retry probed the padded ask's known series: {download:?}");
    assert!(download.complete, "and it came whole on the second read");
}

/// A series the engine still holds that the server turned into a single appointment outside the
/// stretch: the listing read asks for it by name, gets a kind the stretch doesn't want, and says
/// the server no longer has it as a series — a recurring series is never removed for standing
/// outside the stretch, so only the read can reconcile the flip (#1270 review).
#[test]
fn a_known_public_series_that_came_back_as_an_out_of_window_single_is_gone() {
    struct FlipOnce(PublicServer);
    impl HttpExchange for FlipOnce {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetItem") && body.contains("Id=\"s-flip\"") {
                // (The known series answers — as a single appointment far outside the stretch.)
                let flip = "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                            <m:Items><t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K2\"/><t:Subject>One-off</t:Subject>\
                            <t:Start>2055-01-01T08:00:00Z</t:Start><t:End>2055-01-01T09:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType>\
                            <t:UID>uid-f</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>";
                let answer = if body.contains("Id=\"ev-1\"") { event_whole() + flip } else { flip.into() };
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            self.0.exchange(request).await
        }
    }
    let server = FlipOnce(PublicServer::new());
    let request = EwsDirectoryRequest {
        public: vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)],
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: "pf-holidays".into(),
            group: mailcraft_model::PUBLIC_GROUP.into(),
            series: vec!["s-flip".into()],
        }],
        ..request()
    };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let events = result.events.iter().find(|d| d.calendar == "pf-holidays").expect("the calendar was read");
    assert!(events.gone.iter().any(|id| id == "s-flip"), "the flip is said: {events:?}");
    assert!(events.events.iter().any(|e| e.title == "Summer break"), "and the read still brings what the stretch holds");
}

/// The flip that moves into the stretch between the listing's read and the view: the view names
/// the newer copy, the read keeps it, and the kind change told from the first read must not
/// stand as this download's removal of the very appointment it carries — the merge would apply
/// the copy and delete it again. A flip that stays outside the stretch keeps its removal
/// (#1270 review).
#[test]
fn a_series_that_flips_into_the_stretch_before_the_view_is_kept_not_gone() {
    struct MovedIn {
        inner: PublicServer,
        reads: std::sync::atomic::AtomicUsize,
    }
    impl HttpExchange for MovedIn {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
                // (The stretch's view now names the moved appointment too, at its newer
                // version.)
                return Ok(HttpResponse::new(
                    200,
                    items(
                        "<t:CalendarItem><t:ItemId Id=\"ev-1\" ChangeKey=\"AQ==\"/><t:Start>2026-07-01T08:00:00Z</t:Start>\
                         <t:End>2026-07-01T09:00:00Z</t:End></t:CalendarItem>\
                         <t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K2\"/><t:Start>2026-07-01T10:00:00Z</t:Start>\
                         <t:End>2026-07-01T11:00:00Z</t:End></t:CalendarItem>",
                    )
                    .into_bytes(),
                ));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"s-flip\"") {
                // (The first read still finds the single far outside the stretch; the read of
                // what the view brought finds it in.)
                let n = self.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let (start, end) =
                    if n == 0 { ("2055-01-01T08:00:00Z", "2055-01-01T09:00:00Z") } else { ("2026-07-01T10:00:00Z", "2026-07-01T11:00:00Z") };
                let flip = format!(
                    "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:Items><t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K{}\"/><t:Subject>One-off</t:Subject>\
                     <t:Start>{start}</t:Start><t:End>{end}</t:End><t:CalendarItemType>Single</t:CalendarItemType>\
                     <t:UID>uid-f</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>",
                    n + 1
                );
                let answer = if body.contains("Id=\"ev-1\"") { event_whole() + &flip } else { flip };
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = MovedIn { inner: PublicServer::new(), reads: std::sync::atomic::AtomicUsize::new(0) };
    let request = EwsDirectoryRequest {
        public: vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)],
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: "pf-holidays".into(),
            group: mailcraft_model::PUBLIC_GROUP.into(),
            series: vec!["s-flip".into()],
        }],
        ..request()
    };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let events = result.events.iter().find(|d| d.calendar == "pf-holidays").expect("the calendar was read");
    assert!(events.events.iter().any(|e| e.id == "s-flip" && e.title == "One-off"), "the view's copy stands in the download: {:?}", events.events);
    assert!(!events.gone.iter().any(|id| id == "s-flip"), "and the earlier kind change is not this copy's removal: {:?}", events.gone);
    assert!(events.complete, "the read is whole: {events:?}");
    nothing_written(&server.inner);
}

/// The flip that moves into the stretch but outgrows the room: the view fetch answers for the
/// known series — the server has the appointment — even though this run can't keep the copy.
/// The answer clears the kind change's removal just the same: the download waits incomplete for
/// a read with room, and meanwhile nothing deletes an appointment the server just named
/// (#1270 review).
#[test]
fn a_view_answer_too_big_to_fit_still_clears_the_kind_change_removal() {
    struct MovedInBig {
        inner: PublicServer,
        reads: std::sync::atomic::AtomicUsize,
    }
    impl HttpExchange for MovedInBig {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
                // (The stretch's view names the moved appointment too.)
                return Ok(HttpResponse::new(
                    200,
                    items(
                        "<t:CalendarItem><t:ItemId Id=\"ev-1\" ChangeKey=\"AQ==\"/><t:Start>2026-07-01T08:00:00Z</t:Start>\
                         <t:End>2026-07-01T09:00:00Z</t:End></t:CalendarItem>\
                         <t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K2\"/><t:Start>2026-07-01T10:00:00Z</t:Start>\
                         <t:End>2026-07-01T11:00:00Z</t:End></t:CalendarItem>",
                    )
                    .into_bytes(),
                ));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"s-flip\"") {
                // (The first read finds the single far outside the stretch; the read of what
                // the view brought finds it in — with so much text that the run's room can't
                // pay for the copy.)
                let n = self.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let flip = if n == 0 {
                    "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:Items><t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K2\"/><t:Subject>One-off</t:Subject>\
                     <t:Start>2055-01-01T08:00:00Z</t:Start><t:End>2055-01-01T09:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType>\
                     <t:UID>uid-f</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>"
                        .to_owned()
                } else {
                    format!(
                        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                         <m:Items><t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K2\"/><t:Subject>One-off</t:Subject>\
                         <t:Start>2026-07-01T10:00:00Z</t:Start><t:End>2026-07-01T11:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType>\
                         <t:UID>uid-f</t:UID><t:Body BodyType=\"Text\">{}</t:Body></t:CalendarItem></m:Items></m:GetItemResponseMessage>",
                        "S".repeat(10_000)
                    )
                };
                let answer = if body.contains("Id=\"ev-1\"") { event_whole() + &flip } else { flip };
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = MovedInBig { inner: PublicServer::new(), reads: std::sync::atomic::AtomicUsize::new(0) };
    let request = EwsDirectoryRequest {
        public: vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)],
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: "pf-holidays".into(),
            group: mailcraft_model::PUBLIC_GROUP.into(),
            series: vec!["s-flip".into()],
        }],
        ..request()
    };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut events = crate::directory_run::EventsRoom::for_tests(4, 4_096);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut events, &mut crate::directory_run::ContactsRoom::of_public(), &[]))
        .unwrap()
        .ok()
        .unwrap();
    let download = out.events.iter().find(|d| d.calendar == "pf-holidays").expect("the calendar was read");
    assert!(
        !download.gone.iter().any(|id| id == "s-flip"),
        "the view's answer says the appointment is there, even where this run couldn't keep the copy: {:?}",
        download.gone
    );
    assert!(download.events.iter().all(|e| e.id != "s-flip"), "the refused copy itself is not in the download");
    assert!(!download.complete, "and the download waits for a read with room: {:?}", download.events.len());
    nothing_written(&server.inner);
}

/// The flip that moves out of the stretch again between the view's listing and the read of
/// what the view brought: the copy standing outside the stretch answers nothing that should
/// clear the kind change's removal - only in-window appointments and series masters say the
/// server still has it as something the stretch wants. The removal stands (#1270 review).
#[test]
fn a_single_the_view_returns_outside_the_window_keeps_the_removal() {
    struct MovedOutAgain {
        inner: PublicServer,
        reads: std::sync::atomic::AtomicUsize,
    }
    impl HttpExchange for MovedOutAgain {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
                // (The stretch's view names the appointment at its in-window version - the
                // move out comes between this listing and the read below.)
                return Ok(HttpResponse::new(
                    200,
                    items(
                        "<t:CalendarItem><t:ItemId Id=\"ev-1\" ChangeKey=\"AQ==\"/><t:Start>2026-07-01T08:00:00Z</t:Start>\
                         <t:End>2026-07-01T09:00:00Z</t:End></t:CalendarItem>\
                         <t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K2\"/><t:Start>2026-07-01T10:00:00Z</t:Start>\
                         <t:End>2026-07-01T11:00:00Z</t:End></t:CalendarItem>",
                    )
                    .into_bytes(),
                ));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"s-flip\"") {
                // (Both reads find the single far outside the stretch: the first says the
                // series is gone as a series, and the view's read says nothing better.)
                let n = self.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let flip = format!(
                    "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:Items><t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K{}\"/><t:Subject>One-off</t:Subject>\
                     <t:Start>2055-01-01T08:00:00Z</t:Start><t:End>2055-01-01T09:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType>\
                     <t:UID>uid-f</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>",
                    n + 1
                );
                let answer = if body.contains("Id=\"ev-1\"") { event_whole() + &flip } else { flip };
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = MovedOutAgain { inner: PublicServer::new(), reads: std::sync::atomic::AtomicUsize::new(0) };
    let request = EwsDirectoryRequest {
        public: vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)],
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: "pf-holidays".into(),
            group: mailcraft_model::PUBLIC_GROUP.into(),
            series: vec!["s-flip".into()],
        }],
        ..request()
    };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let events = result.events.iter().find(|d| d.calendar == "pf-holidays").expect("the calendar was read");
    assert!(events.gone.iter().any(|id| id == "s-flip"), "a copy outside the stretch is no answer that clears the removal: {:?}", events.gone);
    assert!(events.events.iter().all(|e| e.id != "s-flip"), "and the out-of-window copy is not kept either");
    nothing_written(&server.inner);
}

/// The listing brought a series master and the view's read finds the same id as a single
/// standing outside the stretch: the answer is the kind change it is. The obsolete master
/// retires for good - the download names the id gone rather than restoring the recurrence and
/// calling itself whole over it (#1270 review).
#[test]
fn a_view_read_that_finds_a_listed_master_turned_single_retires_it() {
    struct MasterTurnedSingle {
        inner: PublicServer,
    }
    impl HttpExchange for MasterTurnedSingle {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") && !body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
                // (The plain listing brings the appointment as a series master.)
                return Ok(HttpResponse::new(
                    200,
                    items(
                        "<t:CalendarItem><t:ItemId Id=\"ev-1\" ChangeKey=\"AQ==\"/></t:CalendarItem>\
                         <t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K1\"/></t:CalendarItem>",
                    )
                    .into_bytes(),
                ));
            }
            if body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
                // (The stretch's view names both, the master at its in-window version - the
                // move out comes between this listing and the read of what the view brought.)
                return Ok(HttpResponse::new(
                    200,
                    items(
                        "<t:CalendarItem><t:ItemId Id=\"ev-1\" ChangeKey=\"AQ==\"/><t:Start>2026-07-01T08:00:00Z</t:Start>\
                         <t:End>2026-07-01T09:00:00Z</t:End></t:CalendarItem>\
                         <t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K1\"/><t:Start>2026-07-01T10:00:00Z</t:Start>\
                         <t:End>2026-07-01T11:00:00Z</t:End></t:CalendarItem>",
                    )
                    .into_bytes(),
                ));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"s-flip\"") && body.contains("Id=\"ev-1\"") {
                // (The preliminary read brings the master with a rule this mailbox can keep.)
                let master = "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:Items><t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K1\"/><t:Subject>Stand-up</t:Subject>\
                     <t:Start>2026-07-01T10:00:00Z</t:Start><t:End>2026-07-01T11:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType>\
                     <t:Recurrence><t:DailyRecurrence><t:Interval>1</t:Interval></t:DailyRecurrence>\
                     <t:EndDateRecurrence><t:StartDate>2026-07-01</t:StartDate><t:EndDate>2026-07-10</t:EndDate></t:EndDateRecurrence></t:Recurrence>\
                     <t:UID>uid-f</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>";
                return Ok(HttpResponse::new(200, response("GetItem", &(event_whole() + master)).into_bytes()));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"s-flip\"") {
                // (The view's read: the same id answers as a single far outside the stretch.)
                return Ok(HttpResponse::new(
                    200,
                    response(
                        "GetItem",
                        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                         <m:Items><t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K2\"/><t:Subject>One-off</t:Subject>\
                         <t:Start>2055-01-01T08:00:00Z</t:Start><t:End>2055-01-01T09:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType>\
                         <t:UID>uid-f</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>",
                    )
                    .into_bytes(),
                ));
            }
            self.inner.exchange(request).await
        }
    }
    let server = MasterTurnedSingle { inner: PublicServer::new() };
    let request = EwsDirectoryRequest { public: vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)], ..request() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut events = crate::directory_run::EventsRoom::for_tests(4, 4_096);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut events, &mut crate::directory_run::ContactsRoom::of_public(), &[]))
        .unwrap()
        .ok()
        .unwrap();
    let download = out.events.iter().find(|d| d.calendar == "pf-holidays").expect("the calendar was read");
    assert!(download.gone.iter().any(|id| id == "s-flip"), "the master's own answer retires it: {:?}", download.gone);
    assert!(
        download.events.iter().all(|e| e.id != "s-flip"),
        "the obsolete master does not stand again: {:?}",
        download.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>()
    );
    assert!(download.complete, "the kind change is a whole answer: {:?}", download);
    nothing_written(&server.inner);
}

/// The same turn, with the series' occurrence in the view's batch: the read retires the master
/// by kind change, and the occurrence must not stay linked to the id the download has just
/// said is gone — an engine that removes the series while a day still points at it would keep
/// a ghost event. The occurrence stands as an event of its own, like one whose master was
/// never read (#1270 review).
#[test]
fn an_occurrence_of_a_master_the_same_read_retired_is_no_longer_linked_to_it() {
    struct TurnedWithOccurrence {
        inner: PublicServer,
    }
    impl HttpExchange for TurnedWithOccurrence {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") && !body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
                // (The plain listing brings the master.)
                return Ok(HttpResponse::new(200, items("<t:CalendarItem><t:ItemId Id=\"ev-t\" ChangeKey=\"AQ==\"/></t:CalendarItem>").into_bytes()));
            }
            if body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
                // (The view brings the master and, the day after it, an occurrence.)
                return Ok(HttpResponse::new(
                    200,
                    items(
                        "<t:CalendarItem><t:ItemId Id=\"ev-t\" ChangeKey=\"AQ==\"/><t:Start>2026-07-01T08:00:00Z</t:Start>\
                         <t:End>2026-07-01T09:00:00Z</t:End></t:CalendarItem>\
                         <t:CalendarItem><t:ItemId Id=\"ev-o\" ChangeKey=\"AQ==\"/><t:Start>2026-07-02T08:00:00Z</t:Start>\
                         <t:End>2026-07-02T09:00:00Z</t:End></t:CalendarItem>",
                    )
                    .into_bytes(),
                ));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"ev-o\"") {
                // (The view's read: the master answers as a single far outside the stretch, and
                // the occurrence names the turned series' uid.)
                return Ok(HttpResponse::new(
                    200,
                    response(
                        "GetItem",
                        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                         <m:Items><t:CalendarItem><t:ItemId Id=\"ev-t\" ChangeKey=\"K2\"/><t:Subject>One-off</t:Subject>\
                         <t:Start>2055-01-01T08:00:00Z</t:Start><t:End>2055-01-01T09:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType>\
                         <t:UID>uid-t</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>\
                         <m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                         <m:Items><t:CalendarItem><t:ItemId Id=\"ev-o\" ChangeKey=\"K1\"/><t:Subject>Day</t:Subject>\
                         <t:Start>2026-07-02T08:00:00Z</t:Start><t:End>2026-07-02T09:00:00Z</t:End><t:CalendarItemType>Occurrence</t:CalendarItemType>\
                         <t:UID>uid-t</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>",
                    )
                    .into_bytes(),
                ));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"ev-t\"") {
                // (The listing's read finds the series master.)
                return Ok(HttpResponse::new(
                    200,
                    response(
                        "GetItem",
                        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                         <m:Items><t:CalendarItem><t:ItemId Id=\"ev-t\" ChangeKey=\"AQ==\"/><t:Subject>Stand</t:Subject>\
                         <t:Start>2026-06-01T08:00:00Z</t:Start><t:End>2026-06-01T09:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType>\
                         <t:Recurrence><t:DailyRecurrence><t:Interval>1</t:Interval></t:DailyRecurrence>\
                         <t:EndDateRecurrence><t:StartDate>2026-07-01</t:StartDate><t:EndDate>2026-07-10</t:EndDate></t:EndDateRecurrence></t:Recurrence>\
                         <t:UID>uid-t</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>",
                    )
                    .into_bytes(),
                ));
            }
            self.inner.exchange(request).await
        }
    }
    let server = TurnedWithOccurrence { inner: PublicServer::new() };
    let request = EwsDirectoryRequest { public: vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)], ..request() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut events = crate::directory_run::EventsRoom::for_tests(4, 4_096);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut events, &mut crate::directory_run::ContactsRoom::of_public(), &[]))
        .unwrap()
        .ok()
        .unwrap();
    let download = out.events.iter().find(|d| d.calendar == "pf-holidays").expect("the calendar was read");
    assert!(download.gone.iter().any(|id| id == "ev-t"), "the kind change retires the master: {:?}", download.gone);
    let occurrence = download.events.iter().find(|e| e.id == "ev-o").expect("the occurrence the view named stands");
    assert_eq!(occurrence.kind, mailcraft_model::remote::RemoteEventKind::Single, "the day of a retired series stands as an event of its own");
    assert_eq!(occurrence.series, "", "nothing points at the id the download has just said is gone");
    nothing_written(&server.inner);
}

/// The listing read a master at one version and the view's read brings the same id back as a
/// master too — the server's newer copy of the series, rule changed. Dropping it would hand the
/// merge the old rule the server just replaced; the newer master stands in the stepped copy's
/// place, once, and the download stays whole (#1270 review).
#[test]
fn a_view_read_bringing_a_held_master_at_a_newer_version_keeps_it() {
    struct MasterRenewed {
        inner: PublicServer,
    }
    impl HttpExchange for MasterRenewed {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") && !body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
                return Ok(HttpResponse::new(
                    200,
                    items(
                        "<t:CalendarItem><t:ItemId Id=\"ev-1\" ChangeKey=\"AQ==\"/></t:CalendarItem>\
                         <t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K1\"/></t:CalendarItem>",
                    )
                    .into_bytes(),
                ));
            }
            if body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
                // (The stretch's view names both, the master at its newer version already.)
                return Ok(HttpResponse::new(
                    200,
                    items(
                        "<t:CalendarItem><t:ItemId Id=\"ev-1\" ChangeKey=\"AQ==\"/><t:Start>2026-07-01T08:00:00Z</t:Start>\
                         <t:End>2026-07-01T09:00:00Z</t:End></t:CalendarItem>\
                         <t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K2\"/><t:Start>2026-07-01T10:00:00Z</t:Start>\
                         <t:End>2026-07-01T11:00:00Z</t:End></t:CalendarItem>",
                    )
                    .into_bytes(),
                ));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"s-flip\"") && body.contains("Id=\"ev-1\"") {
                // (The preliminary read brings the master at K1, on a daily rule.)
                let master = "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:Items><t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K1\"/><t:Subject>Stand-up</t:Subject>\
                     <t:Start>2026-07-01T10:00:00Z</t:Start><t:End>2026-07-01T11:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType>\
                     <t:Recurrence><t:DailyRecurrence><t:Interval>1</t:Interval></t:DailyRecurrence>\
                     <t:EndDateRecurrence><t:StartDate>2026-07-01</t:StartDate><t:EndDate>2026-07-10</t:EndDate></t:EndDateRecurrence></t:Recurrence>\
                     <t:UID>uid-f</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>";
                return Ok(HttpResponse::new(200, response("GetItem", &(event_whole() + master)).into_bytes()));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"s-flip\"") {
                // (The view's read: still a series, but the server has a newer version of it —
                // the rule changed between the listing's read and this one.)
                return Ok(HttpResponse::new(
                    200,
                    response(
                        "GetItem",
                        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                         <m:Items><t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K2\"/><t:Subject>Stand-up v2</t:Subject>\
                         <t:Start>2026-07-01T10:00:00Z</t:Start><t:End>2026-07-01T11:00:00Z</t:End><t:CalendarItemType>RecurringMaster</t:CalendarItemType>\
                         <t:Recurrence><t:WeeklyRecurrence><t:Interval>1</t:Interval><t:DaysOfWeek>Monday</t:DaysOfWeek></t:WeeklyRecurrence>\
                         <t:EndDateRecurrence><t:StartDate>2026-07-01</t:StartDate><t:EndDate>2026-07-10</t:EndDate></t:EndDateRecurrence></t:Recurrence>\
                         <t:UID>uid-f</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>",
                    )
                    .into_bytes(),
                ));
            }
            self.inner.exchange(request).await
        }
    }
    let server = MasterRenewed { inner: PublicServer::new() };
    let request = EwsDirectoryRequest { public: vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)], ..request() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut events = crate::directory_run::EventsRoom::for_tests(4, 4_096);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut events, &mut crate::directory_run::ContactsRoom::of_public(), &[]))
        .unwrap()
        .ok()
        .unwrap();
    let download = out.events.iter().find(|d| d.calendar == "pf-holidays").expect("the calendar was read");
    let kept: Vec<&str> = download.events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(kept.iter().filter(|id| **id == "s-flip").count(), 1, "the master stands once, at the version the view brought: {kept:?}");
    let master = download.events.iter().find(|e| e.id == "s-flip").expect("the master is kept");
    assert_eq!(master.change_key, "K2", "the newer version of the series stands, not the old one");
    // (The rule too: a master that arrived without one would carry the new key but not the change
    // the test is about — the range element must be one the reader takes.)
    let rule = master.recurrence.as_ref().expect("the newer master carries its rule");
    assert_eq!(rule.freq, mailcraft_model::Freq::Weekly, "the changed rule, not the daily one it replaced");
    assert!(rule.until.is_some(), "and its end date: {rule:?}");
    assert!(download.events.iter().any(|e| e.id == "ev-1"), "and the read's other copies stand: {kept:?}");
    assert!(download.gone.is_empty(), "nothing was disowned here: {:?}", download.gone);
    assert!(download.complete, "the read is whole: {:?}", download);
    nothing_written(&server.inner);
}

/// The room goes out mid-batch: the batch's first answer is an appointment bigger than the
/// room left, and the answer behind it is the known series the preliminary read had told as
/// gone. The refusal stops the copying, not the reading - the server has that appointment, and
/// its answer clears the earlier removal even though no copy of it comes through. The read
/// stays incomplete and the download waits (#1270 review).
#[test]
fn an_oversize_copy_does_not_blind_the_read_to_the_answers_behind_it() {
    struct OversizeFirst {
        inner: PublicServer,
    }
    impl HttpExchange for OversizeFirst {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
                // (The view names the known series and an appointment so big its copy will
                // fail the room - the series' answer comes behind it in the batch.)
                return Ok(HttpResponse::new(
                    200,
                    items(
                        "<t:CalendarItem><t:ItemId Id=\"ev-1\" ChangeKey=\"AQ==\"/><t:Start>2026-07-01T08:00:00Z</t:Start>\
                         <t:End>2026-07-01T09:00:00Z</t:End></t:CalendarItem>\
                         <t:CalendarItem><t:ItemId Id=\"ev-big\" ChangeKey=\"AQ==\"/><t:Start>2026-07-02T08:00:00Z</t:Start>\
                         <t:End>2026-07-02T09:00:00Z</t:End></t:CalendarItem>\
                         <t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K2\"/><t:Start>2026-07-01T10:00:00Z</t:Start>\
                         <t:End>2026-07-01T11:00:00Z</t:End></t:CalendarItem>",
                    )
                    .into_bytes(),
                ));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"s-flip\"") && body.contains("Id=\"ev-big\"") {
                // (The view's batch: the oversize appointment first - too big for the room -
                // and the series the preliminary read said gone behind it, here and in one.)
                let big = "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:Items><t:CalendarItem><t:ItemId Id=\"ev-big\" ChangeKey=\"AQ==\"/><t:Subject>Big</t:Subject>\
                     <t:Start>2026-07-02T08:00:00Z</t:Start><t:End>2026-07-02T09:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType>\
                     <t:UID>uid-b</t:UID><t:Body BodyType=\"Text\">{}</t:Body></t:CalendarItem></m:Items></m:GetItemResponseMessage>"
                    .replace("{}", &"S".repeat(10_000));
                let flip = "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:Items><t:CalendarItem><t:ItemId Id=\"s-flip\" ChangeKey=\"K2\"/><t:Subject>One-off</t:Subject>\
                     <t:Start>2026-07-01T10:00:00Z</t:Start><t:End>2026-07-01T11:00:00Z</t:End><t:CalendarItemType>Single</t:CalendarItemType>\
                     <t:UID>uid-f</t:UID></t:CalendarItem></m:Items></m:GetItemResponseMessage>";
                let answer = big + flip;
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"s-flip\"") {
                // (The preliminary read asks the known series by name: the server says it has
                // it no more, and the read tells its removal.)
                let gone = error_message("GetItem", "ErrorItemNotFound");
                let answer = if body.contains("Id=\"ev-1\"") { event_whole() + &gone } else { gone };
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = OversizeFirst { inner: PublicServer::new() };
    let request = EwsDirectoryRequest {
        public: vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)],
        series: vec![mailcraft_model::remote::CalendarAsk {
            calendar: "pf-holidays".into(),
            group: mailcraft_model::PUBLIC_GROUP.into(),
            series: vec!["s-flip".into()],
        }],
        ..request()
    };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut events = crate::directory_run::EventsRoom::for_tests(4, 4_096);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut events, &mut crate::directory_run::ContactsRoom::of_public(), &[]))
        .unwrap()
        .ok()
        .unwrap();
    let download = out.events.iter().find(|d| d.calendar == "pf-holidays").expect("the calendar was read");
    assert!(!download.gone.iter().any(|id| id == "s-flip"), "the answer behind the refusal still says the appointment is there: {:?}", download.gone);
    assert!(download.events.iter().all(|e| e.id != "s-flip" && e.id != "ev-big"), "and neither refused copy is kept");
    assert!(!download.complete, "the read stays a part-read: {:?}", download.events.len());
    nothing_written(&server.inner);
}

/// A calendar read that came back incomplete without hitting a limit — an item under another id
/// — is said plainly and leaves the calendar unread: the owner hears the selected calendar only
/// partly came down, rather than nothing at all (#1270 review).
#[test]
fn a_public_calendar_that_came_back_incomplete_is_said() {
    struct WrongId(PublicServer);
    impl HttpExchange for WrongId {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetItem") && body.contains("Id=\"ev-1\"") {
                // (The answer's item stands under another id than was asked for — not this
                // one's answer, so the read is incomplete.)
                let wrong = event_whole().replace("Id=\"ev-1\"", "Id=\"ev-x\"");
                return Ok(HttpResponse::new(200, response("GetItem", &wrong).into_bytes()));
            }
            self.0.exchange(request).await
        }
    }
    let server = WrongId(PublicServer::new());
    let request = EwsDirectoryRequest { public: vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)], ..request() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let events = result.events.iter().find(|d| d.calendar == "pf-holidays").expect("the calendar was read");
    assert!(!events.complete, "an item under another id leaves the download incomplete");
    assert!(result.errors.iter().any(|e| e.contains("all the way")), "the owner hears it, though no limit was hit: {:?}", result.errors);
    assert!(result.public_unread, "a calendar that only partly came down isn't read");
    assert!(result.calendars.unwrap().complete, "the account's own list came whole all the same");
}

/// The account's own list came whole but a picked public calendar refused its read: the list
/// keeps the pick's descriptor and stays whole, the result says a picked calendar is unread, and
/// no download is sent, so the cached events stand (#1365, #3184 review).
#[test]
fn a_public_calendar_whose_read_failed_is_said_to_be_unread() {
    struct ViewFails(PublicServer);
    impl HttpExchange for ViewFails {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:CalendarView") && body.contains("Id=\"pf-holidays\"") {
                let err = r#"<m:FindItemResponseMessage ResponseClass="Error"><m:MessageText>cannot view</m:MessageText><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:FindItemResponseMessage>"#;
                return Ok(HttpResponse::new(200, response("FindItem", err).into_bytes()));
            }
            self.0.exchange(request).await
        }
    }
    let server = ViewFails(PublicServer::new());
    let request = EwsDirectoryRequest { public: vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)], ..request() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let list = result.calendars.expect("the account's list came in");
    assert!(
        list.calendars.iter().any(|c| c.id == "pf-holidays" && c.group == mailcraft_model::PUBLIC_GROUP),
        "the pick keeps its descriptor: {:?}",
        list.calendars
    );
    assert!(result.public_unread, "a picked calendar couldn't be read, and the result says so");
    assert!(result.public_only && !result.errors.is_empty(), "and that nothing else went wrong");
    assert!(list.complete, "the account's own list came whole all the same (#3184 review)");
    assert!(!result.events.iter().any(|d| d.calendar == "pf-holidays"), "no download for the failed read: the cached events stand");
}

#[test]
fn a_wide_public_tree_spends_the_folder_budget_rather_than_the_request_cap() {
    let server = PublicServer { wide: true, ..PublicServer::new() };
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    assert!(result.public_listing.unwrap().len() <= mailcraft_model::MAX_PUBLIC_LISTING);
    // (The walk was cut where its budget ran out: folders stayed unlooked at, and the listing
    // says so instead of passing as the whole tree (#1365 review).)
    assert!(result.public_partial);
    let roots = server.asked().iter().filter(|b| b.contains("publicfoldersroot")).count();
    let children = server.asked().iter().filter(|b| b.contains("Id=\"pf-")).count();
    // (Pages of two hundred folders spend the budget of two thousand folders to look at after
    // ten of them - and a reader that stopped at the result cap after two pages would pass a
    // mere upper bound. The budget, not the cap, must end the walk: all ten root pages asked,
    // and no descent into their children.)
    assert_eq!(roots, MAX_LOOKED_AT / PAGE as usize, "the walk spends the look budget to its last folder: {roots} root pages");
    assert_eq!(children, 0, "the budget was spent on root pages: no child is asked about");
    nothing_written(&server);
}

#[test]
fn a_public_page_of_entries_that_are_no_folders_still_moves_the_listing_on() {
    let server = PublicServer { junk_pages: true, ..PublicServer::new() };
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    let listing = result.public_listing.unwrap();
    // (The first page was all entries without a folder id; the walk stepped over it instead of
    // stopping, so what the pages after it hold is still found.)
    assert!(listing.iter().any(|f| f.id == "pf-holidays"), "{listing:?}");
    // (A page carried entries it couldn't read as folders: the listing says it didn't see the
    // whole tree, instead of promising one it only half saw (#1270 review).)
    assert!(result.public_partial);
    nothing_written(&server);
}

#[test]
fn a_walk_that_ends_on_unreadable_entries_doesnt_report_an_empty_tree() {
    let server = PublicServer { junk_last: true, ..PublicServer::new() };
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    let listing = result.public_listing.unwrap();
    // (The one page was the last and its entry couldn't be read as a folder: an empty listing
    // with no notice would read as a public-folder tree with nothing in it, when the entry may
    // have been a folder the owner can see (#1270 review).)
    assert!(listing.is_empty(), "{listing:?}");
    assert!(result.public_partial, "the listing says it didn't see the whole tree");
    nothing_written(&server);
}

#[test]
fn a_server_of_unreadable_pages_without_end_is_asked_only_to_the_request_cap() {
    let server = PublicServer { junk_forever: true, ..PublicServer::new() };
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    assert!(result.public_listing.unwrap().is_empty());
    let public = server.asked().iter().filter(|b| b.contains("publicfoldersroot") || b.contains("Id=\"pf-")).count();
    // (The pages move by their listed count without ever giving something to look at: only the
    // request cap, checked before each page, ends that.)
    assert!(public <= MAX_REQUESTS, "{public} requests");
    nothing_written(&server);
}

#[test]
fn a_public_calendar_is_read_for_its_own_stretch_and_the_accounts_for_the_one_on_screen() {
    let server = PublicServer::new();
    let public = vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)];
    let (public_from, public_to) = (1_786_000_000, 1_826_000_000);
    let result = run(&server, &EwsDirectoryRequest { public, public_from, public_to, from: 1_794_000_000, to: 1_796_000_000, ..request() });
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let events = result.events.iter().find(|d| d.calendar == "pf-holidays").unwrap();
    assert_eq!((events.from, events.to), (public_from, public_to));
    let views: Vec<String> = server.asked().into_iter().filter(|body| body.contains("CalendarView")).collect();
    let start = |at: i64| format!("StartDate=\"{}\"", mailcraft_time::format_iso_utc(at));
    let end = |at: i64| format!("EndDate=\"{}\"", mailcraft_time::format_iso_utc(at));
    // (Both dates of each request, not just the download's own from and to: a public view sent
    // with the account's end date would leave the later days unread (#1365 review).)
    assert!(
        views.iter().any(|body| body.contains("pf-holidays") && body.contains(&start(public_from)) && body.contains(&end(public_to))),
        "{views:?}"
    );
    // (At least one own view must stand there: a `.all()` over none would pass a regression
    // that read only the picked public calendar (#1270 review).)
    let own: Vec<&String> = views.iter().filter(|body| !body.contains("pf-holidays")).collect();
    assert!(!own.is_empty(), "the account's own calendars are read as well: {views:?}");
    assert!(
        own.iter().all(|body| body.contains(&start(1_794_000_000)) && body.contains(&end(1_796_000_000))),
        "the account's own calendar is read for the stretch on screen: {views:?}"
    );
    nothing_written(&server);
}

#[test]
fn a_tree_that_ends_in_leaf_folders_at_the_last_level_stays_whole() {
    let server = PublicServer { deep_whole: true, ..PublicServer::new() };
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    let listing = result.public_listing.unwrap();
    assert!(listing.iter().any(|f| f.id == "pf-deep-cal"), "{listing:?}");
    // (The last level held only known leaves: nothing waited below the depth cap.)
    assert!(!result.public_partial);
    nothing_written(&server);
}

#[test]
fn a_public_tree_fuller_than_the_listing_keeps_says_it_was_cut() {
    let server = PublicServer { cap_full: true, ..PublicServer::new() };
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    let listing = result.public_listing.unwrap();
    // (301 calendars in the tree, 300 in a listing: the one left out is not taken for absence,
    // the listing says it was cut (#1365 review).)
    assert_eq!(listing.len(), mailcraft_model::MAX_PUBLIC_LISTING);
    assert!(result.public_partial);
    // (The pages step onto the last folder listed once and stop there: a walk that asked
    // 0 again — a page it already had, whose ids the dedup hides — or leapt past the seam would
    // leave this listing just as full and just as partial (#1270 review).)
    let asked = server.asked();
    let pages: Vec<String> = asked
        .iter()
        .filter(|b| b.contains("<m:FindFolder") && b.contains("publicfoldersroot"))
        .map(|b| {
            let after = &b[b.find("Offset=\"").unwrap() + "Offset=\"".len()..];
            after.split('"').next().unwrap_or_default().to_owned()
        })
        .collect();
    assert_eq!(pages, ["0", "199"], "one page at the seam, which the last folder shows: {pages:?}");
    nothing_written(&server);
}

/// A server that says the view holds nine folders and that the walk has seen the end of them,
/// while its page carries none: the counted folders stay unseen behind the empty answer, and an
/// empty listing from there is not a tree with nothing in it (#1270 review).
#[test]
fn an_empty_page_that_claims_a_fuller_ended_view_is_not_an_empty_tree() {
    let server = PublicServer { empty_promises_more: true, ..PublicServer::new() };
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    let listing = result.public_listing.unwrap();
    assert!(listing.is_empty(), "{listing:?}");
    assert!(result.public_partial, "the folders behind the empty page stayed unseen: {listing:?}");
    nothing_written(&server);
}

#[test]
fn a_picked_public_calendar_has_its_place_among_many_own_ones() {
    let server = PublicServer { full: true, ..PublicServer::new() };
    let public = vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)];
    let result = run(&server, &EwsDirectoryRequest { public, ..request() });
    let list = result.calendars.unwrap();
    // (The account has as many calendars of its own as a list holds: the picked public one has a
    // place beside them, and each of them is listed and read all the same (#3184 review).)
    let own = |group: &str| group != mailcraft_model::PUBLIC_GROUP;
    assert_eq!(list.calendars.iter().filter(|c| own(&c.group)).count(), mailcraft_model::remote::MAX_REMOTE_CALENDARS);
    assert_eq!(result.events.iter().filter(|d| own(&d.group)).count(), mailcraft_model::remote::MAX_REMOTE_CALENDARS);
    assert!(list.calendars.iter().any(|c| c.id == "pf-holidays"));
    assert!(list.complete && !result.public_unread, "{:?}", result.errors);
    nothing_written(&server);
}

#[test]
fn a_pick_whose_id_stands_for_an_own_calendar_the_list_left_out_is_refused() {
    let server = PublicServer::new();
    // (An own calendar past the last place has none in the list: a pick carrying its id collides
    // with it all the same — the run learned the id from the folder listing that read the
    // inventory, even though the list itself doesn't carry it (#1270 review).)
    let public = vec![picked("own-100", "Look-alike", PublicFolderKind::Calendar)];
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let request = EwsDirectoryRequest { public, ..request() };
    let mut result = EwsDirectoryResult::default();
    let mut events = crate::directory_run::EventsRoom::new();
    let mut run = public_run(&client, &server);
    crate::standin::block_on(run.public_folders(
        &request,
        &mut result,
        &mut events,
        &mut crate::directory_run::ContactsRoom::of_public(),
        &["own-100".to_owned()],
    ))
    .unwrap()
    .ok()
    .unwrap();
    assert!(!result.public_unread);
    let list = result.calendars.unwrap();
    assert!(list.calendars.is_empty(), "{:?}", list.calendars);
    assert!(!list.complete, "the list says the pick didn't come through");
    assert!(result.errors.iter().any(|e| e.contains("its id stands for one of the account's own calendars")), "{:?}", result.errors);
    // (Nothing is asked for the refused pick: no download takes its id as a public calendar.)
    assert!(result.events.is_empty(), "{:?}", result.events);
    nothing_written(&server);
}

/// A terminal page that ends the view while counting more than it brought: the folders beyond
/// its reach stay unseen, and the listing says it isn't the whole tree even though the page
/// wasn't empty (#1270 review).
#[test]
fn a_terminal_page_counting_more_than_it_brought_leaves_the_tree_partial() {
    let server = PublicServer { full_promises_more: true, ..PublicServer::new() };
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    let listing = result.public_listing.unwrap();
    assert_eq!(listing.len(), 1, "the folder it did bring is listed");
    assert!(result.public_partial, "the folder it counted beyond its reach says the tree isn't whole");
    nothing_written(&server);
}

#[test]
fn a_page_that_lists_nothing_without_an_end_leaves_the_tree_partial() {
    let server = PublicServer { empty_page: true, ..PublicServer::new() };
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    // (The page held nothing and didn't say it was the last: the walk can't move past it, and
    // whatever waits beyond stays unseen — an empty listing would otherwise read as a tree with
    // nothing in it (#1270 review).)
    assert!(result.public_listing.unwrap().is_empty());
    assert!(result.public_partial, "a walk stopped at a page that lists nothing says it isn't the whole tree");
    nothing_written(&server);
}

/// A terminal folder page counting fewer folders than the rows the walk reached contradicts the
/// listing as a larger count does; an empty page with a count of zero is an empty tree (#1270
/// review).
#[test]
fn a_terminal_total_below_the_rows_reached_makes_the_listing_partial() {
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a"], "0", true)] });
    assert_eq!(found, ["pf-a"], "the folder it brought stands");
    assert!(cut, "the count says none: the listing moved");
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "2", true)] });
    assert_eq!(found.len(), 2);
    assert!(!cut, "a count that matches the rows is whole");
}

/// A folder listing answered by offset: `(offset, folder ids, TotalItemsInView as the server
/// says it — empty for a page that says no count at all — last page)` — the pages of a root
/// without anything below it.
struct FolderPager {
    pages: &'static [(u32, &'static [&'static str], &'static str, bool)],
}

impl HttpExchange for FolderPager {
    fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        assert!(body.contains("<m:FindFolder"), "only the folder listing is asked for here: {body}");
        let off: u32 = body.split("Offset=\"").nth(1).and_then(|r| r.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
        let (ids, total, last) = self.pages.iter().find(|p| p.0 == off).map(|p| (p.1, p.2, p.3)).unwrap_or((&[], "0", true));
        let xml: String = ids.iter().map(|id| folder(id, id, "IPF.Contact", 0)).collect();
        let total_attr = if total.is_empty() { String::new() } else { format!(" TotalItemsInView=\"{total}\"") };
        let answer = response(
            "FindFolder",
            &format!(
                "<m:FindFolderResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                 <m:RootFolder IndexedPagingOffset=\"0\"{total_attr} IncludesLastItemInRange=\"{last}\"><t:Folders>{xml}</t:Folders></m:RootFolder>\
                 </m:FindFolderResponseMessage>"
            ),
        );
        std::future::ready(Ok(HttpResponse::new(200, answer.into_bytes())))
    }
}

fn walk_folders(pager: &FolderPager) -> (Vec<String>, bool) {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, pager);
    let Some(Ok((found, cut))) = crate::standin::block_on(run.list_public()) else { panic!("the folders weren't listed") };
    (found.into_iter().map(|f| f.id).collect(), cut)
}

/// A parent whose later page reports another total than its first says the listing moved between
/// the requests: a folder deleted meanwhile moves the ones after it up, the page that stepped over
/// one is empty and counts what the walk reached, and only the count held to the first page's shows
/// it. The folders found stay; an unmoved listing stays whole (#1270 review).
#[test]
fn a_total_that_changes_between_the_pages_of_a_parent_makes_the_listing_partial() {
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "3", false), (1, &["pf-b"], "2", true)] });
    assert_eq!(found, ["pf-a", "pf-b"], "what the first page brought stands");
    assert!(cut, "the count fell between the pages: a folder was stepped over");
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "3", false), (1, &["pf-b", "pf-c"], "3", true)] });
    assert_eq!(found.len(), 3);
    assert!(!cut, "an unchanged count leaves the listing whole");
}

/// A folder that was deleted between two pages while another was made further down leaves the count as
/// it was: the next page doesn't begin with the folder the one before ended with, and the listing says
/// it isn't the whole tree (CodeRabbit on #3243).
#[test]
fn a_folder_stepped_over_under_an_unchanged_count_makes_the_listing_partial() {
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "3", false), (1, &["pf-c", "pf-d"], "3", true)] });
    assert_eq!(found, ["pf-a", "pf-b", "pf-c", "pf-d"], "what the pages brought stands");
    assert!(cut, "the pages don't meet");
}

/// A folder named twice by the pages of one parent says the order moved between the requests and
/// C was stepped over: the one row stays, and the listing says it isn't the whole tree. Pages
/// that hold still end the listing whole (#1270 review).
#[test]
fn a_folder_repeated_across_pages_makes_the_listing_partial() {
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "4", false), (1, &["pf-b", "pf-a", "pf-d"], "4", true)] });
    assert_eq!(found, ["pf-a", "pf-b", "pf-d"], "each folder once");
    assert!(cut, "the repeat shows the listing moved: C may never have been seen");
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "4", false), (1, &["pf-b", "pf-c", "pf-d"], "4", true)] });
    assert_eq!(found, ["pf-a", "pf-b", "pf-c", "pf-d"]);
    assert!(!cut, "a stable second page leaves the listing whole");
}

/// A terminal page that says `TotalItemsInView="bad"` and brings no folder is not an empty tree:
/// the count is unreadable, not zero. An explicit zero stays a valid empty listing (#1270
/// review).
#[test]
fn an_unreadable_total_is_not_an_empty_tree() {
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &[], "bad", true)] });
    assert!(found.is_empty());
    assert!(cut, "the count is unreadable: the listing can't say the tree is empty");
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &[], "0", true)] });
    assert!(found.is_empty());
    assert!(!cut, "an explicit zero is an empty tree");
}

/// A terminal page that says no count at all is still held to the one an earlier page of the same
/// parent gave: that page counted three folders and the walk reached two, so something stands
/// beyond the silence, and the listing isn't the whole tree. A walk that reached everything the
/// one count spoke of ends whole on a silent last page (#1270 review round 20).
#[test]
fn a_final_page_without_a_total_is_still_held_to_the_one_the_walk_heard() {
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "3", false), (1, &["pf-b"], "", true)] });
    assert_eq!(found, ["pf-a", "pf-b"], "what the first page brought stands");
    assert!(cut, "the count was three, the walk reached two, and the last page went silent");
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "2", false), (1, &["pf-b"], "", true)] });
    assert_eq!(found, ["pf-a", "pf-b"]);
    assert!(!cut, "the walk reached every folder the count spoke of; a silent last page ends it whole");
}

#[test]
fn a_calendar_item_under_another_id_than_was_asked_fails_that_read() {
    // (A response place that brings another appointment than was asked is not an answer for the
    // asked one: it may not stand in for it, and a download that accepted it could remove the
    // cached appointment the server still lists (#1365 review).)
    let server = PublicServer { wrong_item: true, ..PublicServer::new() };
    let public = vec![picked("pf-holidays", "Team / Holidays", PublicFolderKind::Calendar)];
    let result = run(&server, &EwsDirectoryRequest { public, ..request() });
    let events = result.events.iter().find(|d| d.calendar == "pf-holidays").unwrap();
    assert!(events.events.iter().all(|e| e.id != "ev-x"), "an item under another id stands in for nothing");
    assert!(!events.complete, "the asked appointment is unread: the download isn't whole");
    nothing_written(&server);
}

#[test]
fn a_later_view_entry_at_a_newer_version_renews_the_reused_copy() {
    // (A truncated view walks its windows in turn. The first names an appointment at the version
    // the probe read, and the copy is taken over; a later window names it at a newer one — an
    // edit between the reads. The stale copy must give its place back and the appointment be
    // read again (#1365 review).)
    let server = PublicServer { stale_reuse: true, ..PublicServer::new() };
    let public = vec![picked("pf-stale", "Edited while read", PublicFolderKind::Calendar)];
    let result = run(&server, &EwsDirectoryRequest { public, ..request() });
    let events = result.events.iter().find(|d| d.calendar == "pf-stale").unwrap();
    let held: Vec<(&str, &str)> = events.events.iter().map(|e| (e.id.as_str(), e.change_key.as_str())).collect();
    assert_eq!(held, [("ev-s", "K2")], "the newer version the walk saw is what comes down: {events:?}");
    nothing_written(&server);
}

#[test]
fn an_appointment_turned_single_outranks_the_master_read_first() {
    // (The listing's read finds a series; the view finds the same item as a single appointment.
    // A download may not hold both faces of one id and call itself whole: the master gives its
    // place to the newer copy, and the read waits for the next listing to settle (#1365 review).)
    let server = PublicServer { turned_single: true, ..PublicServer::new() };
    let public = vec![picked("pf-turn", "Turned", PublicFolderKind::Calendar)];
    let result = run(&server, &EwsDirectoryRequest { public, ..request() });
    let events = result.events.iter().find(|d| d.calendar == "pf-turn").unwrap();
    let ids: Vec<&str> = events.events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["ev-t"], "one face of the id, not two: {events:?}");
    assert_eq!(events.events[0].kind, mailcraft_model::remote::RemoteEventKind::Single, "the newer face stands");
    assert!(!events.complete, "which it is waits for the next listing");
    nothing_written(&server);
}

#[test]
fn a_child_that_stops_answering_between_pages_leaves_the_listing_short() {
    // (A branch of the public tree answers one page of its children and won't have anything to
    // do with the next: what the pages after would have brought stays unseen, and the listing
    // may not read as the whole tree over it (#1365 review).)
    let server = PublicServer { denied_child_page: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let (folders, cut) = crate::standin::block_on(run.list_public()).unwrap().ok().unwrap();
    assert!(cut, "one branch's pages stopped mid-way: the tree isn't said whole");
    assert!(folders.iter().any(|f| f.id == "pf-holidays"), "what the answered pages brought stands: {folders:?}");
    nothing_written(&server);
}

#[test]
fn the_copy_of_a_turned_appointment_may_take_the_masters_room() {
    // (Room for two events: the listing's read gives one to the master. The view names a new
    // appointment and the turned one: the new copy takes the last free place, and the copy of
    // the turned appointment fits only once the master's charge steps aside for it. The copy
    // takes the place; the master stands in no room another copy has paid for (#1365 review).)
    let server = PublicServer { turned_single: true, turned_tight: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut request = request();
    request.public = vec![picked("pf-turn", "Turned", PublicFolderKind::Calendar)];
    let mut run = public_run(&client, &server);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut events = crate::directory_run::EventsRoom::for_tests(2, 1 << 20);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut events, &mut crate::directory_run::ContactsRoom::of_public(), &[]))
        .unwrap()
        .ok()
        .unwrap();
    let download = out.events.iter().find(|d| d.calendar == "pf-turn").unwrap();
    let turned = download.events.iter().find(|e| e.id == "ev-t").unwrap_or_else(|| panic!("the turned appointment is here: {:?}", download.events));
    assert_eq!(turned.kind, mailcraft_model::remote::RemoteEventKind::Single, "the copy took the master's room");
    assert_eq!(turned.change_key, "K2", "the newer version stands");
    let mut ids: Vec<&str> = download.events.iter().map(|e| e.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["ev-t", "ev-u"], "one copy of each: the replacement spent the master's place, not the other appointment's");
    assert!(!download.complete, "which it is waits for the next listing");
}

#[test]
fn a_copy_that_fails_the_byte_budget_gives_the_masters_place_back() {
    // (The turned single is so big that its copy doesn't fit the byte budget: the room says
    // stop. The master that stepped aside still fits the room it freed - the stop flag must
    // not cost it its place, or the first sync would bring neither face of the id (#1270
    // review).)
    let server = PublicServer { turned_single: true, turned_big: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut request = request();
    request.public = vec![picked("pf-turn", "Turned", PublicFolderKind::Calendar)];
    let mut run = public_run(&client, &server);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut events = crate::directory_run::EventsRoom::for_tests(2, 4096);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut events, &mut crate::directory_run::ContactsRoom::of_public(), &[]))
        .unwrap()
        .ok()
        .unwrap();
    let download = out.events.iter().find(|d| d.calendar == "pf-turn").unwrap();
    let turned = download.events.iter().find(|e| e.id == "ev-t").unwrap_or_else(|| {
        panic!("the master stands again where the copy didn't fit: {:?}", download.events.iter().map(|e| (&e.id, e.kind)).collect::<Vec<_>>())
    });
    assert_eq!(turned.kind, mailcraft_model::remote::RemoteEventKind::SeriesMaster, "the master came back, the oversize copy didn't");
    assert_eq!(turned.change_key, "K1", "the listing's version of the master");
    assert!(!download.complete, "the copy the budget refused waits for the next read");
}

#[test]
fn a_public_calendar_under_an_own_calendars_id_is_refused() {
    // (One folder id from two stores: the engine keeps the own descriptor and would take the
    // public download for that calendar's - the owner's own calendar turned read-only and its
    // cached appointments gone when the public download doesn't hold them. The pick is refused
    // before its descriptor or its events (#1365 review).)
    let server = PublicServer::new();
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut request = request();
    request.public = vec![picked("pf-holidays", "Holidays", PublicFolderKind::Calendar)];
    let mut out = mailcraft_model::sync::EwsDirectoryResult {
        calendars: Some(mailcraft_model::remote::CalendarsDownload {
            account: request.account,
            email: request.email.clone(),
            complete: true,
            calendars: vec![mailcraft_model::remote::RemoteCalendar {
                id: "pf-holidays".to_owned(),
                name: "My own holidays".to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut run = public_run(&client, &server);
    let mut events = crate::directory_run::EventsRoom::new();
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut events, &mut crate::directory_run::ContactsRoom::of_public(), &[]))
        .unwrap()
        .ok()
        .unwrap();
    let list = out.calendars.unwrap();
    assert_eq!(
        list.calendars.len(),
        1,
        "the own descriptor stands alone: {:?}",
        list.calendars.iter().map(|c| (&c.id, &c.group)).collect::<Vec<_>>()
    );
    assert_eq!(list.calendars[0].group, "", "the own one, not the public group");
    assert!(out.events.iter().all(|d| d.calendar != "pf-holidays"), "no public download under the own calendar's id");
    assert!(!list.complete, "the list says it isn't whole");
    assert!(out.errors.iter().any(|e| e.contains("own calendars")), "the refusal is said: {:?}", out.errors);
    nothing_written(&server);
}

#[test]
fn a_failed_public_calendar_is_unread_and_holds_no_own_calendar_back() {
    // (The other side of the same line: a calendar the run couldn't read leaves the days unread,
    // which the retry of an own calendar doesn't mend (#1365 review); the list of the account's
    // own calendars is whole or not without it (#3184 review).)
    let server = PublicServer { deny_calendar: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut request = request();
    request.public = vec![picked("pf-holidays", "Holidays", PublicFolderKind::Calendar)];
    let mut run = public_run(&client, &server);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut events = crate::directory_run::EventsRoom::of_public();
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut events, &mut crate::directory_run::ContactsRoom::of_public(), &[]))
        .unwrap()
        .ok()
        .unwrap();
    assert!(out.public_unread, "a calendar that couldn't be read is unread, no more");
    assert!(out.errors.iter().any(|e| e.contains("calendar")), "and is said: {:?}", out.errors);
}

#[test]
fn a_busy_server_gets_no_more_requests_than_the_walk_may_make() {
    let server = PublicServer { junk_forever: true, busy: true, ..PublicServer::new() };
    let mut request = request();
    request.calendars = false;
    request.contacts = false;
    request.browse_public = true;
    let result = run(&server, &request);
    let sent = server.asked().iter().filter(|b| b.contains("<m:FindFolder") && (b.contains("publicfoldersroot") || b.contains("Id=\"pf-"))).count();
    assert_eq!(sent, 200);
    assert!(result.public_listing.is_some() && result.public_partial);
}

#[test]
fn a_public_calendar_asked_for_days_before_1970_is_read_for_them() {
    let server = PublicServer::new();
    let mut request = request();
    (request.from, request.to) = (-2_678_400, -86_400);
    request.public = vec![picked("pf-holidays", "Holidays", PublicFolderKind::Calendar)];
    run(&server, &request);
    let view = server.asked().into_iter().find(|body| body.contains("CalendarView") && body.contains("pf-holidays")).expect("a view");
    assert!(view.contains("StartDate=\"1969-12-01"), "{view}");
}

#[test]
fn a_public_stretch_that_starts_at_the_epoch_is_read_for_itself() {
    let server = PublicServer::new();
    let mut request = request();
    (request.from, request.to) = (0, 86_400);
    (request.public_from, request.public_to) = (0, 100 * 86_400);
    request.public = vec![picked("pf-holidays", "Holidays", PublicFolderKind::Calendar)];
    run(&server, &request);
    let view = server.asked().into_iter().find(|body| body.contains("CalendarView") && body.contains("pf-holidays")).expect("a view");
    assert!(view.contains("EndDate=\"1970-04-11"), "{view}");
}

#[test]
fn the_asked_for_listing_is_made_before_the_picked_folders_are_read() {
    let server = PublicServer::new();
    let mut request = request();
    request.browse_public = true;
    request.public = vec![picked("pf-holidays", "Holidays", PublicFolderKind::Calendar)];
    run(&server, &request);
    let asked = server.asked();
    let listing = asked.iter().position(|body| body.contains("publicfoldersroot")).expect("listed");
    let read = asked.iter().position(|body| body.contains("Id=\"pf-holidays\"") && body.contains("<m:FindItem")).expect("read");
    assert!(listing < read, "{listing} {read}");
}

#[test]
fn a_folder_page_that_does_not_say_it_is_the_last_has_not_ended() {
    let xml = folders_raw("", 0, true).replace(" IncludesLastItemInRange=\"true\"", "");
    let find = crate::folder::FindFolder::new(crate::DistinguishedFolder::PublicFoldersRoot, false, 0, 10);
    let page = find.answer(&crate::reply::Reply::parse(xml.as_bytes()).unwrap()).unwrap();
    assert!(!page.last);
}

#[test]
fn the_last_request_allowed_is_not_asked_again_in_an_older_version() {
    let server = PublicServer { junk_forever: true, old_at_cap: true, ..PublicServer::new() };
    let mut request = request();
    request.calendars = false;
    request.contacts = false;
    request.browse_public = true;
    let result = run(&server, &request);
    assert_eq!(server.listed_public(), 200);
    assert!(result.public_listing.is_some() && result.public_partial);
}

#[test]
fn a_listing_the_run_never_came_to_is_said_to_have_been_tried() {
    struct Down;
    impl HttpExchange for Down {
        fn exchange(&self, _: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
            std::future::ready(Ok(HttpResponse::new(401, Vec::new())))
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut request = request();
    request.browse_public = true;
    let result = crate::standin::block_on(crate::sync_directory(&client, &Down, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.public_browsed && result.public_listing.is_none());
}

#[test]
fn a_server_busy_for_the_last_time_at_the_cap_still_leaves_what_was_found() {
    let server = PublicServer { junk_forever: true, busy_at_cap: true, ..PublicServer::new() };
    let mut request = request();
    request.calendars = false;
    request.contacts = false;
    request.browse_public = true;
    let result = run(&server, &request);
    assert_eq!(server.listed_public(), 200);
    assert!(result.public_partial, "{:?}", result.errors);
    assert_eq!(result.public_listing.unwrap().iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["pf-early"]);
    assert_eq!(result.busy_for, None);
}

const REPLICA: &str = "1ec2a236-ed93-4f88-b9c6-33e63fa4aa44";

/// What a server that routes public folder requests says of where they go.
fn routing_answer(body: &str) -> Option<String> {
    let setting = |name: &str, value: &str| format!("<UserSetting><Name>{name}</Name><Value>{value}</Value></UserSetting>");
    if body.contains("GetUserSettingsRequestMessage") {
        return Some(format!(
            "<a><UserSettings>{}{}</UserSettings></a>",
            setting("PublicFolderInformation", "tree@example.org"),
            setting("InternalRpcClientServer", "hierarchy@example.org")
        ));
    }
    if body.contains("<EMailAddress>") {
        return body.contains(REPLICA).then(|| {
            "<Autodiscover><Response><User><AutoDiscoverSMTPAddress>items@example.org</AutoDiscoverSMTPAddress></User></Response></Autodiscover>"
                .to_owned()
        });
    }
    if body.contains("0x6698") {
        // (The GUID and its closing zero, as base64.)
        let value = "MWVjMmEyMzYtZWQ5My00Zjg4LWI5YzYtMzNlNjNmYTRhYTQ0AA==";
        // (Each answer names the folder it answers: a replica answer that doesn't is no route
        // for anybody (#1270 review).)
        let one = |id: &str| {
            format!(
                "<m:GetFolderResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Folders><t:Folder>\
                 <t:FolderId Id=\"{id}\" ChangeKey=\"AQ==\"/>\
                 <t:ExtendedProperty><t:ExtendedFieldURI PropertyTag=\"0x6698\" PropertyType=\"Binary\"/><t:Value>{value}</t:Value></t:ExtendedProperty>\
                 </t:Folder></m:Folders></m:GetFolderResponseMessage>"
            )
        };
        let mut answers = String::new();
        let mut rest = body;
        while let Some(i) = rest.find("<t:FolderId Id=\"") {
            let tail = &rest[i + "<t:FolderId Id=\"".len()..];
            let end = tail.find('"').unwrap_or(tail.len());
            answers.push_str(&one(&tail[..end]));
            rest = &tail[end..];
        }
        return Some(response("GetFolder", &answers));
    }
    None
}

#[test]
fn public_folder_requests_carry_the_fields_that_route_them_and_others_do_not() {
    let server = PublicServer { routing: true, ..PublicServer::new() };
    let mut request = request();
    request.browse_public = true;
    request.public = vec![picked("pf-holidays", "Holidays", PublicFolderKind::Calendar)];
    run(&server, &request);
    let sent = server.sent.lock().unwrap().clone();
    let with = |pick: &dyn Fn(&str) -> bool| {
        let found: Vec<(String, String)> = sent.iter().filter(|(_, body, ..)| pick(body)).map(|(_, _, a, m)| (a.clone(), m.clone())).collect();
        assert!(!found.is_empty());
        found
    };
    let tree = ("tree@example.org".to_owned(), "hierarchy@example.org".to_owned());
    let items = ("items@example.org".to_owned(), "items@example.org".to_owned());
    assert!(with(&|b| b.contains("<m:FindFolder") && b.contains("publicfoldersroot")).iter().all(|f| *f == tree));
    // (The level below the root is asked for too, and carries the same headers: a route that
    // reached only the first request would drop the walk into un routed requests (#1365
    // review).)
    assert!(with(&|b| b.contains("<m:FindFolder") && b.contains("Id=\"pf-team\"")).iter().all(|f| *f == tree), "the nested level is routed too");
    assert!(with(&|b| b.contains("0x6698")).iter().all(|f| *f == tree));
    assert!(with(&|b| b.contains("<m:FindItem") && b.contains("pf-holidays")).iter().all(|f| *f == items));
    // (The whole read travels with the listing it came from (#1365 review).)
    assert!(with(&|b| b.contains("<m:GetItem") && b.contains("ev-1")).iter().all(|f| *f == items), "the whole read is routed too");
    let none = (String::new(), String::new());
    assert!(with(&|b| b.contains("msgfolderroot")).iter().all(|f| *f == none), "the account's own requests");
    // Autodiscover is asked at the account's own server and nowhere else: both request types
    // are named by body, so one sent to another URL — and answered there by the fixture's
    // body-first routing — cannot slip past this check (#1365 review).
    let settings: Vec<&String> = sent.iter().filter(|(_, body, ..)| body.contains("GetUserSettingsRequestMessage")).map(|(url, ..)| url).collect();
    let replica: Vec<&String> = sent.iter().filter(|(_, body, ..)| body.contains("<EMailAddress>")).map(|(url, ..)| url).collect();
    assert!(
        !settings.is_empty() && !replica.is_empty(),
        "both kinds of autodiscover are asked: {:?}",
        sent.iter().map(|(u, ..)| u).collect::<Vec<_>>()
    );
    assert!(settings.iter().all(|url| url.as_str() == "http://127.0.0.1/autodiscover/autodiscover.svc"), "{settings:?}");
    assert!(replica.iter().all(|url| url.as_str() == "http://127.0.0.1/autodiscover/autodiscover.xml"), "{replica:?}");
    nothing_written(&server);
}

/// The routing lookups - both Autodiscover ones and the replica `GetFolder` - are optional
/// requests: a POX endpoint that rejects its own handshake, a backend with a certificate nobody
/// accepts, or an NTLM reconnect that fails on the way must not count as the run's sign-in
/// trouble, while the requests that carry the mail, calendars and books stay required (#1270
/// review).
#[test]
fn the_routing_lookups_are_optional_and_the_content_reads_are_not() {
    let server = PublicServer { routing: true, ..PublicServer::new() };
    let mut request = request();
    request.browse_public = true;
    request.public = vec![picked("pf-holidays", "Holidays", PublicFolderKind::Calendar)];
    run(&server, &request);
    let sent = server.sent.lock().unwrap().clone();
    let optional = server.optional.lock().unwrap().clone();
    assert_eq!(sent.len(), optional.len());
    let flags =
        |pick: &dyn Fn(&str) -> bool| -> Vec<bool> { sent.iter().zip(&optional).filter(|((_, body, ..), _)| pick(body)).map(|(_, o)| *o).collect() };
    let settings = flags(&|b| b.contains("GetUserSettingsRequestMessage"));
    let replica = flags(&|b| b.contains("<EMailAddress>"));
    assert!(!settings.is_empty() && settings.iter().all(|o| *o), "the settings lookup is optional: {settings:?}");
    assert!(!replica.is_empty() && replica.iter().all(|o| *o), "the replica mailbox's lookup is optional too: {replica:?}");
    let lookup = flags(&|b| b.contains("<m:GetFolder") && b.contains("0x6698"));
    assert!(!lookup.is_empty() && lookup.iter().all(|o| *o), "the replica GetFolder is optional like the lookups beside it: {lookup:?}");
    let ews = flags(&|b| b.contains("<m:FindFolder") || b.contains("<m:FindItem"));
    assert!(!ews.is_empty() && ews.iter().all(|o| !*o), "the EWS requests stay required: {ews:?}");
    // (Nothing else travels as optional: a `GetItem` that became optional would hide its
    // failure's sign-in diagnostic on desktop, and an ordinary `GetFolder` likewise. Both are
    // required, and the fixture must have sent each — an assertion over nothing proves
    // nothing (#1270 review round 21).)
    let ordinary_folder = flags(&|b| b.contains("<m:GetFolder") && !b.contains("0x6698"));
    let whole_read = flags(&|b| b.contains("<m:GetItem"));
    assert!(
        !ordinary_folder.is_empty() && ordinary_folder.iter().all(|o| !*o),
        "the ordinary GetFolder is required and was sent: {ordinary_folder:?}"
    );
    assert!(!whole_read.is_empty() && whole_read.iter().all(|o| !*o), "the whole read is required and was sent: {whole_read:?}");
    // (And no captured request outside the three routing lookups is optional.)
    let known_optional =
        |b: &str| b.contains("GetUserSettingsRequestMessage") || b.contains("<EMailAddress>") || (b.contains("<m:GetFolder") && b.contains("0x6698"));
    let rest: Vec<bool> = sent.iter().zip(&optional).filter(|((_, body, ..), _)| !known_optional(body)).map(|(_, o)| *o).collect();
    assert!(!rest.is_empty() && rest.iter().all(|o| !*o), "every request outside the routing lookups is required: {rest:?}");
}

#[test]
fn a_server_that_says_nothing_of_routing_is_asked_without_the_fields() {
    let server = PublicServer::new();
    let mut request = request();
    request.browse_public = true;
    request.public = vec![picked("pf-holidays", "Holidays", PublicFolderKind::Calendar)];
    let result = run(&server, &request);
    assert!(result.public_listing.is_some() && result.events.iter().any(|d| d.calendar == "pf-holidays"));
    assert!(server.sent.lock().unwrap().iter().all(|(_, _, anchor, mailbox)| anchor.is_empty() && mailbox.is_empty()));
}

#[test]
fn a_replica_lookup_that_refuses_the_sign_in_leaves_the_read_to_go_through() {
    // (The replica lookup is a convenience for the routing fields: a server that won't take the
    // sign-in for it loses the fields, not the read. The run goes on asking the public folders
    // without them rather than ending in a sign-in trouble the account itself never had (#1270
    // review).)
    let server = PublicServer { routing: true, replica_auth: true, ..PublicServer::new() };
    let mut request = request();
    request.browse_public = true;
    request.public = vec![picked("pf-holidays", "Holidays", PublicFolderKind::Calendar)];
    let result = run(&server, &request);
    assert!(!result.auth_refused, "the lookup's refusal is not the run's sign-in trouble: {:?}", result.errors);
    assert!(result.public_listing.is_some(), "the listing is still made");
    assert!(result.events.iter().any(|d| d.calendar == "pf-holidays"), "the picked calendar is still read");
    assert!(server.asked().iter().any(|b| b.contains("0x6698")), "the lookup was really tried");
    // (The lookup itself travels with the hierarchy's fields — that request is the one that
    // failed. Everything the read sends afterwards carries none.)
    assert!(
        server
            .sent
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, body, ..)| body.contains("<m:FindItem") || body.contains("<m:GetItem"))
            .all(|(_, _, anchor, mailbox)| anchor.is_empty() && mailbox.is_empty()),
        "after the refusal the item requests go without routing fields"
    );
    nothing_written(&server);
}

/// The replica lookup only ever supplies routing fields, so a lookup the server answers with
/// 403 — or whose certificate the transport turns down — must not end the run before the picked
/// folders are read: their own requests carry their own sign-in and certificate checks and go
/// through without the fields (#1270 review round 19).
#[test]
fn a_replica_lookup_answered_403_or_tls_leaves_the_read_to_go_through() {
    for refused in ["403", "tls"] {
        let server = PublicServer { routing: true, replica_line: refused == "403", replica_tls: refused == "tls", ..PublicServer::new() };
        let mut request = request();
        request.browse_public = true;
        request.public = vec![picked("pf-holidays", "Holidays", PublicFolderKind::Calendar)];
        let result = run(&server, &request);
        assert!(!result.auth_refused, "the lookup's {refused} is not the run's sign-in trouble: {:?}", result.errors);
        assert!(result.public_listing.is_some(), "the listing is still made");
        assert!(result.events.iter().any(|d| d.calendar == "pf-holidays"), "the picked calendar is still read");
        assert!(server.asked().iter().any(|b| b.contains("0x6698")), "the lookup was really tried");
        assert!(
            server
                .sent
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, body, ..)| body.contains("<m:FindItem") || body.contains("<m:GetItem"))
                .all(|(_, _, anchor, mailbox)| anchor.is_empty() && mailbox.is_empty()),
            "after the refused lookup the item requests go without routing fields"
        );
        nothing_written(&server);
    }
}

#[test]
fn two_deep_folders_whose_cut_labels_read_alike_get_their_whole_paths() {
    // (The cap keeps a label short for the picker, and two parents that differ only at their far
    // ends lose exactly that difference under it: the picker would show one label for two
    // folders and the owner couldn't tell which one they picked. A colliding label is rebuilt
    // from the whole path — capped like every other label, since a listing name past the bound
    // the result validator accepts would have the whole directory result thrown away; a row
    // nobody shares its label with stands untouched (#1270 review).)
    let deep_a = format!("A{}", "x".repeat(228));
    let deep_b = format!("B{}", "x".repeat(228));
    let label_a = path_label(&[deep_a.clone(), "Operations".to_owned()], "Holidays");
    let label_b = path_label(&[deep_b.clone(), "Operations".to_owned()], "Holidays");
    assert_eq!(label_a, label_b, "the cap hides what tells the parents apart: {label_a} vs {label_b}");
    let mut found = vec![
        PublicFolder { id: "pf-a".to_owned(), name: label_a, kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-b".to_owned(), name: label_b, kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-c".to_owned(), name: path_label::<String>(&[], "Alone"), kind: PublicFolderKind::Contacts },
    ];
    let paths = vec![
        (vec![deep_a, "Operations".to_owned()], "Holidays".to_owned()),
        (vec![deep_b, "Operations".to_owned()], "Holidays".to_owned()),
        (Vec::new(), "Alone".to_owned()),
    ];
    distinct_labels(&mut found, &paths);
    assert_ne!(found[0].name, found[1].name, "the whole paths tell the two folders apart");
    assert_eq!(found[0].name, whole_path_label(&paths[0].0, "Holidays"));
    assert_eq!(found[1].name, whole_path_label(&paths[1].0, "Holidays"));
    assert!(found[0].name.starts_with('A') && found[1].name.starts_with('B'), "each keeps the letter that starts its own path");
    assert_eq!(found[2].name, "Alone", "a row with a label of its own is left as it was");
    // (And every label stays a label the result validator takes: one character past the bound
    // and the whole listing — with everything else the run brought — is refused (#1270 review).)
    for row in &found {
        assert!(row.name.chars().count() <= mailcraft_model::MAX_PUBLIC_NAME, "{} chars: {}", row.name.chars().count(), row.name);
    }
    let result = mailcraft_model::sync::EwsDirectoryResult { public_listing: Some(found), ..Default::default() };
    result.check().expect("the listing is one the engine will take in");
}

/// The whole path's cap keeps its beginning and its end — and two long parents can differ only
/// in the middle it drops, so the fallback still gives them one label and the picker shows the
/// same checkbox text for two calendars. A colliding label gets its distinguishing character
/// back, inside the bound the validator accepts, and the listing goes through validation and
/// into the result the engine applies (#1270 review round 19).
#[test]
fn colliding_labels_whose_difference_fell_in_the_dropped_middle_get_it_back() {
    let deep_a = format!("{}A{}", "x".repeat(130), "x".repeat(109));
    let deep_b = format!("{}B{}", "x".repeat(130), "x".repeat(109));
    let cut_a = path_label(&[deep_a.clone(), "Operations".to_owned()], "Holidays");
    let cut_b = path_label(&[deep_b.clone(), "Operations".to_owned()], "Holidays");
    assert_eq!(cut_a, cut_b, "the short label hides what tells the parents apart: {cut_a} vs {cut_b}");
    let whole_a = whole_path_label(&[deep_a.clone(), "Operations".to_owned()], "Holidays");
    let whole_b = whole_path_label(&[deep_b.clone(), "Operations".to_owned()], "Holidays");
    assert_eq!(whole_a, whole_b, "the whole path drops the middle too — this one needs more: {whole_a}");
    let mut found = vec![
        PublicFolder { id: "pf-a".to_owned(), name: cut_a, kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-b".to_owned(), name: cut_b, kind: PublicFolderKind::Calendar },
    ];
    let paths = vec![(vec![deep_a, "Operations".to_owned()], "Holidays".to_owned()), (vec![deep_b, "Operations".to_owned()], "Holidays".to_owned())];
    distinct_labels(&mut found, &paths);
    assert_ne!(found[0].name, found[1].name, "the differing character stands inside both labels");
    for row in &found {
        assert!(row.name.chars().count() <= mailcraft_model::MAX_PUBLIC_NAME, "{} chars: {}", row.name.chars().count(), row.name);
    }
    let result = mailcraft_model::sync::EwsDirectoryResult { public_listing: Some(found), ..Default::default() };
    result.check().expect("the listing is one the engine will take in");
}

/// A shared ancestor longer than the label's bound buries the differing character behind what
/// both ends of a cut label keep — no cut can show it. Those rows read apart by a stable mark
/// of their path, inside the bound; a folder the server named twice under one parent carries
/// the same mark and keeps the one label no label could tell apart (#1270 review round 19
/// follow-up).
#[test]
fn a_difference_the_bound_buried_behind_both_ends_of_the_label_still_divides_them() {
    let ancestor = "x".repeat(240);
    let deep_a = format!("{}A{}", "x".repeat(130), "x".repeat(109));
    let deep_b = format!("{}B{}", "x".repeat(130), "x".repeat(109));
    let wide_a = format!("{}A{}", "y".repeat(130), "y".repeat(109));
    let wide_b = format!("{}B{}", "y".repeat(130), "y".repeat(109));
    let under = |deep: &str| vec![ancestor.clone(), deep.to_owned(), "Operations".to_owned()];
    let cut = |deep: &str| path_label(&under(deep), "Holidays");
    assert_eq!(cut(&deep_a), cut(&deep_b), "the short label hides the first pair: {} vs {}", cut(&deep_a), cut(&deep_b));
    assert_eq!(cut(&wide_a), cut(&wide_b), "… as it hides the wide one: {} vs {}", cut(&wide_a), cut(&wide_b));
    let paths = vec![
        (under(&deep_a), "Holidays".to_owned()),
        (under(&deep_b), "Holidays".to_owned()),
        (under(&wide_a), "Holidays".to_owned()),
        (under(&wide_b), "Holidays".to_owned()),
        (under(&deep_a), "Holidays".to_owned()),
    ];
    let mut found = vec![
        PublicFolder { id: "pf-a".to_owned(), name: cut(&deep_a), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-b".to_owned(), name: cut(&deep_b), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-c".to_owned(), name: cut(&wide_a), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-d".to_owned(), name: cut(&wide_b), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-e".to_owned(), name: cut(&deep_a), kind: PublicFolderKind::Calendar },
    ];
    distinct_labels(&mut found, &paths);
    for row in &found {
        assert!(row.name.chars().count() <= mailcraft_model::MAX_PUBLIC_NAME, "{} chars: {}", row.name.chars().count(), row.name);
    }
    assert_ne!(found[0].name, found[1].name, "the buried pair reads apart: {} vs {}", found[0].name, found[1].name);
    assert_ne!(found[2].name, found[3].name, "the wide pair reads apart too: {} vs {}", found[2].name, found[3].name);
    assert_eq!(found[0].name, found[4].name, "a folder named twice under one parent keeps the one label no label could tell apart");
    let result = mailcraft_model::sync::EwsDirectoryResult { public_listing: Some(found), ..Default::default() };
    result.check().expect("the listing is one the engine will take in");
}

/// A mark can hand a row a label another folder was already named with: the server answers a
/// listing whose root calendar carries exactly the text a buried pair's marked label looks
/// like. The marks are checked against every label, not only the group they grew from, so the
/// pre-named folder joins the resolution and each row keeps a label of its own
/// (#1270 review round 20).
#[test]
fn a_marked_label_a_folder_was_already_named_still_leaves_every_row_its_own() {
    let ancestor = "x".repeat(240);
    let deep_a = format!("{}A{}", "x".repeat(130), "x".repeat(109));
    let deep_b = format!("{}B{}", "x".repeat(130), "x".repeat(109));
    let under = |deep: &str| vec![ancestor.clone(), deep.to_owned(), "Operations".to_owned()];
    let cut = |deep: &str| path_label(&under(deep), "Holidays");
    let pair = vec![(under(&deep_a), "Holidays".to_owned()), (under(&deep_b), "Holidays".to_owned())];
    // (What the marked label of the pair's first row looks like once a run is done with it.)
    let mut first = vec![
        PublicFolder { id: "pf-a".to_owned(), name: cut(&deep_a), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-b".to_owned(), name: cut(&deep_b), kind: PublicFolderKind::Calendar },
    ];
    distinct_labels(&mut first, &pair);
    let marked = first[0].name.clone();
    assert_ne!(marked, cut(&deep_a), "the pair is told apart by a mark: {marked}");

    // (The same two folders in a mailbox whose server already named a root calendar with
    // exactly that text.)
    let mut found = vec![
        PublicFolder { id: "pf-a".to_owned(), name: cut(&deep_a), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-b".to_owned(), name: cut(&deep_b), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-c".to_owned(), name: marked.clone(), kind: PublicFolderKind::Calendar },
    ];
    let paths = vec![(under(&deep_a), "Holidays".to_owned()), (under(&deep_b), "Holidays".to_owned()), (Vec::new(), marked.clone())];
    distinct_labels(&mut found, &paths);
    assert_ne!(found[0].name, found[1].name, "the buried pair reads apart: {} vs {}", found[0].name, found[1].name);
    assert_ne!(found[0].name, found[2].name, "the folder pre-named with the marked label reads apart too: {} vs {}", found[0].name, found[2].name);
    assert_ne!(found[1].name, found[2].name, "… and from the other of the pair: {} vs {}", found[1].name, found[2].name);
    for row in &found {
        assert!(row.name.chars().count() <= mailcraft_model::MAX_PUBLIC_NAME, "{} chars: {}", row.name.chars().count(), row.name);
    }
    let result = mailcraft_model::sync::EwsDirectoryResult { public_listing: Some(found), ..Default::default() };
    result.check().expect("the listing is one the engine will take in");
}

/// A folder named `A / B` and a folder `A` holding a folder `B` are two paths whose components
/// join to one text — a comparison of the joined text treats them as the same path and marks
/// nothing. The whole paths keep their component boundaries, so the two read apart
/// (#1270 review round 20 follow-up).
#[test]
fn a_folder_named_with_the_join_of_two_other_components_is_still_another_path() {
    let ancestor = "x".repeat(240);
    let joined = vec![ancestor.clone(), "A / B".to_owned()];
    let split = vec![ancestor.clone(), "A".to_owned(), "B".to_owned()];
    assert_eq!(path_label(&joined, "Holidays"), path_label(&split, "Holidays"), "the short label reads one way for both");
    assert_eq!(
        whole_path_label(&joined, "Holidays"),
        whole_path_label(&split, "Holidays"),
        "the joined text reads as one path even whole: {}",
        whole_path_label(&joined, "Holidays")
    );
    let paths = vec![(joined.clone(), "Holidays".to_owned()), (split.clone(), "Holidays".to_owned())];
    let mut found = vec![
        PublicFolder { id: "pf-joined".to_owned(), name: path_label(&joined, "Holidays"), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-split".to_owned(), name: path_label(&split, "Holidays"), kind: PublicFolderKind::Calendar },
    ];
    distinct_labels(&mut found, &paths);
    assert_ne!(found[0].name, found[1].name, "one carries a folder named A / B, the other an A holding a B: {} vs {}", found[0].name, found[1].name);
    for row in &found {
        assert!(row.name.chars().count() <= mailcraft_model::MAX_PUBLIC_NAME, "{} chars: {}", row.name.chars().count(), row.name);
    }
    let result = mailcraft_model::sync::EwsDirectoryResult { public_listing: Some(found), ..Default::default() };
    result.check().expect("the listing is one the engine will take in");
}

/// A walk cut short by its last request failing must finalize the labels like every other cut:
/// whether the picker can tell two rows apart may not depend on how the last request ended.
/// Two books under different parents share the label the cap leaves them; the listing must
/// still give each its own path (#1270 review).
#[test]
fn a_walk_cut_by_a_failing_last_request_still_distincts_its_labels() {
    // (Two parents, one book under each, both leaves so long the cap cuts them to one shared
    // label. The parents' pages end; the second parent's pages don't - the walk pages there
    // until its request budget is spent, and the budget's last request comes back refused.)
    struct CapRefuser {
        asks: std::sync::atomic::AtomicUsize,
    }
    impl HttpExchange for CapRefuser {
        fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let n = self.asks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            let (xml, last, total) = if n >= MAX_REQUESTS {
                let refused = response(
                    "FindFolder",
                    r#"<m:FindFolderResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorServerOnMaintenance</m:ResponseCode></m:FindFolderResponseMessage>"#,
                );
                return ready(Ok(HttpResponse::new(200, refused.into_bytes())));
            } else if body.contains("DistinguishedFolderId") {
                (format!("{}{}", folder("pf-a", "A", "IPF.Note", 1), folder("pf-b", "B", "IPF.Note", 1)), "true", "2")
            } else if body.contains("Id=\"pf-a\"") {
                (folder("pf-h1", &leaf(), "IPF.Contact", 0), "true", "1")
            } else {
                (folder("pf-h2", &leaf(), "IPF.Contact", 0), "false", "999")
            };
            let answer = response(
                "FindFolder",
                &format!(
                    "<m:FindFolderResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     <m:RootFolder IndexedPagingOffset=\"0\" TotalItemsInView=\"{total}\" IncludesLastItemInRange=\"{last}\"><t:Folders>{xml}</t:Folders></m:RootFolder>\
                     </m:FindFolderResponseMessage>"
                ),
            );
            ready(Ok(HttpResponse::new(200, answer.into_bytes())))
        }
    }
    fn leaf() -> String {
        format!("L{}", "x".repeat(300))
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = CapRefuser { asks: std::sync::atomic::AtomicUsize::new(0) };
    let mut run = public_run(&client, &server);
    let Some(Ok((found, cut))) = crate::standin::block_on(run.list_public()) else { panic!("the folders weren't listed") };
    assert!(cut, "the failing last request cut the walk short");
    // (The walk spent its whole budget: the refused request was the last one it made — the
    // labels were finalized by the failing-request exit, not by an earlier stop that would
    // leave this test's name true without exercising it (#1270 review round 21).)
    assert_eq!(server.asks.load(std::sync::atomic::Ordering::Relaxed), MAX_REQUESTS, "the failure was reached");
    let ids: Vec<&str> = found.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, ["pf-h1", "pf-h2"], "what the walk read stands: {ids:?}");
    assert_ne!(found[0].name, found[1].name, "the failing last request mustn't skip the label finalizer");
    for row in &found {
        assert!(row.name.chars().count() <= mailcraft_model::MAX_PUBLIC_NAME, "{} chars", row.name.chars().count());
    }
}

/// A server can name a folder with exactly the label a marking pass is about to produce. The
/// answer of a pass joins the next comparison like every listing: the pre-named folder is drawn
/// into that collision, takes its own path's mark, and no row keeps a label another folder was
/// named with (#1270 review round 20 follow-up; the grown fifteen-digit case rests in
/// [the_mark_grows_to_sixteen_digits_when_two_paths_share_its_short_form]).
#[test]
fn a_label_a_pass_just_produced_collides_with_a_named_folder_before_the_loop_rests() {
    let ancestor = "x".repeat(240);
    let deep_a = format!("{}A{}", "x".repeat(130), "x".repeat(109));
    let deep_b = format!("{}B{}", "x".repeat(130), "x".repeat(109));
    let under = |deep: &str| vec![ancestor.clone(), deep.to_owned(), "Operations".to_owned()];
    let cut = |deep: &str| path_label(&under(deep), "Holidays");
    // (What the first pass leaves the pair's first row looking like.)
    let pair = vec![(under(&deep_a), "Holidays".to_owned()), (under(&deep_b), "Holidays".to_owned())];
    let mut first = vec![
        PublicFolder { id: "pf-a".to_owned(), name: cut(&deep_a), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-b".to_owned(), name: cut(&deep_b), kind: PublicFolderKind::Calendar },
    ];
    distinct_labels(&mut first, &pair);
    let marked8 = first[0].name.clone();
    assert_ne!(marked8, cut(&deep_a), "the pair is told apart by a mark: {marked8}");
    // (What the pass after the marking hands the pre-named root calendar: the marked label's
    // front and the root's own mark inside the bound. The server named a second root calendar
    // that — the very label the first one's marking is about to produce.)
    let root_mark = path_mark(std::slice::from_ref(&marked8));
    let base: String = marked8.chars().take(230).collect();
    let reused = format!("{base} #{}", root_mark.get(..8).unwrap_or(root_mark.as_str()));
    assert_ne!(marked8, reused, "the reused label reads apart from the mark it grows from: {marked8} vs {reused}");
    let paths = vec![
        (under(&deep_a), "Holidays".to_owned()),
        (under(&deep_b), "Holidays".to_owned()),
        (Vec::new(), marked8.clone()),
        (Vec::new(), reused.clone()),
    ];
    let mut found = vec![
        PublicFolder { id: "pf-a".to_owned(), name: cut(&deep_a), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-b".to_owned(), name: cut(&deep_b), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-c".to_owned(), name: marked8, kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-d".to_owned(), name: reused.clone(), kind: PublicFolderKind::Calendar },
    ];
    distinct_labels(&mut found, &paths);
    assert_ne!(found[3].name, reused, "the pre-named folder gave up the label a pass had just produced: {}", found[3].name);
    for (left, right) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
        assert_ne!(found[left].name, found[right].name, "row {} and row {} read apart: {} vs {}", left, right, found[left].name, found[right].name);
    }
    for row in &found {
        assert!(row.name.chars().count() <= mailcraft_model::MAX_PUBLIC_NAME, "{} chars: {}", row.name.chars().count(), row.name);
    }
    let result = mailcraft_model::sync::EwsDirectoryResult { public_listing: Some(found), ..Default::default() };
    result.check().expect("the listing is one the engine will take in");
}

/// Two different paths whose marks read alike at eight digits: marking both at that width
/// changes nothing, and the loop grows the mark to sixteen digits, which tells them apart.
/// What the grown pass produces is checked like every other: a root folder the server named
/// with one row's wide-marked label is drawn into a collision of its own and takes its own
/// path's mark (#1270 review round 21).
#[test]
fn the_mark_grows_to_sixteen_digits_when_two_paths_share_its_short_form() {
    let ancestor = "x".repeat(240);
    let under = |mid: &str| vec![ancestor.clone(), mid.to_owned(), "Operations".to_owned()];
    let whole_of = |mid: &str| {
        let mut parts = under(mid);
        parts.push("Holidays".to_owned());
        parts
    };
    // (Two middle components whose marks share their first eight digits, each two hundred
    // thirty-two characters — an eight-character counter up front, then the same fill. The capped
    // label of a path keeps its end: the last 240 characters of "mid / Operations / Holidays"
    // hold no counter, and the whole-path cap keeps its first 120 (the ancestor) and last 119
    // (the shared tail) — so the pair shares both cuts, and the difference stands inside the mark
    // alone. The counters were found once by the birthday bound.)
    let mid = |t: u32| format!("{t:08x}{}{}", "z".repeat(129), "y".repeat(95));
    let (mid_a, mid_b) = (mid(0x0000_b3be), mid(0x0002_ec6f));
    let cut = path_label(&under(&mid_a), "Holidays");
    assert_eq!(cut, path_label(&under(&mid_b), "Holidays"), "both paths carry the same short label");
    let fallback = whole_path_label(&under(&mid_a), "Holidays");
    assert_eq!(fallback, whole_path_label(&under(&mid_b), "Holidays"), "and the same capped one");
    let mark_a = path_mark(&whole_of(&mid_a));
    let mark_b = path_mark(&whole_of(&mid_b));
    assert_eq!(mark_a.get(..8), mark_b.get(..8), "the pair was picked for its short mark");
    assert_ne!(mark_a.get(..16), mark_b.get(..16), "the wide marks read apart");
    // (What the grown pass hands a row: the capped label's front and the wide mark inside the
    // bound. The server named a root calendar with what it hands the pair's first row.)
    let base: String = fallback.chars().take(222).collect();
    let marked16_a = format!("{base} #{}", mark_a.get(..16).unwrap_or(mark_a.as_str()));
    let marked16_b = format!("{base} #{}", mark_b.get(..16).unwrap_or(mark_b.as_str()));
    assert_ne!(marked16_a, marked16_b, "the two wide labels read apart");
    let paths = vec![(under(&mid_a), "Holidays".to_owned()), (under(&mid_b), "Holidays".to_owned()), (Vec::new(), marked16_a.clone())];
    let mut found = vec![
        PublicFolder { id: "pf-a".to_owned(), name: cut.clone(), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-b".to_owned(), name: cut, kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-c".to_owned(), name: marked16_a.clone(), kind: PublicFolderKind::Calendar },
    ];
    distinct_labels(&mut found, &paths);
    // (The pair stands on marks that grew to sixteen digits — a short one told them apart
    // nowhere — and the pre-named folder, drawn into a collision by the grown pass, carries
    // its own path's mark now.)
    assert_eq!(found[0].name, marked16_a, "the first row rests on its wide mark");
    assert_eq!(found[1].name, marked16_b, "the second row rests on its wide mark");
    let mark_c = path_mark(std::slice::from_ref(&marked16_a));
    assert_ne!(mark_c.get(..16), mark_b.get(..16), "the pre-named folder's mark reads apart from the pair's");
    let expect_c = format!("{base} #{}", mark_c.get(..16).unwrap_or(mark_c.as_str()));
    assert_ne!(found[2].name, marked16_a, "no row keeps a label another folder was named with");
    assert_eq!(found[2].name, expect_c, "the pre-named folder took its own path's wide mark");
    let result = mailcraft_model::sync::EwsDirectoryResult { public_listing: Some(found), ..Default::default() };
    result.check().expect("the listing is one the engine will take in");
}

/// A hierarchy page whose answer carries neither the folders nor a count isn't a page about an
/// empty folder — the payload may have been lost on the way: the listing says it is partial
/// instead of promising a tree the walk never saw. A page that counts zero and brings its empty
/// folders beside that is a whole answer (#1270 review round 28).
#[test]
fn a_hierarchy_page_without_folders_or_count_leaves_the_listing_partial() {
    struct NoPayload {
        inner: PublicServer,
        payload: bool,
    }
    impl HttpExchange for NoPayload {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindFolder") {
                let root = if self.payload {
                    r#"<m:RootFolder TotalItemsInView="0" IncludesLastItemInRange="true"><t:Folders/></m:RootFolder>"#
                } else {
                    r#"<m:RootFolder IncludesLastItemInRange="true"/>"#
                };
                let answer = format!(
                    "<m:FindFolderResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                     {root}</m:FindFolderResponseMessage>"
                );
                return Ok(HttpResponse::new(200, response("FindFolder", &answer).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let server = NoPayload { inner: PublicServer::new(), payload: false };
    let request = EwsDirectoryRequest { browse_public: true, ..request() };
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.public_listing.unwrap().is_empty(), "nothing was listed");
    assert!(result.public_partial, "an answer without folders and without a count isn't an empty tree: the listing says it's partial");
    // (The count of zero with its empty folders beside it: a whole answer about nothing.)
    let server = NoPayload { inner: PublicServer::new(), payload: true };
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.public_listing.unwrap().is_empty());
    assert!(!result.public_partial, "a page that counts zero and brings its folders is whole");
    nothing_written(&server.inner);
}

/// The hierarchy's Autodiscover lookup is an optional request: a POX endpoint that rejects its
/// own handshake, a backend with a certificate nobody accepts, or an NTLM reconnect that fails
/// on the way must not count as the run's sign-in trouble, while the requests that carry the
/// folder listing stay required (#1270 review).
#[test]
fn the_routing_lookup_is_optional_and_the_listing_is_not() {
    let server = PublicServer { routing: true, ..PublicServer::new() };
    run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    let sent = server.sent.lock().unwrap().clone();
    let optional = server.optional.lock().unwrap().clone();
    assert_eq!(sent.len(), optional.len());
    let flags =
        |pick: &dyn Fn(&str) -> bool| -> Vec<bool> { sent.iter().zip(&optional).filter(|((_, body, ..), _)| pick(body)).map(|(_, o)| *o).collect() };
    let settings = flags(&|b| b.contains("GetUserSettingsRequestMessage"));
    assert!(!settings.is_empty() && settings.iter().all(|o| *o), "the settings lookup is optional: {settings:?}");
    let ews = flags(&|b| b.contains("<m:FindFolder"));
    assert!(!ews.is_empty() && ews.iter().all(|o| !*o), "the EWS requests stay required: {ews:?}");
    // (And no captured request outside the routing lookup is optional.)
    let rest: Vec<bool> =
        sent.iter().zip(&optional).filter(|((_, body, ..), _)| !body.contains("GetUserSettingsRequestMessage")).map(|(_, o)| *o).collect();
    assert!(!rest.is_empty() && rest.iter().all(|o| !*o), "every request outside the routing lookup is required: {rest:?}");
}

/// The stand-in's own mailbox, but the public folders' hierarchy turns the sign-in down: the walk
/// stops the run after the account's calendars were read whole.
struct StopsInTheHierarchy {
    standin: StandIn,
    /// What the top of the public folders is answered with.
    status: u16,
}

impl HttpExchange for StopsInTheHierarchy {
    async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        if body.contains("<m:FindFolder") && body.contains("publicfoldersroot") {
            return Ok(HttpResponse::new(self.status, Vec::new()));
        }
        self.standin.exchange(request).await
    }
}

/// A stop in the public folders' hierarchy comes after the account's own calendars were read: it
/// leaves their inventory as it was read, so the calendars the server no longer has still go, as
/// they would without the listing. A stop part way through the calendars still leaves their list
/// incomplete (CodeRabbit on #1270).
#[test]
fn a_stop_in_the_public_hierarchy_leaves_the_calendar_inventory_whole() {
    let plain = run(&PublicServer::new(), &request());
    assert!(plain.calendars.as_ref().is_some_and(|list| list.complete), "without the listing the inventory is whole: {:?}", plain.calendars);
    // (Turned away as a service, which stops the run: a refused sign-in no longer does, below.)
    let server = StopsInTheHierarchy { standin: StandIn::new(), status: 403 };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let request = EwsDirectoryRequest { browse_public: true, browse_token: 9, ..request() };
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.errors.iter().any(|e| e.contains("doesn't allow Exchange Web Services")), "the hierarchy stopped the run: {:?}", result.errors);
    let list = result.calendars.as_ref().expect("the calendars were read before the hierarchy");
    assert!(list.complete, "the stop after them leaves their inventory whole: {list:?}");
}

/// The stand-in's own mailbox, but the first read of a calendar's events turns the sign-in down,
/// or already the question where the calendar is at: the run stops part way through the calendars.
struct StopsInTheCalendars {
    standin: StandIn,
    asking: bool,
}

impl HttpExchange for StopsInTheCalendars {
    async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        let stops = if self.asking { body.contains("<m:SyncFolderItems") } else { body.contains("<m:FindItem") && body.contains("CalendarView") };
        if stops {
            return Ok(HttpResponse::new(401, Vec::new()));
        }
        self.standin.exchange(request).await
    }
}

/// Siblings: a stop part way through the calendars lists only some of them, and their list says
/// so itself — none is taken for gone (CodeRabbit on #1270).
#[test]
fn a_stop_part_way_through_the_calendars_leaves_their_list_incomplete() {
    for asking in [false, true] {
        let server = StopsInTheCalendars { standin: StandIn::new(), asking };
        let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request(), &cancel, &mut |_| true)).unwrap();
        assert!(result.auth_refused, "the calendars stopped the run, asking: {asking}: {:?}", result.errors);
        let list = result.calendars.as_ref().expect("what was listed of the calendars is carried");
        assert!(!list.complete, "a list stopped part way is not whole, asking: {asking}: {list:?}");
    }
}

/// The public folders' hierarchy turns down a sign-in that the account's own calendars took: the
/// listing fails, and the sign-in stands — the password isn't forgotten for it, nor the rest of
/// the run stopped. Where the hierarchy is the first thing asked, nothing took the sign-in, and
/// its refusal stays the sign-in's (CodeRabbit on #1270).
#[test]
fn a_hierarchy_that_refuses_a_taken_sign_in_fails_only_the_listing() {
    let server = StopsInTheHierarchy { standin: StandIn::new(), status: 401 };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let asked = EwsDirectoryRequest { browse_public: true, browse_token: 9, ..request() };
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &asked, &cancel, &mut |_| true)).unwrap();
    assert!(!result.auth_refused, "the calendars took the sign-in: {:?}", result.errors);
    assert!(result.errors.iter().any(|e| e.contains("turned the sign-in down for them")), "{:?}", result.errors);
    assert!(result.public_browsed && result.public_browse_token == 9 && result.public_listing.is_none());
    assert!(result.calendars.as_ref().is_some_and(|list| list.complete), "{:?}", result.calendars);
    assert!(result.contacts.iter().all(|list| list.complete), "the address books were read whole");
    // Nothing asked before the hierarchy: its refusal is the sign-in's.
    let first = EwsDirectoryRequest { calendars: false, contacts: false, ..asked };
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &first, &cancel, &mut |_| true)).unwrap();
    assert!(result.auth_refused, "nothing took the sign-in: {:?}", result.errors);
}

/// The same in a run of the mail, whose directory part comes after the mail was read: the mail's
/// answers took the sign-in, so the listing alone fails (CodeRabbit on #1270).
#[test]
fn a_mail_run_keeps_its_sign_in_when_only_the_hierarchy_refuses() {
    let server = StopsInTheHierarchy { standin: StandIn::new(), status: 401 };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let directory = EwsDirectoryRequest { calendars: false, contacts: false, browse_public: true, browse_token: 9, ..request() };
    let mail = mailcraft_model::sync::EwsMailRequest {
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        list_folders: true,
        directory: Some(Box::new(directory)),
        ..Default::default()
    };
    let mut pieces = Vec::new();
    crate::standin::block_on(crate::sync_mail(&client, &server, &mail, &cancel, &mut |_| true, &mut |piece| pieces.push(piece))).unwrap();
    assert!(!pieces.iter().any(|p| p.auth_refused), "the mail took the sign-in");
    let directory = pieces.iter().find_map(|p| p.directory.as_deref()).expect("the directory part ran");
    assert!(!directory.auth_refused);
    assert!(directory.errors.iter().any(|e| e.contains("turned the sign-in down for them")), "{:?}", directory.errors);
    assert!(directory.public_browsed && directory.public_browse_token == 9);
}

/// The account's own mailbox is the stand-in's, but the public folders' hierarchy turns the
/// sign-in down — at its top, or below a top that answered — and the transport keeps a word of the
/// sign-in it couldn't have, as the desktop's does for NTLM.
struct HierarchyRefuses {
    standin: StandIn,
    /// The top answers with one folder that holds more; the folder below it is refused.
    top_answers: bool,
    /// Everything of the account's own (and Autodiscover) is answered with a SOAP fault.
    faults: bool,
    /// The transport's word of a sign-in it couldn't have.
    noted: std::cell::Cell<bool>,
    /// How often that word was forgotten.
    forgot: std::cell::Cell<u32>,
    /// What the first request for the top is answered with instead (a status and a body), before
    /// the top is refused.
    first_top: Option<(u16, String)>,
    /// Whether that first answer was given.
    first_given: std::cell::Cell<bool>,
}

impl HierarchyRefuses {
    fn new(top_answers: bool, faults: bool, noted: bool) -> Self {
        Self {
            standin: StandIn::new(),
            top_answers,
            faults,
            noted: std::cell::Cell::new(noted),
            forgot: std::cell::Cell::new(0),
            first_top: None,
            first_given: std::cell::Cell::new(false),
        }
    }

    /// The top refused, after its first request is answered with `status` and `body`.
    fn first_top(status: u16, body: String) -> Self {
        Self { first_top: Some((status, body)), ..Self::new(false, false, false) }
    }
}

/// A SOAP fault of the service naming `code`.
fn soap_fault(code: &str) -> String {
    crate::standin::envelope(&format!(
        "<s:Fault><faultcode>s:Client</faultcode><faultstring>No</faultstring><detail>\
         <e:ResponseCode xmlns:e=\"http://schemas.microsoft.com/exchange/services/2006/errors\">{code}</e:ResponseCode></detail></s:Fault>"
    ))
}

impl HttpExchange for HierarchyRefuses {
    async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        let refuse = || {
            self.noted.set(true);
            Ok(HttpResponse::new(401, Vec::new()))
        };
        if body.contains("<m:FindFolder") && body.contains("publicfoldersroot") {
            if let Some((status, first)) = self.first_top.as_ref().filter(|_| !self.first_given.get()) {
                self.first_given.set(true);
                return Ok(HttpResponse::new(*status, first.clone().into_bytes()));
            }
            if self.top_answers {
                return Ok(HttpResponse::new(200, folders(&folder("pf-a", "Team", "IPF.Note", 1)).into_bytes()));
            }
            return refuse();
        }
        if body.contains("<m:FindFolder") && body.contains("Id=\"pf-") {
            return refuse();
        }
        if self.faults {
            let fault = crate::standin::envelope(
                "<s:Fault><faultcode>s:Client</faultcode><faultstring>No</faultstring><detail>\
                 <e:ResponseCode xmlns:e=\"http://schemas.microsoft.com/exchange/services/2006/errors\">ErrorAccessDenied</e:ResponseCode></detail></s:Fault>",
            );
            return Ok(HttpResponse::new(500, fault.into_bytes()));
        }
        self.standin.exchange(request).await
    }

    fn sign_in_noted(&self) -> bool {
        self.noted.get()
    }

    fn forget_sign_in_trouble(&self) {
        self.noted.set(false);
        self.forgot.set(self.forgot.get().saturating_add(1));
    }
}

fn directory_over(server: &HierarchyRefuses, request: &EwsDirectoryRequest) -> EwsDirectoryResult {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    crate::standin::block_on(crate::sync_directory(&client, server, request, &cancel, &mut |_| true)).unwrap()
}

/// A run that lists the public folders alone: the hierarchy's top answers, a folder below it
/// turns the sign-in down. The top's answer took the sign-in, so the listing alone fails — and
/// the transport's word of the sign-in it couldn't have goes with it (CodeRabbit on #1270).
#[test]
fn a_refusal_below_a_hierarchy_top_that_answered_fails_only_the_listing() {
    let server = HierarchyRefuses::new(true, false, false);
    let asked = EwsDirectoryRequest { calendars: false, contacts: false, browse_public: true, browse_token: 9, ..request() };
    let result = directory_over(&server, &asked);
    assert!(!result.auth_refused, "the top took the sign-in: {:?}", result.errors);
    assert!(result.errors.iter().any(|e| e.contains("turned the sign-in down for them")), "{:?}", result.errors);
    assert!(!server.noted.get() && server.forgot.get() == 1, "the transport's word went with the refusal");
    // Turned down at the top, with nothing asked before: the sign-in's, and the word stays.
    let server = HierarchyRefuses::new(false, false, false);
    let result = directory_over(&server, &asked);
    assert!(result.auth_refused, "nothing took the sign-in: {:?}", result.errors);
    assert!(server.noted.get() && server.forgot.get() == 0, "the word stays the run's");
}

/// The account's own folders answered with SOAP faults before the hierarchy turned the sign-in
/// down: a fault is an answer of the service, which the sign-in was taken to get, so the listing
/// alone fails (CodeRabbit on #1270).
#[test]
fn a_soap_fault_before_the_hierarchy_counts_as_a_taken_sign_in() {
    let server = HierarchyRefuses::new(false, true, false);
    let asked = EwsDirectoryRequest { browse_public: true, browse_token: 9, ..request() };
    let result = directory_over(&server, &asked);
    assert!(!result.auth_refused, "the faults were answers: {:?}", result.errors);
    assert!(result.errors.iter().any(|e| e.contains("turned the sign-in down for them")), "{:?}", result.errors);
}

/// A word the transport kept of a sign-in it couldn't have before the public folders were asked
/// isn't theirs to forget: the listing fails, and the word stays (CodeRabbit on #1270).
#[test]
fn a_sign_in_trouble_noted_before_the_hierarchy_stays() {
    let server = HierarchyRefuses::new(false, false, true);
    let asked = EwsDirectoryRequest { browse_public: true, browse_token: 9, ..request() };
    let result = directory_over(&server, &asked);
    assert!(!result.auth_refused, "the calendars took the sign-in: {:?}", result.errors);
    assert!(server.noted.get() && server.forgot.get() == 0, "the earlier word stays");
}

/// A run that lists the public folders alone, whose first answer is the service saying it is
/// busy (a SOAP `ErrorServerBusy`), or that it doesn't know the version asked for: the service
/// answered, so the refusal of the request asked again fails the listing alone. A bare 503, which
/// a gateway in front of the service may send, is no such answer (CodeRabbit on #1270).
#[test]
fn a_busy_or_version_answer_of_the_service_takes_the_sign_in_and_a_bare_503_doesnt() {
    let asked = EwsDirectoryRequest { calendars: false, contacts: false, browse_public: true, browse_token: 9, ..request() };
    for (status, body, taken) in
        [(500, soap_fault("ErrorServerBusy"), true), (500, soap_fault("ErrorInvalidServerVersion"), true), (503, String::new(), false)]
    {
        let server = HierarchyRefuses::first_top(status, body.clone());
        let result = directory_over(&server, &asked);
        assert!(server.first_given.get(), "{status}: the first answer was given");
        assert_eq!(result.auth_refused, !taken, "{status} {body}: {:?}", result.errors);
        assert_eq!(result.errors.iter().any(|e| e.contains("turned the sign-in down for them")), taken, "{status}: {:?}", result.errors);
    }
}

/// The public server, but for the requests `instead` answers itself.
struct Instead<F: Fn(&str) -> Option<Result<HttpResponse, TransportError>>> {
    inner: PublicServer,
    instead: F,
}

impl<F: Fn(&str) -> Option<Result<HttpResponse, TransportError>>> HttpExchange for Instead<F> {
    async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        match (self.instead)(&String::from_utf8_lossy(request.body())) {
            Some(answer) => answer,
            None => self.inner.exchange(request).await,
        }
    }
}

/// A directory run of [`request`] with the calendar `pf-holidays` picked, and how long it waited.
fn holidays_run<E: HttpExchange>(server: &E, change: impl Fn(&mut EwsDirectoryRequest)) -> (EwsDirectoryResult, Vec<u32>) {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut request = request();
    request.public = vec![picked("pf-holidays", "Holidays", PublicFolderKind::Calendar)];
    change(&mut request);
    let mut waited = Vec::new();
    let mut wait = |ms| {
        waited.push(ms);
        true
    };
    let result = crate::standin::block_on(crate::sync_directory(&client, server, &request, &cancel, &mut wait)).unwrap();
    (result, waited)
}

fn reads_holidays(body: &str) -> bool {
    body.contains("<m:FindItem") && body.contains("Id=\"pf-holidays\"")
}

/// Autodiscover says it is busy and for how long: it is left alone that long, and the picked
/// calendar is then read without the routing fields. One that names a date is left alone for a while
/// (CodeRabbit on #3243); one that says no time is not waited for (#3184 review).
#[test]
fn a_busy_autodiscover_is_waited_for_once_and_the_calendar_read_without_it() {
    let on_a_day = "Fri, 25 Dec 2026 05:00:00 GMT";
    let a_while = crate::reply::retry_after_ms(Some(on_a_day));
    for (status, says, waits) in [
        (503, Some("7"), vec![7_000]),
        (429, Some("7"), vec![7_000]),
        (503, Some(on_a_day), vec![a_while]),
        (429, Some(on_a_day), vec![a_while]),
        (503, None, vec![]),
    ] {
        for busy in ["GetUserSettingsRequestMessage", "<EMailAddress>"] {
            let server = Instead {
                inner: PublicServer { routing: true, ..PublicServer::new() },
                instead: |body: &str| {
                    let answer = HttpResponse::new(status, Vec::new());
                    body.contains(busy).then(|| {
                        Ok(match says {
                            Some(time) => answer.with_field("Retry-After", time),
                            None => answer,
                        })
                    })
                },
            };
            let (result, waited) = holidays_run(&server, |_| {});
            assert_eq!(waited, waits, "{status} {busy}");
            assert_eq!(result.busy_for, None);
            assert!(result.events.iter().any(|d| d.calendar == "pf-holidays" && d.complete), "{:?}", result.errors);
        }
    }
}

/// A picked calendar's content turned down with a 401 after the account's own requests were
/// answered: the account's sign-in stands, its own calendars came, and the owner is told what
/// wasn't read. No second sign-in is tried on the other picks (#3184 review).
#[test]
fn a_public_calendar_that_refuses_the_sign_in_is_not_the_accounts_refusal() {
    let tried = std::sync::atomic::AtomicUsize::new(0);
    let server = Instead {
        inner: PublicServer::new(),
        instead: |body: &str| {
            (body.contains("<m:FindItem") && body.contains("Id=\"pf-")).then(|| {
                tried.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(HttpResponse::new(401, Vec::new()))
            })
        },
    };
    let (result, _) = holidays_run(&server, |request| request.public.push(picked("pf-other", "Other", PublicFolderKind::Calendar)));
    assert!(!result.auth_refused, "{:?}", result.errors);
    assert!(result.errors.iter().any(|e| e.contains("turned the sign-in down for them")), "{:?}", result.errors);
    let list = result.calendars.expect("the account's own calendars came");
    assert!(list.calendars.iter().any(|c| c.group != GROUP));
    assert!(list.complete, "that list is whole: one of them gone from the server goes here too");
    assert!(result.public_unread, "and the picked ones aren't said to be read");
    assert!(!result.public_only, "nor is a refused sign-in one to try again for other days");
    assert!(result.own_whole, "the account's own were read all the same");
    assert_eq!(tried.load(std::sync::atomic::Ordering::SeqCst), 1);
    nothing_written(&server.inner);
}

/// An own calendar that couldn't be read beside a public one: the problems aren't the public
/// folders' alone (#3184 review).
#[test]
fn an_own_problem_beside_a_public_one_is_not_the_public_folders_alone() {
    let refused =
        r#"<m:FindItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:FindItemResponseMessage>"#;
    for (own, only) in [(false, true), (true, false)] {
        let server = Instead {
            inner: PublicServer::new(),
            instead: |body: &str| {
                (body.contains("<m:FindItem") && (own || body.contains("Id=\"pf-")))
                    .then(|| Ok(HttpResponse::new(200, response("FindItem", refused).into_bytes())))
            },
        };
        let (result, _) = holidays_run(&server, |_| {});
        assert!(result.public_unread && !result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!((result.public_only, result.own_whole), (only, only), "{:?}", result.errors);
        let (result, _) = holidays_run(&server, |request| request.browse_public = true);
        assert!(!result.public_only && !result.errors.is_empty(), "nor is it said beside a listing");
    }
}

/// A pick whose id stands for an own calendar holds the own list back, also when the server turns
/// the sign-in down for the next pick (#3184 review).
#[test]
fn a_refusal_after_a_pick_under_an_own_id_does_not_let_go_of_the_list() {
    let server = Instead {
        inner: PublicServer::new(),
        instead: |body: &str| (body.contains("<m:FindItem") && body.contains("Id=\"pf-other\"")).then(|| Ok(HttpResponse::new(401, Vec::new()))),
    };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut request = request();
    request.public = vec![picked("own-1", "Look-alike", PublicFolderKind::Calendar), picked("pf-other", "Other", PublicFolderKind::Calendar)];
    for (own, holds) in [("own-1", true), ("own-2", false)] {
        request.public.retain(|p| holds || p.id != "own-1");
        let list = mailcraft_model::remote::CalendarsDownload {
            account: request.account,
            email: request.email.clone(),
            complete: true,
            calendars: vec![mailcraft_model::remote::RemoteCalendar { id: own.to_owned(), name: "Mine".to_owned(), ..Default::default() }],
            ..Default::default()
        };
        let mut out = EwsDirectoryResult { calendars: Some(list), ..Default::default() };
        let mut run = public_run(&client, &server);
        run.answered = true;
        let mut events = crate::directory_run::EventsRoom::new();
        crate::standin::block_on(run.public_folders(&request, &mut out, &mut events, &mut crate::directory_run::ContactsRoom::of_public(), &[]))
            .unwrap()
            .ok()
            .unwrap();
        assert!(out.errors.iter().any(|e| e.contains("turned the sign-in down for them")), "{:?}", out.errors);
        assert_eq!(out.calendars.unwrap().complete, !holds, "{own}");
    }
}

/// A run stopped while a picked calendar is still to be read, on the way to it included, says so:
/// the days would else count as read for that calendar too. One stopped in a
/// listing, with nothing picked, has read all the calendars there were to read (#3184 review).
#[test]
fn a_run_stopped_before_a_picked_calendar_came_says_it_is_unread() {
    for at in ["<m:FindItem", "0x6698"] {
        let server = Instead {
            inner: PublicServer { routing: true, ..PublicServer::new() },
            instead: |body: &str| (body.contains(at) && body.contains("Id=\"pf-holidays\"")).then_some(Err(TransportError::Aborted)),
        };
        let (result, _) = holidays_run(&server, |_| {});
        assert!(result.errors.is_empty(), "stopping is no failure: {:?}", result.errors);
        assert!(result.public_unread, "{at}");
        assert!(result.calendars.expect("the own calendars came").complete, "{at}");
    }
    // Stopped in the account's address books, which are read before the public folders.
    let contacts = |body: &str| body.contains("Id=\"contacts\"").then_some(Err(TransportError::Aborted));
    let server = Instead { inner: PublicServer::new(), instead: contacts };
    let (result, _) = holidays_run(&server, |_| {});
    assert!(!server.inner.asked().iter().any(|body| reads_holidays(body)), "the run never came to it");
    assert!(result.public_unread && result.calendars.is_some(), "stopped in the address books");
    let server = Instead { inner: PublicServer::new(), instead: contacts };
    let (result, _) = holidays_run(&server, |request| request.public.clear());
    assert!(!result.public_unread && result.calendars.is_some(), "nothing was picked");
    let server =
        Instead { inner: PublicServer::new(), instead: |body: &str| body.contains("publicfoldersroot").then_some(Err(TransportError::Aborted)) };
    let (result, _) = holidays_run(&server, |request| {
        request.public.clear();
        request.browse_public = true;
    });
    assert!(!result.public_unread && result.calendars.expect("the own calendars came").complete);
}

/// A lookup of where to route that the transport gives up as stopped ends the run, as any other
/// request of it does: the folders aren't then read without the fields (CodeRabbit on #3184).
#[test]
fn a_run_stopped_in_a_routing_lookup_reads_no_folder() {
    let settings = |body: &str| body.contains("GetUserSettingsRequestMessage").then_some(Err(TransportError::Aborted));
    let server = Instead { inner: PublicServer { routing: true, ..PublicServer::new() }, instead: settings };
    let (result, _) = holidays_run(&server, |_| {});
    assert!(!server.inner.asked().iter().any(|body| reads_holidays(body)), "nothing more is asked once stopped");
    assert!(result.public_unread && result.errors.is_empty(), "{:?}", result.errors);
}

/// The result says under which selection of public folders it was asked for.
#[test]
fn a_result_carries_the_number_of_the_selection_it_was_asked_under() {
    let server = PublicServer::new();
    assert_eq!(holidays_run(&server, |request| request.public_selection = 5).0.public_selection, 5);
    assert_eq!(run(&server, &request()).public_selection, 0);
}

/// A server that names one known series on every row of a page: that it stands is kept once,
/// also when the read then fails (#3184 review).
#[test]
fn a_series_named_over_and_over_is_noted_once() {
    let server = Instead {
        inner: PublicServer::new(),
        instead: |body: &str| {
            if reads_holidays(body) {
                let row = "<t:CalendarItem><t:ItemId Id=\"s-a\" ChangeKey=\"K\"/><t:Subject>S</t:Subject>\
                           <t:CalendarItemType>RecurringMaster</t:CalendarItemType></t:CalendarItem>";
                return Some(Ok(HttpResponse::new(200, items_raw(&row.repeat(50), 50, true).into_bytes())));
            }
            body.contains("<m:GetItem").then_some(Err(TransportError::Unreachable))
        },
    };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let folder = FolderInfo {
        id: FolderId::new("pf-holidays").unwrap(),
        change_key: None,
        display_name: "Holidays".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: String::new(),
        rights: Rights::Read,
    };
    let (held, mut answered, mut gone) = Default::default();
    let mut room = crate::directory_run::EventsRoom::of_public();
    let mut run = public_run(&client, &server);
    let known = ["s-a".to_owned()];
    let read = run.read_events_answered(&folder, "pf-holidays", 1, 2_000_000_000, true, &known, &held, &mut room, &mut answered, &mut gone);
    assert!(crate::standin::block_on(read).unwrap().is_err(), "the read failed after the listing");
    assert_eq!(answered.iter().collect::<Vec<_>>(), ["s-a"]);
}

/// Autodiscover gets busy between two mailboxes: a later folder in the first one is still read
/// by the route that is known, and no mailbox more is asked about (#3184 review).
#[test]
fn a_mailbox_known_before_autodiscover_got_busy_routes_its_later_folders_too() {
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let server = Instead {
        inner: PublicServer { routing: true, ..PublicServer::new() },
        instead: |body: &str| {
            if body.contains("0x6698") {
                // (The second folder and the fourth are in mailboxes of their own.)
                let mut answer = routing_answer(body)?.split("<t:Value>MWVj").map(str::to_owned).collect::<Vec<_>>();
                for (at, start) in [(2, "<t:Value>MmVj"), (4, "<t:Value>M2Vj")] {
                    answer[at].insert_str(0, start);
                }
                for at in [1, 3] {
                    answer[at].insert_str(0, "<t:Value>MWVj");
                }
                return Some(Ok(HttpResponse::new(200, answer.concat().into_bytes())));
            }
            (body.contains("<EMailAddress>") && !body.contains(REPLICA)).then(|| {
                asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(HttpResponse::new(503, Vec::new()).with_field("Retry-After", "7"))
            })
        },
    };
    let (_, waited) = holidays_run(&server, |request| {
        request.public = ["pf-a", "pf-b", "pf-c", "pf-d"].map(|id| picked(id, id, PublicFolderKind::Calendar)).to_vec();
    });
    assert_eq!((waited, asked.load(std::sync::atomic::Ordering::SeqCst)), (vec![7_000], 1));
    let sent = server.inner.sent.lock().unwrap();
    let route =
        |id: &str| sent.iter().find(|(_, body, ..)| body.contains("<m:FindItem") && body.contains(&format!("Id=\"{id}\""))).unwrap().3.clone();
    assert_eq!(["pf-a", "pf-b", "pf-c", "pf-d"].map(route), ["items@example.org", "", "items@example.org", ""]);
}

/// A replica mailbox's Autodiscover turns the sign-in down: the password isn't sent again for the
/// mailboxes after it. The mailbox known before keeps its route, every picked calendar is read, and
/// the account's sign-in stands (#3184 review).
#[test]
fn a_refused_autodiscover_is_not_asked_again_for_the_next_mailbox() {
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let server = Instead {
        inner: PublicServer { routing: true, ..PublicServer::new() },
        instead: |body: &str| {
            if body.contains("0x6698") {
                // (The second folder and the fourth are in mailboxes of their own.)
                let mut answer = routing_answer(body)?.split("<t:Value>MWVj").map(str::to_owned).collect::<Vec<_>>();
                for (at, start) in [(2, "<t:Value>MmVj"), (4, "<t:Value>M2Vj")] {
                    answer[at].insert_str(0, start);
                }
                for at in [1, 3] {
                    answer[at].insert_str(0, "<t:Value>MWVj");
                }
                return Some(Ok(HttpResponse::new(200, answer.concat().into_bytes())));
            }
            (body.contains("<EMailAddress>") && !body.contains(REPLICA)).then(|| {
                asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(HttpResponse::new(401, Vec::new()))
            })
        },
    };
    let (result, waited) = holidays_run(&server, |request| {
        request.public = ["pf-a", "pf-b", "pf-c", "pf-d"].map(|id| picked(id, id, PublicFolderKind::Calendar)).to_vec();
    });
    assert_eq!((waited, asked.load(std::sync::atomic::Ordering::SeqCst)), (vec![], 1));
    assert!(!result.auth_refused, "{:?}", result.errors);
    let sent = server.inner.sent.lock().unwrap();
    let route =
        |id: &str| sent.iter().find(|(_, body, ..)| body.contains("<m:FindItem") && body.contains(&format!("Id=\"{id}\""))).unwrap().3.clone();
    assert_eq!(["pf-a", "pf-b", "pf-c", "pf-d"].map(route), ["items@example.org", "", "items@example.org", ""]);
}
