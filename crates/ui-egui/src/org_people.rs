// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The people of the owner's organisation among the suggestions while a name is typed in To, Cc
//! or Bcc (#2886): File › Options › Mail › "Suggest people from your organisation while
//! addressing", off until the owner turns it on.
//!
//! While it is on, a message from a Microsoft 365 work or school account asks Microsoft Graph's
//! People API who the name could be ([`mailcraft_host::people_lookup`]): for the line that has
//! the keyboard and was typed in, and no other ([`crate::compose::recipient_line`]), after at
//! least [`MIN_TYPED`] characters of what is sent and a pause, one lookup at a time, never per
//! keystroke. Who comes back is shown after the suggestions from this computer, each address
//! once, and marked as from the organisation. An answer that comes after the name changed is kept
//! for that name and not shown for this one; an answer that had all there were (Graph sent fewer
//! than were asked for, and named no more) also answers every longer name that starts with it,
//! which is then not asked for again: those of its people are shown whose name or address has,
//! for each word typed, a word that starts with it, whatever the case or the accents.
//!
//! It takes `People.Read`, which the owner gives on a page of its own ([`MailApp::connect_people`],
//! from the Options or `ui.connectPeople`), never on the page of an ordinary sign-in. A token for it
//! is kept in memory for the session and for that alone; the account's refresh token is never
//! replaced by a lookup. What is typed, and who is found, are never in a log line. Neither is
//! written anywhere by a lookup: both live in the window, the answers (the last [`MAX_KEPT`] of
//! them) until it closes or the choice is turned off. Only a person the owner chooses is kept,
//! as a recipient of the message like any other.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::mpsc::{Receiver, TryRecvError};

use mailcraft_host::fetch::Access;
use mailcraft_host::people_lookup::{PeopleFound, PeopleLookup, Why};
use mailcraft_model::sync::Tokens;
use mailcraft_model::{AccountKind, Address, Directory, Id};
use serde_json::{Value, json};

use crate::MailApp;
use crate::job_sign_in::StartedFor;

/// The fewest characters typed before the organisation is asked.
pub(crate) const MIN_TYPED: usize = 3;
/// How long the typing pauses before the organisation is asked, in milliseconds.
pub(crate) const PAUSE_MS: f64 = 350.0;
/// The most people asked for, and shown, from the organisation.
pub(crate) const MOST: usize = 6;
/// The most answers kept while the window is open.
const MAX_KEPT: usize = 64;
/// After a lookup that came to nothing, how long its account is left alone, in milliseconds.
const QUIET_MS: f64 = 60_000.0;
/// The longest an account is left alone, in milliseconds, however long Microsoft Graph asks for: a
/// day, which is also the most `mailcraft_net` hands on.
const MAX_QUIET_MS: f64 = 86_400_000.0;

/// Where the line being typed in says what it would like looked up ([`want`]).
fn wanted_id() -> egui::Id {
    egui::Id::unique("mailcraft-org-people-wanted")
}

/// What a lookup was for: the account whose organisation is asked, and the name as it is
/// compared: what of it is sent ([`mailcraft_host::people_lookup::sent`]: no quotation marks or
/// backslashes, trimmed, 64 characters at most), in small letters. Two names that send the same
/// are one lookup. (The fewest characters, [`MIN_TYPED`], are counted on what is sent itself and
/// not on this: small letters can be more characters than were typed.)
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    account: Id,
    typed: String,
}

impl Key {
    fn of(account: Id, typed: &str) -> Key {
        Key { account, typed: mailcraft_host::people_lookup::sent(typed).unwrap_or_default().to_lowercase() }
    }
}

/// What a lookup found.
struct Answer {
    people: Vec<Address>,
    /// These are all the organisation has for the name: Graph sent fewer than were asked for, and
    /// named no more (counted before anybody was left out of what it sent).
    whole: bool,
}

/// A lookup under way.
struct Asking {
    key: Key,
    /// It went with a token of this session (rather than one had for it).
    held: bool,
    /// The sign-in it was asked with: an answer that comes after the account's changed is dropped.
    signer: StartedFor,
    /// The mailbox opening it was asked under: an answer that comes after another mailbox took
    /// its place is nobody's.
    opening: u64,
    /// The account's sign-in changed, or the owner's page for it came back, while this was under
    /// way ([`OrgPeople::forget_account`]): what it brings is of the sign-in before, and dropped.
    overtaken: bool,
    rx: Receiver<PeopleFound>,
}

