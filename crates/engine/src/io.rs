// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reading and writing files: the mailbox as one self-contained file, and the formats mail,
//! calendars and contacts travel in (`.eml`, `.mbox`, `.ics`, `.vcf`). How a mailbox is kept on
//! disk while it is worked on is `crate::store`.

use mailcraft_model::{AccountKind, FolderKind, Id, Mailbox};

use crate::CmdError;
use crate::cmd::fail;

/// Largest file read whole (512 MB), and the largest message of an mbox file imported by its path,
/// which may be of any size itself ([`crate::import_mbox`]).
pub const MAX_FILE: u64 = 512 << 20;

/// Largest mailbox file read whole in the JSON forms (formats 1 and 2: one self-contained file, or
/// the JSON file with a content folder beside it): 4 GiB. The bytes are read with an allocation
/// that may fail, and a file wanting more than a third of the memory not in use is not read whole
/// (parsing holds about twice the file); where that memory can't be measured (all but Linux) the
/// limit is 1 GiB instead (`store::UNMEASURED_JSON_MAX`). A one-file mailbox (format 1) past
/// either is read as a stream instead, a message at a time, with its content going to the content
/// folder as it is read (`store::stream`, #649), so that it opens whatever its size. The next save
/// writes the form with a log of records and a content folder (`crate::store`), which stops at
/// `store::MAX_INDEX` instead. Small in tests.
pub const MAX_MAILBOX_JSON: u64 = if cfg!(test) { 16 << 20 } else { 4 << 30 };

/// The mailbox file's extension.
pub const MAILBOX_EXT: &str = "mailcraft";

/// How a mailbox file in format 3 begins: the form a desktop program keeps it in, a log of
/// records beside a folder of content (`crate::store`). One self-contained file is JSON.
pub const INDEX_MAGIC: &[u8; 16] = b"MailCraft index\n";

/// How the file of a mailbox its owner chose to have encrypted begins (`crate::store::seal`): with
/// [`FAMILY`], so that a MailCraft from before it says a newer one wrote it and leaves it alone.
pub const SEALED_MAGIC: &[u8; 16] = b"MailCraft sealed";

/// How every mailbox file that isn't JSON begins, whatever its form: format 3's
/// [`INDEX_MAGIC`], and whatever a newer MailCraft writes. A file that begins so but isn't a form
/// this program reads was written by a newer one, and is said to be.
pub const FAMILY: &[u8] = b"MailCraft ";

/// What the owner is told about a mailbox file of a form a newer MailCraft writes.
pub const NEWER: &str = "this mailbox was written by a newer MailCraft";

/// The message for an encrypted mailbox file where there is no key to open it with (the browser,
/// a phone, the bytes of the file alone).
const SEALED: &str = "this mailbox is encrypted, and opens only in MailCraft on the computer that has its key, or with its recovery key there";

/// The message for a mailbox file that keeps its content in a folder beside it, read without it.
const KEPT_BESIDE: &str = "this mailbox file keeps its messages' content in a folder beside it; open it where it is kept, or save it as one file first (File › Open & Export › Save Mailbox As)";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// A MailCraft mailbox (`.mailcraft`: one JSON file, or a log of records with a content folder
    /// beside it, `crate::store`).
    Mailbox,
    /// One Internet message.
    Eml,
    /// Many messages in one file.
    Mbox,
    /// iCalendar events and to-dos.
    Ics,
    /// vCard contacts.
    Vcf,
}

