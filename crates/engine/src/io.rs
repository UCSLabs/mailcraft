// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reading and writing files: the mailbox as one self-contained file, and the formats mail,
//! calendars and contacts travel in (`.eml`, `.mbox`, `.ics`, `.vcf`). How a mailbox is kept on
//! disk while it is worked on is `crate::store`.

use mailcraft_model::{AccountKind, FolderKind, Id, Mailbox};
use serde_json::{Value, json};

use crate::cmd::{bad, fail};
use crate::{CmdError, Session};

pub use mailcraft_store::io::{
    BackgroundSave, ContentRef, ContentSource, FAMILY, Format, INDEX_MAGIC, MAILBOX_EXT, MAX_FILE, MAX_MAILBOX_JSON, NEWER, OpenProgress, ReadError,
    SEALED_MAGIC, SaveProgress, SaveReport, SaveStage, read_mailbox, write_mailbox,
};
#[cfg(not(target_arch = "wasm32"))]
pub use mailcraft_store::io::{is_this_users_alone, open_path, read_regular_file, regular_file, regular_file_itself};

/// Why a save wrote nothing then.
pub(crate) fn elsewhere_text() -> mailcraft_i18n::Text {
    said!(
        "The name of this mailbox's file, or of its folder, now leads to another place, so nothing was written there. The mailbox is still open here with all its changes. Save it under another name with File › Save Mailbox As, or put its file back in its place."
    )
}

/// `error`, why a save failed, with what of it can be in the language `lang`.
pub fn save_error(error: &str, lang: mailcraft_i18n::Lang) -> String {
    let text = elsewhere_text();
    match error.strip_suffix(&text.to_string()) {
        Some(file) => format!("{file}{}", text.in_lang(lang)),
        None => error.to_string(),
    }
}

/// Most messages one import takes from an mbox file; the rest are left, and counted.
pub const MAX_IMPORT_MESSAGES: usize = 200_000;

/// The header a message opened from a file (#505) keeps the SHA-256 of that file in, so that the
/// same file opened again finds it. One that came in the file itself is dropped.
pub const OPENED_FROM: &str = mailcraft_mime::OPENED_FILE_HEADER;

/// The SHA-256 of a file, in hex (none in the browser, which opens no files from the system).
pub(crate) fn file_sha256(bytes: &[u8]) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
        Some(digest.as_ref().iter().map(|b| format!("{b:02x}")).collect())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = bytes;
        None
    }
}

/// A message file the system asked MailCraft to open (a double click, a later start; #505):
/// brought into the local folder Imported (never a server's folder, Drafts, the Outbox, Sent,
/// Junk or Deleted Items), as a received message that is read, never a draft. Opened again, the
/// same message (by its Message-ID in that folder, else by the file's SHA-256) is the one there,
/// and nothing is added. Says `opened` (the message) and `already`.
pub fn import_opened(s: &mut Session, name: &str, bytes: &[u8]) -> Result<Value, CmdError> {
    if Format::detect(name, bytes) != Some(Format::Eml) {
        return Err(failed!("{name}: not a message file", name));
    }
    let folder = s.mailbox.imported_folder(false)?;
    let (mut m, sealed) = read_message(bytes);
    let hash = file_sha256(bytes);
    // The same Message-ID (none for both, too), and, when the copy there keeps the SHA-256 of the
    // file it came from, the same file; a copy without one (imported before) by its Message-ID
    // alone, when there is one.
    let same = |x: &mailcraft_model::Message| {
        let stored = x.header(OPENED_FROM);
        x.message_id == m.message_id
            && match stored {
                Some(stored) => hash.as_deref() == Some(stored),
                None => !m.message_id.is_empty(),
            }
    };
    let there = s.mailbox.messages_in(folder).find(|x| !x.draft && same(x)).map(|x| x.id);
    if let Some(id) = there {
        show_opened(s, id);
        return Ok(json!({"format": "eml", "messages": 0, "ids": [id], "folder": folder, "opened": id, "already": true}));
    }
    if let Some(hash) = hash {
        m.headers.push((OPENED_FROM.to_string(), hash));
    }
    (m.id, m.uid, m.folder, m.draft, m.read) = (0, 0, folder, false, true);
    (m.server, m.synced) = (None, None);
    if m.received == 0 {
        m.received = if m.date != 0 { m.date } else { s.now() };
    }
    let (mut m, mut unchecked) = (std::sync::Arc::new(m), 0);
    if !has_room(&mut s.mailbox, &mut m, sealed, &mut unchecked) {
        return Err(fail("this mailbox has no room left for another Encrypted message"));
    }
    let id = s.mailbox.add_message(std::sync::Arc::unwrap_or_clone(m))?;
    show_opened(s, id);
    Ok(json!({"format": "eml", "messages": 1, "ids": [id], "folder": folder, "opened": id, "already": false, "unchecked": unchecked}))
}

