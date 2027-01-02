// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's autocorrect list and custom dictionary on their mail server
//! ([`mailcraft_model::own_record`]), so that this computer isn't the only one that has them.
//!
//! The window notes what the owner changed in the two lists, whichever command did it, hands the
//! host one job at a time ([`Services::own_record`](crate::Services::own_record)), and takes in what
//! came back. The lists work by themselves all the while: nothing waits for a server.
//!
//! - **Which account:** the default account alone, by its calendar and contacts server. Never a
//!   shared mailbox or an archive.
//! - **Only with the owner's yes:** through the homes whose changes the owner lets go to their server
//!   (`Session::sends_calendar_changes`, `Session::sends_contact_changes`). Without it the server
//!   isn't asked for the lists either.
//! - **When:** once its calendars or contacts have signed in, some seconds after a change, with
//!   Send/Receive, and every few minutes.
//! - **Passwords:** those of its calendars and contacts, by the same rules (`dav_job.rs`), and only
//!   ones that server took this session: one it would refuse is never tried here first. One it
//!   refuses for this all the same is not sent for it again; nothing else hears of that, and no
//!   password is forgotten for it.
//! - **While the settings are sealed still** (`private_settings.rs`) nothing is noted or sent: the
//!   lists aren't here yet, and what isn't there would look removed.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, TryRecvError};

use egui::{Sense, Ui, vec2};
use mailcraft_model::auto_correct::List;
use mailcraft_model::own_record::{OwnRecord, OwnRecordAsk, OwnRecordDone, OwnRecordProblem as Problem};
use mailcraft_model::{Account, Id};

use crate::dav_job::backoff;
use crate::theme::Tokens;
use crate::{MailApp, icons, now_ms};

/// How long between two looks at the server when all is well (milliseconds).
const EVERY: f64 = 300_000.0;
/// How long after a change it goes to the server: the next often follows at once.
const SOON: f64 = 5_000.0;

/// What the host is to do.
pub struct OwnRecordJob {
    pub ask: OwnRecordAsk,
    /// The passwords by origin, which the host sends only in answer to that origin's own challenge.
    pub passwords: HashMap<String, String>,
}

/// Shows nothing of the asking and no password.
impl std::fmt::Debug for OwnRecordJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnRecordJob").field("passwords", &self.passwords.len()).finish()
    }
}

/// The account a job is for, and the settings it is asked under.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    account: Id,
    identity: String,
    generation: u64,
}

/// What the window remembers of it.
#[derive(Default)]
pub(crate) struct OwnRecordSync {
    /// The two lists as they were last noted.
    noted: Option<(List, Vec<String>)>,
    opening: u64,
    /// The job in flight: what it is for, and a mark of the passwords it was given.
    job: Option<(Place, u64, Receiver<OwnRecordDone>)>,
    /// A mark of the passwords the server refused for this. They aren't sent for it again in this
    /// run: a server may lock an account after a few refusals.
    refused: Option<u64>,
    /// When the next job may start (milliseconds).
    pub(crate) next: f64,
    failing: u32,
    /// What the last job came to, and what the server has since.
    last: Option<(Place, Problem, OwnRecord)>,
}

/// Where the two lists are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeptOn {
    Server,
    /// Only here, until the server has been reached.
    Soon,
    /// Only here, and why; nothing: there is no server for it.
    Here(Option<Problem>),
    /// Only here: the owner doesn't let changes go to the account's server, or was not asked yet.
    Unsent,
}

impl KeptOn {
    pub(crate) fn code(self) -> &'static str {
        match self {
            KeptOn::Server => "server",
            KeptOn::Soon => "computerUntilServerAnswers",
            KeptOn::Here(_) | KeptOn::Unsent => "computer",
        }
    }
}

impl MailApp {
    /// The default account, when it has a server that may keep the lists.
    fn own_record_account(&self) -> Option<&Account> {
        let account = self.session.mailbox.default_account().filter(|a| !a.is_shared() && !a.is_archive() && a.may_have_dav())?;
        account.dav.as_ref().filter(|server| server.problem().is_none())?;
        (self.session.dav_enabled && self.services.own_record.is_some()).then_some(account)
    }

    /// The homes of the account whose changes the owner lets go to their server: the lists go
    /// through none but these.
    fn own_record_homes(&self, account: &Account) -> Vec<String> {
        let Some(server) = &account.dav else { return Vec::new() };
        let calendars = server.calendar_homes.iter().filter(|_| self.session.sends_calendar_changes(account.id));
        calendars.chain(server.contact_homes.iter().filter(|_| self.session.sends_contact_changes(account.id))).cloned().collect()
    }

