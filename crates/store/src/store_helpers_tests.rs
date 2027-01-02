// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the tests of a mailbox on disk are made with, here and in the engine, whose tests of a
//! session on such a mailbox use it through the `test-support` feature.
#![allow(clippy::unwrap_used, clippy::new_without_default)]

use std::collections::BTreeMap;

use mailcraft_model::sync::ServerMessage;
use mailcraft_model::{AccountKind, Address, Attachment};

use super::convert::{Agreed, ConvertProgress, Refused, STOP_AT, STOPPED};
use super::seal::{MailboxId, MailboxKey, MailboxKeys};
use super::*;

pub use super::convert::UNREMOVABLE;

/// What ends the names of the content folder in the clear, and of the sealed folder of documents.
pub const PLAIN: &str = super::PLAIN;
pub const SEALED_DAV: &str = super::SEALED_DAV;
pub const PLAIN_DAV: &str = super::PLAIN_DAV;
pub const WORDS: &str = super::WORDS;

/// What names content of these bytes outside memory.
pub fn content_ref(bytes: &[u8]) -> ContentRef {
    Ref::of(bytes).to_model()
}

/// What message `m` keeps outside memory.
pub fn kept_refs(m: &Message) -> Vec<ContentRef> {
    super::kept_refs(m)
}

/// What is beside the mailbox file `path` under its name and `end`.
pub fn beside(path: &Path, end: &str) -> PathBuf {
    super::beside(path, end)
}

/// As when the program is started again: nothing is known of the mailbox at `path` but what is on disk.
pub fn forget_state(path: &Path) {
    *lock(&shared(path).state) = State::default();
}

/// `f` while the mailbox at `path` is busy, as a long save or a sweep holds it.
pub fn while_busy<T>(path: &Path, f: impl FnOnce() -> T) -> T {
    let held = shared(path);
    let _gate = lock(&held.state);
    f()
}

/// Whether the mailbox file at `path`, as last read or written here, names content of these bytes.
pub fn is_named(path: &Path, bytes: &[u8]) -> bool {
    lock(&shared(path).state).live.contains_key(&Digest::of(bytes))
}

/// A message's record in the mailbox file: its JSON, the names of its content outside it, and the
/// length of what of it is outside.
pub struct Record {
    pub json: Vec<u8>,
    pub refs: Vec<u8>,
    pub hidden: Option<u64>,
    pub original: Option<u64>,
}

pub fn record(id: Id, m: &Arc<Message>) -> Record {
    let made = prepare(id, m, &mut HashMap::new(), None).unwrap();
    Record { hidden: made.parts.hidden.map(|p| p.r.len), original: made.parts.original.map(|p| p.r.len), json: made.json, refs: made.refs }
}

/// A folder of its own under the system's temporary one, removed when the test is over.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new(name: &str) -> Temp {
        Temp::within(&std::env::temp_dir(), name)
    }

    /// Where nothing waits for a disk, when there is such a place: for a test that goes through very many saves.
    pub fn in_memory(name: &str) -> Temp {
        let memory = Path::new("/dev/shm");
        if cfg!(target_os = "linux") && memory.is_dir() { Temp::within(memory, name) } else { Temp::new(name) }
    }

    /// The same by a name that goes through a link above it, as the temporary folder's does on macOS and an owner's home
    /// may anywhere: what is given there isn't how the disk spells it. (Where no link can be made, without one.)
    pub fn below_a_link(self) -> Temp {
        let at = Temp(beside(&self.0, "-linked"));
        let _ = fs::remove_file(&at.0).or_else(|_| fs::remove_dir(&at.0));
        if !link(&self.0, &at.0) {
            return self;
        }
        std::mem::forget(self);
        at
    }

    /// One of each.
    pub fn either_way(name: &str) -> [Temp; 2] {
        [Temp::new(name), Temp::new(&format!("{name}-itself")).below_a_link()]
    }

    pub fn within(root: &Path, name: &str) -> Temp {
        // (A name of its own each time: under one used before, a save looks through all of the temporary folder
        // for the folder that had it, and refuses while another test removes one there.)
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = root.join(format!("mailcraft-store-{}-{n}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    /// Where the mailbox file of this test goes.
    pub fn file(&self) -> PathBuf {
        self.0.join("mailbox.mailcraft")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        // (Through a link above it, the folder itself too.)
        let real = fs::canonicalize(&self.0);
        let _ = fs::remove_dir_all(&self.0);
        let _ = real.map(fs::remove_dir_all);
    }
}

/// Bytes that are the same for the same seed and look like nothing in particular.
pub fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        out.extend_from_slice(&x.wrapping_mul(0x2545_F491_4F6C_DD1D).to_le_bytes());
    }
    out.truncate(len);
    out
}

