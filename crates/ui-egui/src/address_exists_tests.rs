// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An address of the organisation that its address list doesn't have: the list's server is asked
//! whether anybody has it before the recipient suggestions leave it out, by itself, once a day,
//! and never for what is typed.
//!
//! The host is a stand-in that answers as told; the people and addresses are invented.

use std::sync::Mutex;
use std::sync::mpsc::Sender;

use mailcraft_engine::Session;
use mailcraft_engine::cmd::compose::suggest_beside;
use mailcraft_model::{Address, FolderKind, Mailbox, Message};

use super::*;
use crate::Services;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;
const HOUR: f64 = 3600.0 * 1000.0;

/// What each question was about.
type Asked = Arc<Mutex<Vec<Vec<String>>>>;
/// The answers of questions held back.
type Kept = Arc<Mutex<Vec<Sender<EwsResolveResult>>>>;

struct Rig {
    app: MailApp,
    account: Id,
    asked: Asked,
    kept: Kept,
}

/// A window with one Exchange server account whose list has Ada and the owner and has come, and whose
/// owner wrote to the addresses of `sent`. Its server answers a question with what `answer` makes of
/// it, or not yet (`None`).
fn rig(sent: &[&str], answer: impl Fn(&[String]) -> Option<EwsResolveResult> + 'static) -> Rig {
    let mut app = MailApp::new(Session::at(Mailbox::with_local_account("", ""), NOW, 0), Services::default());
    app.autosave = false;
    let account = json!({"email": "me@example.org", "kind": "exchange", "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}});
    let account = app.execute("account.add", account).unwrap()["id"].as_u64().unwrap();
    app.passwords.insert(account, "an invented password".into());
    let (asked, kept) = (Asked::default(), Kept::default());
    let (log, keep) = (asked.clone(), kept.clone());
    app.services.ews_resolve = Some(Box::new(move |job| {
        let (tx, rx) = std::sync::mpsc::channel();
        if job.request.address_list {
            let person = |email: &str| Arc::new(DirectoryPerson { name: "Somebody".into(), email: email.into(), ..Default::default() });
            let people = vec![person("ada@example.org"), person("me@example.org")];
            let list = EwsAddressList { name: "Address list".into(), sequence: 3, people, more: false, own_addresses: None };
            tx.send(EwsResolveResult { address_list: Some(list), ..Default::default() }).unwrap();
            return rx;
        }
        assert!(job.request.texts.is_empty(), "no name is looked up");
        log.lock().unwrap().push(job.request.exist.clone());
        match answer(&job.request.exist) {
            Some(result) => tx.send(result).unwrap(),
            None => keep.lock().unwrap().push(tx),
        }
        rx
    }));
    let mut rig = Rig { app, account, asked, kept };
    for to in sent {
        rig.wrote_to(to);
    }
    let begun = std::time::Instant::now();
    while rig.app.address_lists.iter().all(|l| l.named.is_none()) {
        assert!(begun.elapsed().as_secs() < 10, "the list is laid out");
        std::thread::sleep(std::time::Duration::from_millis(2));
        rig.poll();
    }
    rig.poll();
    rig
}

impl Rig {
    fn wrote_to(&mut self, email: &str) {
        let folder = self.app.session.mailbox.folder_of_kind(self.account, FolderKind::Sent).unwrap();
        let m = Message { account: self.account, folder, to: vec![Address::new("", email)], date: NOW - 3 * 86_400, ..Default::default() };
        self.app.session.mailbox.add_message(m).unwrap();
        self.app.session.mailbox_changed();
    }

    fn poll(&mut self) {
        let ctx = egui::Context::default();
        for _ in 0..3 {
            self.app.poll_address_book(&ctx);
        }
    }

    /// Whether `email` is suggested by the list as the recipient lines have it now.
    fn offered(&mut self, email: &str) -> bool {
        let ctx = egui::Context::default();
        self.app.poll_address_book(&ctx);
        suggest_beside(&self.app.session, email, 6, &lists(&ctx).held).iter().any(|x| x.email == email)
    }

    fn asked(&self) -> Vec<Vec<String>> {
        self.asked.lock().unwrap().clone()
    }

    /// `ms` go by since the last question and its answers.
    fn later(&mut self, ms: f64) {
        let existing = &mut self.app.address_lists[0].existing;
        existing.at_ms = existing.at_ms.map(|at| at - ms);
        existing.answers.values_mut().for_each(|(_, at)| *at -= ms);
        self.poll();
    }
}

fn says(exist: &[&str]) -> Option<EwsResolveResult> {
    Some(EwsResolveResult { exist: exist.iter().map(|e| (*e).to_string()).collect(), ..Default::default() })
}

fn fails(auth_refused: bool) -> Option<EwsResolveResult> {
    Some(EwsResolveResult { error: Some("the server is busy; try again in a moment".into()), auth_refused, ..Default::default() })
}

const HIDDEN: &str = "alerts@example.org";
const GONE: &str = "alan@example.org";

#[test]
fn an_address_missing_from_the_list_stays_when_its_server_says_somebody_has_it() {
    let mut rig = rig(&[HIDDEN, GONE, "ada@example.org", "zoe@elsewhere.example"], |_| says(&[HIDDEN]));
    assert_eq!(rig.asked(), [[GONE, HIDDEN]], "once, and only about those that aren't in it");
    assert!(rig.offered(HIDDEN) && !rig.offered(GONE));
    assert!(rig.offered("ada@example.org") && rig.offered("zoe@elsewhere.example"));
    assert!(rig.app.dialog.is_none() && rig.app.status_msg.is_none());
}

/// A suggestion isn't held up: until the answer has come the address is offered.
#[test]
fn an_address_stays_until_the_server_has_answered() {
    let mut rig = rig(&[GONE], |_| None);
    assert!(rig.offered(GONE));
    let answer = rig.kept.lock().unwrap().remove(0);
    answer.send(says(&[]).unwrap()).unwrap();
    assert!(!rig.offered(GONE));
    assert_eq!(rig.asked().len(), 1, "and what is typed asked nothing");
}

/// Where the server can't say, nobody is left out; it is asked again an hour later.
#[test]
fn an_address_stays_while_its_server_cant_say() {
    let mut busy = rig(&[GONE, HIDDEN], |_| fails(false));
    assert!(busy.offered(GONE) && busy.offered(HIDDEN));
    busy.later(HOUR - 1000.0);
    assert_eq!(busy.asked().len(), 1, "not at once");
    busy.later(2000.0);
    assert_eq!(busy.asked().len(), 2);
    // What it had said by then counts.
    let mut half = rig(&[GONE, HIDDEN], |_| Some(EwsResolveResult { error: Some(String::new()), ..says(&[HIDDEN])? }));
    assert!(half.offered(GONE) && half.offered(HIDDEN));
    // That nobody has one counts too: only the other is asked about again.
    let mut some = rig(&[GONE, HIDDEN], |_| Some(EwsResolveResult { nobodys: vec![GONE.into()], ..fails(false)? }));
    assert!(!some.offered(GONE) && some.offered(HIDDEN));
    some.later(HOUR);
    assert_eq!(some.asked(), [vec![GONE, HIDDEN], vec![HIDDEN]]);
    // Working offline: nothing is asked.
    let mut offline = rig(&[], |_| says(&[]));
    offline.wrote_to(GONE);
    offline.app.execute("sync.offline", json!({"value": true})).unwrap();
    assert!(offline.app.offline());
    offline.later(2.0 * HOUR);
    assert!(offline.offered(GONE) && offline.asked().is_empty());
}

/// How soon the window of `rig` is drawn again by itself, in seconds.
fn wakes(rig: &Rig) -> f64 {
    let ctx = egui::Context::default();
    let mut delay = std::time::Duration::ZERO;
    for _ in 0..3 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| rig.app.wake_for_lists(ui.ctx()));
        out.textures_delta.clear();
        delay = out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    }
    delay.as_secs_f64()
}

