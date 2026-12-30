// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options › General › Start MailCraft when I sign in (#1373): the host keeps
//! one entry in the system's own list of programs started at sign-in, which starts MailCraft in
//! the system tray. That list is the truth: the window only ever shows what the host reads back,
//! and what the owner turned off with the system's own tools stays off.

use mailcraft_engine::sync_driver::SignInFor;
use serde_json::{Value, json};

use crate::MailApp;

/// Where MailCraft stands in the system's list of programs started at sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInStart {
    /// Not in the list.
    Off,
    /// In the list, and started at sign-in.
    On,
    /// In the list, but the owner turned it off with the system's own tools (Task Manager's
    /// Startup apps, macOS's Login Items, a Linux desktop's startup programs): never turned back on from here.
    TurnedOffBySystem,
    /// The system was asked and hasn't answered yet (a desktop that asks the owner first).
    Asking,
}

impl SignInStart {
    pub fn code(self) -> &'static str {
        match self {
            SignInStart::Off => "off",
            SignInStart::On => "on",
            SignInStart::TurnedOffBySystem => "turnedOffBySystem",
            SignInStart::Asking => "asking",
        }
    }
}

/// The host's side: read and change the one entry. Neither waits for the owner to answer the
/// system: that is [`SignInStart::Asking`] until a later reading says what came of it. Absent in the browser, the tests, the sample
/// and a run without preferences, which never write to the system's list.
pub trait Host {
    /// What the system's list says now.
    fn read(&self) -> Result<SignInStart, String>;
    /// Add (`true`) or remove the entry, and say what the list says afterwards. An error means
    /// the change could not be made, or could not be confirmed: the window then reads the list
    /// again and shows what it says, never the error's guess.
    fn set(&self, on: bool) -> Result<SignInStart, String>;
    /// The list is out of sight and nothing has said what is in it: an `Off` is then only what is
    /// likely, and removing MailCraft's data asks for the entry's removal all the same.
    fn unseen(&self) -> bool {
        false
    }
    /// What came of the last change, waited for `within` at most while the system hasn't answered:
    /// removing MailCraft's data waits for it. By default, the list as it reads now.
    fn answer(&self, within: std::time::Duration) -> Result<SignInStart, String> {
        let _ = within;
        self.read()
    }
}

/// How long removing MailCraft's data waits for the system to say that the entry is gone.
const REMOVAL_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// How long a reading of the system's list is shown before it is read again, while File ›
/// Options is open: a change made in Task Manager meanwhile shows up by itself.
#[cfg(not(target_arch = "wasm32"))]
const FRESH_MS: f64 = 2000.0;
/// The same while the system's answer is waited for.
#[cfg(not(target_arch = "wasm32"))]
const ASKING_MS: f64 = 250.0;

#[cfg(not(target_arch = "wasm32"))]
fn lasts(state: &Result<SignInStart, String>) -> f64 {
    if *state == Ok(SignInStart::Asking) { ASKING_MS } else { FRESH_MS }
}

/// The list is as a change asked: on, or out of it. One the system turned off is still in it.
#[cfg(not(target_arch = "wasm32"))]
fn reached(want: bool, now: SignInStart) -> bool {
    now == if want { SignInStart::On } else { SignInStart::Off }
}

/// While the system's answer is waited for.
fn waiting() -> &'static str {
    tl!("Waiting for the system to say whether MailCraft may start when you sign in.")
}

impl MailApp {
    /// What the system's list says, read again when the last reading is too old ([`lasts`]).
    /// `None` without a host. (No host is there in the browser, nor anything that asks.)
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn sign_in_start_state(&mut self, now: f64) -> Option<Result<SignInStart, String>> {
        let host = self.services.sign_in_start.as_ref()?;
        match &self.sign_in_start_seen {
            Some((state, at)) if now - *at < lasts(state) && now >= *at => Some(state.clone()),
            _ => {
                let state = host.read();
                // A change the system took its time over: done now, or not. A reading that failed
                // says neither, so the change is still waited for. A change that failed is no
                // longer said once the list is as it asked, whoever made it so.
                if let Ok(now) = &state
                    && *now != SignInStart::Asking
                {
                    if let Some(want) = self.sign_in_start_asked.take() {
                        self.sign_in_start_failed = (!reached(want, *now)).then_some(want);
                    } else if self.sign_in_start_failed.is_some_and(|want| reached(want, *now)) {
                        self.sign_in_start_failed = None;
                    }
                }
                self.sign_in_start_seen = Some((state.clone(), now));
                Some(state)
            }
        }
    }