pub fn long_text(seed: usize) -> String {
    (0..90).map(|i| format!("Line {i} of message {seed}: the figures for the quarter are attached.\n")).collect()
}

/// A mailbox with every kind of content: short and long text, HTML, large and tiny attachments,
/// and one file two messages share.
pub fn mailbox(messages: usize) -> Mailbox {
    let mut mb = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    let inbox = mb.inbox().unwrap();
    let shared = Attachment::new("shared.pdf", "application/pdf", noise(7, 40_000));
    for i in 0..messages {
        let mut m = Message {
            folder: inbox,
            subject: format!("Message {i}"),
            from: Address::new("Ada Aldrin", "ada@example.org"),
            to: vec![Address::new("Avery Quinn", "avery@example.org")],
            date: 1_700_000_000 + i as i64,
            ..Default::default()
        };
        m.body.text = if i % 3 == 0 { format!("Short note {i}.") } else { long_text(i) };
        if i % 2 == 0 {
            m.body.html = Some(format!("<html><body><p>{}</p></body></html>", long_text(i + 10_000).replace('\n', "<br>")));
        }
        if i % 4 == 0 {
            m.attachments.push(Attachment::new(format!("file-{i}.bin"), "application/octet-stream", noise(i as u64 + 100, 5_000 + i * 37)));
        }
        if i % 8 == 0 {
            m.attachments.push(Attachment::new("tiny.txt", "text/plain", b"tiny".to_vec()));
        }
        if i == 1 || i == 5 {
            m.attachments.push(shared.clone());
        }
        mb.add_message(m).unwrap();
    }
    mb
}

/// Every file under `dir`, with its size.
pub fn files(dir: &Path) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                _ => out.push((e.path(), e.metadata().map_or(0, |m| m.len()))),
            }
        }
    }
    out.sort();
    out
}

/// `one` with each of `cases`, several at a time: what they take is waiting for the disk. (What a test sets for its
/// own thread is each case's to set.)
pub fn in_turns<T: Sync>(cases: &[T], one: impl Fn(&T) + Sync) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|threads| {
        for _ in 0..8 {
            threads.spawn(|| {
                while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    one(case);
                }
            });
        }
    });
}

/// Make `link` point at `target`, if this system and this user can. A junction stands in for a
/// directory link on Windows, where links proper need a privilege.
pub fn link(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, link).is_ok();
    #[cfg(windows)]
    return if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, link).is_ok()
            || std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(target).output().is_ok_and(|o| o.status.success())
    } else {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    };
    #[cfg(not(any(unix, windows)))]
    return false;
}

/// The mailbox the files at `path` hold, read from a copy of them: what is known about `path`
/// itself (which is what the next save goes by) stays as it is.
pub fn peek(path: &Path) -> Mailbox {
    let aside = path.with_file_name("peek");
    let _ = fs::remove_dir_all(&aside);
    fs::create_dir_all(&aside).unwrap();
    let copy = aside.join("mailbox.mailcraft");
    fs::copy(path, &copy).unwrap();
    for (file, _) in files(&blob_dir(path)) {
        let to = blob_dir(&copy).join(file.strip_prefix(blob_dir(path)).unwrap());
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(&file, &to).unwrap();
    }
    let mut opened = open(&copy).unwrap();
    assert_eq!(opened.unavailable, 0);
    load(&copy, &mut opened);
    opened.mailbox
}

pub fn blob_file(path: &Path, bytes: &[u8]) -> PathBuf {
    blob_path(&blob_dir(path), &Digest::of(bytes)).unwrap().1
}

/// Everything of `opened` into memory, as the mailbox was before it was saved.
pub fn load(path: &Path, opened: &mut Opened) {
    load_all(path, &mut opened.mailbox).unwrap();
}

/// The mailbox at `path` with every part in memory: what was saved there.
pub fn whole(path: &Path) -> Mailbox {
    let mut opened = open(path).unwrap();
    load(path, &mut opened);
    opened.mailbox
}

/// `mb` with every part it keeps on disk at `path` brought into memory.
pub fn loaded(path: &Path, mb: &Mailbox) -> Mailbox {
    let mut mb = mb.clone();
    load_all(path, &mut mb).unwrap();
    mb
}

/// The content file beside the mailbox at `path` that holds what `r` names.
pub fn content_file(path: &Path, r: &ContentRef) -> PathBuf {
    blob_path(&blob_dir(path), &Digest(r.sha256)).unwrap().1
}

pub fn first_with(mb: &Mailbox, test: impl Fn(&Message) -> bool) -> Id {
    mb.messages.values().find(|m| test(m)).map(|m| m.id).unwrap()
}

