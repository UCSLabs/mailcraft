// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Accounts › Connection (#798): how the account signs in and where its servers are, as
//! cards, laid out for its kind: Sign-in (where it stands, and how it signs in), its mail servers
//! or its server's certificate, its calendar and contacts server where that feature is on, and,
//! folded away, Advanced. The fields are Account Settings' own ([`AccountSetup`]): their changes
//! wait for the page's Save. A sign-in, a check of the servers or a certificate they start goes on
//! in the Account Settings window, as from File › Info before.
//!
//! Also the other addresses an account sends from ([`aliases_card`]), which General shows and
//! which change at once.

use egui::{Align, RichText, Sense, Stroke, Ui, vec2};
use mailcraft_model::{Account, EwsServer, Id, JmapServer, OAuthProvider, SenderKind};
use serde_json::json;

use super::Form;
use super::general::{card, row};
use crate::MailApp;
use crate::account_setup::senders::{Row as Sender, Senders};
use crate::account_setup::{AccountSetup, Action, GoogleChoice};
use crate::dialogs::Dialog;
use crate::forms::kit::{self, Pass};
use crate::server_sync::Perm;
use crate::theme::{Tokens, regular, semibold};

/// How wide a field is beside its label: as wide as General's.
const FIELD_W: f32 = 264.0;
/// How wide a wide row's control is (a server's name, port and encryption; an address).
const WIDE_W: f32 = 430.0;
/// Below this width, a wide row's control goes under its label.
const WIDE_MIN: f32 = 620.0;
/// The height of a row's control.
const CONTROL_H: f32 = 30.0;

/// What the tab says of the account, read before anything on it is drawn.
struct Facts {
    /// Why the account needs the owner, when something says so: a certificate that waits for
    /// their decision, a sign-in Microsoft wants once more, what the last Send/Receive found wrong,
    /// or what General's Local / Server marks as needing attention.
    attention: Option<String>,
    /// Check Calendar Connection is offered: the account's calendar is kept with Microsoft, and
    /// this build can reach it.
    checks_calendar: bool,
    /// The shared mailboxes' and calendars' part of keeping in step with Outlook, while something
    /// of it waits: what it says, and whether it can be asked for again.
    shared: Option<(String, bool)>,
    /// The server's certificate waits for the owner's decision (an Exchange server account).
    certificate_waits: bool,
    /// How an Exchange server account's last run signed in, in words.
    signed_in_with: Option<&'static str>,
}

impl Facts {
    fn of(app: &MailApp, account: &Account) -> Facts {
        let id = account.id;
        let graph = app.session.mailbox.is_graph(id);
        let certificate_waits = app.ews_certificate.contains_key(&id);
        let attention = if certificate_waits {
            Some(tl!("Waiting for your decision on the server's certificate").to_string())
        } else if app.graph_consent_needed(id) {
            Some(
                if graph {
                    tl!("Sign in once more to let MailCraft read and change your mail, send, and show your calendar and contacts through Microsoft.")
                } else {
                    tl!("Sign in once more to let MailCraft send through Microsoft and show your calendar and contacts. Mail works without it.")
                }
                .to_string(),
            )
        } else {
            app.account_problem_lines(id).first().map(|line| kit::shown(line, crate::server_sync::REASON_SHOWN))
        };
        let row = app.session.mailbox.account_row(id);
        // (Where General says Needs attention, so does this tab, with General's reason.)
        let attention = attention.or_else(|| {
            let lines = row.as_ref().map(|row| super::kept::lines(app, row)).unwrap_or_default();
            lines
                .into_iter()
                .find(|line| line.state == super::kept::State::Attention && line.what != super::kept::What::AutomaticReplies)
                .map(|line| if line.detail.is_empty() { line.what.label().to_string() } else { line.detail })
        });
        // (The check reads the calendar through Microsoft, as its working hours are read.)
        let checks_calendar = app.services.check_calendar.is_some() && row.is_some_and(|row| row.can_fetch_working_hours());
        let shared = app.shared_sync_part(id).map(|(line, again, perm)| (line, again && perm == Perm::Waits));
        Facts { attention, checks_calendar, shared, certificate_waits, signed_in_with: app.ews_sign_in_words(id) }
    }
}

/// The Connection tab of `account`.
pub(super) fn show(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account) {
    // Account Settings in its window (a check of the servers or a sign-in that Save started, or
    // another account's): its fields are this tab's, which waits for it.
    if matches!(app.dialog, Some(Dialog::Form(crate::forms::Form::Account(_)))) {
        ui.label(RichText::new(tl!("Account Settings is open in its window. These settings show here again once it closes.")).color(t.text_dim));
        return;
    }
    let mut form = match app.accounts_page.form.take() {
        Some(Form::Settings(form)) if form.is_of(account) => form,
        other => {
            // (One made before the account switched to Microsoft Graph has settings it no longer
            // has.)
            if let Some(Form::Settings(mut stale)) = other {
                stale.give_up(app);
            }
            match AccountSetup::on_page(app, account.id) {
                Some(form) => Box::new(form),
                // (A mailbox on this computer alone has no settings of its own.)
                None => return,
            }
        }
    };
    let facts = Facts::of(app, account);
    let done = form.show_on_page(app, ui, |form, app, ui, pass| lay_out(form, app, ui, pass, t, account, &facts));
    if done {
        // Saved: made again from the account at the next frame.
        return;
    }
    if !form.is_on_settings() {
        to_window(app, form);
        return;
    }
    app.accounts_page.form = Some(Form::Settings(form));
}

/// Account Settings past its settings (a check of the servers, a sign-in, a certificate): in the
/// Account Settings window, as from File › Info before; the page waits for it meanwhile.
fn to_window(app: &mut MailApp, mut form: Box<AccountSetup>) {
    if app.dialog.is_none() {
        form.leave_page();
        app.dialog = Some(Dialog::Form(crate::forms::Form::Account(form)));
    } else {
        form.give_up(app);
    }
}