/// A message file read to be looked at and not kept (#515): the message as `import_opened` would
/// file it (a received, read message, never a draft, with no number, folder or server of its own,
/// and no hash of its own claimed), and nothing is added to the mailbox. Parsed as every message
/// is; the caller caps the size of `bytes`.
pub fn parse_unfiled(name: &str, bytes: &[u8]) -> Result<mailcraft_model::Message, CmdError> {
    if Format::detect(name, bytes) != Some(Format::Eml) {
        return Err(failed!("{name}: not a message file", name));
    }
    let mut m = mailcraft_mime_model::parse_fetched(bytes);
    m.remove_header(OPENED_FROM);
    // No server of the owner's read it: its hops may all be the file's giver's (#2059).
    m.hops_kept = false;
    m.results_ends_kept = false;
    m.results_asides_kept = false;
    (m.id, m.uid, m.folder, m.draft, m.read) = (0, 0, 0, false, true);
    (m.server, m.synced) = (None, None);
    if m.received == 0 {
        m.received = m.date;
    }
    Ok(m)
}

/// The opened message selected and in the list, as an import's last message is (#485): what a
/// search in view finds is asked afresh, and its folder is shown when the list leaves it out.
fn show_opened(s: &mut Session, id: Id) {
    s.list_due();
    s.sel.messages = vec![id];
    // Asked for from outside the list, so a collapsed group opens for it (#929).
    s.show_selected(true);
}

/// How many messages a file of mail holds, as [`import`] would take them, without reading them
/// (for a question asked before an import, #1401): one for a message file, the separators of an
/// mbox file (at most [`MAX_IMPORT_MESSAGES`]); `None` for any other file.
pub fn count_messages(name: &str, bytes: &[u8]) -> Option<usize> {
    match Format::detect(name, bytes)? {
        Format::Eml => Some(1),
        Format::Mbox => Some(mailcraft_mime_model::count_mbox(bytes).min(MAX_IMPORT_MESSAGES)),
        _ => None,
    }
}

/// A calendar file, as [`import`] reads one.
fn read_calendar(s: &Session, bytes: &[u8]) -> mailcraft_ical::IcsFile {
    // (A character a fold cut in two is put back together first: RFC 5545 §3.1.)
    let whole = mailcraft_charset::fold::mended(bytes);
    // (Times in a zone become the times of the zone the calendar is shown in.)
    mailcraft_ical::parse(&String::from_utf8_lossy(&whole), &crate::cmd::remote::offset_of(s))
}

/// What a calendar file holds, as [`import`] would take it (for a question asked before an import).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarCount {
    pub events: usize,
    pub tasks: usize,
    /// The owner's events that one of the file's takes the place of.
    pub replaced: usize,
}

pub fn count_calendar(s: &Session, bytes: &[u8]) -> CalendarCount {
    let file = read_calendar(s, bytes);
    let own = own_events(s);
    let offset_at = crate::cmd::remote::offset_of(s);
    let (events, tasks) = (file.events.len(), file.tasks.len());
    let theirs = file.events.into_iter().filter_map(|e| replaces(s, &own, &crate::cmd::calendar::tidy_imported(e, &offset_at)));
    CalendarCount { events, tasks, replaced: theirs.map(|(id, _)| id).collect::<std::collections::HashSet<_>>().len() }
}

