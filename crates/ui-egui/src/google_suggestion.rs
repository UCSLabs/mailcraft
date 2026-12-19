// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A suggestion to move a Google account off its app password (#984). A Gmail or Google
//! Workspace account that still signs in with an app password is offered Google sign-in in a
//! small window of its own: nothing behind it is held (no shade, no input taken), mail keeps
//! coming, and it can be closed. **Switch to Google sign-in** opens the account's settings and
//! starts the conversion that is there already; **Not now** (or Escape) closes it until the
//! mailbox is next opened; **Don't show this again** is kept in the settings for that address alone, so that an account added later
//! is still asked once. Ticked when Switch is pressed, it is kept only once Google sign-in has
//! taken the account's place: a switch called off or refused, or its settings closed before it
//! worked, leaves it able to come back.
//!
//! It is put only by the window's own frame ([`offer`]): never by a command, the CLI, MCP or
//! the control channel. Once per account each time a mailbox is opened, one account at a time, never over a dialog,
//! a sign-in under way or a mailbox whose servers aren't confirmed, and only where this build can
//! sign in with Google; while one of those holds, a window already up is hidden and kept. It
//! goes with the mailbox: another one put in its place may reuse its account ids. Nothing is sent
//! anywhere by it.

use std::collections::HashSet;

use egui::{Align2, vec2};
use mailcraft_model::{AccountKind, Id};
use serde_json::{Value, json};

use crate::MailApp;
use crate::theme::{Tokens, semibold};
use crate::widgets::{plain_button, primary_button};

/// The most addresses kept for Don't show this again.
pub(crate) const MAX_KEPT: usize = 200;

/// The suggestion's state for this run.
#[derive(Default)]
pub(crate) struct Suggestion {
    /// The account the window is about, while it is on screen.
    pub(crate) on_screen: Option<Id>,
    /// The accounts it has been put for in this run.
    pub(crate) put: HashSet<Id>,
    /// Don't show this again, ticked.
    pub(crate) never: bool,
    /// The account Switch was pressed for with Don't show this again ticked: its address is kept
    /// only when its Google sign-in succeeds ([`switched`]).
    pub(crate) switching: Option<Id>,
    /// How many times it has been put up in this run, kept when the mailbox is replaced: which
    /// one an agent's question about it was about ([`on_screen`]).
    pub(crate) puts: u64,
}

/// How an address is kept in the settings.
fn key(address: &str) -> String {
    address.trim().to_lowercase()
}

/// Whether `account` is a Google account on an app password that this build could switch to
/// Google sign-in, and the owner hasn't said Don't show this again for its address.
pub(crate) fn wanted(app: &MailApp, account: Id) -> bool {
    let Some(a) = app.session.mailbox.account(account) else { return false };
    a.kind == AccountKind::Imap
        && a.goa.is_none()
        && !a.is_shared()
        && !a.email.trim().is_empty()
        && crate::account_setup::google_conversion_ready(a)
        && !app.ui.google_suggestion_off.contains(&key(&a.email))
}

/// Whether the window is held back now: it is neither put up nor shown.
fn held(app: &MailApp) -> bool {
    app.dialog.is_some()
        || app.signing_in.is_some()
        || app.opening.is_some()
        || app.data_removed
        || app.is_unconfirmed()
        || !app.google_registration_ready()
}

/// The next account to suggest Google sign-in for now, if any.
pub(crate) fn due(app: &MailApp) -> Option<Id> {
    if app.google_suggestion.on_screen.is_some() || held(app) {
        return None;
    }
    app.session.mailbox.accounts.iter().map(|a| a.id).find(|id| !app.google_suggestion.put.contains(id) && wanted(app, *id))
}

/// Put the window up when it is due (the window's frame only).
pub(crate) fn offer(app: &mut MailApp) {
    if let Some(id) = due(app) {
        app.google_suggestion.put.insert(id);
        app.google_suggestion.on_screen = Some(id);
        app.google_suggestion.puts = app.google_suggestion.puts.wrapping_add(1);
        app.google_suggestion.never = false;
    }
}

