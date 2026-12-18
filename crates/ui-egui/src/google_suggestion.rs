// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A suggestion to move a Google account off its app password (#984). A Gmail or Google
//! Workspace account that still signs in with an app password is offered Google sign-in in a
//! small window of its own: nothing behind it is held (no shade, no input taken), mail keeps
//! coming, and it can be closed. **Switch to Google sign-in** opens the account's settings and
//! starts the conversion that is there already; **Not now** closes it for this run; **Don't show
//! this again** is kept in the settings for that address alone, so that an account added later
//! is still asked once.
//!
//! It is put only by the window's own frame ([`offer`]): never by a command, the CLI, MCP or
//! the control channel. Once per account per run, one account at a time, never over a dialog,
//! a sign-in under way or a mailbox whose servers aren't confirmed, and only where this build can
//! sign in with Google. Nothing is sent anywhere by it.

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

/// The next account to suggest Google sign-in for now, if any.
pub(crate) fn due(app: &MailApp) -> Option<Id> {
    if app.google_suggestion.on_screen.is_some()
        || app.dialog.is_some()
        || app.signing_in.is_some()
        || app.opening.is_some()
        || app.data_removed
        || app.is_unconfirmed()
        || !app.google_registration_ready()
    {
        return None;
    }
    app.session.mailbox.accounts.iter().map(|a| a.id).find(|id| !app.google_suggestion.put.contains(id) && wanted(app, *id))
}

/// Put the window up when it is due (the window's frame only).
pub(crate) fn offer(app: &mut MailApp) {
    if let Some(id) = due(app) {
        app.google_suggestion.put.insert(id);
        app.google_suggestion.on_screen = Some(id);
        app.google_suggestion.never = false;
    }
}

/// `ui.dismissGoogleSignInSuggestion`: closes the window; with `forGood`, its address is not
/// suggested again.
pub(crate) fn dismiss(app: &mut MailApp, p: &Value) -> Result<Value, String> {
    let Some(id) = app.google_suggestion.on_screen.take() else { return Ok(json!({"dismissed": false})) };
    let for_good = p.get("forGood").and_then(Value::as_bool).unwrap_or(false);
    if for_good && let Some(a) = app.session.mailbox.account(id) {
        let k = key(&a.email);
        if !app.ui.google_suggestion_off.contains(&k) {
            app.ui.google_suggestion_off.push(k);
            let over = app.ui.google_suggestion_off.len().saturating_sub(MAX_KEPT);
            app.ui.google_suggestion_off.drain(..over);
        }
    }
    Ok(json!({"dismissed": true, "forGood": for_good}))
}

/// Switch to Google sign-in: the account's settings, with the switch it offers started.
fn switch(app: &mut MailApp, id: Id) {
    if app.run("ui.dialog", json!({"name": "account", "id": id})).is_err() {
        return;
    }
    app.with_account_dialog(|setup, app| setup.act(app, crate::account_setup::Action::ConvertToGoogle));
}

/// The window, while it is on screen. Hidden (and kept) while a dialog is up.
pub(crate) fn show(app: &mut MailApp, ctx: &egui::Context) {
    offer(app);
    let Some(id) = app.google_suggestion.on_screen else { return };
    if app.dialog.is_some() {
        return;
    }
    // (The account went, or was switched some other way.)
    let Some(address) = app.session.mailbox.account(id).filter(|_| wanted(app, id)).map(|a| a.email.trim().to_string()) else {
        app.google_suggestion.on_screen = None;
        return;
    };
    let t = Tokens::get(ctx);
    let (mut open, mut go, mut later) = (true, false, false);
    let mut never = app.google_suggestion.never;
    egui::Window::new(egui::RichText::new(tl!("Switch to Google sign-in?")).font(semibold(14.0)))
        .id(egui::Id::unique("google_sign_in_suggestion"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, -40.0))
        .default_width(440.0)
        .min_width(440.0)
        .max_width(440.0)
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
                    "With Google sign-in, MailCraft keeps no password for this account, only access that Google gave to MailCraft. Google's own checks, such as 2-Step Verification, apply when you sign in, and you can remove MailCraft's access alone from your Google Account's security page."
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
    if go || later || !open {
        let _ = app.run("ui.dismissGoogleSignInSuggestion", json!({"forGood": never}));
    }
    if go {
        switch(app, id);
    }
}

#[cfg(test)]
#[path = "google_suggestion_tests.rs"]
mod tests;