/// The owner's own events by (UID, organizer): each one's id and calendar.
type OwnEvents = std::collections::HashMap<(String, String), (Id, Id)>;

/// What an event is known by across calendars: its UID and its organizer, as `same_organizer` compares them.
fn event_key(e: &mailcraft_model::Event) -> Option<(String, String)> {
    let organizer = e.organizer.as_ref().map_or("", |who| who.email.trim()).to_ascii_lowercase();
    (!e.uid.is_empty()).then(|| (e.uid.clone(), organizer))
}

/// The local events of calendars that aren't subscribed to, which an import may replace.
fn own_events(s: &Session) -> OwnEvents {
    let mut own = OwnEvents::new();
    for x in s.mailbox.events.values() {
        // (Not a copy of a calendar on the web: the next refresh would take the import away.)
        if let Some(key) = event_key(x)
            && x.origin.is_local()
            && s.mailbox.calendar(x.calendar).is_none_or(|c| !c.is_subscribed())
        {
            own.entry(key).or_insert((x.id, x.calendar));
        }
    }
    own
}

/// The event of `own` that `e`, out of a file, takes the place of, and its calendar: the same
/// event again (same UID, same organizer).
/// A file can carry any UID: one that names another organizer, or none, is a
/// different meeting and is added beside it. One that a server keeps is not the
/// owner's to replace (the next download would bring it back as well) either.
/// (Two that name nobody are the owner's own appointment, exported and imported again.)
fn replaces(s: &Session, own: &OwnEvents, e: &mailcraft_model::Event) -> Option<(Id, Id)> {
    let found = own.get(&event_key(e)?).copied()?;
    s.mailbox.event(found.0).is_some_and(|have| crate::cmd::calendar::same_organizer(have, e)).then_some(found)
}

/// The kind of account the folder an import was meant for belongs to, as the log names it (#1401).
fn kind_name(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::Local => "this computer",
        AccountKind::Imap => "an IMAP account",
        AccountKind::Microsoft => "a Microsoft account",
        AccountKind::Jmap => "a JMAP account",
        AccountKind::Exchange => "an Exchange server account",
        AccountKind::Zimbra => "a Zimbra account",
        AccountKind::Unknown => "an account of a newer MailCraft",
    }
}

/// The same, as the answer of `file.import` names it (`account`).
fn kind_word(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::Local => "local",
        AccountKind::Imap => "imap",
        AccountKind::Microsoft => "microsoft",
        AccountKind::Jmap => "jmap",
        AccountKind::Exchange => "exchange",
        AccountKind::Zimbra => "zimbra",
        AccountKind::Unknown => "unknown",
    }
}

/// The folder mail from a file is meant for (#1401): `folder` (default: the folder in view, or the
/// Inbox), but never an Outbox: with one in view the account's Drafts (or its Inbox), and one named
/// outright is refused. `mail`: the file holds mail (for a calendar or contacts file only the
/// folder is checked). Mail meant for a folder of an account a server keeps then lands on this
/// computer ([`lands_in`]).
pub fn mail_aimed_at(mb: &mailcraft_model::Mailbox, view_folder: Id, folder: Option<Id>, mail: bool) -> Result<Id, CmdError> {
    let explicit = folder.is_some();
    let folder = match folder {
        Some(f) => mb.folder(f).map(|f| f.id).ok_or_else(|| failed!("no folder with id {id}", id = f))?,
        None => mb.folder(view_folder).map(|f| f.id).or_else(|| mb.inbox()).ok_or_else(|| fail("the mailbox has no folders"))?,
    };
    // Mail brought in from a file is mail the owner has not written: it never lands where the next
    // Send/Receive would send it. With an Outbox in view it goes to the account's Drafts instead
    // (or its Inbox); an Outbox named outright is refused.
    if mail && mb.is_send_queue(folder) {
        if explicit {
            return Err(fail("Mail can't be imported into an Outbox: it would be sent. Choose another folder."));
        }
        let account = mb.folder(folder).map_or(0, |f| f.account);
        return [FolderKind::Drafts, FolderKind::Inbox]
            .into_iter()
            .find_map(|kind| mb.folder_of_kind(account, kind))
            .filter(|id| !mb.is_send_queue(*id))
            .ok_or_else(|| fail("Mail can't be imported into an Outbox: it would be sent."));
    }
    Ok(folder)
}