/// Set a file's time to `ago` in the past.
pub fn age(file: &Path, ago: Duration) {
    fs::OpenOptions::new().write(true).open(file).unwrap().set_modified(SystemTime::now() - ago).unwrap();
}

/// Wait until `test` holds (the saver's thread is at work), or give up.
#[track_caller]
pub fn until(test: impl Fn() -> bool) {
    let t = Instant::now();
    while !test() {
        assert!(t.elapsed() < Duration::from_secs(30), "the saver never got there");
        std::thread::sleep(Duration::from_millis(2));
    }
}

// ---- content that stays on disk ----

/// The messages of `mb` newest first, as the budget is given out.
pub fn newest_first(mb: &Mailbox) -> Vec<Id> {
    let mut ids: Vec<(i64, Id)> = mb.messages.values().map(|m| (m.date, m.id)).collect();
    ids.sort_unstable_by(|a, b| b.cmp(a));
    ids.into_iter().map(|(_, id)| id).collect()
}

/// What the bodies of message `m` take outside the mailbox file.
pub fn body_outside(m: &Message) -> u64 {
    let part = |len: usize| if len > INLINE_MAX { len as u64 } else { 0 };
    part(m.body.text.len()) + m.body.html.as_ref().map_or(0, |h| part(h.len()))
}

/// An Exchange-like header, invented: trace and reports among what is read by name.
pub fn exchange_headers(seed: usize) -> Vec<(String, String)> {
    let filler = "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo".repeat(40);
    vec![
        ("Received".into(), format!("from a{seed}.prod.example.org by b{seed}.prod.example.org with HTTPS; Mon, 1 Sep 2025 09:00:00 +0000")),
        ("Authentication-Results".into(), "mx.microsoft.com 1; spf=pass smtp.mailfrom=example.org; dmarc=pass header.from=example.org".into()),
        ("Received".into(), "from mail.example.org (192.0.2.1) by DB1PEPF00000001.mail.protection.outlook.com (10.167.242.1)".into()),
        ("X-MS-Exchange-Organization-AuthAs".into(), "Anonymous".into()),
        ("X-Microsoft-Antispam-Message-Info".into(), filler.clone()),
        ("DKIM-Signature".into(), format!("v=1; a=rsa-sha256; d=example.org; s=s1; b={filler}")),
        ("List-Id".into(), "<news.example.org>".into()),
        ("X-MS-Exchange-AntiSpam-MessageData-0".into(), filler),
        // Each message's own: the topmost hop stays on the message (`mailcraft_model::headers::split`).
        ("Return-Path".into(), format!("<bounce+{seed}@example.org>")),
    ]
}

/// A mailbox whose messages carry Exchange-like headers, split as a message read is.
pub fn with_exchange_headers(messages: usize) -> Mailbox {
    let mut mb = mailbox(messages);
    let ids: Vec<Id> = mb.messages.keys().copied().collect();
    for (n, id) in ids.into_iter().enumerate() {
        let mut m = Message::clone(mb.message(id).unwrap());
        (m.headers, m.header_block) = mailcraft_model::headers::split(exchange_headers(n));
        m.hops_kept = true;
        mb.messages.insert(id, Arc::new(m));
    }
    mb
}

/// The content files beside the mailbox file at `path` that hold a message's header block.
pub fn block_files(path: &Path) -> Vec<PathBuf> {
    files(&blob_dir(path))
        .into_iter()
        .filter(|(file, _)| fs::read(file).is_ok_and(|bytes| mailcraft_model::HeaderBlock::read(&bytes).is_some_and(|b| !b.lines().is_empty())))
        .map(|(file, _)| file)
        .collect()
}

/// The packs of header blocks beside the mailbox file at `path` (#1376).
pub fn packs(path: &Path) -> Vec<PathBuf> {
    pack::on_disk(&blob_dir(path)).into_iter().map(|(_, file)| file).collect()
}

/// The mailbox at `path` opened as `launch` says, with a budget for every body.
pub fn opened_as(path: &Path, launch: Launch) -> Opened {
    *lock(&shared(path).state) = State::default();
    with_budget(1 << 30, || open_as(path, &OpenProgress::default(), launch).unwrap())
}

/// [`mailbox`] in an account of `kind`, every message on its server (an id there, or a UID in a
/// folder the server names).
pub fn on_server(messages: usize, kind: AccountKind) -> Mailbox {
    let mut mb = mailbox(messages);
    let account = mb.accounts[0].id;
    mb.account_mut(account).unwrap().kind = kind;
    let inbox = mb.inbox().unwrap();
    mb.folder_mut(inbox).unwrap().remote = "INBOX".into();
    let ids: Vec<Id> = mb.messages.keys().copied().collect();
    for (n, id) in ids.into_iter().enumerate() {
        let m = mb.message_mut(id).unwrap();
        if kind == AccountKind::Imap {
            m.uid = n as u32 + 1;
        } else {
            m.server = Some(ServerMessage { id: format!("S{n}"), folder: "F".into(), ..Default::default() });
        }
    }
    mb
}