/// The cards of the account's kind; what one of their buttons asked of the form.
fn lay_out(form: &mut AccountSetup, app: &mut MailApp, ui: &mut Ui, pass: &mut Pass, t: &Tokens, account: &Account, facts: &Facts) -> Option<Action> {
    ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
    // Advanced opens by itself when Save finds something wrong, which may be in it.
    let error = form.error().to_string();
    let said = super::key(app, ("accounts_connection_error", account.id));
    let fresh = !error.is_empty() && ui.data(|d| d.get_temp::<String>(said)).as_deref() != Some(error.as_str());
    ui.data_mut(|d| d.insert_temp(said, error.clone()));
    let mut asked = None;
    if account.goa.is_some() {
        gnome(form, app, ui, pass, t, account, facts);
    } else if form.is_graph() {
        microsoft(form, app, ui, pass, t, account, facts, fresh);
    } else if let Some(server) = account.ews.as_ref() {
        exchange(form, app, ui, pass, t, account, server, facts);
    } else if let Some(server) = account.jmap.as_ref() {
        jmap(form, app, ui, pass, t, account, server, facts);
    } else {
        asked = imap(form, app, ui, pass, t, account, facts, fresh);
    }
    if !error.is_empty() {
        let top = ui.cursor().top();
        kit::error(ui, &error);
        if fresh {
            let (left, right) = (ui.min_rect().left(), ui.min_rect().right());
            ui.scroll_to_rect(egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, ui.cursor().top())), None);
        }
    }
    asked
}

// ---- each kind ----

/// An account linked from GNOME Online Accounts (#989): GNOME keeps its sign-in and its servers, so
/// nothing of them is changed here (another connection is another link), only whether its server
/// is left to keep a copy of what is sent (#2326); its calendar and contacts server is its own.
fn gnome(form: &mut AccountSetup, app: &mut MailApp, ui: &mut Ui, pass: &mut Pass, t: &Tokens, account: &Account, facts: &Facts) {
    let about = tl!(
        "This account is managed by GNOME Online Accounts. Change its connection or repair its sign-in there. Removing it from MailCraft leaves it in GNOME."
    );
    card(ui, t, tl!("Sign-in"), about, |ui| status(ui, t, facts));
    if form.skip_sent_append_mut().is_some() {
        card(ui, t, tl!("Mail servers"), "", |ui| sent_copies(form, ui, pass, t));
    }
    dav_card(app, ui, t, account);
}

/// An account kept in step through Microsoft Graph: its sign-in and the shared mailboxes' and
/// calendars' permission, and folded away its app registration, its organisation's directory
/// and the check of its calendar.
#[allow(clippy::too_many_arguments)]
fn microsoft(form: &mut AccountSetup, app: &mut MailApp, ui: &mut Ui, pass: &mut Pass, t: &Tokens, account: &Account, facts: &Facts, fresh: bool) {
    let id = account.id;
    card(ui, t, tl!("Sign-in"), "", |ui| {
        status(ui, t, facts);
        divider(ui, t);
        sign_in_again(app, ui, t, account);
        if let Some((line, again)) = &facts.shared {
            divider(ui, t);
            row(ui, t, line, "", |ui, _| {
                if *again {
                    let button = ui.button(tl!("Allow…")).on_hover_text(app.sync_tip(id));
                    app.hit.add("accountsSharedAllow", id, button.rect);
                    if button.clicked() {
                        app.ask_sync_again(id);
                    }
                }
            });
        }
    });
    let hint = if facts.checks_calendar { tl!("app registration, organisation, calendar check") } else { tl!("app registration, organisation") };
    let header = advanced(ui, t, id, hint, false, fresh, |ui| {
        registration(form, app, ui, pass, t, OAuthProvider::Microsoft);
        if facts.checks_calendar {
            divider(ui, t);
            check_calendar(app, ui, t, id);
        }
    });
    app.hit.add("accountsAdvanced", id, header);
}

/// An account on mail servers (IMAP and SMTP). One that signs in with a password: its sign-in,
/// its servers, its calendar and contacts server, and folded away a relay that needs no sign-in.
/// One that signs in on Microsoft's or Google's page: its sign-in, and folded away the user
/// name, the provider's servers (which few change) and its app registration.
#[allow(clippy::too_many_arguments)]
fn imap(
    form: &mut AccountSetup,
    app: &mut MailApp,
    ui: &mut Ui,
    pass: &mut Pass,
    t: &Tokens,
    account: &Account,
    facts: &Facts,
    fresh: bool,
) -> Option<Action> {
    let id = account.id;
    let provider = form.signs_in_with();
    let google = form.google_choice(app);
    let mut asked = None;
    card(ui, t, tl!("Sign-in"), "", |ui| {
        status(ui, t, facts);
        if provider == Some(OAuthProvider::Microsoft) {
            divider(ui, t);
            sign_in_again(app, ui, t, account);
        }
        if let Some(choice) = &google {
            divider(ui, t);
            asked = google_row(app, ui, t, id, choice);
        }
        if provider == Some(OAuthProvider::Custom) {
            divider(ui, t);
            row(ui, t, tl!("Signs in with"), "", |ui, _| value(ui, t, tl!("Your own identity provider")));
        }
        if provider.is_none() {
            divider(ui, t);
            user_name(form, ui, pass, t);
        }
        if form.can_change_password(app) {
            divider(ui, t);
            password(form, app, ui, pass, t, crate::account_setup::kept_where(app));
        }
    });
    if let Some(provider) = provider {
        // (Its own calendars come through its sign-in: this is for another server's.)
        dav_card(app, ui, t, account);
        let header = advanced(ui, t, id, tl!("user name, mail servers, app registration"), false, fresh, |ui| {
            user_name(form, ui, pass, t);
            divider(ui, t);
            servers(form, ui, pass, t);
            divider(ui, t);
            registration(form, app, ui, pass, t, provider);
            if facts.checks_calendar {
                divider(ui, t);
                check_calendar(app, ui, t, id);
            }
        });
        app.hit.add("accountsAdvanced", id, header);
        return asked;
    }
    let about = if form.is_encrypted() { tl!("Every connection is encrypted.") } else { "" };
    card(ui, t, tl!("Mail servers"), about, |ui| servers(form, ui, pass, t));
    dav_card(app, ui, t, account);
    if form.has_relay_choice() {
        let watch = app.secret_watch();
        let header = advanced(ui, t, id, tl!("the outgoing server's sign-in"), form.is_relay(), fresh, |ui| form.relay_input(ui, pass, watch));
        app.hit.add("accountsAdvanced", id, header);
    }
    asked
}

