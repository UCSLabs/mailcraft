// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Accounts (#798): each account's settings in one place, laid out the same way for every
//! account, as classic Outlook keeps them per account.
//!
//! On the left, the accounts as the folder pane lists them, each shared mailbox under the account
//! it is opened through, and Add Account; an account is dragged up or down here, or moved with Move
//! Up and Move Down on its menu, as in the folder pane (#702). On the right, the chosen account: who
//! it is, with Remove Account, and its tabs, only those it has: General (what of it is kept in step
//! with its server, and its settings that take effect at once), Connection (its sign-in and servers,
//! from Account Settings), Automatic Replies and Categories, each laid out as its window has it,
//! for this account. In a narrow window the list is a drop-down over the tabs.
//!
//! The page is layout: what each tab does is what its window or its File › Info line did, through
//! the same commands. A tab's form is made when it is first drawn and goes when another account or
//! tab is chosen, or File closes. Its Save and Cancel are a bar at the foot of the page, there only
//! while it has changes that aren't saved. Leaving it then asks first (Save, Don't Save, Cancel), as
//! a window with unsaved changes does; an agent's `ui.backstage` that would leave it is refused
//! instead.

use egui::{Align2, Rect, Sense, Stroke, Ui, pos2, vec2};
use mailcraft_model::{AccountRow, Id};
use serde_json::{Value, json};

use crate::account_setup::AccountSetup;
use crate::auto_replies::Draft;
use crate::dialogs::Unsaved;
use crate::forms::categories::CategoriesForm;
use crate::forms::kit;
use crate::theme::{Tokens, paint_clipped_from, regular, semibold};
use crate::{MailApp, icons};

mod categories;
mod connection;
mod general;
pub(crate) mod kept;
#[cfg(test)]
mod kept_tests;
mod replies;

/// The width of the list of accounts beside the page.
pub const LIST_W: f32 = 270.0;
/// The narrowest the page beside the list may be: in a narrower window the list becomes a
/// drop-down over the page.
pub const PAGE_MIN: f32 = 480.0;
/// The widest the page is: wider, its lines would be too long to read.
const PAGE_W: f32 = 760.0;
/// The number the page's forms go by, so that their fields are their own and not those of the same
/// form in the dialog or in a window of its own (whose numbers count up from 1).
const HOST: u64 = u64::MAX;
/// The height of an account's row in the list.
const ROW_H: f32 = 50.0;
/// How far a shared mailbox's row is set in under its account's.
const SET_IN: f32 = 22.0;

/// The tabs an account can have, in the order they are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    /// What of the account is kept in step with its server, and its settings that take effect at
    /// once: its names, colour and default signatures, alerts and deleting, its shared mailboxes
    /// and the mail kept on this computer.
    #[default]
    General,
    /// Its sign-in and servers, from Account Settings: they wait for Save.
    Connection,
    /// What the Automatic Replies window has.
    AutomaticReplies,
    /// The account's list of categories, as the Categories window has it.
    Categories,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::General, Tab::Connection, Tab::AutomaticReplies, Tab::Categories];

    /// Its name in commands (`ui.backstage`'s `tab`).
    pub fn code(self) -> &'static str {
        match self {
            Tab::General => "general",
            Tab::Connection => "connection",
            Tab::AutomaticReplies => "automaticReplies",
            Tab::Categories => "categories",
        }
    }

    pub fn from_code(code: &str) -> Option<Tab> {
        Tab::ALL.into_iter().find(|tab| tab.code() == code)
    }

    /// What it is called on the page, in the interface language.
    fn label(self) -> &'static str {
        match self {
            Tab::General => tl!("General"),
            Tab::Connection => tl!("Connection"),
            Tab::AutomaticReplies => tl!("Automatic Replies"),
            Tab::Categories => tl!("Categories"),
        }
    }
}

/// The form of the tab in view.
enum Form {
    Settings(Box<AccountSetup>),
    Replies(Box<Draft>),
    Categories(Box<CategoriesForm>),
}

/// Where the owner asked to go from the page while its form had changes that aren't saved: asked
/// about first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Going {
    /// Another account, or another tab of this one.
    Account(Id, Tab),
    /// Another page of File; `None` closes File.
    Page(Option<String>),
}

/// The page's own state: which account and tab are in view, and the form of that tab.
#[derive(Default)]
pub struct AccountsPage {
    /// The account in view; 0 until one is chosen (the default one is shown then).
    account: Id,
    tab: Tab,
    form: Option<Form>,
    /// Where the owner asked to go, while the question about the changes that aren't saved is up.
    going: Option<Going>,
    /// Where the owner asked to go in this pass: gone to once the page is drawn ([`page`]).
    leaving: Option<Going>,
    /// Local / Server's Change asked for the mail kept on this computer: it is brought into view.
    to_offline: bool,
    /// The list shows arrows to put the accounts in another order (Edit Order), until Done.
    ordering: bool,
    /// The accounts with something that waits for the owner, and when (time, pass) that was worked
    /// out: each takes all of an account's Local / Server lines, so at most once a second.
    attention: Option<(f64, u64, Vec<Id>)>,
    /// Closing the window was held once for the changes that aren't saved: the next close leaves
    /// them unsaved.
    quit_held: bool,
    /// A name or an address differs from what is saved while it is being typed ([`keep_typed`]).
    typing: bool,
    /// Closing waits for what is being typed: it is taken as when the field is left, then the
    /// window closes.
    closing: bool,
}

/// An account being dragged up or down the list (#702).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ListDrag(Id);

/// Whether the automatic replies of `id` are on its page: its server keeps them (a Microsoft
/// account's, through Graph; an Exchange server account's, through EWS: #2110) and this build can
/// reach that server, as the dialog has them.
pub(crate) fn has_auto_replies(app: &MailApp, id: Id) -> bool {
    app.auto_replies_hosted_for(id) && mailcraft_engine::cmd::auto_replies::can_reply(&app.session.mailbox, id).is_ok()
}

/// The tabs `row` has: General always; Connection for an account with an address, as File › Info
/// had Settings for it (one of this computer's gets its servers there again; a shared mailbox is
/// read with its account's sign-in, and one a newer MailCraft added keeps its settings as they
/// are); Automatic Replies where the account's server keeps them and this build can read them; Categories for an account of the owner's own (a shared mailbox's mail
/// goes by its account's list).
pub fn tabs(app: &MailApp, row: &AccountRow<'_>) -> Vec<Tab> {
    let mut tabs = vec![Tab::General];
    // (Not of an account a newer MailCraft added: its settings are kept as its file has them.)
    if !row.email.is_empty() && !row.is_shared() && row.can_change_settings() {
        tabs.push(Tab::Connection);
    }
    if has_auto_replies(app, row.id) {
        tabs.push(Tab::AutomaticReplies);
    }
    if !row.is_shared() {
        tabs.push(Tab::Categories);
    }
    tabs
}