/// The oldest message whose text is kept outside the mailbox file, and one other with a file of
/// its own (not one two messages share).
pub fn text_and_file(mb: &Mailbox) -> (Id, Id) {
    let newest = newest_first(mb);
    let text = *newest.iter().rev().find(|id| mb.message(**id).unwrap().body.text.len() > INLINE_MAX).unwrap();
    let file =
        *newest.iter().rev().find(|id| **id != text && mb.message(**id).unwrap().attachments.iter().any(|a| a.name.starts_with("file-"))).unwrap();
    (text, file)
}

/// Remove the content files of `text`'s text and `file`'s first attachment.
pub fn lose(path: &Path, mb: &Mailbox, text: Id, file: Id) {
    fs::remove_file(blob_file(path, mb.message(text).unwrap().body.text.as_bytes())).unwrap();
    fs::remove_file(blob_file(path, &mb.message(file).unwrap().attachments[0].data)).unwrap();
}

/// The mailbox at `path` changed in message `id` alone, and saved.
pub fn save_changed(path: &Path, mb: &mut Mailbox, id: Id) -> Saved {
    let m = mb.message_mut(id).unwrap();
    m.subject = format!("{}, again", m.subject);
    save(path, mb).unwrap()
}

/// Every file beside the mailbox file whose name begins `mailbox.mailcraft.<what>`.
pub fn kept(path: &Path, what: &str) -> Vec<PathBuf> {
    let prefix = format!("mailbox.mailcraft.{what}");
    files(path.parent().unwrap()).into_iter().map(|(f, _)| f).filter(|f| f.file_name().unwrap().to_str().unwrap().starts_with(&prefix)).collect()
}

/// Where each record of a format-3 file begins, its bytes and its kind.
pub fn records(bytes: &[u8]) -> Vec<(usize, usize, u8)> {
    let mut out = Vec::new();
    let mut at = index::HEADER_LEN as usize;
    while at + 5 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let size = index::FRAME as usize + len;
        out.push((at, size, bytes[at + 4]));
        at += size;
    }
    out
}

/// The bytes of `bytes` with the one at `at` changed.
pub fn flipped(bytes: &[u8], at: usize) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out[at] ^= 0x40;
    out
}

/// Words of the mail that must be nowhere on the disk of an encrypted mailbox.
pub const SECRETS: [&str; 7] = [
    "Zanzibar-subject",
    "quokka.sender@example.org",
    "body-marmalade",
    "html-tangerine",
    "attachment-periwinkle",
    "contact-obsidian",
    "document-saffron",
];

pub fn secret_mailbox(messages: usize) -> Mailbox {
    let mut mb = with_exchange_headers(messages);
    let ids: Vec<Id> = mb.messages.keys().copied().collect();
    for (n, id) in ids.iter().enumerate() {
        let mut m = Message::clone(mb.message(*id).unwrap());
        m.subject = format!("{} {n}", SECRETS[0]);
        m.from = Address::new("Quokka", SECRETS[1]);
        m.body.text = if n % 2 == 0 { SECRETS[2].into() } else { format!("{} {n}\n", SECRETS[2]).repeat(200) };
        m.body.html = Some(format!("<p>{} {n}</p>", SECRETS[3]).repeat(150));
        m.attachments.push(Attachment::new(format!("{}.txt", SECRETS[4]), "text/plain", format!("{} {n}\n", SECRETS[4]).repeat(300).into_bytes()));
        mb.messages.insert(*id, Arc::new(m));
    }
    mb.add_contact(mailcraft_model::Contact { display_name: SECRETS[5].into(), ..Default::default() });
    mb
}

/// What the owner agrees to who goes on when shown the copies there are.
pub fn shown(path: &Path) -> Agreed {
    Agreed { copies: convert::plain_copies(path), ..Agreed::default() }
}

pub struct Sealed {
    pub id: MailboxId,
    pub key: MailboxKey,
}

impl Sealed {
    pub fn new() -> Sealed {
        Sealed { id: MailboxId::random().unwrap(), key: MailboxKey::random().unwrap() }
    }

    pub fn encrypt(&self, path: &Path) -> convert::Converted {
        convert::encrypt(path, self.id, &self.key, &shown(path), &ConvertProgress::default()).unwrap()
    }

