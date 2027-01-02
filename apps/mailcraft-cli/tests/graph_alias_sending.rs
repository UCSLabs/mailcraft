// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Every way a Microsoft 365 account sends (`sendMail`, a draft made for the send, a draft saved
//! before, one that asks for a delivery receipt) with every way it ends (sent, refused, the answer
//! lost, MailCraft closed in the middle), from end to end against the strict Graph stand-in
//! (#2576, #3075, #3076). Whatever happens: a message goes once unless its owner sends it again,
//! none is lost, a draft somebody changed is never taken away, no draft a send made is shown as
//! one of the owner's, and the From shown is the one the server was asked to send from. Nothing
//! here leaves this machine; every message is invented.
#![cfg(not(target_arch = "wasm32"))]

mod graph_rig;

use std::sync::atomic::AtomicBool;

use graph_rig::Rig;
use mailcraft_engine::cmd::graph_mail::graph_mail_request_noted;
use mailcraft_engine::cmd::graph_send::{hold_unanswered, mark_sending};
use mailcraft_model::{FolderKind, Message};
use mailcraft_net::graph::standin::TOKEN;
use serde_json::json;

const ALIAS: &str = "sales@example.org";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// From the account's own address, never saved.
    SendMail,
    /// From an alias, never saved.
    Stamped,
    /// From an alias, saved as a draft first.
    Saved,
    /// From the account's own address, asking for a delivery receipt, never saved.
    Receipt,
}

const ROUTES: [Route; 4] = [Route::SendMail, Route::Stamped, Route::Saved, Route::Receipt];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    Sent,
    /// Refused for good; `stuck`: and the draft made for it couldn't be taken away at once.
    Refused {
        stuck: bool,
    },
    /// It went, and the answer was lost.
    Lost,
    /// MailCraft was closed before the answer: it went, or it didn't.
    Closed {
        went: bool,
    },
}

const ENDINGS: [Ending; 6] = [
    Ending::Sent,
    Ending::Refused { stuck: false },
    Ending::Refused { stuck: true },
    Ending::Lost,
    Ending::Closed { went: true },
    Ending::Closed { went: false },
];

impl Rig {
    fn sender(address: &str) -> Rig {
        let mut rig = Rig::new(address);
        rig.server.state().owner = address.into();
        rig.run();
        rig.aliases(json!([{"email": ALIAS, "displayName": "Sales"}]));
        rig
    }

    fn aliases(&mut self, list: serde_json::Value) {
        self.s.run("account.setSenderAddresses", &json!({"id": self.account, "addresses": list})).unwrap();
    }

    /// A message queued to go by `route`.
    fn queue(&mut self, route: Route) {
        let from = if matches!(route, Route::Stamped | Route::Saved) { ALIAS } else { "" };
        let new = json!({"account": self.account, "from": from, "to": "kit@example.net", "subject": "Quote", "body": "As written."});
        self.s.run("mail.new", &new).unwrap();
        if route == Route::Receipt {
            self.s.run("compose.deliveryReceipt", &json!({"value": true})).unwrap();
        }
        if route == Route::Saved {
            self.s.run("compose.saveDraft", &json!({})).unwrap();
            self.run();
        }
        self.s.run("compose.send", &json!({})).unwrap();
    }

    fn held(&self, kind: FolderKind) -> Vec<Message> {
        self.s.mailbox.messages_in(self.folder(kind)).map(|m| m.as_ref().clone()).collect()
    }

    /// A run whose answer never comes: MailCraft is closed once it is asked, and opened again.
    fn closed_in_the_middle(&mut self) {
        let request = graph_mail_request_noted(&mut self.s, self.account).unwrap();
        let ids: Vec<_> = request.sends.iter().map(|s| s.message).collect();
        mark_sending(&mut self.s.mailbox, self.account, &ids);
        {
            let _routed = self.server.route();
            mailcraft_net::graph::sync_mail(TOKEN, &request, &AtomicBool::new(false), &mut |_| {});
        }
        hold_unanswered(&mut self.s.mailbox, self.account, Default::default(), &mut Vec::new());
    }

