// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's two lists on the default account's server: which server is asked, when, and what the
//! window does with the answer. The host is one that merges in memory. The names are invented.

use std::sync::{Arc, Mutex};

use mailcraft_engine::Session;
use mailcraft_model::DavDownload;
use serde_json::{Value, json};

use super::*;
use crate::{DavDone, DavJob, Services};

const NOW: i64 = 1_791_993_600;
const HOME: &str = "https://dav.example.org";
const OTHER: &str = "https://dav.example.net";

/// The servers' files, by origin, and what was asked of them.
#[derive(Clone, Default)]
struct Host {
    files: Arc<Mutex<HashMap<String, OwnRecord>>>,
    /// Origin, who signs in, and the origins a password came for.
    asked: Arc<Mutex<Vec<(String, String, Vec<String>)>>>,
    problem: Arc<Mutex<Problem>>,
    /// The answers wait until the test lets them go.
    held: Arc<Mutex<Option<Vec<Box<dyn FnOnce() + Send>>>>>,
    /// The calendars' server refuses the password.
    refuses: Arc<Mutex<bool>>,
}

impl Host {
    fn services(&self) -> Services {
        let (host, dav) = (self.clone(), self.clone());
        Services {
            dav: Some(Box::new(move |job: DavJob| {
                let (send, receive) = std::sync::mpsc::channel();
                let origins: Vec<String> = job.passwords.keys().cloned().collect();
                let refuses = *dav.refuses.lock().unwrap();
                let _ = send.send(DavDone {
                    download: DavDownload {
                        account: job.ask.account,
                        email: job.ask.email.clone(),
                        server: job.ask.server.clone(),
                        generation: job.ask.generation,
                        contacts: job.ask.contacts,
                        signed_in: if refuses { Vec::new() } else { origins.clone() },
                        refused: if refuses { origins } else { Vec::new() },
                        problem: if refuses { mailcraft_model::DavProblem::WrongPassword } else { Default::default() },
                        ..Default::default()
                    },
                });
                receive
            })),
            own_record: Some(Box::new(move |job: OwnRecordJob| {
                assert!(!format!("{job:?}").contains("mail"));
                let (send, receive) = std::sync::mpsc::channel();
                let origin = mailcraft_model::origin_of(&job.ask.homes[0]).unwrap();
                host.asked.lock().unwrap().push((origin.clone(), job.ask.username.clone(), job.passwords.keys().cloned().collect()));
                let (files, problem) = (host.files.clone(), *host.problem.lock().unwrap());
                let answer = move || {
                    let mut files = files.lock().unwrap();
                    let record = (problem == Problem::None).then(|| {
                        let both = job.ask.record.merge(files.get(&origin).unwrap_or(&OwnRecord::default()));
                        files.insert(origin, both.clone());
                        both
                    });
                    let _ = send.send(OwnRecordDone { record, problem, wait: 0 });
                };
                match &mut *host.held.lock().unwrap() {
                    Some(held) => held.push(Box::new(answer)),
                    None => answer(),
                }
                receive
            })),
            ..Services::default()
        }
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }

    fn file(&self, origin: &str) -> Value {
        serde_json::to_value(self.files.lock().unwrap().get(origin).cloned().unwrap_or_default()).unwrap()
    }
}

/// A window whose default account has its calendars at [`HOME`].
fn window(host: &Host) -> (MailApp, Id) {
    let session = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    let mut a = MailApp::new(session, host.services());
    a.autosave = false;
    a.session.switch_dav(None);
    let id = add(&mut a, "ada@example.org", HOME);
    a.execute("account.setDefault", json!({"id": id})).unwrap();
    (a, id)
}

fn add(a: &mut MailApp, email: &str, origin: &str) -> Id {
    let server = json!({"email": email, "incoming": {"host": "imap.example.org"}, "outgoing": {"host": "smtp.example.org"}});
    let id = a.execute("account.add", server).unwrap()["id"].as_u64().unwrap();
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [format!("{origin}/dav/cal/{email}/")]})).unwrap();
    a.passwords.insert(id, "mail".into());
    answer(a, id, Some(true));
    id
}

/// What the owner says of sending changes to the account's calendar server.
fn answer(a: &mut MailApp, id: Id, yes: Option<bool>) {
    a.session.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().send_calendars = yes;
}

/// The calendars and the lists have their turns.
fn turn(a: &mut MailApp) {
    for _ in 0..6 {
        a.dav.next = 0.0;
        a.dav_tick();
    }
    a.own_record.next = 0.0;
    a.own_record_tick();
    a.own_record_tick();
}

fn word(a: &mut MailApp, word: &str) {
    a.execute("ui.dictionary.add", json!({"word": word})).unwrap();
}