/// Where mail meant for a folder lands ([`lands_in`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lands {
    /// In this folder: the one meant, of this computer's, or this computer's Drafts.
    Folder(Id),
    /// In this computer's Imported folder (made when it isn't there yet).
    Imported,
}

/// Where mail meant for `aimed` ([`mail_aimed_at`]) lands (#1401): there, for a folder of this
/// computer's; for a folder of an account a server keeps, this computer's Drafts when it was
/// meant for Drafts and there is one, else the Imported folder.
pub fn lands_in(mb: &mailcraft_model::Mailbox, aimed: Id) -> Lands {
    let Some(f) = mb.folder(aimed) else { return Lands::Folder(aimed) };
    if mb.account(f.account).is_none_or(|a| a.kind == AccountKind::Local) {
        return Lands::Folder(aimed);
    }
    let drafts = mb.accounts.iter().find(|a| a.kind == AccountKind::Local).and_then(|l| mb.folder_of_kind(l.id, FolderKind::Drafts));
    match drafts {
        Some(d) if f.kind == FolderKind::Drafts => Lands::Folder(d),
        _ => Lands::Imported,
    }
}

/// Bring a file's contents into the mailbox: messages go to `folder` (default: the folder in
/// view, or the Inbox), events to a calendar on this computer (#1050), contacts and to-dos to their lists.
pub fn import(s: &mut Session, name: &str, bytes: &[u8], folder: Option<Id>) -> Result<Value, CmdError> {
    let format = Format::detect(name, bytes).ok_or_else(|| failed!("{name}: not a message, calendar or contact file MailCraft reads", name))?;
    let folder = mail_aimed_at(&s.mailbox, s.view.folder, folder, matches!(format, Format::Eml | Format::Mbox))?;
    match format {
        Format::Mailbox => Err(bad(format!("{name} is a whole mailbox; open it with File › Open"))),
        Format::Eml | Format::Mbox => {
            use mailcraft_mime_model::{MboxItem, MboxReader};
            let one = (format == Format::Eml).then(|| read_message(bytes));
            let many = if one.is_some() { &[] } else { bytes };
            // (Bytes in memory give no error, and no message is over a cap of all of them.)
            let many = MboxReader::new(many, usize::MAX).filter_map(|item| match item {
                Ok(MboxItem::Message(bytes)) => Some(read_message(&bytes)),
                _ => None,
            });
            let messages = one.into_iter().chain(many).map(|(m, sealed)| (std::sync::Arc::new(m), sealed));
            put_mail(s, name, format, folder, messages, NotIn::default(), |_| ())
        }
        Format::Ics => {
            let file = read_calendar(s, bytes);
            if file.events.is_empty() && file.tasks.is_empty() {
                return Err(failed!("{name} has no events or tasks", name));
            }
            let notes = file.notes;
            let mut short = crate::cmd::repeats::Short::default();
            file.events.iter().for_each(|event| short.add(event));
            let (mut events, mut tasks, mut updated) = (Vec::new(), Vec::new(), 0);
            let mut own_uids = own_events(s);
            let offset_at = crate::cmd::remote::offset_of(s);
            for e in file.events {
                // What a file says is cut to size as an invitation's is.
                let mut e = crate::cmd::calendar::tidy_imported(e, &offset_at);
                // The same event again replaces the one already here.
                let key = event_key(&e);
                let existing = replaces(s, &own_uids, &e);
                // What a file brings is the owner's, on this computer, until the owner moves it
                // (#1050): never into a calendar that an account's server keeps, where it would
                // look sent and never be, and where nothing would offer to send it.
                match existing {
                    Some((id, calendar)) => {
                        e.id = id;
                        // (A changed day saved as an event of its own no longer says what instant its series
                        // has it at: the one here does.)
                        e.origin.original = e.origin.original.or(s.mailbox.event(id).and_then(|have| have.origin.original));
                        e.calendar = if crate::cmd::calendar::served(s, calendar) { crate::cmd::calendar::own_calendar_or_new(s)? } else { calendar };
                        if let Some(k) = key
                            && e.calendar != calendar
                        {
                            own_uids.insert(k, (id, e.calendar));
                        }
                        *s.mailbox.event_mut(id)? = e;
                        updated += 1;
                        events.push(id);
                    }
                    None => {
                        e.calendar = crate::cmd::calendar::own_calendar_or_new(s)?;
                        let (calendar, id) = (e.calendar, s.mailbox.add_event(e)?);
                        if let Some(k) = key {
                            own_uids.entry(k).or_insert((id, calendar));
                        }
                        events.push(id);
                    }
                }
            }
            for mut t in file.tasks {
                t.id = 0;
                tasks.push(s.mailbox.add_task(t));
            }
            if let Some(first) = events.first().and_then(|id| s.mailbox.event(*id)) {
                s.sel.event_day = Some(first.start.date);
                s.view.date = first.start.date;
                s.sel.event = Some(first.id);
            }
            log::info!("import: ics, {} events ({updated} replacing one already here), {} tasks, into this computer", events.len(), tasks.len());
            // (`notes`: what was unclear about a time zone in the file, for the owner to read;
            // `messages`: which of its events aren't on all their days.)
            Ok(
                json!({"format": "ics", "events": events.len(), "tasks": tasks.len(), "updated": updated, "method": file.method, "notes": notes, "messages": short.lines()}),
            )
        }
        Format::Vcf => {
            let contacts = mailcraft_vcard::parse_bytes(bytes);
            if contacts.is_empty() {
                return Err(failed!("{name} has no contacts", name));
            }
            let mut ids = Vec::new();
            for mut c in contacts {
                c.id = 0;
                ids.push(s.mailbox.add_contact(c));
            }
            log::info!("import: vcf, {} contacts, into this computer", ids.len());
            s.sel.contact = ids.first().copied();
            if let Some(first) = s.sel.contact {
                crate::cmd::people::reveal(s, first);
            }
            Ok(json!({"format": "vcf", "contacts": ids.len(), "ids": ids}))
        }
    }
}