/// An Exchange server account (#252): its sign-in, its server's certificate, its calendar and
/// contacts server, and folded away its server's whole address and how it signs in. Where it
/// connects and as whom are shown, not changed: another server is another account.
#[allow(clippy::too_many_arguments)]
fn exchange(
    form: &mut AccountSetup,
    app: &mut MailApp,
    ui: &mut Ui,
    pass: &mut Pass,
    t: &Tokens,
    account: &Account,
    server: &EwsServer,
    facts: &Facts,
) {
    let id = account.id;
    let host = server.host().unwrap_or_default().to_string();
    card(ui, t, tl!("Sign-in"), tl!("To use another server or user name, remove the account and add it again."), |ui| {
        status(ui, t, facts);
        if !host.is_empty() {
            divider(ui, t);
            row(ui, t, tl!("Server"), tl!("Its full address is under Advanced."), |ui, _| value(ui, t, &host));
        }
        divider(ui, t);
        let user = if server.username.trim().is_empty() { account.email.trim() } else { server.username.trim() };
        row(ui, t, tl!("User name"), "", |ui, _| value(ui, t, &kit::shown(user, 160)));
        if form.can_change_password(app) {
            divider(ui, t);
            password(form, app, ui, pass, t, tl!("Sent only to this server."));
        }
    });
    certificate_card(app, ui, t, account, server, &host, facts);
    dav_card(app, ui, t, account);
    let header = advanced(ui, t, id, tl!("the server's full address, how it signs in"), false, false, |ui| {
        wide_row(ui, t, tl!("Server address"), "", |ui, _| address(ui, t, &server.url));
        divider(ui, t);
        let how = facts.signed_in_with.unwrap_or(tl!("not known until the first Send/Receive"));
        row(ui, t, tl!("Signs in with"), tl!("Chosen by the server."), |ui, _| value(ui, t, how));
    });
    app.hit.add("accountsAdvanced", id, header);
}

/// A JMAP account: its sign-in, with the name of its server, its calendar and contacts server,
/// and folded away the server's whole address.
#[allow(clippy::too_many_arguments)]
fn jmap(form: &mut AccountSetup, app: &mut MailApp, ui: &mut Ui, pass: &mut Pass, t: &Tokens, account: &Account, server: &JmapServer, facts: &Facts) {
    // (Only an address that may be used is shown: anything else in a mailbox file is no address.)
    let host = server.host().unwrap_or_default().to_string();
    card(ui, t, tl!("Sign-in"), "", |ui| {
        status(ui, t, facts);
        if !host.is_empty() {
            divider(ui, t);
            row(ui, t, tl!("Server"), tl!("Your provider's JMAP server. Its full address is under Advanced."), |ui, _| value(ui, t, &host));
        }
        divider(ui, t);
        user_name(form, ui, pass, t);
        if form.can_change_password(app) {
            divider(ui, t);
            password(form, app, ui, pass, t, crate::account_setup::kept_where(app));
        }
    });
    dav_card(app, ui, t, account);
    if !host.is_empty() {
        let header = advanced(ui, t, account.id, tl!("the server's full address"), false, false, |ui| {
            wide_row(ui, t, tl!("Server address"), "", |ui, _| address(ui, t, &server.session));
        });
        app.hit.add("accountsAdvanced", account.id, header);
    }
}

// ---- the rows ----

/// Where the account stands: Needs attention, with why, when something says so; else Working.
fn status(ui: &mut Ui, t: &Tokens, facts: &Facts) {
    let about = facts.attention.as_deref().unwrap_or_default();
    row(ui, t, tl!("Status"), about, |ui, _| {
        let (ok, word) = if facts.attention.is_some() { (false, tl!("Needs attention")) } else { (true, tl!("Working")) };
        chip(ui, t, ok, word);
    });
}

/// Who an account that signs in with Microsoft is signed in as, and Sign In Again: the sign-in
/// on Microsoft's page in the browser (`ui.connectMicrosoft`).
fn sign_in_again(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account) {
    let id = account.id;
    let label = crate::i18n::fmt(tl!("Signed in with {provider}"), &[("provider", OAuthProvider::Microsoft.label())]);
    row(ui, t, &label, &kit::shown(account.email.trim(), 120), |ui, _| {
        let button = ui.add_enabled(app.signing_in.is_none() && !app.offline(), egui::Button::new(tl!("Sign In Again")));
        app.hit.add("accountsSignInAgain", id, button.rect);
        if button.clicked()
            && let Err(e) = app.run("ui.connectMicrosoft", json!({"account": id}))
        {
            app.status(e);
        }
    });
}

/// Reconnect with Google, or Switch to Google sign-in: what it does, why it waits when it does,
/// and its button. `Some` with what the form is to do when it is clicked.
fn google_row(app: &mut MailApp, ui: &mut Ui, t: &Tokens, id: Id, choice: &GoogleChoice) -> Option<Action> {
    let mut clicked = false;
    row(ui, t, tl!("Google sign-in"), choice.about, |ui, _| {
        let button = ui.add_enabled(choice.why_not.is_none(), egui::Button::new(choice.button));
        app.hit.add("accountsGoogle", id, button.rect);
        clicked = button.clicked();
    });
    if let Some(why) = choice.why_not {
        ui.add(egui::Label::new(RichText::new(why).font(regular(12.0)).color(t.orange)).wrap());
    }
    (clicked && choice.why_not.is_none()).then_some(choice.action)
}

/// The user name the account signs in with.
fn user_name(form: &mut AccountSetup, ui: &mut Ui, pass: &mut Pass, t: &Tokens) {
    row(ui, t, tl!("User name"), "", |ui, label| {
        fixed(ui, FIELD_W, |ui| form.user_name_input(ui, pass, FIELD_W, label));
    });
}

/// The password, with where it goes or is kept (`about`).
fn password(form: &mut AccountSetup, app: &MailApp, ui: &mut Ui, pass: &mut Pass, t: &Tokens, about: &str) {
    row(ui, t, tl!("Password"), about, |ui, label| {
        fixed(ui, FIELD_W, |ui| form.password_input(app, ui, pass, label));
    });
}

/// The incoming and the outgoing server, each a name, a port and how it is encrypted, and whether
/// the incoming server is left to keep a copy of what is sent (#2326).
fn servers(form: &mut AccountSetup, ui: &mut Ui, pass: &mut Pass, t: &Tokens) {
    wide_row(ui, t, tl!("Incoming mail (IMAP)"), "", |ui, label| form.incoming_input(ui, pass, label));
    divider(ui, t);
    wide_row(ui, t, tl!("Outgoing mail (SMTP)"), "", |ui, label| form.outgoing_input(ui, pass, label));
    if form.skip_sent_append_mut().is_some() {
        divider(ui, t);
        sent_copies(form, ui, pass, t);
    }
}

