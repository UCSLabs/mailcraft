// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Local / Server (#798): for each kind of thing an account has (its mail, calendar, contacts,
//! tasks, rules, categories, Outlook's Favorites, automatic replies and junk mail lists), whether it
//! is the same as on the account's server, only on this computer, or waits for a permission. Read
//! from the account's checks ([`AccountRow`]) and from where each part's permission stands, as
//! File › Info's lines read them; nothing here asks a server anything.

use mailcraft_model::AccountRow;

use crate::MailApp;
use crate::task_sync::Permission;

/// What a line is about, in the order the card lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Mail,
    Calendar,
    Contacts,
    Tasks,
    Rules,
    Categories,
    Favorites,
    AutomaticReplies,
    JunkMail,
}

impl What {
    /// What the card calls it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            What::Mail => tl!("Mail"),
            What::Calendar => tl!("Calendar"),
            What::Contacts => tl!("Contacts"),
            What::Tasks => tl!("Tasks"),
            What::Rules => tl!("Rules"),
            What::Categories => tl!("Categories"),
            What::Favorites => tl!("Favorites"),
            What::AutomaticReplies => tl!("Automatic replies"),
            What::JunkMail => tl!("Junk mail"),
        }
    }
}

/// Where it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// The same here as on the account's server.
    WithServer,
    /// Read from the server, not changed there from here (yet).
    ReadOnly,
    /// Only on this computer.
    OnlyHere,
    /// Not shown, until the owner allows it.
    NotShown,
    /// Not something MailCraft does for this account.
    NotAvailable,
    /// Something needs the owner.
    Attention,
}

impl State {
    /// The label of its mark.
    pub(crate) fn label(self) -> &'static str {
        match self {
            State::WithServer => tl!("Server"),
            State::ReadOnly => tl!("Server, read-only"),
            State::OnlyHere => tl!("Local"),
            State::NotShown => tl!("Not shown"),
            State::NotAvailable => tl!("Not available"),
            State::Attention => tl!("Needs attention"),
        }
    }
}

/// What the line's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    /// Goes to Mail on this computer, where how much mail is kept here is set.
    KeepLess,
    /// File › Options, where how many messages of each folder are downloaded is set.
    Options,
    /// Asks again for the messages that were left out.
    TryAgain,
    /// Offers to send the tasks that are only here to To Do.
    SendToToDo,
    /// The Rules window.
    Rules,
    /// The Categories tab.
    Categories,
    /// Asks for the permission to read Outlook's Favorites.
    AllowFavorites,
    /// The Automatic Replies tab.
    AutomaticReplies,
    /// Junk E-mail Options.
    JunkOptions,
    /// The Connection tab, where the server's certificate waits for the owner.
    Connection,
    /// Asks for the password of the account's calendar and contacts servers.
    DavPassword,
}

/// One line of the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub what: What,
    pub state: State,
    /// What its mark says: where it is kept, Local or the server by name (Microsoft 365,
    /// imap.example.org…), or where it stands.
    pub mark: String,
    /// More about it, in a few words; empty when the mark says it all.
    pub detail: String,
    pub act: Option<Act>,
}

impl Line {
    fn new(what: What, state: State, detail: impl Into<String>, act: Option<Act>) -> Line {
        Line { what, state, mark: state.label().to_string(), detail: detail.into(), act }
    }

    /// The same line, its mark naming where it is kept.
    fn with_mark(self, mark: impl Into<String>) -> Line {
        Line { mark: mark.into(), ..self }
    }
}

/// Where the mail of `row` is kept besides here, as its mark names it: Microsoft 365, Google, or
/// its server's name (`imap.example.org`).
fn mail_keeper(row: &AccountRow<'_>) -> String {
    use mailcraft_model::OAuthProvider;
    if row.is_shared() || row.can_sync_rules() || row.can_switch_to_graph() {
        return tl!(MICROSOFT).to_string();
    }
    if row.ews.is_none() && row.oauth.as_ref().is_some_and(|o| o.provider == OAuthProvider::Google) {
        return OAuthProvider::Google.label().to_string();
    }
    let host = row
        .ews
        .as_ref()
        .and_then(|ews| ews.host())
        .or_else(|| row.jmap.as_ref().and_then(|jmap| jmap.host()))
        .or_else(|| row.incoming.as_ref().map(|server| server.host.trim()));
    server_mark(host)
}