impl AccountsPage {
    /// The account in view: the one chosen while it is here, else the default one, else the first.
    pub fn account(&self, app: &MailApp) -> Option<Id> {
        let mb = &app.session.mailbox;
        mb.account_row(self.account).or_else(|| mb.default_account_row()).or_else(|| mb.account_rows().into_iter().next()).map(|row| row.id)
    }

    /// The tab in view: the one chosen while the account has it, else General.
    pub fn tab(&self, app: &MailApp) -> Tab {
        let tabs = self.account(app).and_then(|id| app.session.mailbox.account_row(id)).map(|row| tabs(app, &row)).unwrap_or_default();
        if tabs.contains(&self.tab) { self.tab } else { Tab::General }
    }

    /// Whether the page shows the Connection tab, which has the fields for a password and a client
    /// secret that the Account Settings window has.
    pub(crate) fn asks_for_a_secret(&self, app: &MailApp) -> bool {
        app.ui.backstage && app.ui.backstage_page == "accounts" && self.tab(app) == Tab::Connection
    }

    /// Whether the form in view has changes that aren't saved.
    pub fn unsaved(&self) -> bool {
        match &self.form {
            Some(Form::Settings(form)) => !form.unchanged(),
            Some(Form::Replies(form)) => form.changed(),
            Some(Form::Categories(_)) | None => false,
        }
    }

    /// Whether a name or an address differs from what is saved while it is being typed.
    pub(crate) fn typing(&self) -> bool {
        self.typing
    }

    /// Whether Save would save the form in view now: Automatic Replies may wait for their
    /// server's answer, or for the permission; Account Settings says why not, if it can't.
    fn can_save(&self, app: &MailApp) -> bool {
        match &self.form {
            Some(Form::Replies(form)) => form.can_save(app),
            _ => true,
        }
    }

    /// What the Save bar says: why Save waits, while it does, else that there are changes.
    fn said(&self, app: &MailApp) -> &'static str {
        match &self.form {
            Some(Form::Replies(form)) if app.auto_replies.busy_for(form.account) == Some(true) => {
                if mailcraft_engine::cmd::auto_replies::is_ews(&app.session.mailbox, form.account) {
                    tl!("Sending to your Exchange server…")
                } else {
                    tl!("Sending to Microsoft 365…")
                }
            }
            Some(Form::Replies(form))
                if app.session.driver.auto_replies.perm.get(&form.account) == Some(&crate::auto_replies::Permission::Asking) =>
            {
                tl!("Can be saved once Microsoft answers")
            }
            _ => tl!("Unsaved changes"),
        }
    }

    /// The form in view goes: what is under way in it stops, as when its window closes.
    fn drop_form(&mut self, app: &mut MailApp) {
        if let Some(Form::Settings(mut form)) = self.form.take() {
            form.give_up(app);
        }
    }
}

/// Let the page go when it is out of view: its form goes, as its window would close (#798); the
/// account and the tab chosen stay for the next time. A form with changes that aren't saved stays
/// too, as a window with them would: File closed by something else (a desktop alert, a reminder,
/// a file opened from outside) loses nothing, and File › Accounts shows them again. Run each frame
/// of the main window.
pub(crate) fn follow(app: &mut MailApp) {
    // (A close held for changes that were then saved or cancelled is held again for new ones.)
    if app.accounts_page.quit_held && !app.accounts_page.unsaved() {
        app.accounts_page.quit_held = false;
    }
    let in_view = app.ui.backstage && app.ui.backstage_page == "accounts";
    if !in_view {
        // (Edit Order, and the mail kept here brought into view, end with the page.)
        (app.accounts_page.ordering, app.accounts_page.to_offline) = (false, false);
        app.accounts_page.leaving = None;
        (app.accounts_page.typing, app.accounts_page.closing) = (false, false);
    }
    // (An account that went, removed here or by an agent, takes its form with it.)
    let gone = app.accounts_page.account != 0 && app.session.mailbox.account(app.accounts_page.account).is_none();
    if (in_view && !gone) || (app.accounts_page.form.is_none() && app.accounts_page.going.is_none() && !gone) {
        return;
    }
    // (A question about leaving goes with the page: it is asked again if the owner leaves again.)
    app.accounts_page.going = None;
    if !gone && app.accounts_page.unsaved() {
        return;
    }
    let mut page = std::mem::take(&mut app.accounts_page);
    page.drop_form(app);
    if !gone {
        (app.accounts_page.account, app.accounts_page.tab) = (page.account, page.tab);
    }
}

/// Closing the window while the page has changes that aren't saved: the page is shown with them,
/// saying so, and `true`; the next close leaves them unsaved, as File › Signatures does (#1746).
///
/// A name or an address still being typed is taken first, and the window then closes by itself.
pub(crate) fn hold_quit(app: &mut MailApp) -> bool {
    if app.accounts_page.typing {
        app.accounts_page.closing = true;
        return true;
    }
    if !app.accounts_page.unsaved() {
        app.accounts_page.quit_held = false;
        return false;
    }
    if std::mem::replace(&mut app.accounts_page.quit_held, true) {
        return false;
    }
    // A close that waited for a save would come by itself, and be taken for the next one; nor may
    // an Open that waited bring another mailbox under what isn't saved (as File › Signatures).
    app.closing_after_save = None;
    app.quit_requested = false;
    app.drop_for_close();
    app.ui.backstage = true;
    app.ui.backstage_page = "accounts".into();
    app.status(tl!("The settings on File › Accounts have changes that aren't saved: save or cancel them, or close again to leave them unsaved."));
    true
}

/// The mailbox was replaced: what the page held was the old one's.
pub(crate) fn forget(app: &mut MailApp) {
    let mut page = std::mem::take(&mut app.accounts_page);
    page.drop_form(app);
}

/// Where the page keeps `what` in egui's memory (a field being typed in, a question waiting for an
/// answer): its own for each mailbox opened, so that what was kept for an account of the one before
/// is never shown for, or done to, the account of the next one that has its id.
pub(crate) fn key(app: &MailApp, what: impl std::hash::Hash + std::fmt::Debug) -> egui::Id {
    egui::Id::unique(("accounts_page", app.session.openings(), what))
}

/// The text of the field `id`: what is being typed in it, or was in the pass before (Shift+Tab, or
/// a press in a field drawn after it, takes the keyboard off it first, and what was typed is still
/// to be taken); else `now`, what is saved.
fn typed(ui: &egui::Ui, id: egui::Id, now: &str) -> String {
    let pass = ui.ctx().cumulative_pass_nr();
    let kept = ui.data(|d| d.get_temp::<(String, u64)>(id)).filter(|(_, at)| at.saturating_add(1) >= pass);
    kept.map_or_else(|| now.to_string(), |(text, _)| text)
}