/// Whether an IMAP account's server is left to keep a copy of what is sent (#2326).
fn sent_copies(form: &mut AccountSetup, ui: &mut Ui, pass: &mut Pass, t: &Tokens) {
    let Some(skip) = form.skip_sent_append_mut() else { return };
    let label = tl!("Skip uploading sent copies");
    row(ui, t, label, tl!("Use this if your server already saves messages sent through SMTP."), |ui, _| {
        let resp = super::general::switch(ui, skip, label);
        pass.field(&resp);
    });
}

/// The application (client) ID the sign-in goes by and, for Microsoft, the directory it signs in
/// to; whether it is to sign in with the owner's own identity provider instead, where its servers
/// allow it. One that does: that provider's values, as the window lays them out (#1831).
fn registration(form: &mut AccountSetup, app: &MailApp, ui: &mut Ui, pass: &mut Pass, t: &Tokens, provider: OAuthProvider) {
    if provider == OAuthProvider::Custom {
        form.own_provider_section(app, ui, pass);
        return;
    }
    // What the sign-in goes by, built in (#1831): shown, not changed.
    let profile = if provider == OAuthProvider::Google { tl!("Google (built in)") } else { tl!("Microsoft 365 or Outlook.com (built in)") };
    for (n, (label, used)) in form.built_in_values(provider).into_iter().enumerate() {
        wide_row(ui, t, label, if n == 0 { profile } else { "" }, |ui, _| address(ui, t, &used));
        divider(ui, t);
    }
    row(ui, t, tl!("Application (client) ID"), tl!("Empty uses the one in File › Options."), |ui, label| {
        fixed(ui, FIELD_W, |ui| form.client_id_input(ui, pass, FIELD_W, label));
    });
    if provider == OAuthProvider::Microsoft {
        divider(ui, t);
        row(ui, t, tl!("Tenant"), tl!("Your organisation's directory. Leave as common unless IT says otherwise."), |ui, label| {
            fixed(ui, FIELD_W, |ui| form.tenant_input(ui, pass, FIELD_W, label));
        });
    }
    form.own_provider_question(ui, pass, provider);
}

/// Check calendar connection (`ui.checkCalendar`, which asks first): one test appointment made,
/// changed and deleted on the account's server, and a report of what it answered.
fn check_calendar(app: &mut MailApp, ui: &mut Ui, t: &Tokens, id: Id) {
    let about = tl!("Makes one test appointment a year from today, changes it and deletes it again.");
    row(ui, t, tl!("Check calendar connection"), about, |ui, _| {
        if app.checking_calendar() {
            ui.label(RichText::new(tl!("Checking…")).color(t.text_dim));
            return;
        }
        let button = ui.button(tl!("Check"));
        app.hit.add("accountsCheckCalendar", id, button.rect);
        if button.clicked()
            && let Err(e) = app.run("ui.checkCalendar", json!({"account": id}))
        {
            app.status(e);
        }
    });
}

/// An Exchange server account's server certificate, when there is something to say of it: one
/// the server shows that waits for the owner's decision, and one the owner chose to trust,
/// which can be forgotten (asked first).
fn certificate_card(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account, server: &EwsServer, host: &str, facts: &Facts) {
    let id = account.id;
    let trusted = !server.trusted.is_empty();
    if !facts.certificate_waits && !trusted {
        return;
    }
    let forget = super::key(app, ("accounts_forget_certificate", id));
    card(ui, t, tl!("Server certificate"), "", |ui| {
        if facts.certificate_waits {
            let about = if host.is_empty() {
                tl!("The server shows a certificate that needs your say.").to_string()
            } else {
                crate::i18n::fmt(tl!("{host} shows a certificate MailCraft doesn't know."), &[("host", &kit::shown(host, 80))])
            };
            row(ui, t, tl!("Needs your decision"), &about, |ui, _| {
                let tip = tl!("Look at the certificate the server shows now. Nothing is signed in while you decide.");
                let button = ui.button(tl!("Review Certificate…")).on_hover_text(tip);
                app.hit.add("accountsCertificate", id, button.rect);
                if button.clicked()
                    && let Err(e) = app.run("ui.dialog", json!({"name": "account", "id": id, "page": "certificate"}))
                {
                    app.status(e);
                }
            });
        }
        if trusted {
            if facts.certificate_waits {
                divider(ui, t);
            }
            row(ui, t, tl!("Trusted"), tl!("You chose to trust this server's certificate."), |ui, _| {
                let tip = tl!(
                    "Stop trusting this certificate for this account. If the server shows it again and this computer doesn't trust it, you are asked."
                );
                let button = ui.button(tl!("Forget…")).on_hover_text(tip);
                app.hit.add("accountsForgetCertificate", id, button.rect);
                if button.clicked() {
                    ui.data_mut(|d| d.insert_temp(forget, host.to_string()));
                }
            });
            // (A mailbox file can say anything: only 64 hexadecimal digits are set out in pairs.)
            let fingerprint = if EwsServer::check_fingerprint(&server.trusted).is_ok() {
                crate::account_setup::grouped(&server.trusted)
            } else {
                kit::shown(&server.trusted, 120)
            };
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(tl!("Trusted certificate (SHA-256 fingerprint):")).font(regular(12.0)).color(t.text_dim));
            ui.add(egui::Label::new(RichText::new(fingerprint).monospace().size(11.0).color(t.text_dim)).wrap());
        }
    });
    let asked = question(
        app,
        ui.ctx(),
        forget,
        |host| {
            let title = if host.is_empty() {
                tl!("Forget the server's certificate?").to_string()
            } else {
                crate::i18n::fmt(tl!("Forget {host}'s certificate?"), &[("host", &kit::shown(host, 80))])
            };
            (title, tl!("Forget Certificate").to_string())
        },
        |ui, _, _| {
            ui.add(
                egui::Label::new(tl!(
                    "Stop trusting this certificate for this account. If the server shows it again and this computer doesn't trust it, you are asked."
                ))
                .wrap(),
            );
        },
    );
    if asked.is_some()
        && let Err(e) = app.run("account.forgetEwsCertificate", json!({"id": id}))
    {
        app.status(e);
    }
}