    /// As when the program is started again: nothing is known of the mailbox but what is on disk.
    pub fn restart(&self, path: &Path) {
        seal::forget(&self.id);
        convert::restart(path);
        *lock(&shared(path).state) = State::default();
        for end in [PLAIN, seal::FOLDER] {
            pack::forget(&beside(path, end));
        }
        clear_cache();
    }
}

impl MailboxKeys for Sealed {
    fn key(&self, id: &MailboxId) -> Result<Option<MailboxKey>, String> {
        Ok((*id == self.id).then(|| self.key.clone()))
    }
}

/// Every file under `dir`, with its bytes; but for the mailbox's lock, which is there or not.
pub fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    files(dir).into_iter().filter(|(f, _)| f.extension().is_none_or(|x| x != "lock")).map(|(f, _)| (f.clone(), fs::read(&f).unwrap())).collect()
}

#[track_caller]
pub fn assert_nothing_in_the_clear(dir: &Path, mb: &Mailbox) {
    let mut names: Vec<String> = Vec::new();
    for m in mb.messages.values() {
        names.extend(content_names(m.id, m).iter().map(|r| Digest(r.sha256).hex()));
    }
    for (file, bytes) in snapshot(dir) {
        for secret in SECRETS {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret} is in {}", file.display());
            assert!(!file.to_string_lossy().contains(secret));
        }
        assert!(!names.iter().any(|n| file.to_string_lossy().contains(n.as_str())), "{} is named by what it holds", file.display());
    }
}

/// The mailbox at `path`, read whole, is `mb`.
#[track_caller]
pub fn assert_is(path: &Path, mb: &Mailbox) {
    clear_cache();
    let mut opened = open(path).unwrap();
    assert_eq!((opened.unavailable, opened.lost_saves, opened.lost_records, opened.unfinished), (0, 0, 0, 0));
    load(path, &mut opened);
    let said = |mb: &Mailbox| -> Vec<String> {
        mb.messages
            .values()
            .map(|m| {
                let parts: Vec<&[u8]> = m.attachments.iter().map(|a| a.data.as_slice()).collect();
                format!(
                    "{} {} {} {:?} {:?} {:?} {:?}",
                    m.id,
                    m.subject,
                    m.read,
                    m.body.text,
                    m.body.html,
                    Digest::of(&parts.concat()),
                    m.all_headers()
                )
            })
            .collect()
    };
    assert_eq!(said(&opened.mailbox), said(mb));
    assert_eq!(opened.mailbox.contacts, mb.contacts);
}

pub fn read_one(mb: &mut Mailbox, n: usize) {
    let id = *mb.messages.keys().nth(n).unwrap();
    let m = Arc::make_mut(mb.messages.get_mut(&id).unwrap());
    m.read = !m.read;
}

pub fn stopped_at(step: u32, run: impl FnOnce() -> Result<convert::Converted, Refused>) {
    STOP_AT.set(step);
    let done = run();
    STOP_AT.set(0);
    assert_eq!(done.unwrap_err().to_string(), STOPPED);
}

pub fn turn_on(sealed: &Sealed, path: &Path) -> Result<convert::Converted, Refused> {
    convert::encrypt(path, sealed.id, &sealed.key, &shown(path), &ConvertProgress::default())
}

/// A mailbox as it was opened from `path`.
pub struct At {
    pub mailbox: Mailbox,
    pub path: Option<PathBuf>,
}

pub fn open_at(path: &Path) -> At {
    At { mailbox: open(path).unwrap().mailbox, path: Some(path.to_path_buf()) }
}

/// The name of a copy of the mailbox at `path` made before its account was switched, as the engine gives it
/// (`graph_switch::backup_path`).
pub fn backup_of(path: &Path) -> PathBuf {
    path.with_file_name(format!("{} (backup 2026-10-16).mailcraft", path.file_stem().unwrap().to_string_lossy()))
}

pub const THEIRS: &str = "Host somewhere\n  User ada\n";

/// A link at `at` to a file of somebody else's, or (`there` false) to nothing. `None` where this user
/// may make none.
pub fn linked(t: &Temp, at: &Path, there: bool) -> Option<PathBuf> {
    let theirs = t.0.join("theirs.txt");
    let _ = fs::remove_file(&theirs);
    if there {
        fs::write(&theirs, THEIRS).unwrap();
    }
    let _ = fs::remove_file(at);
    can_link(&theirs, at).then_some(theirs)
}

/// [`link`]; where this user may make none, that is said, past what the test runner keeps to itself: the
/// test then shows nothing.
pub fn can_link(target: &Path, at: &Path) -> bool {
    let made = link(target, at);
    if !made {
        let _ = writeln!(std::io::stderr(), "NOT TESTED: {} (this user can't make a link to a file)", std::thread::current().name().unwrap_or("?"));
    }
    made
}