/// The lookups of the organisation's people, and what they found.
#[derive(Default)]
pub(crate) struct OrgPeople {
    asking: Option<Asking>,
    /// What the line being typed in wants looked up, and since when (ms).
    wanted: Option<(Key, f64)>,
    /// What was found, for each account and name, oldest first.
    found: VecDeque<(Key, Answer)>,
    /// A token of this session for looking people up (`People.Read` alone), each account's. Never
    /// written anywhere; no refresh token among them.
    tokens: HashMap<Id, Tokens>,
    /// The accounts whose sign-in doesn't let them look people up yet: the owner is to say yes
    /// on Microsoft's page (Options).
    pub(crate) consent_needed: BTreeSet<Id>,
    /// The accounts no sign-in is kept for that a token could be had with (never signed in here,
    /// not remembered, or one Microsoft takes no more): the owner's page brings one (Options),
    /// and so does the account signing in again, which is looked for each time a name waits.
    no_sign_in: BTreeSet<Id>,
    /// The accounts the status bar has told so, once each.
    told: BTreeSet<Id>,
    /// The accounts not asked again before then (ms): a lookup that came to nothing.
    quiet_until: HashMap<Id, f64>,
    /// Counts every change in what was found, so the suggestions are asked again.
    pub(crate) generation: u64,
    /// The accounts whose sign-in is to be tried for it (nothing typed is sent), once the owner
    /// turned the choice on: the Options then say at once which of them are to be allowed.
    probing: VecDeque<Id>,
    /// The mailbox opening what is here belongs to ([`mailcraft_engine::Session::openings`]).
    opening: u64,
}

impl OrgPeople {
    /// Who the organisation has for `typed` in `account`, as far as an answer here says: the
    /// answer for that very name; else, from an answer for a shorter start of it that had all
    /// there were, those it fits too ([`fits`]).
    pub(crate) fn found_for(&self, account: Id, typed: &str) -> Vec<Address> {
        let key = Key::of(account, typed);
        if let Some((_, answer)) = self.found.iter().rev().find(|(k, _)| *k == key) {
            return answer.people.clone();
        }
        let Some(people) = self.whole_answer_for(&key) else { return Vec::new() };
        let typed = mailcraft_model::words::words(&key.typed);
        people.iter().filter(|who| fits(who, &typed)).cloned().collect()
    }

    /// An answer for a shorter start of the name that had all there were.
    fn whole_answer_for(&self, key: &Key) -> Option<&Vec<Address>> {
        self.found
            .iter()
            .filter(|(k, answer)| k.account == key.account && answer.whole && key.typed.starts_with(&k.typed))
            .max_by_key(|(k, _)| k.typed.len())
            .map(|(_, answer)| &answer.people)
    }

    /// Whether `key` is answered already, or is being asked.
    fn known(&self, key: &Key) -> bool {
        self.asking.as_ref().is_some_and(|a| a.key == *key) || self.found.iter().any(|(k, _)| k == key) || self.whole_answer_for(key).is_some()
    }

    #[cfg(test)]
    pub(crate) fn holds_token(&self, account: Id) -> bool {
        self.tokens.contains_key(&account)
    }

    /// Whether `account` looks nobody up until the owner has been to Microsoft's page for it: its
    /// sign-in doesn't cover it, or none is kept. The Options offer the page for these.
    pub(crate) fn page_needed(&self, account: Id) -> bool {
        self.consent_needed.contains(&account) || self.no_sign_in.contains(&account)
    }

    /// Everything of an account goes: its sign-in changed, the owner's page for it came back,
    /// or it went. A lookup under way for it went with what it had before: its answer is dropped
    /// when it comes (taken in, it could say once more that the page is needed, just after the
    /// page was agreed to: #2886 review).
    pub(crate) fn forget_account(&mut self, account: Id) {
        if let Some(asking) = self.asking.as_mut().filter(|asking| asking.key.account == account) {
            asking.overtaken = true;
        }
        self.tokens.remove(&account);
        self.found.retain(|(k, _)| k.account != account);
        self.consent_needed.remove(&account);
        self.no_sign_in.remove(&account);
        self.quiet_until.remove(&account);
        self.generation = self.generation.wrapping_add(1);
    }
}

