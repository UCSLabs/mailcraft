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
            // (The mailbox holds 100 calendars: the list is full before the public one is asked
            // for, and the deep search of the mailbox finds them all at once.)
            let many: String = (0..100).map(|i| folder(&format!("own-{i}"), &format!("Own {i}"), "IPF.Appointment", 0)).collect();
            Some(folders_raw(&many, 100, true))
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
    // (The engine sends the ids the mailbox holds in each own book along, as the contacts the
    // sync would keep to: the fixture's own book stands for that mailbox (#1270 review).)
    let mut request = request.clone();
    if request.contacts && request.contact_held.is_none() && server.own_big > 0 {
        request.contact_held = Some(vec![mailcraft_model::sync::BookHeld {
            book: String::new(),
            public: false,
            ids: (0..server.own_big).map(|i| format!("c-w-{i}")).collect(),
            cursor: 0,
        }]);
    }
    crate::standin::block_on(crate::sync_directory(&client, server, &request, &cancel, &mut |_| true)).unwrap()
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
    let desk = book.contacts.iter().find(|c| c.display_name == "Front desk").unwrap();
    assert_eq!(desk.display_name, "Front desk");
    assert!(book.complete);
    assert!(
        result.contacts.iter().any(|d| !d.folder.as_ref().is_some_and(|f| f.owner == FolderOwner::Public)),
        "the account's own contacts come beside it"
    );
    nothing_written(&server);
}

#[test]
fn a_public_folder_that_cant_be_read_says_so_and_takes_nothing_away() {
    let server = PublicServer::new();
    let public = vec![picked("pf-gone", "Old calendar", PublicFolderKind::Calendar), picked("pf-gone", "Old book", PublicFolderKind::Contacts)];
    let result = run(&server, &EwsDirectoryRequest { public, ..request() });
    assert_eq!(result.errors.len(), 2, "{:?}", result.errors);
    // The calendar is still listed (so it isn't removed) and has no download (so none of its
    // events are); the contacts are no longer all there are (so none are removed).
    assert!(result.calendars.unwrap().calendars.iter().any(|c| c.id == "pf-gone"));
    assert!(!result.events.iter().any(|d| d.calendar == "pf-gone"));
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-gone")).expect("the book that couldn't be read is told");
    assert!(!book.complete && book.contacts.is_empty(), "an empty list that isn't complete takes nothing away");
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
    let mut room = crate::directory_run::ContactsRoom::new(0);
    // (Room for exactly the twenty-five listed masters: the first read spends it on them and
    // the known series' batch is never sent - the calendar enters the retry queue.)
    let mut events = crate::directory_run::EventsRoom::for_tests(25, 1 << 20);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut room, &mut events, &[])).unwrap().ok().unwrap();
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
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let mut events = crate::directory_run::EventsRoom::for_tests(4, 4_096);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut room, &mut events, &[])).unwrap().ok().unwrap();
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
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let mut events = crate::directory_run::EventsRoom::for_tests(4, 4_096);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut room, &mut events, &[])).unwrap().ok().unwrap();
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
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let mut events = crate::directory_run::EventsRoom::for_tests(4, 4_096);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut room, &mut events, &[])).unwrap().ok().unwrap();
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
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let mut events = crate::directory_run::EventsRoom::for_tests(4, 4_096);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut room, &mut events, &[])).unwrap().ok().unwrap();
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
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let mut events = crate::directory_run::EventsRoom::for_tests(4, 4_096);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut room, &mut events, &[])).unwrap().ok().unwrap();
    let download = out.events.iter().find(|d| d.calendar == "pf-holidays").expect("the calendar was read");
    assert!(!download.gone.iter().any(|id| id == "s-flip"), "the answer behind the refusal still says the appointment is there: {:?}", download.gone);
    assert!(download.events.iter().all(|e| e.id != "s-flip" && e.id != "ev-big"), "and neither refused copy is kept");
    assert!(!download.complete, "the read stays a part-read: {:?}", download.events.len());
    nothing_written(&server.inner);
}

/// A calendar read that came back incomplete without hitting a limit — an item under another id
/// — is said plainly and leaves the list not whole: the owner hears the selected calendar only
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
    let list = result.calendars.unwrap();
    assert!(!list.complete, "a calendar that only partly came down leaves the list not whole");
}

/// The account's own list came whole but a picked public calendar refused its read: the list
/// keeps the pick's descriptor and says it isn't whole — a run must not report the calendar
/// inventory complete while one of its calendars couldn't be read — and sends no download, so
/// the cached events stand (#1365 review).
#[test]
fn a_public_calendar_whose_read_failed_leaves_the_calendar_list_incomplete() {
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
    assert!(!list.complete, "a picked calendar that couldn't be read leaves the list not whole");
    assert!(!result.events.iter().any(|d| d.calendar == "pf-holidays"), "no download for the failed read: the cached events stand");
}

#[test]
fn a_public_contact_entry_with_no_id_keeps_the_book_from_saying_everything_is_there() {
    let server = PublicServer::new();
    let public = vec![picked("pf-junk", "Odd book", PublicFolderKind::Contacts)];
    let result = run(&server, &EwsDirectoryRequest { public, ..request() });
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-junk")).expect("the odd book is told");
    assert_eq!(book.contacts.iter().filter(|c| c.display_name == "Front desk two").count(), 1);
    assert!(!book.complete, "an entry nobody can ask for is in nobody's list: none of the book may be taken for gone");
    nothing_written(&server);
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
    // (The pages step by their listed count onto the seam once and stop there: a walk that asked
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
    assert_eq!(pages, ["0", "200"], "one page at the seam, none of it twice: {pages:?}");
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
    // (The account has as many calendars as a list holds: one of them waits, not the picked
    // public one, and the list says it isn't whole so the one left out is not taken for gone.)
    assert_eq!(list.calendars.len(), mailcraft_model::remote::MAX_REMOTE_CALENDARS);
    assert!(list.calendars.iter().any(|c| c.id == "pf-holidays"));
    assert!(!list.complete);
    nothing_written(&server);
}

#[test]
fn a_pick_whose_id_stands_for_an_own_calendar_the_list_left_out_is_refused() {
    let server = PublicServer { full: true, ..PublicServer::new() };
    // (The account's hundredth own calendar has no place left in the list: a pick carrying its
    // id collides with it all the same — the run learned the id from the folder listing that
    // read the inventory, even though the list itself doesn't carry it (#1270 review).)
    let public = vec![picked("own-99", "Look-alike", PublicFolderKind::Calendar)];
    let result = run(&server, &EwsDirectoryRequest { public, ..request() });
    let list = result.calendars.unwrap();
    assert!(!list.calendars.iter().any(|c| c.id == "own-99" && c.group == mailcraft_model::PUBLIC_GROUP), "{:?}", list.calendars);
    assert!(!list.complete, "the list says the pick didn't come through");
    assert!(result.errors.iter().any(|e| e.contains("its id stands for one of the account's own calendars")), "{:?}", result.errors);
    // (Nothing is asked for the refused pick: no download takes its id as a public calendar.)
    assert!(!result.events.iter().any(|d| d.calendar == "own-99" && d.group == mailcraft_model::PUBLIC_GROUP), "{:?}", result.events);
    nothing_written(&server);
}

#[test]
fn the_picked_public_books_share_the_run_s_contact_room() {
    let server = PublicServer { shares: true, ..PublicServer::new() };
    let mut request = request();
    let mut picks = vec![picked("pf-big", "Big book", PublicFolderKind::Contacts), picked("pf-small", "Small book", PublicFolderKind::Contacts)];
    picks.extend((0..18).map(|i| picked(&format!("pf-m-{i}"), &format!("Middle {i}"), PublicFolderKind::Contacts)));
    request.public = picks;
    let result = run(&server, &request);
    let big = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-big")).expect("the big book is told");
    let small = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-small")).expect("the later pick is told");
    // (The big one takes its share — a twentieth of the run's ten thousand, less what the
    // account's own books read first — and then, at the run's end, what the other picks left
    // unused: all six hundred of its contacts. The later pick was never starved (#1270 review).)
    assert_eq!(big.contacts.len(), 600, "{}", big.contacts.len());
    assert!(big.complete, "the run's leftover capacity reaches the book its share ran out in");
    assert_eq!(big.contacts.iter().map(|c| c.id.as_str()).collect::<std::collections::HashSet<_>>().len(), 600, "no contact twice");
    assert_eq!(small.contacts.len(), 2);
    assert!(small.complete, "a later pick is not starved by an earlier one");
    nothing_written(&server);
}