    /// `ui.startAtLogin`: add MailCraft to the system's list of programs started at sign-in, or
    /// take it out. `{"value"?: bool}` (default: toggle).
    pub(crate) fn start_at_sign_in(&mut self, p: &Value) -> Result<Value, String> {
        let Some(host) = self.services.sign_in_start.as_ref() else {
            return Err(tl!("Starting MailCraft when you sign in isn't available here").to_string());
        };
        // MailCraft's data was removed from this computer, the entry with it: nothing puts it back
        // before the window closes.
        if self.data_removed {
            return Err(tl!("MailCraft's data was removed from this computer").to_string());
        }
        let now = host.read();
        let want = match p.get("value") {
            // While the list can't be read there is no telling which way a toggle goes.
            None => match &now {
                Ok(SignInStart::Asking) => return Err(waiting().to_string()),
                Ok(state) => *state != SignInStart::On,
                Err(e) => return Err(crate::i18n::fmt(tl!("The programs started when you sign in couldn't be read: {why}"), &[("why", e)])),
            },
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("value must be a boolean".into()),
        };
        if want && now == Ok(SignInStart::TurnedOffBySystem) {
            self.note_sign_in_start(now, None);
            return Err(if cfg!(target_os = "windows") {
                tl!("MailCraft was turned off in Task Manager's Startup apps. Turn it on there to start MailCraft when you sign in.")
            } else if cfg!(target_os = "macos") {
                tl!("Turned off in System Settings › General › Login Items. Turn MailCraft on there to start it when you sign in.")
            } else {
                tl!("MailCraft was turned off in the desktop's startup programs. Turn it on there to start MailCraft when you sign in.")
            }
            .to_string());
        }
        let done = host.set(want);
        // What the list says afterwards, whatever came of the change: the box never shows a
        // change that didn't happen.
        let after = match &done {
            Ok(state) => Ok(*state),
            Err(_) => host.read(),
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.sign_in_start_asked = (done == Ok(SignInStart::Asking)).then_some(want);
        }
        self.note_sign_in_start(after, Some(done.as_ref().err().map(|_| want)));
        match done {
            Ok(state) => Ok(json!({"value": state == SignInStart::On, "state": state.code()})),
            Err(e) => {
                let said = if want {
                    crate::i18n::fmt(tl!("MailCraft couldn't be added to the programs started when you sign in: {why}"), &[("why", &e)])
                } else {
                    crate::i18n::fmt(tl!("MailCraft couldn't be removed from the programs started when you sign in: {why}"), &[("why", &e)])
                };
                self.status(said.clone());
                Err(said)
            }
        }
    }

    /// What File › Options shows: the list as just read, and, after a change, whether it failed.
    #[cfg(not(target_arch = "wasm32"))]
    fn note_sign_in_start(&mut self, state: Result<SignInStart, String>, failed: Option<Option<bool>>) {
        self.sign_in_start_seen = Some((state, crate::now_ms()));
        if let Some(failed) = failed {
            self.sign_in_start_failed = failed;
        }
    }
    #[cfg(target_arch = "wasm32")]
    fn note_sign_in_start(&mut self, _state: Result<SignInStart, String>, _failed: Option<Option<bool>>) {}

    /// Remove MailCraft's data from this computer (#177) takes the entry out too. `None`: there
    /// was nothing to do, or it was done.
    pub(crate) fn forget_sign_in_start(&mut self) -> Option<String> {
        let host = self.services.sign_in_start.as_ref().or(self.services.sign_in_start_removal.as_ref())?;
        if host.read() == Ok(SignInStart::Off) && !host.unseen() {
            return None;
        }
        let done = match host.set(false) {
            Ok(SignInStart::Asking) => host.answer(REMOVAL_WAIT),
            done => done,
        };
        // An entry still listed, on or turned off by the system, wasn't removed: it is reported.
        let failed = match done {
            Ok(SignInStart::Off) => None,
            Ok(SignInStart::Asking) => Some(waiting().to_string()),
            Ok(SignInStart::On | SignInStart::TurnedOffBySystem) => Some(tl!("it is still on the list").to_string()),
            Err(why) => Some(why),
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.sign_in_start_seen = None;
        }
        failed
    }

    /// The system's list says MailCraft starts at the next sign-in, or may yet come to.
    pub(crate) fn starts_at_sign_in(&self) -> bool {
        let host = self.services.sign_in_start.as_ref().or(self.services.sign_in_start_removal.as_ref());
        host.is_some_and(|host| matches!(host.read(), Ok(SignInStart::On | SignInStart::Asking)))
    }

    /// MailCraft has its icon in the system tray: the owner asked for it (Close to system tray), or
    /// this run was started at sign-in, in the tray, and the icon is the way to its window. What
    /// closing the window does is Close to system tray's alone, however this run was started.
    pub fn keeps_tray_icon(&self) -> bool {
        self.ui.close_to_tray || self.background_start
    }