    /// Where the lists are to be kept, and what a job is asked under: the name that signs in, the
    /// certificate, and the homes.
    fn own_record_place(&self) -> Option<Place> {
        let account = self.own_record_account()?;
        let homes = self.own_record_homes(account);
        if homes.is_empty() {
            return None;
        }
        let generation = self.session.dav_generation.get(&account.id).copied().unwrap_or(0);
        Some(Place { account: account.id, identity: self.dav_identity(account.id) + "\n\n" + &homes.join("\n"), generation })
    }

    /// Whether the account's passwords are ones its server took this session, and hasn't refused for
    /// this. (The calendars' and contacts' job tries a password first, and says what is wrong with
    /// it.)
    fn own_record_may_ask(&self, place: &Place) -> bool {
        let (identity, passwords) = (self.dav_identity(place.account), self.dav_passwords_of(place.account));
        self.dav.is_fine(place.account, &identity, &passwords) && self.own_record.refused != Some(self.dav.mark(&identity, &passwords))
    }

    /// Note what the owner changed in the two lists. Whether they are here to be noted.
    fn note_own_record(&mut self) -> bool {
        if self.is_opening() || self.settings_not_known() {
            return false;
        }
        let (list, words) = (&self.session.prefs.auto_correct_list, &self.ui.custom_dictionary);
        // (A list that nobody changed shares what it holds with its clone.)
        if self.own_record.noted.as_ref().is_some_and(|(l, w)| l == list && w == words) {
            return true;
        }
        let first = self.own_record.noted.is_none();
        let changed = self.ui.own_record.note(list, words, now_millis(), first);
        self.own_record.noted = Some((list.clone(), words.clone()));
        if changed && !first {
            self.own_record.next = self.own_record.next.min(now_ms() + SOON);
        }
        true
    }

    /// Once a frame: note what changed, take in a job that came back, start the next when it is due.
    pub(crate) fn own_record_tick(&mut self) {
        let opening = self.session.openings();
        if self.own_record.opening != opening {
            let (noted, refused) = (self.own_record.noted.take(), self.own_record.refused);
            self.own_record = OwnRecordSync { opening, noted, refused, ..Default::default() };
        }
        if !self.note_own_record() {
            return;
        }
        if let Some((.., receive)) = &self.own_record.job {
            let done = match receive.try_recv() {
                Ok(done) => done,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => OwnRecordDone { problem: Problem::NotNow, ..Default::default() },
            };
            if let Some((place, mark, _)) = self.own_record.job.take() {
                if done.problem == Problem::WrongPassword {
                    self.own_record.refused = Some(mark);
                }
                self.take_in_own_record(place, done);
            }
            return;
        }
        let now = now_ms();
        if now < self.own_record.next
            || self.secret_read.is_some()
            || self.data_removed
            || self.unconfirmed
            || self.opening.is_some()
            || self.offline()
        {
            return;
        }
        let Some(place) = self.own_record_place() else { return };
        if !self.own_record_may_ask(&place) {
            return;
        }
        let passwords = self.dav_passwords_of(place.account);
        let mark = self.dav.mark(&self.dav_identity(place.account), &passwords);
        let Some(a) = self.session.mailbox.account(place.account) else { return };
        let Some(server) = &a.dav else { return };
        let email = a.email.trim();
        let username = server.username.trim();
        let ask = OwnRecordAsk {
            homes: self.own_record_homes(a),
            username: if username.is_empty() { email } else { username }.to_string(),
            trusted: server.trusted.clone(),
            record: self.ui.own_record.clone(),
            now: now_millis(),
        };
        let passwords = passwords.into_iter().map(|(origin, (password, _))| (origin, password)).collect();
        let Some(start) = &self.services.own_record else { return };
        self.own_record.next = now + EVERY;
        self.own_record.job = Some((place, mark, start(OwnRecordJob { ask, passwords })));
    }

    fn take_in_own_record(&mut self, place: Place, done: OwnRecordDone) {
        let now = now_ms();
        // (Another default account, or other settings of this one, since it went out: it says nothing
        // of the account as it is now.)
        if self.own_record_place().as_ref() != Some(&place) {
            self.own_record.next = now;
            return;
        }
        let mut problem = done.problem;
        let there = done.record.unwrap_or_default();
        if !there.is_empty() {
            // (What was changed here while the job was out was noted just now, and is newer.)
            let both = self.ui.own_record.merge(&there).pruned(now_millis());
            if both.fits() {
                self.give_own_record(both);
            } else {
                problem = Problem::TooLarge;
            }
        }
        if problem == Problem::None {
            self.own_record.failing = 0;
            // (What was changed meanwhile goes soon.)
            self.own_record.next = now + if self.ui.own_record == there { EVERY } else { SOON };
        } else {
            self.own_record.failing = self.own_record.failing.saturating_add(1);
            // (What won't be otherwise in a minute is asked again after the longest wait.)
            let failing = if problem == Problem::NotNow { self.own_record.failing } else { u32::MAX };
            let wait = std::time::Duration::from_secs(done.wait).as_secs_f64() * 1_000.0;
            self.own_record.next = now + backoff(failing, wait);
        }
        self.own_record.last = Some((place, problem, there));
    }

