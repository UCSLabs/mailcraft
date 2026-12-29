// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The public folders' address books in a directory run (#1263): their share of what a run holds,
//! the confirmations of what their listings leave out, and where their requests go.

use std::collections::HashSet;
use std::sync::Mutex;

use mailcraft_model::contact_sync::FolderOwner;
use mailcraft_model::remote::ContactsDownload;
use mailcraft_model::sync::{BookHeld, EwsDirectoryRequest, EwsDirectoryResult};
use mailcraft_model::{PublicFolder, PublicFolderKind};

use super::{error_message, items_raw, picked, public_run, request, response};
use crate::directory_run::ContactsRoom;
use crate::http::{HttpExchange, HttpRequest, HttpResponse, TransportError};
use crate::routing::Route;

/// A server of address books: what each lists, `page` contacts at a time, and what becomes of a
/// contact asked for. One of `gone` isn't there any more; any other is as it is listed.
struct Books {
    books: Vec<(&'static str, Vec<String>)>,
    gone: HashSet<String>,
    page: usize,
    /// The sign-in is turned down for the request that names this alone.
    stops: Option<&'static str>,
    /// The server has it and won't give it.
    refuses: &'static [&'static str],
    /// An answer about this one and others has a contact nobody asked for too.
    stranger: Option<&'static str>,
    /// The sign-in is turned down for a book's list from this far on.
    stops_list: Option<usize>,
    /// The list grows by one with each contact it goes on.
    grows: bool,
    /// A book's list is given once: asked for again, it is turned down.
    lists_once: bool,
    /// Once this book's list was asked for again, the sign-in is turned down for its contacts.
    stops_again: Option<&'static str>,
    /// One of `gone` that is there after all once this book's list was asked for again.
    comes_back: Option<(&'static str, String)>,
    /// Each request's body, with the mailbox its routing fields name.
    asked: Mutex<Vec<(Option<String>, String)>>,
}

impl Books {
    fn new(books: Vec<(&'static str, Vec<String>)>, gone: &[&str], page: usize) -> Books {
        let gone = gone.iter().map(|id| (*id).to_owned()).collect();
        Books {
            books,
            gone,
            page,
            stops: None,
            refuses: &[],
            stranger: None,
            stops_list: None,
            grows: false,
            lists_once: false,
            stops_again: None,
            comes_back: None,
            asked: Mutex::default(),
        }
    }

    fn asked(&self) -> Vec<(Option<String>, String)> {
        self.asked.lock().unwrap().clone()
    }

    fn listed_twice(&self, book: &str) -> bool {
        let list = |asked: &str| asked.contains("<m:FindItem") && asked.contains(&format!("Id=\"{book}\""));
        self.asked().iter().filter(|(_, asked)| list(asked)).count() > 1
    }

    fn answer(&self, body: &str) -> String {
        let named: Vec<&str> = body.split("Id=\"").skip(1).filter_map(|rest| rest.split('"').next()).collect();
        if body.contains("<m:FindItem") {
            let Some((_, ids)) = self.books.iter().find(|(book, _)| named.contains(book)) else { return items_raw("", 0, true) };
            let offset = listed_from(body);
            let listed = |asked: &str| asked.contains("<m:FindItem") && named.iter().any(|book| asked.contains(&format!("Id=\"{book}\"")));
            if self.lists_once && offset == 0 && self.asked().iter().any(|(_, asked)| listed(asked)) {
                return response("FindItem", &error_message("FindItem", "ErrorAccessDenied"));
            }
            let page = &ids[offset.min(ids.len())..(offset + self.page).min(ids.len())];
            let rows: String = page.iter().map(|id| format!("<t:Contact><t:ItemId Id=\"{id}\" ChangeKey=\"AQ==\"/></t:Contact>")).collect();
            return items_raw(&rows, u32::try_from(ids.len() + if self.grows { offset } else { 0 }).unwrap(), offset + self.page >= ids.len());
        }
        let stranger = (named.len() > 1 && self.stranger.is_some_and(|with| named.contains(&with))).then_some("a-stranger");
        let rows: String = named
            .iter()
            .chain(&stranger)
            .map(|id| {
                let back = self.comes_back.as_ref().is_some_and(|(book, back)| back == id && self.listed_twice(book));
                if self.gone.contains(*id) && !back {
                    return error_message("GetItem", "ErrorItemNotFound");
                }
                if self.refuses.contains(id) {
                    return error_message("GetItem", "ErrorAccessDenied");
                }
                format!(
                    "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact>\
                     <t:ItemId Id=\"{id}\" ChangeKey=\"AQ==\"/><t:DisplayName>{id}</t:DisplayName></t:Contact></m:Items></m:GetItemResponseMessage>"
                )
            })
            .collect();
        response("GetItem", &rows)
    }
}

/// How far on a book's list is asked for.
fn listed_from(body: &str) -> usize {
    body.split("Offset=\"").nth(1).and_then(|rest| rest.split('"').next()).unwrap().parse().unwrap()
}

impl HttpExchange for Books {
    async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        let answer = self.answer(&body);
        let named: Vec<&str> = body.split("Id=\"").skip(1).filter_map(|rest| rest.split('"').next()).collect();
        let stops_list = self.stops_list.is_some_and(|from| body.contains("<m:FindItem") && listed_from(&body) >= from);
        let stops_again = body.contains("<m:GetItem") && self.stops_again.is_some_and(|book| self.listed_twice(book));
        let stops = stops_list || stops_again || self.stops.is_some_and(|stops| named == [stops]);
        self.asked.lock().unwrap().push((request.field("X-PublicFolderMailbox").map(str::to_owned), body));
        Ok(HttpResponse::new(if stops { 401 } else { 200 }, answer.into_bytes()))
    }
}

fn ids(book: &str, count: usize) -> Vec<String> {
    (0..count).map(|n| format!("{book}-{n}")).collect()
}

fn book(id: &str) -> PublicFolder {
    picked(id, id, PublicFolderKind::Contacts)
}

fn held(book: &str, public: bool, ids: &[&str]) -> BookHeld {
    BookHeld { book: book.into(), public, ids: ids.iter().map(|id| (*id).to_owned()).collect(), cursor: 0 }
}

/// Read the picked books of `request` with `room`, their requests going where `routes` says.
fn read(server: &Books, request: &EwsDirectoryRequest, room: &mut ContactsRoom, routes: &[(&str, &str)], confirms: u32) -> EwsDirectoryResult {
    let (out, through) = read_until(server, request, room, routes, confirms);
    assert!(through, "nothing stopped it");
    out
}

/// The same, with whether it went through to its end.
fn read_until(
    server: &Books,
    request: &EwsDirectoryRequest,
    room: &mut ContactsRoom,
    routes: &[(&str, &str)],
    confirms: u32,
) -> (EwsDirectoryResult, bool) {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let mut run = public_run(&client, server);
    run.confirm_at_a_time = confirms;
    run.routes = routes.iter().map(|(book, mailbox)| ((*book).to_owned(), Route::for_test(mailbox))).collect();
    let mut out = EwsDirectoryResult::default();
    let through = crate::standin::block_on(run.read_public_books(request, &mut out, room)).unwrap().is_ok();
    assert!(run.route.is_none(), "no book's route is left standing");
    (out, through)
}

fn of<'a>(out: &'a EwsDirectoryResult, book: &str) -> &'a ContactsDownload {
    out.contacts.iter().find(|d| d.folder.as_ref().is_some_and(|f| f.id == book && f.owner == FolderOwner::Public)).expect("the book is told")
}

