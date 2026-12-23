// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The check before a folder is deleted for good on an Exchange server (AU3-H7) needs the server's
//! lists to their end (#3189): a folder isn't taken for gone, nor deleted, where there may be more than
//! was read. In the mailbox and in its online archive, against the strict stand-in as each kind of
//! server. Every name and id is invented.

use mailcraft_model::sync::{ChangeOutcome, EwsMailRequest, GraphFolder, MAX_SHOWN_MESSAGES};

use crate::delete_check_tests::{Heavy, Made, add, asked, delete, entry, on_each_server, request, run_of, standin_in, still_there, unchecked};
use crate::hierarchy::hierarchy_tests::{Flagged, UNSAID};
use crate::items_tests::ItemFlags;
use crate::run::{MAX_HIERARCHY_PAGES, PAGE};
use crate::standin::{AUTHORIZATION, response};
use crate::standin_mail::ok_message;
use crate::*;

const URL: &str = "https://mail.example.org/EWS/Exchange.asmx";
/// A folder and a message that the owner isn't shown, as an answer names them.
const FOLDER: &str = "<t:Folder><t:FolderId Id=\"NEW\"/><t:DisplayName>Made on the phone</t:DisplayName></t:Folder>";
const MESSAGE: &str = "<t:Message><t:ItemId Id=\"NEW\"/></t:Message>";
/// How an answer says that it was done, and that it was stopped before its end.
const SUCCESS: &str = "ResponseClass=\"Success\"><m:ResponseCode>NoError<";
const WARNING: &str = "ResponseClass=\"Warning\"><m:ResponseCode>ErrorBatchProcessingStopped<";

/// Deletes the folder for good, in a run that only goes up, on `server`, which has the stand-in of `made`
/// behind it: what becomes of the deletion, and whether the stand-in still has the folder.
fn deleted_on(server: &impl HttpExchange, archive: bool, (standin, top, sub, messages): &Made) -> (ChangeOutcome, bool) {
    let changes = vec![delete(top, &[top, sub], messages)];
    let mut result = run_of(server, &EwsMailRequest { archive, push_only: true, ..request(changes) });
    let outcome = result.changes.remove(0).outcome;
    assert_eq!(standin.state().deletes.len(), usize::from(matches!(outcome, ChangeOutcome::Done { .. })), "{outcome:?}");
    (outcome, still_there(standin, top))
}

/// What [`deleted_on`] says of a folder that was deleted.
fn done() -> (ChangeOutcome, bool) {
    (ChangeOutcome::Done { folder: GraphFolder::default() }, false)
}

/// The server `.0`, with its answers to the operation `.1` as `.2` makes them.
struct Rewritten<'a, E>(&'a E, &'a str, &'a dyn Fn(&str) -> String);

impl<E: HttpExchange> HttpExchange for Rewritten<'_, E> {
    async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let reply = self.0.exchange(request).await?;
        let text = String::from_utf8_lossy(reply.body()).into_owned();
        let of_it = text.contains(&format!("<m:{}Response", self.1)) && text.contains("<m:Changes>");
        Ok(if of_it { HttpResponse::new(reply.status(), self.2(&text).into_bytes()) } else { reply })
    }
}

/// The answer `text`, with `changes` for all that it brings.
fn bringing(text: &str, changes: &str) -> String {
    let (before, rest) = text.split_once("<m:Changes>").unwrap();
    let (_, after) = rest.split_once("</m:Changes>").unwrap();
    format!("{before}<m:Changes>{changes}</m:Changes>{after}")
}