/// Of a file of mail, what didn't come in.
#[derive(Clone, Copy, Debug, Default)]
struct NotIn {
    /// In the folder already.
    already: usize,
    /// Larger than one message may be.
    too_large: usize,
    /// After the most one import takes.
    not_read: usize,
}

/// The folders whose mail an import meant for `aimed` leaves out (#1401): the one it lands in, when
/// it is there, and `aimed`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn looked_in(mb: &Mailbox, aimed: Id) -> Vec<Id> {
    let landed = match lands_in(mb, aimed) {
        Lands::Folder(f) => Some(f),
        Lands::Imported => mb.accounts.iter().find(|a| a.kind == AccountKind::Local).and_then(|local| {
            let is_it =
                |f: &&mailcraft_model::Folder| f.account == local.id && f.parent.is_none() && f.name.eq_ignore_ascii_case(mailcraft_model::IMPORTED);
            mb.folders.iter().find(is_it).map(|f| f.id)
        }),
    };
    landed.into_iter().filter(|f| *f != aimed).chain([aimed]).collect()
}

/// Put an mbox file read by [`crate::import_mbox::read`] into the mailbox, in one go. Nothing here
/// reads a file: it is quick enough for the window's thread.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn import_read(s: &mut Session, read: crate::import_mbox::Read) -> Result<Value, CmdError> {
    if read.keep_at != s.path {
        return Err(fail("the mailbox was moved to another file while the file was read, so nothing was imported: import it again"));
    }
    // (The folder is there still, and mail may still go to it.)
    let folder = mail_aimed_at(&s.mailbox, s.view.folder, Some(read.folder), true)?;
    // (`written` first, so that it is let go of last: an error takes back what the messages name.)
    let crate::import_mbox::Read { written, name, messages, sealed, already, mut left_out, too_large, not_read, .. } = read;
    let changed = || fail("the mailbox changed while the file was read, so nothing was imported: import it again");
    // (What was left out as it is here still is, or comes in now: a message the file holds twice.)
    if !left_out.is_empty() {
        use crate::cmd::imported_dupes::{Twins, identity};
        let here = Twins::of(&s.mailbox, &looked_in(&s.mailbox, folder));
        left_out.retain(|key| !here.may_hold(key));
        messages.iter().filter_map(|m| identity(m)).for_each(|key| {
            left_out.remove(&key);
        });
        if !left_out.is_empty() {
            return Err(changed());
        }
    }
    let comes_in = |m: &mailcraft_model::Message| written.iter().for_each(|written| written.comes_in(m));
    let done = put_mail(s, &name, Format::Mbox, folder, messages.into_iter().zip(sealed), NotIn { already, too_large, not_read }, comes_in)?;
    // (There was room for it all when the reading started.)
    if crate::store::items_of(&s.mailbox) > crate::store::max_json_items() {
        return Err(changed());
    }
    if let Some(written) = &written {
        written.keep();
    }
    Ok(done)
}

