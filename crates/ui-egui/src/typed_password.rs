// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the owner typed in the box that asks for a password, while a Send/Receive is under way.
//!
//! Mail goes on coming in behind an open dialog ([`MailApp::auto_sync`]), so a run of another account
//! may be at work as the box is answered, and only one starts at a time. The answer waits for that one
//! here, in memory, and its own run comes before anything else.

use mailcraft_model::secret::Secret;
use mailcraft_model::{Account, Id};
use serde_json::{Value, json};

use crate::MailApp;
use crate::dialogs::Dialog;

/// An answer of [`Dialog::Password`], as it goes with the account's Send/Receive.
pub(crate) struct TypedPassword {
    pub(crate) account: Id,
    /// Empty: try again with the password MailCraft has.
    pub(crate) password: Secret,
    /// The outgoing server's own.
    pub(crate) outgoing: bool,
    /// The account as it was asked for: what was typed goes to no other server or user name.
    pub(crate) asked_for: Option<Box<Account>>,
}

impl MailApp {
    /// The owner answered the box: the account's Send/Receive starts with it, now or once the one
    /// under way has ended.
    pub(crate) fn password_answered(&mut self, typed: TypedPassword) -> Result<Value, String> {
        if !self.still_asked_for(typed.account, typed.asked_for.as_deref()) {
            return Err(crate::of_the_mailbox::changed_since());
        }
        if self.sync_would_wait() {
            let account = typed.account;
            self.typed_passwords.retain(|other| (other.account, other.outgoing) != (account, typed.outgoing));
            self.typed_passwords.push(typed);
            return Ok(json!({"pending": "sync", "account": account}));
        }
        let TypedPassword { account, password, outgoing, .. } = typed;
        let mut params = json!({"account": account});
        if !password.is_empty() {
            params[if outgoing { "smtpPassword" } else { "password" }] = json!(password.as_str());
        }
        self.execute("ui.sync", params)
    }

    /// Nothing is under way: the first answer that waited goes. Whether there was one.
    pub(crate) fn typed_password_next(&mut self) -> bool {
        if self.typed_passwords.is_empty() {
            return false;
        }
        let typed = self.typed_passwords.remove(0);
        if let Err(e) = self.password_answered(typed) {
            self.status(e);
        }
        true
    }

    /// Whether the open dialog keeps a Send/Receive from starting by itself. Only one does: the switch
    /// to Microsoft Graph while it offers to go without what waits for the server, as that answer can't
    /// be taken beside a run ([`MailApp::switch_to_graph`]).
    pub(crate) fn dialog_holds_runs(&self) -> bool {
        matches!(&self.dialog, Some(Dialog::GraphSwitch { account })
            if mailcraft_engine::cmd::graph_switch::waiting(&self.session, *account) > 0)
    }
}