/// Each picked book has a share of the room, and the ones that hold least here go first: what a
/// small one leaves goes to the big one, whichever was picked first, and the big one is said to be
/// cut and takes nothing for gone.
#[test]
fn what_a_small_book_leaves_of_its_share_goes_to_a_bigger_one() {
    let server = Books::new(vec![("pf-big", ids("big", 30)), ("pf-small", ids("small", 2))], &[], 512);
    let request = EwsDirectoryRequest {
        public: vec![book("pf-big"), book("pf-small")],
        contact_held: Some(vec![held("pf-big", true, &["big-0", "big-1", "big-2"]), held("pf-small", true, &["small-0", "small-1"])]),
        ..request()
    };
    let out = read(&server, &request, &mut ContactsRoom::sized(20, 1 << 20), &[], 0);
    let (big, small) = (of(&out, "pf-big"), of(&out, "pf-small"));
    assert_eq!((small.contacts.len(), small.complete), (2, true));
    assert_eq!((big.contacts.len(), big.complete), (18, false), "all the small one left, and no more than the run holds");
    assert_eq!(out.errors.len(), 1, "{:?}", out.errors);
    assert!(out.errors[0].contains("1 address book(s)"), "{:?}", out.errors);
}

/// A contact bigger than its book's share: the book is read again with what the others left, so it
/// doesn't stand empty for good, at this run or the next (CodeRabbit on #3243).
#[test]
fn a_contact_bigger_than_its_share_comes_in_with_what_the_others_left() {
    let big = "b".repeat(600);
    let server = Books::new(vec![("pf-big", vec![big.clone()]), ("pf-a", Vec::new()), ("pf-b", Vec::new()), ("pf-c", Vec::new())], &[], 512);
    let public = vec![book("pf-big"), book("pf-a"), book("pf-b"), book("pf-c")];
    // (By the next run it holds the contact and the others nothing; or they hold more than it does,
    // and it is read first again.)
    let others = |ids: &[&str]| ["pf-a", "pf-b", "pf-c"].map(|id| held(id, true, ids));
    let first_again: Vec<BookHeld> = [held("pf-big", true, &[&big])].into_iter().chain(others(&["x", "y"])).collect();
    for held_before in [None, Some(vec![held("pf-big", true, &[&big])]), Some(first_again)] {
        let request = EwsDirectoryRequest { public: public.clone(), contact_held: held_before, ..request() };
        let out = read(&server, &request, &mut ContactsRoom::sized(100, 4_000), &[], 0);
        let read_book = of(&out, "pf-big");
        assert_eq!((read_book.contacts.len(), read_book.complete), (1, true), "{:?}", out.errors);
        assert_eq!(out.contacts.len(), 4, "each book is told once");
        assert!(out.errors.is_empty(), "{:?}", out.errors);
    }
}