/// The calendar line of `row` when it isn't kept through Microsoft: on its Exchange server (#962)
/// while that server's settings can be used, both ways; else read from its calendar server
/// (CalDAV, #209) or its JMAP server (#1072), whose calendars are read-only here until changes are
/// sent to it, as they are to a calendar server while that is switched on.
///
/// A JMAP account whose server has listed a calendar is said by that: it may have other calendars on
/// a calendar server, but its own are only read.
fn server_calendar(app: &MailApp, row: &AccountRow<'_>) -> Line {
    if let Some(ews) = row.ews.as_ref().filter(|ews| ews.problem().is_none()) {
        return Line::new(What::Calendar, State::WithServer, "", None).with_mark(server_mark(ews.host()));
    }
    let calendars = row.dav.as_ref().and_then(|dav| dav.calendar_host());
    let its_own = row.jmap.is_some()
        && app.session.mailbox.calendars.iter().any(|c| c.origin.account == row.id && !mailcraft_model::remote::at_address(&c.origin.id));
    let calendars = calendars.filter(|_| !its_own);
    if calendars.is_some() {
        if wants_password(app, row, |dav| &dav.calendar_homes) {
            return Line::new(What::Calendar, State::Attention, tl!("The calendar server needs its password."), Some(Act::DavPassword));
        }
        if app.session.sends_calendar_changes(row.id) {
            return Line::new(What::Calendar, State::WithServer, "", None).with_mark(server_mark(calendars));
        }
        return only_read(app, What::Calendar).with_mark(server_mark(calendars));
    }
    let host = row.jmap.as_ref().and_then(|jmap| jmap.host());
    Line::new(What::Calendar, State::ReadOnly, tl!("Read from the server; it can't be changed here yet"), None).with_mark(server_mark(host))
}

/// What is read from a calendar or contacts server whose owner hasn't said that changes go there
/// (#209): where that is said, while this session may send any.
fn only_read(app: &MailApp, what: What) -> Line {
    let said = if app.session.dav_may_send() {
        tl!("Only read here: whether your changes are sent is in Change… on the Connection tab")
    } else {
        tl!("Read from the server; it can't be changed here yet")
    };
    Line::new(what, State::ReadOnly, said, None)
}

/// Whether one of the servers `homes` names (calendars' or contacts') wants a password of its own that
/// nothing here has. One the store may still hold isn't asked for yet.
fn wants_password(app: &MailApp, row: &AccountRow<'_>, homes: fn(&mailcraft_model::DavServer) -> &Vec<String>) -> bool {
    let Some(dav) = row.dav.as_ref() else { return false };
    let wanted = app.dav_origins_wanting_password(row.id);
    homes(dav)
        .iter()
        .filter_map(|home| mailcraft_model::origin_of(home))
        .any(|origin| wanted.contains(&origin) && !app.dav_secret_may_come(row.id, &origin))
}

/// The mark of what a server keeps: its name, or Server when it has none to show.
fn server_mark(host: Option<&str>) -> String {
    host.map(str::trim).filter(|host| !host.is_empty()).unwrap_or(tl!("Server")).to_string()
}

/// The mark of what Microsoft's server keeps the same as here.
const MICROSOFT: &str = tl_later!("Microsoft 365");
/// The mark of what is read from Microsoft's server and not changed there from here yet.
const READ_FROM_MICROSOFT: &str = tl_later!("Microsoft 365, read-only");

/// Whether nothing of `row` is kept by a server: an account of this computer's, unless it keeps a
/// Microsoft sign-in that its calendar, contacts and to-dos still go through.
pub(crate) fn is_only_here(row: &AccountRow<'_>) -> bool {
    !row.has_server() && !row.can_sync_calendar() && !row.can_sync_contacts() && !row.can_sync_tasks()
}

