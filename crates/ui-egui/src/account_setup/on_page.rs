// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Account Settings on File › Accounts' Connection tab (#798): the same form as the window's, with
//! its fields laid out by the page, one control at a time, each beside its label. What a frame of
//! the form does (taking in what the host answered, Enter for Save, what a button asked of it) is
//! [`AccountSetup::show_on_page`]'s; what each field holds, and the password above all, stays the
//! form's own.

use egui::{Response, TextEdit, Ui};
use mailcraft_model::{AccountKind, OAuthProvider, Security};

use super::{AccountSetup, Action, FIELD_MARGIN, LINE, Page, SECRET, google_conversion_ready, password_id, secret_field, server_line};
use crate::MailApp;
use crate::forms::kit::{Pass, field_id};
use crate::secret_field::Watch;

/// A way to sign in with Google that the settings offer: reconnecting an account that signs in
/// with Google, or switching a Gmail account from its app password to Google's sign-in.
pub(crate) struct GoogleChoice {
    /// What its button says.
    pub(crate) button: &'static str,
    /// What it does, in a sentence.
    pub(crate) about: &'static str,
    /// Why it can't be done now, when it can't.
    pub(crate) why_not: Option<&'static str>,
    /// What its button asks of the form.
    pub(crate) action: Action,
}

impl AccountSetup {
    /// A frame of the settings on the page: what the host answered is taken in, then `lay` lays
    /// the fields out and answers what one of its buttons asked (a Google sign-in), else Enter in
    /// a field asks for Save, as in the window. `true` when the form is done (saved); a form that
    /// went past its settings (a sign-in) is the window's to show, and nothing is laid out for it.
    pub(crate) fn show_on_page(
        &mut self,
        app: &mut MailApp,
        ui: &mut Ui,
        lay: impl FnOnce(&mut AccountSetup, &mut MailApp, &mut Ui, &mut Pass) -> Option<Action>,
    ) -> bool {
        if self.ctx.is_none() {
            self.ctx = Some(ui.ctx().clone());
            self.sweep(app);
        }
        self.poll(app);
        if self.done {
            return true;
        }
        if self.busy() {
            crate::software::repaint_after(ui.ctx(), std::time::Duration::from_millis(100));
        }
        if self.page != Page::Settings {
            return false;
        }
        let mut pass = Pass::new(ui, &app.session, &mut self.focus);
        // An account a newer MailCraft added, or a shared mailbox, has nothing to change here:
        // what the window says of it, it says here.
        let asked = if self.newer || self.shared.is_some() {
            self.settings_page(app, ui, &mut pass)
        } else {
            lay(self, app, ui, &mut pass).or_else(|| pass.submit.then_some(Action::Go))
        };
        asked.is_some_and(|action| self.act(app, action))
    }

    /// Whether an IMAP account leaves the copy of what it sends for its server to keep, as it
    /// can be changed (`skipSentAppend`, #2326); `None` for any other account.
    pub(crate) fn skip_sent_append_mut(&mut self) -> Option<&mut bool> {
        self.skip_sent_append.as_mut()
    }

    /// Whether the settings are of an account kept in step through Microsoft Graph, which has no
    /// user name or mail servers of its own ([`mailcraft_model::Mailbox::is_graph`]).
    pub(crate) fn is_graph(&self) -> bool {
        self.graph
    }

    /// Whether a new password can be typed here: the account signs in with one, and this build
    /// has something that uses it.
    pub(crate) fn can_change_password(&self, app: &MailApp) -> bool {
        self.oauth.is_none()
            && if self.ews.is_some() {
                app.services.ews_setup.is_some() || app.services.ews.is_some()
            } else {
                app.services.test_account.is_some() || app.services.sync.is_some()
            }
    }

    /// Who the account signs in with on their own page; `None` for a password.
    pub(crate) fn signs_in_with(&self) -> Option<OAuthProvider> {
        self.oauth.as_ref().map(|oauth| oauth.provider)
    }

    /// What went wrong, in the interface language; empty when nothing did.
    pub(crate) fn error(&self) -> &str {
        &self.error
    }