/// The book read again still has its confirmation to come, and that is asked once: a contact held
/// here that neither read's listing names goes (CodeRabbit on #3243).
#[test]
fn a_book_read_again_is_confirmed_once() {
    let listed = vec!["b".repeat(600), "c".repeat(600), "d".repeat(600)];
    let server = Books::new(vec![("pf-big", listed), ("pf-a", Vec::new()), ("pf-b", Vec::new()), ("pf-c", Vec::new())], &["gone-id"], 2);
    let others = ["pf-a", "pf-b", "pf-c"].map(|id| held(id, true, &["x", "y"]));
    let request = EwsDirectoryRequest {
        public: vec![book("pf-big"), book("pf-a"), book("pf-b"), book("pf-c")],
        contact_held: Some([held("pf-big", true, &["gone-id"])].into_iter().chain(others).collect()),
        ..request()
    };
    let out = read(&server, &request, &mut ContactsRoom::sized(100, 5_000), &[], 8);
    let big = of(&out, "pf-big");
    assert_eq!((big.contacts.len(), big.complete), (3, true), "{:?}", out.errors);
    assert_eq!(big.gone, ["gone-id"]);
    assert_eq!(server.asked().iter().filter(|(_, body)| body.contains("Id=\"gone-id\"")).count(), 1);
    assert_eq!(out.contacts.len(), 4, "each book is told once");
}

/// A book that can't be read the second time is said to be that, not too big for the run as well.
#[test]
fn a_book_that_cannot_be_read_again_is_told_of_once() {
    let big = "b".repeat(600);
    let mut server = Books::new(vec![("pf-big", vec![big]), ("pf-a", Vec::new())], &[], 512);
    server.lists_once = true;
    let request = EwsDirectoryRequest { public: vec![book("pf-big"), book("pf-a")], ..request() };
    let out = read(&server, &request, &mut ContactsRoom::sized(100, 2_000), &[], 0);
    assert!(!of(&out, "pf-big").complete);
    assert_eq!(out.errors.len(), 1, "{:?}", out.errors);
    assert!(out.errors[0].contains("may be gone"), "{:?}", out.errors);
}

/// A second read stopped before it got to the contacts: what the first was told is gone still is
/// (CodeRabbit on #3243).
#[test]
fn a_second_read_that_is_stopped_keeps_what_the_first_was_told_is_gone() {
    // (A whole batch of ones that are gone, asked one by one, and then the one that doesn't fit.)
    let mut gone = ids("gone", crate::directory::GET_BATCH);
    let listed: Vec<String> = gone.iter().cloned().chain(["b".repeat(600)]).collect();
    let named: Vec<&str> = gone.iter().map(String::as_str).collect();
    let mut server = Books::new(vec![("pf-big", listed), ("pf-a", Vec::new())], &named, 512);
    server.stops_again = Some("pf-big");
    let request = EwsDirectoryRequest { public: vec![book("pf-big"), book("pf-a")], ..request() };
    let (out, through) = read_until(&server, &request, &mut ContactsRoom::sized(100, 2_000), &[], 0);
    assert!(!through, "the sign-in was turned down");
    let big = of(&out, "pf-big");
    gone.sort();
    assert_eq!((big.complete, &big.gone), (false, &gone));
    assert_eq!(out.contacts.len(), 2, "each book is told once");
}