/// The suggestion the owner can see now, as an agent's question about dismissing it is bound to
/// it: the account it is about, which time it was put up, and the address (as [`key`] keeps it)
/// Don't show this again would be kept for. `None` while it is held back ([`held`]) or its account
/// no longer wants it. A yes reaches that one alone: never one put up later, one hidden since, or
/// the account under another address (CodeRabbit on #3004).
pub(crate) fn on_screen(app: &MailApp) -> Option<(Id, u64, String)> {
    let id = app.google_suggestion.on_screen?;
    if held(app) || !wanted(app, id) {
        return None;
    }
    let address = app.session.mailbox.account(id).map(|a| key(&a.email))?;
    Some((id, app.google_suggestion.puts, address))
}

/// Start the suggestion afresh for another mailbox, whose account ids may name others.
pub(crate) fn reset(app: &mut MailApp) {
    app.google_suggestion = Suggestion { puts: app.google_suggestion.puts, ..Default::default() };
}

/// Keep `account`'s address for Don't show this again.
fn remember(app: &mut MailApp, account: Id) {
    let Some(a) = app.session.mailbox.account(account) else { return };
    let k = key(&a.email);
    if !app.ui.google_suggestion_off.contains(&k) {
        app.ui.google_suggestion_off.push(k);
        let over = app.ui.google_suggestion_off.len().saturating_sub(MAX_KEPT);
        app.ui.google_suggestion_off.drain(..over);
    }
}

/// The settings' list as read from a file: addresses only (at most 254 characters), kept as
/// [`key`] keeps them, once each, the newest [`MAX_KEPT`].
pub(crate) fn sane(list: &mut Vec<String>) {
    let mut seen = HashSet::new();
    // (An over-long entry is dropped before it is copied: at most 4 bytes a character.)
    let mut kept: Vec<String> =
        list.iter().rev().filter(|a| a.len() <= 254 * 4).map(|a| key(a)).filter(|a| a.chars().count() <= 254 && seen.insert(a.clone())).collect();
    kept.truncate(MAX_KEPT);
    kept.reverse();
    *list = kept;
}

/// `ui.dismissGoogleSignInSuggestion {"account", "forGood"?}`: closes the window when it is about
/// `account` and the owner can see it ([`on_screen`]: so that an answer given for one account
/// never closes another's, nor one held back, which is kept to come back); with `forGood`, its
/// address is not suggested again.
pub(crate) fn dismiss(app: &mut MailApp, p: &Value) -> Result<Value, String> {
    let Some(account) = p.get("account").and_then(Value::as_u64) else { return Err("account is required".into()) };
    if on_screen(app).map(|(on, ..)| on) != Some(account) {
        return Ok(json!({"dismissed": false}));
    }
    app.google_suggestion.on_screen = None;
    let for_good = p.get("forGood").and_then(Value::as_bool).unwrap_or(false);
    if for_good {
        remember(app, account);
    }
    Ok(json!({"dismissed": true, "forGood": for_good}))
}

/// `account` now signs in with Google (the switch in its settings succeeded): Don't show this
/// again, ticked when Switch was pressed for it, is kept now.
pub(crate) fn switched(app: &mut MailApp, account: Id) {
    if app.google_suggestion.switching == Some(account) {
        app.google_suggestion.switching = None;
        remember(app, account);
    }
}

/// The account dialog's Google sign-in ended without switching (refused, called off): a tick
/// given with Switch is not kept for a later switch the owner didn't start from here.
pub(crate) fn switch_ended(app: &mut MailApp) {
    app.google_suggestion.switching = None;
}

