// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The public folders' listing in a directory run (#1263): what is listed, that nothing of them
//! is asked for unless the owner asked for the list, and that nothing is written.

use std::future::{Future, ready};
use std::sync::Mutex;

use mailcraft_model::sync::{EwsDirectoryRequest, EwsDirectoryResult};
use mailcraft_model::{PublicFolder, PublicFolderKind};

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
    /// Answer the public folders with one chain of folders down to the last level, where the
    /// folder is a leaf calendar.
    deep_whole: bool,
    /// Answer the public folders' root with 301 calendar folders over two pages.
    cap_full: bool,
    /// Answer the public folders' root with a page that lists nothing and reports no end.
    empty_page: bool,
    /// Answer the root listing as a view of nine that ends at once and brings no folder at all.
    empty_promises_more: bool,
    /// Say it is busy to every other listing of the public folders, so that the
    /// last request the cap allows finds a busy server.
    busy: bool,
    /// Answer the 200th listing of the public folders as a version the server doesn't know.
    old_at_cap: bool,
    /// Say it is busy to the 197th to 200th listing of the public folders.
    busy_at_cap: bool,
    /// Answer the second page of the branch `pf-team` as denied, after the first one answered.
    denied_child_page: bool,
    /// Say where public folder requests go: the hierarchy through Autodiscover's settings.
    routing: bool,
    /// Every request's address, body and `X-AnchorMailbox` and `X-PublicFolderMailbox`.
    sent: Mutex<Vec<(String, String, String, String)>>,
    /// Whether each request sent was one the run treats as optional, in the order of `sent`.
    optional: Mutex<Vec<bool>>,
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
            deep_whole: false,
            cap_full: false,
            empty_page: false,
            empty_promises_more: false,
            busy: false,
            old_at_cap: false,
            busy_at_cap: false,
            denied_child_page: false,
            routing: false,
            sent: Mutex::new(Vec::new()),
            optional: Mutex::new(Vec::new()),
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

fn refused(operation: &str, code: &str) -> String {
    response(operation, &error_message(operation, code))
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
        if self.routing
            && let Some(answer) = routing_answer(&body)
        {
            return std::future::ready(Ok(HttpResponse::new(200, answer.into_bytes())));
        }
        let find_folder = body.contains("<m:FindFolder");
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
        } else if find_folder && self.empty_promises_more && body.contains("publicfoldersroot") {
            // (A view of nine, ended at once, empty: the folders it counts stand behind a page
            // that brought nothing.)
            Some(folders_raw("", 9, true))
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
        } else {
            None
        };
        let answered = match answer {
            Some(body) => Ok(HttpResponse::new(200, body.into_bytes())),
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
        answered: false,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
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

/// What a server that routes public folder requests says of where the hierarchy goes.
fn routing_answer(body: &str) -> Option<String> {
    let setting = |name: &str, value: &str| format!("<UserSetting><Name>{name}</Name><Value>{value}</Value></UserSetting>");
    if body.contains("GetUserSettingsRequestMessage") {
        return Some(format!(
            "<a><UserSettings>{}{}</UserSettings></a>",
            setting("PublicFolderInformation", "tree@example.org"),
            setting("InternalRpcClientServer", "hierarchy@example.org")
        ));
    }
    None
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
fn nothing_of_the_public_folders_is_asked_for_unless_the_owner_asked_for_the_list() {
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
    assert_eq!(pages, ["0", "199"], "one page at the seam, from the last folder of the first: {pages:?}");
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

/// A folder already read is deleted and another made between two pages: the count stands and no id
/// repeats, but the one at the seam moved up and was stepped over. The next page doesn't lead with
/// the entry it was asked from, which says so (#3287 review).
#[test]
fn a_listing_that_shifts_between_two_pages_is_partial() {
    let pages = &[(0, &["pf-a", "pf-b"] as &[_], "3", false), (1, &["pf-c", "pf-d"], "3", true), (2, &["pf-d"], "3", true)];
    let (found, cut) = walk_folders(&FolderPager { pages });
    assert!(cut, "the page after didn't lead with pf-b: {found:?}");
    assert_eq!(found, ["pf-a", "pf-b", "pf-c", "pf-d"], "and what moved up is asked for");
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

/// The public folder hierarchy travels with the routing fields the server named: every request
/// of the walk carries them — the level below the root included — while the account's own
/// requests carry none, and the Autodiscover lookup goes to the account's own server only
/// (#1365 review).
#[test]
fn public_folder_requests_carry_the_fields_that_route_them_and_others_do_not() {
    let server = PublicServer { routing: true, ..PublicServer::new() };
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    assert!(result.public_listing.is_some(), "{:?}", result.errors);
    let sent = server.sent.lock().unwrap().clone();
    let with = |pick: &dyn Fn(&str) -> bool| {
        let found: Vec<(String, String)> = sent.iter().filter(|(_, body, ..)| pick(body)).map(|(_, _, a, m)| (a.clone(), m.clone())).collect();
        assert!(!found.is_empty());
        found
    };
    let tree = ("tree@example.org".to_owned(), "hierarchy@example.org".to_owned());
    assert!(with(&|b| b.contains("<m:FindFolder") && b.contains("publicfoldersroot")).iter().all(|f| *f == tree));
    // (The level below the root is asked for too, and carries the same headers: a route that
    // reached only the first request would drop the walk into un routed requests (#1365
    // review).)
    assert!(with(&|b| b.contains("<m:FindFolder") && b.contains("Id=\"pf-team\"")).iter().all(|f| *f == tree), "the nested level is routed too");
    let none = (String::new(), String::new());
    assert!(with(&|b| b.contains("msgfolderroot")).iter().all(|f| *f == none), "the account's own requests");
    // Autodiscover is asked at the account's own server and nowhere else: the request is named
    // by body, so one sent to another URL — and answered there by the fixture's body-first
    // routing — cannot slip past this check (#1365 review).
    let settings: Vec<&String> = sent.iter().filter(|(_, body, ..)| body.contains("GetUserSettingsRequestMessage")).map(|(url, ..)| url).collect();
    assert!(!settings.is_empty(), "the settings lookup was asked: {:?}", sent.iter().map(|(u, ..)| u).collect::<Vec<_>>());
    assert!(settings.iter().all(|url| url.as_str() == "http://127.0.0.1/autodiscover/autodiscover.svc"), "{settings:?}");
    nothing_written(&server);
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

#[test]
fn a_server_that_says_nothing_of_routing_is_asked_without_the_fields() {
    let server = PublicServer::new();
    let result = run(&server, &EwsDirectoryRequest { browse_public: true, ..request() });
    assert!(result.public_listing.is_some());
    assert!(server.sent.lock().unwrap().iter().all(|(_, _, anchor, mailbox)| anchor.is_empty() && mailbox.is_empty()));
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