/// Keep what is being typed in the field `id` for the next pass ([`typed`]).
fn keep_typed(ui: &egui::Ui, id: egui::Id, text: &str, now: &str) {
    let pass = ui.ctx().cumulative_pass_nr();
    ui.data_mut(|d| {
        d.insert_temp(id, (text.to_string(), pass));
        if text.trim() != now.trim() {
            d.insert_temp(typing_key(), pass);
        }
    });
}

/// What was typed in the field `id` is taken, or given up.
fn forget_typed(ui: &egui::Ui, id: egui::Id) {
    ui.data_mut(|d| d.remove::<(String, u64)>(id));
}

/// Where the last pass in which a field differed from what is saved is kept.
fn typing_key() -> egui::Id {
    egui::Id::unique("accounts_page_typing")
}

/// Put `account`'s `tab` in view; the form of what was in view goes.
fn switch(app: &mut MailApp, account: Id, tab: Tab) {
    let mut page = std::mem::take(&mut app.accounts_page);
    page.drop_form(app);
    (app.accounts_page.account, app.accounts_page.tab) = (account, tab);
}

/// `ui.backstage`'s part for this page, before it changes anything: refused when it would leave
/// changes that aren't saved (`to` is where File would be then: a page, `None` closed), or when
/// `p.account` or `p.tab` names what isn't there.
pub(crate) fn check(app: &MailApp, p: &Value, to: Option<&str>) -> Result<(), String> {
    let page = &app.accounts_page;
    let here = app.ui.backstage && app.ui.backstage_page == "accounts";
    // (One of the wrong type is refused, never taken as the one in view.)
    let account = match p.get("account") {
        None => None,
        Some(_) => Some(mailcraft_engine::p::u64(p, "account").ok_or_else(|| "`account` is an account's id, a number".to_string())?),
    };
    let tab = match p.get("tab") {
        None => None,
        Some(tab) => Some(tab.as_str().ok_or_else(|| "`tab` is the name of a tab, a string".to_string())?),
    };
    if to == Some("accounts") {
        if let Some(id) = account {
            let row =
                app.session.mailbox.account_row(id).ok_or_else(|| crate::i18n::fmt(tl!("No account with id {id}"), &[("id", &id.to_string())]))?;
            // (An online archive is shown with its account: it has no page of its own.)
            if row.is_archive() {
                return Err(tl!("An online archive has no page of its own on File › Accounts: it is shown with its account").to_string());
            }
            if let Some(code) = tab {
                let wanted = Tab::from_code(code).ok_or_else(|| format!("no account tab \"{code}\""))?;
                if !tabs(app, &row).contains(&wanted) {
                    return Err(crate::i18n::fmt(tl!("This account has no {tab} tab"), &[("tab", wanted.label())]));
                }
            }
        } else if let Some(code) = tab {
            let wanted = Tab::from_code(code).ok_or_else(|| format!("no account tab \"{code}\""))?;
            let row = page.account(app).and_then(|id| app.session.mailbox.account_row(id));
            if !row.is_some_and(|row| tabs(app, &row).contains(&wanted)) {
                return Err(crate::i18n::fmt(tl!("This account has no {tab} tab"), &[("tab", wanted.label())]));
            }
        }
    }
    if !page.unsaved() {
        return Ok(());
    }
    let same_account = account.is_none_or(|id| Some(id) == page.account(app));
    let same_tab = tab.and_then(Tab::from_code).is_none_or(|tab| tab == page.tab(app));
    // Another account or tab would drop them, in view or kept while File was closed ([`follow`]);
    // leaving the page keeps them only when it isn't in view already.
    let stays = if to == Some("accounts") { same_account && same_tab } else { !here };
    if stays {
        return Ok(());
    }
    Err(tl!("The settings on File › Accounts have changes that aren't saved: save them, or cancel them, first.").to_string())
}

/// `ui.backstage`'s part for this page, once File shows it: the account and the tab `p` names
/// (checked by [`check`]): another account opens on General unless a tab is named. Answers what is
/// in view, and the tabs of that account.
pub(crate) fn choose(app: &mut MailApp, p: &Value) -> Value {
    let now = (app.accounts_page.account(app), app.accounts_page.tab(app));
    let account = mailcraft_engine::p::u64(p, "account").filter(|id| app.session.mailbox.account(*id).is_some());
    let tab = p.get("tab").and_then(Value::as_str).and_then(Tab::from_code);
    let to = match (account, tab) {
        (Some(id), tab) if Some(id) != now.0 => Some((id, tab.unwrap_or_default())),
        (_, Some(tab)) if tab != now.1 => now.0.map(|id| (id, tab)),
        _ => None,
    };
    if let Some((id, tab)) = to {
        switch(app, id, tab);
    }
    in_view(app)
}

/// What the page shows: the account in view, its tab, and the tabs it has.
pub(crate) fn in_view(app: &MailApp) -> Value {
    let account = app.accounts_page.account(app);
    let tabs: Vec<&str> = account
        .and_then(|id| app.session.mailbox.account_row(id))
        .map(|row| tabs(app, &row))
        .unwrap_or_default()
        .into_iter()
        .map(Tab::code)
        .collect();
    json!({"account": account, "tab": app.accounts_page.tab(app).code(), "tabs": tabs})
}

/// The owner asked, in the window, to go `to`: there once the page in view is drawn ([`leave`]).
pub(crate) fn go(app: &mut MailApp, to: Going) {
    if app.ui.backstage && app.ui.backstage_page == "accounts" {
        app.accounts_page.leaving = Some(to);
        return;
    }
    went(app, to);
}

/// Go where the owner asked to in this pass, or first ask about the changes that aren't saved.
/// After the page is drawn: a name still being typed there is the account's by then, even when the
/// click that leaves it is pressed and let go in one pass.
fn leave(app: &mut MailApp, ctx: &egui::Context) {
    let Some(to) = app.accounts_page.leaving.take() else { return };
    if app.accounts_page.unsaved() {
        app.accounts_page.going = Some(to);
    } else {
        went(app, to);
    }
    ctx.request_repaint();
}

/// Go `to`, through `ui.backstage`.
fn went(app: &mut MailApp, to: Going) {
    let params = match to {
        Going::Account(id, tab) => json!({"value": true, "page": "accounts", "account": id, "tab": tab.code()}),
        Going::Page(Some(page)) => json!({"value": true, "page": page}),
        Going::Page(None) => json!({"value": false}),
    };
    if let Err(e) = app.run("ui.backstage", params) {
        app.status(e);
    }
}