fn kept_on(a: &mut MailApp) -> Value {
    a.execute("ui.dictionary.list", json!({})).unwrap()["keptOn"].clone()
}

#[test]
fn what_is_taught_to_one_computer_is_on_the_next() {
    let host = Host::default();
    let (mut a, _) = window(&host);
    word(&mut a, "Vexillary");
    a.execute("autoCorrect.set", json!({"replace": "hq", "with": "Head Quarters"})).unwrap();
    a.execute("autoCorrect.remove", json!({"replace": "teh"})).unwrap();
    assert_eq!(kept_on(&mut a), "computerUntilServerAnswers");
    turn(&mut a);
    assert_eq!(kept_on(&mut a), "server");
    assert_eq!(host.asked.lock().unwrap()[0], (HOME.to_string(), "ada@example.org".to_string(), vec![HOME.to_string()]));

    let (mut b, _) = window(&host);
    word(&mut b, "Kelpie");
    turn(&mut b);
    assert_eq!(b.ui.custom_dictionary, ["Kelpie", "Vexillary"]);
    let list = &b.session.prefs.auto_correct_list;
    assert_eq!((list.get("hq").map(|e| e.with.as_str()), list.get("teh")), (Some("Head Quarters"), None));
    // A removal goes the other way, and stays.
    b.execute("ui.dictionary.remove", json!({"word": "Vexillary"})).unwrap();
    turn(&mut b);
    turn(&mut a);
    turn(&mut b);
    assert_eq!(
        (a.ui.custom_dictionary.as_slice(), b.ui.custom_dictionary.as_slice()),
        (["Kelpie".to_string()].as_slice(), ["Kelpie".to_string()].as_slice())
    );
}

#[test]
fn a_change_goes_soon_and_what_is_the_same_waits() {
    let host = Host::default();
    let (mut a, _) = window(&host);
    turn(&mut a);
    assert_eq!(host.asked(), 1);
    let left = |a: &MailApp| a.own_record.next - now_ms();
    assert!(left(&a) > 200_000.0);
    word(&mut a, "Vexillary");
    a.own_record_tick();
    assert!((1_000.0..=SOON).contains(&left(&a)), "{}", left(&a));
    assert_eq!(host.asked(), 1);
    assert!(a.own_record_due_in().is_some_and(|d| d.as_secs() <= 5), "an idle window is woken for it");
    // Send/Receive has it looked at now, unless it isn't the owner's own.
    a.refresh_own_record();
    a.own_record_tick();
    assert_eq!(host.asked(), 2);
}

#[test]
fn nothing_is_asked_before_the_calendars_signed_in_nor_after_a_refusal() {
    let host = Host::default();
    *host.refuses.lock().unwrap() = true;
    let (mut a, _) = window(&host);
    word(&mut a, "Vexillary");
    a.own_record_tick();
    turn(&mut a);
    assert_eq!((host.asked(), a.own_record_due_in()), (0, None));
    assert_eq!(kept_on(&mut a), "computerUntilServerAnswers");
}

/// A server that takes the password for the calendars and not for this: an account may be locked
/// after a few refusals, so it is sent for this once, and nothing else is the worse for it.
#[test]
fn a_password_refused_for_this_is_sent_once_and_kept() {
    let host = Host::default();
    let (mut a, id) = window(&host);
    word(&mut a, "Vexillary");
    *host.problem.lock().unwrap() = Problem::WrongPassword;
    turn(&mut a);
    assert_eq!((host.asked(), kept_on(&mut a)), (1, json!("computer")));
    for _ in 0..50 {
        // The calendars go on signing in with it, the owner presses Send/Receive and goes on typing.
        a.refresh_own_record();
        word(&mut a, "Kelpie");
        turn(&mut a);
        a.execute("ui.dictionary.remove", json!({"word": "Kelpie"})).unwrap();
        turn(&mut a);
    }
    assert_eq!((host.asked(), a.own_record_due_in()), (1, None));
    assert_eq!(a.passwords.get(&id).map(|p| p.to_string()), Some("mail".into()));
    assert_eq!(a.dav_password(id, HOME).as_deref(), Some("mail"));
    let identity = a.dav_identity(id);
    assert!(a.dav.is_fine(id, &identity, &a.dav_passwords_of(id)), "the calendars aren't refused");
    assert!(!a.dav_waits(id, false, now_ms()) && a.dialog.is_none());
    // Another password is tried by the calendars first, and then goes once.
    a.passwords.insert(id, "new".into());
    a.own_record.next = 0.0;
    a.own_record_tick();
    assert_eq!(host.asked(), 1);
    *host.problem.lock().unwrap() = Problem::None;
    turn(&mut a);
    assert_eq!((host.asked(), kept_on(&mut a)), (2, json!("server")));
}