    /// The password, masked, as wide as the row's control: the window's own field (shown only
    /// while its eye is clicked, never copied or spoken), named by `label`.
    pub(crate) fn password_input(&mut self, app: &MailApp, ui: &mut Ui, pass: &mut Pass, label: egui::Id) -> Response {
        let resp = secret_field::field(ui, &mut self.password.0, &mut self.reveal, app.secret_watch(), FIELD_MARGIN, |edit| {
            edit.id(password_id()).char_limit(SECRET).hint_text(tl!("Leave empty to keep the one in use"))
        });
        pass.field(&resp);
        resp.labelled_by(label)
    }

    /// The user name, `width` points wide, named by `label`.
    pub(crate) fn user_name_input(&mut self, ui: &mut Ui, pass: &mut Pass, width: f32, label: egui::Id) -> Response {
        let edit = TextEdit::singleline(&mut self.username)
            .id(field_id(("account", "username")))
            .desired_width(width)
            .margin(FIELD_MARGIN)
            .char_limit(LINE)
            .hint_text(tl!("Usually the whole address"));
        let resp = crate::text_menu::field(ui.add(edit));
        pass.field(&resp);
        resp.labelled_by(label)
    }

    /// The incoming server: its name, its port and how the connection is encrypted, in one line
    /// as wide as the row's control, named by `label`.
    pub(crate) fn incoming_input(&mut self, ui: &mut Ui, pass: &mut Pass, label: egui::Id) {
        server_line(ui, pass, "incoming", &mut self.incoming, "imap.example.org", (993, 143), Some(label));
    }

    /// The outgoing server, as [`AccountSetup::incoming_input`].
    pub(crate) fn outgoing_input(&mut self, ui: &mut Ui, pass: &mut Pass, label: egui::Id) {
        server_line(ui, pass, "outgoing", &mut self.outgoing, "smtp.example.org", (465, 587), Some(label));
    }

    /// Whether neither server is reached without encryption (an account that came with one, on
    /// this computer, shows it).
    pub(crate) fn is_encrypted(&self) -> bool {
        [&self.incoming, &self.outgoing].iter().all(|server| server.host.trim().is_empty() || server.security != Security::None)
    }

    /// Whether the outgoing server may be one that takes mail without a sign-in (a relay, #836):
    /// the account signs in with a password, and has an outgoing server.
    pub(crate) fn has_relay_choice(&self) -> bool {
        self.oauth.is_none() && !self.outgoing.host.trim().is_empty()
    }

    /// Whether the outgoing server is said to take mail without a sign-in, or to sign in with a
    /// user name and password of its own (#1089): then its choices are in view.
    pub(crate) fn is_relay(&self) -> bool {
        self.outgoing_without_sign_in || self.outgoing_own_sign_in
    }

    /// "My outgoing server needs no sign-in", what it is for, and what its test checks while it
    /// is ticked; then "My outgoing server uses different sign-in details" (#1089), with its user
    /// name and password while it is ticked, as the window has them. The two can't both be on.
    pub(crate) fn relay_input(&mut self, ui: &mut Ui, pass: &mut Pass, watch: Watch) {
        let tick = ui.checkbox(&mut self.outgoing_without_sign_in, tl!("My outgoing server needs no sign-in"));
        if tick.changed() && self.outgoing_without_sign_in {
            self.outgoing_own_sign_in = false;
        }
        pass.field(&tick);
        let mut said = vec![tl!("For a relay that takes mail without a password: it is never sent yours.")];
        if self.outgoing_without_sign_in {
            said.push(tl!(
                "The connection test only checks that this server answers. If it does want a sign-in, the first message you send says so."
            ));
        }
        for text in said {
            ui.add(egui::Label::new(egui::RichText::new(text).font(crate::theme::regular(12.0)).color(pass.t.text_dim)).wrap());
        }
        ui.add_space(6.0);
        let tick = ui
            .checkbox(&mut self.outgoing_own_sign_in, tl!("My outgoing server uses different sign-in details"))
            .on_hover_text(tl!("For a server that wants a user name and password of its own, such as another provider's relay."));
        if tick.changed() && self.outgoing_own_sign_in {
            self.outgoing_without_sign_in = false;
        }
        pass.field(&tick);
        if self.outgoing_own_sign_in {
            super::field(
                ui,
                pass,
                "outgoingUsername",
                tl!("Outgoing user name"),
                &mut self.outgoing_username,
                tl!("The name the outgoing server knows you by"),
                LINE,
            );
            super::caption(ui, tl!("Outgoing password"), &pass.t);
            let resp = secret_field::field(ui, &mut self.outgoing_password.0, &mut self.outgoing_reveal, watch, FIELD_MARGIN, |edit| {
                edit.id(super::outgoing_password_id()).char_limit(SECRET).hint_text(tl!("Leave empty to keep the one in use"))
            });
            pass.field(&resp);
            let note = tl!(
                "The system's credential store keeps it for next time when you let MailCraft remember sign-ins. It is never written to the mailbox."
            );
            ui.add(egui::Label::new(egui::RichText::new(note).font(crate::theme::regular(12.0)).color(pass.t.text_dim)).wrap());
        }
    }