/// The question about the changes that aren't saved, while it is up, and what its answer does.
fn ask(app: &mut MailApp, ctx: &egui::Context) {
    let Some(to) = app.accounts_page.going.clone() else { return };
    let name = app.accounts_page.account(app).and_then(|id| app.session.mailbox.account_row(id)).map(|row| title(&row)).unwrap_or_default();
    let work = crate::agent_gate::work(app);
    let Some(answer) = crate::dialogs::unsaved_changes(ctx, &mut app.hit, HOST, &name, work) else { return };
    app.accounts_page.going = None;
    match answer {
        Unsaved::Cancel => {}
        Unsaved::Discard => {
            let mut page = std::mem::take(&mut app.accounts_page);
            page.drop_form(app);
            (app.accounts_page.account, app.accounts_page.tab) = (page.account, page.tab);
            went(app, to);
        }
        Unsaved::Save => {
            if save(app) {
                went(app, to);
            }
        }
    }
}

/// Save the form in view, as its OK or Save does; `true` when it is saved (else its error is on
/// it, or the page's bar says what Save waits for).
fn save(app: &mut MailApp) -> bool {
    if !app.accounts_page.can_save(app) {
        app.status(app.accounts_page.said(app));
        return false;
    }
    match app.accounts_page.form.take() {
        Some(Form::Settings(mut form)) => {
            // (Save on an account's settings saves them, or says why not: it starts no check of
            // the servers and no sign-in, which other buttons of the form do.)
            if form.act(app, crate::account_setup::Action::Go) {
                return true;
            }
            app.accounts_page.form = Some(Form::Settings(form));
            false
        }
        Some(Form::Replies(mut form)) => {
            // (Kept: it shows what was saved while the change is on its way.)
            let saved = form.save(app);
            app.accounts_page.form = Some(Form::Replies(form));
            saved
        }
        other => {
            app.accounts_page.form = other;
            true
        }
    }
}

/// What an account is called on the page: its address, and its name while it has none; a mailbox
/// on this computer alone as File › Info called it. Shown as the folder pane shows it (#454).
pub(crate) fn title(row: &AccountRow<'_>) -> String {
    let shown = row.shown_name(crate::nav::ACCOUNT_NAME);
    if shown.is_empty() { tl!("On this computer").to_string() } else { shown }
}

/// What kind of account `row` is, in a word or two, as the list and the page's header say it.
fn kind_name(row: &AccountRow<'_>) -> &'static str {
    if row.is_shared() {
        tl!("Shared mailbox")
    } else if row.is_archive() {
        tl!("Online archive")
    } else if row.kind == mailcraft_model::AccountKind::Unknown {
        tl!("Added by a newer MailCraft")
    } else if row.kind.needs_switch() {
        tl!("Zimbra")
    } else if !row.has_server() {
        tl!("On this computer")
    } else if row.can_sync_rules() || row.can_switch_to_graph() {
        tl!("Microsoft 365")
    } else if row.kind == mailcraft_model::AccountKind::Exchange {
        tl!("Exchange server")
    } else if row.kind == mailcraft_model::AccountKind::Jmap {
        tl!("JMAP")
    } else if row.oauth.as_ref().is_some_and(|o| o.provider == mailcraft_model::OAuthProvider::Google) {
        tl!("Google")
    } else {
        tl!("IMAP")
    }
}

/// Whether `row` has a name of its own and an address: the address is said under the name then.
fn named(row: &AccountRow<'_>) -> bool {
    let (name, email) = (row.name.trim(), row.email.trim());
    !name.is_empty() && !email.is_empty() && !name.eq_ignore_ascii_case(email)
}

/// Whether everything of `row` is on this computer alone: an account of this computer's, not a
/// shared mailbox, an online archive or one a newer MailCraft added (which may have a server this
/// version doesn't know).
fn is_only_here(row: &AccountRow<'_>) -> bool {
    kept::is_only_here(row) && !row.is_shared() && !row.is_archive() && row.kind != mailcraft_model::AccountKind::Unknown
}

/// The line under an account's name in the list: its address, when the name isn't it; else its
/// kind.
fn list_detail(row: &AccountRow<'_>) -> String {
    if is_only_here(row) {
        tl!("No server").to_string()
    } else if named(row) {
        row.email.trim().to_string()
    } else {
        kind_name(row).to_string()
    }
}

/// The line under the account's name on its page: its address when the name isn't it, and its
/// kind.
fn subtitle(row: &AccountRow<'_>) -> String {
    if is_only_here(row) {
        tl!("Mail, calendar and contacts kept only on this computer").to_string()
    } else if named(row) {
        format!("{} · {}", row.email.trim(), kind_name(row))
    } else {
        kind_name(row).to_string()
    }
}

// ---- the list of accounts ----

/// The list beside the page, in a window wide enough for both: the accounts in the folder pane's
/// order, with Edit Order to put them in another, and Add Account.
pub(crate) fn list(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let ordering = app.accounts_page.ordering;
    ui.add_space(20.0);
    order_line(app, ui, t, (18.0, 12.0));
    ui.add_space(4.0);
    let in_view = app.accounts_page.account(app);
    // (Room under it for Add Account, and Import accounts from GNOME where there is GNOME.)
    let under = if app.services.gnome_discovery().is_some() { 100.0 } else { 60.0 };
    egui::ScrollArea::vertical().id_salt("accounts_list").auto_shrink([false, true]).max_height((ui.available_height() - under).max(ROW_H)).show(
        ui,
        |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            rows(app, ui, t, in_view);
        },
    );
    if ordering {
        return;
    }
    ui.add_space(6.0);
    let tip = tl!(
        "Type your e-mail address and MailCraft finds the rest: Microsoft 365, Outlook.com, Google and other providers, or a mailbox on this device only"
    );
    if add_row(app, ui, t, tl!("Add Account"), tip, "accountsAdd") {
        let _ = app.run("ui.dialog", json!({"name": "account"}));
    }
    // An account GNOME Online Accounts keeps, linked or set up apart (#989), where GNOME is.
    let gnome = tl!("Link an existing GNOME mail account or set it up separately");
    if app.services.gnome_discovery().is_some() && add_row(app, ui, t, tl!("Import accounts from GNOME…"), gnome, "accountsGnome") {
        let _ = app.run("ui.dialog", json!({"name": "gnomeAccounts"}));
    }
}

/// The line over the list (`inset` from its start and its end): the order the accounts are in, and
/// Edit Order, Done while the list has its arrows.
fn order_line(app: &mut MailApp, ui: &mut Ui, t: &Tokens, (start, end): (f32, f32)) {
    let ordering = app.accounts_page.ordering;
    let own = crate::nav::owners(&app.session.mailbox).len();
    let said = if ordering { tl!("Move each account with the arrows") } else { tl!("In the folder pane's order") };
    crate::rtl::line(ui, |ui| {
        ui.add_space(start);
        // Edit Order or Done at the line's end first, and what it says in the room left, on two
        // lines where it needs them (Hebrew's is long).
        ui.with_layout(crate::rtl::trailing_layout(egui::Align::Center), |ui| {
            if own > 1 || ordering {
                ui.add_space(end);
                let label = if ordering { tl!("Done") } else { tl!("Edit Order") };
                let button = ui.add(egui::Button::new(egui::RichText::new(label).font(semibold(12.5)).color(t.accent_text)).frame(false));
                app.hit.add("accountsOrder", 0, button.rect);
                if button.clicked() {
                    app.accounts_page.ordering = !ordering;
                }
            }
            ui.with_layout(crate::rtl::leading_layout(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(said).font(regular(12.0)).color(t.text_dim)).wrap());
            });
        });
    });
}