/// Whether `who` could be meant by the words `typed` ([`mailcraft_model::words`], which counts
/// neither case nor accents): each of them starts a word of the name or of the address, in any
/// order. "anna smith" is Anna Maria Smith, "jose" is José, "lovelace a" is Ada Lovelace. (Typed
/// as one text against each word, a second word typed hid everybody, and an accent left out hid
/// the person it belongs to: #2886 review.)
fn fits(who: &Address, typed: &[String]) -> bool {
    let mut theirs = mailcraft_model::words::words(&who.name);
    theirs.extend(mailcraft_model::words::words(&who.email));
    typed.iter().all(|word| theirs.iter().any(|their| their.starts_with(word.as_str())))
}

/// The line of recipients being typed in would like `typed` looked up in `account`'s organisation
/// (it says so every time it is drawn; the window looks once the typing pauses).
pub(crate) fn want(ctx: &egui::Context, account: Id, typed: &str) {
    ctx.data_mut(|d| d.insert_temp(wanted_id(), (account, typed.to_string())));
}

/// What a line of recipients needs to show the organisation's people for a message from
/// `account`: which account's organisation, and what was found.
pub(crate) struct Org<'a> {
    pub(crate) account: Id,
    pub(crate) people: &'a OrgPeople,
}

/// The suggestions from this computer, `local`, with the organisation's people for `typed` after
/// them: each address once, [`MOST`] of the organisation's at most. Which of them are the
/// organisation's: the ones after the first `local.len()`.
pub(crate) fn merged(
    local: Vec<mailcraft_engine::cmd::compose::Suggestion>,
    org: &[Address],
) -> (Vec<mailcraft_engine::cmd::compose::Suggestion>, usize) {
    let shown = local.len();
    let mut all = local;
    for who in org.iter().take(MOST) {
        if all.iter().any(|known| known.email.eq_ignore_ascii_case(&who.email)) {
            continue;
        }
        all.push(mailcraft_engine::cmd::compose::Suggestion { name: who.name.clone(), email: who.email.clone(), contact: false });
    }
    (all, shown)
}

impl MailApp {
    /// The account whose organisation is asked for a message from `account`, when the owner has
    /// the choice on and it can be asked now: a Microsoft account that signs in (a shared
    /// mailbox's owner for a shared mailbox), and not a personal one.
    pub(crate) fn org_account(&self, account: Id) -> Option<Id> {
        if !self.ui.suggest_organisation || self.offline() || self.unconfirmed || self.data_removed {
            return None;
        }
        let mailbox = &self.session.mailbox;
        let a = mailbox.owner_of(account).or_else(|| mailbox.account(account))?;
        let signs_in = a.kind == AccountKind::Microsoft && !a.is_shared() && a.oauth.is_some();
        (signs_in && self.session.account_directory(a.id) != Directory::Personal).then_some(a.id)
    }

    /// Look for answers, and ask what the typing that paused wants. Once a frame.
    pub(crate) fn drive_org_people(&mut self, ctx: &egui::Context) {
        self.drive_org_people_at(ctx, crate::now_ms());
    }

    /// [`MailApp::drive_org_people`] at `now` (ms).
    pub(crate) fn drive_org_people_at(&mut self, ctx: &egui::Context, now: f64) {
        // Another mailbox: its accounts are other accounts, whatever their ids.
        if self.org_people.opening != self.session.openings() {
            self.org_people = OrgPeople { opening: self.session.openings(), ..OrgPeople::default() };
        }
        self.take_org_answer(ctx, now);
        let wanted = ctx.data_mut(|d| d.remove_temp::<(Id, String)>(wanted_id()));
        match wanted {
            Some((account, typed)) => self.want_org(ctx, account, typed, now),
            None => self.org_people.wanted = None,
        }
        // Nothing typed waits: an account whose sign-in is to be tried is tried.
        while self.org_people.asking.is_none() && self.org_people.wanted.is_none() {
            let Some(account) = self.org_people.probing.pop_front() else { break };
            if self.org_account(account) == Some(account) {
                self.ask_org(Key::of(account, ""), String::new(), now);
            }
        }
    }

