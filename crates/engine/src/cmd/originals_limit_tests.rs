// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's own limit on what the bytes that signed and encrypted messages came as take in all
//! (File › Options, `file.options`): none unless one is set; once it is reached a new message is
//! kept without them and says so; nothing kept already is let go of. The messages are invented.

use std::path::PathBuf;
use std::sync::Arc;

use mailcraft_model::{AccountKind, ContentRef, Id, Mailbox, Message, Original, sync::ServerMessage};
use serde_json::{Value, json};

use crate::cmd::graph_down;
use crate::cmd::mail::check_again::OriginalMissing;
use crate::{Prefs, Session};

const SIGNED: &[u8] = b"From: Ada <ada@example.org>\r\nSubject: Signed\r\nMIME-Version: 1.0\r\nContent-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; micalg=sha-256; boundary=b\r\n\r\n\
--b\r\nContent-Type: text/plain\r\n\r\nSigned text.\r\n--b\r\nContent-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\nContent-Transfer-Encoding: base64\r\n\r\nZHVtbXk=\r\n--b--\r\n";

const MB: u64 = 1 << 20;

/// A folder of its own under the system's temporary one, removed when the test is over.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("mailcraft-originals-limit-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("mailbox.mailcraft")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A mailbox in a file (it is only named: nothing here writes it but where a test saves), of an
/// Exchange server account that holds `mb` MB of originals already.
fn holding(mb: u64, path: PathBuf) -> (Session, Id) {
    let mut m = Mailbox::with_local_account("Avery", "avery@example.org");
    m.accounts[0].kind = AccountKind::Exchange;
    let folder = m.inbox().unwrap();
    let original = (mb > 0).then(|| Original { data: Arc::default(), kept: Some(ContentRef { sha256: [7; 32], len: mb * MB }) });
    let id = m.add_message(Message { folder, original, ..Default::default() }).unwrap();
    let mut s = Session::new(m);
    s.path = Some(path);
    (s, id)
}

fn limit(s: &mut Session, to: Value) -> Value {
    s.run("file.options", &json!({"originalsLimit": to})).unwrap()
}

/// A signed message that comes now, downloaded whole.
fn arrives(s: &mut Session) -> Id {
    let folder = s.mailbox.inbox().unwrap();
    let account = s.mailbox.accounts[0].id;
    let server = Some(ServerMessage { id: "AAkA1".into(), folder: "F".into(), ..Default::default() });
    let id = s.mailbox.add_message(Message { folder, unfetched: true, server, ..Default::default() }).unwrap();
    assert!(graph_down::take_fetched(&mut s.mailbox, &mut Default::default(), account, "AAkA1", SIGNED));
    id
}

#[test]
fn there_is_no_limit_unless_the_owner_sets_one() {
    assert_eq!(Prefs::default().originals_limit, 0);
    let (mut s, _) = holding(1 << 20, "mailbox.mailcraft".into());
    let said = s.run("file.options", &json!({})).unwrap();
    assert_eq!(said["originalsUsed"], json!((1u64 << 20) * MB), "what they take now, for whoever sets one");
    let id = arrives(&mut s);
    assert!(s.mailbox.message(id).unwrap().has_original());
    // An older settings file has none; and no limit takes no place in a new one.
    assert_eq!(serde_json::from_str::<Prefs>("{}").unwrap().originals_limit, 0);
    assert!(!serde_json::to_string(&Prefs::default()).unwrap().contains("originalsLimit"));
}

#[test]
fn once_it_is_reached_a_message_says_so_and_raised_check_again_downloads_it_once() {
    let (mut s, _) = holding(2048, "mailbox.mailcraft".into());
    limit(&mut s, json!(2048));
    let id = arrives(&mut s);
    let m = s.mailbox.message(id).unwrap();
    assert!(!m.has_original() && m.body.text.contains("Signed text."), "kept, but for the bytes it came as");
    // No download that couldn't be kept is offered, and the reason is the same everywhere.
    assert_eq!(s.original_missing(id), OriginalMissing::StorageLimit);
    assert!(!s.enabled("mail.checkAgain"));
    let refused = s.run("mail.checkAgain", &json!({"id": id})).unwrap_err().to_string();
    let told = s.run("mail.get", &json!({"id": id})).unwrap();
    let told = told["bytesMissing"].as_str().unwrap().to_string();
    assert!(told.contains("storage limit") && refused.contains(&told), "{told} / {refused}");
    // Raised: offered at once, downloaded once, and it is there.
    for to in [json!(4096), json!(null), json!(0)] {
        limit(&mut s, to);
        assert_eq!(s.original_missing(id), OriginalMissing::CheckAgain);
        limit(&mut s, json!(2048));
        assert_eq!(s.original_missing(id), OriginalMissing::StorageLimit);
    }
    limit(&mut s, json!(4096));
    s.run("mail.checkAgain", &json!({"id": id})).unwrap();
    let account = s.mailbox.accounts[0].id;
    assert!(graph_down::take_fetched(&mut s.mailbox, &mut Default::default(), account, "AAkA1", SIGNED));
    assert_eq!(s.mailbox.message(id).unwrap().original_bytes(), Some(SIGNED));
    assert!(s.run("mail.checkAgain", &json!({"id": id})).is_err(), "not twice");
    assert!(s.run("mail.get", &json!({"id": id})).unwrap().get("bytesMissing").is_none());
}