/// Another name for the file `target` (a hard link).
#[cfg(unix)]
pub fn named_too(target: &Path, at: &Path) {
    let _ = fs::remove_file(at);
    fs::hard_link(target, at).unwrap();
}

/// Everything under `dir`, but for the mailbox's own files (`mailbox.mailcraft…`).
pub fn around(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let ours = dir.join("mailbox.mailcraft").to_string_lossy().into_owned();
    // (A link that leads nowhere has no bytes to read, and is one of those left out.)
    let others = files(dir).into_iter().map(|(f, _)| f).filter(|f| !f.to_string_lossy().starts_with(&ours));
    others.filter(|f| f.extension().is_none_or(|x| x != "lock")).map(|f| (f.clone(), fs::read(&f).unwrap())).collect()
}

/// Change something in `mb` that a save adds to the file.
pub fn touch(mb: &mut Mailbox) {
    let id = *mb.messages.keys().next().unwrap();
    let m = std::sync::Arc::make_mut(mb.messages.get_mut(&id).unwrap());
    m.read = !m.read;
}

pub const ELSEWHERE: &str = "now leads to another place, so nothing was written there";

#[track_caller]
pub fn untouched(theirs: &Path, there: bool, why: &str) {
    assert_eq!(fs::read_to_string(theirs).ok().as_deref(), there.then_some(THEIRS), "{why}");
}

/// The mailbox kept at `path` is all of `mb`, but for `missing` pieces of content, and is encrypted with `key`.
#[track_caller]
pub fn is_whole(path: &Path, mb: &Mailbox, key: Option<&Sealed>, missing: usize, why: &str) {
    chosen_anew(path);
    clear_cache();
    assert_eq!(sealed_id(path).unwrap(), key.map(|k| k.id), "{why}: its key");
    let opened = open(path).unwrap();
    assert_eq!((opened.unavailable, opened.mailbox.messages.len()), (missing, mb.messages.len()), "{why}");
    let id = *mb.messages.keys().next().unwrap();
    assert_eq!(opened.mailbox.messages.get(&id).unwrap().read, mb.messages.get(&id).unwrap().read, "{why}: with the last change");
}

/// Everything under `dir` with its bytes, a lock too.
pub fn all_of(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    files(dir).into_iter().map(|(f, _)| (f.clone(), fs::read(&f).unwrap())).collect()
}

/// The place of the mailbox at `path` as it was noted when it was opened: nothing was asked of it since.
pub fn not_asked_since(path: &Path) {
    let place = take_place(path).unwrap();
    lock(places()).add(Place { away: None, sought: None, ..place });
}

/// How the folder of an open mailbox comes to be another one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Exchanged {
    /// It was a link, which leads elsewhere now.
    Led,
    /// It was moved aside, and a link to another has its name.
    Aside,
    /// It is gone, and a link to another has its name.
    Gone,
    /// It stays: the mailbox file in it was moved aside, and a link to the other mailbox has its name.
    File,
}

/// A mailbox in a folder of its own, open, and that folder exchanged for `theirs`, where a mailbox of that
/// name is (encrypted with `other`, when it is). `None` where no link can be made.
pub fn exchanged(t: &Temp, how: Exchanged, key: Option<&Sealed>, other: Option<&Sealed>) -> Option<(At, PathBuf)> {
    let (dir, theirs, disk) = (t.0.join("mail"), t.0.join("theirs"), t.0.join("disk"));
    fs::create_dir(&theirs).unwrap();
    let there = theirs.join("m.mailcraft");
    save(&there, &secret_mailbox(2)).unwrap();
    if let Some(other) = other {
        other.encrypt(&there);
    }
    if how == Exchanged::Led {
        fs::create_dir(&disk).unwrap();
        if !can_link(&disk, &dir) {
            return None;
        }
    } else {
        fs::create_dir(&dir).unwrap();
    }
    let path = dir.join("m.mailcraft");
    save(&path, &secret_mailbox(5)).unwrap();
    if let Some(key) = key {
        key.encrypt(&path);
    }
    let mut s = open_at(&path);
    match how {
        Exchanged::Led => fs::remove_file(&dir).or_else(|_| fs::remove_dir(&dir)).unwrap(),
        Exchanged::Aside => fs::rename(&dir, t.0.join("mail (old)")).unwrap(),
        Exchanged::Gone => fs::remove_dir_all(&dir).unwrap(),
        Exchanged::File => fs::rename(&path, dir.join("m (old).mailcraft")).unwrap(),
    }
    let (to, at) = if how == Exchanged::File { (&there, &path) } else { (&theirs, &dir) };
    if !can_link(to, at) {
        return None;
    }
    touch(&mut s.mailbox);
    assert!(save(&path, &s.mailbox).unwrap_err().contains(ELSEWHERE));
    Some((s, theirs))
}