    /// Play `ending` for what waits in the Outbox, which goes by `route`.
    fn end(&mut self, route: Route, ending: Ending) {
        let send = if route == Route::SendMail { "POST /v1.0/me/sendMail" } else { "POST /v1.0/me/messages/*/send" };
        match ending {
            Ending::Sent | Ending::Closed { went: true } => {}
            Ending::Refused { stuck } => {
                self.server.state().fail_next.push((send.into(), 403, "ErrorSendAsDenied".into()));
                if stuck {
                    self.server.state().fail_next.push(("DELETE".into(), 503, "x".into()));
                }
            }
            Ending::Lost => self.server.state().lose_next.push(send.into()),
            Ending::Closed { went: false } => self.server.state().fail_next.push((send.into(), 500, "x".into())),
        }
        if matches!(ending, Ending::Closed { .. }) {
            self.closed_in_the_middle();
        } else {
            self.run();
        }
        self.server.state().fail_next.clear();
    }

    fn sent_count(&self) -> usize {
        self.server.state().sent.len()
    }

    /// The bodies of the drafts the server has in Drafts.
    fn drafts_there(&self) -> Vec<String> {
        let state = self.server.state();
        let drafts = state.well_known("drafts");
        state.mailbox.messages.values().filter(|m| m.folder == drafts && m.draft).map(|m| m.text()).collect()
    }

    /// Every message here that went, or waits to, is shown from `from`, and the server sent from it.
    fn shown_from(&self, from: &str, of: &str) {
        for m in self.held(FolderKind::Outbox).iter().chain(&self.held(FolderKind::Sent)) {
            assert_eq!(m.from.email, from, "{of}");
        }
        assert!(self.server.state().sent.iter().all(|s| s.from == from), "{of}: {:?}", self.server.state().sent);
    }
}

#[test]
fn every_way_to_send_and_every_ending_sends_once_and_leaves_nothing_behind() {
    for route in ROUTES {
        for ending in ENDINGS {
            for own_message_ids in [false, true] {
                let of = format!("{route:?} {ending:?}, the server's own Message-IDs: {own_message_ids}");
                let address = "ada.every@example.org";
                let mut rig = Rig::sender(address);
                rig.server.state().mailbox.own_message_ids = own_message_ids;
                rig.queue(route);
                rig.end(route, ending);
                let went = usize::from(matches!(ending, Ending::Sent | Ending::Lost | Ending::Closed { went: true }));
                // (What nobody here knows the id of comes down as the draft it is, until the owner
                // sends the message again.)
                let unknown = ending == Ending::Closed { went: false } && matches!(route, Route::Stamped | Route::Receipt);
                for run in 0..3 {
                    assert_eq!(rig.sent_count(), went, "{of}, run {run}");
                    let (waits, filed) = (rig.held(FolderKind::Outbox).len(), rig.held(FolderKind::Sent).len());
                    if route == Route::Saved && went == 1 {
                        // (Sent under the id it had, it is known for the one that went once listed.)
                        assert_eq!(waits + filed, 1, "{of}, run {run}");
                    } else {
                        assert_eq!(waits, usize::from(ending != Ending::Sent), "{of}, run {run}");
                    }
                    assert!(unknown || rig.held(FolderKind::Drafts).is_empty(), "{of}, run {run}: a draft the owner never wrote");
                    rig.run();
                }
                let from = if matches!(route, Route::Stamped | Route::Saved) { ALIAS } else { address };
                rig.shown_from(from, &of);
                // (After a lost answer no run takes one away by itself: none is left as it went.)
                if route != Route::Saved && !unknown {
                    assert!(rig.drafts_there().is_empty(), "{of}");
                }
                assert_eq!(rig.held(FolderKind::Sent).len(), went, "{of}");
                // The owner sends it again: once more, and nothing of any try stays.
                let Some(held) = rig.held(FolderKind::Outbox).first().cloned() else { continue };
                assert!(!held.held.is_empty(), "{of}");
                assert_eq!(
                    held.held.starts_with("It may have been sent"),
                    matches!(ending, Ending::Lost | Ending::Closed { .. }),
                    "{of}: {}",
                    held.held
                );
                rig.s.run("mail.sendAgain", &json!({"id": held.id})).unwrap();
                rig.run();
                let said = rig.s.sync_status.clone();
                rig.run();
                // (Where the server can say that the first try went, it isn't sent twice.)
                let known = went == 1 && matches!(route, Route::Stamped | Route::Receipt);
                assert_eq!(rig.sent_count(), if known { 1 } else { went + 1 }, "{of}, sent again");
                assert_eq!(rig.held(FolderKind::Sent).len(), rig.sent_count(), "{of}, sent again");
                assert!(!known || said.contains("had been sent already"), "{of}: {said}");
                assert!(rig.held(FolderKind::Outbox).is_empty(), "{of}, sent again");
                assert!(rig.drafts_there().is_empty() && rig.held(FolderKind::Drafts).is_empty(), "{of}, sent again");
                rig.shown_from(from, &of);
            }
        }
    }
}