#[test]
fn a_book_cut_by_its_byte_share_finishes_when_a_later_book_leaves_room() {
    let server = PublicServer { fat: true, shares: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-fat", "Heavy book", PublicFolderKind::Contacts), picked("pf-small", "Small book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let fat = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-fat")).expect("the heavy book is told");
    // (Its share of the run's byte room ends the first read in the middle of the book; what the
    // small pick leaves unused reaches it at the run's end, over every contact the first read
    // didn't bring — none of them twice (#1270 review).)
    assert_eq!(fat.contacts.len(), 200, "{}", fat.contacts.len());
    assert!(fat.complete, "a byte-cut book is read on, not left a stuck prefix");
    assert_eq!(fat.contacts.iter().map(|c| c.id.as_str()).collect::<std::collections::HashSet<_>>().len(), 200, "no contact twice");
    nothing_written(&server);
}

#[test]
fn a_second_listing_in_another_order_still_brings_every_contact() {
    let server = PublicServer { fat: true, reorder: true, shares: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-fat", "Heavy book", PublicFolderKind::Contacts), picked("pf-small", "Small book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let fat = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-fat")).expect("the heavy book is told");
    // (The server lists the book in another order the second time: the second pass steps over
    // the contacts by who they are, not by where they stood, so none is skipped and the whole
    // may be told. A complete download of every contact takes nobody's local copy away
    // (#1270 review).)
    assert_eq!(fat.contacts.len(), 200, "{}", fat.contacts.len());
    assert!(fat.complete, "the reorder doesn't leave a gap the whole claims not to have");
    assert_eq!(fat.contacts.iter().map(|c| c.id.as_str()).collect::<std::collections::HashSet<_>>().len(), 200, "no contact twice");
    nothing_written(&server);
}

#[test]
fn two_truncated_books_share_the_leftover_room_between_them() {
    let server = PublicServer { fat: true, shares: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![
        picked("pf-fat", "Heavy book", PublicFolderKind::Contacts),
        picked("pf-fat2", "Second heavy book", PublicFolderKind::Contacts),
        picked("pf-small", "Small book", PublicFolderKind::Contacts),
    ];
    let result = run(&server, &request);
    let a = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-fat")).expect("the first heavy book is told");
    let b = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-fat2")).expect("the second heavy book is told");
    let small = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-small")).expect("the small book is told");
    // (Both books overrun their share and both wait for the leftover at the run's end: the one
    // read again first takes its share of the leftover, not the whole of it — the other gets
    // the same measure, not the same nothing, and the next run finds them where this one left
    // them (#1270 review).)
    assert!(a.contacts.len() > 150 && b.contacts.len() > 150, "the leftover room reaches both: {} and {}", a.contacts.len(), b.contacts.len());
    assert!(a.contacts.len().abs_diff(b.contacts.len()) <= 1, "the two truncated books came out alike: {} vs {}", a.contacts.len(), b.contacts.len());
    assert_eq!(small.contacts.len(), 2);
    assert!(small.complete);
    nothing_written(&server);
}

#[test]
fn a_contact_deleted_between_the_passes_doesnt_survive_the_whole() {
    let server = PublicServer { fat: true, gone: true, shares: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-fat", "Heavy book", PublicFolderKind::Contacts), picked("pf-small", "Small book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let fat = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-fat")).expect("the heavy book is told");
    // (The second listing no longer holds c-f-5 — the owner deleted it between the passes. A
    // download that calls itself whole mustn't keep a contact the book has let go: the second
    // pass merges against the listing it walked whole, not just on top of the first one's
    // keeps (#1270 review).)
    assert!(fat.complete, "the cut book is finished by the leftover room");
    assert!(!fat.contacts.iter().any(|c| c.id.as_str() == "c-f-5"), "a contact gone from the whole listing doesn't survive in it");
    assert_eq!(fat.contacts.len(), 199, "{}", fat.contacts.len());
    assert_eq!(fat.contacts.iter().map(|c| c.id.as_str()).collect::<std::collections::HashSet<_>>().len(), 199, "no contact twice");
    nothing_written(&server);
}

/// A capacity-cut read that confirms a contact missing says so once: when the retry's listing
/// carries that contact again — and this round can't fetch it either — the earlier word meets
/// a contradiction, not a confirmation. The download names nobody gone and stays a part-read;
/// the engine's merge keeps the cached contact unless a later read confirms it missing again
/// (#1270 review round 22).
#[test]
fn a_retry_listing_a_contact_again_clears_the_earlier_removal_word() {
    // (The heavy book's first pass answers `c-f-1` with ItemNotFound — asked in the batch and
    // again one at a time — so the read tells it gone. The retry's listing holds it once more,
    // and its fetch only fails with a logon error: no row says the server let it go.)
    struct Contradicting {
        inner: PublicServer,
        passes: std::sync::Mutex<usize>,
    }
    impl HttpExchange for Contradicting {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") && body.contains("Id=\"pf-fat\"") {
                let mut guard = self.passes.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = guard.saturating_add(1);
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"c-f-1\"") {
                let code = if *self.passes.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) <= 1 {
                    "ErrorItemNotFound"
                } else {
                    "ErrorMailboxLogonFailed"
                };
                let ids: Vec<String> =
                    body.split("Id=\"c-f-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
                let notes = "x".repeat(100_000);
                let rows: String = ids
                    .iter()
                    .filter(|n| n.as_str() != "1")
                    .map(|n| {
                        format!(
                            "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-f-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Heavy {n}</t:DisplayName><t:TextBody>{notes}</t:TextBody></t:Contact></m:Items></m:GetItemResponseMessage>"
                        )
                    })
                    .collect();
                let answer = rows + &error_message("GetItem", code);
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = Contradicting { inner: PublicServer { fat: true, shares: true, ..PublicServer::new() }, passes: std::sync::Mutex::new(0) };
    let mut request = request();
    request.public = vec![picked("pf-fat", "Heavy book", PublicFolderKind::Contacts), picked("pf-small", "Small book", PublicFolderKind::Contacts)];
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let fat = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-fat")).expect("the heavy book is told");
    assert!(*server.passes.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) >= 2, "the cut book did get its retry round");
    assert!(!fat.gone.iter().any(|g| g == "c-f-1"), "the retry listed c-f-1 again: the first pass' word settles nothing: {:?}", fat.gone);
    assert!(!fat.contacts.iter().any(|c| c.id.as_str() == "c-f-1"), "the unreadable contact isn't held");
    assert!(!fat.complete, "the hole in the retry's fetch keeps the book from calling itself whole");
    nothing_written(&server.inner);
}

/// A capacity-cut read that confirms a contact missing says so once when the retry's listing
/// carries that contact again — even a listing that promises more than it brings. A partial
/// listing proves nothing about what waits past its end, but the contact it carried stands on
/// the server: the earlier word meets that evidence, not a confirmation. The download names
/// nobody gone and stays a part-read; the engine's merge keeps the cached contact unless a
/// later read confirms it missing again (#1270 review round 23).
#[test]
fn a_partial_retry_listing_a_contact_again_clears_the_earlier_removal_word() {
    // (The heavy book's first pass answers `c-f-1` with ItemNotFound — asked in the batch and
    // again one at a time — so the read tells it gone. The retry's listing holds it once more
    // but ends as a terminal page counting further than the walk was shown — 250 of which it
    // saw 200 — and its fetch only fails with a logon error: no row says the server let it go.)
    struct Contradicting {
        inner: PublicServer,
        passes: std::sync::Mutex<usize>,
    }
    impl HttpExchange for Contradicting {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") && body.contains("Id=\"pf-fat\"") {
                let answer = self.inner.exchange(request).await?;
                let mut guard = self.passes.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = guard.saturating_add(1);
                // (From the retry's listing on: a terminal page whose count reaches beyond the
                // listing's own end — it can't say what the book holds, only what it carried.)
                if *guard >= 2 {
                    let text = String::from_utf8_lossy(answer.body()).into_owned();
                    return Ok(HttpResponse::new(200, text.replace("TotalItemsInView=\"200\"", "TotalItemsInView=\"250\"").into_bytes()));
                }
                return Ok(answer);
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"c-f-1\"") {
                let code = if *self.passes.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) <= 1 {
                    "ErrorItemNotFound"
                } else {
                    "ErrorMailboxLogonFailed"
                };
                let ids: Vec<String> =
                    body.split("Id=\"c-f-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
                let notes = "x".repeat(100_000);
                let rows: String = ids
                    .iter()
                    .filter(|n| n.as_str() != "1")
                    .map(|n| {
                        format!(
                            "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-f-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Heavy {n}</t:DisplayName><t:TextBody>{notes}</t:TextBody></t:Contact></m:Items></m:GetItemResponseMessage>"
                        )
                    })
                    .collect();
                let answer = rows + &error_message("GetItem", code);
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = Contradicting { inner: PublicServer { fat: true, shares: true, ..PublicServer::new() }, passes: std::sync::Mutex::new(0) };
    let mut request = request();
    request.public = vec![picked("pf-fat", "Heavy book", PublicFolderKind::Contacts), picked("pf-small", "Small book", PublicFolderKind::Contacts)];
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let fat = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-fat")).expect("the heavy book is told");
    assert!(*server.passes.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) >= 2, "the cut book did get its retry round");
    assert!(!fat.gone.iter().any(|g| g == "c-f-1"), "the partial retry listed c-f-1 again: the first pass' word settles nothing: {:?}", fat.gone);
    assert!(!fat.contacts.iter().any(|c| c.id.as_str() == "c-f-1"), "the unreadable contact isn't held");
    assert!(!fat.complete, "a listing that promises more than it brings leaves the book part-read");
    nothing_written(&server.inner);
}

/// A capacity-cut read that confirms a contact missing says so once even when the retry's
/// listing breaks on a later page. The failure says nothing about the page before it: the
/// contact that page carried stands on the server, and that word meets the earlier removal
/// too. The download names nobody gone and stays a part-read; the engine's merge keeps the
/// cached contact unless a later read confirms it missing again (#1270 review round 24).
#[test]
fn a_retry_listing_that_breaks_on_a_later_page_still_clears_the_removal_word() {
    // (The heavy book's first pass answers `c-f-1` with ItemNotFound, so the read tells it
    // gone. The retry's listing holds c-f-1 on its first page and does not end there — and
    // the page behind it fails with a logon error: no row says the server let the contact go,
    // and the walk's failure says nothing about the page it got.)
    struct Breaking {
        inner: PublicServer,
        pages: std::sync::Mutex<usize>,
        behind: std::sync::Mutex<usize>,
    }
    impl HttpExchange for Breaking {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") && body.contains("Id=\"pf-fat\"") {
                if !body.contains("Offset=\"0\"") {
                    // (The page behind the listing's first one fails.)
                    let mut guard = self.behind.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    *guard = guard.saturating_add(1);
                    return Ok(HttpResponse::new(200, refused("FindItem", "ErrorMailboxLogonFailed").into_bytes()));
                }
                let answer = self.inner.exchange(request).await?;
                let mut guard = self.pages.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = guard.saturating_add(1);
                // (From the retry's listing on: the first page doesn't end the listing — the
                // walk asks the page behind it.)
                if *guard >= 2 {
                    let text = String::from_utf8_lossy(answer.body()).into_owned();
                    // (The retry's listing also steps over `c-f-2`: what it never names keeps
                    // its removal word through the stop (#1270 review round 27).)
                    let text = text
                        .replace("IncludesLastItemInRange=\"true\"", "IncludesLastItemInRange=\"false\"")
                        .replace("<t:Contact><t:ItemId Id=\"c-f-2\" ChangeKey=\"AQ==\"/></t:Contact>", "");
                    return Ok(HttpResponse::new(200, text.into_bytes()));
                }
                return Ok(answer);
            }
            if body.contains("<m:GetItem") && (body.contains("Id=\"c-f-1\"") || body.contains("Id=\"c-f-2\"")) {
                // (A second confirmed-missing contact beside `c-f-1`: the stopped listing never
                // names it, and its removal word must outlive the stop the sibling asserts pin
                // (#1270 review round 27).)
                let ids: Vec<String> =
                    body.split("Id=\"c-f-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
                let notes = "x".repeat(100_000);
                let rows: String = ids
                    .iter()
                    .filter(|n| n.as_str() != "1" && n.as_str() != "2")
                    .map(|n| {
                        format!(
                            "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-f-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Heavy {n}</t:DisplayName><t:TextBody>{notes}</t:TextBody></t:Contact></m:Items></m:GetItemResponseMessage>"
                        )
                    })
                    .collect();
                let errors: String =
                    ids.iter().filter(|n| n.as_str() == "1" || n.as_str() == "2").map(|_| error_message("GetItem", "ErrorItemNotFound")).collect();
                let answer = rows + &errors;
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = Breaking {
        inner: PublicServer { fat: true, shares: true, ..PublicServer::new() },
        pages: std::sync::Mutex::new(0),
        behind: std::sync::Mutex::new(0),
    };
    let mut request = request();
    request.public = vec![picked("pf-fat", "Heavy book", PublicFolderKind::Contacts), picked("pf-small", "Small book", PublicFolderKind::Contacts)];
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let fat = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-fat")).expect("the heavy book is told");
    assert!(*server.behind.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) >= 1, "the listing was asked for the page behind its first");
    assert!(
        !fat.gone.iter().any(|g| g == "c-f-1"),
        "the broken retry listed c-f-1 on its first page: the first pass' word settles nothing: {:?}",
        fat.gone
    );
    assert!(fat.gone.iter().any(|g| g == "c-f-2"), "the broken listing never named c-f-2: its removal word stands: {:?}", fat.gone);
    assert!(!fat.contacts.iter().any(|c| c.id.as_str() == "c-f-1"), "the unfetched contact isn't held");
    assert!(!fat.complete, "a listing that breaks mid-walk leaves the book part-read");
    nothing_written(&server.inner);
}

/// A capacity-cut read that confirms a contact missing says so once even when the retry's
/// listing stops its walk mid-way — a refused sign-in at a later page. A stop carries the book's
/// partial results into the result all the same, and it says nothing about the pages before it:
/// the contact its first page carried stands on the server, and that word meets the earlier
/// removal too — the download clears it before the stop goes on (#1270 review round 25).
#[test]
fn a_retry_listing_stopped_mid_walk_still_clears_the_removal_word() {
    // (As the sibling test: the heavy book's first pass answers `c-f-1` with ItemNotFound, so
    // the read tells it gone. The retry's listing holds c-f-1 on its first page and does not
    // end there — and the page behind it answers with a refused sign-in: the walk stops, yet
    // the page before it is the server's word about the contact that stands.)
    struct Stopping {
        inner: PublicServer,
        pages: std::sync::Mutex<usize>,
        behind: std::sync::Mutex<usize>,
    }
    impl HttpExchange for Stopping {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") && body.contains("Id=\"pf-fat\"") {
                if !body.contains("Offset=\"0\"") {
                    // (The page behind the listing's first one refuses the sign-in.)
                    let mut guard = self.behind.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    *guard = guard.saturating_add(1);
                    return Ok(HttpResponse::new(401, vec![]));
                }
                let answer = self.inner.exchange(request).await?;
                let mut guard = self.pages.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = guard.saturating_add(1);
                // (From the retry's listing on: the first page doesn't end the listing — the
                // walk asks the page behind it.)
                if *guard >= 2 {
                    let text = String::from_utf8_lossy(answer.body()).into_owned();
                    // (The retry's listing also steps over `c-f-2`: what it never names keeps
                    // its removal word through the stop (#1270 review round 27).)
                    let text = text
                        .replace("IncludesLastItemInRange=\"true\"", "IncludesLastItemInRange=\"false\"")
                        .replace("<t:Contact><t:ItemId Id=\"c-f-2\" ChangeKey=\"AQ==\"/></t:Contact>", "");
                    return Ok(HttpResponse::new(200, text.into_bytes()));
                }
                return Ok(answer);
            }
            if body.contains("<m:GetItem") && (body.contains("Id=\"c-f-1\"") || body.contains("Id=\"c-f-2\"")) {
                // (A second confirmed-missing contact beside `c-f-1`: the stopped listing never
                // names it, and its removal word must outlive the stop the sibling asserts pin
                // (#1270 review round 27).)
                let ids: Vec<String> =
                    body.split("Id=\"c-f-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
                let notes = "x".repeat(100_000);
                let rows: String = ids
                    .iter()
                    .filter(|n| n.as_str() != "1" && n.as_str() != "2")
                    .map(|n| {
                        format!(
                            "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-f-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Heavy {n}</t:DisplayName><t:TextBody>{notes}</t:TextBody></t:Contact></m:Items></m:GetItemResponseMessage>"
                        )
                    })
                    .collect();
                let errors: String =
                    ids.iter().filter(|n| n.as_str() == "1" || n.as_str() == "2").map(|_| error_message("GetItem", "ErrorItemNotFound")).collect();
                let answer = rows + &errors;
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = Stopping {
        inner: PublicServer { fat: true, shares: true, ..PublicServer::new() },
        pages: std::sync::Mutex::new(0),
        behind: std::sync::Mutex::new(0),
    };
    let mut request = request();
    request.public = vec![picked("pf-fat", "Heavy book", PublicFolderKind::Contacts), picked("pf-small", "Small book", PublicFolderKind::Contacts)];
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.auth_refused, "the page behind the retry's first refused the sign-in");
    let fat = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-fat")).expect("the heavy book is told");
    assert!(*server.behind.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) >= 1, "the listing was asked for the page behind its first");
    assert!(
        !fat.gone.iter().any(|g| g == "c-f-1"),
        "the stopped retry listed c-f-1 on its first page: the first pass' word settles nothing: {:?}",
        fat.gone
    );
    assert!(fat.gone.iter().any(|g| g == "c-f-2"), "the stopped listing never named c-f-2: its removal word stands: {:?}", fat.gone);
    assert!(!fat.contacts.iter().any(|c| c.id.as_str() == "c-f-1"), "the unfetched contact isn't held");
    assert!(!fat.complete, "a walk stopped mid-way leaves the book part-read");
    nothing_written(&server.inner);
}

/// A run whose room stands spent while a book still waits: the listing-only pass that costs no
/// room lists a contact an earlier read had named gone. No fetch follows over a spent room —
/// the listing is the server's newest word, and it says the contact stands: the removal word
/// settles here, and the cached copy waits for a later run to read it again (#1270 review
/// round 23).
#[test]
fn a_spent_room_s_listing_pass_clears_a_removal_word_it_lists_again() {
    // (Two books fill the run's room to the last contact. The first book's fetch answers
    // `c-lt1-3` with ItemNotFound, so the read tells it gone while the book waits; the second
    // book's second listing contradicts itself and frees no room, so the spent room never
    // lets a fetch round run again — only the listing-only pass reads on.)
    struct Unreadable {
        inner: PublicServer,
    }
    impl HttpExchange for Unreadable {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetItem") && body.contains("Id=\"c-lt1-3\"") {
                let ids: Vec<String> = body
                    .split("Id=\"c-lt")
                    .skip(1)
                    .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
                    .collect();
                let rows: String = ids
                    .iter()
                    .filter(|n| n.as_str() != "1-3")
                    .map(|n| {
                        format!(
                            "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-lt{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"
                        )
                    })
                    .collect();
                let answer = rows + &error_message("GetItem", "ErrorItemNotFound");
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = Unreadable { inner: PublicServer { total_lie: true, ..PublicServer::new() } };
    let mut request = request();
    request.public =
        vec![picked("pf-lt1", "First full book", PublicFolderKind::Contacts), picked("pf-lt2", "Second full book", PublicFolderKind::Contacts)];
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let one = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-lt1")).expect("the first book is told");
    assert_eq!(one.contacts.len(), 4_999, "the book keeps what it read: {}", one.contacts.len());
    assert!(
        !one.gone.iter().any(|g| g == "c-lt1-3"),
        "the listing pass listed c-lt1-3 again: the fetch's older word settles nothing: {:?}",
        one.gone
    );
    assert!(!one.complete, "a book the spent room left part-read says so");
    nothing_written(&server.inner);
}

/// The spent room's listing-only pass that breaks on a later page still carries the word of
/// the page it got: a contact it listed stands on the server, and the removal an earlier
/// fetch left settles on that word — the cached copy waits for a later run to read it again
/// (#1270 review round 24).
#[test]
fn a_spent_room_s_broken_listing_pass_still_clears_a_removal_word_it_listed() {
    // (As the sibling test: two books fill the run's room to the last contact, and the first
    // book's fetch answers `c-lt1-3` with ItemNotFound while the book waits. On top of that
    // the spent room's listing pass of the first book breaks at its second page — the page
    // before it listed c-lt1-3, and the failure says nothing about that page.)
    struct Broken {
        inner: PublicServer,
        second_pages: std::sync::Mutex<usize>,
    }
    impl HttpExchange for Broken {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") && body.contains("Id=\"pf-lt1\"") && body.contains("Offset=\"511\"") {
                let mut guard = self.second_pages.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = guard.saturating_add(1);
                // (The first pass's second page stands; the spent room's listing pass meets
                // the failure at its own second page.)
                if *guard >= 2 {
                    return Ok(HttpResponse::new(200, refused("FindItem", "ErrorMailboxLogonFailed").into_bytes()));
                }
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"c-lt1-3\"") {
                let ids: Vec<String> = body
                    .split("Id=\"c-lt")
                    .skip(1)
                    .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
                    .collect();
                let rows: String = ids
                    .iter()
                    .filter(|n| n.as_str() != "1-3")
                    .map(|n| {
                        format!(
                            "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-lt{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"
                        )
                    })
                    .collect();
                let answer = rows + &error_message("GetItem", "ErrorItemNotFound");
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = Broken { inner: PublicServer { total_lie: true, ..PublicServer::new() }, second_pages: std::sync::Mutex::new(0) };
    let mut request = request();
    request.public =
        vec![picked("pf-lt1", "First full book", PublicFolderKind::Contacts), picked("pf-lt2", "Second full book", PublicFolderKind::Contacts)];
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let one = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-lt1")).expect("the first book is told");
    assert_eq!(one.contacts.len(), 4_999, "the book keeps what it read: {}", one.contacts.len());
    assert_eq!(
        *server.second_pages.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        2,
        "the listing pass met its failure at the page behind its first"
    );
    assert!(
        !one.gone.iter().any(|g| g == "c-lt1-3"),
        "the broken listing pass listed c-lt1-3 on its first page: the fetch's older word settles nothing: {:?}",
        one.gone
    );
    assert!(!one.complete, "a book the spent room left part-read says so");
    nothing_written(&server.inner);
}

/// The spent room's listing-only pass that stops at a later page — a refused sign-in — still
/// carries the word of the page it got: a contact it listed stands on the server, and the
/// removal an earlier fetch left settles on that word — the download clears it before the stop
/// goes on (#1270 review round 25).
#[test]
fn a_spent_room_s_stopped_listing_pass_still_clears_a_removal_word_it_listed() {
    // (As the sibling test: two books fill the run's room to the last contact, and the first
    // book's fetch answers `c-lt1-3` with ItemNotFound while the book waits. On top of that
    // the spent room's listing pass of the first book meets a refused sign-in at its second
    // page — the page before it listed c-lt1-3, and the stop says nothing about that page.)
    struct Stopped {
        inner: PublicServer,
        second_pages: std::sync::Mutex<usize>,
    }
    impl HttpExchange for Stopped {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") && body.contains("Id=\"pf-lt1\"") && body.contains("Offset=\"511\"") {
                let mut guard = self.second_pages.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = guard.saturating_add(1);
                // (The first pass's second page stands; the spent room's listing pass meets
                // the refused sign-in at its own second page.)
                if *guard >= 2 {
                    return Ok(HttpResponse::new(401, vec![]));
                }
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"c-lt1-3\"") {
                let ids: Vec<String> = body
                    .split("Id=\"c-lt")
                    .skip(1)
                    .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
                    .collect();
                let rows: String = ids
                    .iter()
                    .filter(|n| n.as_str() != "1-3")
                    .map(|n| {
                        format!(
                            "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-lt{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"
                        )
                    })
                    .collect();
                let answer = rows + &error_message("GetItem", "ErrorItemNotFound");
                return Ok(HttpResponse::new(200, response("GetItem", &answer).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = Stopped { inner: PublicServer { total_lie: true, ..PublicServer::new() }, second_pages: std::sync::Mutex::new(0) };
    let mut request = request();
    request.public =
        vec![picked("pf-lt1", "First full book", PublicFolderKind::Contacts), picked("pf-lt2", "Second full book", PublicFolderKind::Contacts)];
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.auth_refused, "the listing pass met a refused sign-in at the page behind its first");
    let one = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-lt1")).expect("the first book is told");
    assert_eq!(one.contacts.len(), 4_999, "the book keeps what it read: {}", one.contacts.len());
    assert_eq!(
        *server.second_pages.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        2,
        "the listing pass met its stop at the page behind its first"
    );
    assert!(
        !one.gone.iter().any(|g| g == "c-lt1-3"),
        "the stopped listing pass listed c-lt1-3 on its first page: the fetch's older word settles nothing: {:?}",
        one.gone
    );
    assert!(!one.complete, "a book the spent room left part-read says so");
    nothing_written(&server.inner);
}

/// The run's room stands spent and the heavy books wait with what they hold: no retry round runs
/// over a spent room, and no contact fits a room that is gone — while listing a book costs no
/// room at all. That listing-only pass learns what the owner deleted since the first read —
/// the id its pages leave out is asked one on one, and the server's "not there" is what speaks
/// for the deletion now — and the deleted contact's bytes go back to the run instead of
/// standing in a book that still waits for its rest (#1270 review, by-id word by round 39).
#[test]
fn a_spent_room_learns_of_a_deletion_from_the_listing_that_costs_nothing() {
    // (Two books whose first reads fill the run's room to the very last contact: no retry
    // round can start over a spent room, and only the listing that costs no room still reads
    // — it is what learns of the deletion and hands the freed place back (#1270 review).)
    let server = PublicServer { spent_count: true, ..PublicServer::new() };
    let mut request = request();
    request.public =
        vec![picked("pf-sp1", "First full book", PublicFolderKind::Contacts), picked("pf-sp2", "Second full book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let one = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-sp1")).expect("the first book is told");
    let two = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-sp2")).expect("the second book is told");
    // (5000 each out of a 10000-contact room: the room was spent to the last contact before
    // the listing-only pass ran — nothing else can have emptied it.)
    assert_eq!(one.contacts.len(), 5_000, "the first book fills its share and waits: {}", one.contacts.len());
    assert!(two.contacts.iter().any(|c| c.id.as_str() == "c-sp2-5000"), "the place the deletion freed is read on into");
    assert!(
        !two.contacts.iter().any(|c| c.id.as_str() == "c-sp2-5"),
        "the listing that costs no room tells the deletion, and the book lets go of it"
    );
    assert!(one.contacts.iter().any(|c| c.id.as_str() == "c-sp1-5"), "the book whose listing still names its contact keeps it");
    let listed = server.asked().iter().filter(|b| b.contains("<m:FindItem") && b.contains("Id=\"pf-sp2\"")).count();
    assert!(listed >= 24, "the spent room got its listing-only pass: {listed} pages of pf-sp2, one listing is twelve");
    nothing_written(&server);
}

/// A terminal contact page that ends the listing while counting it fuller than it names:
/// the entries behind its reach may still stand in the book, so the page is no deletion
/// evidence — nothing leaves the book and no place is refunded from it (#1270 review).
#[test]
fn a_terminal_page_promising_more_than_it_named_withholds_its_deletions() {
    let server = PublicServer { total_lie: true, ..PublicServer::new() };
    let mut request = request();
    request.public =
        vec![picked("pf-lt1", "First full book", PublicFolderKind::Contacts), picked("pf-lt2", "Second full book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let one = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-lt1")).expect("the first book is told");
    let two = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-lt2")).expect("the second book is told");
    assert_eq!(one.contacts.len(), 5_000, "the first book fills its share and waits: {}", one.contacts.len());
    assert_eq!(two.contacts.len(), 5_000, "the contradictory page says nothing: every held contact stands: {}", two.contacts.len());
    assert!(two.contacts.iter().any(|c| c.id.as_str() == "c-lt2-2"), "the contact the single-row page didn't name keeps its place");
    assert!(!two.complete, "a listing the book can't vouch for finishes nothing");
    nothing_written(&server);
}

/// The same contradiction on the book's very first listing: the walk reached the end of the
/// pages it was given and the count still promises more. The next walk would meet the same
/// contradiction at the same place, so the book is not worth another round - its contacts
/// stand, it stays a part-book, and the server is not asked again (#1270 review).
#[test]
fn a_contradictory_terminal_page_sends_the_book_no_more_rounds() {
    let server = PublicServer { contradiction_stops: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-ct1", "Contradictory book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-ct1")).expect("the book is told");
    assert_eq!(book.contacts.len(), 6, "the contacts the page did name stand: {}", book.contacts.len());
    assert!(!book.complete, "and the book keeps saying it isn't whole");
    let listings = server.asked().iter().filter(|b| b.contains("<m:FindItem") && b.contains("Id=\"pf-ct1\"")).count();
    assert_eq!(listings, 1, "a stop the next round would meet again asks for no relisting: {listings}");
    nothing_written(&server);
}

/// The mirror contradiction: one terminal page naming three contacts while counting the book
/// at two. A count under the rows the walk reached says the server counted entries out of a
/// listing that in fact brought more — somebody moved, and the page says nothing of what the
/// book holds: its contacts stand, the book stays a part-book, and the next walk would meet
/// the same contradiction where this one stood (#1270 review).
#[test]
fn a_terminal_page_counting_fewer_rows_than_it_named_is_not_whole() {
    let server = PublicServer { total_small: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-ts1", "Contradictory count", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-ts1")).expect("the book is told");
    assert_eq!(book.contacts.len(), 3, "the contacts the page named stand: {}", book.contacts.len());
    assert!(!book.complete, "the contradicting count finishes nothing and withholds its deletion evidence");
    let listings = server.asked().iter().filter(|b| b.contains("<m:FindItem") && b.contains("Id=\"pf-ts1\"")).count();
    assert_eq!(listings, 1, "a stop the next round would meet again asks for no relisting: {listings}");
    nothing_written(&server);
}

/// Two pages meeting on a distribution list, the terminal one counting the book below the
/// distinct contacts the walk read: the seam group was seen twice, and a floor that subtracted
/// groups from the reached rows a second time measured below what the pages had actually named.
/// The floor is the distinct contacts, and a count under it finishes nothing (#1270 review).
#[test]
fn a_group_at_the_seam_does_not_let_a_short_count_finish_the_book() {
    let server = PublicServer { seam_under: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-su1", "Group seam count", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-su1")).expect("the book is told");
    assert_eq!(book.contacts.len(), 3, "the contacts the pages named stand: {}", book.contacts.len());
    assert!(!book.complete, "the count holds less than the walk read distinct contacts: {book:?}");
    let listings = server.asked().iter().filter(|b| b.contains("<m:FindItem") && b.contains("Id=\"pf-su1\"")).count();
    assert_eq!(listings, 2, "the two pages are read once each, and a stop the next round would meet again asks for no relisting: {listings}");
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

/// The group at the seam may re-list itself all it likes — the contact behind it is somebody
/// else, and a repeat of that one means the listing moved: the book isn't whole and nothing of
/// it may be taken for gone (#1270 review).
#[test]
fn a_contact_repeated_behind_the_group_at_the_seam_finishes_nothing() {
    let server = PublicServer { group_repeat: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-one", "Grouped book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-one")).expect("the book is told");
    assert!(!book.complete, "the raw seam matched through the group, but the contact behind it repeats: {book:?}");
    nothing_written(&server);
}

/// A retry listing over contacts the run already holds: one named twice — after a lead that
/// matched all right — says the server's order moved and somebody was stepped over. A held
/// contact takes part in that check even though it needs no fetch (#1270 review).
#[test]
fn a_held_contact_named_twice_in_a_retry_listing_finishes_nothing() {
    let server = PublicServer { held_dup: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-d1", "Repeating book", PublicFolderKind::Contacts), picked("pf-d0", "Filling book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-d1")).expect("the book is told");
    assert!(!book.complete, "the repeat of a held contact shows the listing moved: {}", book.contacts.len());
    assert!(book.contacts.iter().any(|c| c.id.as_str() == "c-d1-513"), "and nothing of a book that isn't whole is taken for gone");
    nothing_written(&server);
}

/// The first retry round spends the room on its last book's turn, and another book never got
/// its turn while the room stood spent: that one still gets its listing-only pass — the
/// deletion it learns of hands a place back to the rounds below (#1270 review).
#[test]
fn a_room_spent_between_the_rounds_still_gets_its_listing_pass() {
    let server = PublicServer { spent_mid: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![
        picked("pf-q1", "First waiting book", PublicFolderKind::Contacts),
        picked("pf-q2", "Second waiting book", PublicFolderKind::Contacts),
        picked("pf-q3", "Whole book", PublicFolderKind::Contacts),
    ];
    let result = run(&server, &request);
    let one = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-q1")).expect("the first book is told");
    assert!(
        !one.contacts.iter().any(|c| c.id.as_str() == "c-q1-5"),
        "a book that never got its turn while the room went out still learns of the deletion"
    );
    assert!(!one.complete, "and it stays a part-book all the same");
    nothing_written(&server);
}

/// A reconciliation listing longer than the id cap is no evidence of what the book holds: the
/// pass ends at the cap, the earlier contacts stand, and the contact it left out is not taken
/// for deleted (#1270 review).
#[test]
fn a_reconciliation_listing_past_the_id_cap_withholds_its_deletions() {
    let server = PublicServer { huge_reconcile: true, ..PublicServer::new() };
    let mut request = request();
    request.public =
        vec![picked("pf-h1", "First huge book", PublicFolderKind::Contacts), picked("pf-h2", "Second huge book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let one = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-h1")).expect("the first book is told");
    assert_eq!(one.contacts.len(), 5_000, "the first read kept its share: {}", one.contacts.len());
    assert!(one.contacts.iter().any(|c| c.id.as_str() == "c-h1-5"), "a listing past the cap withholds its deletion evidence");
    assert!(!one.complete, "and the book keeps saying it isn't whole");
    // (What proves the listing-only pass ran and not just the first read: the listing requests
    // for this book. The first pass runs out of room at its share and stops paging there; only
    // a reconciliation walk starts at offset zero again and keeps going to the page that
    // crosses the id cap — where its deletion evidence stops (#1270 review round 28).)
    let offsets: Vec<usize> = server
        .asked()
        .iter()
        .filter(|body| body.contains("<m:FindItem") && body.contains("Id=\"pf-h1"))
        .map(|body| {
            body.split("Offset=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok()))
                .expect("every listing request carries its offset")
        })
        .collect();
    let starts: Vec<usize> = offsets.iter().enumerate().filter(|(_, off)| **off == 0).map(|(at, _)| at).collect();
    assert!(starts.len() >= 2, "the listing-only pass starts at zero again: {offsets:?}");
    // (Past the restart itself: a sentinel for an unreadable offset, or the restart's own zero,
    // must not stand in for a request that really crossed the cap (#1270 review round 32).)
    assert!(
        offsets[starts[1] + 1..].iter().any(|off| *off > mailcraft_model::remote::MAX_CONTACTS - 512),
        "and the restarted walk reaches the page that crosses the id cap: {offsets:?}"
    );
    nothing_written(&server);
}

/// A successful `FindItem` that carries neither an `Items` container nor a `TotalItemsInView`
/// lists nothing and counts nothing: the walk ends where the server says it does, but the book
/// isn't taken as an empty one — completeness and the deletion credit alike stay withheld, so
/// no cached contact leaves on the strength of a page that said nothing (#1270 review
/// round 32).
#[test]
fn a_silent_contacts_page_is_not_taken_for_an_empty_book() {
    let server = PublicServer { silent_page: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-silent", "Quiet book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let one = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-silent")).expect("the book is told");
    assert!(one.contacts.is_empty() && one.gone.is_empty(), "the silent page brings nothing: {} contacts", one.contacts.len());
    assert!(!one.complete, "and the book isn't taken as read whole on its silence");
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

#[test]
fn a_picked_book_keeps_its_place_when_the_own_books_would_fill_the_folder_cap() {
    let server = PublicServer { own_books: true, shares: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-phones", "Phone list", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    // (The account's own books are read first and would fill the run's whole list of folders: the
    // picked public book keeps one place back, so it is read on every run and not skipped for as
    // long as the own books fit — the calendar pass reserves its own the same way. The own list
    // that this leaves one book short says it isn't whole: nothing is taken for gone from it
    // (#1270 review).)
    assert!(
        result.contacts.iter().any(|d| d.folder.as_ref().is_some_and(|f| f.owner == mailcraft_model::contact_sync::FolderOwner::Public)),
        "the picked book got its place"
    );
    let own =
        result.contacts.iter().filter(|d| d.folder.as_ref().is_some_and(|f| f.owner == mailcraft_model::contact_sync::FolderOwner::Own)).count();
    assert_eq!(own, mailcraft_model::contact_sync::MAX_CONTACT_FOLDERS - 1, "the own books fill all the others");
    assert!(
        result.contact_listed.iter().all(|p| p.owner != mailcraft_model::contact_sync::FolderOwner::Own),
        "the own listing left a book unread and so says nothing of what is gone"
    );
    assert!(result.errors.iter().all(|e| !e.contains("as many folders as one run reads")), "nothing was skipped: {:?}", result.errors);
    nothing_written(&server);
}

#[test]
fn a_book_finished_by_a_round_leaves_its_measure_to_the_books_still_waiting() {
    let server = PublicServer { many: true, shares: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![
        picked("pf-many1", "First large book", PublicFolderKind::Contacts),
        picked("pf-many2", "Second large book", PublicFolderKind::Contacts),
        picked("pf-small", "Small book", PublicFolderKind::Contacts),
    ];
    let result = run(&server, &request);
    let a = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-many1")).expect("the first large book is told");
    let b = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-many2")).expect("the second large book is told");
    let small = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-small")).expect("the small book is told");
    // (Both large books overrun their first share and wait for the leftover: the second needs
    // little and comes fully read out of one round — every listed id fetched — so it wants no
    // further round and frees its measure for the first in the next. The run ends with every
    // contact read, not with slots waiting that nobody reads; neither large book calls itself
    // whole, since a listing read over many pages vouches for its own pages only (#1270 review,
    // completeness withheld by round 39).)
    assert_eq!(a.contacts.len(), 6500, "{}", a.contacts.len());
    assert!(!a.complete, "a listing read over many pages says nothing of what it didn't see between its requests");
    assert_eq!(b.contacts.len(), 3400, "{}", b.contacts.len());
    assert!(!b.complete, "the second large book read every contact it listed, and still isn't the book's word");
    assert_eq!(small.contacts.len(), 2);
    assert!(small.complete, "the small book's one page is one request: it stands as the book's word");
    nothing_written(&server);
}

#[test]
fn a_book_whose_listing_shifted_between_pages_stays_unfinished() {
    let server = PublicServer { shift: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-shift", "Shifted book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-shift")).expect("the book is told");
    // (The second page couldn't lead with the first one's last: an item went between the two
    // requests and whoever moved up would be stepped over. The walk saw the ten it listed, but
    // the book isn't whole — its listing may not stand as the end, and no contact of it may be
    // taken for gone (#1270 review).)
    assert_eq!(book.contacts.len(), 10, "{}", book.contacts.len());
    assert!(!book.complete, "a shifted listing doesn't finish the book");
    nothing_written(&server);
}

#[test]
fn a_book_that_completes_frees_its_measure_for_the_books_that_stay_waiting() {
    let server = PublicServer { tight: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![
        picked("pf-t1", "First", PublicFolderKind::Contacts),
        picked("pf-t2", "Second", PublicFolderKind::Contacts),
        picked("pf-t3", "Third", PublicFolderKind::Contacts),
    ];
    let result = run(&server, &request);
    let one = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-t1")).expect("the first book is told");
    let two = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-t2")).expect("the second book is told");
    let three = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-t3")).expect("the third book is told");
    // (The run's room leaves one contact over. A retry round shares it between two waiting
    // books as a share of zero, so pf-t1 reads nothing — but pf-t2's second listing says its
    // book fully read without adding a contact, and a round that frees a book is progress: the
    // next shares what was its measure among the books that stay, and pf-t1 finishes its
    // last contact (#1270 review). None of them calls itself whole: every listing here was
    // read over many pages, and such a walk vouches for its own pages only (#1270 review
    // round 39).)
    assert_eq!(one.contacts.len(), 3334, "{}", one.contacts.len());
    assert!(!one.complete, "the first book finishes its last contact, and many pages still leave it a part-book");
    assert_eq!(two.contacts.len(), 3333, "{}", two.contacts.len());
    assert!(!two.complete, "a book fully read without reading anything more wants no round — and says nothing of its gaps");
    assert_eq!(three.contacts.len(), 3333);
    assert!(!three.complete);
    // (Exactly two listings of the second book: the first pass told it 3334 and cut it short —
    // both waiting books entered the first retry round — and only there did its second listing
    // tell it whole. A fixture that changed between pages, or a loop that gave up on an empty
    // round, couldn't end with the first book whole and this counter at two (#1270 review).)
    assert_eq!(
        *server.listings.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        2,
        "the second book listed once in the first pass and once in a retry round"
    );
    nothing_written(&server);
}

#[test]
fn an_empty_pick_leaves_the_account_the_whole_run_room_for_its_own_books() {
    // (6000 own contacts and one empty picked book: the reservation keeps the first pass of the
    // own books at half the room — but the empty pick uses none of its share, so what it left
    // standing comes back and the last thousand are read in the same run, not left unread on
    // every run with that selection (#1270 review).)
    let server = PublicServer { shares: true, own_big: 6000, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-m-0", "Empty pick", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let own = result
        .contacts
        .iter()
        .find(|d| d.folder.as_ref().is_some_and(|f| f.owner == mailcraft_model::contact_sync::FolderOwner::Own))
        .expect("the own book is told");
    let free = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-m-0")).expect("the empty pick is told");
    assert!(free.complete, "the empty book came whole, using none of its share");
    assert_eq!(own.contacts.len(), 6000, "{}", own.contacts.len());
    // (The room the empty pick left did come back: every contact is here. The continuation
    // walked the book over several pages, which agree with themselves at the seams alone — but
    // every contact of the first listing stands in the second too, so there is nothing left to
    // confirm and the confirmation pass finds the book told apart on its own. Removals the
    // merge reads off this download can be checked against the server one by one (#1270 review).)
    assert!(own.complete, "a stable continuation confirms its empty set of dropped contacts: {own:?}");
    nothing_written(&server);
}

#[test]
fn a_server_that_pages_one_entry_at_a_time_is_still_walked_to_its_end() {
    // (Partial pages that are not the last are allowed and have no minimum size: a walk that
    // steps one entry back would stand still on a one-entry page — it steps whole there, and
    // the contacts after the first entry are reached (#1270 review).)
    let server = PublicServer { onepager: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-one", "One by one", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-one")).expect("the book is told");
    assert_eq!(book.contacts.len(), 3, "{}", book.contacts.len());
    // (The walk does step over the one-entry pages rather than spinning on its offset — but
    // each boundary it steps whole has nothing to be checked against, and an entry deleted
    // between two requests would step its neighbour over unseen: the book isn't whole and
    // none of it may be taken for gone (#1270 review).)
    assert!(!book.complete, "a one-entry page moves the walk on, and leaves its next boundary unverified");
    nothing_written(&server);
}

#[test]
fn a_distribution_list_at_the_page_edge_is_no_shift() {
    // (The step back re-lists the entry a page ended with, whatever it was: a distribution
    // list sits at the seam here, and a boundary check that compared contacts only would read
    // the group's reappearance as the listing shifting under the walk (#1270 review).)
    let server = PublicServer { edge_group: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-one", "Groups at the edge", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-one")).expect("the book is told");
    let ids: Vec<String> = book.contacts.iter().map(|c| c.id.clone()).collect();
    assert_eq!(ids, ["c-e-1", "c-e-2", "c-e-3"], "{}", book.contacts.len());
    // (The group's reappearance at the seam still isn't read as a shift — the walk reaches
    // its end and takes every page's word for its own rows. What a multi-page walk may no
    // longer do is stand as the book's inventory: between two page requests the listing can
    // move in ways the seam and the total can't see, so the book keeps its contacts and
    // stays a part-book (#1270 review, completeness withheld by round 39).)
    assert!(!book.complete, "two pages fetched everything, and vouch for their own pages only");
    nothing_written(&server);
}

#[test]
fn a_group_without_an_id_at_the_page_edge_leaves_the_boundary_unverified() {
    // (The step back re-lists the entry a page ended with, and the check knows it by its id.
    // A distribution list without one leads the next page as surely as a named group does —
    // but nothing names it, so the seam can't be compared: the book isn't whole and none of
    // its contacts may be taken for gone (#1270 review).)
    let server = PublicServer { edge_groupless: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-one", "Nameless group at the edge", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-one")).expect("the book is told");
    let ids: Vec<String> = book.contacts.iter().map(|c| c.id.clone()).collect();
    assert_eq!(ids, ["c-g-1", "c-g-2", "c-g-3"], "{}", book.contacts.len());
    assert!(!book.complete, "the id-less group at the seam leaves that boundary unchecked: the book isn't whole");
    nothing_written(&server);
}

#[test]
fn a_held_contact_listed_again_at_a_newer_version_goes_on_the_reread_list() {
    // (The entry a page ended with comes back at the front of the next one. The run holds it
    // from an earlier read at the first page's version, and the overlap is the only place it
    // learns the newer one: a walk that dropped the repeat unheard would leave the held contact
    // at its old version for good (#1365 review).)
    let server = PublicServer { held_overlap: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("pf-held").unwrap(),
        change_key: None,
        display_name: "Held book".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let mut run = public_run(&client, &server);
    let mut room = crate::directory_run::ContactsRoom::new(0);
    // (Both held at the version the first page lists: only the overlap's newer key can put a
    // contact on the reread list here — an unknown held version would already queue it from the
    // first page and hide the overlap path (#1365 review).)
    let seen = std::collections::HashMap::from([("c-h-1".to_owned(), "K1".to_owned()), ("c-h-2".to_owned(), "K1".to_owned())]);
    let Some(Ok((contacts, complete, retry, _listing, _seen, changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &folder,
        &mut room,
        1,
        &seen,
        false,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't read");
    };
    // (Two pages agree at the seam and the walk reached its end with every listed id held or
    // fetched — and a walk over two requests still says nothing of what may have moved
    // between them, so the book stays a part-book; and with nothing left to fetch there is
    // no capacity wait to ask another round for either (#1270 review round 39).)
    assert!(!complete, "the listing walked to its end over two pages, and two pages vouch for themselves only");
    assert!(!retry, "every listed id stands fetched: no round could bring what this walk didn't leave out");
    assert!(contacts.is_empty(), "both contacts are held already: this read brings nothing new");
    assert_eq!(changed, vec![("c-h-2".to_owned(), "K2".to_owned())], "the overlap renews the held version, and the stale one is gone from the list");
}

/// The walk's first page splits its payload over two `Items` containers and the flag marks that
/// page alone; a clean last page must not make the book whole again. Only the terminal page's
/// accumulation let a split middle page slip through once the last answer came clean (#1270
/// review round 34).
#[test]
fn a_split_contacts_page_is_not_mended_by_a_clean_end() {
    struct SplitFirstPage;
    impl HttpExchange for SplitFirstPage {
        fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let contact = |id: &str| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"K1\"/></t:Contact>");
            let answer = if body.contains("<m:FindItem") {
                let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
                if offset == 0 {
                    response(
                        "FindItem",
                        &format!(
                            "<m:FindItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                             <m:RootFolder TotalItemsInView=\"3\" IncludesLastItemInRange=\"false\"><t:Items>{}{}</t:Items><t:Items>{}</t:Items></m:RootFolder>\
                             </m:FindItemResponseMessage>",
                            contact("c-a"),
                            contact("c-b"),
                            contact("c-hidden"),
                        ),
                    )
                } else {
                    items_raw_text(&format!("{}{}", contact("c-b"), contact("c-c")), "3", true)
                }
            } else {
                let xml: Vec<String> = ["c-a", "c-b", "c-c"]
                    .into_iter()
                    .filter(|id| body.contains(&format!("Id=\"{id}\"")))
                    .map(|id| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"K1\"/><t:DisplayName>Person {id}</t:DisplayName></t:Contact>"))
                    .collect();
                contacts_whole(&xml)
            };
            std::future::ready(Ok(HttpResponse::new(200, answer.into_bytes())))
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &SplitFirstPage);
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let Some(Ok((contacts, complete, _retry, listing, _seen, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &short_total_folder("pf-split"),
        &mut room,
        1,
        &std::collections::HashMap::new(),
        false,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't read");
    };
    assert_eq!(contacts.len(), 3, "the contacts the clean pages brought stand");
    assert!(!complete, "the split page's word is never mended by the clean end: complete {complete}");
    assert!(listing.is_none(), "a walk that couldn't tell which container held the listing gives no inventory: {listing:?}");
}

/// A picked book the first pass couldn't take whole still asks about the contacts the mailbox
/// holds that its listing left out: the download goes to the merge incomplete yet with its
/// confirmed removals, instead of a silence that keeps every cached contact of the book whatever
/// the server says. Before, only the whole-listing path asked, and an incomplete first-pass pick
/// published nothing at all (#1270 review round 34).
#[test]
fn a_split_pick_asks_about_the_cached_contacts_its_listing_left_out() {
    let server = PublicServer { split_held: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-split", "Split book", PublicFolderKind::Contacts)];
    request.contact_held =
        Some(vec![mailcraft_model::sync::BookHeld { book: "pf-split".into(), ids: vec!["c-q-held".to_owned()], public: true, cursor: 0 }]);
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-split")).expect("the pick is told");
    assert!(!book.complete, "the split listing never claims wholeness");
    let ids: Vec<&str> = book.contacts.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["c-q-0", "c-q-1"], "the contacts the readable container brought ride with it: {ids:?}");
    assert!(
        book.gone.iter().any(|g| g == "c-q-held"),
        "the cached contact the server has none of is named gone though the book isn't whole: {:?}",
        book.gone
    );
    nothing_written(&server);
}

/// A terminal page whose count can't be read says nothing of what the book holds: the contacts it
/// named stand, the book isn't whole, and a reconciliation hands no room back for the contacts it
/// left out (#1270 review).
#[test]
fn an_unreadable_total_on_a_contacts_page_withholds_completeness_and_deletion_evidence() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = ShortTotal { ids: &["c-a"], total: "bad" };
    let mut run = public_run(&client, &server);
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let Some(Ok((contacts, complete, _retry, listing, _seen, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &short_total_folder("pf-bad-first"),
        &mut room,
        1,
        &std::collections::HashMap::new(),
        false,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't read");
    };
    assert_eq!(contacts.len(), 1, "the contact the page named stands");
    assert!(!complete && listing.is_none(), "an unreadable count finishes nothing and gives no listing");
    // (The reconciliation: the page names only c-a while the run holds c-b too.)
    let seen = std::collections::HashMap::from([("c-a".to_owned(), "K1".to_owned()), ("c-b".to_owned(), "K1".to_owned())]);
    let mut run = public_run(&client, &server);
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let Some(Ok((_c, _complete, _retry, listing, _seen, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &short_total_folder("pf-bad-again"),
        &mut room,
        1,
        &seen,
        true,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't listed");
    };
    assert!(listing.is_none(), "so c-b is not credited as gone");
}

/// The public book's walk charges its raw budget only for ids it newly retains: a stable
/// listing whose distinct ids fit stays whole and keeps its deletion evidence however many
/// pages step back over the same seam row (#1270 review round 33).
#[test]
fn a_stable_public_seam_repeat_spends_no_raw_budget() {
    struct SeamBook;
    impl HttpExchange for SeamBook {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetItem") {
                return Ok(HttpResponse::new(
                    200,
                    contacts_whole(&[r#"<t:Contact><t:ItemId Id="c-3" ChangeKey="k"/><t:DisplayName>c-3</t:DisplayName></t:Contact>"#.to_owned()])
                        .into_bytes(),
                ));
            }
            let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
            // (The same walk as the own book's: 1,023 distinct 1,024-byte ids and the short
            // contact fit the 1 MiB budget; only the two seam repeats would tip an
            // over-charging walk past it.)
            let row = |n: u32| format!(r#"<t:DistributionList><t:ItemId Id="g-{:04x}{}" ChangeKey="k"/></t:DistributionList>"#, n, "0".repeat(1_018));
            let xml = if offset == 0 {
                items_raw_text(&(0..512).map(row).collect::<String>(), "1024", false)
            } else if offset == 511 {
                items_raw_text(&(511..1_023).map(row).collect::<String>(), "1024", false)
            } else {
                items_raw_text(&[row(1_022), r#"<t:Contact><t:ItemId Id="c-3" ChangeKey="k"/></t:Contact>"#.to_owned()].concat(), "1024", true)
            };
            Ok(HttpResponse::new(200, xml.into_bytes()))
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &SeamBook);
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let Some(Ok((contacts, complete, _retry, listing, _seen, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &short_total_folder("pf-seam-stable"),
        &mut room,
        1,
        &std::collections::HashMap::new(),
        false,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't read");
    };
    assert_eq!(contacts.len(), 1, "the contact the walk brought stands");
    // (The seam's repeats still cost no byte of the raw-id budget — the walk reads on to its
    // end without one. What a public walk over three pages may no longer do is speak for the
    // book however steady its seams: between its requests the listing can move in ways no
    // page can show, and completeness and the listing credit alike stay withheld. The
    // seam-budget rule itself stays tested on the own book's walk (#1270 review round 39).)
    assert!(!complete, "the distinct ids fit the budget and the walk reaches its end — over three pages, and three pages vouch for themselves only");
    assert!(listing.is_none(), "and the walk speaks for no book: the multi-page credit is withheld however steady its seams");
}

/// The raw-id budget spends the public walk too, and the next refresh hits the same cutoff.
/// Absence still takes nothing from a walk without a listing to vouch for it - but the
/// contacts it left out are asked for by their own ids, where each one-item answer is that
/// id's word: a "not found" carries the deletion one contact forward while the book stays
/// not whole (#1270 review round 33).
#[test]
fn a_junked_public_walk_still_confirms_its_left_out_contacts() {
    struct HugeWalk;
    impl HttpExchange for HugeWalk {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetItem") {
                let gone_row = r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#;
                return Ok(HttpResponse::new(200, response("GetItem", gone_row).into_bytes()));
            }
            let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
            let row = |n: u32| format!(r#"<t:DistributionList><t:ItemId Id="g-{:04x}{}" ChangeKey="k"/></t:DistributionList>"#, n, "0".repeat(1_018));
            let xml = if offset == 0 {
                items_raw_text(&(0..512).map(row).collect::<String>(), "1024", false)
            } else if offset == 511 {
                items_raw_text(&(511..1_023).map(row).collect::<String>(), "1024", false)
            } else {
                // (The seam repeat costs nothing; the two new 1,024-byte ids cross the budget.)
                items_raw_text(&[row(1_022), row(1_023), row(1_024)].concat(), "1024", true)
            };
            Ok(HttpResponse::new(200, xml.into_bytes()))
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &HugeWalk);
    let mut out = EwsDirectoryResult::default();
    out.contacts.push(ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        complete: false,
        contacts: vec![mailcraft_model::remote::RemoteContact { id: "c-x".into(), change_key: "k".into(), ..Default::default() }],
        gone: Vec::new(),
        folder: Some(RemoteContactFolder {
            id: "pf-huge".into(),
            name: "Huge".into(),
            owner: FolderOwner::Public,
            writable: false,
            ..Default::default()
        }),
        ..Default::default()
    });
    let mut room = crate::directory_run::ContactsRoom::new(50);
    crate::standin::block_on(run.reconcile_books(
        1,
        &mut out,
        &[picked("pf-huge", "Team / Huge", PublicFolderKind::Contacts)],
        &mut room,
        None,
        &mut std::collections::HashMap::new(),
    ))
    .unwrap()
    .ok()
    .unwrap();
    let book = &out.contacts[0];
    assert!(book.gone.iter().any(|g| g == "c-x"), "the junked walk's omission was confirmed by the id's own answer: {book:?}");
    assert!(book.contacts.is_empty(), "and the confirmed copy leaves the book: {:?}", book.contacts);
}

/// The reconciliation's confirmation asks presence and absence only: a live copy too big for the
/// room must not cut the batch before the later "not found"s are answered — the deletions behind
/// an oversized contact used to go unconfirmed, and the engine removed nothing (#1270 review
/// round 34).
#[test]
fn a_reconciliation_confirmation_asks_past_an_oversized_live_copy() {
    struct FatAndGone;
    impl crate::http::HttpExchange for FatAndGone {
        async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:GetItem") {
                let fat = format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-fat" ChangeKey="k"/><t:DisplayName>{}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#,
                    "0".repeat(8_000)
                );
                let gone = r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#;
                let messages = format!(
                    "{}{}",
                    if body.contains(r#"Id="c-fat""#) { fat.as_str() } else { "" },
                    if body.contains(r#"Id="c-gone2""#) { gone } else { "" },
                );
                return Ok(crate::http::HttpResponse::new(200, response("GetItem", &messages).into_bytes()));
            }
            let offset: u32 = body.split(r#"Offset=""#).nth(1).and_then(|rest| rest.split('"').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
            let row = |n: u32| format!(r#"<t:DistributionList><t:ItemId Id="g-{:04x}{}" ChangeKey="k"/></t:DistributionList>"#, n, "0".repeat(1_018));
            let xml = if offset == 0 {
                items_raw_text(&(0..512).map(row).collect::<String>(), "1024", false)
            } else if offset == 511 {
                items_raw_text(&(511..1_023).map(row).collect::<String>(), "1024", false)
            } else {
                items_raw_text(&[row(1_022), row(1_023), row(1_024)].concat(), "1024", true)
            };
            Ok(crate::http::HttpResponse::new(200, xml.into_bytes()))
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &FatAndGone);
    let mut out = EwsDirectoryResult::default();
    out.contacts.push(ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        complete: false,
        contacts: vec![mailcraft_model::remote::RemoteContact { id: "c-fat".into(), change_key: "k".into(), ..Default::default() }],
        gone: Vec::new(),
        folder: Some(RemoteContactFolder {
            id: "pf-fat2".into(),
            name: "Fat".into(),
            owner: FolderOwner::Public,
            writable: false,
            ..Default::default()
        }),
        ..Default::default()
    });
    // (Room for one minimal copy: the fat live answer doesn't fit — an ordinary confirmation
    // would stop the batch at it.)
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    // (c-gone2 stands in the mailbox cache only: the confirmation asks the cache's ids too,
    // not just the copies this run happened to fetch.)
    let held = [mailcraft_model::sync::BookHeld { book: "pf-fat2".into(), ids: vec!["c-gone2".to_owned()], public: true, cursor: 0 }];
    crate::standin::block_on(run.reconcile_books(
        1,
        &mut out,
        &[picked("pf-fat2", "Team / Fat", PublicFolderKind::Contacts)],
        &mut room,
        Some(&held),
        &mut std::collections::HashMap::new(),
    ))
    .unwrap()
    .ok()
    .unwrap();
    let book = &out.contacts[0];
    assert!(book.gone.iter().any(|g| g == "c-gone2"), "the deletion behind the oversized copy is confirmed too: {:?}", book.gone);
    assert!(
        book.contacts.iter().any(|c| c.id == "c-fat"),
        "the live copy the server answered stands on the server - and the confirmation kept no second copy: {:?}",
        book.contacts
    );
    assert_eq!(
        book.contacts.iter().filter(|c| c.id == "c-fat").count(),
        1,
        "exactly one copy of the live contact stands: the ask-only confirmation reports its standing and keeps none of its own (#1270 review round 35)"
    );
}

/// A listing the book's share cuts mid-page still says the page named every entry it carried:
/// the share cut says which contacts the run couldn't keep, not which ones the server didn't
/// name — a removal word for one the page named past the cut must not survive it
/// (#1270 review round 25).
#[test]
fn a_share_cut_mid_page_still_records_the_contacts_the_page_named() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = ShortTotal { ids: &["c-m-1", "c-m-2", "c-m-3", "c-m-4"], total: "4" };
    let mut run = public_run(&client, &server);
    // (Room for exactly one new contact: the walk queues c-m-1 and stops at c-m-2, while
    // c-m-3 and c-m-4 stand on the page it had already decoded.)
    let mut room = crate::directory_run::ContactsRoom::sized(1, usize::MAX);
    let mut observed = std::collections::HashSet::new();
    let Some(Ok((_contacts, complete, _retry, _listing, all_ids, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &short_total_folder("pf-cut"),
        &mut room,
        1,
        &std::collections::HashMap::new(),
        false,
        &mut observed,
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't read");
    };
    assert!(!complete, "a listing the share cut short is not the whole book");
    for id in ["c-m-1", "c-m-2", "c-m-3", "c-m-4"] {
        assert!(all_ids.iter().any(|seen| seen == id), "the page named {id} before the share ran out: {all_ids:?}");
        assert!(observed.contains(id), "and the sink carries it for a later failed round: {observed:?}");
    }
}

/// A contacts `GetItem` answer that can't be paired with the ids asked — here a "not found" and
/// two successes naming the contacts in the other order — settles no contact as gone by position;
/// a correctly paired "not found" still does (#1270 review).
#[test]
fn a_misaligned_contact_batch_settles_no_contact_as_gone() {
    let ids = vec![("c-a".to_owned(), "K".to_owned()), ("c-b".to_owned(), "K".to_owned())];
    let not_found =
        "<m:GetItemResponseMessage ResponseClass=\"Error\"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>";
    let found = |id: &str| {
        format!(
            "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items>\
             <t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"K\"/><t:DisplayName>Person {id}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"
        )
    };
    let get = crate::directory::GetContactItems::new(&ids);
    let reply = crate::reply::Reply::parse(response("GetItem", &format!("{not_found}{}{}", found("c-b"), found("c-a"))).as_bytes()).unwrap();
    let got = get.answer(&reply).unwrap();
    assert!(!matches!(got[0], crate::directory::GotContact::Gone), "the first row is nobody's word: the answer is longer than the request");
    // (Paired with the right length and the right ids, a "not found" is the contact's own word.)
    let get = crate::directory::GetContactItems::new(&ids[..1]);
    let reply = crate::reply::Reply::parse(response("GetItem", not_found).as_bytes()).unwrap();
    assert!(matches!(get.answer(&reply).unwrap()[0], crate::directory::GotContact::Gone), "a one-item answer settles it");
    // (And a success naming the other contact at the first place shows the order is wrong.)
    let get = crate::directory::GetContactItems::new(&ids);
    let reply = crate::reply::Reply::parse(response("GetItem", &format!("{}{not_found}", found("c-b"))).as_bytes()).unwrap();
    let got = get.answer(&reply).unwrap();
    assert!(!matches!(got[1], crate::directory::GotContact::Gone), "the not-found beside a misplaced success is nobody's word");
}

/// The same for a success row holding both contacts asked for: a "not found" and then a row of
/// the second and the first contact is no word of the first one (#1270 review).
#[test]
fn a_success_row_holding_several_contacts_settles_no_contact_as_gone() {
    let ids = vec![("c-a".to_owned(), "K".to_owned()), ("c-b".to_owned(), "K".to_owned())];
    let not_found =
        "<m:GetItemResponseMessage ResponseClass=\"Error\"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>";
    let both = "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items>\
         <t:Contact><t:ItemId Id=\"c-b\" ChangeKey=\"K\"/><t:DisplayName>B</t:DisplayName></t:Contact>\
         <t:Contact><t:ItemId Id=\"c-a\" ChangeKey=\"K\"/><t:DisplayName>A</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>";
    let get = crate::directory::GetContactItems::new(&ids);
    let reply = crate::reply::Reply::parse(response("GetItem", &format!("{not_found}{both}")).as_bytes()).unwrap();
    let got = get.answer(&reply).unwrap();
    assert!(!matches!(got[0], crate::directory::GotContact::Gone), "c-a is in the answer, so it can't be gone");
}

/// The same for a success row that holds no contact: a "not found" beside it settles nothing
/// (#1270 review).
#[test]
fn a_success_row_without_a_contact_settles_no_contact_as_gone() {
    let ids = vec![("c-a".to_owned(), "K".to_owned()), ("c-b".to_owned(), "K".to_owned())];
    let not_found =
        "<m:GetItemResponseMessage ResponseClass=\"Error\"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>";
    let get = crate::directory::GetContactItems::new(&ids);
    for hollow in [
        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items/></m:GetItemResponseMessage>",
        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode></m:GetItemResponseMessage>",
        // (A contact without a readable id names nobody.)
        "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:DisplayName>Nameless</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>",
    ] {
        let reply = crate::reply::Reply::parse(response("GetItem", &format!("{not_found}{hollow}")).as_bytes()).unwrap();
        let got = get.answer(&reply).unwrap();
        assert!(!matches!(got[0], crate::directory::GotContact::Gone), "a row with no contact is no pairing: {hollow}");
    }
}

/// A page that says a total which isn't a count, followed by pages with good counts: the unreadable
/// total is not forgotten at the terminal page, so the book isn't whole and gives no listing to
/// remove cached contacts by (#1270 review).
#[test]
fn an_unreadable_total_on_an_early_contacts_page_withholds_completeness() {
    struct BadFirst;
    impl HttpExchange for BadFirst {
        fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let answer = if body.contains("<m:FindItem") {
                let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
                let contact = |id: &str| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"K1\"/></t:Contact>");
                if off == 0 {
                    items_raw_text(&(contact("c-1") + &contact("c-2") + &contact("c-3")), "bad", false)
                } else {
                    items_raw_text(&(contact("c-3") + &contact("c-4")), "4", true)
                }
            } else if body.contains("<m:GetItem") {
                let xml: Vec<String> = ["c-1", "c-2", "c-3", "c-4"]
                    .iter()
                    .filter(|id| body.contains(&format!("Id=\"{id}\"")))
                    .map(|id| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"K1\"/><t:DisplayName>P {id}</t:DisplayName></t:Contact>"))
                    .collect();
                contacts_whole(&xml)
            } else {
                panic!("only a folder listing or an item read is asked for here")
            };
            std::future::ready(Ok(HttpResponse::new(200, answer.into_bytes())))
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &BadFirst);
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let Some(Ok((contacts, complete, _retry, listing, _seen, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &short_total_folder("pf-bad-early"),
        &mut room,
        1,
        &std::collections::HashMap::new(),
        false,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't read");
    };
    assert_eq!(contacts.len(), 4, "every contact the pages named is read");
    assert!(!complete && listing.is_none(), "the first page's unreadable count is kept to the end");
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
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "3", false), (2, &[], "2", true)] });
    assert_eq!(found, ["pf-a", "pf-b"], "what the first page brought stands");
    assert!(cut, "the count fell between the pages: a folder was stepped over");
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "3", false), (2, &["pf-c"], "3", true)] });
    assert_eq!(found.len(), 3);
    assert!(!cut, "an unchanged count leaves the listing whole");
}

/// A folder named twice by the pages of one parent says the order moved between the requests and
/// C was stepped over: the one row stays, and the listing says it isn't the whole tree. Pages
/// that hold still end the listing whole (#1270 review).
#[test]
fn a_folder_repeated_across_pages_makes_the_listing_partial() {
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "4", false), (2, &["pf-b", "pf-d"], "4", true)] });
    assert_eq!(found, ["pf-a", "pf-b", "pf-d"], "each folder once");
    assert!(cut, "the repeat shows the listing moved: C may never have been seen");
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "4", false), (2, &["pf-c", "pf-d"], "4", true)] });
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
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "3", false), (2, &[], "", true)] });
    assert_eq!(found, ["pf-a", "pf-b"], "what the first page brought stands");
    assert!(cut, "the count was three, the walk reached two, and the last page went silent");
    let (found, cut) = walk_folders(&FolderPager { pages: &[(0, &["pf-a", "pf-b"], "2", false), (2, &[], "", true)] });
    assert_eq!(found, ["pf-a", "pf-b"]);
    assert!(!cut, "the walk reached every folder the count spoke of; a silent last page ends it whole");
}

/// A contacts walk whose last page names no count: the first page counted three contacts and the
/// walk reached two, so the book holds more than the listing saw — the contacts stand, but the
/// listing says nothing of what the book holds (#1270 review round 20).
#[test]
fn a_contacts_page_silent_about_its_total_is_held_to_the_first_pages_count() {
    struct SilentEnd;
    impl HttpExchange for SilentEnd {
        fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let answer = if body.contains("<m:FindItem") {
                let off: u32 = body.split("Offset=\"").nth(1).and_then(|r| r.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
                let page = if off == 0 {
                    "<t:Contact><t:ItemId Id=\"c-1\" ChangeKey=\"K1\"/></t:Contact>\
                     <t:Contact><t:ItemId Id=\"c-2\" ChangeKey=\"K1\"/></t:Contact>"
                        .to_owned()
                } else {
                    "<t:Contact><t:ItemId Id=\"c-2\" ChangeKey=\"K1\"/></t:Contact>".to_owned()
                };
                let total = if off == 0 { " TotalItemsInView=\"3\"" } else { "" };
                let last = if off == 0 { "false" } else { "true" };
                response(
                    "FindItem",
                    &format!(
                        "<m:FindItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
                         <m:RootFolder IndexedPagingOffset=\"0\"{total} IncludesLastItemInRange=\"{last}\"><t:Items>{page}</t:Items></m:RootFolder>\
                         </m:FindItemResponseMessage>"
                    ),
                )
            } else {
                let xml: Vec<String> = ["c-1", "c-2"]
                    .iter()
                    .filter(|id| body.contains(&format!("Id=\"{id}\"")))
                    .map(|id| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"K1\"/><t:DisplayName>Person {id}</t:DisplayName></t:Contact>"))
                    .collect();
                contacts_whole(&xml)
            };
            std::future::ready(Ok(HttpResponse::new(200, answer.into_bytes())))
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &SilentEnd);
    let mut room = crate::directory_run::ContactsRoom::new(10);
    let Some(Ok((contacts, complete, _retry, listing, _seen, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &short_total_folder("pf-silent"),
        &mut room,
        1,
        &std::collections::HashMap::new(),
        false,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't read");
    };
    assert_eq!(contacts.len(), 2, "both contacts the pages named stand");
    assert!(!complete, "a last page silent about its total can't finish a book the first page counted larger");
    assert!(listing.is_none(), "and its listing is no evidence of what the book holds");
}

/// One terminal page naming `ids` (each at key `K1`) and counting the book at `total`.
struct ShortTotal {
    ids: &'static [&'static str],
    total: &'static str,
}

impl HttpExchange for ShortTotal {
    fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        let answer = if body.contains("<m:FindItem") {
            let page: String = self.ids.iter().map(|id| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"K1\"/></t:Contact>")).collect();
            items_raw_text(&page, self.total, true)
        } else if body.contains("<m:GetItem") {
            let xml: Vec<String> = self
                .ids
                .iter()
                .filter(|id| body.contains(&format!("Id=\"{id}\"")))
                .map(|id| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"K1\"/><t:DisplayName>Person {id}</t:DisplayName></t:Contact>"))
                .collect();
            contacts_whole(&xml)
        } else {
            panic!("only a folder listing or an item read is asked for here")
        };
        std::future::ready(Ok(HttpResponse::new(200, answer.into_bytes())))
    }
}

fn short_total_folder(id: &str) -> crate::folder::FolderInfo {
    crate::folder::FolderInfo {
        id: crate::folder::FolderId::new(id).unwrap(),
        change_key: None,
        display_name: "Counted book".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    }
}

/// A retry lists a held contact (unchanged, so nothing to fetch for it) and a new one, and counts
/// the book at one: the floor is the contacts the listing named, not only the ones fetched, so
/// the count contradicts the listing — the book isn't whole and the listing proves nothing of
/// what the book no longer holds (#1270 review).
#[test]
fn a_short_count_over_a_held_contact_finishes_nothing_on_a_retry() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = ShortTotal { ids: &["c-held", "c-new"], total: "1" };
    let mut run = public_run(&client, &server);
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let seen = std::collections::HashMap::from([("c-held".to_owned(), "K1".to_owned())]);
    let Some(Ok((contacts, complete, _retry, listing, _seen, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &short_total_folder("pf-retry"),
        &mut room,
        1,
        &seen,
        false,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't read");
    };
    assert_eq!(contacts.len(), 1, "the new contact is fetched: {contacts:?}");
    assert!(!complete, "a count under the contacts listed finishes nothing");
    assert!(listing.is_none(), "and its listing is no evidence of what the book holds");
}

/// The listing-only reconciliation counts the same way: nothing is fetched, so the floor can
/// only come from what the listing named — a short count must not hand the room of the contacts
/// it left out back (#1270 review).
#[test]
fn a_short_count_finishes_no_reconciliation() {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let server = ShortTotal { ids: &["c-a", "c-b"], total: "1" };
    let mut run = public_run(&client, &server);
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let seen = std::collections::HashMap::from([("c-a".to_owned(), "K1".to_owned()), ("c-b".to_owned(), "K1".to_owned())]);
    let Some(Ok((_contacts, _complete, _retry, listing, _seen, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &short_total_folder("pf-reconcile"),
        &mut room,
        1,
        &seen,
        true,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't listed");
    };
    assert!(listing.is_none(), "a count under the contacts listed is no whole listing, so no deletion credit follows from it");
}

/// Two pages that count the same book differently: the first says three, exactly what the walk
/// reaches, and reads as whole as such; the terminal one says four. One of them is wrong about
/// what the walk was shown — the server counts entries the listing never named — and no terminal
/// check may take either for the book's word: the contacts stand, the book isn't whole, and the
/// listing proves nothing of what the book holds. The first count stands at the walk's reach on
/// purpose: a larger one would already break the terminal check on its own, and the test would
/// say nothing about the clash (#1270 review round 21).
#[test]
fn pages_that_count_the_same_book_differently_finish_nothing() {
    struct ClashingTotals;
    impl HttpExchange for ClashingTotals {
        fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let answer = if body.contains("<m:FindItem") {
                let off: usize = body.split("Offset=\"").nth(1).and_then(|r| r.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
                if off == 0 {
                    items_raw_text(
                        "<t:Contact><t:ItemId Id=\"c-1\" ChangeKey=\"K1\"/></t:Contact><t:Contact><t:ItemId Id=\"c-2\" ChangeKey=\"K1\"/></t:Contact>",
                        "3",
                        false,
                    )
                } else {
                    items_raw_text(
                        "<t:Contact><t:ItemId Id=\"c-2\" ChangeKey=\"K1\"/></t:Contact><t:Contact><t:ItemId Id=\"c-3\" ChangeKey=\"K1\"/></t:Contact>",
                        "4",
                        true,
                    )
                }
            } else if body.contains("<m:GetItem") {
                let xml: Vec<String> = ["c-1", "c-2", "c-3"]
                    .iter()
                    .filter(|id| body.contains(&format!("Id=\"{id}\"")))
                    .map(|id| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"K1\"/><t:DisplayName>Person {id}</t:DisplayName></t:Contact>"))
                    .collect();
                contacts_whole(&xml)
            } else {
                panic!("only a folder listing or an item read is asked for here");
            };
            std::future::ready(Ok(HttpResponse::new(200, answer.into_bytes())))
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &ClashingTotals);
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let Some(Ok((contacts, complete, _retry, listing, _seen, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &short_total_folder("pf-clash"),
        &mut room,
        1,
        &std::collections::HashMap::new(),
        false,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't read");
    };
    assert_eq!(contacts.len(), 3, "the contacts the pages named stand: {contacts:?}");
    assert!(!complete, "two pages counting one book differently settle nothing: {complete}");
    assert!(listing.is_none(), "and neither count is the book's word about what it holds");
}

/// A stable listing longer than one walk may read: the walk ran out of pages, not room — every
/// seam held and the server never said stop. Relisting now would walk the same pages again and
/// find only ids it holds, so the book stays incomplete without a second pass (#1270 review).
#[test]
fn a_walk_that_runs_out_of_pages_is_not_relisted() {
    struct PageCap;
    impl HttpExchange for PageCap {
        fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let answer = if body.contains("<m:FindItem") {
                let off: usize = body.split("Offset=\"").nth(1).and_then(|r| r.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
                // (Two entries a page, each page leading with the last of the one before — the
                // step back — and no page ever ending the listing.)
                Some(items_raw(
                    &format!(
                        "<t:Contact><t:ItemId Id=\"c-{off}\" ChangeKey=\"K1\"/><t:DisplayName>Entry {off}</t:DisplayName></t:Contact>\
                         <t:Contact><t:ItemId Id=\"c-{}\" ChangeKey=\"K1\"/><t:DisplayName>Entry {}</t:DisplayName></t:Contact>",
                        off + 1,
                        off + 1
                    ),
                    1000,
                    false,
                ))
            } else if body.contains("<m:GetItem") {
                let ids: Vec<String> = body.split("Id=\"c-").skip(1).map(|r| r.chars().take_while(|c| c.is_ascii_digit()).collect()).collect();
                let xml: Vec<String> = ids
                    .iter()
                    .map(|n| format!("<t:Contact><t:ItemId Id=\"c-{n}\" ChangeKey=\"K1\"/><t:DisplayName>Entry {n}</t:DisplayName></t:Contact>"))
                    .collect();
                Some(contacts_whole(&xml))
            } else {
                None
            };
            let answer = answer.expect("only a folder listing or an item read is asked for here");
            std::future::ready(Ok(HttpResponse::new(200, answer.into_bytes())))
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("pf-cap").unwrap(),
        change_key: None,
        display_name: "Endless book".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let mut run = public_run(&client, &PageCap);
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let Some(Ok((contacts, complete, retry, listing, _seen, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &folder,
        &mut room,
        1,
        &std::collections::HashMap::new(),
        false,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't read");
    };
    assert!(!contacts.is_empty(), "the pages walked bring their contacts");
    assert!(!complete, "the listing never said it ended: the book isn't whole");
    assert!(!retry, "the walk ran out of pages, not room: a second walk would read the same pages");
    assert!(listing.is_none(), "what the book holds at its end was never seen");
}

/// The same page-capped walk, but this room can't hold everything it listed: the fetch runs out
/// of the book's share partway, and a later run with room to spare can bring the rest — worth
/// relisting even though the listing itself ran to the page cap (#1270 review).
#[test]
fn a_page_capped_walk_whose_fetch_ran_out_of_room_is_relisted() {
    struct PageCapFetch;
    impl HttpExchange for PageCapFetch {
        fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let answer = if body.contains("<m:FindItem") {
                let off: usize = body.split("Offset=\"").nth(1).and_then(|r| r.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
                Some(items_raw(
                    &format!(
                        "<t:Contact><t:ItemId Id=\"c-{off}\" ChangeKey=\"K1\"/><t:DisplayName>Entry {off}</t:DisplayName></t:Contact>\
                         <t:Contact><t:ItemId Id=\"c-{}\" ChangeKey=\"K1\"/><t:DisplayName>Entry {}</t:DisplayName></t:Contact>",
                        off + 1,
                        off + 1
                    ),
                    1000,
                    false,
                ))
            } else if body.contains("<m:GetItem") {
                let ids: Vec<String> = body.split("Id=\"c-").skip(1).map(|r| r.chars().take_while(|c| c.is_ascii_digit()).collect()).collect();
                let xml: Vec<String> = ids
                    .iter()
                    .map(|n| format!("<t:Contact><t:ItemId Id=\"c-{n}\" ChangeKey=\"K1\"/><t:DisplayName>Entry {n}</t:DisplayName></t:Contact>"))
                    .collect();
                Some(contacts_whole(&xml))
            } else {
                None
            };
            let answer = answer.expect("only a folder listing or an item read is asked for here");
            std::future::ready(Ok(HttpResponse::new(200, answer.into_bytes())))
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("pf-cap2").unwrap(),
        change_key: None,
        display_name: "Endless book".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Edit,
    };
    let mut run = public_run(&client, &PageCapFetch);
    // (Room for a handful of contacts and pages enough for the whole walk: the listing isn't
    // cut short, the fetch is.)
    let base = crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default());
    let mut room = crate::directory_run::ContactsRoom::sized(10_000, 4 * base + 100);
    let Some(Ok((contacts, complete, retry, listing, _seen, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &folder,
        &mut room,
        1,
        &std::collections::HashMap::new(),
        false,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't read");
    };
    assert!(!contacts.is_empty() && contacts.len() < 100, "the room kept its first handful of the ids the walk listed: {:?}", contacts.len());
    assert!(!complete, "the fetch stopped short of the ids it listed: the book isn't whole");
    assert!(retry, "the fetch ran out of room, not just the listing of pages: a later run can read the rest");
    assert!(listing.is_none(), "what the book holds at its end was never seen");
}

#[test]
fn an_own_book_listed_in_another_order_the_second_time_still_brings_every_contact_once() {
    let server = PublicServer { shares: true, own_big: 6000, reorder: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-m-0", "Empty pick", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let own = result
        .contacts
        .iter()
        .find(|d| d.folder.as_ref().is_some_and(|f| f.owner == mailcraft_model::contact_sync::FolderOwner::Own))
        .expect("the own book is told");
    let ids: std::collections::HashSet<String> = own.contacts.iter().map(|c| c.id.clone()).collect();
    assert_eq!((own.contacts.len(), ids.len()), (6000, 6000));
    assert!((0..6000).all(|i| ids.contains(&format!("c-w-{i}"))));
    // (Every contact came once — but a listing that names them all in a different order has
    // moved between the two requests, and a contact one of its shifts stepped over is none of
    // the confirmation's candidates: it names no id the first listing held. The contacts stand,
    // and nothing may be taken for gone on this listing's strength (#1270 review).)
    assert!(!own.complete, "a listing that lost the order lost the proof: {own:?}");
    nothing_written(&server);
}

#[test]
fn a_second_default_folder_under_the_contacts_name_adds_nothing_to_the_first_book() {
    // (The continuation comes back to the short own book under the name it had in the first
    // pass — the main book, which is named by nothing of its own. When the second lookup
    // resolves that name to a different physical folder, the continuation reads another
    // folder: its contacts must not be mixed into the first book's download (#1365 review).)
    let server = PublicServer { shares: true, own_big: 6000, moved_default: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-m-0", "Empty pick", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let own = result
        .contacts
        .iter()
        .find(|d| d.folder.as_ref().is_some_and(|f| f.owner == mailcraft_model::contact_sync::FolderOwner::Own))
        .expect("the own book is told");
    let ids: std::collections::HashSet<String> = own.contacts.iter().map(|c| c.id.clone()).collect();
    assert!(!ids.contains("c-z-1"), "the moved default's contact is no part of the first book: {}", own.contacts.len());
    assert!(!own.contacts.is_empty() && !own.complete, "the first pass's contacts stand, still cut short");
    nothing_written(&server);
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
fn a_public_book_says_when_the_run_read_it() {
    // (Every contacts list the run reads carries the run's start time - the public books too:
    // consumers reconciling an uncertain create read that timestamp (#1365 review).)
    let server = PublicServer::new();
    let mut request = request();
    request.public = vec![picked("pf-m-0", "Empty pick", PublicFolderKind::Contacts)];
    request.read_at = 777;
    let result = run(&server, &request);
    let free = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-m-0")).expect("the empty pick is told");
    assert_eq!(free.read_at, 777, "the public download carries the run's start time");
    nothing_written(&server);
}

#[test]
fn a_shifted_book_listing_keeps_one_entry_per_contact() {
    // (A contact is deleted while the book is read and the listing shifts: a page names an
    // entry again that this listing already holds from further back than its last one. One
    // entry per id - a repeat may not take a second place in the read (#1365 review).)
    let server = PublicServer { shifted_book: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-shift", "Shifting book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-shift")).expect("the picked book is told");
    let ids: Vec<&str> = book.contacts.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(book.contacts.len(), 4, "four entries for four contacts: {ids:?}");
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), 4, "one entry per contact: {ids:?}");
    assert!(!book.complete, "a shifted listing is not whole");
    nothing_written(&server);
}

/// The listing shifts between the two requests and the seam stays intact: the second page leads
/// with the entry the walk stepped back to, and only further down the page names entries it
/// already brought. Whatever moved up behind that intact seam went unseen — the book isn't whole
/// and none of it may be taken for deleted, even when every contact the listing named was read
/// successfully (#1270 review).
#[test]
fn a_book_that_shifts_behind_an_intact_seam_is_not_whole() {
    let server = PublicServer { reshuffled_mid: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-mid", "Reshuffled book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-mid")).expect("the picked book is told");
    let ids: Vec<&str> = book.contacts.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["c-m-a", "c-m-b", "c-m-c", "c-m-e"], "what the listing named stands, each once: {ids:?}");
    assert!(!book.complete, "a repeat outside the page overlap says the order moved: the book isn't whole");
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
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let mut events = crate::directory_run::EventsRoom::for_tests(2, 1 << 20);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut room, &mut events, &[])).unwrap().ok().unwrap();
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
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let mut events = crate::directory_run::EventsRoom::for_tests(2, 4096);
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut room, &mut events, &[])).unwrap().ok().unwrap();
    let download = out.events.iter().find(|d| d.calendar == "pf-turn").unwrap();
    let turned = download.events.iter().find(|e| e.id == "ev-t").unwrap_or_else(|| {
        panic!("the master stands again where the copy didn't fit: {:?}", download.events.iter().map(|e| (&e.id, e.kind)).collect::<Vec<_>>())
    });
    assert_eq!(turned.kind, mailcraft_model::remote::RemoteEventKind::SeriesMaster, "the master came back, the oversize copy didn't");
    assert_eq!(turned.change_key, "K1", "the listing's version of the master");
    assert!(!download.complete, "the copy the budget refused waits for the next read");
}

#[test]
fn a_shifted_own_listing_names_each_contact_once() {
    // (The own book shifts between its pages and names contacts again from further back than
    // the seam: one entry per id, the newer version's key standing. A second entry would read
    // the contact twice and spend a second place of the run's room where another contact could
    // still have fit - and the listing stays not whole all the same (#1365 review).)
    let server = PublicServer { own_shift: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("o-shift").unwrap(),
        change_key: None,
        display_name: "Own shifted".to_owned(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: String::new(),
        rights: mailcraft_model::Rights::Read,
    };
    let (ids, listed) = crate::standin::block_on(run.list_book(&folder, None)).unwrap().ok().unwrap();
    let held: Vec<(&str, &str)> = ids.iter().map(|(id, key)| (id.as_str(), key.as_str())).collect();
    assert_eq!(held, [("o-0", "K1"), ("o-1", "K1"), ("o-2", "K2"), ("o-3", "K1")], "one entry per contact, the newer key standing");
    assert!(!listed, "the shift keeps the listing not whole");
    nothing_written(&server);
}

#[test]
fn a_shifted_listing_still_leaves_room_for_new_contacts() {
    // (The listing shifts on every page and names 499 contacts again each time: the repeats
    // must not fill the listing cap. Every page's one new contact still gets its place - five
    // hundred forty-four distinct ids, far under the cap - while the shift keeps the listing
    // not whole all the same (#1365 review).)
    let server = PublicServer { shifted_cap: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("pf-cap").unwrap(),
        change_key: None,
        display_name: "Shifted cap".to_owned(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: String::new(),
        rights: mailcraft_model::Rights::Read,
    };
    let (ids, listed) = crate::standin::block_on(run.list_book(&folder, None)).unwrap().ok().unwrap();
    assert_eq!(ids.len(), 544, "one entry per id - the repeats don't spend the cap");
    assert!(ids.iter().any(|(id, key)| id == "new-44" && key == "K1"), "the last page's new contact kept its place");
    assert!(!listed, "the repeated naming keeps the listing not whole");
    nothing_written(&server);
}

#[test]
fn a_contacts_read_cut_at_a_batch_boundary_says_the_room_is_out() {
    // (Twenty-six ids and room for twenty-five: the first batch fills the room exactly and the
    // second is never asked for - capacity is the reason, and the read says so. Twenty-five ids
    // with room for twenty-five fill it with their last batch and stay whole (#1365 review).)
    let server = PublicServer { batch_two_pages: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let ids: Vec<(String, String)> = (0..26).map(|i| (format!("c-b2-{i}"), "K1".to_owned())).collect();
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let (kept, whole, out_of_room, hole, _missing) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &ids,
        &mut room,
        false,
        false,
        false,
        25,
        usize::MAX,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    ))
    .unwrap()
    .ok()
    .unwrap();
    assert_eq!(kept.len(), 25, "the room's places are filled");
    assert!(!whole && out_of_room && !hole, "capacity stopped it at the batch boundary: {whole} {out_of_room} {hole}");
    let asked_26th = server
        .sent
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .any(|(_, body, _, _)| body.contains("<m:GetItem") && body.contains("Id=\"c-b2-25\""));
    assert!(!asked_26th, "the id past the room's places is never asked for");
    let exact: Vec<(String, String)> = (0..25).map(|i| (format!("c-b2-{i}"), "K1".to_owned())).collect();
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let (kept, whole, out_of_room, hole, _missing) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &exact,
        &mut room,
        false,
        false,
        false,
        25,
        usize::MAX,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    ))
    .unwrap()
    .ok()
    .unwrap();
    assert_eq!(kept.len(), 25, "the last batch filled the room exactly");
    assert!(whole && !out_of_room && !hole, "a read that ends with its last batch is whole: {whole} {out_of_room} {hole}");
    nothing_written(&server);
}

#[test]
fn a_fallback_read_with_the_share_full_sends_no_further_request() {
    // (The batch answer had to be read one at a time, and the first contact fills the book's
    // byte share exactly: the next id can't be kept even when read, so no request goes out and
    // no unit of the run-wide one-at-a-time budget is spent - a later book still needs them
    // (#1365 review).)
    let server = PublicServer { fallback_share: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let ids: Vec<(String, String)> = (0..3).map(|i| (format!("c-x-{i}"), "K1".to_owned())).collect();
    // (The book's share: exactly what the first contact holds.)
    let first = mailcraft_model::remote::RemoteContact {
        id: "c-x-0".to_owned(),
        change_key: "K1".to_owned(),
        display_name: "Person 0".to_owned(),
        ..Default::default()
    };
    let share = crate::directory_run::kept_bytes(&first);
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let (kept, whole, out_of_room, hole, _missing) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &ids,
        &mut room,
        false,
        false,
        false,
        usize::MAX,
        share,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    ))
    .unwrap()
    .ok()
    .unwrap();
    assert_eq!(kept.len(), 1, "the first contact fills the book's share");
    assert!(!whole && out_of_room && !hole, "a capacity stop, not a fetch hole: {whole} {out_of_room} {hole}");
    let extra = server
        .sent
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .filter(|(_, body, _, _)| body.contains("Id=\"c-x-1\"") && !body.contains("Id=\"c-x-2\""))
        .count();
    assert_eq!(extra, 0, "no single request for an id the share can't hold");
    // (A byte left in the share is no room for a contact either: the smallest one wouldn't
    // fit, so the next id isn't asked for.)
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let (kept, whole, out_of_room, _hole, _missing) = crate::standin::block_on(run.read_contacts_whole_reporting(
        &ids,
        &mut room,
        false,
        false,
        false,
        usize::MAX,
        share.saturating_add(1),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut 0u32,
    ))
    .unwrap()
    .ok()
    .unwrap();
    assert_eq!(kept.len(), 1, "the byte left over holds no contact");
    assert!(!whole && out_of_room, "a share with less than the smallest contact left is out of room: {whole} {out_of_room}");
    let extra = server
        .sent
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .filter(|(_, body, _, _)| body.contains("Id=\"c-x-1\"") && !body.contains("Id=\"c-x-2\""))
        .count();
    assert_eq!(extra, 0, "the one-byte remainder sends no request either");
    nothing_written(&server);
}

#[test]
fn a_book_that_lists_nothing_and_never_ends_is_not_relisted() {
    // (A page lists nothing and doesn't say it is the last: the walk can't advance and the
    // server hasn't said the book is empty - a hole in the listing. Another round would meet
    // the same page, so the book isn't worth relisting (#1365 review).)
    let server = PublicServer { stalled_book: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-stall", "Stalled book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-stall")).expect("the stalled pick is told");
    assert!(!book.complete, "a listing that stops without ending isn't whole");
    let listed =
        server.sent.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter().filter(|(_, body, _, _)| body.contains("Id=\"pf-stall\"")).count();
    assert_eq!(listed, 1, "the run knows relisting meets the same page: {listed} listings");
    nothing_written(&server);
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
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let mut events = crate::directory_run::EventsRoom::new();
    crate::standin::block_on(run.public_folders(&request, &mut out, &mut room, &mut events, &[])).unwrap().ok().unwrap();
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
fn a_failed_public_book_says_nothing_about_the_calendar_inventory() {
    // (The books' troubles are said, but the calendar list's wholeness may not hang on them: a
    // book that can't be read leaves the retry's hold on the calendar inventory unbroken, or a
    // calendar list that came whole would still keep cached calendars the server no longer
    // names (#1365 review).)
    let server = PublicServer { shares: true, deny_book: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut request = request();
    request.public = vec![picked("pf-m-0", "Empty pick", PublicFolderKind::Contacts)];
    let mut run = public_run(&client, &server);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = crate::directory_run::ContactsRoom::new(1);
    let mut events = crate::directory_run::EventsRoom::keeping_back(0);
    let cal_short = crate::standin::block_on(run.public_folders(&request, &mut out, &mut room, &mut events, &[])).unwrap().ok().unwrap();
    assert!(!cal_short, "a book the server turns away is no short in the calendar inventory");
    assert!(!out.errors.is_empty(), "and its trouble is still said");
}

#[test]
fn a_failed_public_calendar_keeps_the_calendar_inventory_short() {
    // (The other side of the same line: a calendar the run couldn't read is a short in the
    // calendar inventory, and the retry must not call the list whole over it (#1365 review).)
    let server = PublicServer { deny_calendar: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut request = request();
    request.public = vec![picked("pf-holidays", "Holidays", PublicFolderKind::Calendar)];
    let mut run = public_run(&client, &server);
    let mut out = mailcraft_model::sync::EwsDirectoryResult::default();
    let mut room = crate::directory_run::ContactsRoom::new(0);
    let mut events = crate::directory_run::EventsRoom::keeping_back(1);
    let cal_short = crate::standin::block_on(run.public_folders(&request, &mut out, &mut room, &mut events, &[])).unwrap().ok().unwrap();
    assert!(cal_short, "a calendar that couldn't be read keeps the inventory short");
    assert!(out.errors.iter().any(|e| e.contains("calendar")), "and is said: {:?}", out.errors);
}

#[test]
fn an_own_book_the_second_inventory_names_is_not_taken_for_gone() {
    let server = PublicServer { shares: true, own_big: 6000, late_book: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-m-0", "Empty pick", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let listed = result.contact_listed.iter().find(|p| p.owner == mailcraft_model::contact_sync::FolderOwner::Own).expect("listed whole");
    // The main book once, as the empty id, and the new one.
    assert_eq!(listed.books, [String::new(), "pf-late".to_owned()]);
}

#[test]
fn a_failed_continuation_listing_withholds_the_removal_authority() {
    // (The own books get a second inventory once the picked books had their turn. That listing
    // failing says nothing about the books the first one missed: its removal authority goes
    // with the failure, as it does for a listing cut short — what the first pass brought
    // stands, and nothing may be taken for gone (#1365 review).)
    let server = PublicServer { shares: true, own_big: 6000, deny_contact_root: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-m-0", "Empty pick", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let own = result
        .contacts
        .iter()
        .find(|d| d.folder.as_ref().is_some_and(|f| f.owner == mailcraft_model::contact_sync::FolderOwner::Own))
        .expect("the own book is told");
    assert!(!own.contacts.is_empty() && !own.complete, "the first pass's contacts stand, and the cut short book says so");
    assert!(
        result.contact_listed.iter().all(|p| p.owner != mailcraft_model::contact_sync::FolderOwner::Own),
        "a failed second listing says nothing about what is gone"
    );
    nothing_written(&server);
}

#[test]
fn two_inventories_naming_more_books_than_a_result_may_say_nothing_is_gone() {
    // (The control first: a first inventory that fits and a second that adds nothing leaves the
    // whole inventory as the result's removal authority — so the withheld one below is the union
    // guard's doing, not the first pass's.)
    let same = PublicServer { shares: true, own_big: 6000, own_books: true, late_same: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-m-0", "Empty pick", PublicFolderKind::Contacts)];
    let whole = run(&same, &request);
    assert!(
        whole.contact_listed.iter().any(|p| p.owner == mailcraft_model::contact_sync::FolderOwner::Own && p.books.len() >= 248),
        "the first inventory is there and whole: {:?}",
        whole.contact_listed.iter().map(|p| p.books.len()).collect::<Vec<_>>()
    );
    // (Now the second inventory adds two books: 251 together, more than a result may say.)
    let server = PublicServer { shares: true, own_big: 6000, own_books: true, late_book: true, ..PublicServer::new() };
    let result = run(&server, &request);
    assert!(result.contact_listed.is_empty(), "{:?}", result.contact_listed.iter().map(|p| p.books.len()).collect::<Vec<_>>());
    result.check().unwrap();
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
    assert!(page.last && !page.ended);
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

#[test]
fn a_book_of_unnamed_versions_cut_by_its_byte_share_still_finishes() {
    let server = PublicServer { keyless: true, fat: true, shares: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-fat", "Heavy book", PublicFolderKind::Contacts), picked("pf-small", "Small book", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let fat = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-fat")).expect("the heavy book is told");
    // (Its share of the run's byte room ends the first read in the middle of the book; what the
    // small pick leaves unused reaches it at the run's end, over every contact the first read
    // didn't bring — none of them twice (#1270 review).)
    assert_eq!(fat.contacts.len(), 200, "{}", fat.contacts.len());
    assert!(fat.complete, "a byte-cut book is read on, not left a stuck prefix");
    assert_eq!(fat.contacts.iter().map(|c| c.id.as_str()).collect::<std::collections::HashSet<_>>().len(), 200, "no contact twice");
    nothing_written(&server);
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
fn a_contact_the_second_listing_no_longer_names_is_asked_for_before_it_goes() {
    // (6000 own contacts and one empty picked book: the own book is finished in a continuation
    // over several pages, and after the public turn the server drops its last contact from the
    // listing. The continuation asks for the dropped one on its own; the server says it has none
    // of it, so the download may claim to be whole and the merge may remove the copy it holds —
    // and had the server still had it, it would have come back in the answer instead (#1270
    // review).)
    let server = PublicServer { shares: true, own_big: 6000, own_gone: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-m-0", "Empty pick", PublicFolderKind::Contacts)];
    let result = run(&server, &request);
    let own = result
        .contacts
        .iter()
        .find(|d| d.folder.as_ref().is_some_and(|f| f.owner == mailcraft_model::contact_sync::FolderOwner::Own))
        .expect("the own book is told");
    assert_eq!(own.contacts.len(), 5999, "{}", own.contacts.len());
    assert!(!own.contacts.iter().any(|c| c.id == "c-w-5999"), "the deleted contact is not in the download");
    assert!(own.complete, "the read on its own said the server has it no longer: {own:?}");
    assert!(
        server.asked().iter().any(|b| b.contains("<m:GetItem") && b.contains("Id=\"c-w-5999\"")),
        "the dropped contact was asked for by its id before it was taken for gone"
    );
    nothing_written(&server);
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

/// The run reads no more picked books than the mailbox can still store: the engine counts its
/// folders and kept mirrors and says how many places the picks may take. Reading past that
/// would have the mailbox refuse a book on the way in - whichever came last, the kept mirror
/// possibly - and leave it stale on every refresh; the pick stays saved and its wait is said
/// (#1270 review).
#[test]
fn only_as_many_picked_books_are_read_as_the_mailbox_can_store() {
    let server = PublicServer { shares: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-m-0", "Kept mirror", PublicFolderKind::Contacts), picked("pf-m-1", "New pick", PublicFolderKind::Contacts)];
    // (One place left: the engine's count of the mailbox - the first pick's mirror stands,
    // the second book has no room to be made in.)
    request.public_book_room = Some(1);
    let result = run(&server, &request);
    let books: Vec<&str> = result
        .contacts
        .iter()
        .filter_map(|d| d.folder.as_ref().filter(|f| f.owner == mailcraft_model::contact_sync::FolderOwner::Public))
        .map(|f| f.id.as_str())
        .collect();
    assert_eq!(books, ["pf-m-0"], "the place goes to the first pick - the engine sent the mirrors first; the rest wait");
    assert!(result.errors.iter().any(|e| e.contains("as many address books as it can")), "{:?}", result.errors);
    assert!(server.asked().iter().all(|b| !b.contains("Id=\"pf-m-1\"")), "the pick with no place left isn't asked for at all");
    nothing_written(&server);
}

#[test]
fn a_pick_that_cannot_be_mirrored_holds_nothing_back_from_the_own_books() {
    // (The engine says how many picked books may take a place in the result: when none of them
    // can be stored, the run reserves nothing for the picks and the account's own books take the
    // room — a reservation that can never be used would lock one of them out of every refresh
    // (#1270 review).)
    let server = PublicServer { shares: true, own_big: 6000, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-m-0", "Empty pick", PublicFolderKind::Contacts)];
    request.public_book_room = Some(0);
    let result = run(&server, &request);
    let own = result
        .contacts
        .iter()
        .find(|d| d.folder.as_ref().is_some_and(|f| f.owner == mailcraft_model::contact_sync::FolderOwner::Own))
        .expect("the own book is told");
    assert_eq!(own.contacts.len(), 6000, "{}", own.contacts.len());
    assert!(own.complete, "the own book took the run's room in its first pass: {own:?}");
    // (Nothing was held back, so there is nothing to come back for either: the book is walked
    // once and no continuation follows the public turn. The calendars' listings ask under the
    // folder id carrying 000100; these counts are the contacts book's.)
    let listed = server.asked().iter().filter(|b| b.contains("<m:FindItem") && !b.contains("Id=\"pf-") && !b.contains("000100")).count();
    assert_eq!(listed, 12, "the own book is listed in one pass: {listed} listings");
    nothing_written(&server);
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
    // (The search for two middle components whose marks share their first eight digits: every
    // candidate is two hundred thirty-two characters — a differing eight-character counter up
    // front, then the same fill. The capped label of a path keeps its end: the last 240
    // characters of "mid / Operations / Holidays" hold no counter, and the whole-path cap keeps
    // its first 120 (the ancestor) and last 119 (the shared tail) — so the pair shares both
    // cuts, and the difference stands inside the mark alone. By the birthday bound a shared
    // short mark falls out after a few tens of thousands of candidates; four million would
    // leave that bound far behind, and the search walks the same order every run.)
    let mut seen: std::collections::HashMap<String, String> = Default::default();
    let mut pair: Option<(String, String)> = None;
    let mut t = 0u32;
    while pair.is_none() && t < 4_000_000 {
        let mid = format!("{t:08x}{}{}", "z".repeat(129), "y".repeat(95));
        let short: String = path_mark(&whole_of(&mid)).chars().take(8).collect();
        if let Some(other) = seen.get(&short) {
            pair = Some((other.clone(), mid));
        } else {
            seen.insert(short, mid);
        }
        t = t.saturating_add(1);
    }
    let (mid_a, mid_b) = pair.expect("two paths whose short marks read alike turn up by the birthday bound");
    let cut = path_label(&under(&mid_a), "Holidays");
    assert_eq!(cut, path_label(&under(&mid_b), "Holidays"), "both paths carry the same short label");
    let fallback = whole_path_label(&under(&mid_a), "Holidays");
    assert_eq!(fallback, whole_path_label(&under(&mid_b), "Holidays"), "and the same capped one");
    let mark_a = path_mark(&whole_of(&mid_a));
    let mark_b = path_mark(&whole_of(&mid_b));
    assert_eq!(mark_a.get(..8), mark_b.get(..8), "the pair was found for its short mark");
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

/// A stopped retry stands on its own word: the first listing puts `c-f-1` last and the fetch
/// runs out of room before it — the first pass never asks about it — while `c-f-2` answers the
/// first pass with its own "not there". The retry lists everybody again, `c-f-1` first: its
/// one-at-a-time read confirms `c-f-1` gone, and the next batch refuses the sign-in. `c-f-1`
/// stands on the retry's own confirmation alone — no older word ever named it — and `c-f-2`'s
/// older word clears before the stop, against the retry's listing that carried it again
/// (#1270 review round 27; the removal is a retry-only one and the stale word travels its own
/// way per round 29).
#[test]
fn a_retry_stop_keeps_the_removal_the_retry_itself_confirmed() {
    struct ConfirmedThenStop {
        inner: PublicServer,
        /// pf-fat listings answered: 1 = the first pass, 2+ = a retry.
        listings: std::sync::atomic::AtomicUsize,
        /// A first-pass GetItem asked about c-f-1 — the flow must never reach that.
        first_pass_asked: std::sync::atomic::AtomicBool,
        /// The retry's one-at-a-time read of c-f-1 was answered "not there".
        confirmed: std::sync::atomic::AtomicBool,
        /// A retry GetItem was refused while the confirmation stood.
        stopped_after: std::sync::atomic::AtomicBool,
    }
    impl ConfirmedThenStop {
        fn listed(&self, n: usize) -> Vec<usize> {
            (0..200usize).filter(|i| *i != n).chain(std::iter::once(n)).collect()
        }
    }
    impl HttpExchange for ConfirmedThenStop {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") && body.contains("Id=\"pf-fat\"") {
                let n = self.listings.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                // (The first listing sends `c-f-1` last, where the room won't reach it; every
                // retry leads with it, so its read comes before any other batch's.)
                let order: Vec<usize> =
                    if n == 0 { self.listed(1) } else { std::iter::once(1usize).chain((0..200usize).filter(|i| *i != 1)).collect() };
                let many: String = order.iter().map(|i| format!("<t:Contact><t:ItemId Id=\"c-f-{i}\" ChangeKey=\"AQ==\"/></t:Contact>")).collect();
                return Ok(HttpResponse::new(200, items_raw(&many, order.len() as u32, true).into_bytes()));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"c-f-") {
                let ids: Vec<String> =
                    body.split("Id=\"c-f-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
                let first = self.listings.load(std::sync::atomic::Ordering::SeqCst) <= 1;
                if first {
                    if body.contains("Id=\"c-f-1\"") {
                        self.first_pass_asked.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    // (The first pass' rows: `c-f-2` says "not there" — in the batch and in the
                    // one-at-a-time re-read of it; every other contact stands.)
                    let notes = "x".repeat(100_000);
                    let rows: String = ids
                        .iter()
                        .filter(|n| n.as_str() != "2")
                        .map(|n| {
                            format!(
                                "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-f-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Heavy {n}</t:DisplayName><t:TextBody>{notes}</t:TextBody></t:Contact></m:Items></m:GetItemResponseMessage>"
                            )
                        })
                        .collect();
                    let errors: String = ids.iter().filter(|n| n.as_str() == "2").map(|_| error_message("GetItem", "ErrorItemNotFound")).collect();
                    return Ok(HttpResponse::new(200, response("GetItem", &(rows + &errors)).into_bytes()));
                }
                if !body.contains("Id=\"c-f-1\"") {
                    // (The batch behind the confirming one refuses the sign-in.)
                    if self.confirmed.load(std::sync::atomic::Ordering::SeqCst) {
                        self.stopped_after.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    return Ok(HttpResponse::new(401, vec![]));
                }
                // (The retry's rows: `c-f-1` says "not there" — the batch can't say whose row
                // it was, so the one-at-a-time re-read answers for it alone, and that is the
                // individual confirmation.)
                if ids.len() == 1 {
                    self.confirmed.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                let notes = "x".repeat(100_000);
                let rows: String = ids
                    .iter()
                    .filter(|n| n.as_str() != "1")
                    .map(|n| {
                        format!(
                            "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-f-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Heavy {n}</t:DisplayName><t:TextBody>{notes}</t:TextBody></t:Contact></m:Items></m:GetItemResponseMessage>"
                        )
                    })
                    .collect();
                let errors: String = ids.iter().filter(|n| n.as_str() == "1").map(|_| error_message("GetItem", "ErrorItemNotFound")).collect();
                return Ok(HttpResponse::new(200, response("GetItem", &(rows + &errors)).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = ConfirmedThenStop {
        inner: PublicServer { fat: true, shares: true, ..PublicServer::new() },
        listings: std::sync::atomic::AtomicUsize::new(0),
        first_pass_asked: std::sync::atomic::AtomicBool::new(false),
        confirmed: std::sync::atomic::AtomicBool::new(false),
        stopped_after: std::sync::atomic::AtomicBool::new(false),
    };
    let mut request = request();
    request.public = vec![picked("pf-fat", "Heavy book", PublicFolderKind::Contacts), picked("pf-small", "Small book", PublicFolderKind::Contacts)];
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.auth_refused, "the batch behind the confirming one refused the sign-in");
    let fat = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-fat")).expect("the heavy book is told");
    assert!(
        fat.gone.iter().any(|g| g == "c-f-1"),
        "the retry's own row said the server has c-f-1 no longer: no older word named it, and the stop that follows doesn't take the confirmation back: {:?}",
        fat.gone
    );
    assert!(
        !fat.gone.iter().any(|g| g == "c-f-2"),
        "the first pass' word about c-f-2 stands for nothing against the retry's listing that carried it again: {:?}",
        fat.gone
    );
    assert!(
        !server.first_pass_asked.load(std::sync::atomic::Ordering::SeqCst),
        "the first pass never asked about c-f-1: its removal is the retry's own word"
    );
    assert!(
        server.confirmed.load(std::sync::atomic::Ordering::SeqCst) && server.stopped_after.load(std::sync::atomic::Ordering::SeqCst),
        "the individual confirmation of c-f-1 was reached before the next batch refused the sign-in"
    );
    assert!(!fat.contacts.iter().any(|c| c.id.as_str() == "c-f-1"), "the contact isn't held");
    assert!(!fat.complete, "a fetch stopped mid-book leaves the book part-read");
    nothing_written(&server.inner);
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

/// The replica lookup goes out before the reads: a contacts pick the mailbox has no place for
/// anymore waits without its turn, and the lookup must skip it too — asking which mailbox holds
/// the items of a book this run will never read spends a request on nothing (#1270 review
/// round 28).
#[test]
fn a_pick_with_no_place_left_isnt_looked_up_for_a_replica() {
    let mut first = request();
    first.browse_public = true;
    first.public =
        vec![picked("pf-room-0", "First book", PublicFolderKind::Contacts), picked("pf-room-1", "Second book", PublicFolderKind::Contacts)];
    // (One place left: the engine's count of the mailbox — the first pick gets it, the second
    // waits.)
    first.public_book_room = Some(1);
    let server = PublicServer { routing: true, ..PublicServer::new() };
    run(&server, &first);
    let lookups: Vec<String> = server.asked().iter().filter(|b| b.contains("<m:GetFolder") && b.contains("0x6698")).cloned().collect();
    assert!(!lookups.is_empty(), "the pick with a place is still looked up");
    assert!(lookups.iter().all(|b| b.contains("Id=\"pf-room-0\"")), "the pick with a place travels in the lookup: {lookups:?}");
    assert!(lookups.iter().all(|b| !b.contains("Id=\"pf-room-1\"")), "the pick with no place left isn't asked about at all: {lookups:?}");
    // (Without a word from the engine the room is unbounded: both picks are looked up.)
    let mut second = request();
    second.browse_public = true;
    second.public =
        vec![picked("pf-room-0", "First book", PublicFolderKind::Contacts), picked("pf-room-1", "Second book", PublicFolderKind::Contacts)];
    let server = PublicServer { routing: true, ..PublicServer::new() };
    run(&server, &second);
    let lookups: Vec<String> = server.asked().iter().filter(|b| b.contains("<m:GetFolder") && b.contains("0x6698")).cloned().collect();
    assert!(
        lookups.iter().any(|b| b.contains("Id=\"pf-room-0\"") && b.contains("Id=\"pf-room-1\"")),
        "with room unbounded both picks travel: {lookups:?}"
    );
    nothing_written(&server);
}

/// The step back re-lists the row a page ended with — distribution lists included. A row back
/// again away from the seam says the listing moved while it was walked, even when the contact
/// rows alone never repeat: a list walked over such a shift says so instead of standing whole
/// (#1270 review round 28). The steady book stays whole neither: a public walk over two
/// requests vouches for its own pages only, and completeness and the listing credit are
/// withheld from every multi-page listing, steady or shifted (#1270 review round 39).
#[test]
fn a_distribution_list_relisted_away_from_the_seam_says_the_listing_moved() {
    struct ShiftedBooks {
        inner: PublicServer,
    }
    impl HttpExchange for ShiftedBooks {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let contact = |id: &str| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"AQ==\"/></t:Contact>");
            let list = |id: &str| format!("<t:DistributionList><t:ItemId Id=\"{id}\" ChangeKey=\"AQ==\"/></t:DistributionList>");
            if body.contains("<m:FindItem") && body.contains("Id=\"pf-x\"") {
                let first = body.contains("Offset=\"0\"");
                let rows =
                    if first { contact("c-x-1") + &list("g-x") + &contact("c-x-3") } else { contact("c-x-3") + &list("g-x") + &contact("c-x-5") };
                return Ok(HttpResponse::new(200, items_raw(&rows, 5, !first).into_bytes()));
            }
            if body.contains("<m:FindItem") && body.contains("Id=\"pf-y\"") {
                let first = body.contains("Offset=\"0\"");
                let rows = if first {
                    contact("c-y-1") + &list("g-y") + &contact("c-y-3")
                } else {
                    contact("c-y-3") + &contact("c-y-4") + &contact("c-y-5")
                };
                return Ok(HttpResponse::new(200, items_raw(&rows, 5, !first).into_bytes()));
            }
            if body.contains("<m:GetItem") && (body.contains("Id=\"c-x-") || body.contains("Id=\"c-y-")) {
                let ids: Vec<String> = body
                    .split("Id=\"c-")
                    .skip(1)
                    .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
                    .collect();
                let rows: String = ids
                    .iter()
                    .map(|n| {
                        format!(
                            "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"
                        )
                    })
                    .collect();
                return Ok(HttpResponse::new(200, response("GetItem", &rows).into_bytes()));
            }
            self.inner.exchange(request).await
        }
    }
    let server = ShiftedBooks { inner: PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-x", "Shifted book", PublicFolderKind::Contacts), picked("pf-y", "Steady book", PublicFolderKind::Contacts)];
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    let x = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-x")).expect("the shifted book is told");
    assert!(!x.complete, "the distribution list back on the second page away from the seam says somebody moved up: {x:?}");
    assert!(x.gone.is_empty(), "a listing that moved says nothing about deletions: {:?}", x.gone);
    let y = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-y")).expect("the steady book is told");
    assert!(!y.complete, "its pages overlap at the seam only — and two pages still vouch for themselves only: {y:?}");
    assert_eq!(y.contacts.len(), 4, "a distribution list stands in no contact list: {:?}", y.contacts);
    assert!(y.gone.is_empty(), "and a steady multi-page walk takes nothing for gone either: {:?}", y.gone);
    nothing_written(&server.inner);
}

/// A first-pass read that stops mid-book keeps the gone word it confirmed before the stop: the
/// batch settled nothing, one contact came back "not there", and the sign-in was refused at the
/// next — the book rides into the merge part-read with the server's word about the confirmed
/// one, instead of the stop taking that word along (#1270 review round 30).
#[test]
fn a_first_pass_stopped_mid_book_carries_the_gone_it_had_confirmed() {
    struct GoneThenRefused {
        inner: PublicServer,
    }
    impl HttpExchange for GoneThenRefused {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") && body.contains("Id=\"pf-s1\"") {
                let rows = "<t:Contact><t:ItemId Id=\"c-s1-1\" ChangeKey=\"AQ==\"/></t:Contact>";
                return Ok(HttpResponse::new(200, items_raw(rows, 1, true).into_bytes()));
            }
            if body.contains("<m:FindItem") && body.contains("Id=\"pf-s2\"") {
                let rows = "<t:Contact><t:ItemId Id=\"c-s2-1\" ChangeKey=\"AQ==\"/></t:Contact>\
                            <t:Contact><t:ItemId Id=\"c-s2-2\" ChangeKey=\"AQ==\"/></t:Contact>";
                return Ok(HttpResponse::new(200, items_raw(rows, 2, true).into_bytes()));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"c-s1-1\"") {
                let rows = "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id=\"c-s1-1\" ChangeKey=\"AQ==\"/><t:DisplayName>Standing</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>";
                return Ok(HttpResponse::new(200, response("GetItem", rows).into_bytes()));
            }
            if body.contains("<m:GetItem") && body.contains("Id=\"c-s2-") {
                if body.contains("Id=\"c-s2-1\"") && body.contains("Id=\"c-s2-2\"") {
                    // (A batch that settles nothing per row: each row's word needs its own ask.)
                    let rows = error_message("GetItem", "ErrorInternalServerError") + &error_message("GetItem", "ErrorInternalServerError");
                    return Ok(HttpResponse::new(200, response("GetItem", &rows).into_bytes()));
                }
                if body.contains("Id=\"c-s2-1\"") {
                    return Ok(HttpResponse::new(200, response("GetItem", &error_message("GetItem", "ErrorItemNotFound")).into_bytes()));
                }
                // (The sign-in is refused before the second contact's word comes.)
                return Ok(HttpResponse::new(401, vec![]));
            }
            self.inner.exchange(request).await
        }
    }
    let server = GoneThenRefused { inner: PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-s1", "Standing book", PublicFolderKind::Contacts), picked("pf-s2", "Stopped book", PublicFolderKind::Contacts)];
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = crate::standin::block_on(crate::sync_directory(&client, &server, &request, &cancel, &mut |_| true)).unwrap();
    assert!(result.auth_refused, "the confirmation met a refused sign-in");
    let stopped =
        result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-s2")).expect("the stopped book is told with its word");
    assert_eq!(stopped.gone, ["c-s2-1".to_owned()], "the gone the stop overtook rides the partial download: {:?}", stopped.gone);
    assert!(!stopped.complete, "a book stopped mid-read is part-read");
    nothing_written(&server.inner);
}

/// A picked book the rounds gave up on — its remaining contacts outgrew what the run could
/// hold, and the one listing pass a spent room triggers had already run — still answers for the
/// contacts the mailbox holds in it: the cached id no walk ever listed is asked by its own id
/// before the run reports, and the book stays not whole (#1270 review round 35).
#[test]
fn a_book_the_rounds_gave_up_on_still_answers_for_its_cached_contacts() {
    let server = PublicServer { tail_confirm: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-ta", "Book A", PublicFolderKind::Contacts), picked("pf-tb", "Book B", PublicFolderKind::Contacts)];
    request.contact_held =
        Some(vec![mailcraft_model::sync::BookHeld { book: "pf-ta".into(), ids: vec!["c-z-gone".to_owned()], public: true, cursor: 0 }]);
    let result = run(&server, &request);
    let book = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-ta")).expect("the first book is told");
    assert!(!book.complete, "the room ran out before either book was through");
    assert!(book.gone.iter().any(|g| g == "c-z-gone"), "the cached contact the walks left out was asked once the rounds were over: {:?}", book.gone);
}

/// The mailbox says it holds contacts in a book of this remote id — in an ordinary folder and in
/// the picked public one alike. The confirmation about the public pick asks the public book's
/// ids only: the ordinary folder's cached contacts answer to its own read, and a held lookup
/// that took the first book of the id would spend the pick's budget on the wrong book
/// (#1270 review round 35).
#[test]
fn an_own_book_of_the_same_remote_id_does_not_answer_for_the_public_pick() {
    struct TwinBook {
        asked: Mutex<Vec<String>>,
    }
    impl crate::http::HttpExchange for TwinBook {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            self.asked.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(body.clone());
            let mut rows = String::new();
            if body.contains(r#"Id="c-dup-pub""#) {
                rows.push_str(r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#);
            }
            if body.contains(r#"Id="c-dup-own""#) {
                rows.push_str(r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-dup-own" ChangeKey="k"/><t:DisplayName>Own twin</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#);
            }
            Ok(HttpResponse::new(200, response("GetItem", &rows).into_bytes()))
        }
    }
    let server = TwinBook { asked: Mutex::new(Vec::new()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let mut out = EwsDirectoryResult::default();
    out.contacts.push(ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        folder: Some(RemoteContactFolder {
            id: "pf-dup".into(),
            name: "Twin".into(),
            owner: FolderOwner::Public,
            writable: false,
            ..Default::default()
        }),
        ..Default::default()
    });
    // (The own book stands first in the list: an unqualified lookup takes it and asks the wrong
    // book's cached contacts for the public pick (#1270 review round 35).)
    let held = [
        mailcraft_model::sync::BookHeld { book: "pf-dup".into(), ids: vec!["c-dup-own".to_owned()], public: false, cursor: 0 },
        mailcraft_model::sync::BookHeld { book: "pf-dup".into(), ids: vec!["c-dup-pub".to_owned()], public: true, cursor: 0 },
    ];
    let mut room = crate::directory_run::ContactsRoom::sized(5, 60_000);
    crate::standin::block_on(run.confirm_left_out(&mut out, "pf-dup", &std::collections::HashSet::new(), &mut room, Some(&held)))
        .unwrap()
        .ok()
        .unwrap();
    let book = &out.contacts[0];
    assert!(book.gone.iter().any(|g| g == "c-dup-pub"), "the public book's cached contact was confirmed against the pick: {:?}", book.gone);
    let touched = server.asked.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter().filter(|b| b.contains("c-dup-own")).count();
    assert_eq!(touched, 0, "the ordinary folder's cached id is its own read's business, not this pick's");
}

/// More cached contacts face the bounded confirmation than one run asks about, and a thousand
/// of them stand in a row: a window that always starts at the head spends every refresh's
/// budget on the prefix while the deletion behind it waits unseen. The window's head stands
/// where this book's own confirmations stopped working, so the next refresh reaches behind this
/// window (#1270 review rounds 35 and 38).
#[test]
fn the_confirmation_window_rotates_with_the_run() {
    let server = PublicServer { huge_reconcile: true, rotate: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let ids: Vec<String> = (0..=1_000).map(|i| format!("c-h9-{i}")).collect();
    let held = [mailcraft_model::sync::BookHeld { book: "pf-h9".into(), ids, public: true, cursor: 0 }];
    let mut out = EwsDirectoryResult::default();
    out.contacts.push(ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        folder: Some(RemoteContactFolder {
            id: "pf-h9".into(),
            name: "Rotate".into(),
            owner: FolderOwner::Public,
            writable: false,
            ..Default::default()
        }),
        ..Default::default()
    });
    let book = &[picked("pf-h9", "Rotate", PublicFolderKind::Contacts)];
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    crate::standin::block_on(run.reconcile_books(1, &mut out, book, &mut room, Some(&held), &mut std::collections::HashMap::new()))
        .unwrap()
        .ok()
        .unwrap();
    assert!(out.contacts[0].gone.is_empty(), "a run at zero asks the first thousand and the deletion behind them waits: {:?}", out.contacts[0].gone);
    // (Every asked position whose answer came — batch rows, no lookup of its own spent —
    // rides on the book's record: the engine steps the cursor by these, and the next
    // window's head stands behind the prefix this one settled (#1270 review round 39).)
    assert_eq!(out.contacts[0].confirm_walked, 1_000, "a batch-settled window advances the head as far as its rows reached");
    // (The cursor as the engine steps it after this run: the head moves by the answered
    // prefix, whatever other runs ran between.)
    let held_next = [mailcraft_model::sync::BookHeld {
        book: "pf-h9".into(),
        ids: (0..=1_000).map(|i| format!("c-h9-{i}")).collect(),
        public: true,
        cursor: 1_000,
    }];
    // (The engine's step: the record rides onto the cursor and the next run starts with a
    // fresh download — the in-run count belongs to the run that answered, not to the
    // cursor's owner (#1270 review round 39).)
    out.contacts[0].confirm_walked = 0;
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    crate::standin::block_on(run.reconcile_books(1, &mut out, book, &mut room, Some(&held_next), &mut std::collections::HashMap::new()))
        .unwrap()
        .ok()
        .unwrap();
    assert!(
        out.contacts[0].gone.iter().any(|g| g == "c-h9-1000"),
        "the next run's window slides along the live prefix and reaches the deletion behind it: {:?}",
        out.contacts[0].gone
    );
    assert!(!out.contacts[0].complete, "a window that didn't ask about every candidate vouches for nothing else");
}

/// The by-id pass of a reconcile records every id it put to the server: the final confirmation
/// of the still-waiting books asks from this knowledge, so it doesn't spend a second window on
/// ids the pass just answered while the deletion behind them waits unasked (#1270 review
/// round 36).
#[test]
fn the_final_confirmation_does_not_re_ask_what_the_by_id_pass_asked() {
    let server = PublicServer { huge_reconcile: true, rotate: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let ids: Vec<String> = (0..=1_000).map(|i| format!("c-h9-{i}")).collect();
    let held = [mailcraft_model::sync::BookHeld { book: "pf-h9".into(), ids, public: true, cursor: 0 }];
    let mut out = EwsDirectoryResult::default();
    out.contacts.push(ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        folder: Some(RemoteContactFolder {
            id: "pf-h9".into(),
            name: "Rotate".into(),
            owner: FolderOwner::Public,
            writable: false,
            ..Default::default()
        }),
        ..Default::default()
    });
    let book = &[picked("pf-h9", "Rotate", PublicFolderKind::Contacts)];
    let mut last_seen = std::collections::HashMap::new();
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    crate::standin::block_on(run.reconcile_books(1, &mut out, book, &mut room, Some(&held), &mut last_seen)).unwrap().ok().unwrap();
    let seen = last_seen.get("pf-h9").expect("the pass writes down what it put to the server");
    assert!(seen.contains("c-h9-0") && seen.contains("c-h9-999"), "the asked window is known now: {} ids", seen.len());
    assert!(!seen.contains("c-h9-1000"), "what the pass never asked stays a candidate: {seen:?}");
    // (The final confirmation, as the still-waiting loop calls it, asks from this knowledge.)
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    crate::standin::block_on(run.confirm_left_out(&mut out, "pf-h9", seen, &mut room, Some(&held))).unwrap().ok().unwrap();
    assert!(
        out.contacts[0].gone.iter().any(|g| g == "c-h9-1000"),
        "the confirmation asks the id the pass left out, not the standing prefix again: {:?}",
        out.contacts[0].gone
    );
}

/// A batch that settles one asked id and leaves another an ambiguous negative has answered
/// only the first: when the allowance for lookups of their own is already spent, the second
/// is no settled thing — and recording it as known would let the final confirmation walk past
/// the cached deleted contact while its book still waits. Only what the answers settled joins
/// the run's knowledge; the rest stays a candidate for the final pass, which asks it alone —
/// where its "not found" needs no allowance (#1270 review round 37).
#[test]
fn the_final_confirmation_asks_what_the_by_id_pass_could_not_confirm() {
    let server = PublicServer { huge_reconcile: true, rotate: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    // (Earlier books spent the confirmation allowance: this book's ambiguous negative can't
    // get its lookup of its own here — a batch of several ids can't say whose row an error was.)
    run.confirm_at_a_time = 0;
    // (c-h9-1000 is the fixture's gone one, c-h9-1001 a standing one: one batch, one settled
    // answer and one ambiguous negative.)
    let held = [mailcraft_model::sync::BookHeld { book: "pf-h9".into(), ids: vec!["c-h9-1000".into(), "c-h9-1001".into()], public: true, cursor: 0 }];
    let mut out = EwsDirectoryResult::default();
    out.contacts.push(ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        folder: Some(RemoteContactFolder {
            id: "pf-h9".into(),
            name: "Unsettled".into(),
            owner: FolderOwner::Public,
            writable: false,
            ..Default::default()
        }),
        ..Default::default()
    });
    let book = &[picked("pf-h9", "Unsettled", PublicFolderKind::Contacts)];
    // (An earlier pass left the deleted id in the book's known set: that listing is not this
    // one, and nothing here answered for the id — the newest walk's word replaces the entry, or
    // the final confirmation would walk past the deletion the stale entry names (#1270 review
    // round 38).)
    let mut last_seen = std::collections::HashMap::new();
    last_seen.insert("pf-h9".to_owned(), std::collections::HashSet::from(["c-h9-1000".to_owned()]));
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    crate::standin::block_on(run.reconcile_books(1, &mut out, book, &mut room, Some(&held), &mut last_seen)).unwrap().ok().unwrap();
    let seen = last_seen.get("pf-h9").cloned().unwrap_or_default();
    assert!(!seen.contains("c-h9-1000"), "the entry an older listing left doesn't vouch over this one's silence: {seen:?}");
    assert!(seen.contains("c-h9-1001"), "the body the server answered with is settled: {seen:?}");
    assert!(!seen.contains("c-h9-1000"), "the ambiguous negative the spent allowance couldn't look up alone is no answer: {seen:?}");
    assert!(out.contacts[0].gone.is_empty(), "nothing is taken for gone on an answer that can't pair: {:?}", out.contacts[0].gone);
    // (The final confirmation, as the still-waiting loop calls it: the unsettled id is still
    // a candidate, and asked alone its "not found" is its own word — no allowance needed.)
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    crate::standin::block_on(run.confirm_left_out(&mut out, "pf-h9", &seen, &mut room, Some(&held))).unwrap().ok().unwrap();
    assert!(
        out.contacts[0].gone.iter().any(|g| g == "c-h9-1000"),
        "the final pass asks what stayed unsettled and settles it on its own: {:?}",
        out.contacts[0].gone
    );
    assert!(!out.contacts[0].gone.iter().any(|g| g == "c-h9-1001"), "the standing one stands: {:?}", out.contacts[0].gone);
}

/// The by-id confirmation says a contact is gone — yet the run had fetched a copy of it earlier
/// and the book still carries it. The engine lets no carried body answer for its own removal:
/// the confirmed gone leaves the download with its room, or the merge hears both words and
/// removes nothing after the server had said it (#1270 review round 35).
#[test]
fn a_left_out_confirmation_takes_the_fetched_copy_with_its_gone_word() {
    struct StaleGone;
    impl crate::http::HttpExchange for StaleGone {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            assert!(body.contains(r#"Id="c-lc-gone""#), "the confirmation asks the cached id: {body}");
            Ok(HttpResponse::new(200, refused("GetItem", "ErrorItemNotFound").into_bytes()))
        }
    }
    let server = StaleGone;
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let mut out = EwsDirectoryResult::default();
    out.contacts.push(ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        contacts: vec![mailcraft_model::remote::RemoteContact {
            id: "c-lc-gone".into(),
            change_key: "k".into(),
            display_name: "Stale".into(),
            ..Default::default()
        }],
        folder: Some(RemoteContactFolder {
            id: "pf-lc".into(),
            name: "Left out".into(),
            owner: FolderOwner::Public,
            writable: false,
            ..Default::default()
        }),
        ..Default::default()
    });
    let held = [mailcraft_model::sync::BookHeld { book: "pf-lc".into(), ids: vec!["c-lc-gone".to_owned()], public: true, cursor: 0 }];
    let mut room = crate::directory_run::ContactsRoom::sized(5, 60_000);
    crate::standin::block_on(run.confirm_left_out(&mut out, "pf-lc", &std::collections::HashSet::new(), &mut room, Some(&held)))
        .unwrap()
        .ok()
        .unwrap();
    let book = &out.contacts[0];
    assert!(book.gone.iter().any(|g| g == "c-lc-gone"), "the server's own row names the id gone: {:?}", book.gone);
    assert!(
        book.contacts.iter().all(|c| c.id != "c-lc-gone"),
        "the confirmed gone leaves the download: a carried copy would answer for its own removal: {:?}",
        book.contacts
    );
}

/// A public book's fetch had kept contacts when a request refused the sign-in: those fetches
/// move into the caller's buffer before the stop goes up — a first pass publishes them with the
/// book as the incomplete read it is, rather than losing everything the server had already
/// answered (#1270 review round 35).
#[test]
fn a_stopped_public_fetch_publishes_what_it_had_kept() {
    struct ThirtyThenRefused;
    impl crate::http::HttpExchange for ThirtyThenRefused {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") {
                let page: String = (0..30).map(|i| format!("<t:Contact><t:ItemId Id=\"c-f7-{i}\" ChangeKey=\"AQ==\"/></t:Contact>")).collect();
                return Ok(HttpResponse::new(200, items_raw(&page, 30, true).into_bytes()));
            }
            let ids: Vec<usize> = body
                .split("Id=\"c-f7-")
                .skip(1)
                .map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0))
                .collect();
            if ids.iter().any(|n| *n >= 25) {
                // (The sign-in is refused before the second batch's answers come.)
                return Ok(HttpResponse::new(401, vec![]));
            }
            let xml: Vec<String> = ids
                .iter()
                .map(|n| format!("<t:Contact><t:ItemId Id=\"c-f7-{n}\" ChangeKey=\"AQ==\"/><t:DisplayName>Person {n}</t:DisplayName></t:Contact>"))
                .collect();
            Ok(HttpResponse::new(200, contacts_whole(&xml).into_bytes()))
        }
    }
    let server = ThirtyThenRefused;
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let folder = crate::folder::FolderInfo {
        id: crate::folder::FolderId::new("pf-f7").unwrap(),
        change_key: None,
        display_name: "Stopped book".into(),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: "IPF.Contact".into(),
        rights: mailcraft_model::Rights::Read,
    };
    let mut room = crate::directory_run::ContactsRoom::sized(1_000, 8_000_000);
    let mut observed = std::collections::HashSet::new();
    let mut said_gone = Vec::new();
    let mut stop_contacts = Vec::new();
    let stopped = crate::standin::block_on(run.read_public_contacts(
        &folder,
        &mut room,
        1,
        &std::collections::HashMap::new(),
        false,
        &mut observed,
        &mut said_gone,
        &mut stop_contacts,
    ));
    assert!(matches!(stopped, Some(Err(crate::run::Asked::Stop(crate::run::Stop::Auth)))), "the refusal stops the fetch");
    assert_eq!(stop_contacts.len(), 25, "the first batch's fetches ride the stop into the caller's buffer: {}", stop_contacts.len());
    assert!(stop_contacts.iter().all(|c| c.id.starts_with("c-f7-")), "and they are this book's contacts");
}

/// A book whose cached contacts mostly answer every row with an error a batch can't attribute
/// spends its whole one-at-a-time allowance on that prefix while a deletion behind it waits
/// unseen. A cursor that stepped a fixed distance per read moved the window's head past answers
/// the read never reached — or past lookups it never made. The head now stands where this book's
/// confirmations stopped working: the cursor steps by the lookups the book's own read actually
/// put to the server, so its reads — however far apart in time — walk the head along the
/// candidates by exactly that distance until the deletion stands at it (#1270 review rounds
/// 36–38).
#[test]
fn consecutive_runs_reach_behind_a_full_window_of_live_contacts() {
    struct DeadPrefix {
        singles: std::sync::Mutex<Vec<String>>,
    }
    impl crate::http::HttpExchange for DeadPrefix {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let ids: Vec<String> =
                body.split("Id=\"c-st-").skip(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).collect();
            if ids.len() == 1 {
                self.singles.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).extend(ids.iter().cloned());
            }
            let mut rows = String::new();
            for n in &ids {
                if n == "250" {
                    // (The deleted one: a batch row says only "not found" — whose row it was is
                    // the single lookup's word.)
                    rows.push_str(r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#);
                } else {
                    // (The standing ones refuse in a way no batch row can settle: every one of
                    // them spends a lookup of its own and answers nothing.)
                    rows.push_str(r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorMailboxStoreUnavailable</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#);
                }
            }
            Ok(HttpResponse::new(200, response("GetItem", &rows).into_bytes()))
        }
    }
    let server = DeadPrefix { singles: std::sync::Mutex::new(Vec::new()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    // (One run's allowance, and the book's cached contacts behind the head: the deleted one
    // stands at 250, past what two runs' lookups can reach from the head.)
    let budget: u32 = 100;
    let ids: Vec<String> = (0..300).map(|i| format!("c-st-{i}")).collect();
    let walked = std::collections::HashSet::new();
    let mut cursor = 0u64;
    let mut reached = false;
    for round in 0..5 {
        // (Each round is a run of its own: a fresh run, a fresh download, the book's cursor as
        // the engine last left it. The days on screen and the other accounts' runs in between
        // move nothing — only this book's reads carry its cursor on.)
        let mut run = public_run(&client, &server);
        run.confirm_at_a_time = budget;
        let held = [mailcraft_model::sync::BookHeld { book: "pf-st".into(), ids: ids.clone(), public: true, cursor }];
        let mut out = EwsDirectoryResult::default();
        out.contacts.push(ContactsDownload {
            account: 1,
            email: "ada@example.org".into(),
            folder: Some(RemoteContactFolder {
                id: "pf-st".into(),
                name: "Slid past".into(),
                owner: FolderOwner::Public,
                writable: false,
                ..Default::default()
            }),
            ..Default::default()
        });
        crate::standin::block_on(run.confirm_left_out(
            &mut out,
            "pf-st",
            &walked,
            &mut crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default())),
            Some(&held),
        ))
        .unwrap()
        .ok()
        .unwrap();
        // (The book's read spent its whole allowance on the dead prefix — and that, not a
        // standing contact's count, is how far its head moves for the next run.)
        assert_eq!(out.contacts[0].confirm_walked, budget, "the cursor steps by the lookups this book's read actually asked");
        cursor = cursor.saturating_add(u64::from(out.contacts[0].confirm_walked));
        let singles = server.singles.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        if round < 2 {
            assert!(
                out.contacts[0].gone.is_empty(),
                "the deletion behind the asked lookups waits while the head walks the dead prefix: {:?}",
                out.contacts[0].gone
            );
            assert!(!singles.iter().any(|n| n == "250"), "the head reaches no further than this book's lookups stopped working: {singles:?}");
        }
        if out.contacts[0].gone.iter().any(|g| g == "c-st-250") {
            assert!(singles.iter().any(|n| n == "250"), "the deletion settles on its own lookup");
            assert_eq!(round, 2, "two hundred lookups walk the head to the deletion, no further and no slower");
            reached = true;
            break;
        }
    }
    assert!(
        reached,
        "the book's own reads walk the head by the distance they actually worked until the deletion behind the dead prefix stands at it"
    );
}

/// Two books wait for the run's bounded one-at-a-time confirmations at once. The first holds a
/// prefix whose rows no batch answer can settle, so every row spends a lookup of its own: when
/// one book's confirmations could spend the run's whole allowance before the second ever asked,
/// the second book's deletion waited behind a budget it never got to touch. Each book now gets
/// its share of the allowance — and spends only that, even where its server answers nothing at
/// all — so the second book's deletion settles in the same run (#1270 review round 38).
#[test]
fn one_books_dead_prefix_spends_no_more_than_its_share_of_the_lookups() {
    struct TwoBooksOneBudget;
    impl crate::http::HttpExchange for TwoBooksOneBudget {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("<m:FindItem") {
                // (One page, never the last: the walk ends at its page budget without a listing
                // to vouch for, and the held ids come to the by-id confirmation.)
                return Ok(HttpResponse::new(200, items_raw("", 999, false).into_bytes()));
            }
            let mut rows = String::new();
            for part in body.split("Id=\"c-f").skip(1) {
                let n: String = part.chars().take_while(|c| *c == '1' || *c == '2' || c.is_ascii_digit()).collect();
                let code = if n.starts_with('1') {
                    // (Book one refuses in a way no batch row can settle: every row of its
                    // window spends a lookup of its own.)
                    "ErrorMailboxStoreUnavailable"
                } else {
                    // (Book two's rows say "not found" — inside a batch that settles nothing,
                    // but a lookup of its own makes it the deletion's word.)
                    "ErrorItemNotFound"
                };
                rows.push_str(&format!(
                    r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>{code}</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#
                ));
            }
            Ok(HttpResponse::new(200, response("GetItem", &rows).into_bytes()))
        }
    }
    let server = TwoBooksOneBudget;
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    // (The run's whole allowance: enough for one book's dead prefix alone, not for two.)
    run.confirm_at_a_time = 60;
    let held = [
        mailcraft_model::sync::BookHeld { book: "pf-f1".into(), ids: (0..100).map(|i| format!("c-f1-{i}")).collect(), public: true, cursor: 0 },
        mailcraft_model::sync::BookHeld { book: "pf-f2".into(), ids: (0..100).map(|i| format!("c-f2-{i}")).collect(), public: true, cursor: 0 },
    ];
    let mut out = EwsDirectoryResult::default();
    for (id, name) in [("pf-f1", "First"), ("pf-f2", "Second")] {
        out.contacts.push(ContactsDownload {
            account: 1,
            email: "ada@example.org".into(),
            folder: Some(RemoteContactFolder { id: id.into(), name: name.into(), owner: FolderOwner::Public, writable: false, ..Default::default() }),
            ..Default::default()
        });
    }
    let book = &[picked("pf-f1", "First", PublicFolderKind::Contacts), picked("pf-f2", "Second", PublicFolderKind::Contacts)];
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    crate::standin::block_on(run.reconcile_books(1, &mut out, book, &mut room, Some(&held), &mut std::collections::HashMap::new()))
        .unwrap()
        .ok()
        .unwrap();
    // (The first book spent its share — the run's allowance halved — and no more: what its
    // server refused, it refused for its share's lookups.)
    assert_eq!(out.contacts[0].confirm_walked, 30, "the first book spends its share of the run's allowance, not all of it");
    assert!(out.contacts[0].gone.is_empty(), "book one's refusals settle nothing: {:?}", out.contacts[0].gone);
    // (The second book got its share too: its cached contact's "not found" answered on its own
    // lookup, in this same run.)
    assert_eq!(out.contacts[1].confirm_walked, 30, "the second book keeps the allowance's other half");
    assert!(
        out.contacts[1].gone.iter().any(|g| g == "c-f2-0"),
        "the second book's deletion settles in the run the first book's dead prefix walks through: {:?}",
        out.contacts[1].gone
    );
}

/// The confirmations left out at a round's end run book by book, and the last read's route was
/// left standing behind: the second book's by-id lookup went over the first book's mailbox,
/// which answered "no such item" for contacts that stand on the second book's mailbox — a live
/// cached contact would have been marked gone. Every confirmation asks over its own book's
/// route (#1270 review round 36).
#[test]
fn a_left_out_confirmation_asks_over_its_own_books_route() {
    struct ByAnchor {
        sent: std::sync::Mutex<Vec<String>>,
    }
    impl crate::http::HttpExchange for ByAnchor {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let anchor = request.field("X-AnchorMailbox").unwrap_or_default().to_owned();
            self.sent.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(anchor.clone());
            if anchor == "replica-b@example.org" {
                return Ok(HttpResponse::new(
                    200,
                    response(
                        "GetItem",
                        r#"<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="c-rb-live" ChangeKey="AQ=="/><t:DisplayName>Stands</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"#,
                    )
                    .into_bytes(),
                ));
            }
            Ok(HttpResponse::new(
                200,
                response(
                    "GetItem",
                    r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#,
                )
                .into_bytes(),
            ))
        }
    }
    let server = ByAnchor { sent: std::sync::Mutex::new(Vec::new()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    // (Two shown books on two replica mailboxes, and a route left standing from book a's last
    // read — what the round's last read leaves behind.)
    run.routes.insert("pf-ra".into(), crate::routing::Route::for_test("replica-a@example.org", "replica-a@example.org"));
    run.routes.insert("pf-rb".into(), crate::routing::Route::for_test("replica-b@example.org", "replica-b@example.org"));
    run.route = Some(crate::routing::Route::for_test("replica-a@example.org", "replica-a@example.org"));
    let mut out = EwsDirectoryResult::default();
    out.contacts.push(ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        folder: Some(RemoteContactFolder {
            id: "pf-rb".into(),
            name: "Book b".into(),
            owner: FolderOwner::Public,
            writable: false,
            ..Default::default()
        }),
        ..Default::default()
    });
    let held = [mailcraft_model::sync::BookHeld { book: "pf-rb".into(), ids: vec!["c-rb-live".to_owned()], public: true, cursor: 0 }];
    let mut room = crate::directory_run::ContactsRoom::sized(5, 60_000);
    crate::standin::block_on(run.confirm_left_out(&mut out, "pf-rb", &std::collections::HashSet::new(), &mut room, Some(&held)))
        .unwrap()
        .ok()
        .unwrap();
    let book = &out.contacts[0];
    assert!(book.gone.is_empty(), "a live contact of book b answers over book b's mailbox: {:?}", book.gone);
    let sent = server.sent.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_eq!(sent.as_slice(), ["replica-b@example.org"], "the confirmation is asked over the confirmed book's own route");
}

/// The book before a confirmation was routed: the route it left standing must not ride along
/// to a book the routing never said anything about. A confirmation of an unrouted book carries
/// neither routing header — the server picks the mailbox itself, as it does for the book's
/// listing (#1270 review round 37 follow-up).
#[test]
fn a_confirmation_of_an_unrouted_book_after_a_routed_one_carries_no_routing_headers() {
    struct Headers {
        sent: std::sync::Mutex<Vec<(Option<String>, Option<String>)>>,
    }
    impl crate::http::HttpExchange for Headers {
        async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let anchor = request.field("X-AnchorMailbox").map(str::to_owned);
            let folder = request.field("X-PublicFolderMailbox").map(str::to_owned);
            self.sent.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push((anchor, folder));
            Ok(HttpResponse::new(
                200,
                response(
                    "GetItem",
                    r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage>"#,
                )
                .into_bytes(),
            ))
        }
    }
    let server = Headers { sent: std::sync::Mutex::new(Vec::new()) };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    // (One book with a routing word said for it, one without: book a's confirmation runs first
    // and leaves its route standing — book c's must not wear it.)
    run.routes.insert("pf-ra".into(), crate::routing::Route::for_test("replica-a@example.org", "replica-a@example.org"));
    let book_download = |id: &str, name: &str| ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        folder: Some(RemoteContactFolder { id: id.into(), name: name.into(), owner: FolderOwner::Public, writable: false, ..Default::default() }),
        ..Default::default()
    };
    let mut out = EwsDirectoryResult::default();
    out.contacts.push(book_download("pf-ra", "Book a"));
    out.contacts.push(book_download("pf-rc", "Book c"));
    let mut room = crate::directory_run::ContactsRoom::sized(5, 60_000);
    let held_a = [mailcraft_model::sync::BookHeld { book: "pf-ra".into(), ids: vec!["c-ra-gone".to_owned()], public: true, cursor: 0 }];
    crate::standin::block_on(run.confirm_left_out(&mut out, "pf-ra", &std::collections::HashSet::new(), &mut room, Some(&held_a)))
        .unwrap()
        .ok()
        .unwrap();
    let mut room = crate::directory_run::ContactsRoom::sized(5, 60_000);
    let held_c = [mailcraft_model::sync::BookHeld { book: "pf-rc".into(), ids: vec!["c-rc-gone".to_owned()], public: true, cursor: 0 }];
    crate::standin::block_on(run.confirm_left_out(&mut out, "pf-rc", &std::collections::HashSet::new(), &mut room, Some(&held_c)))
        .unwrap()
        .ok()
        .unwrap();
    assert!(
        out.contacts[0].gone.iter().any(|g| g == "c-ra-gone") && out.contacts[1].gone.iter().any(|g| g == "c-rc-gone"),
        "both confirmations answered"
    );
    let sent = server.sent.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let last = sent.last().expect("the unrouted book's confirmation was asked");
    assert_eq!(last.0.as_deref(), None, "an unrouted book's confirmation carries no anchor: {sent:?}");
    assert_eq!(last.1.as_deref(), None, "nor a public folder mailbox: {sent:?}");
    let first = &sent[0];
    assert_eq!(first.0.as_deref(), Some("replica-a@example.org"), "the routed book's own confirmation still wears its route");
    assert_eq!(first.1.as_deref(), Some("replica-a@example.org"), "on both headers");
}

/// The engine only steps the persisted cursor between runs; within one run the by-id pass
/// already answered a thousand window positions before the final confirmation of the same book
/// is asked. It starts behind the positions this run answered — the `seen` set aside — or it
/// would spend its window on ids the pass had just settled while the deletion behind them
/// waited unasked (#1270 review round 39; the between-runs step is
/// `the_final_confirmation_does_not_re_ask_what_the_by_id_pass_asked`).
#[test]
fn a_second_confirmation_in_the_same_run_asks_behind_the_window_it_answered() {
    let server = PublicServer { huge_reconcile: true, rotate: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let ids: Vec<String> = (0..=1_000).map(|i| format!("c-h9-{i}")).collect();
    let held = [mailcraft_model::sync::BookHeld { book: "pf-h9".into(), ids, public: true, cursor: 0 }];
    let mut out = EwsDirectoryResult::default();
    out.contacts.push(ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        folder: Some(RemoteContactFolder {
            id: "pf-h9".into(),
            name: "Twice".into(),
            owner: FolderOwner::Public,
            writable: false,
            ..Default::default()
        }),
        ..Default::default()
    });
    let book = &[picked("pf-h9", "Twice", PublicFolderKind::Contacts)];
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    crate::standin::block_on(run.reconcile_books(1, &mut out, book, &mut room, Some(&held), &mut std::collections::HashMap::new()))
        .unwrap()
        .ok()
        .unwrap();
    assert_eq!(out.contacts[0].confirm_walked, 1_000, "the pass settled its whole window in one run");
    // (The final confirmation with no knowledge of the pass's questions: only the run's own
    // answered window can keep it from asking the standing prefix a second time.)
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    crate::standin::block_on(run.confirm_left_out(&mut out, "pf-h9", &std::collections::HashSet::new(), &mut room, Some(&held)))
        .unwrap()
        .ok()
        .unwrap();
    assert!(
        out.contacts[0].gone.iter().any(|g| g == "c-h9-1000"),
        "the confirmation asks from behind the window this run answered: {:?}",
        out.contacts[0].gone
    );
    assert_eq!(
        out.contacts[0].confirm_walked, 2_000,
        "the confirmation's own answered positions ride onto the record beside the pass's thousand: {}",
        out.contacts[0].confirm_walked
    );
}

/// The rounds can reconcile one book more than once within a single run, and the engine steps
/// the persisted cursor only between runs: the second reconciliation starts its by-id window
/// behind the positions the first one answered in this run — the book's own record carries them
/// — or it spends a second window on the standing prefix while the deletion behind it waits
/// unasked (#1270 review round 39; the between-runs step is
/// `the_confirmation_window_rotates_with_the_run`).
#[test]
fn a_second_reconcile_in_the_same_run_asks_behind_the_answered_window() {
    let server = PublicServer { huge_reconcile: true, rotate: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    let ids: Vec<String> = (0..=1_000).map(|i| format!("c-h9-{i}")).collect();
    let held = [mailcraft_model::sync::BookHeld { book: "pf-h9".into(), ids, public: true, cursor: 0 }];
    let mut out = EwsDirectoryResult::default();
    out.contacts.push(ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        folder: Some(RemoteContactFolder {
            id: "pf-h9".into(),
            name: "Twice".into(),
            owner: FolderOwner::Public,
            writable: false,
            ..Default::default()
        }),
        ..Default::default()
    });
    let book = &[picked("pf-h9", "Twice", PublicFolderKind::Contacts)];
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    crate::standin::block_on(run.reconcile_books(1, &mut out, book, &mut room, Some(&held), &mut std::collections::HashMap::new()))
        .unwrap()
        .ok()
        .unwrap();
    assert!(out.contacts[0].gone.is_empty(), "the first reconciliation stops short of the deletion");
    // (The same run reconciling the same book again: no cursor step, no fresh download — only
    // this run's own record can keep the window from sliding back.)
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    crate::standin::block_on(run.reconcile_books(1, &mut out, book, &mut room, Some(&held), &mut std::collections::HashMap::new()))
        .unwrap()
        .ok()
        .unwrap();
    assert!(
        out.contacts[0].gone.iter().any(|g| g == "c-h9-1000"),
        "the second reconciliation starts behind the window the first one answered in this same run: {:?}",
        out.contacts[0].gone
    );
}

/// The by-id confirmation gets nothing but refusals here: a batch is refused, and every lookup
/// of its own the fallback asks too. The walk still marks every position whose lookup reached
/// the server — an unanswered lookup is an answered position, and the window's head must stand
/// behind all of them: a refresh that re-asked the prefix would never reach behind it, and an
/// allowance spent on refusals is spent, not saved (#1270 review round 39).
#[test]
fn a_book_of_refused_lookups_advances_its_window_by_the_lookups_it_asked() {
    let server = PublicServer { huge_reconcile: true, refuse_held: true, ..PublicServer::new() };
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &server);
    run.confirm_at_a_time = 60;
    let ids: Vec<String> = (0..100).map(|i| format!("c-h9-{i}")).collect();
    let held = [mailcraft_model::sync::BookHeld { book: "pf-h9".into(), ids, public: true, cursor: 0 }];
    let mut out = EwsDirectoryResult::default();
    out.contacts.push(ContactsDownload {
        account: 1,
        email: "ada@example.org".into(),
        folder: Some(RemoteContactFolder {
            id: "pf-h9".into(),
            name: "Refused".into(),
            owner: FolderOwner::Public,
            writable: false,
            ..Default::default()
        }),
        ..Default::default()
    });
    let book = &[picked("pf-h9", "Refused", PublicFolderKind::Contacts)];
    let mut room = crate::directory_run::ContactsRoom::sized(1, crate::directory_run::kept_bytes(&mailcraft_model::remote::RemoteContact::default()));
    crate::standin::block_on(run.reconcile_books(1, &mut out, book, &mut room, Some(&held), &mut std::collections::HashMap::new()))
        .unwrap()
        .ok()
        .unwrap();
    assert_eq!(
        out.contacts[0].confirm_walked, 25,
        "one batch's refused lookups stand before the spent allowance stops the rest: {}",
        out.contacts[0].confirm_walked
    );
    let asked = server.asked.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let singles = asked.iter().filter(|b| b.contains("<m:GetItem") && b.matches("Id=\"c-h9-").count() == 1).count();
    assert_eq!(singles, 25, "the fallback asked one lookup per row of the first batch and no more: {singles}");
    assert!(out.contacts[0].gone.is_empty(), "a refusal says nothing about any one contact: {:?}", out.contacts[0].gone);
    assert!(!out.contacts[0].complete, "and the book vouches for nothing");
}

/// Two picks the first pass couldn't take whole ask about their cached contacts one after the
/// other. The first book's by-id lookups spend its share of the run's allowance — never the
/// later book's: the second book's cached contact still gets its lookup of its own, and what
/// the first read didn't spend rides back to the run (#1270 review round 39).
#[test]
fn the_first_pass_confirmation_spends_its_share_and_returns_the_rest() {
    let server = PublicServer { split_two: true, ..PublicServer::new() };
    let mut request = request();
    request.public = vec![picked("pf-s1", "One", PublicFolderKind::Contacts), picked("pf-s2", "Two", PublicFolderKind::Contacts)];
    let ids: Vec<String> = (0..1_001).map(|i| format!("c-a1-{i}")).collect();
    request.contact_held = Some(vec![
        mailcraft_model::sync::BookHeld { book: "pf-s1".into(), ids, public: true, cursor: 0 },
        mailcraft_model::sync::BookHeld { book: "pf-s2".into(), ids: vec!["c-a2-gone".into()], public: true, cursor: 0 },
    ]);
    let result = run(&server, &request);
    let b1 = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-s1")).expect("the first pick is told");
    let b2 = result.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == "pf-s2")).expect("the second pick is told");
    assert_eq!(b1.confirm_walked, 100, "the first book spends its half of the run's confirmation allowance, not all of it: {}", b1.confirm_walked);
    assert!(b2.gone.iter().any(|g| g == "c-a2-gone"), "the second book's cached contact is still asked: {:?}", b2.gone);
    assert_eq!(b2.confirm_walked, 1, "and its own answered position rides on its record");
    nothing_written(&server);
}

/// The pages hand over a matching seam and their count reaches the book's total — and the
/// server still listed past a contact between the two requests: the id the caller holds stands
/// in no page, unseen, with nothing at the seam or in the count to show it. A walk over more
/// than one page trusts neither its seam nor its count for the whole book: no completeness and
/// no inventory — what leaves a multi-page listing waits for an answer about its own id, where
/// each answer is that id's word (#1270 review round 39).
#[test]
fn a_two_page_shift_hidden_behind_a_matching_seam_and_total_withholds_the_inventory() {
    struct ShiftedTotal;
    impl HttpExchange for ShiftedTotal {
        fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            let answer = if body.contains("<m:FindItem") {
                let off: usize = body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next().and_then(|n| n.parse().ok())).unwrap_or(0);
                let contact = |id: &str| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"K1\"/></t:Contact>");
                if off == 0 {
                    items_raw_text(&(contact("c-ss-a") + &contact("c-ss-b") + &contact("c-ss-d")), "7", false)
                } else {
                    items_raw_text(
                        &(contact("c-ss-d") + &contact("c-ss-e") + &contact("c-ss-f") + &contact("c-ss-h") + &contact("c-ss-k")),
                        "7",
                        true,
                    )
                }
            } else if body.contains("<m:GetItem") {
                let xml: Vec<String> = ["c-ss-a", "c-ss-b", "c-ss-d", "c-ss-e", "c-ss-f", "c-ss-h", "c-ss-k"]
                    .iter()
                    .filter(|id| body.contains(&format!("Id=\"{id}\"")))
                    .map(|id| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"K1\"/><t:DisplayName>P {id}</t:DisplayName></t:Contact>"))
                    .collect();
                contacts_whole(&xml)
            } else {
                panic!("only a folder listing or an item read is asked for here")
            };
            std::future::ready(Ok(HttpResponse::new(200, answer.into_bytes())))
        }
    }
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, &ShiftedTotal);
    let mut room = crate::directory_run::ContactsRoom::sized(8, 1_000_000);
    let seen = std::collections::HashMap::from([("c-ss-l".to_owned(), "K1".to_owned())]);
    let Some(Ok((_contacts, complete, _retry, listing, _seen, _changed, _gone))) = crate::standin::block_on(run.read_public_contacts(
        &short_total_folder("pf-ss"),
        &mut room,
        1,
        &seen,
        false,
        &mut std::collections::HashSet::new(),
        &mut Vec::new(),
        &mut Vec::new(),
    )) else {
        panic!("the book wasn't read");
    };
    assert!(!complete, "the walk reached its count and still missed a contact between its pages: completeness {complete}");
    assert!(listing.is_none(), "and a two-page walk gives no inventory a deletion could ride on: {listing:?}");
}