/// A window nothing goes on in is drawn again when the hour after a failure is over.
#[test]
fn a_question_that_failed_wakes_the_window_an_hour_later() {
    let mut busy = rig(&[GONE], |_| fails(false));
    busy.poll();
    assert!((3000.0..3700.0).contains(&wakes(&busy)), "{}", wakes(&busy));
    // Not where the password was turned down: another one typed draws it.
    let mut refused = rig(&[GONE], |_| fails(true));
    refused.poll();
    assert!(wakes(&refused) > 7200.0, "{}", wakes(&refused));
}

/// A new list doesn't shorten the wait after a failure.
#[test]
fn a_new_list_does_not_bring_a_question_that_failed_back_early() {
    let mut rig = rig(&[GONE], |_| fails(false));
    assert_eq!(rig.asked().len(), 1);
    let version = rig.app.address_lists[0].version;
    rig.app.address_lists[0].at_ms -= 25.0 * HOUR;
    rig.poll();
    assert_ne!(rig.app.address_lists[0].version, version, "another list came");
    let begun = std::time::Instant::now();
    while rig.app.address_lists[0].laying.is_some() {
        assert!(begun.elapsed().as_secs() < 10, "it is laid out");
        std::thread::sleep(std::time::Duration::from_millis(2));
        rig.poll();
    }
    rig.poll();
    assert_eq!(rig.asked().len(), 1);
    rig.later(HOUR);
    assert_eq!(rig.asked().len(), 2);
}