impl Format {
    pub fn from_extension(name: &str) -> Option<Format> {
        match name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).as_deref() {
            Some("mailcraft" | "json") => Some(Format::Mailbox),
            Some("eml" | "msg822") => Some(Format::Eml),
            Some("mbox" | "mbx") => Some(Format::Mbox),
            Some("ics" | "ical" | "ifb" | "vcs") => Some(Format::Ics),
            Some("vcf" | "vcard") => Some(Format::Vcf),
            _ => None,
        }
    }

    /// The format by name, else by what the bytes start with. A mailbox file in format 3 is a
    /// mailbox whatever it is called (none of the other formats starts like one).
    pub fn detect(name: &str, bytes: &[u8]) -> Option<Format> {
        if bytes.starts_with(INDEX_MAGIC) || bytes.starts_with(SEALED_MAGIC) {
            return Some(Format::Mailbox);
        }
        if let Some(f) = Format::from_extension(name) {
            return Some(f);
        }
        let head = String::from_utf8_lossy(bytes.get(..bytes.len().min(512)).unwrap_or(&[]))
            .trim_start_matches('\u{feff}')
            .trim_start()
            .to_ascii_uppercase();
        if head.starts_with("BEGIN:VCALENDAR") {
            Some(Format::Ics)
        } else if head.starts_with("BEGIN:VCARD") {
            Some(Format::Vcf)
        } else if head.starts_with("FROM ") {
            Some(Format::Mbox)
        } else if head.starts_with('{') {
            Some(Format::Mailbox)
        } else if head
            .lines()
            .next()
            .is_some_and(|l| l.split_once(':').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')))
        {
            Some(Format::Eml)
        } else {
            None
        }
    }
}

/// A mailbox from one self-contained file's bytes (an export, the browser's storage). Whatever
/// the file holds, the result is consistent (`Mailbox::repair`).
///
/// A mailbox a desktop program works on keeps its content in a folder beside its file
/// (`crate::store`); the file alone isn't the mailbox, and is opened by path instead
/// ([`open_path`]).
pub fn read_mailbox(bytes: &[u8]) -> Result<Mailbox, String> {
    if bytes.starts_with(INDEX_MAGIC) {
        return Err(KEPT_BESIDE.into());
    }
    if bytes.starts_with(SEALED_MAGIC) {
        return Err(SEALED.into());
    }
    if bytes.starts_with(FAMILY) {
        return Err(NEWER.into());
    }
    // (Within the budget a mailbox file is opened with: what parsing builds is charged while it is
    // built, and a file that would cost more memory than it may is refused before it does.)
    let budget = mailbox_budget();
    let mut mb: Mailbox = mailcraft_model::load_limit::read_json(bytes, &budget)
        .map_err(|e| if let Some(why) = budget.spent() { why.to_string() } else { format!("this isn't a MailCraft mailbox ({e})") })?;
    match mb.version {
        0 | 1 => {}
        2 => return Err(KEPT_BESIDE.into()),
        newer => return Err(format!("this mailbox was written by a newer MailCraft (format {newer})")),
    }
    for line in mb.repair() {
        log::warn!("mailbox repaired: {line}");
    }
    Ok(mb)
}

/// The budget [`read_mailbox`] reads within: a desktop program's, the one any mailbox file opens
/// with (`store::open_budget`); in the browser, which can't measure its memory and keeps the
/// mailbox in its own storage, [`WEB_ITEMS`] items and [`WEB_BYTES`] of parsed values.
fn mailbox_budget() -> std::sync::Arc<mailcraft_model::load_limit::Budget> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::store::open_budget()
    }
    #[cfg(target_arch = "wasm32")]
    {
        mailcraft_model::load_limit::Budget::new(WEB_ITEMS, WEB_BYTES)
    }
}

/// Items a mailbox is read with in the browser: as many as a desktop program always allows.
#[cfg(target_arch = "wasm32")]
const WEB_ITEMS: usize = 250_000;

/// Bytes of parsed values a mailbox is read with in the browser: 1 GiB (of a page's 4 GiB at
/// the most).
#[cfg(target_arch = "wasm32")]
const WEB_BYTES: u64 = 1 << 30;

/// The mailbox as one self-contained file: everything in it, attachments as base64.
pub fn write_mailbox(mb: &Mailbox) -> Result<Vec<u8>, String> {
    // (Without what is held of an online archive, #1818.)
    serde_json::to_vec(&*mb.for_disk()).map_err(|e| e.to_string())
}