/// A row under the list that adds accounts, `label` with `tip`, `hit` in the hit map; `true` when
/// it is clicked.
fn add_row(app: &mut MailApp, ui: &mut Ui, t: &Tokens, label: &str, tip: &str, hit: &'static str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let r = r.shrink2(vec2(8.0, 0.0));
    if resp.hovered() {
        ui.painter().rect_filled(r, 6.0, t.hover);
    }
    // (In Hebrew from the right.)
    let (x_at, rtl) = (|inset: f32| crate::rtl::x_at(r, inset), crate::rtl::is_rtl());
    icons::paint(ui.painter(), Rect::from_center_size(pos2(x_at(18.0), r.center().y), vec2(14.0, 14.0)), "plus", t.accent_text, t.accent_text);
    crate::theme::paint_clipped_from(ui.painter(), pos2(x_at(34.0), r.center().y), r.width() - 40.0, label, semibold(13.0), t.accent_text, rtl);
    app.hit.add(hit, 0, r);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp.on_hover_text(tip).clicked()
}

/// The accounts with something that waits for the owner, as their Local / Server lines say, in the
/// list's order: worked out again once a second at most.
fn attention(app: &mut MailApp, ctx: &egui::Context) -> Vec<Id> {
    let (now, pass) = (ctx.input(|i| i.time), ctx.cumulative_pass_nr());
    if let Some((at, worked, ids)) = &app.accounts_page.attention
        && (0.0..1.0).contains(&(now - at))
    {
        // (Drawn again once it is worked out again, should nothing else draw the window: what
        // changed meanwhile is never left on screen.)
        if *worked != pass {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((1.0 - (now - at)).clamp(0.0, 1.0)));
        }
        return ids.clone();
    }
    let ids: Vec<Id> = app.session.mailbox.account_rows().into_iter().filter(|row| kept::needs_attention(app, row)).map(|row| row.id).collect();
    app.accounts_page.attention = Some((now, pass, ids.clone()));
    ids
}

/// The rows of the list, with the drag that puts an account in another place.
fn rows(app: &mut MailApp, ui: &mut Ui, t: &Tokens, in_view: Option<Id>) {
    let own = crate::nav::owners(&app.session.mailbox);
    let attention = attention(app, ui.ctx());
    // (Whether something of it needs the owner, as its Local / Server says: marked on its row.)
    let rows: Vec<(Id, String, String, bool, mailcraft_model::Address, bool)> = app
        .session
        .mailbox
        .account_rows()
        .into_iter()
        .map(|row| {
            let needs = attention.contains(&row.id);
            (row.id, title(&row), list_detail(&row), row.is_shared() || row.is_archive(), row.address(), needs)
        })
        .collect();
    let ordering = app.accounts_page.ordering;
    let rtl = crate::rtl::is_rtl();
    let mut blocks: Vec<crate::nav::Block> = Vec::new();
    let mut end = ui.cursor().top();
    for (id, name, detail, set_in, address, needs) in rows {
        let arrows = ordering && own.contains(&id);
        let movable = own.len() > 1 && own.contains(&id);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
        let resp = ui.interact(row, ui.scope_id().with(("accounts_row", id)), if movable { Sense::click_and_drag() } else { Sense::click() });
        if movable {
            resp.dnd_set_drag_payload(ListDrag(id));
            blocks.push(crate::nav::Block { account: id, top: row.min.y, line: row.min.y - 1.0 });
        }
        end = row.max.y;
        // A shared mailbox set in under its account, from the start of the row: the right in Hebrew,
        // where everything of a row is laid out from the right.
        let set_in = if set_in { SET_IN } else { 0.0 };
        let (start, end) = if rtl { (8.0, 8.0 + set_in) } else { (8.0 + set_in, 8.0) };
        let r = Rect::from_min_max(pos2(row.min.x + start, row.min.y), pos2(row.max.x - end, row.max.y));
        let (x_at, end_at) = (|inset: f32| crate::rtl::x_at(r, inset), |inset: f32| crate::rtl::x_at(r, r.width() - inset));
        let chosen = in_view == Some(id);
        if chosen {
            ui.painter().rect_filled(r, 6.0, t.accent_soft);
            ui.painter().rect_filled(
                Rect::from_min_size(pos2(x_at(0.0).min(x_at(3.0)), r.center().y - 10.0), vec2(3.0, 20.0)),
                1.5,
                t.backstage_mark,
            );
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 6.0, t.hover);
        }
        let radius = if set_in > 0.0 { 14.0 } else { 17.0 };
        crate::widgets::avatar(ui, pos2(x_at(12.0 + radius), r.center().y), radius, &address);
        let text_x = x_at(24.0 + 2.0 * radius);
        let text_w = (r.width()
            - (24.0 + 2.0 * radius)
            - if arrows {
                60.0
            } else if needs {
                30.0
            } else {
                8.0
            })
        .max(0.0);
        if arrows {
            // Edit Order's arrows: up and down by one, as Move Up and Move Down do.
            for (n, (icon, up, label)) in [("moveUp", true, tl!("Move Up")), ("moveDown", false, tl!("Move Down"))].into_iter().enumerate() {
                let before = crate::nav::move_before(&own, id, up);
                let cell = Rect::from_center_size(pos2(end_at(44.0 - 26.0 * n as f32), r.center().y), vec2(24.0, 24.0));
                let arrow = ui.interact(cell, ui.scope_id().with(("accounts_arrow", id, up)), Sense::click());
                let ink = if before.is_none() {
                    t.text_disabled
                } else if arrow.hovered() {
                    t.text
                } else {
                    t.icon
                };
                if arrow.hovered() && before.is_some() {
                    ui.painter().rect_filled(cell, 4.0, t.hover);
                }
                icons::paint(ui.painter(), cell.shrink(5.0), icon, ink, ink);
                let said = format!("{label}: {name}");
                arrow.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, before.is_some(), &said));
                if arrow.clicked()
                    && let Some(before) = before
                {
                    let _ = app.run("account.move", json!({"id": id, "before": before}));
                }
            }
        } else if needs {
            let mark = Rect::from_center_size(pos2(end_at(16.0), r.center().y), vec2(15.0, 15.0));
            icons::paint(ui.painter(), mark, "warning", t.orange, t.orange);
        }
        let ink = if chosen { t.accent_soft_text } else { t.text };
        paint_clipped_from(ui.painter(), pos2(text_x, r.min.y + 17.0), text_w, &name, semibold(13.0), ink, rtl);
        paint_clipped_from(ui.painter(), pos2(text_x, r.min.y + 34.0), text_w, &detail, regular(11.5), t.text_dim, rtl);
        app.hit.add("accountsRow", id, r);
        let said = if needs { format!("{name}, {}", tl!("needs attention")) } else { name.clone() };
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, &said));
        let resp = resp.on_hover_text(format!("{name}\n{detail}"));
        if resp.clicked() && !chosen {
            go(app, Going::Account(id, Tab::General));
        }
        // The keyboard's and the menu's way of a drag, as in the folder pane (#702).
        if movable {
            resp.context_menu(|ui| {
                ui.set_min_width(190.0);
                for (label, up) in [(tl!("Move Up"), true), (tl!("Move Down"), false)] {
                    let before = crate::nav::move_before(&own, id, up);
                    if ui.add_enabled(before.is_some(), egui::Button::new(label).min_size(vec2(180.0, 0.0))).clicked() {
                        if let Some(before) = before {
                            let _ = app.run("account.move", json!({"id": id, "before": before}));
                        }
                        ui.close();
                    }
                }
            });
        }
    }
    drop_here(app, ui, t, &blocks, end);
}