/// A copy of the mailbox at `from` with its content in folders of its own, as a backup that was opened and saved
/// since has it; how many pieces are missing from it.
pub fn copy_with_folders(from: &Path, to: &Path, mailbox: &Mailbox) -> Result<usize, String> {
    let missing = save_new(Some(from), to, mailbox)?.1;
    chosen_anew(to);
    Ok(missing)
}

/// Moves the folder `from` away, as somebody would to exchange it. Windows moves none in which a file is open, as the
/// lock or a file being written is during a save or a conversion: it can't be exchanged then, and stays.
pub fn moved_away(from: &Path, aside: &Path) -> bool {
    let moved = fs::rename(from, aside);
    if !cfg!(windows) {
        moved.as_ref().unwrap();
    }
    moved.is_ok()
}

/// Everything under `dir`: each file's bytes, `None` for a folder or a link.
pub fn everything(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in fs::read_dir(&d).unwrap().flatten() {
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                stack.push(entry.path());
            }
            out.insert(entry.path(), if kind.is_file() { Some(fs::read(entry.path()).unwrap()) } else { None });
        }
    }
    out
}

/// A folder both can write with the mailbox that is open, and the owner's own with theirs.
pub struct Two {
    pub tmp: Temp,
    pub path: PathBuf,
    pub open: Mailbox,
    pub own: PathBuf,
}

pub fn two(name: &str) -> Two {
    let tmp = Temp::new(name);
    let (shared, own) = (tmp.0.join("shared"), tmp.0.join("own"));
    fs::create_dir_all(&shared).unwrap();
    fs::create_dir_all(&own).unwrap();
    let (path, own) = (shared.join("mailbox.mailcraft"), own.join("mailbox.mailcraft"));
    save(&path, &mailbox(8)).unwrap();
    save(&own, &mailbox(3)).unwrap();
    crate::dav_raw::settle();
    let mut open = with_budget(0, || super::open(&path)).unwrap().mailbox;
    change(&mut open);
    Two { tmp, path, open, own }
}

/// Something to save, content of its own among it.
pub fn change(mb: &mut Mailbox) {
    let inbox = mb.inbox().unwrap();
    let data = noise(900 + mb.messages.len() as u64, 20_000);
    let m = Message { folder: inbox, attachments: vec![Attachment::new("x.bin", "application/octet-stream", data)], ..Default::default() };
    mb.add_message(m).unwrap();
}

/// `at` moved aside, and a link to `to` in its place. False where links can't be made.
pub fn swap(at: &Path, to: &Path) -> bool {
    fs::rename(at, at.with_extension("was")).unwrap();
    link(to, at)
}

pub fn back(at: &Path) {
    let removed = fs::remove_file(at).or_else(|_| fs::remove_dir(at));
    removed.unwrap();
    fs::rename(at.with_extension("was"), at).unwrap();
}

/// As when the program is started again: nothing is known of the mailbox at `path` but what is on
/// disk.
pub fn start_again(path: &Path) {
    convert::restart(path);
    *lock(&shared(path).state) = State::default();
    lock(&shared(path).ahead).clear();
    for end in [PLAIN, seal::FOLDER] {
        pack::forget(&beside(&resolve(path), end));
    }
    clear_cache();
}

/// Whether nothing of the owner's went at `at`, under `home`, but something was added: a folder that has more in
/// it, a new file or folder named as MailCraft names content, a pack that goes on after what it had, the time of a
/// content file.
pub fn only_added_to(home: &Path, at: &Path, was: Option<&(u32, i64, i64, Vec<u8>)>, now: Option<&(u32, i64, i64, Vec<u8>)>) -> bool {
    let rel = at.strip_prefix(home).unwrap().to_string_lossy().into_owned();
    let name = rel.rsplit('/').next().unwrap();
    let pack = name.strip_prefix("headers-").is_some_and(|rest| rest.ends_with(".pack"));
    let content = pack || Digest::parse(name).is_some() || (name.len() == 2 && is_hex(name));
    match (was, now) {
        (None, Some(_)) => content,
        (Some(was), Some(now)) => was.0 == now.0 && (was.3 == now.3 || (pack && now.3.starts_with(&was.3))),
        _ => false,
    }
}

/// The path the mailbox at `path` was opened by, as a session keeps it.
pub fn opened_by(path: &Path) -> PathBuf {
    lock(places()).find(&key_of(path)).unwrap().1.names.last().unwrap().path.clone()
}

/// The mailbox at `path` has somebody who hears how its saves go.
pub fn is_followed(path: &Path) {
    shared(path).followed.store(true, Ordering::Relaxed);
}