/// A folder is gone when the server said that its folder list ended and the folder isn't in it. Where
/// the server never says that, the folder may be in what it left out: its deletion was dropped as done,
/// without a word (Martin's review of #3188). Now it is refused, and that ends it: a folder that really
/// is gone doesn't come back, and isn't asked about again (`ews_up_tests.rs` in the engine). Nor is a
/// list with no mail folder in it at all a whole one, whatever it says, nor one without the folder that
/// names a folder lying in it.
#[test]
fn a_folder_is_gone_only_from_a_list_that_is_said_to_end() {
    type Listed = fn(&str, &str) -> String;
    let as_it_is: Listed = |text, _| text.to_owned();
    let without: Listed = |text, top| text.split("<t:Create>").filter(|f| !f.contains(&entry(top))).collect::<Vec<_>>().join("<t:Create>");
    let nothing: Listed = |text, _| bringing(text, "");
    let calendar: Listed = |text, _| {
        let calendar = "<t:CalendarFolder><t:FolderId Id=\"C\"/><t:ParentFolderId Id=\"Root\"/></t:CalendarFolder>";
        bringing(text, &format!("<t:Create>{calendar}</t:Create>"))
    };
    let calendar_in_it: Listed = |text, top| {
        let calendar = format!("<t:CalendarFolder><t:FolderId Id=\"C\"/><t:ParentFolderId Id=\"{top}\"/></t:CalendarFolder>");
        bringing(text, &format!("<t:Create>{FOLDER}</t:Create><t:Create>{calendar}</t:Create>"))
    };
    let cases = [
        ("gone", "true", true, as_it_is, ChangeOutcome::Gone),
        ("gone", UNSAID, true, as_it_is, unchecked()),
        ("left out", UNSAID, false, without, unchecked()),
        ("no folder at all", UNSAID, false, nothing, unchecked()),
        ("no folder at all", "true", false, nothing, unchecked()),
        ("no mail folder", "true", false, calendar, unchecked()),
        ("left out, with the folder in it listed", "true", false, without, unchecked()),
        ("left out, with a calendar in it listed", "true", false, calendar_in_it, unchecked()),
    ];
    for (case, flag, gone, listed, outcome) in cases {
        for (server, archive, made) in on_each_server(standin_in) {
            if gone {
                assert!(made.0.state().delete_folder(&made.1));
            }
            let flags = [flag];
            let list = Flagged::new(&made.0, &flags);
            let got = deleted_on(&Rewritten(&list, "SyncFolderHierarchy", &|text| listed(text, &made.1)), archive, &made);
            assert_eq!(got, (outcome.clone(), !gone), "{server}, {case}, {flag:?}");
        }
    }
}

/// The server `server`, which puts `pages` pages that bring nothing before the first page of each list
/// of the operation `op` (`at_start`), or before each page after the first. They don't say whether they
/// are the last, and each has a new state.
struct EmptyPages<'a, E> {
    server: &'a E,
    op: &'a str,
    pages: usize,
    at_start: bool,
}

impl<E: HttpExchange> HttpExchange for EmptyPages<'_, E> {
    async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        if !body.contains(&format!("<m:{}", self.op)) {
            return self.server.exchange(request).await;
        }
        let state = body.split_once("<m:SyncState>").and_then(|(_, rest)| rest.split_once("</m:SyncState>")).map_or("", |(state, _)| state);
        // (Theirs says how many of them have come, and the server's own state.)
        let (come, own) = state.strip_prefix("empty ").and_then(|s| s.split_once('/')).map_or((0, state), |(n, own)| (n.parse().unwrap(), own));
        let element = |state: &str| if state.is_empty() { String::new() } else { format!("<m:SyncState>{state}</m:SyncState>") };
        let asked = body.replace(&element(state), &element(own));
        let reply = self.server.exchange(&HttpRequest::soap(URL, &Secret::new(AUTHORIZATION), asked).unwrap()).await?;
        if come >= self.pages || own.is_empty() != self.at_start {
            return Ok(reply);
        }
        let inner = format!("{}<m:Changes/>", element(&format!("empty {}/{own}", come + 1)));
        Ok(HttpResponse::new(200, response(self.op, &ok_message(self.op, &inner)).into_bytes()))
    }
}

/// Where the empty pages come, how many, and whether the owner was shown all that comes after them.
const EMPTY: [(bool, usize, bool); 5] = [(true, 1, false), (true, 3, true), (false, 1, false), (false, 3, false), (false, 3, true)];

/// What [`deleted_on`] says of a folder in the rows of [`EMPTY`], where one thing may not be shown.
fn after_empty_pages(all_shown: bool) -> (ChangeOutcome, bool) {
    if all_shown { done() } else { (ChangeOutcome::NotShown { items: 1 }, true) }
}