/// One the first read was told is gone and the second is answered with is there, also where there
/// is no room for its copy (CodeRabbit on #3243).
#[test]
fn a_contact_the_second_read_is_answered_with_is_not_gone() {
    // (It is bigger than all the room; the others of its batch stay gone.)
    let back = "z".repeat(1_000);
    let mut gone = ids("gone", crate::directory::GET_BATCH - 1);
    let listed: Vec<String> = [back.clone()].into_iter().chain(gone.iter().cloned()).chain(["b".repeat(600)]).collect();
    let named: Vec<&str> = gone.iter().map(String::as_str).chain([back.as_str()]).collect();
    let mut server = Books::new(vec![("pf-big", listed), ("pf-a", Vec::new())], &named, 512);
    server.comes_back = Some(("pf-big", back.clone()));
    let request = EwsDirectoryRequest { public: vec![book("pf-big"), book("pf-a")], ..request() };
    let out = read(&server, &request, &mut ContactsRoom::sized(100, 2_000), &[], 0);
    let big = of(&out, "pf-big");
    gone.sort();
    assert_eq!((big.complete, &big.gone), (false, &gone), "{:?}", out.errors);
    // (Asked for by the first read, in its batch and by itself, and by the second again.)
    assert!(server.asked().iter().filter(|(_, body)| body.contains("<m:GetItem") && body.contains(&back)).count() > 2);
}

/// A run that holds all it may asks nothing more of the server: each book is told as unread, and
/// that is said once.
#[test]
fn a_spent_room_leaves_the_books_unread_and_says_so() {
    let server = Books::new(vec![("pf-a", ids("a", 3)), ("pf-b", ids("b", 3))], &[], 512);
    let request = EwsDirectoryRequest { public: vec![book("pf-a"), book("pf-b")], ..request() };
    let out = read(&server, &request, &mut ContactsRoom::sized(0, 0), &[], 0);
    assert!(server.asked().is_empty(), "{:?}", server.asked());
    assert!([of(&out, "pf-a"), of(&out, "pf-b")].iter().all(|d| !d.complete && d.contacts.is_empty() && d.gone.is_empty()));
    assert_eq!(out.errors.len(), 1, "{:?}", out.errors);
    assert!(out.errors[0].contains("2 address book(s)"), "{:?}", out.errors);
}

/// A listing of several pages leaves out a contact held here: it is asked for by its own id before
/// it goes, though the account's own books spent the confirmations of the run. An own book known by
/// the same id answers for its own contacts, not for these.
#[test]
fn a_contact_a_public_books_listing_leaves_out_is_confirmed_gone_whatever_the_own_books_spent() {
    let server = Books::new(vec![("pf-a", ids("a", 5))], &["a-gone", "own-gone"], 3);
    let request = EwsDirectoryRequest {
        public: vec![book("pf-a")],
        contact_held: Some(vec![held("pf-a", false, &["own-gone"]), held("pf-a", true, &["a-0", "a-gone", "a-moved"])]),
        ..request()
    };
    let out = read(&server, &request, &mut ContactsRoom::of_public(), &[], 0);
    let a = of(&out, "pf-a");
    assert_eq!(a.gone, ["a-gone"], "the one the server doesn't have, and none of the own book's");
    assert_eq!(a.contacts.len(), 6, "the listed ones and the one the listing stepped over");
    assert!(a.complete, "every one left out was answered: {a:?}");
    assert!(server.asked().iter().all(|(_, body)| !body.contains("own-gone")), "the own book's contact is its own read's to ask about");
}

/// What a caller doesn't say it holds can't be asked about: a listing of several pages then says
/// nothing about what is gone.
#[test]
fn a_public_books_listing_of_several_pages_takes_nothing_for_gone_when_nothing_says_what_is_held() {
    let server = Books::new(vec![("pf-a", ids("a", 5))], &[], 3);
    let request = EwsDirectoryRequest { public: vec![book("pf-a")], contact_held: None, ..request() };
    let out = read(&server, &request, &mut ContactsRoom::of_public(), &[], 0);
    assert_eq!((of(&out, "pf-a").contacts.len(), of(&out, "pf-a").complete), (5, false));
}

