// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Runs against the stand-in: a first read, a delta, a token the server lost, a refused sign-in,
//! and messages fetched whole; and what goes over the wire.

use std::sync::atomic::AtomicBool;

use mailcraft_model::FolderKind;
use mailcraft_model::sync::{ZimbraFetchRequest, ZimbraMailRequest, ZimbraMailResult};

use crate::auth::Credentials;
use crate::http::{HttpResponse, Method, Secret};
use crate::standin::{CODE, DEVICE, PASSWORD, ROLLED, StandIn, TOKEN, TRUSTED, USER, block_on};
use crate::{Trust, fetch_messages, probe, revoke_trust, sync_mail};

const URL: &str = "http://127.0.0.1:7070";

fn request(token: &str) -> ZimbraMailRequest {
    ZimbraMailRequest { account: 3, email: USER.into(), url: URL.into(), token: token.into(), ..Default::default() }
}

fn run(server: &StandIn, request: &ZimbraMailRequest, password: &str) -> Vec<ZimbraMailResult> {
    run_with(server, request, &Credentials::password(password)).0
}

fn run_with(server: &StandIn, request: &ZimbraMailRequest, credentials: &Credentials) -> (Vec<ZimbraMailResult>, Trust) {
    let mut pieces = Vec::new();
    let trust = block_on(sync_mail(server, request, credentials, &AtomicBool::new(false), &mut |_, _| {}, &mut |piece| pieces.push(piece))).unwrap();
    (pieces, trust)
}

fn whole(pieces: &[ZimbraMailResult]) -> ZimbraMailResult {
    let mut all = ZimbraMailResult::default();
    for piece in pieces {
        assert_eq!(piece.check(), Ok(()), "{piece:?}");
        all.absorb(piece.clone());
    }
    all
}

#[test]
fn each_piece_binds_the_login_and_a_successful_finish_repeats_the_complete_listing() {
    for username in [String::new(), USER.into(), format!(" {USER} ")] {
        let server = StandIn::new();
        let mut request = request("");
        request.username = username;
        let pieces = run(&server, &request, PASSWORD);
        assert!(pieces.iter().all(|piece| piece.username == USER));
        let last = pieces.last().unwrap();
        assert!(last.whole);
        assert!(last.listing.as_ref().is_some_and(|listing| listing.complete && !listing.folders.is_empty()));
    }
}

#[test]
fn special_folder_kinds_come_from_one_id_mapping_not_display_names() {
    for (id, expected) in [
        ("2", FolderKind::Inbox),
        ("3", FolderKind::Deleted),
        ("4", FolderKind::Junk),
        ("5", FolderKind::Sent),
        ("6", FolderKind::Drafts),
        ("256", FolderKind::Custom),
        ("1000", FolderKind::Custom),
    ] {
        assert_eq!(crate::folders::kind_of(id), expected);
        for name in ["Inbox", "Gesendet", "Eigener Ordner"] {
            let body = serde_json::json!({"Body":{"GetFolderResponse":{"folder":{"id":"1","folder":[{"id":id,"name":name,"view":"message"}]}}}});
            let response = crate::http::HttpResponse::new(200, body.to_string().into_bytes());
            let listing = crate::folders::answer(&response).unwrap();
            assert!(listing.complete);
            assert_eq!(listing.folders.len(), 1);
            let folder = listing.folders.first().unwrap();
            assert_eq!((folder.id.as_str(), folder.name.as_str(), folder.kind), (id, name, expected));
            assert_eq!(folder.well_known, id.parse::<u64>().unwrap() < 256);
        }
    }
}

#[test]
fn a_first_read_lists_the_folders_of_mail_and_reads_each_from_its_start() {
    let server = StandIn::new();
    let projects = server.add_folder(2, "Projects");
    let first = server.deliver(2, "First", "u");
    let second = server.deliver(2, "Second", "f");
    server.deliver(projects, "Filed", "");
    server.deliver(14, "A chat", "");
    let pieces = run(&server, &request(""), PASSWORD);
    let all = whole(&pieces);
    assert_eq!(all.errors, Vec::<String>::new());
    assert!(all.whole && !all.partial && !all.token.is_empty());
    assert!(pieces.iter().take(pieces.len() - 1).all(|p| p.partial) && !pieces.last().unwrap().partial);
    let listing = all.listing.clone().unwrap();
    let names: Vec<(&str, &str, FolderKind)> = listing.folders.iter().map(|f| (f.id.as_str(), f.name.as_str(), f.kind)).collect();
    assert!(listing.complete);
    assert!(names.contains(&("2", "Inbox", FolderKind::Inbox)) && names.contains(&("3", "Trash", FolderKind::Deleted)));
    assert!(names.iter().all(|(id, _, _)| !["7", "10", "14", "1"].contains(id)), "{names:?}");
    let sub = listing.folders.iter().find(|f| f.id == projects.to_string()).unwrap();
    assert_eq!((sub.parent.as_str(), sub.well_known), ("2", false));
    assert!(all.well_known.contains(&"2".to_string()) && !all.well_known.contains(&projects.to_string()));
    // The Inbox first, newest first; a fresh read of each folder, begun and ended.
    let inbox: Vec<_> = all.pages.iter().filter(|p| p.folder == "2").collect();
    assert_eq!(all.pages.first().map(|p| p.folder.as_str()), Some("2"));
    assert!(inbox.first().unwrap().afresh && inbox.last().unwrap().last);
    let ids: Vec<&str> = inbox.iter().flat_map(|p| p.messages.iter().map(|m| m.server.id.as_str())).collect();
    assert_eq!(ids, [second.to_string(), first.to_string()]);
    let m = &inbox[0].messages[0];
    assert_eq!((m.subject.as_str(), m.from.email.as_str(), m.server.folder.as_str()), ("Second", "bob@example.org", "2"));
    assert_eq!(
        (m.server.read, m.server.flag, m.message_id.as_str()),
        (Some(true), mailcraft_model::FlagStatus::Flagged, format!("{second}@example.org").as_str())
    );
    assert!(!inbox.iter().flat_map(|p| &p.messages).any(|m| m.subject == "A chat"));
    // Every page went on from the token the run asked from, and the password went once.
    assert!(all.pages.iter().all(|p| !p.folder.is_empty()));
    let log = server.state.borrow().log.clone();
    assert_eq!(log.iter().filter(|l| *l == "AuthRequest").count(), 1);
    // The tags are read first; then the token is asked for before the folders are listed, so that
    // a change made while the folders are read is part of the delta that goes on from the run.
    assert_eq!(log.get(1).map(String::as_str), Some("GetTagRequest"));
    assert_eq!(log.get(2).map(String::as_str), Some("SyncRequest"));
    assert_eq!(log.get(3).map(String::as_str), Some("GetFolderRequest"));
}

#[test]
fn the_folder_in_view_is_read_first() {
    let server = StandIn::new();
    let projects = server.add_folder(2, "Projects");
    server.deliver(projects, "Filed", "");
    server.deliver(2, "Inbox mail", "");
    let mut request = request("");
    request.first = projects.to_string();
    let pieces = run(&server, &request, PASSWORD);
    let pages: Vec<&str> = pieces.iter().flat_map(|p| p.pages.iter().map(|page| page.folder.as_str())).collect();
    assert_eq!(pages.first().copied(), Some(projects.to_string().as_str()));
    // And each page says where the run is: which folder of how many, how much of it read.
    let progress: Vec<_> = pieces.iter().filter_map(|p| p.progress.as_ref()).collect();
    assert!(!progress.is_empty() && progress.iter().all(|p| p.folders > 0 && p.number > 0));
}

#[test]
fn a_peek_reads_the_one_folder_and_nothing_else() {
    let server = StandIn::new();
    let projects = server.add_folder(2, "Projects");
    server.deliver(projects, "Filed", "u");
    server.deliver(2, "Inbox mail", "");
    let mut request = request("tok_1");
    request.one = projects.to_string();
    let all = whole(&run(&server, &request, PASSWORD));
    // Just the folder's pages: nothing marked afresh, no end-of-run token, no folders listed.
    assert_eq!(all.errors, Vec::<String>::new());
    assert!(!all.whole && all.token.is_empty());
    assert!(all.listing.is_none());
    assert_eq!(all.pages.len(), 1);
    let page = &all.pages[0];
    assert_eq!((page.folder.as_str(), page.afresh, page.last), (projects.to_string().as_str(), false, false));
    assert_eq!(page.messages[0].subject, "Filed");
    let log = server.state.borrow().log.clone();
    assert!(!log.iter().any(|l| l == "GetFolderRequest" || l == "SyncRequest"), "{log:?}");
}