/// The draft of a refused send couldn't be taken away, and the owner changes it in another program:
/// it comes down as the draft it is now, and stays on the server and here whatever is done with the
/// message held, which goes once.
#[test]
fn a_draft_changed_elsewhere_after_a_refusal_is_the_owners_and_stays() {
    for route in [Route::Stamped, Route::Receipt] {
        for own_message_ids in [false, true] {
            for went in [None, Some(false)] {
                let of = format!("{route:?}, the server's own Message-IDs: {own_message_ids}, closed: {went:?}");
                let mut rig = Rig::sender("ada.changed@example.org");
                rig.server.state().mailbox.own_message_ids = own_message_ids;
                rig.queue(route);
                rig.end(route, went.map_or(Ending::Refused { stuck: true }, |went| Ending::Closed { went }));
                let drafts = rig.server.state().well_known("drafts");
                let id = rig.server.state().mailbox.messages.values().find(|m| m.folder == drafts).map(|m| m.id.clone()).expect("left there");
                rig.server.state().mailbox.update(&id, |m| {
                    m.body = "Changed on the phone.".into();
                    m.modified = Some(m.received + 600);
                });
                rig.run();
                assert_eq!(rig.held(FolderKind::Drafts).len(), 1, "{of}: it is shown");
                let held = rig.held(FolderKind::Outbox)[0].id;
                rig.s.run("mail.sendAgain", &json!({"id": held})).unwrap();
                rig.run();
                rig.run();
                assert_eq!(rig.sent_count(), 1, "{of}");
                assert!(rig.held(FolderKind::Outbox).is_empty(), "{of}");
                assert_eq!(rig.drafts_there(), ["Changed on the phone."], "{of}");
                assert_eq!(rig.held(FolderKind::Drafts).len(), 1, "{of}");
            }
        }
    }
}

/// The alias is taken off the account while the message waits: whichever way it goes, it goes from
/// the account's own address, and says so in the Outbox and in Sent Items.
#[test]
fn a_message_whose_alias_was_taken_off_goes_from_the_own_address_by_every_way() {
    for (route, receipt) in [(Route::Stamped, false), (Route::Stamped, true), (Route::Saved, false)] {
        for refused in [false, true] {
            let of = format!("{route:?}, receipt: {receipt}, refused first: {refused}");
            let address = "ada.taken-off@example.org";
            let mut rig = Rig::sender(address);
            rig.queue(route);
            let id = rig.held(FolderKind::Outbox)[0].id;
            rig.s.mailbox.message_mut(id).unwrap().delivery_receipt = receipt;
            if refused {
                rig.end(route, Ending::Refused { stuck: true });
            }
            rig.aliases(json!([]));
            if refused {
                rig.s.run("mail.sendAgain", &json!({"id": id})).unwrap();
            }
            rig.run();
            rig.run();
            assert_eq!(rig.sent_count(), 1, "{of}");
            rig.shown_from(address, &of);
            assert_eq!(rig.held(FolderKind::Sent).len(), 1, "{of}");
            let mime = rig.server.state().sent[0].mime.clone();
            assert!(!String::from_utf8_lossy(&mime).contains(ALIAS), "{of}");
            assert!(rig.drafts_there().is_empty() && rig.held(FolderKind::Drafts).is_empty(), "{of}");
        }
    }
}