/// A page that brings nothing, doesn't say whether it is the last and has a new state isn't the end of
/// a folder's items: mail the owner wasn't shown that comes after it keeps the folder (CodeRabbit on
/// #3188). The check ended there, and the deletion took that mail. With all of it shown, the folder goes.
#[test]
fn mail_that_comes_after_an_empty_page_keeps_the_folder() {
    for (at_start, pages, all_shown) in EMPTY {
        let of_two_pages = |archive| {
            let mut made = standin_in(archive);
            // (The folder has two already.)
            made.3.extend((2..PAGE).map(|n| made.0.state().deliver(&made.1, &format!("Plan {n}"), true)));
            let last = made.0.state().deliver(&made.1, "On the second page", false);
            made.3.extend(all_shown.then_some(last));
            made
        };
        for (server, archive, made) in on_each_server(of_two_pages) {
            let items = ItemFlags(&made.0, None, Some("true"));
            let got = deleted_on(&EmptyPages { server: &items, op: "SyncFolderItems", pages, at_start }, archive, &made);
            assert_eq!(got, after_empty_pages(all_shown), "{server}, {pages} at the start {at_start}, all shown {all_shown}");
        }
    }
}

/// Nor is such a page the end of the folder list. A folder under the one to delete that comes after it
/// keeps that one; the check ended there, and it was deleted unseen. And the folder to delete, when it
/// comes after it itself, isn't gone: its deletion was dropped as done, with it still on the server.
#[test]
fn a_folder_that_comes_after_an_empty_page_of_the_list_is_seen() {
    for (at_start, pages, all_shown) in EMPTY {
        for (server, archive, made) in on_each_server(standin_in) {
            if at_start && !all_shown {
                add(&mut made.0.state(), "Made on the phone", "IPF.Note", &made.2);
            }
            // (Else it is made once the first page of the list has gone.)
            let list = Flagged::new(&made.0, &[UNSAID, "true"]);
            let list = if at_start || all_shown { list } else { list.later("Made on the phone", Some(&made.2)) };
            let got = deleted_on(&EmptyPages { server: &list, op: "SyncFolderHierarchy", pages, at_start }, archive, &made);
            assert_eq!(got, after_empty_pages(all_shown), "{server}, {pages} at the start {at_start}, all shown {all_shown}");
        }
    }
}

/// Empty pages without end, each with a new state, are read up to the cap, and the folder stays.
#[test]
fn a_list_of_empty_pages_without_end_keeps_the_folder() {
    let most = MAX_SHOWN_MESSAGES / PAGE as usize + 1;
    for archive in [false, true] {
        for (op, pages) in [("SyncFolderHierarchy", (MAX_HIERARCHY_PAGES, 0)), ("SyncFolderItems", (1, most))] {
            let made = standin_in(archive);
            let server = EmptyPages { server: &made.0, op, pages: usize::MAX, at_start: true };
            assert_eq!(deleted_on(&server, archive, &made), (unchecked(), true), "archive {archive}, {op}");
            assert_eq!((asked(&made.0, "SyncFolderHierarchy"), asked(&made.0, "SyncFolderItems")), pages, "archive {archive}, {op}");
        }
    }
}