/// What a message read from a file loses with the bytes it came as, when there is no room to keep
/// them (`mailcraft_model::MAX_ORIGINAL`, `MAX_ORIGINALS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sealed {
    /// Nothing: it is neither signed nor Encrypted.
    No,
    /// The check of its signature.
    Signed,
    /// All it says: an Encrypted message is only ever opened from those bytes, and no server has
    /// them again.
    Encrypted,
}

/// The message `bytes` of an mbox or message file that is imported, and what it needs those for.
pub(crate) fn read_message(bytes: &[u8]) -> (mailcraft_model::Message, Sealed) {
    let mut m = mailcraft_mime_model::parse_fetched(bytes);
    from_a_file(&mut m);
    // (A protected one keeps its bytes, unless they are too many in CRLF lines: at most twice these.)
    let sealed = if !m.has_original() && bytes.len() <= mailcraft_model::MAX_ORIGINAL / 2 {
        Sealed::No
    } else if crate::decrypt::kind_of(bytes).is_some() {
        Sealed::Encrypted
    } else if mailcraft_mime::is_protected(bytes) {
        Sealed::Signed
    } else {
        Sealed::No
    };
    (m, sealed)
}

/// Whether `m` may come in: not when it would be an Encrypted message without its bytes. One that
/// comes in without the check of its signature is counted in `unchecked`, and lets go of its bytes
/// here, before what it names on disk is taken as the mailbox's.
pub(crate) fn has_room(mb: &mut Mailbox, m: &mut std::sync::Arc<mailcraft_model::Message>, sealed: Sealed, unchecked: &mut usize) -> bool {
    let kept = sealed == Sealed::No || m.original.as_ref().is_some_and(|o| mb.room_for_original(o.size()));
    if !kept && sealed == Sealed::Signed {
        *unchecked += 1;
        std::sync::Arc::make_mut(m).original = None;
    }
    kept || sealed == Sealed::Signed
}

/// Take off `m`, read from an mbox or message file that is imported, what a file may not say of it.
fn from_a_file(m: &mut mailcraft_model::Message) {
    // No server of the owner's read it: its hops may all be the file's giver's (#2059).
    m.hops_kept = false;
    m.results_ends_kept = false;
    m.results_asides_kept = false;
    // Only a message opened from a file keeps that file's SHA-256 (`import_opened`).
    m.remove_header(OPENED_FROM);
}