/// Open a mailbox file by path: one self-contained file, or a file with its content folder
/// beside it (`crate::store`), with every body and attachment in memory: what comes back is the
/// whole mailbox, to use without its file. A program that works on the mailbox opens it with
/// `store::open` instead and reads what stays on disk when it wants it (`Session::content`).
#[cfg(not(target_arch = "wasm32"))]
pub fn open_path(path: &std::path::Path) -> Result<Mailbox, String> {
    let mut mailbox = crate::store::open_to_look(path)?.mailbox;
    crate::store::load_all(path, &mut mailbox)?;
    Ok(mailbox)
}

/// How far opening a mailbox has got, shared between the thread that reads it and the window that
/// shows it (#519): the bytes of the file read, of how many, and whether the window gave up
/// waiting, which stops the reading at its next read.
#[derive(Debug, Default)]
pub struct OpenProgress {
    read: std::sync::atomic::AtomicU64,
    total: std::sync::atomic::AtomicU64,
    cancelled: std::sync::atomic::AtomicBool,
}

impl OpenProgress {
    const ORDER: std::sync::atomic::Ordering = std::sync::atomic::Ordering::Relaxed;

    /// Bytes read so far.
    pub fn read(&self) -> u64 {
        self.read.load(Self::ORDER)
    }

    /// Bytes there are to read (0: not known, or not known yet).
    pub fn total(&self) -> u64 {
        self.total.load(Self::ORDER)
    }

    pub fn set_total(&self, total: u64) {
        self.total.store(total, Self::ORDER);
    }

    pub fn add_read(&self, n: u64) {
        let _ = self.read.try_update(Self::ORDER, Self::ORDER, |r| Some(r.saturating_add(n)));
    }

    /// Every byte is read: what is left is making a mailbox of them.
    pub fn reading_done(&self) -> bool {
        let total = self.total();
        total > 0 && self.read() >= total
    }

    /// Stop reading: the reading ends with an error at its next read.
    pub fn cancel(&self) {
        self.cancelled.store(true, Self::ORDER);
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Self::ORDER)
    }
}

/// A host's way of keeping a mailbox file up to date without whoever changed the mailbox waiting
/// for the disk: the desktop app hands each state to a background thread (`store::Saver`).
pub trait BackgroundSave {
    /// The mailbox file at `path` is kept up to date through [`BackgroundSave::submit`] from now
    /// on. Whatever replaces the mailbox in its session (File › Open, File › New) writes the last
    /// changes first, so they can't fall between two saves.
    fn follow(&self, path: &std::path::Path);
    /// Write this state of the mailbox (the session's `rev`) to `path` soon, without waiting. A
    /// state still waiting its turn gives way to this newer one. The mailbox is copied (a cheap
    /// copy: its items are shared) only when it is to be written: the same state handed in again
    /// while it is on its way costs nothing.
    fn submit(&self, path: &std::path::Path, mailbox: &Mailbox, rev: u64);
    /// What became of the states handed in, since this was last asked.
    fn reports(&self) -> Vec<SaveReport>;
    /// How far the writing has got, for the window to show: `None` when nothing handed in is
    /// waiting or being written, and the file isn't busy otherwise ([`SaveStage::Sweeping`]).
    fn progress(&self) -> Option<SaveProgress> {
        None
    }
    /// Wait until nothing handed in is waiting or being written (the program is closing), for a
    /// while at most: never forever. A save cut short leaves the file as the last one left it.
    fn flush(&self);
}

/// How far the saving of a mailbox has got ([`BackgroundSave::progress`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SaveProgress {
    pub stage: SaveStage,
    /// How many of the stage's `total` are done.
    pub done: u64,
    pub total: u64,
    /// How long the state being written has been at it, in milliseconds (0 while it waits): a
    /// save of a moment is not worth telling.
    pub millis: u64,
}