/// An answer, of either list, with something in it that its reader passes over may name a folder or a
/// message the owner wasn't shown: the folder is kept (#3189). It was deleted. So may what an answer of
/// the class `Warning` left out: its request wasn't carried through to its end. A run's read passes over
/// it as before, so the folder is in the list that a run that reads then reads afresh.
#[test]
fn an_answer_with_something_passed_over_keeps_the_folder() {
    let lists =
        [("SyncFolderHierarchy", FOLDER, "FolderId", "IncludesLastFolderInRange"), ("SyncFolderItems", MESSAGE, "ItemId", "IncludesLastItemInRange")];
    for (op, what, id, flag) in lists {
        let other = "xmlns:o=\"urn:example:other\"";
        let cases = [
            ("a kind of change it doesn't know", "<m:Changes>", format!("<m:Changes><t:Restore>{what}</t:Restore>")),
            ("a change of another namespace", "<m:Changes>", format!("<m:Changes><o:Create {other}>{what}</o:Create>")),
            ("two in one change", "</t:Create>", format!("{what}</t:Create>")),
            ("one beside the id of one deleted", "</m:Changes>", format!("<t:Delete><t:{id} Id=\"GONE\"/>{what}</t:Delete></m:Changes>")),
            ("changes twice", "</m:Changes>", format!("</m:Changes><m:Changes><t:Create>{what}</t:Create></m:Changes>")),
            ("changes of another namespace", "<m:Changes>", format!("<o:Changes {other}><t:Create>{what}</t:Create></o:Changes><m:Changes>")),
            ("the last-page flag twice", "<m:Changes>", format!("<m:{flag}>false</m:{flag}><m:Changes>")),
            ("a warning", SUCCESS, WARNING.to_owned()),
        ];
        for (case, from, to) in &cases {
            for (server, archive, made) in on_each_server(standin_in) {
                let got = deleted_on(&Rewritten(&made.0, op, &|text| text.replacen(from, to, 1)), archive, &made);
                assert_eq!(got, (unchecked(), true), "{server}, {op}, {case}");
            }
            let (standin, top, sub, messages) = standin_in(false);
            let result = run_of(&Rewritten(&standin, op, &|text| text.replacen(from, to, 1)), &request(vec![delete(&top, &[&top, &sub], &messages)]));
            assert!(result.folders.is_some_and(|f| f.afresh && f.changed.iter().any(|f| f.id == top)), "{op}, {case}");
            assert!(result.errors.is_empty() && !result.pages.is_empty(), "{op}, {case}: {:?}", result.errors);
        }
    }
}

/// An item that a folder's list names only because its read state changed is on the server too: one the
/// owner wasn't shown keeps the folder (#3189), counted once however often it is named. It was passed
/// over. One whose change doesn't say the state keeps it as well, or says it of two, or has a message
/// beside it, as its reader passes over that.
#[test]
fn an_item_named_only_by_its_read_state_is_looked_at() {
    for (case, state, outcome) in [
        ("shown", "<t:IsRead>true</t:IsRead>", done()),
        ("shown, with no state", "", (unchecked(), true)),
        ("shown, with another", "<t:ItemId Id=\"NEW\"/><t:IsRead>true</t:IsRead>", (unchecked(), true)),
        ("shown, with a message", &format!("<t:IsRead>true</t:IsRead>{MESSAGE}"), (unchecked(), true)),
        ("not shown", "<t:IsRead>true</t:IsRead>", (ChangeOutcome::NotShown { items: 1 }, true)),
        ("not shown, and listed too", "<t:IsRead>true</t:IsRead>", (ChangeOutcome::NotShown { items: 1 }, true)),
    ] {
        for (server, archive, made) in on_each_server(standin_in) {
            let id = match case {
                "not shown" => "NEW".to_owned(),
                "not shown, and listed too" => made.0.state().deliver(&made.1, "Arrived since", false),
                _ => made.3[0].clone(),
            };
            let change = format!("<t:ReadFlagChange><t:ItemId Id=\"{id}\"/>{state}</t:ReadFlagChange></m:Changes>");
            let got = deleted_on(&Rewritten(&made.0, "SyncFolderItems", &|text| text.replacen("</m:Changes>", &change, 1)), archive, &made);
            assert_eq!(got, outcome, "{server}, {case}");
        }
    }
}

/// An answer too heavy to read had something in it. When the smaller pages asked for after it bring
/// nothing, or only say that an item is gone, their end is no end of the folder, said or not, and the
/// folder is kept (#3189). When they bring it, it is.
#[test]
fn nothing_after_a_page_too_heavy_to_read_keeps_the_folder() {
    let gone = "<t:Delete><t:ItemId Id=\"GONE\"/></t:Delete>";
    for (more, last, changes) in [(Some("false"), Some("true"), ""), (None, None, ""), (Some("false"), Some("true"), gone)] {
        for (server, archive, made) in on_each_server(standin_in) {
            let heavy = Heavy(&made.0);
            let only = |text: &str| bringing(text, changes);
            let got = deleted_on(&ItemFlags(&Rewritten(&heavy, "SyncFolderItems", &only), more, last), archive, &made);
            assert_eq!(got, (unchecked(), true), "{server}, {last:?}, {changes}");
            assert_eq!(deleted_on(&ItemFlags(&heavy, more, last), archive, &made), done(), "{server}, {last:?}");
        }
    }
}