#[test]
fn nothing_goes_out_offline_or_with_the_feature_off_or_before_the_servers_are_confirmed() {
    let host = Host::default();
    let (mut a, _) = window(&host);
    turn(&mut a);
    for set in [
        (|a: &mut MailApp, on| a.session.prefs.offline = on) as fn(&mut MailApp, bool),
        |a, on| a.session.dav_enabled = !on,
        |a, on| a.unconfirmed = on,
        |a, on| a.data_removed = on,
    ] {
        let before = host.asked();
        set(&mut a, true);
        a.own_record.next = 0.0;
        a.own_record_tick();
        assert_eq!(host.asked(), before);
        set(&mut a, false);
    }
}

#[test]
fn nothing_goes_to_a_server_the_owner_lets_no_changes_go_to() {
    let host = Host::default();
    let (mut a, id) = window(&host);
    word(&mut a, "Vexillary");
    for no in [None, Some(false)] {
        answer(&mut a, id, no);
        turn(&mut a);
        assert_eq!((host.asked(), a.own_record_kept(), kept_on(&mut a)), (0, KeptOn::Unsent, json!("computer")));
        assert!(a.own_record_due_in().is_none());
    }
    // A yes for the contacts opens the contacts' server alone.
    a.execute("account.davSet", json!({"id": id, "contactHomes": [format!("{OTHER}/dav/card/ada/")]})).unwrap();
    a.session.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().send_contacts = Some(true);
    turn(&mut a);
    let origins = |host: &Host| host.asked.lock().unwrap().iter().map(|(origin, ..)| origin.clone()).collect::<Vec<_>>();
    assert_eq!(origins(&host), [OTHER]);
    // MailCraft started to read only sends nothing whatever was said.
    a.session.switch_dav(Some("read"));
    answer(&mut a, id, Some(true));
    turn(&mut a);
    assert_eq!((host.asked(), a.own_record_kept()), (1, KeptOn::Unsent));
    a.session.switch_dav(None);
    turn(&mut a);
    assert_eq!(origins(&host), [OTHER, HOME]);
}

#[test]
fn another_default_account_gets_them_too_and_the_first_ones_file_stays() {
    let host = Host::default();
    let (mut a, first) = window(&host);
    word(&mut a, "Vexillary");
    turn(&mut a);
    let second = add(&mut a, "ada@example.net", OTHER);
    turn(&mut a);
    assert_eq!(host.file(OTHER), json!({"v": 1}), "never an account that isn't the default");
    a.execute("account.setDefault", json!({"id": second})).unwrap();
    assert_eq!(kept_on(&mut a), "computerUntilServerAnswers");
    turn(&mut a);
    assert_eq!(host.file(OTHER), host.file(HOME));
    assert_eq!(kept_on(&mut a), "server");
    // That account goes: the next default account without a server leaves them here, whole.
    a.execute("account.remove", json!({"id": second})).unwrap();
    a.execute("account.remove", json!({"id": first})).unwrap();
    turn(&mut a);
    assert_eq!((kept_on(&mut a), a.ui.custom_dictionary.as_slice()), (json!("computer"), ["Vexillary".to_string()].as_slice()));
    assert_eq!(host.file(HOME)["dictionary"][0]["word"], "Vexillary", "nothing is deleted there");
}

#[test]
fn a_shared_mailbox_is_never_asked() {
    let host = Host::default();
    let (mut a, id) = window(&host);
    // (A mailbox file may say anything.)
    a.session.mailbox.accounts.retain(|b| b.id == id);
    a.session.mailbox.accounts[0].shared_of = Some(id + 1);
    turn(&mut a);
    assert_eq!((host.asked(), a.own_record_kept()), (0, KeptOn::Here(None)));
}

#[test]
fn an_answer_for_an_account_that_is_not_the_default_any_more_is_not_taken_in() {
    let host = Host::default();
    let (mut a, _) = window(&host);
    let second = add(&mut a, "ada@example.net", OTHER);
    let mut there = OwnRecord::default();
    there.note(&List::default(), &["Kelpie".to_string()], 5, false);
    host.files.lock().unwrap().insert(HOME.into(), there);
    *host.held.lock().unwrap() = Some(Vec::new());
    turn(&mut a);
    assert_eq!(host.asked(), 1);
    a.execute("account.setDefault", json!({"id": second})).unwrap();
    for answer in host.held.lock().unwrap().take().unwrap() {
        answer();
    }
    a.own_record_tick();
    assert!(a.ui.custom_dictionary.is_empty());
}