/// What a save is at ([`SaveProgress`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SaveStage {
    /// Handed in, waiting its turn.
    #[default]
    Waiting,
    /// Going through the messages: what each comes to in the mailbox file.
    Messages,
    /// Writing the bodies and attachments that aren't on disk yet, one file each.
    Content,
    /// Nothing of the mailbox is being written, but its file is busy: the content files it no
    /// longer names are being looked for and removed (or are about to be). Whatever replaces the
    /// mailbox waits for this too, so as not to find the file taken.
    Sweeping,
}

/// Where a host gets the content of a mailbox that isn't in memory: the attachments, and the
/// bodies of mail older than the memory the mailbox was given when it was opened, which the
/// desktop's `store` keeps in the content folder beside the mailbox file ([`ContentRef`]). The
/// engine asks for a part when something needs its bytes ([`crate::Session::content`]); nothing is
/// fetched for a message nobody looks at. The browser keeps every mailbox in memory and has no
/// source.
pub trait ContentSource: Send + Sync {
    /// The bytes kept under `r` for the mailbox file at `mailbox`, checked against the length and
    /// SHA-256 the reference names (anything else is "missing or damaged", never bytes).
    fn fetch(&self, mailbox: &std::path::Path, r: &ContentRef) -> Result<std::sync::Arc<Vec<u8>>, String>;

    /// [`ContentSource::fetch`], read from where it is kept now and from no copy kept of it in
    /// memory: for a decision that must not stand on bytes the disk no longer holds (#30).
    fn fetch_fresh(&self, mailbox: &std::path::Path, r: &ContentRef) -> Result<std::sync::Arc<Vec<u8>>, String> {
        self.fetch(mailbox, r)
    }

    /// Whether `r`, which couldn't be fetched, is surely gone for good, and not only out of reach
    /// now (a file in use, a drive that isn't there): `false` when that can't be told.
    fn gone(&self, _mailbox: &std::path::Path, _r: &ContentRef) -> bool {
        false
    }

    /// [`ContentSource::gone`], or gone with the whole folder it was kept in, taken from beside
    /// the mailbox file that is there itself (#3255). Weaker evidence, for a message the owner has
    /// opened alone, never for all that names the folder.
    fn gone_with_folder(&self, mailbox: &std::path::Path, r: &ContentRef) -> bool {
        self.gone(mailbox, r)
    }
}

pub use mailcraft_model::ContentRef;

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

/// How writing one state of a mailbox went ([`BackgroundSave::reports`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveReport {
    pub path: std::path::PathBuf,
    /// The session's `rev` of the state that was handed in.
    pub rev: u64,
    /// `Err`: why it couldn't be written. The file is as it was.
    pub result: Result<(), String>,
}

/// Most messages one import takes from an mbox file; the rest are left, and counted.
pub const MAX_IMPORT_MESSAGES: usize = 200_000;

/// Why a file named from outside wasn't read ([`read_regular_file`]).
#[derive(Debug)]
pub enum ReadError {
    /// Not a regular file: a folder, a device, a pipe.
    NotAFile,
    /// Larger than it may be.
    TooLarge,
    Io(std::io::Error),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::NotAFile => f.write_str("not a file"),
            ReadError::TooLarge => write!(f, "larger than {} MB", MAX_FILE >> 20),
            ReadError::Io(e) => e.fmt(f),
        }
    }
}

/// A file named from outside, opened once and checked through that handle to be a regular file
/// (so nothing put in its place after a check is read instead). On Unix it is opened without
/// waiting (`O_NONBLOCK`, which a regular file ignores), so a pipe put where a file was named
/// can't hold whoever opens it. Windows has no such flag: a named pipe's path
/// (`\\.\pipe\…`) is not covered there, and is refused only once it is open.
#[cfg(not(target_arch = "wasm32"))]
pub fn regular_file(path: &std::path::Path) -> Result<std::fs::File, ReadError> {
    open_regular(path, 0)
}