#[test]
fn a_delta_brings_what_changed_since_the_token_and_what_was_deleted() {
    let server = StandIn::new();
    let kept = server.deliver(2, "Kept", "u");
    let gone = server.deliver(2, "Gone", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    server.change(kept, |m| m.flags.clear());
    server.delete(gone);
    let new = server.deliver(5, "Sent elsewhere", "");
    let chat = server.deliver(2, "Moved to the chats", "");
    server.change(chat, |m| m.folder = 14);
    let all = whole(&run(&server, &request(&token), PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    assert!(all.whole && all.token != token && !all.token.is_empty());
    assert_eq!(all.from, token);
    let changes: Vec<_> = all.pages.iter().filter(|p| p.folder.is_empty()).collect();
    assert_eq!(changes.len(), 1);
    let page = changes[0];
    assert!(page.last && !page.afresh);
    let read: Vec<(&str, Option<bool>)> = page.messages.iter().map(|m| (m.server.id.as_str(), m.server.read)).collect();
    assert!(read.contains(&(kept.to_string().as_str(), Some(true))) && read.iter().any(|(id, _)| *id == new.to_string()));
    assert!(page.removed.contains(&gone.to_string()) && page.removed.contains(&chat.to_string()));
    // Nothing changed: the next delta is empty and the token stays where it is.
    let again = whole(&run(&server, &request(&all.token), PASSWORD));
    assert!(again.pages.iter().all(|p| p.messages.is_empty() && p.removed.is_empty()));
    assert_eq!(again.token, all.token);
}

#[test]
fn a_long_delta_comes_a_page_at_a_time() {
    let server = StandIn::new();
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    for n in 0..1200 {
        server.deliver(2, &format!("Message {n}"), "u");
    }
    let all = whole(&run(&server, &request(&token), PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    assert_eq!(all.pages.len(), 3);
    assert!(all.pages.last().unwrap().last && !all.pages.first().unwrap().last);
    assert_eq!(all.pages.iter().map(|p| p.messages.len()).sum::<usize>(), 1200);
}

#[test]
fn a_message_in_trash_or_junk_the_delta_names_is_not_dropped() {
    let server = StandIn::new();
    let trashed = server.deliver(3, "Trashed", "");
    let junked = server.deliver(4, "Junked", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    server.change(trashed, |m| m.flags = "u".into());
    server.change(junked, |m| m.flags = "u".into());
    let all = whole(&run(&server, &request(&token), PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    let page = all.pages.iter().find(|p| p.folder.is_empty()).unwrap();
    let ids: Vec<&str> = page.messages.iter().map(|m| m.server.id.as_str()).collect();
    assert!(ids.contains(&trashed.to_string().as_str()) && ids.contains(&junked.to_string().as_str()), "{ids:?}");
    assert!(page.removed.is_empty());
}

#[test]
fn a_folder_made_while_the_run_goes_on_keeps_its_message() {
    let server = StandIn::new();
    let moving = server.deliver(2, "Moving", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    let made = server.add_folder_later(2, "Made mid-run");
    server.change(moving, |m| m.folder = made);
    let all = whole(&run(&server, &request(&token), PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    // The folders were listed again inside the run (the first run's listing makes three), the
    // listing has the new one, and the message came back in it rather than as removed.
    let log = server.state.borrow().log.clone();
    assert_eq!(log.iter().filter(|l| *l == "GetFolderRequest").count(), 3, "{log:?}");
    assert!(all.listing.clone().unwrap().folders.iter().any(|f| f.id == made.to_string()));
    let page = all.pages.iter().find(|p| p.folder.is_empty()).unwrap();
    assert!(page.messages.iter().any(|m| m.server.id == moving.to_string() && m.server.folder == made.to_string()));
    assert!(page.removed.is_empty());
}

#[test]
fn an_id_the_search_cant_return_fails_the_run_without_its_token() {
    let server = StandIn::new();
    let gone = server.deliver(2, "Vanishing", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    server.change(gone, |m| m.flags = "u".into());
    server.hide(gone);
    let all = whole(&run(&server, &request(&token), PASSWORD));
    // The delta names it and no message came back: whether it is really gone can't be told — an
    // index that hasn't caught up looks the same. The run fails instead of removing it here, and
    // no token moves on: the next run asks for the same delta, where a message that really was
    // deleted turns up in `deleted` — so nothing is lost by waiting.
    assert!(!all.errors.is_empty());
    assert!(!all.whole && all.token.is_empty());
    assert!(!all.pages.iter().any(|p| p.removed.contains(&gone.to_string())));
}

#[test]
fn an_id_the_server_answers_gone_counts_as_removed() {
    let server = StandIn::new();
    let gone = server.deliver(2, "Vanishing", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    // Changed in the delta, deleted before the read — too late for the delta's `deleted` list.
    // The `GetMsgRequest` probe faults `mail.NO_SUCH_MSG`: the server's own word that it is gone.
    // The run counts it removed and moves its token on; failing here would ask the same page for ever.
    server.change(gone, |m| m.flags = "u".into());
    server.vanish(gone);
    let all = whole(&run(&server, &request(&token), PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    assert!(all.whole && !all.token.is_empty());
    assert!(all.pages.iter().any(|p| p.removed.contains(&gone.to_string())));
}

#[test]
fn a_message_moved_to_trash_is_not_the_deleted_one() {
    let server = StandIn::new();
    let trashed = server.deliver(2, "Moved to Trash", "");
    let deleted = server.deliver(2, "Really deleted", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    // One delta page names both: one moved to Trash in webmail (a search with no scope would
    // leave it out), one deleted before the read. The batch faults on the deletion, the probe
    // names each by itself: the Trash message comes back, `mail.NO_SUCH_MSG` is the deleted one's
    // own word. Only the deleted one is removed — the moved one must not vanish here.
    server.change(trashed, |m| m.folder = 3);
    server.change(deleted, |m| m.flags = "u".into());
    server.vanish(deleted);
    let all = whole(&run(&server, &request(&token), PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    assert!(all.whole && !all.token.is_empty());
    let removed: Vec<&str> = all.pages.iter().flat_map(|p| p.removed.iter().map(String::as_str)).collect();
    assert_eq!(removed, [deleted.to_string().as_str()]);
    assert!(all.pages.iter().any(|p| p.messages.iter().any(|m| m.server.id == trashed.to_string() && m.server.folder == "3")));
}

#[test]
fn an_id_the_search_quietly_leaves_out_is_asked_for_by_name() {
    let server = StandIn::new();
    let lagging = server.deliver(2, "Not indexed yet", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    // Changed so the delta names it, while the search index is a change behind: the batch answers
    // without faulting but leaves the id out. The `GetMsgRequest` probe finds it whole — it stays,
    // nothing is removed, and the run moves its token on rather than stopping on this page for ever.
    server.change(lagging, |m| m.flags = "u".into());
    server.behind(lagging);
    let all = whole(&run(&server, &request(&token), PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    assert!(all.whole && !all.token.is_empty());
    assert!(!all.pages.iter().any(|p| p.removed.contains(&lagging.to_string())));
    assert!(all.pages.iter().any(|p| p.messages.iter().any(|m| m.server.id == lagging.to_string())));
}

#[test]
fn a_delta_item_in_another_mailboxs_folder_is_passed_over_not_wedged_on() {
    let server = StandIn::new();
    let shared = server.deliver(2, "Shared mount's", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    // The delta names the id; the batch search skips the hit's foreign `l`, so the probe asks
    // for it by name — and its answer carries the same foreign `l`. Refusing it there ended the
    // run on the same delta page for ever; kept as the other mailbox's id, the mail-folder set
    // sorts it out of this mailbox and the token moves on.
    server.change(shared, |m| m.flags = "u".into());
    let shared = shared.to_string();
    let named = shared.clone();
    let foreign = move |body: &mut serde_json::Value| {
        for pointer in ["/Body/SearchResponse/m", "/Body/GetMsgResponse/m"] {
            if let Some(messages) = body.pointer_mut(pointer).and_then(serde_json::Value::as_array_mut) {
                for message in messages.iter_mut().filter(|m| m["id"] == named) {
                    message["l"] = serde_json::json!("x:2");
                }
            }
        }
    };
    let all = whole(&collect(&Edited { server, edit: Box::new(foreign) }, &token));
    assert_eq!(all.errors, Vec::<String>::new());
    assert!(all.whole && !all.token.is_empty());
    assert!(all.pages.iter().any(|p| p.removed.contains(&shared.to_string())));
}

#[test]
fn folders_made_between_delta_pages_are_each_listed_and_kept() {
    let server = StandIn::new();
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    // Two folders made in webmail while the delta is being read: the first lands on this round's
    // page, the second on the next.
    let first_folder = server.add_folder_later(2, "Mid-run one");
    let second_folder = server.add_folder_later(2, "Mid-run two");
    let in_first = server.deliver(first_folder, "Into one", "u");
    // Enough changes for a second round (the delta page is 500).
    for n in 0..510 {
        server.deliver(2, &format!("Filler {n}"), "");
    }
    let in_second = server.deliver(second_folder, "Into two", "");
    let all = whole(&run(&server, &request(&token), PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    assert!(all.whole && !all.token.is_empty());
    let ids: Vec<&str> = all.pages.iter().flat_map(|p| p.messages.iter().map(|m| m.server.id.as_str())).collect();
    assert!(ids.contains(&in_first.to_string().as_str()) && ids.contains(&in_second.to_string().as_str()));
    assert!(!all.pages.iter().any(|p| p.removed.contains(&in_first.to_string()) || p.removed.contains(&in_second.to_string())));
}

#[test]
fn what_is_left_out_of_a_listed_message_is_said() {
    // What a rule decides on (#566): recipients, the subject's end and categories left out as a
    // message is listed are marked, so nothing is decided on half of them.
    let listed = |extra: serde_json::Value| {
        let mut m = serde_json::json!({"id": "300", "l": "2", "d": 1_700_000_000_000u64, "su": "Hello",
            "e": [{"t": "f", "a": "ada@example.org"}, {"t": "t", "a": "bob@example.org"}], "tn": "Red,Blue"});
        for (k, v) in extra.as_object().unwrap() {
            m[k.as_str()] = v.clone();
        }
        crate::items::message(&m).unwrap()
    };
    let whole = listed(serde_json::json!({}));
    assert!(!whole.cut && !whole.categories_cut);
    let many: Vec<serde_json::Value> = (0..201).map(|i| serde_json::json!({"t": "t", "a": format!("p{i}@example.org")})).collect();
    assert!(listed(serde_json::json!({"e": many})).cut);
    assert!(listed(serde_json::json!({"e": [{"t": "c", "p": "No Address"}]})).cut);
    assert!(listed(serde_json::json!({"su": "x".repeat(16 * 1024 + 1)})).cut);
    let tags = (0..51).map(|i| format!("T{i}")).collect::<Vec<_>>().join(",");
    let over = listed(serde_json::json!({"tn": tags}));
    assert!(over.categories_cut && !over.cut && over.server.categories.len() == 50);
}

#[test]
fn drafts_are_not_written_to_a_server_that_holds_none() {
    // A draft of this program's is not written to a Zimbra account's server yet: one asked to be
    // sent up is passed over, not made of nothing, while the run goes on and reads the mailbox
    // down. (What a draft became is said of it by the piece the run makes of its sends.)
    let request = ZimbraMailRequest { drafts: vec![Default::default()], ..request("") };
    let server = StandIn::new();
    server.deliver(2, "Kept", "");
    let pieces = run(&server, &request, PASSWORD);
    let all = whole(&pieces);
    assert!(all.errors.is_empty() && !all.auth_refused, "{:?}", all.errors);
    assert!(!all.token.is_empty() && all.whole && all.drafts.is_empty());
}

struct Edited {
    server: StandIn,
    edit: Box<dyn Fn(&mut serde_json::Value)>,
}

impl crate::http::HttpExchange for Edited {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let response = self.server.exchange(request).await?;
        let mut body: serde_json::Value = serde_json::from_slice(response.body()).unwrap();
        (self.edit)(&mut body);
        Ok(crate::http::HttpResponse::new(response.status(), body.to_string().into_bytes()))
    }
}

#[test]
fn exhausting_relists_before_any_page_completes_is_an_error() {
    let server = StandIn::new();
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    server.deliver(900, "Unresolved folder", "");
    let next = std::cell::Cell::new(10_000);
    let changed = Edited {
        server,
        edit: Box::new(move |body| {
            if let Some(children) = body.pointer_mut("/Body/GetFolderResponse/folder/0/folder").and_then(serde_json::Value::as_array_mut) {
                let id = next.get() + 1;
                next.set(id);
                children.push(serde_json::json!({"id":id.to_string(),"l":"1","name":"Churning","view":"message"}));
            }
        }),
    };
    let all = whole(&collect(&changed, &token));
    assert!(!all.whole);
    assert!(all.token.is_empty());
    assert!(!all.errors.is_empty());
    assert!(all.pages.is_empty());
}

#[test]
fn multibyte_subjects_and_previews_leave_every_emitted_piece_valid() {
    for text in ["界".repeat(8 * 1024), "\u{20000}".repeat(6 * 1024)] {
        let server = StandIn::new();
        server.deliver(2, "Original", "");
        let edited = Edited {
            server,
            edit: Box::new(move |body| {
                if let Some(messages) = body.pointer_mut("/Body/SearchResponse/m").and_then(serde_json::Value::as_array_mut) {
                    for message in messages {
                        message["su"] = serde_json::json!(text);
                        message["fr"] = serde_json::json!(text);
                    }
                }
            }),
        };
        let pieces = collect(&edited, "");
        for piece in &pieces {
            assert_eq!(piece.check(), Ok(()));
        }
        let all = whole(&pieces);
        assert!(all.whole && all.errors.is_empty());
        let messages: Vec<_> = all.pages.iter().flat_map(|page| &page.messages).collect();
        assert!(!messages.is_empty());
        assert!(messages.iter().all(|message| {
            !message.subject.is_ascii()
                && !message.preview.is_ascii()
                && message.subject.len() <= crate::json::MAX_TEXT
                && message.preview.len() <= crate::json::MAX_TEXT
        }));
    }
}

#[test]
fn folders_made_faster_than_relists_keep_the_last_whole_pages_token() {
    let server = StandIn::new();
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    // Three folders made in webmail while the delta is being read, a message moved into each —
    // one on every page. A run asks for the listing again at most MAX_RELISTS times (2 in tests):
    // past it the run keeps the token of the last whole page instead of failing from the start,
    // and the run after finishes the delta.
    let one = server.add_folder_later(2, "Mid-run 1");
    let two = server.add_folder_later(2, "Mid-run 2");
    let three = server.add_folder_later(2, "Mid-run 3");
    let in_one = server.deliver(one, "Into 1", "");
    for n in 0..505 {
        server.deliver(2, &format!("Filler {n}"), "");
    }
    let in_two = server.deliver(two, "Into 2", "");
    for n in 0..505 {
        server.deliver(2, &format!("Filler b {n}"), "");
    }
    let in_three = server.deliver(three, "Into 3", "");
    let first = whole(&run(&server, &request(&token), PASSWORD));
    assert_eq!(first.errors, Vec::<String>::new());
    assert!(!first.whole && !first.token.is_empty() && first.token != token);
    let ids: Vec<String> = first.pages.iter().flat_map(|p| p.messages.iter().map(|m| m.server.id.clone())).collect();
    assert!(ids.contains(&in_one.to_string()) && ids.contains(&in_two.to_string()));
    assert!(!ids.contains(&in_three.to_string()));
    let second = whole(&run(&server, &request(&first.token), PASSWORD));
    assert_eq!(second.errors, Vec::<String>::new());
    assert!(second.whole && second.token != first.token);
    let ids: Vec<String> = second.pages.iter().flat_map(|p| p.messages.iter().map(|m| m.server.id.clone())).collect();
    assert!(ids.contains(&in_three.to_string()));
}

#[test]
fn a_folder_too_large_for_one_run_leaves_where_it_stopped() {
    let server = StandIn::new();
    // More than MAX_FOLDER_PAGES pages (4 pages of 250 in tests): the read stops with a cursor to
    // go on from, and the run after it finishes the folder rather than failing from its start.
    for n in 0..1_100 {
        server.deliver(2, &format!("Message {n}"), "");
    }
    let first = whole(&run(&server, &request(""), PASSWORD));
    assert_eq!(first.errors, Vec::<String>::new());
    let resume = first.resume.clone().unwrap_or_default();
    // The folder's own entry, and one for every folder the run never reached.
    let stopped = resume.iter().filter(|e| !e.cursor.is_empty()).collect::<Vec<_>>();
    assert_eq!(stopped.len(), 1);
    assert_eq!(stopped[0].folder, "2");
    assert_eq!(first.pages.iter().filter(|p| p.folder == "2").count(), 4);
    // The run after goes on from the cursor: the folder's end comes without another fresh read.
    let mut again = request(&first.token);
    again.resume = resume;
    let second = whole(&run(&server, &again, PASSWORD));
    assert_eq!(second.errors, Vec::<String>::new());
    assert_eq!(second.resume, Some(Vec::new()));
    let pages: Vec<_> = second.pages.iter().filter(|p| p.folder == "2").collect();
    assert!(pages.last().unwrap().last);
    let read: std::collections::HashSet<&str> = first
        .pages
        .iter()
        .chain(second.pages.iter())
        .filter(|p| p.folder == "2")
        .flat_map(|p| p.messages.iter().map(|m| m.server.id.as_str()))
        .collect();
    assert_eq!(read.len(), 1_100);
}

#[test]
fn a_delta_longer_than_a_run_goes_on_from_the_last_whole_page() {
    let server = StandIn::new();
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    // More than MAX_ROUNDS delta pages (3 of 500 in tests): the run keeps the token of the last
    // whole page instead of ending nowhere.
    for n in 0..1_600 {
        server.deliver(2, &format!("Message {n}"), "");
    }
    let first = whole(&run(&server, &request(&token), PASSWORD));
    assert_eq!(first.errors, Vec::<String>::new());
    assert!(!first.whole && !first.token.is_empty() && first.token != token);
    let seen = first.pages.iter().map(|p| p.messages.len()).sum::<usize>();
    assert_eq!(seen, 1_500);
    let second = whole(&run(&server, &request(&first.token), PASSWORD));
    assert_eq!(second.errors, Vec::<String>::new());
    assert_eq!(second.pages.iter().map(|p| p.messages.len()).sum::<usize>(), 100);
}

#[test]
fn an_id_in_anywhere_cant_reach_is_asked_for_by_name() {
    let server = StandIn::new();
    let moved = server.deliver(2, "Still there", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    server.change(moved, |m| m.folder = 3);
    server.fault_anywhere.set(true);
    let all = whole(&run(&server, &request(&token), PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    let page = all.pages.iter().find(|p| p.folder.is_empty()).unwrap();
    assert!(page.messages.iter().any(|m| m.server.id == moved.to_string() && m.server.folder == "3"));
    assert!(!page.removed.contains(&moved.to_string()));
}

#[test]
fn a_folder_left_half_read_starts_over_without_a_token() {
    let server = StandIn::new();
    let older = server.deliver(2, "Older", "");
    let newer = server.deliver(2, "Newer", "");
    let sort = server.state.borrow().items.get(&newer).unwrap().date;
    // A cursor made under a token the request can't name answers for nothing: what changed
    // before it is no longer covered by a delta, so the folder is read from its start again.
    let mut req = request("");
    req.resume = vec![mailcraft_model::sync::ZimbraResume { folder: "2".into(), cursor: newer.to_string(), sort }];
    let all = whole(&run(&server, &req, PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    let folder = all.pages.iter().filter(|p| p.folder == "2").collect::<Vec<_>>();
    assert_eq!(folder.len(), 1);
    assert!(folder[0].afresh && folder[0].last);
    assert_eq!(folder[0].messages.iter().map(|m| m.server.id.as_str()).collect::<Vec<_>>(), [newer.to_string().as_str(), older.to_string().as_str()]);
    assert_eq!(all.resume, Some(Vec::new()));
}

#[test]
fn a_half_read_folder_with_no_cursor_is_read_from_its_start_though_nothing_changed() {
    let server = StandIn::new();
    let older = server.deliver(2, "Older", "");
    let newer = server.deliver(2, "Newer", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    // Nothing changes on the server; the folder is asked for with no place to go on from (what
    // the engine asks when the place it had kept is none).
    let mut req = request(&token);
    req.resume = vec![mailcraft_model::sync::ZimbraResume { folder: "2".into(), ..Default::default() }];
    let all = whole(&run(&server, &req, PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    assert!(all.whole && !all.token.is_empty());
    assert_eq!(all.resume, Some(Vec::new()));
    let folder = all.pages.iter().filter(|p| p.folder == "2").collect::<Vec<_>>();
    assert!(folder.first().is_some_and(|page| page.afresh) && folder.last().is_some_and(|page| page.last));
    let mut read: Vec<String> = folder.iter().flat_map(|p| p.messages.iter().map(|m| m.server.id.clone())).collect();
    read.sort();
    let mut held = vec![older.to_string(), newer.to_string()];
    held.sort();
    assert_eq!(read, held);
}

#[test]
fn a_run_on_a_token_finishes_a_folder_left_half_read() {
    let server = StandIn::new();
    let older = server.deliver(2, "Older", "");
    let newer = server.deliver(2, "Newer", "");
    let sort = server.state.borrow().items.get(&newer).unwrap().date;
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    server.deliver(2, "Fresh", "");
    let mut req = request(&token);
    req.resume = vec![mailcraft_model::sync::ZimbraResume { folder: "2".into(), cursor: newer.to_string(), sort }];
    let all = whole(&run(&server, &req, PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    let folder = all.pages.iter().filter(|p| p.folder == "2").collect::<Vec<_>>();
    assert_eq!(folder.len(), 1);
    assert!(!folder[0].afresh && folder[0].last);
    assert_eq!(folder[0].messages.iter().map(|m| m.server.id.as_str()).collect::<Vec<_>>(), [older.to_string().as_str()]);
    assert_eq!(all.resume, Some(Vec::new()));
}

#[test]
fn a_failed_resume_run_keeps_where_each_folder_still_goes_on_from() {
    let server = StandIn::new();
    server.deliver(4, "In junk", "");
    for n in 0..300 {
        server.deliver(5, &format!("Sent {n}"), "");
    }
    server.deliver(14, "In chats", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    // Three folders left half-read: Junk is finished, Sent's second page fails, Chats is never
    // reached. The run's last piece says where each still goes on from — with no token.
    let mut req = request(&token);
    req.resume = ["4", "5", "14"].iter().map(|f| mailcraft_model::sync::ZimbraResume { folder: (*f).to_string(), ..Default::default() }).collect();
    let broken = FailsAfter {
        inner: FailsAt { server, operation: "SearchRequest", failure: InjectedFailure::Fault("service.PERM_DENIED") },
        nth: 3,
        seen: std::cell::Cell::new(0),
    };
    let pieces = collect_request(&broken, &req);
    let all = whole(&pieces);
    assert!(!all.whole && !all.errors.is_empty() && all.token.is_empty());
    let kept = all.resume.expect("the failed run says where the folders still go on from");
    assert_eq!(kept.len(), 2);
    // Sent goes on from where its last read page ended — past the 250 of the first page — and
    // Chats, never reached, from where it was left before.
    assert_eq!(kept[0].folder, "5");
    assert!(!kept[0].cursor.is_empty());
    assert_eq!(kept[1], mailcraft_model::sync::ZimbraResume { folder: "14".into(), ..Default::default() });
    // Read so far: one page of Sent; the rest comes when the run goes on from the checkpoint.
    let sent: usize = pieces.iter().flat_map(|piece| piece.pages.iter().filter(|p| p.folder == "5").map(|p| p.messages.len())).sum();
    assert_eq!(sent, 250);
    let mut next = request(&token);
    next.resume = kept;
    let second = whole(&run(&broken.inner.server, &next, PASSWORD));
    assert!(second.whole && !second.token.is_empty());
    assert_eq!(second.pages.iter().filter(|p| p.folder == "5").map(|p| p.messages.len()).sum::<usize>(), 50);
}

#[test]
fn a_fetch_stops_taking_bodies_once_the_total_is_full() {
    let server = StandIn::new();
    let mut ids = Vec::new();
    for subject in ["One", "Two", "Three", "Four", "Five"] {
        let id = server.deliver(2, subject, "");
        server.change(id, |m| m.mime = "x".repeat(16 * 1024 * 1024));
        ids.push(id.to_string());
    }
    let fetch = ZimbraFetchRequest { account: 3, email: USER.into(), url: URL.into(), ids, ..Default::default() };
    let credentials = crate::Credentials { password: Secret::new(PASSWORD), ..Default::default() };
    let got = block_on(fetch_messages(&server, &fetch, &credentials, &AtomicBool::new(false), &mut |_, _| {})).unwrap();
    assert_eq!(got.errors, Vec::<String>::new());
    // 16 MiB at a time: the fifth would take the run past 64 MiB and is left for the next fetch.
    assert_eq!(got.fetched.len(), 4);
}

#[test]
fn a_token_the_server_lost_reads_the_mailbox_afresh() {
    let server = StandIn::new();
    server.deliver(2, "Here", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    server.deliver(2, "Later", "");
    server.state.borrow_mut().oldest = 1_000;
    let all = whole(&run(&server, &request(&token), PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    assert!(all.whole && all.pages.iter().any(|p| p.folder == "2" && p.afresh));
    assert_eq!(all.from, token);
}

#[test]
fn a_refused_sign_in_is_said_and_nothing_else_is_asked() {
    let server = StandIn::new();
    let pieces = run(&server, &request(""), "wrong");
    assert_eq!(pieces.len(), 1);
    let last = &pieces[0];
    assert!(last.auth_refused && !last.whole && last.token.is_empty() && last.listing.is_none());
    assert!(last.errors[0].contains("turned the sign-in down"));
    // What the server wrote (its fault's reason echoes the password here) never reaches a line.
    assert!(!format!("{pieces:?}{}", last.errors.join(" ")).contains(PASSWORD));
    assert_eq!(server.state.borrow().log, ["AuthRequest"]);
}

#[test]
fn a_run_called_off_says_so_and_keeps_no_token() {
    let server = StandIn::new();
    let mut pieces = Vec::new();
    block_on(sync_mail(&server, &request(""), &Credentials::password(PASSWORD), &AtomicBool::new(true), &mut |_, _| {}, &mut |p| pieces.push(p)))
        .unwrap();
    assert_eq!(pieces.len(), 1);
    assert!(pieces[0].stopped && pieces[0].token.is_empty() && pieces[0].errors.is_empty());
}

#[test]
fn messages_are_fetched_whole_with_the_token_in_a_cookie() {
    let server = StandIn::new();
    let one = server.deliver(2, "Whole", "");
    let fetch = ZimbraFetchRequest {
        account: 3,
        email: USER.into(),
        url: URL.into(),
        ids: vec![one.to_string(), "999".into(), "x1".into()],
        ..Default::default()
    };
    let got = block_on(fetch_messages(&server, &fetch, &Credentials::password(PASSWORD), &AtomicBool::new(false), &mut |_, _| {})).unwrap();
    assert_eq!(got.errors, Vec::<String>::new());
    assert_eq!(got.fetched.len(), 1);
    assert!(String::from_utf8_lossy(&got.fetched[0].mime).contains("Subject: Whole"));
    assert_eq!(got.missing, ["999", "x1"]);
}

#[test]
fn the_token_goes_in_the_header_or_a_cookie_and_never_in_an_address() {
    let token = Secret::new(TOKEN);
    for request in [
        crate::folders::request(URL, &token).unwrap(),
        crate::delta::request(URL, &token, "12").unwrap(),
        crate::items::by_id(URL, &token, &["1".into()]).unwrap(),
        crate::fetch::request(URL, &token, "257").unwrap(),
    ] {
        assert!(!request.url().contains(TOKEN), "{}", request.url());
        let in_body = String::from_utf8_lossy(request.body()).contains(TOKEN);
        let in_cookie = request.field("Cookie").is_some_and(|c| c.contains(TOKEN));
        assert!(in_body != in_cookie, "one place only: {request:?}");
        assert!(!format!("{request:?}").contains(TOKEN));
    }
    let auth = crate::auth::request(URL, "ada\r\nX: y", &Credentials::password(PASSWORD)).unwrap();
    assert!(!String::from_utf8_lossy(auth.body()).contains('\r'));
    // (Read back as the server reads it: a `\r` written as JSON's `\\r` would pass a look at the
    // raw body, and still reach the server.)
    let sent: serde_json::Value = serde_json::from_slice(auth.body()).unwrap();
    assert_eq!(sent.pointer("/Body/AuthRequest/account/_content").and_then(serde_json::Value::as_str), Some("adaX: y"));
    assert!(crate::auth::request("http://zimbra.example.org", "ada", &Credentials::password(PASSWORD)).is_err());
    assert!(crate::fetch::request(URL, &token, "1&zauthtoken=x").is_err());
}

#[test]
fn the_servers_tags_come_down_as_categories_with_their_colours() {
    let server = StandIn::new();
    {
        let mut s = server.state.borrow_mut();
        s.tags.insert("CraftiCraft".into(), "#F58EE1".into());
        s.tags.insert("Plain".into(), String::new());
    }
    let all = whole(&run(&server, &request(""), PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    let pink = all.categories.iter().find(|c| c.name == "CraftiCraft").unwrap();
    assert_eq!(pink.color, mailcraft_model::Rgb(0xF5, 0x8E, 0xE1));
    // A tag the server's `tn` made has no colour of its own: grey here.
    assert_eq!(all.categories.iter().find(|c| c.name == "Plain").map(|c| c.color), Some(mailcraft_model::GREY_CATEGORY));
}

#[test]
fn a_second_step_asks_for_the_code_and_then_trusts_this_computer() {
    let server = StandIn::new();
    server.state.borrow_mut().two_factor = true;
    server.deliver(2, "Behind two factors", "");
    // The password alone: the run asks for the code, and nothing of the mailbox was read.
    let (pieces, trust) = run_with(&server, &request(""), &Credentials::password(PASSWORD));
    let last = pieces.last().unwrap();
    assert!(last.code_needed && !last.auth_refused && !last.whole && last.listing.is_none());
    assert!(last.errors[0].contains("authenticator app") && trust.token.is_none());
    // A wrong code is turned down as wanting the code again.
    let wrong = Credentials { code: Some(Secret::new("000000")), ..Credentials::password(PASSWORD) };
    assert!(run_with(&server, &request(""), &wrong).0.last().unwrap().code_needed);
    // The right one signs in, and the server trusts this computer from now on.
    let typed = Credentials { code: Some(Secret::new(CODE)), ..Credentials::password(PASSWORD) };
    let (pieces, trust) = run_with(&server, &request(""), &typed);
    assert!(whole(&pieces).whole);
    assert_eq!((trust.token.as_ref().map(Secret::expose), trust.device.as_str()), (Some(TRUSTED), DEVICE));
    // The next run goes with the trusted-device token instead of a code.
    let trusted = Credentials { trusted: Some((Secret::new(TRUSTED), DEVICE.into())), ..Credentials::password(PASSWORD) };
    let (pieces, _) = run_with(&server, &request(""), &trusted);
    assert!(whole(&pieces).whole);
    // Neither the code nor the trusted token reaches a piece.
    assert!(!format!("{pieces:?}").contains(TRUSTED) && !format!("{pieces:?}").contains(CODE));
}

#[test]
fn a_code_the_credentials_carry_still_goes_through_the_pending_step() {
    let server = StandIn::new();
    {
        let mut s = server.state.borrow_mut();
        s.two_factor = true;
        s.pending_first = true;
    }
    server.deliver(2, "Behind two factors", "");
    // The first AuthRequest carries the code already, but this server answers it with the second
    // step's pending token anyway: the next request carries that token and the code, no password
    // (the stand-in refuses a password there), and a good sign-in delivers the trust to keep.
    let typed = Credentials { code: Some(Secret::new(CODE)), ..Credentials::password(PASSWORD) };
    let (pieces, trust) = run_with(&server, &request(""), &typed);
    assert!(whole(&pieces).whole);
    assert_eq!((trust.token.as_ref().map(Secret::expose), trust.device.as_str()), (Some(TRUSTED), DEVICE));
    assert_eq!(server.state.borrow().log.iter().filter(|l| *l == "AuthRequest").count(), 2);
    // A second answer that wants the code again is `code_needed`, as the first one's is.
    let wrong = Credentials { code: Some(Secret::new("000000")), ..Credentials::password(PASSWORD) };
    let last = run_with(&server, &request(""), &wrong).0.last().unwrap().clone();
    assert!(last.code_needed && !last.auth_refused && !last.whole, "{last:?}");
}

#[test]
fn a_fetch_refused_at_sign_in_is_marked_but_an_unreachable_server_is_not() {
    let fetch = || ZimbraFetchRequest { account: 3, email: USER.into(), url: URL.into(), ids: vec!["1".into()], ..Default::default() };
    // A password turned down: marked, so the fetch waits for the owner's next Send/Receive.
    let server = StandIn::new();
    let got = block_on(fetch_messages(&server, &fetch(), &Credentials::password("not it"), &AtomicBool::new(false), &mut |_, _| {})).unwrap();
    assert!(got.auth_refused && !got.offline && got.fetched.is_empty(), "{got:?}");
    // A server that wants the second step's code is marked the same.
    server.state.borrow_mut().two_factor = true;
    let got = block_on(fetch_messages(&server, &fetch(), &Credentials::password(PASSWORD), &AtomicBool::new(false), &mut |_, _| {})).unwrap();
    assert!(got.auth_refused && !got.offline, "{got:?}");
    // A server that can't be reached stays retryable: not refused, and `offline` as before.
    let broken =
        FailsAt { server: StandIn::new(), operation: "AuthRequest", failure: InjectedFailure::Transport(crate::http::TransportError::Unreachable) };
    let got = block_on(fetch_messages(&broken, &fetch(), &Credentials::password(PASSWORD), &AtomicBool::new(false), &mut |_, _| {})).unwrap();
    assert!(!got.auth_refused && got.offline, "{got:?}");
}

#[test]
fn a_server_that_answers_the_same_page_for_ever_is_cut_off() {
    // `more` every time but the cursor it was asked from back again: no page goes on from there,
    // so the run fails the read rather than asking the same page for ever.
    let server = StandIn::new();
    server.deliver(2, "One", "");
    server.stuck.set(true);
    let all = whole(&run_with(&server, &request(""), &Credentials::password(PASSWORD)).0);
    assert!(!all.whole && !all.errors.is_empty() && all.token.is_empty());
}

#[test]
fn a_probe_asks_an_auth_request_and_reads_the_refusal_as_zimbras() {
    // The request: an AuthRequest to the host's SOAP address, with nothing to sign in with.
    let request = probe::request("mail.example.org.").unwrap();
    assert_eq!(request.url(), "https://mail.example.org/service/soap/AuthRequest");
    assert_eq!(request.method(), Method::Post);
    assert!(request.max_response_bytes() <= 16 * 1024);
    // A name that is no DNS name is never asked.
    for bad in ["", "bad host", "-dash.example.org", "under_score.example.org", &"a".repeat(254)] {
        assert!(probe::request(bad).is_none(), "{bad}");
    }
    // A Zimbra server's answer to an AuthRequest without a sign-in is a fault in its own
    // envelope: the refusal itself is the fingerprint.
    let fault = HttpResponse::new(500, br#"{"Body":{"Fault":{"Detail":{"Error":{"Code":"service.INVALID_REQUEST"}}}}}"#.to_vec());
    assert!(probe::is_zimbra(&fault));
    // What another server answers is never taken for one.
    for (status, body) in [
        (404, b"<html>not found</html>".as_slice()),
        (200, b"{}".as_slice()),
        (200, br#"{"Body":{}}"#.as_slice()),
        (500, br#"{"Body":{"Fault":"text"}}"#.as_slice()),
        (200, b"".as_slice()),
    ] {
        assert!(!probe::is_zimbra(&HttpResponse::new(status, body.to_vec())), "{status}");
    }
}

#[test]
fn a_folder_mounted_from_another_mailbox_is_read_whole_and_refreshed_on_every_run() {
    let server = StandIn::new();
    server.deliver(2, "Own", "");
    let mount = server.mount(1, "Shared", "team@example.org");
    let shared = server.deliver_shared(&mount, "Shared mail", "u");

    // A first read: the mount is a folder of the listing, read under its qualified id.
    let pieces = run(&server, &request(""), PASSWORD);
    let all = whole(&pieces);
    assert_eq!(all.errors, Vec::<String>::new());
    assert!(all.whole);
    let listing = all.listing.clone().unwrap();
    assert!(listing.folders.iter().any(|f| f.id == mount && f.name == "Shared" && f.parent.is_empty() && !f.well_known));
    let mount_pages: Vec<_> = all.pages.iter().filter(|p| p.folder == mount).collect();
    assert!(mount_pages.first().is_some_and(|p| p.afresh) && mount_pages.last().is_some_and(|p| p.last));
    let m = &mount_pages.first().unwrap().messages[0];
    assert_eq!((m.server.id.as_str(), m.server.folder.as_str(), m.subject.as_str()), (shared.as_str(), mount.as_str(), "Shared mail"));

    // A tokened run: the delta is the mailbox's own items' alone — the mount is read whole again.
    let pieces = run(&server, &request(&all.token), PASSWORD);
    let second = whole(&pieces);
    assert_eq!(second.errors, Vec::<String>::new());
    assert!(second.whole);
    assert!(second.pages.iter().any(|p| p.folder == mount && p.messages.iter().any(|m| m.server.id == shared)));

    // And fetched whole by its qualified id.
    let fetch = ZimbraFetchRequest { account: 3, email: USER.into(), url: URL.into(), ids: vec![shared.clone()], ..Default::default() };
    let got = block_on(fetch_messages(&server, &fetch, &Credentials::password(PASSWORD), &AtomicBool::new(false), &mut |_, _| {})).unwrap();
    assert_eq!(got.fetched.len(), 1);
    assert!(String::from_utf8_lossy(&got.fetched[0].mime).contains("Subject: Shared mail"));

    // The mailbox it is shared from gone, its read faults: the run still ends whole, and the
    // folder is simply left as it was — nothing of it is emitted, nothing of it removed — but
    // the failed read is said, not silent.
    server.break_mount(&mount);
    let pieces = run(&server, &request(&all.token), PASSWORD);
    let third = whole(&pieces);
    assert_eq!(third.errors, ["the shared folder Shared couldn't be read".to_string()]);
    assert!(third.whole);
    assert!(!third.pages.iter().any(|p| p.folder == mount));

    // A server that takes only the mountpoint's own local id in `inid:` is read under that one —
    // the pages still go out under the qualified id the items' `l` names.
    if let Some(m) = server.state.borrow_mut().mounts.get_mut(&mount) {
        (m.broken, m.qualified_inid) = (false, false);
    }
    let pieces = run(&server, &request(&all.token), PASSWORD);
    let fourth = whole(&pieces);
    assert_eq!(fourth.errors, Vec::<String>::new());
    assert!(fourth.whole);
    assert!(fourth.pages.iter().any(|p| p.folder == mount && p.messages.iter().any(|m| m.server.id == shared)));
}

/// A server whose answer of one operation is replaced before it is read: `operation` names the
/// SOAP answer (`SearchResponse`, `SyncResponse`, `GetFolderResponse`); for the folder listing the
/// first folder's children take the replacement, for the others the `m` list.
struct Altered {
    server: StandIn,
    operation: &'static str,
    replacement: serde_json::Value,
}

impl crate::http::HttpExchange for Altered {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let response = self.server.exchange(request).await?;
        let mut body: serde_json::Value = serde_json::from_slice(response.body()).unwrap_or_default();
        if let Some(answer) = body.pointer_mut(&format!("/Body/{}", self.operation)) {
            if self.operation == "GetFolderResponse" {
                answer["folder"][0]["folder"] = self.replacement.clone();
            } else {
                answer["m"] = self.replacement.clone();
            }
        }
        Ok(crate::http::HttpResponse::new(response.status(), body.to_string().into_bytes()))
    }
}

#[derive(Clone, Copy)]
enum InjectedFailure {
    Unreadable,
    Fault(&'static str),
    Busy,
    Transport(crate::http::TransportError),
}

impl InjectedFailure {
    fn error(self) -> crate::Error {
        match self {
            Self::Unreadable => crate::Error::Unreadable,
            Self::Fault(code) => crate::error::from_code(code),
            Self::Busy => crate::Error::Busy(120),
            Self::Transport(error) => crate::Error::Transport(error),
        }
    }
}

struct FailsAt {
    server: StandIn,
    operation: &'static str,
    failure: InjectedFailure,
}

impl FailsAt {
    /// Whether the request asks for the operation the failure is injected into.
    fn hits(&self, request: &crate::http::HttpRequest) -> bool {
        let body: serde_json::Value = serde_json::from_slice(request.body()).unwrap_or_default();
        let asks = |operation| body.get("Body").and_then(serde_json::Value::as_object).is_some_and(|b| b.contains_key(operation));
        asks(self.operation) || (self.operation == "MIME" && request.method() == crate::http::Method::Get)
    }

    /// The failure's answer, as [`crate::http::HttpExchange::exchange`] returns it.
    fn fail(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        match self.failure {
            InjectedFailure::Unreadable => Ok(crate::http::HttpResponse::new(200, b"synthetic-private-marker".to_vec())),
            InjectedFailure::Fault(code) => {
                let fault = serde_json::json!({"Body":{"Fault":{"Reason":{"Text":"synthetic-private-marker"},"Detail":{"Error":{"Code":code}}}}});
                let status = if request.method() == crate::http::Method::Get { 401 } else { 500 };
                Ok(crate::http::HttpResponse::new(status, fault.to_string().into_bytes()))
            }
            InjectedFailure::Busy => Ok(crate::http::HttpResponse::new(503, Vec::new()).with_field("Retry-After", "120")),
            InjectedFailure::Transport(error) => Err(error),
        }
    }
}

impl crate::http::HttpExchange for FailsAt {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let body: serde_json::Value = serde_json::from_slice(request.body()).unwrap_or_default();
        let asks = |operation| body.get("Body").and_then(serde_json::Value::as_object).is_some_and(|b| b.contains_key(operation));
        if self.operation == "GetMsgRequest" && asks("SearchRequest") {
            return Ok(crate::http::HttpResponse::new(200, br#"{"Body":{"SearchResponse":{"m":[]}}}"#.to_vec()));
        }
        if self.hits(request) {
            return self.fail(request);
        }
        self.server.exchange(request).await
    }
}

/// `FailsAt`, but only the `nth` request of the operation is failed; the ones before it pass.
struct FailsAfter {
    inner: FailsAt,
    nth: usize,
    seen: std::cell::Cell<usize>,
}

impl crate::http::HttpExchange for FailsAfter {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        if self.inner.hits(request) {
            self.seen.set(self.seen.get() + 1);
            if self.seen.get() == self.nth {
                return self.inner.fail(request);
            }
        }
        self.inner.server.exchange(request).await
    }
}

#[test]
fn failed_sync_operations_keep_safe_phase_context_and_control_flags() {
    use crate::http::TransportError;
    for (operation, phase) in [
        ("AuthRequest", "signing in"),
        ("GetFolderRequest", "listing folders"),
        ("SyncRequest", "reading mailbox changes"),
        ("SearchRequest", "reading message headers"),
        ("GetMsgRequest", "checking a message"),
    ] {
        for fresh in [true, false] {
            for failure in [
                InjectedFailure::Unreadable,
                InjectedFailure::Fault("service.PERM_DENIED"),
                InjectedFailure::Fault("service.AUTH_EXPIRED"),
                InjectedFailure::Fault("account.TWO_FACTOR_AUTH_REQUIRED"),
                InjectedFailure::Busy,
                InjectedFailure::Transport(TransportError::Unreachable),
                InjectedFailure::Transport(TransportError::Aborted),
            ] {
                let server = StandIn::new();
                let token = whole(&run(&server, &request(""), PASSWORD)).token;
                server.deliver(2, "Private subject", "");
                let broken = FailsAt { server, operation, failure };
                let from = if fresh && operation != "GetMsgRequest" { "" } else { &token };
                let all = whole(&collect(&broken, from));
                assert!(!all.whole && all.token.is_empty() && all.resume.is_none(), "{operation}");
                assert_eq!(all.from, from);
                assert!(all.pages.is_empty(), "{operation}");
                let cancelled = matches!(failure, InjectedFailure::Transport(TransportError::Aborted));
                assert_eq!(all.stopped, cancelled, "{operation}");
                assert_eq!(all.auth_refused, matches!(failure, InjectedFailure::Fault("service.AUTH_EXPIRED")));
                assert_eq!(all.code_needed, matches!(failure, InjectedFailure::Fault("account.TWO_FACTOR_AUTH_REQUIRED")));
                assert_eq!(all.busy_for, matches!(failure, InjectedFailure::Busy).then_some(120));
                if cancelled {
                    assert!(all.errors.is_empty());
                } else {
                    assert_eq!(all.errors.len(), 1);
                    let error = &all.errors[0];
                    assert!(error.contains(phase), "{operation}: {error}");
                    assert!(error.ends_with(&format!(": {}", failure.error())), "{operation}: {error}");
                    for private in ["synthetic-private-marker", "Private subject", PASSWORD, TOKEN, USER, URL] {
                        assert!(!error.contains(private), "{operation}");
                    }
                }
            }
        }
    }
}

#[test]
fn failed_full_fetches_keep_phase_offline_backoff_and_size_handling() {
    use crate::http::TransportError;
    for (operation, phase) in [("AuthRequest", "signing in"), ("MIME", "downloading message bodies")] {
        for failure in [
            InjectedFailure::Fault("service.AUTH_EXPIRED"),
            InjectedFailure::Busy,
            InjectedFailure::Transport(TransportError::TimedOut),
            InjectedFailure::Transport(TransportError::Aborted),
            InjectedFailure::Transport(TransportError::BodyTooLarge),
        ] {
            let server = StandIn::new();
            let id = server.deliver(2, "Private subject", "").to_string();
            let request = ZimbraFetchRequest { account: 3, email: USER.into(), url: URL.into(), ids: vec![id.clone()], ..Default::default() };
            let broken = FailsAt { server, operation, failure };
            let got = block_on(fetch_messages(&broken, &request, &Credentials::password(PASSWORD), &AtomicBool::new(false), &mut |_, _| {})).unwrap();
            assert!(got.fetched.is_empty() && got.missing.is_empty());
            assert_eq!(got.offline, matches!(failure, InjectedFailure::Transport(TransportError::TimedOut)));
            assert_eq!(got.busy_for, matches!(failure, InjectedFailure::Busy).then_some(120));
            // A sign-in the server turns down costs it its standing; the same refusal on a body
            // download is a retryable failure of the fetch alone and marks nothing.
            assert_eq!(got.auth_refused, operation == "AuthRequest" && matches!(failure, InjectedFailure::Fault("service.AUTH_EXPIRED")));
            let too_large = operation == "MIME" && matches!(failure, InjectedFailure::Transport(TransportError::BodyTooLarge));
            if too_large {
                assert_eq!(got.too_large.as_slice(), std::slice::from_ref(&id));
                assert_eq!(got.failed, [id]);
            } else {
                assert!(got.too_large.is_empty() && got.failed.is_empty());
            }
            if too_large || matches!(failure, InjectedFailure::Transport(TransportError::Aborted)) {
                assert!(got.errors.is_empty());
            } else {
                assert_eq!(got.errors.len(), 1);
                assert!(got.errors[0].contains(phase));
                assert!(got.errors[0].ends_with(&format!(": {}", failure.error())));
                for private in ["synthetic-private-marker", "Private subject", PASSWORD, TOKEN, USER, URL] {
                    assert!(!got.errors[0].contains(private));
                }
            }
        }
    }
}

fn collect(server: &impl crate::http::HttpExchange, token: &str) -> Vec<ZimbraMailResult> {
    collect_request(server, &request(token))
}

fn collect_request(server: &impl crate::http::HttpExchange, req: &ZimbraMailRequest) -> Vec<ZimbraMailResult> {
    let mut pieces = Vec::new();
    block_on(sync_mail(server, req, &Credentials::password(PASSWORD), &AtomicBool::new(false), &mut |_, _| {}, &mut |p| pieces.push(p))).unwrap();
    pieces
}

#[test]
fn a_page_of_no_list_shape_completes_no_fresh_sweep() {
    // `m` as a string where the page's messages belong: nothing of the folder may come out read.
    let server = StandIn::new();
    server.deliver(2, "Still on server", "");
    let broken = Altered { server, operation: "SearchResponse", replacement: serde_json::json!("unreadable") };
    let pieces = collect(&broken, "");
    assert!(pieces.iter().all(|piece| piece.pages.iter().all(|page| page.folder != "2")));
    let all = whole(&pieces);
    assert!(!all.whole);
    assert!(all.token.is_empty(), "{all:?}");
}

#[test]
fn a_delta_of_no_list_shape_moves_no_token() {
    // `m` as a string where the page's changes belong: nothing may move past them.
    let server = StandIn::new();
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    server.deliver(2, "Arrived after the token", "");
    let broken = Altered { server, operation: "SyncResponse", replacement: serde_json::json!("unreadable") };
    let all = whole(&collect(&broken, &token));
    assert!(all.token.is_empty(), "{all:?}");
}

#[test]
fn folder_children_of_no_list_shape_make_no_complete_listing() {
    // A folder's `folder` field as a string: the tree is only half-read, and an empty listing it
    // emits may never be the complete one a sweep is trusted with.
    let server = StandIn::new();
    server.deliver(2, "Still on server", "");
    let broken = Altered { server, operation: "GetFolderResponse", replacement: serde_json::json!("unreadable") };
    let pieces = collect(&broken, "");
    assert!(!pieces.iter().any(|p| p.listing.as_ref().is_some_and(|l| l.complete)), "an unreadable tree passed for a complete listing");
}

#[test]
fn an_invalid_deleted_id_becomes_no_others_id() {
    // A NUL inside a deleted id: taken out it would name another message — the raw id is checked,
    // and the answer refused.
    let response = crate::http::HttpResponse::new(
        200,
        serde_json::json!({"Body":{"SyncResponse":{"token":"42","deleted":[{"m":[{"ids":"3\u{0000}00"}]}]}}}).to_string().into_bytes(),
    );
    assert!(crate::delta::answer(&response, false).is_err());
}

#[test]
fn a_page_cursor_sends_the_documents_sort_val() {
    let request = crate::items::folder_page(URL, &Secret::new("token"), "2", Some(("300", 1_700_000_000_000))).unwrap();
    let body: serde_json::Value = serde_json::from_slice(request.body()).unwrap_or_default();
    assert_eq!(body.pointer("/Body/SearchRequest/cursor/sortVal"), Some(&serde_json::json!("1700000000000")));
}

#[test]
fn a_page_cursor_reads_the_hits_sort_field() {
    // `sf`, not `d`, is what a `sortVal` continues from: a hit with `sf` and no `d` still carries
    // a cursor.
    let response = crate::http::HttpResponse::new(
        200,
        serde_json::json!({"Body":{"SearchResponse":{"more":true,"m":[{"id":"300","l":"2","sf":"1700000000000"}]}}}).to_string().into_bytes(),
    );
    assert_eq!(crate::items::answer(&response).ok().and_then(|p| p.cursor), Some(("300".into(), 1_700_000_000_000)));
}

#[test]
fn a_resume_survives_the_cursor_items_deletion() {
    let server = StandIn::new();
    // More than the test page cap: the run stops with a cursor to go on from.
    for n in 0..1_100 {
        server.deliver(2, &format!("Message {n}"), "");
    }
    let first = whole(&run(&server, &request(""), PASSWORD));
    assert_eq!(first.errors, Vec::<String>::new());
    let resume = first.resume.clone().unwrap_or_default();
    let stopped = resume.iter().find(|e| !e.cursor.is_empty()).unwrap();
    // The item the cursor names is deleted in webmail between the two runs: Zimbra goes on from
    // the cursor's sort value, and so does the stand-in — the folder's tail is still read.
    server.delete(stopped.cursor.parse::<u32>().unwrap());
    let mut again = request(&first.token);
    again.resume = resume;
    let second = whole(&run(&server, &again, PASSWORD));
    assert_eq!(second.errors, Vec::<String>::new());
    assert_eq!(second.resume, Some(Vec::new()));
    let read: usize = second.pages.iter().filter(|p| p.folder == "2").map(|p| p.messages.len()).sum();
    assert_eq!(read, 100);
}

#[test]
fn search_hits_cannot_escape_the_requested_folder_or_id_chunk() {
    for token in ["", "0"] {
        let server = StandIn::new();
        server.deliver(2, "Requested", "");
        let broken = Altered { server, operation: "SearchResponse", replacement: serde_json::json!([{"id":"9999","l":"5","sf":"1700000000000"}]) };
        let pieces = collect(&broken, token);
        let all = whole(&pieces);
        assert!(!all.errors.is_empty(), "{token}: {all:?}");
        assert!(all.token.is_empty());
        assert!(all.pages.is_empty());
    }
}

#[test]
fn oversized_category_display_text_does_not_wedge_a_sync_page() {
    for name in ["x".repeat(16 * 1024 + 1), "界".repeat(8 * 1024)] {
        let server = StandIn::new();
        let id = server.deliver(2, "Categorized", "");
        server.change(id, |item| item.tags = vec![name.clone(), "Kept".into()]);
        let pieces = collect(&server, "");
        assert!(pieces.iter().all(|piece| piece.check().is_ok()));
        assert!(pieces.iter().flat_map(|piece| &piece.pages).flat_map(|page| &page.messages).all(|message| {
            let categories = &message.server.categories;
            categories.len() == 2
                && categories.first().is_some_and(|category| name.starts_with(category) && category.len() <= 16 * 1024)
                && categories.get(1).is_some_and(|category| category == "Kept")
        }));
        let all = whole(&pieces);
        assert_eq!(all.pages.iter().map(|page| page.messages.len()).sum::<usize>(), 1);
        assert!(all.whole && all.errors.is_empty() && !all.token.is_empty());
    }
}

#[test]
fn a_capped_delta_keeps_progress_without_claiming_completion() {
    let server = StandIn::new();
    for n in 0..1600 {
        server.deliver(2, &format!("Message {n}"), "");
    }
    let first = whole(&run(&server, &request("0"), PASSWORD));
    assert!(first.errors.is_empty());
    assert!(!first.whole);
    assert!(!first.token.is_empty());
    assert_eq!(first.pages.iter().map(|p| p.messages.len()).sum::<usize>(), 1500);
    let second = whole(&run(&server, &request(&first.token), PASSWORD));
    assert!(second.whole && second.errors.is_empty());
    assert_eq!(second.pages.iter().map(|p| p.messages.len()).sum::<usize>(), 100);
}

#[test]
fn typed_non_mail_deletions_are_validated_but_not_removed_as_mail() {
    for kind in ["task", "w", "doc"] {
        for ids in ["301", "invalid"] {
            let response = crate::http::HttpResponse::new(
                200,
                serde_json::json!({"Body":{"SyncResponse":{
                    "token":"42", "deleted":[{kind:[{"ids":ids}]}]
                }}})
                .to_string()
                .into_bytes(),
            );
            let result = crate::delta::answer(&response, false);
            if ids == "301" {
                assert!(result.unwrap().deleted.is_empty());
            } else {
                assert!(result.is_err());
            }
        }
    }
}

#[test]
fn deletion_only_pages_obey_their_limit_and_preserve_tombstones() {
    let server = StandIn::new();
    let ids: Vec<_> = (0..1100).map(|_| server.deliver(2, "Gone", "")).collect();
    let token = server.state.borrow().change.to_string();
    for id in &ids {
        server.delete(*id);
    }
    let all = whole(&run(&server, &request(&token), PASSWORD));
    assert!(all.errors.is_empty() && all.whole, "{all:?}");
    assert_eq!(all.pages.len(), 2);
    let removed: std::collections::HashSet<_> = all.pages.iter().flat_map(|p| p.removed.iter().cloned()).collect();
    assert_eq!(removed, ids.iter().map(u32::to_string).collect());
}

#[test]
fn resumed_folders_are_checked_against_the_latest_complete_listing() {
    let server = StandIn::new();
    let old = server.add_folder(2, "Old");
    let moved = server.deliver(2, "Moved", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    let new = server.add_folder_later(2, "New");
    server.during.borrow_mut().clear();
    server.during.borrow_mut().push(Box::new(move |state| {
        state.folders.remove(&old);
        state.folders.insert(new, (2, "New".into(), "message".into()));
    }));
    server.change(moved, |item| item.folder = new);
    let mut request = request(&token);
    let old_id = old.to_string();
    request.resume.push(mailcraft_model::sync::ZimbraResume { folder: old_id.clone(), cursor: String::new(), sort: 0 });
    let all = whole(&run(&server, &request, PASSWORD));
    assert!(all.errors.is_empty() && all.whole);
    assert!(all.pages.iter().all(|page| page.folder != old_id));
    assert!(all.resume.unwrap().is_empty());
}

struct DeltaPatch {
    server: StandIn,
    more: bool,
}

impl crate::http::HttpExchange for DeltaPatch {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        let response = self.server.exchange(request).await?;
        let mut body: serde_json::Value = serde_json::from_slice(response.body()).unwrap();
        if let Some(answer) = body.pointer_mut("/Body/SyncResponse") {
            answer["token"] = serde_json::json!("42");
            answer["more"] = serde_json::json!(self.more);
        }
        Ok(crate::http::HttpResponse::new(response.status(), body.to_string().into_bytes()))
    }
}

#[test]
fn a_delta_must_advance_only_when_it_claims_more() {
    for more in [false, true] {
        let server = DeltaPatch { server: StandIn::new(), more };
        let all = whole(&collect(&server, "42"));
        if more {
            assert!(!all.errors.is_empty() && all.token.is_empty() && all.pages.is_empty());
        } else {
            assert!(all.errors.is_empty() && all.whole);
            assert_eq!(all.token, "42");
        }
        assert_eq!(server.server.state.borrow().log.iter().filter(|op| *op == "SyncRequest").count(), 1);
    }
}

#[test]
fn mime_batches_check_the_prospective_total_and_keep_unread_ids_retryable() {
    for size in [24 * 1024 * 1024, 32 * 1024 * 1024] {
        let server = StandIn::new();
        let ids: Vec<_> = (0..3)
            .map(|_| {
                let id = server.deliver(2, "Large", "");
                server.change(id, |item| item.mime = "x".repeat(size));
                id.to_string()
            })
            .collect();
        let request = ZimbraFetchRequest { account: 3, email: USER.into(), url: URL.into(), ids: ids.clone(), ..Default::default() };
        let result = block_on(fetch_messages(&server, &request, &Credentials::password(PASSWORD), &AtomicBool::new(false), &mut |_, _| {})).unwrap();
        assert!(result.errors.is_empty() && result.failed.is_empty() && result.too_large.is_empty());
        assert_eq!(result.fetched.len(), 2);
        assert_eq!(result.fetched.iter().map(|message| message.mime.len()).sum::<usize>(), 2 * size);
        assert!(result.fetched.iter().all(|message| message.id != ids[2]));
        // What the batch left for later comes whole when it is asked for again.
        let request = ZimbraFetchRequest { ids: vec![ids[2].clone()], ..request };
        let later = block_on(fetch_messages(&server, &request, &Credentials::password(PASSWORD), &AtomicBool::new(false), &mut |_, _| {})).unwrap();
        assert!(later.errors.is_empty() && later.failed.is_empty());
        assert_eq!(later.fetched.iter().map(|message| (message.id.as_str(), message.mime.len())).collect::<Vec<_>>(), [(ids[2].as_str(), size)]);
    }
}

#[test]
fn a_by_id_answer_that_names_a_message_twice_is_refused() {
    // Each copy would be a message of the page, or a removal of it: a page past what is taken in,
    // from an answer that named one message.
    let server = StandIn::new();
    let id = server.deliver(2, "Once", "");
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    server.change(id, |m| m.flags = "u".into());
    let twice = |body: &mut serde_json::Value| {
        if let Some(messages) = body.pointer_mut("/Body/SearchResponse/m").and_then(serde_json::Value::as_array_mut)
            && let Some(first) = messages.first().cloned()
        {
            messages.push(first);
        }
    };
    let all = whole(&collect(&Edited { server, edit: Box::new(twice) }, &token));
    assert!(!all.errors.is_empty() && all.token.is_empty() && !all.whole && all.pages.is_empty());
}

#[test]
fn a_folder_read_that_comes_back_to_an_earlier_page_is_cut_off() {
    // `more` every time, and after a second cursor the first one again: followed, the read would
    // go round until the page cap and start round again on every run after.
    let server = StandIn::new();
    server.deliver(2, "One", "");
    let asked = std::cell::Cell::new(0u32);
    let round = move |body: &mut serde_json::Value| {
        let Some(answer) = body.pointer_mut("/Body/SearchResponse") else { return };
        // (The Inbox's first page, and the two asked for after it.)
        let inbox = answer["m"].as_array().and_then(|m| m.first()).is_some_and(|m| m["l"] == "2");
        if !(inbox || (1..3).contains(&asked.get())) {
            return;
        }
        let (id, sort) = if asked.get().is_multiple_of(2) { ("301", 2000) } else { ("302", 1000) };
        asked.set(asked.get() + 1);
        answer["m"] = serde_json::json!([{"id": id, "l": "2", "d": sort, "sf": sort.to_string()}]);
        answer["more"] = serde_json::json!(true);
    };
    let pieces = collect(&Edited { server, edit: Box::new(round) }, "");
    let all = whole(&pieces);
    assert!(!all.errors.is_empty() && all.token.is_empty() && !all.whole);
    assert_eq!(all.pages.iter().filter(|p| p.folder == "2").count(), 2);
}

#[test]
fn a_listed_message_says_whether_it_has_attachments() {
    // The server's flags answer it either way (#575: `Some`, so a row doesn't go by its parts).
    let listed = |flags: &str| {
        crate::items::message(&serde_json::json!({"id": "300", "l": "2", "d": 1_700_000_000_000u64, "su": "Hello", "f": flags}))
            .unwrap()
            .has_attachments
    };
    assert_eq!((listed("a"), listed("us")), (Some(true), Some(false)));
}

#[test]
fn resumed_folders_stop_at_the_first_that_reaches_the_cap_again() {
    // #2428: the run's cap holds for resumed folders too: once one stops again, the rest are
    // handed on as they were, not each read up to the cap in the same run.
    let server = StandIn::new();
    let projects = server.add_folder(2, "Projects");
    for n in 0..1_100 {
        server.deliver(2, &format!("Inbox {n}"), "");
        server.deliver(projects, &format!("Projects {n}"), "");
    }
    let token = whole(&run(&server, &request(""), PASSWORD)).token;
    let mut req = request(&token);
    req.resume = vec![
        mailcraft_model::sync::ZimbraResume { folder: "2".into(), ..Default::default() },
        mailcraft_model::sync::ZimbraResume { folder: projects.to_string(), ..Default::default() },
    ];
    let all = whole(&run(&server, &req, PASSWORD));
    assert_eq!(all.errors, Vec::<String>::new());
    assert!(!all.whole);
    assert!(!all.pages.iter().any(|p| p.folder == projects.to_string()));
    let resume = all.resume.unwrap();
    assert_eq!(resume.iter().map(|e| e.folder.as_str()).collect::<Vec<_>>(), ["2", projects.to_string().as_str()]);
    assert!(!resume[0].cursor.is_empty() && resume[1].cursor.is_empty());
}

/// #2428: a delta's messages go out in pieces each within the bytes one holds, in order, and none
/// is left out; a page with none is one piece still.
#[test]
fn a_deltas_messages_are_split_by_bytes_in_order() {
    use mailcraft_model::sync::{GraphMessage, MAX_ZIMBRA_PIECE_BYTES, zimbra_message_bytes};
    let message = |n: usize| {
        let mut m = GraphMessage::default();
        m.server.id = n.to_string();
        m.to = vec![mailcraft_model::Address { name: "n".repeat(8 * 1024), email: "e".repeat(8 * 1024) }; 1000];
        m
    };
    let parts = crate::run::by_bytes((0..10).map(message).collect());
    assert!(parts.len() > 1, "{}", parts.len());
    assert!(parts.iter().all(|part| part.iter().map(zimbra_message_bytes).sum::<usize>() <= MAX_ZIMBRA_PIECE_BYTES));
    let ids: Vec<String> = parts.iter().flatten().map(|m| m.server.id.clone()).collect();
    assert_eq!(ids, (0..10).map(|n| n.to_string()).collect::<Vec<_>>());
    assert_eq!(crate::run::by_bytes(Vec::new()).len(), 1);
}

/// What each request's body and Cookie field were, in order (a test reads back the secrets it
/// sent; nothing else does).
struct Shown {
    server: StandIn,
    shown: std::cell::RefCell<Vec<(String, Option<String>)>>,
}

impl crate::http::HttpExchange for Shown {
    async fn exchange(&self, request: &crate::http::HttpRequest) -> Result<crate::http::HttpResponse, crate::http::TransportError> {
        self.shown.borrow_mut().push((String::from_utf8_lossy(request.body()).into_owned(), request.field("Cookie").map(str::to_string)));
        self.server.exchange(request).await
    }
}

/// A sign-in that carries a trusted device: the password, the token and the device id.
fn trusted() -> Credentials {
    Credentials { password: Secret::new(PASSWORD), trusted: Some((Secret::new(TRUSTED), DEVICE.into())), ..Credentials::default() }
}

#[test]
fn a_rolled_trusted_token_keeps_the_device_it_signed_in_with() {
    // The server answers a sign-in that used the stored trusted device with the next token and
    // no device id: the token then belongs to the device it signed in with, not an empty one.
    let server = StandIn::new();
    server.state.borrow_mut().two_factor = true;
    server.state.borrow_mut().rolls_trust = true;
    let (_, trust) = run_with(&server, &request(""), &trusted());
    assert_eq!(trust.token.as_ref().map(|token| token.expose()), Some(ROLLED));
    assert_eq!(trust.device, DEVICE);
}

#[test]
fn a_trusted_token_with_no_device_is_not_kept_at_all() {
    // The sign-in went with no device to roll the token onto: a device-less token can't stand
    // in for one again, so it is dropped.
    let server = StandIn::new();
    server.state.borrow_mut().rolls_trust = true;
    let (_, trust) = run_with(&server, &request(""), &Credentials::password(PASSWORD));
    assert!(trust.token.is_none() && trust.device.is_empty());
}

#[test]
fn a_trusted_device_is_given_back_and_no_longer_stands_in_for_a_code() {
    let server = Shown { server: StandIn::new(), shown: std::cell::RefCell::new(Vec::new()) };
    server.server.state.borrow_mut().two_factor = true;
    let done = block_on(revoke_trust(&server, URL, "", USER, &trusted(), &AtomicBool::new(false))).unwrap();
    assert_eq!(done, Ok(()));
    assert_eq!(server.server.state.borrow().log, ["AuthRequest", "RevokeTrustedDeviceRequest"]);
    // The revoke request carries the trusted token as the element and as the one cookie a SOAP
    // request may have — no password, and the sign-in token never a cookie.
    let shown = server.shown.borrow();
    assert_eq!(shown.len(), 2);
    let (body, cookie) = &shown[1];
    assert!(body.contains(TRUSTED) && body.contains("\"trustedToken\"") && !body.contains("\"password\""), "{body}");
    let want = format!("ZM_TRUST_TOKEN={TRUSTED}");
    assert_eq!(cookie.as_deref(), Some(want.as_str()));
    assert!(!cookie.as_deref().unwrap_or_default().contains("ZM_AUTH_TOKEN") && shown[0].1.is_none());
    drop(shown);
    // A sign-in after it finds no trust: the code is wanted again.
    let (pieces, _) = run_with(&server.server, &request("0"), &trusted());
    assert!(whole(&pieces).code_needed && !whole(&pieces).auth_refused);
}

#[test]
fn giving_back_without_a_trusted_device_sends_nothing() {
    let server = StandIn::new();
    let done = block_on(revoke_trust(&server, URL, "", USER, &Credentials::password(PASSWORD), &AtomicBool::new(false))).unwrap();
    assert_eq!(done, Ok(()));
    assert!(server.state.borrow().log.is_empty());
}

#[test]
fn a_refused_password_gives_nothing_back() {
    let server = StandIn::new();
    server.state.borrow_mut().two_factor = true;
    let credentials =
        Credentials { password: Secret::new("not-the-password"), trusted: Some((Secret::new(TRUSTED), DEVICE.into())), ..Credentials::default() };
    let done = block_on(revoke_trust(&server, URL, "", USER, &credentials, &AtomicBool::new(false))).unwrap();
    assert_eq!(done, Err(crate::RevokeFailed { phase: "signing in", error: crate::Error::AuthRefused }));
    assert_eq!(server.state.borrow().log, ["AuthRequest"]);
}

#[test]
fn a_rolled_trusted_token_keeps_the_device_it_signed_in_with() {
    // The server answers a sign-in that used the stored trusted device with the next token and
    // no device id: the token then belongs to the device it signed in with, not an empty one.
    let server = StandIn::new();
    server.state.borrow_mut().two_factor = true;
    server.state.borrow_mut().rolls_trust = true;
    let (_, trust) = run_with(&server, &request(""), &trusted());
    assert_eq!(trust.token.as_ref().map(|token| token.expose()), Some(ROLLED));
    assert_eq!(trust.device, DEVICE);
}

#[test]
fn a_trusted_token_with_no_device_is_not_kept_at_all() {
    // The sign-in went with no device to roll the token onto: a device-less token can't stand
    // in for one again, so it is dropped.
    let server = StandIn::new();
    server.state.borrow_mut().rolls_trust = true;
    let (_, trust) = run_with(&server, &request(""), &Credentials::password(PASSWORD));
    assert!(trust.token.is_none() && trust.device.is_empty());
}

#[test]
fn a_broken_answer_to_giving_back_the_trust_is_an_error_not_a_crash() {
    for failure in [
        InjectedFailure::Unreadable,
        InjectedFailure::Fault("service.FAILURE"),
        InjectedFailure::Busy,
        InjectedFailure::Transport(crate::http::TransportError::BodyTooLarge),
    ] {
        let server = FailsAt { server: StandIn::new(), operation: "RevokeTrustedDeviceRequest", failure };
        server.server.state.borrow_mut().two_factor = true;
        let done = block_on(revoke_trust(&server, URL, "", USER, &trusted(), &AtomicBool::new(false))).unwrap();
        assert!(done.is_err(), "{}", failure.error());
        assert_eq!(done.unwrap_err().phase, "giving back the trusted device");
    }
}