/// The account's calendar and contacts server (CalDAV and CardDAV, #209), for an account that may
/// have one while that preview is switched on, or that has one: the server's name, how its last
/// read went, the password it wants that nothing here has, the way to set it up or change it in its
/// window, and the way to stop using it (asked first). Switched off, only what is set up, with the
/// way to stop using it: what was read before stays here and can't be changed.
fn dav_card(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account) {
    let id = account.id;
    // (Its window opens while the feature is on, for an account that may have one.)
    let settable = app.session.dav_enabled && mailcraft_engine::cmd::dav_account::may_have(account);
    let preview = if app.session.dav_enabled { crate::dav_settings::preview(app.session.dav_writes_on()) } else { "" };
    let Some(dav) = account.dav.as_ref() else {
        if settable {
            card(ui, t, tl!("Calendar and contacts server"), preview, |ui| {
                // (Its contacts too, but for an account whose own server keeps them.)
                let line = match crate::dav_settings::own_calendars_elsewhere(account) {
                    Some(_) if account.may_have_contacts_in_dav() => tl!("Calendars and contacts from another server: not set up"),
                    Some(_) => tl!("Calendars from another server: not set up"),
                    None => tl!("Calendars and contacts: not set up"),
                };
                row(ui, t, tl!("Server"), line, |ui, _| dav_settings_button(app, ui, id, tl!("Set Up…")));
            });
        }
        return;
    };
    // (Its calendars and its contacts may be on two servers; contacts not read there aren't named.)
    let mut hosts: Vec<&str> = dav.calendar_host().into_iter().chain(dav.contact_host().filter(|_| account.contacts_in_dav())).collect();
    hosts.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    let host = hosts.join(", ");
    let status = crate::dav_settings::status(app, account);
    // A password one of its servers wants that nothing here has (one the store may still hold isn't
    // asked for yet).
    let wants_password = !app.dav_origins_wanting_password(id).iter().all(|origin| app.dav_secret_may_come(id, origin));
    let stop = super::key(app, ("accounts_dav_off", id));
    card(ui, t, tl!("Calendar and contacts server"), preview, |ui| {
        if wants_password {
            row(ui, t, tl!("Password"), tl!("The calendar server needs its password."), |ui, _| {
                let tip = tl!("Give the password of this account's calendars and contacts. Nothing is sent until the server asks for it.");
                if ui.button(tl!("Enter Password…")).on_hover_text(tip).clicked() {
                    let _ = app.run("ui.dialog", json!({"name": "davPassword", "id": id}));
                }
            });
            divider(ui, t);
        }
        if !host.is_empty() || settable {
            // (Said only when it is so: the same password, which an account whose mail secret never
            // goes there hasn't, and the user name mail signs in with.)
            let mail_user = if account.username.trim().is_empty() { account.email.trim() } else { account.username.trim() };
            let dav_user = if dav.username.trim().is_empty() { account.email.trim() } else { dav.username.trim() };
            let same = !account.dav_own_password() && dav_user.eq_ignore_ascii_case(mail_user);
            let same = if same { tl!("The same user name and password as for mail.") } else { "" };
            // How its last read went, when that is worth saying.
            let about = status.as_deref().unwrap_or(same);
            row(ui, t, tl!("Server"), about, |ui, _| {
                if settable {
                    dav_settings_button(app, ui, id, tl!("Change…"));
                }
                value(ui, t, &host);
            });
            divider(ui, t);
        }
        row(ui, t, tl!("Stop using this server"), tl!("Its calendar and contacts leave this computer; the server keeps them."), |ui, _| {
            let button = ui.button(tl!("Stop Using…")).on_hover_text(crate::dav_settings::stop_tip());
            app.hit.add("accountsDavOff", id, button.rect);
            if button.clicked() {
                ui.data_mut(|d| d.insert_temp(stop, host.clone()));
            }
        });
    });
    // (Changes wait to be sent while they are written there, or since they were.)
    let mailbox = &app.session.mailbox;
    let on = app.session.dav_writes_on();
    let writes = on || mailbox.event_changes.iter().any(|c| c.account == id && mailcraft_model::remote::at_address(&c.remote));
    let contacts = account.contacts_in_dav() && (on || mailbox.contact_changes.iter().any(|c| c.account == id));
    let asked = question(
        app,
        ui.ctx(),
        stop,
        |host| {
            let title = if host.is_empty() {
                tl!("Stop using this server?").to_string()
            } else {
                crate::i18n::fmt(tl!("Stop using {host}?"), &[("host", &kit::shown(host, 80))])
            };
            (title, tl!("Stop Using Server").to_string())
        },
        |ui, t, host| {
            let host = if host.is_empty() { tl!("the server").to_string() } else { kit::shown(host, 80) };
            ui.label(RichText::new(tl!("Leaves this computer")).font(semibold(12.5)).color(t.text));
            let gone = crate::i18n::fmt(tl!("The calendar and contacts from {host}, which keeps them."), &[("host", &host)]);
            ui.add(egui::Label::new(format!("•  {gone}")).wrap());
            if writes {
                // (`account.davOff` names them once it has run.)
                ui.add(egui::Label::new(tl!("Changes to its events not sent to the server yet are lost.")).wrap());
            }
            ui.label(RichText::new(tl!("Stays on this computer")).font(semibold(12.5)).color(t.text));
            ui.add(egui::Label::new(format!("•  {}", tl!("Events made here and not sent to the server yet."))).wrap());
            if contacts {
                // (What `account.davOff` keeps of them, and says once it has run.)
                ui.add(egui::Label::new(format!("•  {}", tl!("Contacts changed here and not sent to the server yet."))).wrap());
                ui.add(egui::Label::new(tl!("A contact deleted here and not sent yet may stay on the server.")).wrap());
            }
            // (Nor can Undo take back what came before it, #209.)
            ui.add(egui::Label::new(RichText::new(tl!("This can't be undone, and nor can anything done before it.")).color(t.text_dim)).wrap());
        },
    );
    if asked.is_some() {
        match app.run("account.davOff", json!({"id": id})) {
            Ok(said) => crate::dav_settings::say_lost(app, &said),
            Err(e) => app.status(e),
        }
    }
}

/// The button that opens the window of the account `id`'s calendar and contacts server (#209),
/// `label`ed Set Up… or Change….
fn dav_settings_button(app: &mut MailApp, ui: &mut Ui, id: Id, label: &str) {
    if ui.button(label).on_hover_text(tl!("Where this account's calendars and contacts are kept")).clicked() {
        let _ = app.run("ui.dialog", json!({"name": "davSettings", "id": id}));
    }
}

// ---- Other addresses you send from ----