/// While a list is laid out the window looks again soon: nothing else draws it when that is done.
#[test]
fn a_list_being_laid_out_wakes_the_window_soon() {
    let mut rig = rig(&[], |_| None);
    assert!(wakes(&rig) > 1.0, "{}", wakes(&rig));
    let (still, laying) = std::sync::mpsc::channel();
    rig.app.address_lists[0].laying = Some(laying);
    assert!(wakes(&rig) < 1.0, "{}", wakes(&rig));
    drop(still);
}

/// More addresses than a day's questions hold: those never answered go before those answered yesterday.
#[test]
fn addresses_never_answered_are_asked_about_first() {
    let missing: Vec<String> = (0..MAX_ASKED_EXISTING + 2).map(|n| format!("a{n}@example.org")).collect();
    let answers = missing[..MAX_ASKED_EXISTING].iter().map(|a| (a.clone(), (false, 0.0))).collect();
    let ask = to_ask(&missing, &answers, REFRESH_MS);
    assert_eq!(ask.len(), MAX_ASKED_EXISTING);
    assert_eq!((ask[..2].to_vec(), &ask[2]), (missing[MAX_ASKED_EXISTING..].to_vec(), &missing[0]));
    assert_eq!(to_ask(&missing, &answers, REFRESH_MS - 1.0), missing[MAX_ASKED_EXISTING..], "today's answers hold");
}

/// What a server said holds, either way, while it can't say, however long that is.
#[test]
fn what_a_server_said_before_it_could_not_say_still_holds() {
    let first = std::cell::Cell::new(true);
    let mut rig = rig(&[HIDDEN, GONE], move |_| if first.replace(false) { says(&[HIDDEN]) } else { fails(false) });
    for asked in [2, 3] {
        rig.later(25.0 * HOUR);
        assert_eq!(rig.asked().len(), asked);
        assert!(rig.offered(HIDDEN) && !rig.offered(GONE));
    }
}

/// The suggestions turned off from going by the list: nobody is left out and nothing is asked, also
/// with the list held because the Address Book was opened; what a question under way still brings is
/// dropped. Turned on again, it is asked anew.
#[test]
fn turned_off_nobody_is_left_out_and_nothing_is_asked() {
    let suggests = |rig: &mut Rig, on: bool| {
        rig.app.execute("file.options", json!({"suggestFromAddressList": on})).unwrap();
        rig.poll();
    };
    let mut rig = rig(&[GONE], |_| None);
    rig.app.run("people.addressBook", json!({})).unwrap();
    rig.poll();
    rig.app.run("view.mail", json!({})).unwrap();
    suggests(&mut rig, false);
    assert!(rig.app.address_list(rig.account).is_some(), "the Address Book's stays");
    let late = rig.kept.lock().unwrap().remove(0);
    assert!(late.send(says(&[]).unwrap()).is_err(), "nobody waits for it");
    assert!(rig.offered(GONE) && !rig.offered("ada@example.org"));
    rig.later(25.0 * HOUR);
    assert_eq!(rig.asked().len(), 1);
    suggests(&mut rig, true);
    assert_eq!(rig.asked().len(), 2);
    let answer = rig.kept.lock().unwrap().remove(0);
    answer.send(says(&[]).unwrap()).unwrap();
    assert!(!rig.offered(GONE) && rig.offered("ada@example.org"));
}