/// The lines for `row`, in the card's order; none for an account no server keeps (everything of it
/// is on this computer, which the card says in one line instead).
pub(crate) fn lines(app: &MailApp, row: &AccountRow<'_>) -> Vec<Line> {
    if is_only_here(row) {
        return Vec::new();
    }
    let id = row.id;
    // (An account of this computer's with a Microsoft sign-in has its mail only here.)
    let first = if row.has_server() { mail(app, row) } else { Line::new(What::Mail, State::OnlyHere, "", None) };
    let mut out = vec![first];
    out.push(if row.is_shared() {
        shared_calendars(app, row)
    } else if row.can_fetch_working_hours() {
        // (Through Microsoft, with its working hours.)
        Line::new(What::Calendar, State::WithServer, tl!("Working hours too"), None).with_mark(tl!(MICROSOFT))
    } else if row.can_sync_calendar() {
        server_calendar(app, row)
    } else {
        Line::new(What::Calendar, State::OnlyHere, tl!("MailCraft doesn't read a calendar from this account"), None)
    });
    if row.contacts_in_dav() && !row.is_shared() && wants_password(app, row, |dav| &dav.contact_homes) {
        out.push(Line::new(What::Contacts, State::Attention, tl!("The contacts server needs its password."), Some(Act::DavPassword)));
    } else if row.can_sync_contacts() && row.contacts_in_dav() && row.jmap.is_none() {
        // (From its contacts server, CardDAV, #209: read-only unless changes are sent there.)
        let host = server_mark(row.dav.as_ref().and_then(|dav| dav.contact_host()));
        out.push(if app.session.sends_contact_changes(row.id) {
            Line::new(What::Contacts, State::WithServer, "", None).with_mark(host)
        } else {
            only_read(app, What::Contacts).with_mark(host)
        });
    } else if row.can_sync_contacts() {
        // (From Microsoft, from its Exchange server or from its JMAP server.)
        let keeper = match (row.jmap.as_ref(), row.ews.as_ref()) {
            (Some(jmap), _) => server_mark(jmap.host()),
            (None, Some(ews)) => server_mark(ews.host()),
            (None, None) => tl!(MICROSOFT).to_string(),
        };
        out.push(Line::new(What::Contacts, State::WithServer, "", None).with_mark(keeper));
    } else if row.contacts_in_dav() && !row.is_shared() {
        // (Its contacts server, CardDAV, hasn't listed an address book yet, or it has none: nothing
        // is read from it until it does.)
        let said = match row.dav.as_ref().and_then(|dav| dav.contact_host()).map(str::trim).filter(|host| !host.is_empty()) {
            Some(host) => crate::i18n::fmt(tl!("{server} hasn't listed an address book yet"), &[("server", host)]),
            None => tl!("The contacts server hasn't listed an address book yet").to_string(),
        };
        out.push(Line::new(What::Contacts, State::OnlyHere, said, None));
    } else if !row.is_shared() {
        out.push(Line::new(What::Contacts, State::OnlyHere, tl!("MailCraft doesn't read contacts from this account"), None));
    }
    if row.is_shared() {
        return out;
    }
    out.push(tasks(app, row));
    if row.can_have_rules() {
        out.push(rules(app, row));
    }
    out.push(categories(app, row));
    if row.can_fetch_favorites() {
        if crate::favorites_sync::offered(app, id) {
            // (Why it was refused the last time, when it was.)
            let detail = match app.favorites_note_of(id) {
                Some(crate::favorites_sync::Note::Refused(why)) => tl!(&why).to_string(),
                _ => tl!("Microsoft asks for one more permission").to_string(),
            };
            out.push(Line::new(What::Favorites, State::NotShown, detail, Some(Act::AllowFavorites)));
        } else if app.session.mailbox.favorites_from_server.iter().any(|list| list.account == id) {
            out.push(Line::new(What::Favorites, State::WithServer, tl!("At the top of the folder pane"), None).with_mark(tl!(MICROSOFT)));
        }
    }
    out.push(replies(app, row));
    out.push(Line::new(What::JunkMail, State::OnlyHere, tl!("Safe and Blocked Senders"), Some(Act::JunkOptions)));
    out
}

/// A shared mailbox's calendars (#70): read with its account's sign-in once the owner allows it,
/// which ticking one of them asks; as File › Info said.
fn shared_calendars(app: &MailApp, row: &AccountRow<'_>) -> Line {
    use mailcraft_engine::sync_driver::SharedPermission as Shared;
    let line = app.shared_calendar_line(row.id).unwrap_or_default();
    let state = match app.session.driver.calendar.shared_perm.get(&row.id) {
        Some(Shared::Given | Shared::Allowed) => State::WithServer,
        None => State::NotShown,
        Some(Shared::Asking) => State::NotShown,
        Some(Shared::Needed | Shared::Declined | Shared::Refused(_)) => State::Attention,
    };
    let line = Line::new(What::Calendar, state, line, None);
    if state == State::WithServer { line.with_mark(tl!(MICROSOFT)) } else { line }
}

/// Whether something of `row` waits for its owner, as its lines say: a certificate to decide on,
/// mail that couldn't be downloaded, a permission to give. A change of automatic replies that
/// waits for Microsoft's answer is marked too, but waits for Microsoft, not for the owner.
pub(crate) fn needs_attention(app: &MailApp, row: &AccountRow<'_>) -> bool {
    lines(app, row).iter().any(|line| line.state == State::Attention && line.what != What::AutomaticReplies)
}