    /// The application (client) ID the provider's sign-in goes by, `width` points wide, named by
    /// `label`; empty uses the one in File › Options.
    pub(crate) fn client_id_input(&mut self, ui: &mut Ui, pass: &mut Pass, width: f32, label: egui::Id) -> Response {
        let edit = TextEdit::singleline(&mut self.client_id)
            .id(field_id(("account", "clientId")))
            .desired_width(width)
            .margin(FIELD_MARGIN)
            .char_limit(200)
            .hint_text(tl!("The one in File › Options"));
        let resp = crate::text_menu::field(ui.add(edit));
        pass.field(&resp);
        resp.labelled_by(label)
    }

    /// The Microsoft directory the account signs in to, as [`AccountSetup::client_id_input`].
    pub(crate) fn tenant_input(&mut self, ui: &mut Ui, pass: &mut Pass, width: f32, label: egui::Id) -> Response {
        let edit = TextEdit::singleline(&mut self.tenant)
            .id(field_id(("account", "tenant")))
            .desired_width(width)
            .margin(FIELD_MARGIN)
            .char_limit(64)
            .hint_text("common");
        let resp = crate::text_menu::field(ui.add(edit));
        pass.field(&resp);
        resp.labelled_by(label)
    }

    /// The way to sign in with Google these settings offer, if any: Reconnect with Google for an
    /// account that signs in with Google, Switch to Google sign-in for a Gmail account on an app
    /// password. Each waits until nothing here is unsaved, as in the window.
    pub(crate) fn google_choice(&self, app: &MailApp) -> Option<GoogleChoice> {
        let can_sign_in = app.services.sign_in.is_some();
        let configured = app.google_registration_ready();
        let unchanged = self.unchanged();
        if self.edit.is_some() && self.signs_in_with() == Some(OAuthProvider::Google) && can_sign_in {
            let why_not = if !configured {
                Some(tl!("Google sign-in is not configured for this build."))
            } else if !unchanged {
                Some(tl!("Save or discard changes here before reconnecting."))
            } else {
                None
            };
            return Some(GoogleChoice {
                button: tl!("Reconnect with Google"),
                about: tl!("Reconnect with Google if your sign-in expired or was revoked. Your downloaded mail and account settings stay in place."),
                why_not,
                action: Action::GoogleReconnect,
            });
        }
        let saved = self.edit.as_ref().and_then(|edit| app.session.mailbox.account(edit.id)).filter(|account| {
            account.oauth.is_none()
                && account.kind == AccountKind::Imap
                && account.incoming.as_ref().is_some_and(|server| server.host.trim().eq_ignore_ascii_case("imap.gmail.com"))
        })?;
        if self.oauth.is_some() || !can_sign_in {
            return None;
        }
        let why_not = if !google_conversion_ready(saved) {
            Some(tl!("To switch, first save Google's standard IMAP and SMTP servers and an email-matching user name."))
        } else if !unchanged {
            Some(tl!("Save or discard changes here before switching sign-in methods."))
        } else if !configured {
            Some(tl!("MailCraft's Google Desktop registration is not yet configured for this build."))
        } else {
            None
        };
        Some(GoogleChoice {
            button: tl!("Switch to Google sign-in"),
            about: tl!(
                "Switching to Google sign-in keeps your downloaded messages and folders. Your current app password stays in use unless Google signs in as this same account."
            ),
            why_not,
            action: Action::ConvertToGoogle,
        })
    }
}
