// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A Digitally signed or Encrypted message of any size its server lets through keeps the bytes it
//! came as (#30, #3172), now and after the mailbox was saved and opened again. The messages are
//! made here, tens of megabytes each; their signatures and packets mean nothing.

use mailcraft_model::digital_signature::{SignatureFormat, Why};
use mailcraft_model::sync::ServerMessage;
use mailcraft_model::{AccountKind, Id, Mailbox, Message};
use serde_json::json;

use crate::cmd::graph_down;
use crate::decrypt::Decryption;
use crate::decrypt_tests::pgp_mime;
use crate::import_pst_memory_tests::{Temp, now};
use crate::{Part, Session};

/// Well over the 64 MB a message once kept the bytes it came as up to.
const LARGE: usize = 80 << 20;

fn lines(size: usize) -> String {
    format!("{}\r\n", "Q".repeat(76)).repeat(size / 78)
}

/// The message `mime` of a Microsoft account, fetched whole.
fn fetched(mime: &[u8]) -> (Session, Id) {
    let mut mb = Mailbox::with_local_account("Avery", "avery@example.org");
    mb.accounts[0].kind = AccountKind::Microsoft;
    let account = mb.accounts[0].id;
    let folder = mb.inbox().unwrap();
    let server = Some(ServerMessage { id: "AAkA1".into(), folder: "F".into(), size: mime.len() as u64, ..Default::default() });
    let id = mb.add_message(Message { folder, server, unfetched: true, ..Default::default() }).unwrap();
    assert!(graph_down::take_fetched_as(&mut mb, &mut Default::default(), account, "AAkA1", mime).is_some());
    (Session::at(mb, now(), 0), id)
}

/// Saved, and opened again.
fn reopened(s: &mut Session, dir: &Temp) -> Session {
    s.run("file.save", &json!({"path": dir.mailbox()})).unwrap();
    Session::at(crate::io::open_path(&dir.mailbox()).unwrap(), now(), 0)
}

#[test]
fn a_large_encrypted_message_can_be_opened() {
    let packets = "wcDMA3wvqk35PDeyAQv/\r\n";
    let mime = String::from_utf8(pgp_mime("alice@example.org")).unwrap().replace(packets, &lines(LARGE));
    let (mut s, id) = fetched(mime.as_bytes());
    assert_eq!(s.decryption(id), Decryption::Waiting(SignatureFormat::OpenPgp));
    let dir = Temp::new("originals-large-encrypted");
    let mut back = reopened(&mut s, &dir);
    assert_eq!(back.decryption(id), Decryption::Waiting(SignatureFormat::OpenPgp));
    assert!(back.begin_decrypt(id).is_some_and(|job| job.original[..] == *mime.as_bytes()));
}

#[test]
fn a_large_signed_message_can_be_checked() {
    let mime = format!(
        "From: Ada <ada@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; micalg=sha-256; boundary=out\r\n\r\n--out\r\nContent-Type: application/octet-stream; name=survey.bin\r\nContent-Transfer-Encoding: base64\r\n\r\n{}--out\r\nContent-Type: application/pkcs7-signature; name=smime.p7s\r\nContent-Transfer-Encoding: base64\r\n\r\nZHVtbXk=\r\n--out--\r\n",
        lines(LARGE)
    );
    let (mut s, id) = fetched(mime.as_bytes());
    let why = |s: &mut Session| s.digital_signature(id).unwrap().why;
    assert_eq!(why(&mut s), Some(Why::Unreadable), "looked at, whatever it is worth");
    let dir = Temp::new("originals-large-signed");
    let mut back = reopened(&mut s, &dir);
    assert_eq!(why(&mut back), Some(Why::Unreadable));
    assert_eq!(back.content(id, Part::Original).unwrap().len(), mime.len());
}

/// S/MIME's opaque form holds the whole message, whose words are read out of it whatever its size.
#[test]
fn a_large_opaque_signed_message_shows_what_it_says() {
    let tlv = |tag: u8, value: &[u8]| [&[tag, 0x84], &u32::try_from(value.len()).unwrap().to_be_bytes()[..], value].concat();
    // (RFC 5652: id-signedData and id-data, 1.2.840.113549.1.7.2 and .1.)
    let oid = |last: u8| [6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, last];
    let inside = format!(
        "Content-Type: multipart/mixed; boundary=in\r\n\r\n--in\r\nContent-Type: text/plain\r\n\r\nThe survey is attached.\r\n--in\r\nContent-Type: application/octet-stream; name=survey.bin\r\n\r\n{}--in--\r\n",
        lines(66 << 20)
    );
    let encap = tlv(0x30, &[&oid(1)[..], &tlv(0xa0, &tlv(4, inside.as_bytes()))].concat());
    let signed = tlv(0x30, &[&[2, 1, 1, 0x31, 0][..], &encap, &[0x31, 0]].concat());
    let cms = crate::cmd::base64_encode(&tlv(0x30, &[&oid(2)[..], &tlv(0xa0, &signed)].concat()));
    let mime = format!(
        "From: Ada <ada@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: application/pkcs7-mime; smime-type=signed-data; name=smime.p7m\r\nContent-Transfer-Encoding: base64\r\n\r\n{cms}\r\n"
    );
    let (s, id) = fetched(mime.as_bytes());
    let m = s.mailbox.message(id).unwrap();
    assert!(m.body.text.contains("The survey is attached.") && m.has_original(), "{:.100}", m.body.text);
}