/// A book's listing, its contacts and its confirmation all go to the mailbox that has the book; one
/// the server gave no mailbox for goes without, whatever was read before it.
#[test]
fn every_request_about_a_book_goes_to_the_mailbox_that_has_it() {
    let books = vec![("pf-a", ids("a", 5)), ("pf-b", ids("b", 5)), ("pf-c", ids("c", 5))];
    let server = Books::new(books, &["a-gone", "b-gone", "c-gone"], 3);
    let request = EwsDirectoryRequest {
        public: vec![book("pf-a"), book("pf-b"), book("pf-c")],
        contact_held: Some(vec![held("pf-a", true, &["a-gone"]), held("pf-b", true, &["b-gone"]), held("pf-c", true, &["c-gone"])]),
        ..request()
    };
    let routes = [("pf-a", "box-a@example.org"), ("pf-c", "box-c@example.org")];
    let out = read(&server, &request, &mut ContactsRoom::of_public(), &routes, 0);
    for (name, mailbox) in [("a", Some("box-a@example.org")), ("b", None), ("c", Some("box-c@example.org"))] {
        assert_eq!(of(&out, &format!("pf-{name}")).gone, [format!("{name}-gone")]);
        let about = |body: &str| body.contains(&format!("\"pf-{name}\"")) || body.contains(&format!("\"{name}-"));
        let asked: Vec<Option<String>> = server.asked().into_iter().filter(|(_, body)| about(body)).map(|(to, _)| to).collect();
        assert!(asked.len() >= 4, "two pages, the contacts and the one left out: {asked:?}");
        assert!(asked.iter().all(|to| to.as_deref() == mailbox), "{name}: {asked:?}");
    }
}

/// A book whose listed contacts just fill the room is cut too when the confirmation of one the
/// listing left out brings it back: that is said, once (CodeRabbit on #3243).
#[test]
fn a_confirmed_contact_there_is_no_room_for_is_said() {
    for (room, said) in [(4, 1), (5, 0)] {
        let server = Books::new(vec![("pf-a", ids("a", 4))], &[], 2);
        let request =
            EwsDirectoryRequest { public: vec![book("pf-a")], contact_held: Some(vec![held("pf-a", true, &["a-0", "a-left-out"])]), ..request() };
        let out = read(&server, &request, &mut ContactsRoom::sized(room, 1 << 20), &[], 4);
        let a = of(&out, "pf-a");
        assert_eq!((a.contacts.len(), a.complete), (room, said == 0), "room for {room}");
        assert!(a.gone.is_empty(), "{:?}", a.gone);
        assert_eq!(out.errors.iter().filter(|e| e.contains("1 address book(s)")).count(), said, "room for {room}: {:?}", out.errors);
    }
}

/// The same when the server stops the run at the confirmation's next request: the contact there was
/// no room for is said all the same, and one there was room for is none (CodeRabbit on #3243).
#[test]
fn a_confirmed_contact_there_is_no_room_for_is_said_when_the_run_stops_after_it() {
    for (room, said) in [(4, 1), (5, 0)] {
        // (Of the two asked for at once one comes back; the other is asked for again by itself.)
        let server = Books { stops: Some("a-gone"), ..Books::new(vec![("pf-a", ids("a", 4))], &["a-gone"], 2) };
        let known = held("pf-a", true, &["a-left-out", "a-gone"]);
        let request = EwsDirectoryRequest { public: vec![book("pf-a")], contact_held: Some(vec![known]), ..request() };
        let (out, through) = read_until(&server, &request, &mut ContactsRoom::sized(room, 1 << 20), &[], 4);
        assert!(!through, "stopped");
        let a = of(&out, "pf-a");
        assert_eq!((a.contacts.len(), a.complete), (room, false), "room for {room}");
        assert_eq!(out.errors.iter().filter(|e| e.contains("1 address book(s)")).count(), said, "room for {room}: {:?}", out.errors);
    }
}