    /// The line being typed in wants `typed` looked up in `account`'s organisation: asked once the
    /// typing has paused, when it isn't answered already.
    fn want_org(&mut self, ctx: &egui::Context, account: Id, typed: String, now: f64) {
        let key = Key::of(account, &typed);
        let since = match &self.org_people.wanted {
            Some((was, since)) if *was == key => *since,
            _ => now,
        };
        self.org_people.wanted = Some((key.clone(), since));
        // Counted on what is sent, not on the key: in small letters `İx` is three characters,
        // and two of them would have gone (#2886 review).
        let sent = mailcraft_host::people_lookup::sent(&typed).map_or(0, |sent| sent.chars().count());
        if sent < MIN_TYPED || self.org_people.known(&key) || self.org_account(account) != Some(account) {
            return;
        }
        let waited = now - since;
        if waited < PAUSE_MS {
            ctx.request_repaint_after(std::time::Duration::from_millis((PAUSE_MS - waited).max(1.0) as u64));
            return;
        }
        if self.org_people.asking.is_none() {
            self.ask_org(key, typed, now);
        }
    }

    /// Ask the organisation about `typed` for `key.account`, if it can be asked now.
    fn ask_org(&mut self, key: Key, typed: String, now: f64) {
        let account = key.account;
        if self.org_people.consent_needed.contains(&account) || self.org_people.quiet_until.get(&account).is_some_and(|until| now < *until) {
            return;
        }
        let Some(a) = self.session.mailbox.account(account).cloned() else { return };
        // (No host that looks people up: nothing is asked, and nothing is to be allowed.)
        if self.services.graph_people.is_none() {
            return;
        }
        let held = self
            .org_people
            .tokens
            .get(&account)
            .filter(|t| t.fresh(mailcraft_time::now()) && !t.someone_else(&a.email, a.login()))
            .map(|t| t.access.clone());
        let access = match held {
            Some(token) => Access::Held(token.to_string()),
            None => {
                let Some(oauth) = a.oauth.clone() else { return };
                let Some(refresh) = self.search_refresh(account) else {
                    // No sign-in of the account's is kept that a token could be had with (it
                    // was never signed in here, or its sign-in wasn't remembered): the owner's
                    // own page brings one, and the Options offer it (#2886 review: the choice
                    // stayed on with nothing suggested and nothing to press). Not while what
                    // was remembered is still being read: it isn't known yet.
                    if self.secret_read.is_none() && self.org_people.no_sign_in.insert(account) {
                        self.people_need_the_page(account);
                    }
                    return;
                };
                Access::Renew { oauth: Box::new(self.effective_oauth(oauth)), refresh }
            }
        };
        // (A token, or the sign-in one is had with: the page is needed for this no more.)
        self.org_people.no_sign_in.remove(&account);
        let Some(lookup) = &self.services.graph_people else { return };
        let held = matches!(access, Access::Held(_));
        let rx = lookup(PeopleLookup { account, typed, access, most: MOST });
        let signer = self.sign_in_now(account);
        self.org_people.asking = Some(Asking { key, held, signer, opening: self.session.openings(), overtaken: false, rx });
    }