#[test]
fn set_below_what_is_used_nothing_kept_is_let_go_of() {
    let (mut s, kept) = holding(3000, "mailbox.mailcraft".into());
    let said = limit(&mut s, json!(1024));
    assert_eq!((said["originalsLimit"].clone(), said["originalsUsed"].clone()), (json!(1024), json!(3000 * MB)));
    let id = arrives(&mut s);
    assert_eq!(s.original_missing(id), OriginalMissing::StorageLimit);
    // What is on disk already is no more there for a copy, nor for a message put back.
    let archive = s.run("folder.new", &json!({"name": "Kept"})).unwrap()["id"].clone();
    s.run("mail.copy", &json!({"ids": [kept], "folder": archive})).unwrap();
    s.run("mail.delete", &json!({"ids": [kept]})).unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    let with: Vec<u64> = s.mailbox.messages.values().filter_map(|m| m.original.as_ref()).map(Original::size).collect();
    assert_eq!(with, [3000 * MB, 3000 * MB], "the message and its copy");
}

/// A message that keeps its bytes, changed on its server and downloaded again, is no new one: it
/// has the bytes of what it now says, past the limit too.
#[test]
fn a_message_that_keeps_its_bytes_has_those_it_is_downloaded_with_again() {
    let (mut s, _) = holding(2048, "mailbox.mailcraft".into());
    let id = arrives(&mut s);
    limit(&mut s, json!(1));
    let account = s.mailbox.accounts[0].id;
    let changed = String::from_utf8(SIGNED.to_vec()).unwrap().replace("Signed text.", "Signed text, a longer one.").into_bytes();
    for bytes in [SIGNED, &changed] {
        let m = s.mailbox.message_mut(id).unwrap();
        (m.stale, m.unfetched) = (true, true);
        assert!(graph_down::take_fetched(&mut s.mailbox, &mut Default::default(), account, "AAkA1", bytes));
        let m = s.mailbox.message(id).unwrap();
        assert_eq!((m.original_bytes(), m.original_no_room), (Some(bytes), 0));
    }
}

/// Nor does a copy lose them of a message that came a moment ago, whose bytes aren't on disk yet.
#[test]
fn a_copy_of_a_message_not_saved_yet_keeps_its_bytes() {
    let (mut s, _) = holding(2048, "mailbox.mailcraft".into());
    let id = arrives(&mut s);
    limit(&mut s, json!(1));
    let archive = s.run("folder.new", &json!({"name": "Kept"})).unwrap()["id"].as_u64().unwrap();
    s.run("mail.copy", &json!({"ids": [id], "folder": archive})).unwrap();
    let copy = s.mailbox.messages.values().find(|m| m.folder == archive).unwrap();
    assert_eq!((copy.original_bytes(), copy.original_no_room), (Some(SIGNED), 0));
}

/// The bytes of a message kept Encrypted here (one being sent) are all there is of it: it is
/// never refused for want of room the owner set for others.
#[test]
fn a_message_kept_encrypted_here_is_kept_past_it() {
    let (mut s, _) = holding(2048, "mailbox.mailcraft".into());
    limit(&mut s, json!(1));
    let folder = s.mailbox.inbox().unwrap();
    let sealed = Message { folder, draft: true, sealed_draft: true, original: Original::new(b"x".to_vec()), ..Default::default() };
    let id = s.mailbox.add_message(sealed).unwrap();
    assert!(s.mailbox.message(id).unwrap().has_original());
}

#[test]
fn it_holds_after_the_settings_and_the_mailbox_are_read_again() {
    let dir = Temp::new("reopened");
    let (mut s, id) = holding(0, dir.file());
    // (A real one, of 2 MB: what is saved here is written.)
    let large = [SIGNED, &vec![b' '; 2 * MB as usize]].concat();
    s.mailbox.message_mut(id).unwrap().original = Original::new(large);
    limit(&mut s, json!(2));
    let id = arrives(&mut s);
    s.run("file.save", &json!({})).unwrap();
    let settings = serde_json::to_string(&s.prefs).unwrap();
    drop(s);
    let mut s = Session::new(Mailbox::with_local_account("", ""));
    s.prefs = serde_json::from_str(&settings).unwrap();
    s.run("file.open", &json!({"path": dir.file()})).unwrap();
    s.run("file.options", &json!({})).unwrap();
    assert_eq!(s.prefs.originals_limit, 2);
    assert_eq!(s.original_missing(id), OriginalMissing::StorageLimit);
    assert_eq!(s.mailbox.messages.values().filter(|m| m.has_original()).count(), 1, "the one there was");
    limit(&mut s, json!(null));
    assert_eq!(s.original_missing(id), OriginalMissing::CheckAgain);
}

/// In memory only there is another limit, and the smaller of the two is the one that is said.
#[test]
fn a_mailbox_in_memory_only_says_which_limit_it_is() {
    let (mut s, _) = holding(1024, "mailbox.mailcraft".into());
    s.path = None;
    limit(&mut s, json!(4096));
    let id = arrives(&mut s);
    assert_eq!(s.original_missing(id), OriginalMissing::NoRoom);
    limit(&mut s, json!(512));
    assert_eq!(s.original_missing(id), OriginalMissing::StorageLimit);
}

#[test]
fn a_limit_that_is_no_number_is_refused_and_changes_nothing() {
    let (mut s, _) = holding(0, "mailbox.mailcraft".into());
    limit(&mut s, json!(1024));
    for junk in [json!("5 GB"), json!(-1), json!(1.5), json!([1])] {
        assert!(s.run("file.options", &json!({"originalsLimit": junk, "previewLines": 3})).is_err());
    }
    assert_eq!((s.prefs.originals_limit, s.prefs.preview_lines), (1024, Prefs::default().preview_lines));
    limit(&mut s, json!(u64::MAX));
    assert_eq!(s.prefs.originals_limit, u32::MAX);
}