/// The same, and the file of that name itself: a link to one, or a file that has other names too, is
/// [`ReadError::NotAFile`]. For a file MailCraft always makes new.
#[cfg(not(target_arch = "wasm32"))]
pub fn regular_file_itself(path: &std::path::Path) -> Result<std::fs::File, ReadError> {
    if std::fs::symlink_metadata(path).map_err(ReadError::Io)?.is_symlink() {
        return Err(ReadError::NotAFile);
    }
    // One put there since is not followed either.
    #[cfg(unix)]
    {
        let file = open_regular(path, libc::O_NOFOLLOW)?;
        let names = std::os::unix::fs::MetadataExt::nlink(&file.metadata().map_err(ReadError::Io)?);
        if names == 1 { Ok(file) } else { Err(ReadError::NotAFile) }
    }
    #[cfg(not(unix))]
    crate::store::open_own(path, |o| o.read(true)).map_err(ReadError::Io)
}

#[cfg(not(target_arch = "wasm32"))]
fn open_regular(path: &std::path::Path, flags: i32) -> Result<std::fs::File, ReadError> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK | flags);
    #[cfg(not(unix))]
    let _ = flags;
    let file = options.open(path).map_err(ReadError::Io)?;
    if !file.metadata().map_err(ReadError::Io)?.is_file() {
        return Err(ReadError::NotAFile);
    }
    Ok(file)
}

/// Whether `file` is this user's, and nobody else may read or write it, by its owner and its mode:
/// what MailCraft writes for itself alone is (0600). Never on a volume of which macOS says that
/// every file is whoever's looks at it. Where files have neither (Windows), yes.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_this_users_alone(file: &std::fs::File) -> std::io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        #[cfg(target_os = "macos")]
        if rustix::fs::fstatfs(file)?.f_flags & libc::MNT_IGNORE_OWNERSHIP.unsigned_abs() != 0 {
            return Ok(false);
        }
        let about = file.metadata()?;
        Ok(about.uid() == rustix::process::geteuid().as_raw() && about.mode() & 0o077 == 0)
    }
    #[cfg(not(unix))]
    file.metadata().map(|_| true)
}

/// The bytes of a file named from outside ([`regular_file`]), at most [`MAX_FILE`] of them.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_regular_file(path: &std::path::Path) -> Result<Vec<u8>, ReadError> {
    use std::io::Read as _;
    let file = regular_file(path)?;
    if file.metadata().map_err(ReadError::Io)?.len() > MAX_FILE {
        return Err(ReadError::TooLarge);
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE.saturating_add(1)).read_to_end(&mut bytes).map_err(ReadError::Io)?;
    if u64::try_from(bytes.len()).map_or(true, |n| n > MAX_FILE) {
        return Err(ReadError::TooLarge);
    }
    Ok(bytes)
}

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

/// A message file read to be looked at and not kept (#515): the message as
/// [`crate::cmd::import::import_opened`] would file it (a received, read message, never a draft, with
/// no number, folder or server of its own, and no hash of its own claimed), and nothing is added to
/// the mailbox. Parsed as every message is; the caller caps the size of `bytes`.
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

/// How many messages a file of mail holds, as [`crate::cmd::import::import`] would take them, without
/// reading them (for a question asked before an import, #1401): one for a message file, the
/// separators of an mbox file (at most [`MAX_IMPORT_MESSAGES`]); `None` for any other file.
pub fn count_messages(name: &str, bytes: &[u8]) -> Option<usize> {
    match Format::detect(name, bytes)? {
        Format::Eml => Some(1),
        Format::Mbox => Some(mailcraft_mime_model::count_mbox(bytes).min(MAX_IMPORT_MESSAGES)),
        _ => None,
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

/// Whether two paths name the same file, including a link or a different Windows spelling.
/// Absolute spellings can also be compared when the file has not been created yet.
pub fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    a == b
        || match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => matches!((std::path::absolute(a), std::path::absolute(b)), (Ok(a), Ok(b)) if a == b),
        }
}