/// The other addresses an account sends from over the same sign-in (#797), for an account that
/// sends from them, in two cards by kind (#1313): its own aliases, and the addresses of others it
/// may send as. Each with the name recipients see and the signature it starts with, and a way to
/// add one of that kind. Each change is the account's at once (`account.setSenderAddresses`), as
/// General's other settings are: a field's once it is left; removing one asks first. A JMAP
/// account's are its server's list (#2377): one card, shown only.
pub(super) fn aliases_card(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account) {
    let Some(senders) = Senders::of(account) else { return };
    if senders.from_server {
        card(ui, t, tl!("Your other addresses (aliases)"), Senders::server_note(), |ui| senders.server_rows(ui, t));
        return;
    }
    let id = account.id;
    let signatures: Vec<String> = app.session.mailbox.signatures.iter().map(|s| s.name.clone()).collect();
    let remove_key = super::key(app, ("accounts_alias_remove", id));
    // What the addresses are to be, and the card whose change it is.
    let mut wanted: Option<(Senders, SenderKind)> = None;
    let mut added = false;
    for kind in [SenderKind::Alias, SenderKind::SendAs] {
        let (title, about, add_label, hit) = match kind {
            SenderKind::Alias => (
                tl!("Your other addresses (aliases)"),
                tl!(
                    "Other addresses of this mailbox that its mail server lets it send from. They count as yours: a reply to mail sent to one is sent from it."
                ),
                tl!("Add alias"),
                "accountsAliasAdd",
            ),
            SenderKind::SendAs => (
                tl!("Addresses you may send as"),
                tl!(
                    "Addresses that belong to others, such as a group or a distribution list, that the server lets you send as. They never count as yours: others may send from them too."
                ),
                tl!("Add send-as address"),
                "accountsSendAsAdd",
            ),
        };
        let alias = kind == SenderKind::Alias;
        let (error_key, new_key) = (super::key(app, ("accounts_aliases_error", id, alias)), super::key(app, ("accounts_alias_new", id, alias)));
        card(ui, t, title, about, |ui| {
            let mine: Vec<(usize, &Sender)> = senders.rows.iter().enumerate().filter(|(_, row)| row.kind == kind).collect();
            if mine.is_empty() {
                ui.label(RichText::new(tl!("None yet")).font(regular(12.5)).color(t.text_dim));
            }
            for (at, sender) in mine {
                divider(ui, t);
                let changed = alias_line(app, ui, id, at, sender, &signatures, remove_key);
                if let Some(sender) = changed {
                    let mut now = senders.clone();
                    if let Some(slot) = now.rows.get_mut(at) {
                        *slot = sender;
                    }
                    wanted = Some((now, kind));
                }
            }
            divider(ui, t);
            crate::rtl::line(ui, |ui| {
                let mut typed = ui.data(|d| d.get_temp::<String>(new_key)).unwrap_or_default();
                let w = (ui.available_width() - 110.0 - 24.0).clamp(80.0, FIELD_W);
                let field = egui::TextEdit::singleline(&mut typed)
                    .id(new_key)
                    .hint_text(tl!("Address"))
                    .desired_width(w)
                    .char_limit(mailcraft_model::MAX_ADDRESS);
                let field = crate::text_menu::field(ui.add(field)).on_hover_text(tl!("An address this account may send from"));
                let entered = field.lost_focus() && crate::keys::enter(ui.ctx(), ui.layer_id());
                let button = ui.button(add_label);
                app.hit.add(hit, id, button.rect);
                if (button.clicked() || entered) && !typed.trim().is_empty() && senders.rows.len() < mailcraft_model::MAX_SENDER_ADDRESSES {
                    let mut now = senders.clone();
                    now.rows.push(Sender { email: typed.trim().to_string(), kind, ..Default::default() });
                    wanted = Some((now, kind));
                    added = true;
                }
                ui.data_mut(|d| d.insert_temp(new_key, typed));
            });
            let error = ui.data(|d| d.get_temp::<String>(error_key)).unwrap_or_default();
            kit::error(ui, &error);
        });
    }
    let gone = question(
        app,
        ui.ctx(),
        remove_key,
        |address| (crate::i18n::fmt(tl!("Remove {address}?"), &[("address", &kit::shown(address, 80))]), tl!("Remove Address").to_string()),
        |ui, _, _| {
            ui.add(egui::Label::new(tl!("This account stops offering it in From. Mail already sent stays as it is.")).wrap());
        },
    );
    if let Some(address) = gone {
        let mut now = senders.clone();
        if let Some(at) = now.rows.iter().position(|row| row.email == address) {
            let kind = now.rows.remove(at).kind;
            wanted = Some((now, kind));
        }
    }
    let Some((now, kind)) = wanted else { return };
    let alias = kind == SenderKind::Alias;
    let (error_key, new_key) = (super::key(app, ("accounts_aliases_error", id, alias)), super::key(app, ("accounts_alias_new", id, alias)));
    let said = match now.problem(account.email.trim(), &signatures) {
        Some(problem) => Err(problem),
        None => match now.command(id) {
            Some((command, params)) => app.run(command, params).map(|_| ()),
            None => Ok(()),
        },
    };
    match said {
        Ok(()) => {
            ui.data_mut(|d| d.remove::<String>(error_key));
            if added {
                ui.data_mut(|d| d.remove::<String>(new_key));
            }
        }
        Err(e) => {
            // (Nothing was changed: no address to ask about by its new name, and no closing with
            // what was typed refused.)
            app.accounts_page.closing = false;
            ui.data_mut(|d| {
                d.insert_temp(error_key, e);
                d.remove::<String>(remove_key);
            });
        }
    }
}