/// The messages of the file `name` into the mailbox: into `aimed` ([`mail_aimed_at`]), or, for a
/// folder of an account a server keeps, a local one. `comes_in` is told of each that isn't left out.
fn put_mail(
    s: &mut Session,
    name: &str,
    format: Format,
    aimed: Id,
    messages: impl Iterator<Item = (std::sync::Arc<mailcraft_model::Message>, Sealed)>,
    not_in: NotIn,
    comes_in: impl Fn(&mailcraft_model::Message),
) -> Result<Value, CmdError> {
    let now = s.now();
    let NotIn { mut already, too_large, mut not_read } = not_in;
    let mut messages = messages.peekable();
    if messages.peek().is_none() && already == 0 && too_large == 0 {
        return Err(failed!("{name} has no messages", name));
    }
    // Mail imported for an account that a server keeps goes to a local folder, which is
    // shown (R3 spec S30, #1401): kept among the server's mail, it would look like the
    // server's and never be compared with it. Moved into a Microsoft or an IMAP account
    // from there, it is put on the server (#451).
    let kind = s.mailbox.folder(aimed).and_then(|f| s.mailbox.account(f.account)).map_or(AccountKind::Local, |a| a.kind);
    let served = kind != AccountKind::Local;
    let folder = if served {
        let drafts = s.mailbox.folder(aimed).is_some_and(|f| f.kind == FolderKind::Drafts);
        let local = s.mailbox.imported_folder(drafts)?;
        s.view.folder = local;
        s.view.module = crate::Module::Mail;
        s.view.search.clear();
        local
    } else {
        aimed
    };
    let drafts = s.mailbox.folder(folder).is_some_and(|f| f.kind == FolderKind::Drafts);
    // What the folder it lands in holds already, whole, and, when it was sent to Imported
    // instead, the folder it was meant for (a folder exported and dropped back on the
    // window): the same mail again is left out, and so is a message the file holds twice
    // (#1401). Never what is anywhere else: a folder exported to be kept in an archive of
    // this computer's comes in whole. One index, built once; one with no Message-ID or no
    // date is never taken for another, and always comes in.
    let looked_in: Vec<Id> = if aimed == folder { vec![folder] } else { vec![folder, aimed] };
    let mut here = crate::cmd::imported_dupes::Twins::of(&s.mailbox, &looked_in);
    let mut ids = Vec::new();
    let (mut no_room, mut unchecked) = (0usize, 0usize);
    for (mut m, sealed) in messages {
        if here.holds(&m) {
            already += 1;
            continue;
        }
        if ids.len() >= MAX_IMPORT_MESSAGES {
            not_read += 1;
            continue;
        }
        if !has_room(&mut s.mailbox, &mut m, sealed, &mut unchecked) {
            no_room += 1;
            continue;
        }
        here.add(&m);
        comes_in(&m);
        let mut m = std::sync::Arc::unwrap_or_clone(m);
        m.id = 0;
        m.uid = 0;
        m.folder = folder;
        m.left_gmail_inbox();
        m.draft = drafts;
        if m.received == 0 {
            m.received = if m.date != 0 { m.date } else { now };
        }
        ids.push(s.mailbox.add_message(m)?);
    }
    let format_name = if format == Format::Eml { "eml" } else { "mbox" };
    // What came in, for the log: never a name, an address or a subject.
    log::info!("import: {format_name}, {} imported, {already} already there, meant for a folder of {}", ids.len(), kind_name(kind));
    if let Some(last) = ids.last() {
        // What a search in view finds is asked of the mailbox with them in it.
        s.list_due();
        s.sel.messages = vec![*last];
        // Selected, it is in the list (#485): its folder's, whole, if the list in view
        // leaves it out, and in sight: asked for from outside the list, a collapsed group
        // opens for it (#929).
        s.show_selected(true);
    }
    Ok(json!({
        "format": format_name,
        "messages": ids.len(),
        "already": already,
        "ids": ids,
        "folder": folder,
        "local": served,
        "account": kind_word(kind),
        "drafts": drafts,
        "stoppedAfter": (not_read > 0).then_some(ids.len()),
        "notRead": not_read,
        "tooLarge": too_large,
        "noRoom": no_room,
        "unchecked": unchecked,
    }))
}

/// Whether two paths name the same file, including a link or a different Windows spelling.
/// Absolute spellings can also be compared when the file has not been created yet.
pub fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    a == b
        || match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => matches!((std::path::absolute(a), std::path::absolute(b)), (Ok(a), Ok(b)) if a == b),
        }
}
