// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The documents a calendar server sent, kept as they came so that a later edit can keep what
//! MailCraft doesn't model (#209, ADR 0026): in `<mailbox file>.dav` beside the mailbox, a folder
//! for each account and a file for each resource, named by a hash of the resource's address (never
//! by anything the server wrote as a name). Only read when an edit needs one.
//!
//! A document over [`MAX_RAW`] bytes is not kept (its event is read-only); an account keeps at most
//! [`MAX_ACCOUNT_RAW`] bytes: beyond that the documents of the events that ended longest ago are
//! let go of first (their events become read-only), and a document that still has no room is not
//! kept. A file that no event names any more is swept. Without a mailbox file (the browser, a
//! mailbox that lives in memory) nothing is kept and every event is read-only.
//!
//! Each file starts with a line that names the ETag its document came with (by its hash): a document
//! is only ever answered for that ETag. One left from another version of the resource (a crash, or a
//! full disk, between the mailbox's save and this one's) is none: an edit written into it would take
//! back, without a word, what was changed elsewhere since.
//!
//! **Folders here.** A folder named as an account's number is that account's, and nothing else is
//! kept under such a name. When an account's documents are let go of ([`drop_all`]) its folder is
//! first renamed `<number>.gone-<unique>`, which needs only the right to write in `.dav`, and then
//! removed. What the computer refuses is logged and kept for the window to say
//! ([`take_refused`]), and is tried again, by case:
//! - the removal of the renamed folder: whenever the mailbox is next opened, by any opener
//!   ([`retry_removals`]);
//! - the rename itself (no right to write in `.dav`, or a file in the folder in use): what can be
//!   removed in place is, and the rest stays under the account's number, said but not tried again
//!   by any opener. For an account that keeps a server (Forget, a change of server) the account's
//!   next whole calendar reading or complete contacts listing tries to remove the documents no
//!   event or contact names;
//! - `.dav` itself being a link or not a folder is said by [`drop_all`] only and never retried;
//!   one that can't be inspected or read is said at every opening.
//!
//! The command line does not wait for the documents' thread before it exits, so a removal, or its
//! retry at an opening, may not have run at all (that was so before).
//!
//! **These files are a cache, not the record.** The events are in the mailbox file, which is
//! saved durably; a document here is written without waiting for the disk (the folder is flushed
//! once for a whole taking-in), so a crash or a full disk may leave one missing, or the folder may
//! be cleared by hand. That is expected: [`read`] and [`has`] answer "none", and whatever edits a
//! server's event (D6) refuses then, and has the document read from the server again
//! ([`crate::Session::want_document`]). Nothing may assume that an event from a calendar server has its document.
//!
//! **The disk work is not done on the caller's thread** (the window's, when a read is taken in):
//! writes, removals, the sweep and the flush go, in order, to one thread of their own
//! ([`writer`]); [`Store::open`], [`read`] and [`has`] first wait for what is queued, so that they
//! see the folder as it is meant to be.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub use mailcraft_model::dav_down::{MAX_ACCOUNT_RAW, MAX_RAW};

use mailcraft_model::Id;

/// The name a resource's document is kept under.
pub fn name_of(href: &str) -> String {
    crate::store::Digest::of(href.as_bytes()).hex()
}