/// While an account is dragged up or down the list: a line in the gap where it would go, and on
/// letting go there `account.move`, as in the folder pane (#702). Letting go where it is, or
/// outside the list, changes nothing.
fn drop_here(app: &mut MailApp, ui: &mut Ui, t: &Tokens, blocks: &[crate::nav::Block], end: f32) {
    let Some(drag) = egui::DragAndDrop::payload::<ListDrag>(ui.ctx()) else { return };
    let Some(pos) = ui.ctx().pointer_interact_pos() else { return };
    let Some(from) = blocks.iter().position(|b| b.account == drag.0) else { return };
    let list = ui.clip_rect();
    if !ui.rect_contains_pointer(list) {
        return;
    }
    let gap = crate::nav::gap_at(blocks, end, pos.y);
    let y = blocks.get(gap).map_or(end + 1.0, |b| b.line);
    let (left, right) = (list.min.x + 10.0, list.max.x - 10.0);
    ui.painter().line_segment([pos2(left, y), pos2(right, y)], Stroke::new(2.0, t.accent));
    app.hit.add("accountsGap", gap as u64, Rect::from_min_max(pos2(left, y - 3.0), pos2(right, y + 3.0)));
    if ui.input(|i| i.pointer.any_released()) {
        egui::DragAndDrop::clear_payload(ui.ctx());
        if gap != from && gap != from + 1 {
            let before = blocks.get(gap).map(|b| b.account);
            let _ = app.run("account.move", json!({"id": drag.0, "before": before}));
        }
    }
}

// ---- the account's page ----

/// The page of the account in view: in a narrow window (`narrow`) the drop-down of the accounts
/// over it; the account's name and what it is; its tabs; the tab in view. In Hebrew it is laid
/// out from the right, at the right edge.
pub(crate) fn page(app: &mut MailApp, ui: &mut Ui, t: &Tokens, narrow: bool) {
    let ctx = ui.ctx().clone();
    ask(app, &ctx);
    if app.accounts_page.closing {
        // (The field is left, as by a click elsewhere: what was typed in it is taken below.)
        ctx.memory_mut(|m| {
            if let Some(field) = m.focused() {
                m.surrender_focus(field);
            }
        });
    }
    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
    crate::rtl::body(ui, |ui| page_in(app, ui, t, narrow));
    app.accounts_page.typing = ctx.data(|d| d.get_temp::<u64>(typing_key())) == Some(ctx.cumulative_pass_nr());
    if app.accounts_page.closing && !app.accounts_page.typing {
        app.accounts_page.closing = false;
        app.quit_requested = true;
        ctx.request_repaint();
    }
    leave(app, &ctx);
}

/// [`page`], in a `ui` whose lines start at the reading edge.
fn page_in(app: &mut MailApp, ui: &mut Ui, t: &Tokens, narrow: bool) {
    let w = ui.available_width().min(PAGE_W);
    // In a narrow window, Edit Order shows the list with its arrows in the page's place, until Done.
    if narrow && app.accounts_page.ordering {
        ui.scope(|ui| {
            ui.set_max_width(w);
            order_line(app, ui, t, (0.0, 0.0));
            ui.add_space(4.0);
            let in_view = app.accounts_page.account(app);
            egui::ScrollArea::vertical().id_salt("accounts_order").auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(w);
                ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                rows(app, ui, t, in_view);
            });
        });
        return;
    }
    // What is in view stays at the top, the tab's content scrolls under it.
    let top = ui.scope(|ui| {
        ui.set_max_width(w);
        if narrow {
            picker(app, ui, t);
        }
        let Some(id) = app.accounts_page.account(app) else {
            no_accounts(app, ui, t);
            return None;
        };
        let row = app.session.mailbox.account_row(id)?;
        let account = row.account().clone();
        let tabs = tabs(app, &row);
        let (name, detail) = (title(&row), subtitle(&row));
        header(app, ui, t, &account, &name, &detail);
        // The empty mailbox's own stand-in has nothing to set: the way to an account instead.
        if app.session.mailbox.placeholder() == Some(id) {
            ui.add_space(8.0);
            no_accounts(app, ui, t);
            return None;
        }
        ui.add_space(4.0);
        let tab = app.accounts_page.tab(app);
        bands(app, ui, t, id, tab, narrow);
        tab_strip(app, ui, t, id, &tabs, tab);
        Some((account, tabs, tab))
    });
    let Some((account, tabs, tab)) = top.inner else { return };
    let id = account.id;
    // Each tab of each account keeps where it was scrolled to.
    egui::ScrollArea::vertical().id_salt(("accounts_tab", id, tab.code())).auto_shrink([false, false]).show(ui, |ui| {
        // (Its lines from the right in Hebrew.)
        crate::rtl::body(ui, |ui| {
            // Never more than is on screen: egui would lay the page out wider and cut it off.
            ui.set_max_width(w);
            ui.add_space(8.0);
            match tab {
                Tab::General => general::show(app, ui, t, &account, &tabs),
                Tab::Connection => connection::show(app, ui, t, &account),
                Tab::AutomaticReplies => replies(app, ui, id),
                Tab::Categories => categories::show(app, ui, t, id),
            }
        });
    });
}