/// One of the addresses: the address, the name recipients see, the signature it starts with, the
/// way to move it to the other card (#1313), and the way to remove it (asked first, under
/// `remove`). `Some` with what it is now when a field was left changed, another signature was
/// chosen or it was moved.
fn alias_line(app: &mut MailApp, ui: &mut Ui, id: Id, at: usize, sender: &Sender, signatures: &[String], remove: egui::Id) -> Option<Sender> {
    let mut now = None;
    let gap = ui.spacing().item_spacing.x;
    let w = ui.available_width();
    // In a narrow page the name and the signature go under the address.
    let one_line = w >= 560.0;
    let (sig_w, x_w) = (150.0, 24.0);
    let name_w = if one_line { 160.0 } else { (w - sig_w - gap).max(80.0) };
    let email_w = if one_line { (w - name_w - sig_w - 2.0 * x_w - 5.0 * gap).max(120.0) } else { (w - 2.0 * x_w - 2.0 * gap).max(80.0) };
    let (email_key, name_key) = (super::key(app, ("accounts_alias_email", id, at)), super::key(app, ("accounts_alias_name", id, at)));
    let email = |ui: &mut Ui, now: &mut Option<Sender>| {
        let key = email_key;
        let left =
            left_changed(ui, key, &sender.email, tl!("Address"), email_w, mailcraft_model::MAX_ADDRESS, tl!("An address this account may send from"));
        match left {
            // An address emptied is one to remove: asked first, as with ✕.
            Some(text) if text.trim().is_empty() => {
                ui.data_mut(|d| d.insert_temp(remove, sender.email.clone()));
            }
            Some(text) => now.get_or_insert_with(|| sender.clone()).email = text.trim().to_string(),
            None => {}
        }
    };
    let rest = |ui: &mut Ui, now: &mut Option<Sender>| {
        let key = name_key;
        let name_w = name_w.min(ui.available_width() - sig_w - gap).max(80.0);
        if let Some(text) = left_changed(
            ui,
            key,
            &sender.name,
            tl!("Name (optional)"),
            name_w,
            mailcraft_model::MAX_NAME,
            tl!("The name recipients see; your own when empty"),
        ) {
            now.get_or_insert_with(|| sender.clone()).name = text.trim().to_string();
        }
        let shown = if sender.signature.is_empty() { tl!("Account's signature").to_string() } else { sender.signature.clone() };
        let mut chosen = sender.signature.clone();
        egui::ComboBox::from_id_salt(("accounts_alias_signature", id, at)).width(sig_w).selected_text(shown).show_ui(ui, |ui| {
            ui.selectable_value(&mut chosen, String::new(), tl!("Account's signature"));
            for name in signatures {
                ui.selectable_value(&mut chosen, name.clone(), name.as_str());
            }
        });
        if chosen != sender.signature {
            now.get_or_insert_with(|| sender.clone()).signature = chosen;
        }
    };
    let (move_to, arrow, other) = match sender.kind {
        SenderKind::Alias => (tl!("Move to Addresses you may send as"), "↓", SenderKind::SendAs),
        SenderKind::SendAs => (tl!("Move to Your other addresses (aliases)"), "↑", SenderKind::Alias),
    };
    let mut cross = |ui: &mut Ui, now: &mut Option<Sender>| {
        let button = ui.add_sized(vec2(x_w, x_w), egui::Button::new(arrow)).on_hover_text(move_to);
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, move_to));
        app.hit.add("accountsAliasMove", at as u64, button.rect);
        if button.clicked() {
            now.get_or_insert_with(|| sender.clone()).kind = other;
        }
        let button = ui.add_sized(vec2(x_w, x_w), egui::Button::new("✕")).on_hover_text(tl!("Remove this address"));
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Remove this address")));
        app.hit.add("accountsAliasRemove", at as u64, button.rect);
        if button.clicked() {
            // (As it was just typed, which is what it is called once this pass is through.)
            let address = now.as_ref().unwrap_or(sender).email.clone();
            ui.data_mut(|d| d.insert_temp(remove, address));
        }
    };
    if one_line {
        crate::rtl::line(ui, |ui| {
            email(ui, &mut now);
            rest(ui, &mut now);
            cross(ui, &mut now);
        });
    } else {
        crate::rtl::line(ui, |ui| {
            email(ui, &mut now);
            cross(ui, &mut now);
        });
        crate::rtl::line(ui, |ui| rest(ui, &mut now));
    }
    now
}

/// A field whose text is taken once it is left: what was typed stays in egui's memory under `key`
/// meanwhile. `Some` with the text when it was left changed; Escape puts back what it was.
fn left_changed(ui: &mut Ui, key: egui::Id, now: &str, hint: &str, width: f32, most: usize, name: &str) -> Option<String> {
    let mut text = super::typed(ui, key, now);
    // (Escape stays with the field, as in a category's name: egui would let go of it first.)
    let keys = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: false, escape: true };
    let field = egui::TextEdit::singleline(&mut text).id(key).hint_text(hint).desired_width(width).char_limit(most).event_filter(keys);
    let resp = crate::text_menu::field(ui.add(field)).on_hover_text(name);
    // Escape in the field gives up what was typed there, and is the field's: File stays open.
    if crate::keys::take_escape_in(ui.ctx(), ui.layer_id(), key) {
        ui.memory_mut(|m| m.surrender_focus(key));
        super::forget_typed(ui, key);
        return None;
    }
    if resp.has_focus() {
        super::keep_typed(ui, key, &text, now);
    }
    if resp.lost_focus() {
        super::forget_typed(ui, key);
        if text.trim() != now.trim() {
            return Some(text);
        }
    }
    None
}

// ---- the parts of a card ----

/// A card's frame, as General's Advanced has it.
fn frame(t: &Tokens) -> egui::Frame {
    egui::Frame::new().fill(t.surface).stroke(Stroke::new(1.0, t.border)).corner_radius(8).inner_margin(egui::Margin::symmetric(16, 12))
}

/// What few need, folded away under Advanced, with what it holds (`hint`) beside it. It opens
/// when `open` says so the first time it is shown (what is in it is in use), and whenever `now`
/// does (Save found something wrong, which may be in it).
#[allow(clippy::too_many_arguments)]
fn advanced(ui: &mut Ui, t: &Tokens, id: Id, hint: &str, open: bool, now: bool, add: impl FnOnce(&mut Ui)) -> egui::Rect {
    frame(t)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let mut title = egui::text::LayoutJob::default();
            title.append(tl!("Advanced"), 0.0, egui::TextFormat::simple(semibold(14.0), t.text));
            let mut with_hint = title.clone();
            with_hint.append(&format!(" · {hint}"), 0.0, egui::TextFormat::simple(regular(12.5), t.text_dim));
            // (What it holds is said where it fits on the line, after the arrow.)
            let room = ui.available_width() - 24.0;
            if !hint.is_empty() && ui.painter().layout_job(with_hint.clone()).size().x <= room {
                title = with_hint;
            }
            super::general::fold(ui, t, ("accounts_connection_advanced", id), title, open, now, add)
        })
        .inner
}