    /// Take in the answer of the lookup under way, when it has come.
    fn take_org_answer(&mut self, ctx: &egui::Context, now: f64) {
        let Some(asking) = &self.org_people.asking else { return };
        let answer = match asking.rx.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        let Some(asking) = self.org_people.asking.take() else { return };
        let account = asking.key.account;
        // Asked with a sign-in the account no longer has: neither its token nor who it found is
        // the new one's.
        if asking.overtaken || !self.sign_in_still(Some(&asking.signer), account) {
            return;
        }
        let Some(found) = answer else {
            self.org_people.quiet_until.insert(account, now + QUIET_MS);
            return;
        };
        let Some(a) = self.session.mailbox.account(account).cloned().filter(|_| asking.opening == self.session.openings()) else { return };
        if let Some(tokens) = found.renewal.tokens
            && !tokens.someone_else(&a.email, a.login())
        {
            // The access token alone, for the session: the account's refresh token stays the one
            // its other jobs keep.
            self.org_people.tokens.insert(account, Tokens { refresh: String::new().into(), ..tokens });
        }
        if found.renewal.consent_needed {
            self.org_people.consent_needed.insert(account);
            return self.people_need_the_page(account);
        }
        // Microsoft takes the sign-in no more: no token is had with it, and the owner's own page
        // brings one, so the Options offer it and the status bar says so (#2886 review: nothing
        // said it, and nothing could be pressed). The account is left alone a while, as after
        // any lookup that came to nothing, and then tried again: once it has signed in again, as
        // its mail asks it to, that is enough.
        if found.renewal.sign_in_refused && self.org_people.no_sign_in.insert(account) {
            self.people_need_the_page(account);
        }
        match found.people {
            // (A sign-in tried, with nothing typed: it covers it, and nothing more is to be said.)
            Ok(_) if asking.key.typed.is_empty() => {}
            Ok(people) => {
                self.org_people.found.push_back((asking.key, Answer { people, whole: !found.more }));
                while self.org_people.found.len() > MAX_KEPT {
                    self.org_people.found.pop_front();
                }
                self.org_people.generation = self.org_people.generation.wrapping_add(1);
                ctx.request_repaint();
            }
            // A token that Graph doesn't take, or that doesn't cover it, goes. After one of
            // this session's, the next pause has one made for it (which says so when the owner's
            // page is needed). One made for this very lookup goes as well, and the account is
            // left alone a while: another would be no better. (Kept, it was tried once more
            // before it went: #2886 review.)
            Err(Why::TokenRefused | Why::Forbidden) => {
                self.org_people.tokens.remove(&account);
                if !asking.held {
                    self.org_people.quiet_until.insert(account, now + QUIET_MS);
                }
            }
            // "Not now, later": the token is as good as it was, and the account is left alone for
            // as long as Graph asked, never less than after any other failure.
            Err(Why::Busy(wait)) => {
                let asked = wait.map_or(0.0, |seconds| f64::from(seconds) * 1_000.0);
                self.org_people.quiet_until.insert(account, now + asked.clamp(QUIET_MS, MAX_QUIET_MS));
            }
            // Anything else leaves the account alone a while, with the token it has.
            Err(_) => {
                self.org_people.quiet_until.insert(account, now + QUIET_MS);
            }
        }
    }

    /// `account` looks nobody up until the owner has been to Microsoft's page for it
    /// ([`OrgPeople::page_needed`]): the Options offer the page, and the status bar says so, once
    /// for each account.
    fn people_need_the_page(&mut self, account: Id) {
        if self.org_people.told.insert(account) {
            self.status(tl!("To suggest people from your organisation, allow it in File › Options › Mail."));
        }
    }

    /// `ui.suggestOrganisation`: turn the suggestions from the organisation on or off. Off, what
    /// was found and the tokens for it go.
    fn suggest_organisation(&mut self, p: &Value) -> Result<Value, String> {
        let value = match p.get("value") {
            None => !self.ui.suggest_organisation,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("value must be a boolean".into()),
        };
        let was = std::mem::replace(&mut self.ui.suggest_organisation, value);
        if !value {
            self.org_people = OrgPeople { opening: self.session.openings(), ..OrgPeople::default() };
        } else if !was {
            let accounts: Vec<Id> =
                self.session.mailbox.account_rows().iter().map(|a| a.id).filter(|id| self.org_account(*id) == Some(*id)).collect();
            self.org_people.probing = accounts.into();
        }
        let waiting: Vec<Id> = self.org_people.consent_needed.union(&self.org_people.no_sign_in).copied().collect();
        Ok(json!({"value": value, "consentNeeded": waiting}))
    }

    /// `ui.connectPeople`: have the owner agree, on Microsoft's page, to this program looking up
    /// the people of their organisation (`People.Read`). Nothing else is asked for there.
    pub(crate) fn connect_people(&mut self, p: &Value) -> Result<Value, String> {
        let named = p.get("account").and_then(Value::as_u64);
        let first = || self.session.mailbox.suitable_account(None, |a| self.org_account(a.id) == Some(a.id)).map(|a| a.id);
        let Some(account) = named.or_else(first) else { return Err(tl!("No work or school account signs in with Microsoft").to_string()) };
        let Some(owner) = self.session.mailbox.account(account).cloned().filter(|a| a.kind == AccountKind::Microsoft && !a.is_shared()) else {
            return Err(tl!("This account doesn't sign in with Microsoft").to_string());
        };
        let Some(oauth) = owner.oauth.clone() else { return Err(tl!("This account doesn't sign in with Microsoft").to_string()) };
        self.people_next = true;
        let begun = self.begin_sign_in(account, oauth, &owner.email, String::new(), false, true);
        self.people_next = false;
        begun?;
        Ok(json!({"pending": "signIn", "account": account}))
    }