/// Switch to Google sign-in (the window's button): the account's settings, with the switch they
/// offer started, and the window closed. When the settings can't be opened, the window stays
/// and says why: nothing is dismissed for a switch that was never offered (James-Chapman on #3004).
pub(crate) fn switch(app: &mut MailApp, id: Id, never: bool) {
    if let Err(e) = app.run("ui.dialog", json!({"name": "account", "id": id})) {
        app.status(e);
        return;
    }
    // (Closed directly: with the settings up it is held back, which the command refuses.)
    app.google_suggestion.on_screen = None;
    // Don't show this again is kept only once the switch has succeeded ([`switched`]).
    app.google_suggestion.switching = never.then_some(id);
    if app.with_account_dialog(|setup, app| setup.act(app, crate::account_setup::Action::ConvertToGoogle)).is_none() {
        switch_ended(app);
        app.status(tl!("Couldn't open the account's settings"));
    }
}

/// The window, while it is on screen. Hidden (and kept) while it is held back ([`held`]).
pub(crate) fn show(app: &mut MailApp, ctx: &egui::Context) {
    // The switch ended before it worked ([`switch_ended`]): the account's settings closed, or
    // they no longer wait for it (called off, or put back to the app password, there).
    if let Some(account) = app.google_suggestion.switching
        && !matches!(&app.dialog, Some(crate::dialogs::Dialog::Form(crate::forms::Form::Account(setup))) if setup.switching_to_google(account))
    {
        switch_ended(app);
    }
    offer(app);
    let Some(id) = app.google_suggestion.on_screen else { return };
    if held(app) {
        return;
    }
    // (The account went, or was switched some other way.)
    let Some(address) = app.session.mailbox.account(id).filter(|_| wanted(app, id)).map(|a| mailcraft_names::shown(&a.email, 254)) else {
        app.google_suggestion.on_screen = None;
        return;
    };
    let t = Tokens::get(ctx);
    let window = egui::Id::unique("google_sign_in_suggestion");
    // Escape is Not now, whatever is ticked: nothing is kept for good without a click.
    if crate::keys::take_escape_any(ctx, egui::LayerId::new(egui::Order::Middle, window)) {
        if let Err(e) = app.run("ui.dismissGoogleSignInSuggestion", json!({"account": id})) {
            app.status(e);
        }
        return;
    }
    let width = 440.0_f32.min(ctx.content_rect().width() - 16.0).max(0.0);
    let (mut open, mut go, mut later) = (true, false, false);
    let mut never = app.google_suggestion.never;
    egui::Window::new(egui::RichText::new(tl!("Switch to Google sign-in?")).font(semibold(14.0)))
        .id(window)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        // (Not anchored: it can be moved off what the owner is reading.)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center() - vec2(0.0, 40.0))
        // (Never wider than the window at a large interface size.)
        .default_width(width)
        .min_width(width)
        .max_width(width)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let first = crate::i18n::fmt(
                tl!(
                    "{address} signs in with an app password: a 16-character code that gives full access to your mail, from anywhere it is used, until it is revoked. Google recommends its own sign-in instead."
                ),
                &[("address", &address)],
            );
            ui.label(egui::RichText::new(first).color(t.text));
            ui.label(
                egui::RichText::new(tl!(
                    "With Google sign-in, MailCraft keeps no password for this account's mail, only access that Google gave to MailCraft. Google's own checks, such as 2-Step Verification, apply when you sign in, and you can remove MailCraft's access alone from your Google Account's security page."
                ))
                .color(t.text),
            );
            ui.checkbox(&mut never, tl!("Don't show this again for this account"));
            ui.add_space(4.0);
            crate::dialogs::button_row(ui, |ui| {
                later = plain_button(ui, tl!("Not now")).clicked();
                go = primary_button(ui, tl!("Switch to Google sign-in"), true).clicked();
            });
        });
    app.google_suggestion.never = never;
    if (later || !open)
        && let Err(e) = app.run("ui.dismissGoogleSignInSuggestion", json!({"account": id, "forGood": never}))
    {
        app.status(e);
    }
    if go {
        switch(app, id, never);
    }
}

#[cfg(test)]
#[path = "google_suggestion_tests.rs"]
mod tests;