/// A thin line between the rows of a card.
fn divider(ui: &mut Ui, t: &Tokens) {
    let y = ui.cursor().top();
    let x = ui.max_rect().x_range();
    ui.painter().hline(x, y, Stroke::new(1.0, t.border));
    ui.add_space(6.0);
}

/// A row whose control is wide (a server's name, port and encryption; a whole address): beside
/// its label in a wide page, under it in a narrow one.
fn wide_row(ui: &mut Ui, t: &Tokens, label: &str, about: &str, add: impl FnOnce(&mut Ui, egui::Id)) {
    let w = ui.available_width();
    if w < WIDE_MIN {
        let named = ui.add(egui::Label::new(RichText::new(label).font(regular(13.0)).color(t.text)).wrap()).id;
        if !about.is_empty() {
            ui.add(egui::Label::new(RichText::new(about).font(regular(12.0)).color(t.text_dim)).wrap());
        }
        // (Laid out by the control itself: a server's fields may take two lines.)
        add(ui, named);
        return;
    }
    let left = (w - WIDE_W - 16.0).max(120.0);
    // The height of the label and its line, so that the control stands in the middle of them.
    let label_h = ui.painter().layout(label.to_string(), regular(13.0), t.text, left).size().y;
    let about_h = if about.is_empty() { 0.0 } else { ui.painter().layout(about.to_string(), regular(12.0), t.text_dim, left).size().y + 2.0 };
    let h = (label_h + about_h).max(CONTROL_H);
    ui.allocate_ui_with_layout(vec2(w, h), crate::rtl::leading_layout(Align::Center), |ui| {
        let named = ui
            .allocate_ui_with_layout(vec2(left, h), crate::rtl::column_layout(), |ui| {
                ui.set_width(left);
                ui.spacing_mut().item_spacing.y = 2.0;
                let named = ui.add(egui::Label::new(RichText::new(label).font(regular(13.0)).color(t.text)).wrap()).id;
                if !about.is_empty() {
                    ui.add(egui::Label::new(RichText::new(about).font(regular(12.0)).color(t.text_dim)).wrap());
                }
                named
            })
            .inner;
        ui.allocate_ui_with_layout(vec2(ui.available_width(), h), crate::rtl::leading_layout(Align::Center), |ui| add(ui, named));
    });
}

/// A control `width` points wide at the right end of a row (or its start, under the label in a
/// narrow page), laid out left to right.
fn fixed<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let width = width.min(ui.available_width()).max(0.0);
    ui.allocate_ui_with_layout(vec2(width, CONTROL_H), crate::rtl::leading_layout(Align::Center), |ui| {
        ui.set_width(width);
        add(ui)
    })
    .inner
}

/// A server's whole address, shown, not changed: as much of it as fits, the rest on hover.
fn address(ui: &mut Ui, t: &Tokens, text: &str) {
    let text = kit::shown(text.trim(), 300);
    let label = egui::Label::new(RichText::new(&text).font(regular(13.0)).color(t.text)).truncate();
    // Beside its label, at the right end of the row, as the other settings shown; under it, at
    // its start.
    if ui.layout().is_horizontal() {
        ui.with_layout(crate::rtl::trailing_layout(Align::Center), |ui| ui.add(label));
    } else {
        ui.add(label);
    }
}

/// A setting that is shown, not changed, at the right end of its row.
fn value(ui: &mut Ui, t: &Tokens, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).font(regular(13.0)).color(t.text)).truncate());
}

/// Where the account stands, as a small mark: green when nothing is known against it, orange when
/// it needs the owner.
fn chip(ui: &mut Ui, t: &Tokens, ok: bool, text: &str) {
    let ink = if ok { t.green } else { t.orange };
    let galley = ui.painter().layout_no_wrap(text.to_string(), semibold(11.5), ink);
    let (r, resp) = ui.allocate_exact_size(galley.size() + vec2(14.0, 6.0), Sense::hover());
    ui.painter().rect(r, 9.0, ink.gamma_multiply(0.12), Stroke::new(1.0, ink.gamma_multiply(0.35)), egui::StrokeKind::Inside);
    ui.painter().galley(r.min + vec2(7.0, 3.0), galley, ink);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
}

/// The question asked under `key` before something is removed or forgotten, while it is up: what
/// it is about is kept in egui's memory under `key`; `words` says the question's title and its
/// button, and `body` lays out what it does. `Some` with what it is about once the owner goes
/// ahead; Cancel and Escape put it away. Enter does neither.
fn question(
    app: &mut MailApp,
    ctx: &egui::Context,
    key: egui::Id,
    words: impl FnOnce(&str) -> (String, String),
    body: impl FnOnce(&mut Ui, &Tokens, &str),
) -> Option<String> {
    let subject = ctx.data(|d| d.get_temp::<String>(key))?;
    let (title, action) = words(&subject);
    let t = Tokens::get(ctx);
    let layer = crate::keys::modal_layer(key);
    // (Enter is taken, so that it saves nothing on the page under the question.)
    let (_, escape) = (crate::keys::take_enter_out(ctx, layer), crate::keys::take_escape(ctx, layer));
    let frame = egui::Frame::window(&ctx.global_style()).fill(t.surface).inner_margin(egui::Margin::same(16));
    let width = (ctx.content_rect().width() - 48.0).clamp(120.0, 420.0);
    let mut answer = escape.then_some(false);
    egui::Modal::new(key).frame(frame).backdrop_color(t.scrim).show(ctx, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        // (From the right in Hebrew, its buttons at the left.)
        crate::rtl::body(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(&title).font(semibold(14.0)).color(t.text)).wrap());
            body(ui, &t, &subject);
            ui.add_space(6.0);
            ui.allocate_ui_with_layout(vec2(width, 26.0), crate::rtl::trailing_layout(Align::Center), |ui| {
                let go = ui.add(
                    egui::Button::new(RichText::new(&action).color(t.red))
                        .stroke(Stroke::new(1.0, t.red.gamma_multiply(0.6)))
                        .min_size(vec2(72.0, 26.0)),
                );
                let cancel = ui.add(egui::Button::new(tl!("Cancel")).min_size(vec2(72.0, 26.0)));
                app.hit.add("accountsQuestionGo", 0, go.rect);
                app.hit.add("accountsQuestionCancel", 0, cancel.rect);
                if go.clicked() {
                    answer = Some(true);
                } else if cancel.clicked() {
                    answer = Some(false);
                }
            });
        });
    });
    let yes = answer?;
    ctx.data_mut(|d| d.remove::<String>(key));
    yes.then_some(subject)
}