    /// How many of the owner's accounts aren't kept in step until the owner signs in to them: their
    /// password or sign-in isn't at hand (never remembered, or forgotten because the server turned
    /// it down), so Send/Receive by itself leaves them out and asks nothing
    /// ([`Self::can_sync_quietly`]); or a server's no holds that the password may be the reason of,
    /// for which the status bar offers Sign In Again. The tray's icon says so, as nothing else can while the window is
    /// hidden. 0 while there is no telling (the mailbox still opens, the credential store hasn't
    /// answered) and while nothing starts by itself (Work Offline).
    pub fn waiting_for_sign_in(&self) -> usize {
        let unasked = self.ui.remember_sign_in
            && self.services.secrets.is_some()
            && self.secrets_asked != Some((self.session.openings(), self.ui.remember_sign_in));
        if self.is_opening() || self.unconfirmed || self.data_removed || self.secret_read.is_some() || unasked {
            return 0;
        }
        if !self.services.can_sync() || self.offline() || !self.session.driver.auto_sync() {
            return 0;
        }
        let waits = |id: &mailcraft_model::Id| {
            // (A shared mailbox and an online archive go with their owner's sign-in, and a desktop's
            // own account with the desktop's.)
            let own = self.session.mailbox.account(*id).is_some_and(|a| !a.is_shared() && !a.is_archive() && a.goa.is_none());
            if !own {
                return false;
            }
            // (A no that isn't about the password, a busy server's say, only puts the next try off:
            // Send/Receive goes on by itself, with nothing for the owner to do.)
            let put_off = || self.session.quiet_run(*id).is_none() && self.mail_password(*id, SignInFor::Owner).is_some();
            self.session.password_question(*id).is_some() || !(self.can_sync_quietly(*id) || put_off())
        };
        self.server_accounts().iter().filter(|id| waits(id)).count()
    }

    /// Something in the window waits for the owner (a sign-in, a question, an error to read, an
    /// agent's request to answer, a mailbox that opened with trouble and waits for Continue): a
    /// window hidden in the tray comes back for it rather than keep it waiting out of sight
    /// (Send/Receive doesn't start by itself while a dialog is open).
    pub fn waits_for_owner(&self) -> bool {
        self.dialog.is_some() || !self.asking.is_empty() || self.opening.as_ref().is_some_and(crate::opening::Opening::holds)
    }
}

/// The row in File › Options › General, under Close to system tray. Only where a host offers it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn option(app: &mut MailApp, ui: &mut egui::Ui) {
    let Some(state) = app.sign_in_start_state(crate::now_ms()) else { return };
    // Drawn again once the reading is old, so a change made in Task Manager shows without a move of
    // the mouse (a little after: egui may wake up to a frame early, when the reading still stands).
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(lasts(&state) as u64 + 100));
    let mut on = state == Ok(SignInStart::On);
    let enabled = !matches!(state, Ok(SignInStart::TurnedOffBySystem | SignInStart::Asking));
    let switch = ui.add_enabled(enabled, egui::Checkbox::new(&mut on, tl!("Start MailCraft when I sign in"))).on_hover_text(tl!(
        "MailCraft starts in the system tray when you sign in, with your mail loaded and kept in sync, and tells you when new mail arrives."
    ));
    app.hit.add("optionStartAtSignIn", 0, switch.rect);
    // Only the owner's own hand ticks it: a click injected through the control channel changes
    // nothing (an agent's `ui.startAtLogin` asks the owner every time).
    if switch.changed() && !app.driven {
        let _ = app.run("ui.startAtLogin", json!({"value": on}));
    }
    // A change that failed is said where it was made (Options has no status bar): the box itself
    // shows what the list reads back. While the list can't be read, the line below says so alone:
    // whether the entry was added isn't known then.
    if let Some(want) = app.sign_in_start_failed.filter(|want| !*want || state.is_ok()) {
        ui.label(if want {
            tl!("MailCraft couldn't be added to the programs started when you sign in.")
        } else {
            tl!("MailCraft couldn't be removed from the programs started when you sign in.")
        });
    }
    match state {
        Ok(SignInStart::TurnedOffBySystem) => {
            ui.label(if cfg!(target_os = "windows") {
                tl!("Turned off in Task Manager's Startup apps. Turn MailCraft on there to start it when you sign in.")
            } else if cfg!(target_os = "macos") {
                tl!("Turned off in System Settings › General › Login Items. Turn MailCraft on there to start it when you sign in.")
            } else {
                tl!("Turned off in the desktop's startup programs. Turn MailCraft on there to start it when you sign in.")
            });
        }
        Err(e) => {
            ui.label(crate::i18n::fmt(tl!("The programs started when you sign in couldn't be read: {why}"), &[("why", &e)]));
        }
        Ok(SignInStart::On) => {
            // What a start at sign-in can't do by itself, said where it is chosen: these accounts'
            // passwords are kept in memory only (a JMAP account's always, any other's while
            // Remember sign-in is off), so they wait until the owner signs in.
            let remembers = app.ui.remember_sign_in;
            let waiting = app.session.mailbox.account_rows().into_iter().any(|row| {
                let a = row.account();
                // (A desktop's own account signs in with the desktop.)
                !a.is_shared()
                    && a.goa.is_none()
                    && match a.kind {
                        mailcraft_model::AccountKind::Jmap => true,
                        kind => kind.has_server() && !remembers,
                    }
            });
            if waiting {
                ui.label(tl!(
                    "Some accounts are kept in sync only once you have signed in to them after starting, because their passwords aren't remembered: JMAP accounts, and all other accounts while \"Remember passwords and sign-ins on this computer\" is off."
                ));
            }
        }
        Ok(SignInStart::Asking) => {
            ui.label(waiting());
        }
        Ok(SignInStart::Off) => {}
    }
}