/// An address that is in the next list and gone from the one after isn't asked about twice in a day.
#[test]
fn an_address_that_was_in_a_list_meanwhile_is_not_asked_about_again() {
    let mut rig = rig(&[GONE], |_| says(&[]));
    let sent: Vec<Id> = rig.app.session.mailbox.messages.keys().copied().collect();
    let sent: Vec<_> = sent.into_iter().filter_map(|id| rig.app.session.mailbox.messages.remove(&id)).collect();
    rig.app.session.mailbox_changed();
    rig.later(HOUR);
    for m in sent {
        rig.app.session.mailbox.messages.insert(m.id, m);
    }
    rig.app.session.mailbox_changed();
    rig.later(HOUR);
    assert_eq!(rig.asked().len(), 1);
    assert!(!rig.offered(GONE));
}

/// A password turned down for the question isn't sent again by itself, for another or for the list;
/// nor is one turned down for the list sent for a question.
#[test]
fn a_password_turned_down_is_not_sent_again_for_a_question() {
    let mut rig = rig(&[GONE], |_| fails(true));
    rig.app.address_lists[0].confirmed_ms -= 3.0 * HOUR;
    rig.later(2.0 * HOUR);
    assert_eq!(rig.asked().len(), 1);
    assert_eq!(rig.app.passwords.len(), 1, "and it is kept");
    assert!(!rig.app.ews_refused.contains(&rig.account) && rig.app.dialog.is_none());
    let tried = rig.app.address_lists[0].at_ms;
    rig.app.address_lists[0].at_ms -= 25.0 * HOUR;
    rig.poll();
    assert_eq!(rig.app.address_lists[0].at_ms, tried - 25.0 * HOUR, "the list isn't asked for with it");
    // Another one typed: both go.
    rig.app.passwords.insert(rig.account, "another invented password".into());
    rig.poll();
    assert!(rig.app.address_lists[0].at_ms > tried);
    // (The question waits for the list that came, which is laid out on a thread of its own.)
    rig.later(2.0 * HOUR);
    let begun = std::time::Instant::now();
    while rig.asked().len() < 2 {
        assert!(begun.elapsed().as_secs() < 10, "the question goes too");
        std::thread::sleep(std::time::Duration::from_millis(2));
        rig.poll();
    }
}

#[test]
fn an_answer_is_remembered_for_a_day() {
    let mut rig = rig(&[HIDDEN], |_| says(&[HIDDEN]));
    rig.later(23.0 * HOUR);
    assert_eq!(rig.asked().len(), 1);
    // A new one is asked about by itself, and stays meanwhile.
    rig.wrote_to(GONE);
    assert!(rig.offered(GONE));
    rig.later(0.5 * HOUR);
    assert_eq!(rig.asked().len(), 1, "the mail is looked over once an hour");
    rig.later(0.5 * HOUR);
    assert_eq!(rig.asked()[1..], [vec![GONE.to_string(), HIDDEN.to_string()]], "a day old by now, the first is asked about too");
    assert!(rig.offered(HIDDEN) && !rig.offered(GONE));
}

/// However many there are, one question is about no more than the host takes; the rest stay until
/// they are asked about, with the next.
#[test]
fn a_question_is_about_so_many_addresses_and_no_more() {
    let many: Vec<String> = (0..MAX_ASKED_EXISTING + 20).map(|n| format!("gone{n}@example.org")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let mut rig = rig(&many, |_| says(&[]));
    let left = |rig: &Rig| many.iter().filter(|a| !rig.app.address_lists[0].existing.said.asked.contains(**a)).count();
    assert_eq!(rig.asked().iter().map(Vec::len).collect::<Vec<_>>(), [MAX_ASKED_EXISTING]);
    assert_eq!(left(&rig), 20, "nothing is said of the rest yet, so that nobody is left out");
    rig.later(HOUR);
    assert_eq!(rig.asked().iter().map(Vec::len).collect::<Vec<_>>(), [MAX_ASKED_EXISTING, 20]);
    assert_eq!(left(&rig), 0);
}