/// Who the account is: its name, its address and what kind of account it is, as its card in File ›
/// Info said; and Remove Account, or Close Shared Mailbox, each asked about first as from File ›
/// Info. The empty mailbox's own stand-in has nothing to remove. Beside them, which account new
/// mail is written from and the way to choose another (#775), as File › Info had it: with two
/// accounts of the owner's at least.
fn header(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &mailcraft_model::Account, name: &str, detail: &str) {
    let removable = account.is_shared() || app.session.mailbox.placeholder() != Some(account.id);
    let mb = &app.session.mailbox;
    let own = mb.account_rows().iter().filter(|row| !row.is_shared()).count();
    // (Some(true): it is the default one; Some(false): it can be made the default.)
    let default = mb
        .account_row(account.id)
        .filter(|_| own > 1)
        .and_then(|row| if row.is_default() { Some(true) } else { row.can_be_default().then_some(false) });
    crate::rtl::line(ui, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(46.0, 46.0), Sense::hover());
        crate::widgets::avatar(ui, r.center(), 23.0, &account.address());
        ui.add_space(6.0);
        ui.with_layout(crate::rtl::trailing_layout(egui::Align::Center), |ui| {
            if removable {
                let (command, label, tip) = if account.is_shared() {
                    (
                        "account.removeSharedMailbox",
                        tl!("Close Shared Mailbox…"),
                        tl!("Close this shared mailbox and remove the mail kept for it here. Nothing on the server changes."),
                    )
                } else {
                    ("account.remove", tl!("Remove Account…"), tl!("Remove this account and the mail kept for it here"))
                };
                let button = ui.add(egui::Button::new(egui::RichText::new(label).color(t.red)).stroke(Stroke::new(1.0, t.red.gamma_multiply(0.6))));
                app.hit.add("accountsRemove", account.id, button.rect);
                if button.on_hover_text(tip).clicked()
                    && let Err(e) = app.run(command, json!({"id": account.id}))
                {
                    app.status(e);
                }
            }
            match default {
                Some(true) => {
                    ui.label(egui::RichText::new(tl!("Default account")).font(regular(12.0)).color(t.text_dim))
                        .on_hover_text(tl!("New mail is written from this account when no other account is in view"));
                }
                Some(false) => {
                    let button = ui.button(tl!("Set as default"));
                    app.hit.add("accountsDefault", account.id, button.rect);
                    if button.on_hover_text(tl!("Write new mail from this account when no other account is in view")).clicked()
                        && let Err(e) = app.run("account.setDefault", json!({"id": account.id}))
                    {
                        app.status(e);
                    }
                }
                None => {}
            }
            ui.with_layout(crate::rtl::column_layout(), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Label::new(egui::RichText::new(name).font(semibold(20.0)).color(t.text)).truncate());
                ui.add(egui::Label::new(egui::RichText::new(detail).font(regular(12.0)).color(t.text_dim)).truncate());
            });
        });
    });
}

/// Under the header, what needs the owner before anything else: an Exchange server's certificate
/// that waits for a decision, an account that still reads its mail over IMAP, and, in a narrow
/// window, other accounts that need attention.
fn bands(app: &mut MailApp, ui: &mut Ui, t: &Tokens, id: Id, tab: Tab, narrow: bool) {
    let Some(row) = app.session.mailbox.account_row(id) else { return };
    let host = row.ews.as_ref().and_then(|e| e.host()).unwrap_or_default().to_string();
    let switch = row.can_switch_to_graph();
    if app.ews_certificate.contains_key(&id) && tab != Tab::Connection {
        let text = crate::i18n::fmt(tl!("{host} shows a certificate MailCraft doesn't know. Mail waits until you decide."), &[("host", &host)]);
        general::banner(ui, t, true, tl!("The server's certificate needs your decision."), &text, |ui| {
            let button = ui.button(tl!("Review Certificate…"));
            app.hit.add("accountsCertificate", id, button.rect);
            if button.clicked() {
                go(app, Going::Account(id, Tab::Connection));
            }
        });
    }
    if switch {
        let text = tl!("Switch to Microsoft Graph to sync its rules, categories, Favorites and shared mailboxes too.");
        general::banner(ui, t, false, tl!("This account still reads its mail over IMAP."), text, |ui| {
            let button = ui.button(tl!("Switch…"));
            app.hit.add("accountsSwitch", id, button.rect);
            if button.clicked()
                && let Err(e) = app.run("ui.graphSwitch", json!({"account": id}))
            {
                app.status(e);
            }
        });
    }
    // In a narrow window, where the list isn't there to mark them: how many other accounts have
    // something that waits for the owner.
    if !narrow {
        return;
    }
    let others: Vec<Id> = attention(app, ui.ctx()).into_iter().filter(|other| *other != id).collect();
    if let Some(first) = others.first().copied() {
        let n = others.len();
        let said = tln!(n, "{n} other account needs attention", "{n} other accounts need attention");
        crate::rtl::line(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            icons::paint(ui.painter(), r, "warning", t.orange, t.orange);
            let link = ui.link(egui::RichText::new(said).font(regular(12.5)));
            app.hit.add("accountsOthers", first, link.rect);
            if link.clicked() {
                go(app, Going::Account(first, Tab::General));
            }
        });
    }
}

/// In a narrow window: the accounts as a drop-down, with Add Account beside it, and Edit Order,
/// which puts the list with its arrows in the page's place.
fn picker(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let in_view = app.accounts_page.account(app);
    let own = crate::nav::owners(&app.session.mailbox).len();
    let rows: Vec<(Id, String, bool)> =
        app.session.mailbox.account_rows().into_iter().map(|row| (row.id, title(&row), row.is_shared() || row.is_archive())).collect();
    let mut picked = None;
    crate::rtl::line_wrapped(ui, |ui| {
        let label = ui.label(egui::RichText::new(tl!("Account")).color(t.text_dim));
        let shown = rows.iter().find(|(id, ..)| Some(*id) == in_view).map(|(_, name, _)| name.clone()).unwrap_or_default();
        let combo = egui::ComboBox::from_id_salt("accounts_picker").selected_text(shown).width(260.0).show_ui(ui, |ui| {
            for (id, name, set_in) in &rows {
                let text = if *set_in { format!("    {name}") } else { name.clone() };
                if ui.selectable_label(in_view == Some(*id), text).clicked() && in_view != Some(*id) {
                    picked = Some(*id);
                }
            }
        });
        app.hit.add("accountsPicker", 0, combo.response.rect);
        combo.response.labelled_by(label.id);
        if ui.link(tl!("Add Account")).clicked() {
            let _ = app.run("ui.dialog", json!({"name": "account"}));
        }
        if app.services.gnome_discovery().is_some() && ui.link(tl!("Import accounts from GNOME…")).clicked() {
            let _ = app.run("ui.dialog", json!({"name": "gnomeAccounts"}));
        }
        if own > 1 {
            // (As the list's: a word that isn't broken over two lines.)
            let label = egui::RichText::new(tl!("Edit Order")).font(semibold(12.5)).color(t.accent_text);
            let order = ui.add(egui::Button::new(label).frame(false));
            app.hit.add("accountsOrder", 0, order.rect);
            if order.clicked() {
                app.accounts_page.ordering = true;
            }
        }
    });
    ui.separator();
    if let Some(id) = picked {
        go(app, Going::Account(id, Tab::General));
    }
}