#[test]
fn what_is_changed_while_a_job_is_out_stays_and_goes_soon() {
    let host = Host::default();
    let (mut a, _) = window(&host);
    word(&mut a, "Vexillary");
    *host.held.lock().unwrap() = Some(Vec::new());
    turn(&mut a);
    a.execute("ui.dictionary.remove", json!({"word": "Vexillary"})).unwrap();
    word(&mut a, "Kelpie");
    for answer in host.held.lock().unwrap().take().unwrap() {
        answer();
    }
    a.own_record_tick();
    assert_eq!(a.ui.custom_dictionary, ["Kelpie"], "the answer has the removed word still");
    assert!(a.own_record.next - now_ms() <= SOON);
    assert_eq!(kept_on(&mut a), "computerUntilServerAnswers");
    turn(&mut a);
    assert_eq!((kept_on(&mut a), a.ui.custom_dictionary.len()), (json!("server"), 1));
    assert_eq!(host.file(HOME)["dictionary"].as_array().unwrap().len(), 2);
}

#[test]
fn a_server_that_does_not_keep_it_is_shown_and_asked_seldom() {
    for (problem, code) in [
        (Problem::NoStorage, "computer"),
        (Problem::Refused, "computer"),
        (Problem::TooLarge, "computer"),
        (Problem::Unreadable, "computer"),
        (Problem::NotNow, "computerUntilServerAnswers"),
    ] {
        let host = Host::default();
        *host.problem.lock().unwrap() = problem;
        let (mut a, _) = window(&host);
        word(&mut a, "Vexillary");
        turn(&mut a);
        assert_eq!(kept_on(&mut a), code, "{problem:?}");
        assert_eq!(a.ui.custom_dictionary, ["Vexillary"]);
        let wait = a.own_record.next - now_ms();
        assert!(if problem == Problem::NotNow { wait > 60_000.0 } else { wait > 800_000.0 }, "{problem:?} {wait}");
    }
}

#[test]
fn more_than_the_dictionary_holds_leaves_both_as_they_are() {
    let host = Host::default();
    let mut there = OwnRecord::default();
    let many: Vec<String> = (0..mailcraft_model::own_record::MAX_WORDS).map(|n| format!("w{n}")).collect();
    there.note(&List::default(), &many, 5, false);
    host.files.lock().unwrap().insert(HOME.into(), there);
    let (mut a, _) = window(&host);
    word(&mut a, "Vexillary");
    turn(&mut a);
    assert_eq!(
        (a.ui.custom_dictionary.as_slice(), a.own_record_kept()),
        (["Vexillary".to_string()].as_slice(), KeptOn::Here(Some(Problem::TooLarge)))
    );
}

#[test]
fn the_record_is_kept_between_runs_and_an_untouched_install_has_none() {
    let host = Host::default();
    let (mut a, _) = window(&host);
    a.own_record_tick();
    assert!(!serde_json::to_string(&a.prefs_to_keep()).unwrap().contains("ownRecord"));
    word(&mut a, "Vexillary");
    turn(&mut a);
    let text = serde_json::to_string(&a.prefs_to_keep()).unwrap();
    // What was removed by hand in the file while it was closed is noted as removed at the start.
    let (mut b, _) = window(&host);
    b.apply_prefs(serde_json::from_str(&text).unwrap());
    assert_eq!(b.ui.own_record, a.ui.own_record);
    b.ui.custom_dictionary.clear();
    turn(&mut b);
    turn(&mut a);
    assert!(a.ui.custom_dictionary.is_empty() && b.ui.custom_dictionary.is_empty());
    // An older version writes the settings without the record: the next start takes nothing away.
    word(&mut a, "Kelpie");
    turn(&mut a);
    let mut old = serde_json::to_value(a.prefs_to_keep()).unwrap();
    old.as_object_mut().unwrap().remove("ownRecord");
    old["customDictionary"] = json!(["Zebulon"]);
    let (mut c, _) = window(&host);
    c.apply_prefs(serde_json::from_value(old).unwrap());
    turn(&mut c);
    assert_eq!(c.ui.custom_dictionary, ["Zebulon", "Kelpie"]);
}

#[test]
fn an_agent_is_not_given_the_record() {
    let host = Host::default();
    let (mut a, _) = window(&host);
    word(&mut a, "Vexillary");
    a.own_record_tick();
    assert!(!a.ui.own_record.is_empty());
    let said = crate::control::inspect(&mut a, &egui::Context::default());
    assert!(said["ui"].get("ownRecord").is_none());
    assert!(a.prefs().own_record == a.ui.own_record);
}