/// A contact the listing left out, which the server won't give when it is asked for by its own id:
/// the book isn't whole, and that is said, once. One only put off to a later run, for want of
/// lookups, is no failure and isn't said (CodeRabbit on #3243).
#[test]
fn a_confirmation_the_server_refuses_is_said_and_one_put_off_is_not() {
    let left_out = ids("left", 3 * crate::run::CONFIRM_PUBLIC as usize);
    let many: Vec<&str> = left_out.iter().map(String::as_str).collect();
    // (53 lookups are 27 contacts asked for, 25 and 2 at a time, and all but the last of them asked
    // for again by itself.)
    let cases: [(&str, &[&str], &[&str], &'static [&'static str], u32, usize, usize); 4] = [
        ("refused beside one that is gone", &["a-gone", "a-kept"], &["a-gone"], &["a-kept"], 0, 1, 1),
        ("refused alone", &["a-kept"], &[], &["a-kept"], 0, 0, 1),
        ("more than a run asks for", &many, &[], &[], 0, 0, 0),
        ("more gone than a run confirms", &many, &many, &[], 3, 26, 0),
    ];
    for (what, known, gone, refuses, confirms, confirmed, said) in cases {
        let server = Books { refuses, ..Books::new(vec![("pf-a", ids("a", 4))], gone, 2) };
        let request = EwsDirectoryRequest { public: vec![book("pf-a")], contact_held: Some(vec![held("pf-a", true, known)]), ..request() };
        let out = read(&server, &request, &mut ContactsRoom::of_public(), &[], confirms);
        let a = of(&out, "pf-a");
        assert_eq!((a.gone.len(), a.complete), (confirmed, false), "{what}");
        assert_eq!(out.errors.iter().filter(|e| e.contains("all the way")).count(), said, "{what}: {:?}", out.errors);
        assert_eq!(out.errors.len(), said, "{what}: {:?}", out.errors);
    }
}

/// A contact that couldn't be read is said also when the server stops the run at one after it, in a
/// book's read as in its confirmations, and so is a listing that wasn't whole. The stop alone leaves
/// nothing to say of the book (CodeRabbit on #3243).
#[test]
fn a_contact_the_server_refuses_is_said_when_the_run_stops_after_it() {
    let (both, one): (&[&str], &[&str]) = (&["a-1", "a-2"], &["a-2"]);
    // (Several pages, which leave out both; one that lists both; one with a contact nobody can name.)
    let (left_out, listed, nameless): (&[&str], &[&str], &[&str]) = (&["a-0", "a-3", "a-4"], &["a-1", "a-2"], &["", "a-1", "a-2"]);
    for (lists, refuses, said) in [(left_out, both, 1), (left_out, one, 0), (listed, both, 1), (listed, one, 0), (nameless, one, 1)] {
        // (Asked for with the other one, "a-2" is refused; by itself, it is where the server stops.)
        let books = vec![("pf-a", lists.iter().map(|id| (*id).to_owned()).collect())];
        let server = Books { refuses, stops: Some("a-2"), ..Books::new(books, &[], if lists == left_out { 2 } else { 512 }) };
        let known = vec![held("pf-a", true, &["a-1", "a-2"])];
        let request = EwsDirectoryRequest { public: vec![book("pf-a")], contact_held: Some(known), ..request() };
        let (out, through) = read_until(&server, &request, &mut ContactsRoom::of_public(), &[], 4);
        assert!(!through, "stopped");
        assert!(server.asked().last().is_some_and(|(_, body)| body.contains("Id=\"a-2\"") && !body.contains("Id=\"a-1\"")));
        let short = out.errors.iter().filter(|e| e.contains("all the way")).count();
        assert_eq!(short, said, "lists {lists:?}, refuses {refuses:?}: {:?}", out.errors);
    }
}

