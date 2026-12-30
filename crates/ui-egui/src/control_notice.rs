// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The line above the status bar that says the control channel was asked for without a port
//! number, so agents and scripts can't connect. A program started from a shortcut has no other
//! place to say it.

use egui::Ui;
use serde_json::{Value, json};

use crate::MailApp;

/// The line, for as long as the owner hasn't put it away; it names what was given (`--control`, or
/// the variable that does the same).
pub(crate) fn bar(app: &mut MailApp, ui: &mut Ui) {
    let Some(given) = app.control_unread else { return };
    let said = crate::i18n::fmt(tl!("{option} needs a port number, such as 7991. Agents and scripts can't connect."), &[("option", given)]);
    crate::updates::bar(app, ui, "control_unread", &said, &[("controlNoticeOk", tl!("OK"), false)], |app, _| {
        let _ = app.run("ui.dismissControlNotice", json!({}));
    });
}

/// `ui.dismissControlNotice`: puts the line away for this run.
pub(crate) fn dismiss(app: &mut MailApp) -> Result<Value, String> {
    Ok(json!({"dismissed": app.control_unread.take().is_some()}))
}

#[cfg(test)]
#[path = "control_notice_tests.rs"]
mod tests;