/// The account's tabs, with a line under the one in view.
fn tab_strip(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: Id, tabs: &[Tab], in_view: Tab) {
    let mut picked = None;
    let top = ui.cursor().top();
    crate::rtl::line_wrapped(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
        for (n, tab) in tabs.iter().enumerate() {
            let on = *tab == in_view;
            let font = if on { semibold(13.0) } else { regular(13.0) };
            let w = ui.painter().layout_no_wrap(tab.label().to_string(), font.clone(), t.text).size().x + 28.0;
            let (r, resp) = ui.allocate_exact_size(vec2(w, 32.0), Sense::click());
            if resp.hovered() && !on {
                ui.painter().rect_filled(r, egui::CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 }, t.hover);
            }
            let ink = if on {
                t.accent_text
            } else if resp.hovered() {
                t.text
            } else {
                t.text_dim
            };
            ui.painter().text(r.center(), Align2::CENTER_CENTER, tab.label(), font, ink);
            if on {
                ui.painter().rect_filled(Rect::from_min_max(pos2(r.min.x, r.max.y - 2.0), r.max), 0.0, t.accent);
            }
            app.hit.add("accountsTab", n as u64, r);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, tab.label()));
            if resp.clicked() && !on {
                picked = Some(*tab);
            }
        }
    });
    let y = ui.cursor().top() - 1.0;
    let line = Rect::from_min_max(pos2(ui.min_rect().min.x, y.max(top)), pos2(ui.max_rect().max.x, y.max(top)));
    ui.painter().hline(line.x_range(), line.min.y, Stroke::new(1.0, t.border));
    if let Some(tab) = picked {
        go(app, Going::Account(account, tab));
    }
}

/// What the page says while the mailbox has no account of the owner's, with Add Account.
fn no_accounts(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    ui.label(egui::RichText::new(tl!("No accounts. Add Account starts one.")).color(t.text_dim));
    ui.add_space(4.0);
    if ui.button(tl!("Add Account")).clicked() {
        let _ = app.run("ui.dialog", json!({"name": "account"}));
    }
}

/// Automatic Replies for `id`, as cards ([`replies::show`]).
fn replies(app: &mut MailApp, ui: &mut Ui, id: Id) {
    let t = Tokens::get(ui.ctx());
    // Where they stand; what stands in the way of a change is said in a band of its own.
    if let Some(now) = app.auto_replies_now(id) {
        let line = crate::i18n::fmt(tl!("Now: {state}."), &[("state", &now)]);
        ui.label(egui::RichText::new(line).font(regular(13.0)).color(t.text_dim));
        ui.add_space(4.0);
    }
    let form = match app.accounts_page.form.take() {
        Some(Form::Replies(form)) if form.account == id => Some(form),
        _ => Draft::open(app, &json!({"account": id})).map(Box::new),
    };
    let Some(mut form) = form else { return };
    let entered = kit::hosted(kit::Host { id: HOST, fill: false, bar: true }, || replies::show(&mut form, app, ui, &t));
    app.accounts_page.form = Some(Form::Replies(form));
    // Enter in one of its dates or times saves, as OK in their window does, when Save would.
    if entered && app.accounts_page.unsaved() && app.accounts_page.can_save(app) {
        save(app);
    }
}

/// The height of the Save bar's line.
const BAR_H: f32 = 32.0;

/// Room at the foot of the page for its Save and Cancel, while the form in view has changes that
/// aren't saved: laid out before the page, so that the bar stays in view however far the page is
/// scrolled. Where the bar goes, for [`bar`] to draw it in after the page: Tab comes to Save after
/// the page's fields, not before them.
pub(crate) fn bar_room(app: &MailApp, ui: &mut Ui, t: &Tokens) -> Option<Rect> {
    if !app.accounts_page.unsaved() {
        return None;
    }
    let room = egui::Panel::bottom("accounts_bar")
        .resizable(false)
        .frame(egui::Frame::NONE.fill(t.surface).inner_margin(egui::Margin { left: 36, right: 36, top: 10, bottom: 10 }))
        .show(ui, |ui| {
            let top = ui.max_rect().top() - 10.0;
            ui.painter().hline(ui.max_rect().x_range(), top, Stroke::new(1.0, t.border));
            ui.allocate_space(vec2(ui.available_width(), BAR_H)).1
        });
    Some(room.inner)
}

/// The page's Save and Cancel, in `room` at its foot ([`bar_room`]), drawn after the page: Save
/// saves the form in view, or the form says why not; Cancel puts back what the account has.
pub(crate) fn bar(app: &mut MailApp, ui: &mut Ui, t: &Tokens, room: Rect) {
    // (Saved on the page meanwhile, by Enter in one of its fields: the room goes next time.)
    if !app.accounts_page.unsaved() {
        ui.ctx().request_repaint();
        return;
    }
    let can = app.accounts_page.can_save(app);
    let said = app.accounts_page.said(app);
    // As wide as the page above it, so that Save sits under the page's end (its left edge in
    // Hebrew).
    let w = room.width().min(PAGE_W);
    let line = if crate::rtl::is_rtl() {
        Rect::from_min_max(pos2(room.max.x - w, room.min.y), room.max)
    } else {
        Rect::from_min_size(room.min, vec2(w, room.height()))
    };
    // The buttons first, at the end, so that they are there whatever the language; what the bar
    // says in the room left, cut short if it must be.
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("accounts_bar").max_rect(line).layout(crate::rtl::trailing_layout(egui::Align::Center)));
    let save_button = crate::widgets::primary_button(&mut ui, tl!("Save"), can);
    app.hit.add("accountsSave", 0, save_button.rect);
    let saved = save_button.clicked();
    let cancel = crate::widgets::plain_button(&mut ui, tl!("Cancel"));
    app.hit.add("accountsCancel", 0, cancel.rect);
    let cancelled = cancel.clicked();
    ui.with_layout(crate::rtl::leading_layout(egui::Align::Center), |ui| {
        let words = ui.add(egui::Label::new(egui::RichText::new(said).font(regular(13.0)).color(t.text)).truncate());
        app.hit.add("accountsSaid", 0, words.rect);
    });
    if saved {
        save(app);
    } else if cancelled {
        let mut page = std::mem::take(&mut app.accounts_page);
        page.drop_form(app);
        (app.accounts_page.account, app.accounts_page.tab) = (page.account, page.tab);
    }
}