/// Nothing is known to have been written ahead beside the mailbox at `path`.
pub fn nothing_is_ahead(path: &Path) {
    lock(&shared(path).ahead).clear();
}

/// Takes pack `n` away beside the mailbox at `path`, as a save does that gave it up. Whether it went.
pub fn remove_pack(path: &Path, n: u32) -> bool {
    pack::remove(&Ground::of(path, &resolve(path), &blob_dir(path)), &blob_dir(path), n)
}

/// As when the file is found gone: the next save writes it whole.
pub fn forget_what_is_on_disk(path: &Path) {
    lock(&shared(path).state).disk = None;
}

/// Whether the next save was asked to write the file whole; it is no more.
pub fn taken_asked_whole(path: &Path) -> bool {
    shared(path).whole_from.swap(0, Ordering::Relaxed) != 0
}

/// How long it is until the file, which couldn't be written whole, is tried again.
pub fn pause_before_whole(path: &Path) -> Option<Duration> {
    lock(&shared(path).state).not_whole.as_ref().map(|n| n.pause(0))
}

/// That time has gone by.
pub fn end_pause_before_whole(path: &Path) {
    let shared = shared(path);
    let mut st = lock(&shared.state);
    let n = st.not_whole.as_mut().unwrap();
    n.at = n.at.checked_sub(n.pause(0)).unwrap();
}

/// What is done at each step of writing a file whole, on this thread; an error stops it there.
pub fn at_steps(at: Option<AtStep>) {
    AT_STEP.set(at);
}

/// The looks beside a mailbox that go on by themselves now.
pub fn looks_going() -> usize {
    convert::LOOKS.load(Ordering::SeqCst)
}

// The store's own, for the engine's tests.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    super::lock(m)
}

pub fn chosen_anew(path: &Path) {
    super::chosen_anew(path);
}

pub fn is_hex(text: &str) -> bool {
    super::is_hex(text)
}

pub fn is_temp_of(name: &str, stem: &str) -> bool {
    super::is_temp_of(name, stem)
}

pub fn next_seq() -> u64 {
    super::next_seq()
}

pub fn save_as_of(path: &Path, mailbox: &Mailbox, seq: u64) -> Result<Saved, String> {
    super::save_as_of(path, mailbox, seq)
}

pub fn blocks_on_disk(mailbox: &Mailbox) -> usize {
    super::blocks_on_disk(mailbox).len()
}

pub fn seen_at(path: &Path) -> Result<PathBuf, Option<PathBuf>> {
    super::seen_at(path)
}

/// Every header line of the mailbox at `path`, read back from the disk.
#[cfg(unix)]
pub fn lines(path: &Path) -> Vec<(Id, Vec<(String, String)>)> {
    chosen_anew(path);
    clear_cache();
    let mut mb = open(path).unwrap().mailbox;
    load_all(path, &mut mb).unwrap();
    mb.messages.iter().map(|(id, m)| (*id, m.all_headers())).collect()
}

#[cfg(unix)]
pub fn lines_in(mb: &Mailbox) -> Vec<(Id, Vec<(String, String)>)> {
    mb.messages.iter().map(|(id, m)| (*id, m.all_headers())).collect()
}

/// A mailbox with header lines in packs, open in a folder of its own.
pub fn with_lines(t: &Temp) -> (PathBuf, At, Mailbox) {
    let dir = t.0.join("mail");
    fs::create_dir(&dir).unwrap();
    let (path, mb) = (dir.join("m.mailcraft"), with_exchange_headers(12));
    save(&path, &mb).unwrap();
    assert!(!pack::on_disk(&blob_dir(&path)).is_empty());
    (path.clone(), open_at(&path), mb)
}

/// What is noted of a mailbox's saves ([`own`]), of saves that never were.
pub mod notes {
    use super::super::{index, own};
    use super::{Mailbox, Path};

    /// The saves a mailbox went through.
    pub struct Trail(index::Trail);

    /// That of a mailbox that was never saved.
    pub fn no_trail() -> Trail {
        Trail(index::Trail::new())
    }

    /// One that ends in save `n`.
    pub fn trail(n: u32) -> Trail {
        let mut trail = index::Trail::new();
        trail.took(&[n as u8; 16]);
        Trail(trail)
    }

    pub fn note(path: &Path, trail: &Trail, mailbox: Option<&Mailbox>) {
        own::note(path, &trail.0, mailbox);
    }

    pub fn written(path: &Path, trail: &Trail) {
        own::written(path, &trail.0);
    }

    pub fn word(path: &Path, trail: &Trail) -> own::Word {
        own::word(path, &trail.0)
    }
}