/// What a message refused for its address says can be done: open it, give it another From, and send
/// it. And the status bar names the address.
#[test]
fn a_message_refused_for_its_address_says_so_and_can_be_given_another() {
    for route in [Route::Stamped, Route::Saved] {
        let address = "ada.refused@example.org";
        let mut rig = Rig::sender(address);
        rig.queue(route);
        rig.end(route, Ending::Refused { stuck: false });
        let held = rig.held(FolderKind::Outbox)[0].clone();
        assert!(held.held.contains(&format!("doesn't allow this account to send as {ALIAS}")) && held.held.contains("another address in From"));
        assert!(rig.s.sync_status.contains(ALIAS), "{}", rig.s.sync_status);
        rig.s.run("mail.editDraft", &json!({"id": held.id})).unwrap();
        rig.s.run("compose.set", &json!({"from": ""})).unwrap();
        rig.s.run("compose.send", &json!({})).unwrap();
        rig.run();
        rig.run();
        assert_eq!(rig.sent_count(), 1, "{route:?}");
        rig.shown_from(address, &format!("{route:?}"));
        assert!(rig.drafts_there().is_empty() && rig.held(FolderKind::Drafts).is_empty() && rig.held(FolderKind::Outbox).is_empty(), "{route:?}");
    }
}

/// A saved draft opened, changed and given an alias Microsoft refuses, then taken back from the
/// Outbox, and touched on the phone: what was written here is never lost to what the phone changed.
/// Both are kept, and once it has an address Microsoft takes, it goes up.
#[test]
fn what_was_written_before_a_refused_address_survives_a_change_elsewhere() {
    for phone in ["before the next run", "after it", "never"] {
        for plain_save in [false, true] {
            let of = format!("phone: {phone}, only saved: {plain_save}");
            let mut rig = Rig::sender("ada.back@example.org");
            let new = json!({"account": rig.account, "to": "kit@example.net", "subject": "Quote", "body": "First words."});
            rig.s.run("mail.new", &new).unwrap();
            rig.s.run("compose.saveDraft", &json!({})).unwrap();
            rig.s.run("compose.close", &json!({})).unwrap();
            rig.run();
            let id = rig.held(FolderKind::Drafts)[0].id;
            rig.s.run("mail.editDraft", &json!({"id": id})).unwrap();
            rig.s.run("compose.set", &json!({"from": ALIAS, "body": "First words, and more."})).unwrap();
            let denied = || ("PATCH".to_string(), 403, "ErrorSendAsDenied".to_string());
            rig.server.state().fail_next.push(denied());
            if plain_save {
                rig.s.run("compose.saveDraft", &json!({})).unwrap();
                rig.s.run("compose.close", &json!({})).unwrap();
                rig.run();
            } else {
                rig.s.run("compose.send", &json!({})).unwrap();
                rig.run();
                let held = rig.held(FolderKind::Outbox)[0].id;
                rig.s.run("mail.cancelSend", &json!({"id": held})).unwrap();
            }
            let touch = |rig: &Rig| {
                let there = rig.server.state().mailbox.messages.values().next().map(|m| m.id.clone()).unwrap();
                rig.server.state().mailbox.update(&there, |m| m.subject = "Quote, from the phone".into());
            };
            if phone == "before the next run" {
                touch(&rig);
            }
            rig.server.state().fail_next.push(denied());
            rig.run();
            if phone == "after it" {
                touch(&rig);
            }
            rig.run();
            rig.server.state().fail_next.clear();
            rig.run();
            let drafts = rig.held(FolderKind::Drafts);
            assert!(drafts.iter().any(|m| m.text().contains("and more")), "{of}: {drafts:?}");
            assert_eq!(drafts.len(), if phone == "never" { 1 } else { 2 }, "{of}");
            // Given an address that is taken, it goes up.
            let mine = drafts.iter().find(|m| m.text().contains("and more")).unwrap().id;
            rig.s.run("mail.editDraft", &json!({"id": mine})).unwrap();
            rig.s.run("compose.set", &json!({"from": ""})).unwrap();
            rig.s.run("compose.saveDraft", &json!({})).unwrap();
            rig.run();
            assert!(rig.drafts_there().iter().any(|body| body.contains("and more")), "{of}: {:?}", rig.drafts_there());
        }
    }
}