/// Its mail: messages that couldn't be downloaded, else how much of it is kept here.
fn mail(app: &MailApp, row: &AccountRow<'_>) -> Line {
    // An Exchange server's certificate that waits for the owner's say: nothing comes until then.
    if app.ews_certificate.contains_key(&row.id) {
        return Line::new(What::Mail, State::Attention, tl!("Waiting for your decision on the server's certificate"), Some(Act::Connection));
    }
    // Its sign-in was turned down or ran out (#1556): no mail arrives until the owner signs in.
    if row.needs_sign_in() {
        return Line::new(What::Mail, State::Attention, tl!("The account has to be signed in again."), None);
    }
    if let Some(line) = app.left_out_line(row.id) {
        return Line::new(What::Mail, State::Attention, line, Some(Act::TryAgain));
    }
    // A Zimbra account opens with its mail, and nothing of it is downloaded or sent yet.
    if row.kind.needs_switch() {
        let why = if app.session.zimbra {
            tl!("MailCraft doesn't download or send its mail yet")
        } else {
            tl!("Zimbra accounts are switched off: start MailCraft with MAILCRAFT_ZIMBRA=1 to try them")
        };
        return Line::new(What::Mail, State::NotAvailable, why, None);
    }
    // A personal Microsoft account's sending, which waits for a permission (#2603): Sync with
    // Outlook above has the way to give it.
    if let Some((said, ..)) = app.smtp_sync_part(row.id) {
        return Line::new(What::Mail, State::Attention, said, None);
    }
    // Folders of an Exchange server that the last Send/Receive couldn't read.
    if let Some(folders) = app.ews_unreadable.get(&row.id).filter(|folders| !folders.is_empty()) {
        let said = crate::i18n::fmt(tl!("These folders couldn't be read at the last Send/Receive: {folders}"), &[("folders", &folders.join(", "))]);
        return Line::new(What::Mail, State::Attention, said, None);
    }
    let keeper = mail_keeper(row);
    if row.is_shared() {
        // (Read with the sign-in of the account it is opened through, while Microsoft opens it.)
        if let Some(why) = app.shared_refused.get(&row.id) {
            return Line::new(What::Mail, State::Attention, crate::shared_mailboxes::refused_words(*why, row.email.trim()), None);
        }
        let Some(owner) = row.sign_in_account() else {
            let said = tl!("The account it was opened through is gone, or can't open it any more: close it with Close Shared Mailbox");
            return Line::new(What::Mail, State::Attention, said, None);
        };
        let detail = crate::i18n::fmt(tl!("Read with {account}'s sign-in"), &[("account", owner.email.trim())]);
        return Line::new(What::Mail, State::WithServer, detail, None).with_mark(keeper);
    }
    // How far back mail is kept in full where that is set for the account (an IMAP account's too,
    // #653), else how much of each folder.
    let (kept, act) = if row.can_limit_offline_mail() {
        let kept = match row.keep_offline {
            mailcraft_model::KeepOffline::All => tl!("All mail kept here in full").to_string(),
            span => crate::i18n::fmt(tl!("The last {span} kept here in full"), &[("span", crate::keep_offline::label(span))]),
        };
        (kept, Act::KeepLess)
    } else {
        let n = app.session.prefs.sync_limit as usize;
        (tln!(n, "The last {n} message of each folder", "The last {n} messages of each folder"), Act::Options)
    };
    // Over IMAP for a Microsoft account that hasn't switched to Microsoft Graph (the mark names
    // the server).
    let detail = if row.can_switch_to_graph() { crate::i18n::fmt(tl!("Over IMAP · {each}"), &[("each", &kept)]) } else { kept };
    Line::new(What::Mail, State::WithServer, detail, Some(act)).with_mark(keeper)
}

/// Whether a part is kept in step, by where its permission stands: given, or nothing known
/// against it.
fn given(perm: Option<&Permission>) -> bool {
    matches!(perm, None | Some(Permission::Given))
}

/// What a part that waits for Sync with Outlook says.
fn waits() -> &'static str {
    tl!("Until Sync with Outlook is on")
}

fn tasks(app: &MailApp, row: &AccountRow<'_>) -> Line {
    let id = row.id;
    if !row.can_sync_tasks() || app.tasks_line(id).is_none() {
        return Line::new(What::Tasks, State::OnlyHere, "", None);
    }
    if !given(app.session.driver.tasks.perm.get(&id)) {
        return Line::new(What::Tasks, State::OnlyHere, waits(), None);
    }
    // To-dos that exist only here, with the way to send them to To Do (#248).
    match app.local_tasks_line().filter(|_| app.tasks_working_first() == Some(id)) {
        Some((line, _)) => Line::new(What::Tasks, State::WithServer, line, Some(Act::SendToToDo)).with_mark(tl!(MICROSOFT)),
        None => Line::new(What::Tasks, State::WithServer, "", None).with_mark(tl!(MICROSOFT)),
    }
}