/// One thread that does the documents' disk work in the order it was asked for.
mod writer {
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Condvar, Mutex, OnceLock};

    type Job = Box<dyn FnOnce() + Send>;

    struct Queue {
        tx: Mutex<Option<Sender<Job>>>,
        /// Jobs asked for and not yet done.
        pending: Mutex<usize>,
        idle: Condvar,
    }

    fn queue() -> &'static Queue {
        static QUEUE: OnceLock<Queue> = OnceLock::new();
        QUEUE.get_or_init(|| Queue { tx: Mutex::new(None), pending: Mutex::new(0), idle: Condvar::new() })
    }

    fn done(q: &Queue) {
        let mut n = q.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *n = n.saturating_sub(1);
        if *n == 0 {
            q.idle.notify_all();
        }
    }

    /// Runs `job` on the documents' thread (or here, when that thread can't be had).
    pub fn run(job: Job) {
        let q = queue();
        *q.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
        let mut tx = q.tx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if tx.is_none() {
            let (send, receive) = channel::<Job>();
            let spawned = std::thread::Builder::new().name("dav-documents".into()).spawn(move || {
                for job in receive {
                    // (A job that fails is a document not kept: the cache's way.)
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    done(queue());
                }
            });
            if spawned.is_ok() {
                *tx = Some(send);
            }
        }
        let job = match tx.as_ref() {
            Some(send) => match send.send(job) {
                Ok(()) => return,
                Err(back) => {
                    *tx = None;
                    back.0
                }
            },
            None => job,
        };
        drop(tx);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        done(q);
    }

    /// Whether anything asked for is not yet done: a refusal may still be recorded.
    pub fn busy() -> bool {
        *queue().pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner) > 0
    }

    /// Waits until everything asked for is done.
    pub fn settle() {
        let q = queue();
        let mut n = q.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while *n > 0 {
            n = q.idle.wait(n).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

pub use writer::{busy, settle};

/// Queues `job` on the documents' thread, for a test that needs it held.
#[cfg(test)]
pub(crate) use writer::run as queue;

fn folder(mailbox_file: &Path, account: Id) -> PathBuf {
    crate::store::dav_dir(mailbox_file).join(account.to_string())
}

/// Where the cards of the account's address books are kept ([`crate::dav_cards`]): a folder of
/// their own in the account's, with a cap of their own, so that the calendars' documents and these
/// never make room for each other.
pub(crate) fn cards_folder(mailbox_file: &Path, account: Id) -> PathBuf {
    folder(mailbox_file, account).join("cards")
}

// How many times a folder was listed (for tests, which count work instead of timing it).
#[cfg(test)]
thread_local! {
    pub(crate) static LISTINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The folder of an account's documents as it stands during one taking-in: listed once, with what
/// is kept in it and how much, so that a thousand changes are a thousand writes and not a thousand
/// looks at the folder. When there is no room, the order documents go in is worked out once (from
/// the events' ends, asked for once) and kept up to date as documents come and go, so that a
/// thousand documents that find no room are not a thousand looks at the events.
pub struct Store {
    dir: PathBuf,
    held: HashMap<String, u64>,
    total: u64,
    /// Something was written: the folder is flushed once, when the store goes.
    wrote: bool,
    /// The documents by the end of their events, the earliest first: built at the first need.
    /// An entry whose end is no longer the one in `ends` (the document was kept again since) is
    /// passed over when it comes up.
    order: Option<BinaryHeap<Reverse<(i64, String)>>>,
    ends: HashMap<String, i64>,
}

impl Store {
    /// Lists the account's folder (once), as it is when what was queued is done. A folder that
    /// isn't there is empty.
    pub fn open(mailbox_file: &Path, account: Id) -> Store {
        Store::open_in(folder(mailbox_file, account))
    }

    /// [`Store::open`], of the folder `dir`.
    pub(crate) fn open_in(dir: PathBuf) -> Store {
        // lean: waits on the writer on the caller's thread (the window's, for `sync.applyDav`):
        // queued writes are capped per account, so the wait is short; listing and keeping on the
        // writer itself if it shows.
        settle();
        #[cfg(test)]
        LISTINGS.with(|n| n.set(n.get() + 1));
        let mut held: HashMap<String, u64> = HashMap::new();
        let mut total: u64 = 0;
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten().take(200_000) {
                let (Some(file), Ok(meta)) = (entry.file_name().to_str().map(str::to_owned), entry.metadata()) else { continue };
                if meta.is_file() {
                    total = total.saturating_add(meta.len());
                    held.insert(file, meta.len());
                }
            }
        }
        Store { dir, held, total, wrote: false, order: None, ends: HashMap::new() }
    }

    /// The bytes the account's documents take, as far as this store knows.
    pub fn bytes(&self) -> u64 {
        self.total
    }

    /// Whether a document is kept for `href`.
    pub(crate) fn has_one(&self, href: &str) -> bool {
        self.held.contains_key(&name_of(href))
    }

    /// Removes the file `name` (on the documents' thread) and lets go of it here.
    fn remove(&mut self, name: &str) {
        let path = self.dir.join(name);
        writer::run(Box::new(move || {
            let _ = std::fs::remove_file(path);
        }));
        if let Some(size) = self.held.remove(name) {
            self.total = self.total.saturating_sub(size);
        }
        self.ends.remove(name);
    }

    /// Lets go of the document of `href`, whether or not it was there when the folder was listed.
    pub fn drop_one(&mut self, href: &str) {
        let name = name_of(href);
        self.remove(&name);
    }

    /// Keeps `raw`, which came with `etag`, for `href`, when it is small enough and there is room. `end` is when its events
    /// end (a series that never does: `i64::MAX`); `ends` is asked, at most once in the store's
    /// life, for the end of each document already kept, by name. When there is no room, the
    /// documents whose events ended first go first, never one that ends later than this one: a
    /// document older than everything held has no room made for it. Whether it was kept.
    pub fn keep(&mut self, href: &str, etag: &str, raw: &str, end: i64, ends: &dyn Fn() -> HashMap<String, i64>) -> bool {
        raw.len() <= MAX_RAW && self.put(href, [name_of(etag).as_bytes(), b"\n", raw.as_bytes()].concat(), end, ends)
    }

    /// [`Store::keep`], of the whole `bytes` of the file.
    pub(crate) fn put(&mut self, href: &str, bytes: Vec<u8>, end: i64, ends: &dyn Fn() -> HashMap<String, i64>) -> bool {
        let name = name_of(href);
        let needed = bytes.len() as u64;
        let own = self.held.get(&name).copied().unwrap_or(0);
        let after = |total: u64| total.saturating_sub(own).saturating_add(needed);
        if after(self.total) > MAX_ACCOUNT_RAW {
            if self.order.is_none() {
                let known = ends();
                let mut order = BinaryHeap::with_capacity(self.held.len());
                for file in self.held.keys() {
                    // (A file no event names goes before them all.)
                    let at = known.get(file).copied().unwrap_or(i64::MIN);
                    self.ends.insert(file.clone(), at);
                    order.push(Reverse((at, file.clone())));
                }
                self.order = Some(order);
            }
            // Down to a little under the cap, so that the next ones find room too.
            let target = MAX_ACCOUNT_RAW - MAX_ACCOUNT_RAW / 16;
            while after(self.total) > target {
                let Some(Reverse((at, file))) = self.order.as_mut().and_then(BinaryHeap::pop) else { break };
                if at > end {
                    // (Back in its place: it is later than this one, and so is all that follows.)
                    if let Some(order) = self.order.as_mut() {
                        order.push(Reverse((at, file)));
                    }
                    break;
                }
                if file == name || self.ends.get(&file) != Some(&at) {
                    continue;
                }
                self.remove(&file);
            }
            if after(self.total) > MAX_ACCOUNT_RAW {
                return false;
            }
        }
        let (dir, file) = (self.dir.clone(), name.clone());
        writer::run(Box::new(move || {
            if crate::store::create_private_dir_all(&dir).is_ok() {
                let _ = write_cached(&dir, &file, &bytes);
            }
        }));
        self.wrote = true;
        self.total = after(self.total);
        self.held.insert(name.clone(), needed);
        if let Some(order) = self.order.as_mut() {
            order.push(Reverse((end, name.clone())));
            self.ends.insert(name, end);
        }
        true
    }
}

impl Drop for Store {
    /// The folder is flushed once for everything written into it (the files themselves are not:
    /// they are a cache, see the module's note).
    fn drop(&mut self) {
        #[cfg(unix)]
        if self.wrote {
            let dir = self.dir.clone();
            writer::run(Box::new(move || {
                if let Ok(dir) = std::fs::File::open(&dir) {
                    let _ = dir.sync_all();
                }
            }));
        }
    }
}

/// Writes `bytes` as the file `name` in `dir`: to a file beside it, renamed over it when whole, so
/// that a reader sees the old document or the new one and never half of one. Not flushed to the
/// disk ([`Store`]'s drop flushes the folder once).
fn write_cached(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = dir.join(format!("{name}.tmp"));
    let written = crate::store::create_private_replacing(&tmp).and_then(|mut file| file.write_all(bytes));
    let done = written.and_then(|()| std::fs::rename(&tmp, dir.join(name)));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Whether the first line of a kept file says its document came with `etag`. An empty `etag` (the
/// event waits for its next read, or its server gives none) is any.
fn came_with(line: &[u8], etag: &str) -> bool {
    line.len() == name_of(etag).len() && (etag.is_empty() || line == name_of(etag).as_bytes())
}

/// The document kept for `href` as it came with `etag`, if it is. None is an answer to expect
/// (module's note).
pub fn read(mailbox_file: &Path, account: Id, href: &str, etag: &str) -> Option<String> {
    settle();
    let bytes = std::fs::read(folder(mailbox_file, account).join(name_of(href))).ok()?;
    let at = bytes.iter().position(|b| *b == b'\n')?;
    let (line, raw) = (bytes.get(..at)?, bytes.get(at.checked_add(1)?..)?);
    if raw.len() > MAX_RAW || !came_with(line, etag) {
        return None;
    }
    String::from_utf8(raw.to_vec()).ok()
}

/// The whole file kept for `href` in the folder `dir`, as it was put ([`Store::put`]): a contact's
/// card, which says its ETag itself.
pub(crate) fn read_in(dir: &Path, href: &str) -> Option<String> {
    settle();
    let bytes = std::fs::read(dir.join(name_of(href))).ok()?;
    if bytes.len() > MAX_RAW {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Whether a document is kept for `href` as it came with `etag`. One that is there and can't be
/// looked into just now is.
pub fn has(mailbox_file: &Path, account: Id, href: &str, etag: &str) -> bool {
    use std::io::Read;
    settle();
    let mut line = Vec::new();
    let long = name_of(etag).len().saturating_add(1) as u64;
    match std::fs::File::open(folder(mailbox_file, account).join(name_of(href))).and_then(|file| file.take(long).read_to_end(&mut line)) {
        Ok(_) => line.pop() == Some(b'\n') && came_with(&line, etag),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Lets go of the document of `href`.
pub fn drop_one(mailbox_file: &Path, account: Id, href: &str) {
    let path = folder(mailbox_file, account).join(name_of(href));
    writer::run(Box::new(move || {
        let _ = std::fs::remove_file(path);
    }));
}

/// Lets go of every document of the account that `hrefs` doesn't name (and of any half-written
/// one a run left behind).
pub fn sweep(mailbox_file: &Path, account: Id, hrefs: &HashSet<String>) {
    sweep_in(folder(mailbox_file, account), hrefs);
}

/// [`sweep`], of the folder `dir` (a folder in it is left alone).
pub(crate) fn sweep_in(dir: PathBuf, hrefs: &HashSet<String>) {
    let keep: HashSet<String> = hrefs.iter().map(|h| name_of(h)).collect();
    writer::run(Box::new(move || {
        let Ok(entries) = std::fs::read_dir(&dir) else { return };
        for entry in entries.flatten().take(200_000) {
            if let Some(file) = entry.file_name().to_str()
                && !keep.contains(file)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }));
}

/// How many refusals are kept for one mailbox file; the rest are counted.
const MAX_REFUSED: usize = 32;

/// What marks a folder that is on its way out: `<account>.gone-<unique>`.
const GONE: &str = ".gone-";

/// `name` as an account's id, when it is exactly what [`Id`]'s `to_string` makes.
fn account_of(name: &str) -> Option<Id> {
    name.parse::<Id>().ok().filter(|id| id.to_string() == name)
}

/// Whether `name` is a folder on its way out, as [`let_go`] names one.
fn is_gone(name: &str) -> bool {
    name.split_once(GONE)
        .is_some_and(|(id, rest)| account_of(id).is_some() && !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
}

/// A name no other folder has had, in this run or an earlier one.
fn gone_name(account: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{account}{GONE}{nanos}-{}-{n}", std::process::id())
}

/// What `root` (the mailbox's `.dav` folder) is.
enum Root {
    Folder,
    Missing,
    /// A link, or a file: never followed.
    Other,
}

/// What `root` is; an error when it can't be inspected.
fn root_state(root: &Path) -> std::io::Result<Root> {
    match std::fs::symlink_metadata(root) {
        Ok(m) if m.is_dir() => Ok(Root::Folder),
        Ok(_) => Ok(Root::Other),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Root::Missing),
        Err(e) => Err(e),
    }
}

/// Lets go of everything kept for the account. The account's folder is first renamed to a name
/// that is no account's ([`GONE`]), which needs no more than the right to write in `.dav`, and
/// then removed; when the rename is refused, what can be removed is removed where it is. What the
/// computer refuses is kept for the window to say ([`take_refused`]); when and by whom it is tried
/// again depends on what was refused (see the module's notes on folders). A folder that isn't
/// there is no error. `mailbox` is the mailbox file's [`place`], worked out by its opener.
pub fn drop_all(mailbox: &Path, account: Id) {
    let mailbox = mailbox.to_path_buf();
    let root = crate::store::dav_dir(&mailbox);
    writer::run(Box::new(move || match root_state(&root) {
        Ok(Root::Folder) => let_go(&mailbox, &root, &account.to_string()),
        Ok(Root::Missing) => {}
        Ok(Root::Other) => record(&mailbox, root, &std::io::Error::other("it is a link or not a folder")),
        Err(e) => record(&mailbox, root, &e),
    }));
}

/// Renames the folder `name` of `root` out of the way and removes it; when the rename is refused,
/// removes what can be removed where it is.
fn let_go(mailbox: &Path, root: &Path, name: &str) {
    let (live, gone) = (root.join(name), root.join(gone_name(name)));
    match std::fs::rename(&live, &gone) {
        Ok(()) => {
            resolve(mailbox, &live);
            remove_folder(mailbox, gone);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => resolve(mailbox, &live),
        Err(_) => remove_folder(mailbox, live),
    }
}

/// Tries again what an earlier run couldn't let go of in the mailbox's own `.dav` folder: the
/// folders on their way out ([`GONE`]), which no account uses the names of, by any opener. Only a
/// folder named as one on its way out is looked at, and no link is followed. A `.dav` that is
/// missing, a link or a file is nothing to do (only [`drop_all`], which has documents to let go
/// of, says so); one that can't be inspected or read is said. `mailbox` is the mailbox file's
/// [`place`].
pub fn retry_removals(mailbox: &Path) {
    let mailbox = mailbox.to_path_buf();
    let root = crate::store::dav_dir(&mailbox);
    writer::run(Box::new(move || {
        match root_state(&root) {
            Ok(Root::Folder) => {}
            Ok(_) => return,
            Err(e) => return record(&mailbox, root, &e),
        }
        let entries = match std::fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(e) => return record(&mailbox, root, &e),
        };
        resolve(&mailbox, &root);
        for entry in entries.take(200_000) {
            match entry {
                Ok(entry) if entry.file_name().to_str().is_some_and(is_gone) => remove_folder(&mailbox, entry.path()),
                Ok(_) => {}
                Err(e) => record(&mailbox, root.clone(), &e),
            }
        }
    }));
}

/// A folder that stays because the computer refused to let go of it (the reason is in the log).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub folder: PathBuf,
}

/// The refusals of one mailbox file not yet said: the first [`MAX_REFUSED`] folders, and the
/// folders past those (at most [`MAX_OVERFLOW`]), named so that a host can tell the same folder
/// refused again from a new one.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Refusals {
    pub folders: Vec<Refused>,
    pub more: Vec<PathBuf>,
}

/// The most folders named past [`MAX_REFUSED`] for one mailbox file.
const MAX_OVERFLOW: usize = 4096;

/// The refusals not yet said, by the mailbox file whose documents they are: the first
/// [`MAX_REFUSED`] folders of each, and the folders past those (a bounded set, so that the same
/// folder refused again is not counted twice).
#[derive(Default)]
struct Pending {
    kept: Vec<(PathBuf, Refused)>,
    more: HashMap<PathBuf, HashSet<PathBuf>>,
}

static REFUSED: std::sync::Mutex<Option<Pending>> = std::sync::Mutex::new(None);

/// The one spelling of where the mailbox file is, however it was opened (relative, with `..`,
/// through a linked folder): its folder resolved when that can be, else the path as given. Its own
/// name is kept, so that its `.dav` stays beside the name it was opened by. Refusals, and the
/// folders they name, are kept and found under it (#3059 review). It touches the file system, so
/// a host works it out once, when the mailbox is opened or kept elsewhere
/// ([`crate::Session::mailbox_place`]), never each frame.
pub fn place(mailbox_file: &Path) -> PathBuf {
    let (Some(dir), Some(name)) = (mailbox_file.parent(), mailbox_file.file_name()) else { return mailbox_file.to_path_buf() };
    let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
    std::fs::canonicalize(dir).map_or_else(|_| mailbox_file.to_path_buf(), |dir| dir.join(name))
}

/// Removes `dir` (a folder that isn't there is no error), recording what the computer refuses
/// and forgetting a refusal it has now made good.
fn remove_folder(mailbox: &Path, dir: PathBuf) {
    let removed = match std::fs::symlink_metadata(&dir) {
        Ok(m) if !m.is_dir() => std::fs::remove_file(&dir),
        _ => std::fs::remove_dir_all(&dir),
    };
    match removed {
        Ok(()) => resolve(mailbox, &dir),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => resolve(mailbox, &dir),
        Err(e) => record(mailbox, dir, &e),
    }
}

/// Keeps a refusal for [`take_refused`] (once for each folder), and logs it.
fn record(mailbox: &Path, folder: PathBuf, e: &std::io::Error) {
    log::warn!("{}: couldn't be removed ({e})", folder.display());
    keep(mailbox, folder);
}

/// Keeps a refusal for [`take_refused`], once for each folder.
fn keep(mailbox: &Path, folder: PathBuf) {
    let mut guard = REFUSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let pending = guard.get_or_insert_with(Pending::default);
    if pending.kept.iter().any(|(m, r)| m == mailbox && r.folder == folder) || pending.more.get(mailbox).is_some_and(|more| more.contains(&folder)) {
        return;
    }
    if pending.kept.iter().filter(|(m, _)| m == mailbox).count() >= MAX_REFUSED {
        let more = pending.more.entry(mailbox.to_path_buf()).or_default();
        if more.len() < MAX_OVERFLOW {
            more.insert(folder);
        }
    } else {
        pending.kept.push((mailbox.to_path_buf(), Refused { folder }));
    }
}

/// `folder` is no longer refused: a refusal not yet said about it is dropped.
fn resolve(mailbox: &Path, folder: &Path) {
    let mut guard = REFUSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(pending) = guard.as_mut() else { return };
    pending.kept.retain(|(m, r)| !(m == mailbox && r.folder == folder));
    if let Some(more) = pending.more.get_mut(mailbox) {
        more.remove(folder);
    }
}

/// Whether any refusal is waiting to be said, for any mailbox: from memory alone.
pub fn any_refused() -> bool {
    let guard = REFUSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.as_ref().is_some_and(|p| !p.kept.is_empty() || p.more.values().any(|more| !more.is_empty()))
}

/// The refusals not yet said for the mailbox at `from` are now the mailbox's at `to` (Save As):
/// the folders stay where they are, and are said in the window that keeps the mailbox.
pub fn move_refused(from: &Path, to: &Path) {
    if from == to {
        return;
    }
    let mut guard = REFUSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(pending) = guard.as_mut() else { return };
    let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut pending.kept).into_iter().partition(|(m, _)| m == from);
    pending.kept = rest;
    let more = pending.more.remove(from).unwrap_or_default();
    drop(guard);
    for folder in mine.into_iter().map(|(_, r)| r.folder).chain(more) {
        keep(to, folder);
    }
}

/// What the computer refused to let go of for the mailbox at `mailbox_file` (its [`place`]),
/// once: for a host to say.
pub fn take_refused(mailbox_file: &Path) -> Refusals {
    let mut guard = REFUSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(pending) = guard.as_mut() else { return Refusals::default() };
    let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut pending.kept).into_iter().partition(|(m, _)| m == mailbox_file);
    pending.kept = rest;
    Refusals {
        folders: mine.into_iter().map(|(_, r)| r).collect(),
        more: pending.more.remove(mailbox_file).map(|more| more.into_iter().collect()).unwrap_or_default(),
    }
}