/// An answer that has a contact nobody asked for may be about one the listing left out: the book isn't
/// read all the way, though each contact is then given by itself, and that is said. So it is when the
/// server stops the run at one of those (CodeRabbit on #3243).
#[test]
fn an_answer_with_a_contact_nobody_asked_for_is_said() {
    let (left_out, listed): (&[&str], &[&str]) = (&["a-0", "a-3", "a-4"], &["a-1", "a-2"]);
    for (lists, stops) in [(left_out, None), (left_out, Some("a-2")), (listed, None), (listed, Some("a-2"))] {
        for stranger in [None, Some("a-1")] {
            let books = vec![("pf-a", lists.iter().map(|id| (*id).to_owned()).collect())];
            let server = Books { stranger, stops, ..Books::new(books, &[], if lists == left_out { 2 } else { 512 }) };
            let known_here = &["a-1", "a-2"];
            let known = vec![held("pf-a", true, known_here)];
            let request = EwsDirectoryRequest { public: vec![book("pf-a")], contact_held: Some(known), ..request() };
            let (out, through) = read_until(&server, &request, &mut ContactsRoom::of_public(), &[], 4);
            assert_eq!(through, stranger.is_none() || stops.is_none(), "each is asked for by itself after a stranger only");
            let a = of(&out, "pf-a");
            assert_eq!(a.complete, stranger.is_none());
            // (Every contact given is kept, the one before the stop too, and none is taken for gone.)
            let mut given: Vec<&str> = lists.iter().chain(known_here).copied().filter(|id| through || *id != "a-2").collect();
            given.sort_unstable();
            given.dedup();
            let mut kept: Vec<&str> = a.contacts.iter().map(|c| c.id.as_str()).collect();
            kept.sort_unstable();
            assert_eq!((kept, a.gone.len()), (given, 0), "lists {lists:?}, stops {stops:?}");
            let short = out.errors.iter().filter(|e| e.contains("all the way")).count();
            assert_eq!(short, usize::from(stranger.is_some()), "lists {lists:?}, stops {stops:?}: {:?}", out.errors);
        }
    }
}

/// A listing whose pages had shown that it isn't whole, or that nothing can show it is, is said also
/// when the server stops the run at a page after them. A steady one leaves nothing to say of the book
/// (CodeRabbit on #3243).
#[test]
fn a_listing_that_was_not_whole_is_said_when_the_run_stops_at_its_next_page() {
    let (steady, nameless): (&[&str], &[&str]) = (&["a-0", "a-1", "a-2", "a-3", "a-4"], &["a-0", "", "a-2", "a-3", "a-4"]);
    let moved: &[&str] = &["a-0", "a-1", "a-2", "a-1", "a-3", "a-4", "a-5"];
    // (Its pages of three, and two of two; one with a contact nobody can name; one contact a page; its
    // count changes; its second page names one of the first again. "From" is the place a page starts at.)
    let cases = [
        (steady, 3, false, 1, 0),
        (steady, 2, false, 2, 0),
        (nameless, 3, false, 1, 1),
        (steady, 1, false, 1, 1),
        (steady, 2, true, 2, 1),
        (moved, 3, false, 3, 1),
    ];
    for (lists, page, grows, from, said) in cases {
        let books = vec![("pf-a", lists.iter().map(|id| (*id).to_owned()).collect())];
        let server = Books { stops_list: Some(from), grows, ..Books::new(books, &[], page) };
        let request = EwsDirectoryRequest { public: vec![book("pf-a")], contact_held: Some(vec![held("pf-a", true, &["a-0"])]), ..request() };
        let (out, through) = read_until(&server, &request, &mut ContactsRoom::of_public(), &[], 4);
        let short = out.errors.iter().filter(|e| e.contains("all the way")).count();
        assert_eq!((through, short), (false, said), "{page} a page from {from}, lists {lists:?}: {:?}", out.errors);
        // (No contact was asked for yet: the book stays here as it was, and none is taken for gone.)
        assert!(out.contacts.is_empty(), "{page} a page from {from}: {:?}", out.contacts);
    }
}

/// A book cut short is said also when the server stops the run at a book after it, and nothing more
/// is asked then, not even what the first book's listing left out.
#[test]
fn a_book_cut_short_is_said_when_the_run_stops_at_a_later_one() {
    let server = Books { stops: Some("pf-b"), ..Books::new(vec![("pf-a", ids("a", 4)), ("pf-b", ids("b", 1))], &[], 2) };
    let known = vec![held("pf-a", true, &["a-left-out"]), held("pf-b", true, &["b-0", "b-1"])];
    let request = EwsDirectoryRequest { public: vec![book("pf-a"), book("pf-b")], contact_held: Some(known), ..request() };
    let (out, through) = read_until(&server, &request, &mut ContactsRoom::sized(4, 1 << 20), &[], 4);
    assert!(!through, "stopped");
    assert_eq!((of(&out, "pf-a").contacts.len(), of(&out, "pf-a").complete), (2, false));
    assert_eq!(out.errors.iter().filter(|e| e.contains("1 address book(s)")).count(), 1, "{:?}", out.errors);
    assert!(server.asked().last().is_some_and(|(_, body)| body.contains("Id=\"pf-b\"")), "the stop is the last word");
}
