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
        let dir = std::env::temp_dir().join(format!("mailcraft-store-{}-{name}", std::process::id()));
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
        let _ = fs::remove_dir_all(&self.0);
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