    /// Have the two lists say what `record` says.
    fn give_own_record(&mut self, record: OwnRecord) {
        let (list, words) = record.give(&self.session.prefs.auto_correct_list, &self.ui.custom_dictionary);
        if words != self.ui.custom_dictionary {
            self.ui.custom_dictionary = words;
            crate::spelling::bump(self);
        }
        if list != self.session.prefs.auto_correct_list {
            self.session.prefs.auto_correct_list = list;
        }
        self.ui.own_record = record;
        self.own_record.noted = Some((self.session.prefs.auto_correct_list.clone(), self.ui.custom_dictionary.clone()));
    }

    /// The owner asked for a Send/Receive: the lists are looked at with it.
    pub(crate) fn refresh_own_record(&mut self) {
        self.own_record.next = 0.0;
    }

    /// How long until [`own_record_tick`](Self::own_record_tick) has something to do: an idle window
    /// is to be woken then.
    pub(crate) fn own_record_due_in(&self) -> Option<std::time::Duration> {
        let place = self.own_record_place()?;
        // (An answer wakes the window, and so does that of the calendars.)
        let waits = self.own_record.job.is_some() || self.offline() || !self.own_record_may_ask(&place);
        (!waits).then(|| std::time::Duration::from_secs_f64(((self.own_record.next - now_ms()) / 1_000.0).clamp(1.0, 60.0)))
    }

    /// Where the two lists are, as far as is known.
    pub(crate) fn own_record_kept(&self) -> KeptOn {
        let Some(place) = self.own_record_place() else {
            return if self.own_record_account().is_some() { KeptOn::Unsent } else { KeptOn::Here(None) };
        };
        match self.own_record.last.as_ref().filter(|(at, ..)| *at == place) {
            Some((_, Problem::None, there)) if *there == self.ui.own_record => KeptOn::Server,
            None | Some((_, Problem::None | Problem::NotNow, _)) => KeptOn::Soon,
            Some((_, problem, _)) => KeptOn::Here(Some(*problem)),
        }
    }
}

fn now_millis() -> u64 {
    // (Clamped by the conversion: a clock before 1970 is 0.)
    now_ms() as u64
}

/// Beside one of the lists in File › Options (`pairs`: autocorrect's): whether it is on the server
/// too, or only on this computer. Nothing while the owner has put nothing in it, nor where no host
/// could keep it anywhere else.
pub(crate) fn mark(app: &mut MailApp, ui: &mut Ui, t: &Tokens, pairs: bool) {
    if app.services.own_record.is_none() || !app.ui.own_record.has(pairs) {
        return;
    }
    let kept = app.own_record_kept();
    let text = match kept {
        KeptOn::Server => tl!("Also on the server of {account}"),
        KeptOn::Soon => tl!("Only on this computer until the server of {account} answers"),
        KeptOn::Unsent => tl!("Only on this computer: your changes aren't sent to the server of {account}"),
        KeptOn::Here(None) => tl!("Only on this computer: the default account has no calendar or contacts server"),
        KeptOn::Here(Some(Problem::TooLarge)) => tl!("Only on this computer: it is too large together with what is on the server of {account}"),
        KeptOn::Here(Some(Problem::Refused | Problem::WrongPassword)) => tl!("Only on this computer: the server of {account} doesn't take it"),
        KeptOn::Here(Some(Problem::Unreadable)) => tl!("Only on this computer: this version can't read what is on the server of {account}"),
        KeptOn::Here(Some(_)) => tl!("Only on this computer: the server of {account} keeps no files"),
    };
    let name =
        app.session.mailbox.default_account().map(|a| if a.name.trim().is_empty() { a.email.trim() } else { a.name.trim() }).unwrap_or_default();
    let text = crate::i18n::fmt(text, &[("account", name)]);
    let (r, shown) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    icons::paint(ui.painter(), r, if kept == KeptOn::Server { "server" } else { "device" }, t.icon, t.accent);
    shown.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &text));
    shown.on_hover_text(&text);
    app.hit.add(if pairs { "optionAutoCorrectKept" } else { "optionDictionaryKept" }, 0, r);
}

#[cfg(test)]
#[path = "own_record_tests.rs"]
mod tests;