    /// The owner's page for looking people up came back for `account`, through the application
    /// `client`: with a token for it, the lookups go on; without, why not is said. Nothing else of
    /// the account changes.
    pub(crate) fn people_signed_in(&mut self, account: Id, client: String, answer: Result<Tokens, String>) {
        self.session.sync_status.clear();
        // The choice was turned off while the page was open: what it brings is for nothing now.
        // No token is kept, and nothing is said of suggestions that won't come (#2886 review).
        if !self.ui.suggest_organisation {
            return;
        }
        match answer {
            Ok(tokens) => {
                if self.signed_in_as_other(account, &tokens) {
                    return;
                }
                // A sign-in of this user's, through this application, that came back and is
                // taken in: the grant the account holds now, and a line that said it was
                // forgotten goes (#2633, as after any other page).
                self.microsoft_signed_in_with(account, client, &tokens.tenant);
                self.org_people.forget_account(account);
                self.org_people.told.remove(&account);
                self.org_people.tokens.insert(account, Tokens { refresh: String::new().into(), ..tokens });
                self.status(tl!("People from your organisation will be suggested while you address a message."));
            }
            Err(e) => {
                use crate::favorites_sync::{NEEDS_APPROVAL, REFUSED_BY_ORGANISATION, REFUSED_FOR_ACCOUNT};
                if [NEEDS_APPROVAL, REFUSED_BY_ORGANISATION, REFUSED_FOR_ACCOUNT].contains(&e.as_str()) {
                    self.status(tl!(&e));
                } else {
                    self.status(e);
                }
            }
        }
    }
}

/// File › Options › Mail: the choice, and a way to allow it for each account whose sign-in
/// doesn't let it look people up yet. Nothing is shown while no account signs in with Microsoft.
pub(crate) fn options(app: &mut MailApp, ui: &mut egui::Ui) {
    let microsoft: Vec<(Id, String)> = app
        .session
        .mailbox
        .account_rows()
        .iter()
        .filter(|a| a.kind == AccountKind::Microsoft && !a.is_shared())
        .map(|a| (a.id, a.email.clone()))
        .collect();
    if microsoft.is_empty() {
        return;
    }
    let mut on = app.ui.suggest_organisation;
    let about = tl!(
        "For a Microsoft 365 work or school account: as you type a name in To, Cc or Bcc, what you have typed is looked up in your organisation's directory through Microsoft Graph, after the suggestions from this computer. Nothing is looked up while this is off."
    );
    let resp = ui.checkbox(&mut on, tl!("Suggest people from your organisation while addressing")).on_hover_text(about);
    app.hit.add("suggestOrganisation", 0, resp.rect);
    if resp.changed()
        && let Err(e) = app.run("ui.suggestOrganisation", json!({"value": on}))
    {
        app.status(e);
    }
    if !on {
        return;
    }
    for (account, email) in microsoft {
        if !app.org_people.page_needed(account) {
            continue;
        }
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            let link = ui
                .link(crate::i18n::fmt(tl!("Allow for {account}"), &[("account", &email)]))
                .on_hover_text(tl!("Sign in with Microsoft once more to let MailCraft look up people in your organisation. Nothing else changes."));
            app.hit.add("connectPeople", account, link.rect);
            if link.clicked()
                && let Err(e) = app.run("ui.connectPeople", json!({"account": account}))
            {
                app.status(e);
            }
        });
    }
}

/// The `ui.*` commands of the suggestions from the organisation; `None` for any other.
pub(crate) fn ui_command(app: &mut MailApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    Some(match id {
        "ui.suggestOrganisation" => app.suggest_organisation(p),
        "ui.connectPeople" => app.connect_people(p),
        _ => return None,
    })
}