fn rules(app: &MailApp, row: &AccountRow<'_>) -> Line {
    let id = row.id;
    if row.can_sync_rules() && app.rules_line(id).is_some() {
        let perm = app.session.driver.rules.perm.get(&id);
        if perm.is_none() && app.session.driver.rules.unreadable.contains(&id) {
            return Line::new(What::Rules, State::NotShown, tl!("The server's rules can't be read with this sign-in"), Some(Act::Rules));
        }
        return if given(perm) {
            Line::new(What::Rules, State::WithServer, "", Some(Act::Rules)).with_mark(tl!(MICROSOFT))
        } else {
            Line::new(What::Rules, State::OnlyHere, tl!("The server's rules aren't read yet"), Some(Act::Rules))
        };
    }
    let n = app.session.mailbox.rules.iter().filter(|rule| rule.account == id).count();
    let detail =
        if n == 0 { tl!("None yet").to_string() } else { tln!(n, "{n} rule, run while MailCraft is open", "{n} rules, run while MailCraft is open") };
    Line::new(What::Rules, State::OnlyHere, detail, Some(Act::Rules))
}

fn categories(app: &MailApp, row: &AccountRow<'_>) -> Line {
    let id = row.id;
    if row.can_sync_categories() && crate::category_sync::category_accounts(&app.session.mailbox).contains(&id) {
        // (Offline, or before the first look, a list MailCraft may not change yet is read-only.)
        let perm = app.category_sync.perm.get(&id);
        let unknown = perm.is_none() && app.session.mailbox.categories_read_only(id).is_some();
        return if given(perm) && !unknown {
            Line::new(What::Categories, State::WithServer, "", Some(Act::Categories)).with_mark(tl!(MICROSOFT))
        } else {
            Line::new(What::Categories, State::ReadOnly, tl!("Read only for now"), Some(Act::Categories)).with_mark(tl!(READ_FROM_MICROSOFT))
        };
    }
    let shared = tl!("One list for the accounts without a list of their own");
    // (Those given to its mail go to its IMAP server once the owner said yes, #3355.)
    if row.categories_on_server() == Some(true) {
        return Line::new(What::Categories, State::WithServer, shared, Some(Act::Categories)).with_mark(mail_keeper(row));
    }
    Line::new(What::Categories, State::OnlyHere, shared, Some(Act::Categories))
}

fn replies(app: &MailApp, row: &AccountRow<'_>) -> Line {
    let id = row.id;
    let cant = || Line::new(What::AutomaticReplies, State::NotAvailable, tl!("MailCraft can't set them for this account"), None);
    if !super::has_auto_replies(app, id) {
        return cant();
    }
    // An Exchange server account's (#2110): read and changed with its password, no permission
    // to ask for.
    if mailcraft_engine::cmd::auto_replies::is_ews(&app.session.mailbox, id) {
        if app.auto_replies_need_password(id) {
            let why = tl!("The account's password is needed first: press Send/Receive and type it");
            return Line::new(What::AutomaticReplies, State::NotShown, why, Some(Act::AutomaticReplies));
        }
        let now = app.auto_replies_now(id).unwrap_or_default();
        let host = row.ews.as_ref().and_then(|ews| ews.host());
        return Line::new(What::AutomaticReplies, State::WithServer, now, Some(Act::AutomaticReplies)).with_mark(server_mark(host));
    }
    if app.auto_replies_sync_part(id).is_none() {
        return cant();
    }
    // A change that waits for Microsoft's answer.
    if app.session.driver.auto_replies.held.contains_key(&id) {
        return Line::new(What::AutomaticReplies, State::Attention, tl!("Your change goes if Microsoft says yes"), Some(Act::AutomaticReplies))
            .with_mark(tl!("Waits for Microsoft"));
    }
    if given(app.session.driver.auto_replies.perm.get(&id)) {
        let now = app.auto_replies_now(id).unwrap_or_default();
        Line::new(What::AutomaticReplies, State::WithServer, now, Some(Act::AutomaticReplies)).with_mark(tl!(MICROSOFT))
    } else {
        Line::new(What::AutomaticReplies, State::ReadOnly, tl!("A change asks for Sync with Outlook first"), Some(Act::AutomaticReplies))
            .with_mark(tl!(READ_FROM_MICROSOFT))
    }
}
