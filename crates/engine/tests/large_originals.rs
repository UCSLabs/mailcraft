// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A Digitally signed or Encrypted message of any size a server lets through keeps the bytes it
//! came as (#30), and is checked and opened from them, now and after the mailbox was saved and
//! opened again. The messages are made here, tens of megabytes each, and signed with a key and a
//! certificate made here; what an Encrypted one opens to is handed back as the host would (the
//! cryptography is tested at these sizes in `mailcraft-smime` and `mailcraft-openpgp`). One test
//! at a time: each holds a few copies of its message.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use mailcraft_engine::cmd::graph_down;
use mailcraft_engine::decrypt::{Decryption, Failure, Plain};
use mailcraft_engine::{Part, Session};
use mailcraft_model::digital_signature::{SignatureFormat, Verdict, Why};
use mailcraft_model::sync::ServerMessage;
use mailcraft_model::{AccountKind, Id, Mailbox, Message};
use p256::ecdsa::signature::hazmat::PrehashSigner;
use serde_json::json;

/// 2026-11-09.
const NOW: i64 = 1_794_182_400;
/// Well over the 64 MB a message once kept its original up to.
const LARGE: usize = 80 << 20;
/// The largest message an Exchange server account downloads.
const LARGEST: usize = 150 << 20;

fn one_at_a_time() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A folder of its own under the system's temporary one, removed when the test is over.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("mailcraft-large-originals-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---- the messages ----

/// A base64 file of about `size` bytes, in lines of 76.
fn file(size: usize) -> Vec<u8> {
    let line = [&[b'Q'; 76][..], b"\r\n"].concat();
    line.repeat(size / line.len())
}

/// The entity that is signed: HTML and a file, about `size` bytes in all.
fn entity(size: usize) -> Vec<u8> {
    let mut out = b"Content-Type: multipart/mixed; boundary=in\r\n\r\n--in\r\nContent-Type: text/html\r\n\r\n<p>The survey is attached.</p>\r\n--in\r\n\
Content-Type: application/octet-stream; name=survey.bin\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=survey.bin\r\n\r\n"
        .to_vec();
    out.extend_from_slice(&file(size));
    out.extend_from_slice(b"--in--\r\n");
    out
}

struct Signer {
    root: Vec<u8>,
    certificate: Vec<u8>,
    key: p256::ecdsa::SigningKey,
}

struct Public(Vec<u8>);

impl rcgen::PublicKeyData for Public {
    fn der_bytes(&self) -> &[u8] {
        &self.0
    }
    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &rcgen::PKCS_ECDSA_P256_SHA256
    }
}

/// Ada, with a certificate for `ada@example.org` from an authority made here.
fn ada() -> Signer {
    let params = |name: &str| {
        let mut p = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        p.distinguished_name = rcgen::DistinguishedName::new();
        p.distinguished_name.push(rcgen::DnType::CommonName, name);
        p.not_before = rcgen::date_time_ymd(2020, 1, 1);
        p.not_after = rcgen::date_time_ymd(2060, 1, 1);
        p
    };
    let root_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let mut root = params("Example Root");
    root.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    root.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign];
    let root_der = root.self_signed(&root_key).unwrap().der().to_vec();
    let key = p256::ecdsa::SigningKey::from_slice(&[0x42; 32]).unwrap();
    let mut own = params("Ada");
    own.subject_alt_names = vec![rcgen::SanType::Rfc822Name("ada@example.org".try_into().unwrap())];
    own.key_usages = vec![rcgen::KeyUsagePurpose::DigitalSignature];
    own.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::EmailProtection];
    let public = Public(key.verifying_key().to_sec1_bytes().to_vec());
    let certificate = own.signed_by(&public, &rcgen::Issuer::new(root, &root_key)).unwrap().der().to_vec();
    Signer { root: root_der, certificate, key }
}

impl Signer {
    fn sign(&self, content: &[u8]) -> Vec<u8> {
        let request = mailcraft_smime::SignRequest {
            content,
            certificate: &self.certificate,
            chain: &[],
            digest: mailcraft_smime::DigestAlgorithm::Sha256,
            scheme: mailcraft_smime::SignatureScheme::Ecdsa,
            signing_time: NOW,
        };
        let signed = mailcraft_smime::sign(&request, |digest| {
            let signature: p256::ecdsa::Signature = self.key.sign_prehash(digest).unwrap();
            Ok::<_, &str>(signature.to_der().as_bytes().to_vec())
        });
        signed.unwrap()
    }
}

const HEAD: &str =
    "From: Ada <ada@example.org>\r\nTo: avery@example.org\r\nSubject: Survey\r\nMessage-ID: <survey@example.org>\r\nMIME-Version: 1.0\r\n";

/// `bytes` in base64, in lines of 76.
fn base64_lines(bytes: &[u8]) -> Vec<u8> {
    let text = mailcraft_charset::base64::STANDARD.encode(bytes);
    let mut out = Vec::with_capacity(text.len() + text.len() / 38 + 2);
    for line in text.as_bytes().chunks(76) {
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// A `multipart/signed` S/MIME message of about `size` bytes, never more.
fn signed(ada: &Signer, size: usize) -> Vec<u8> {
    let content = entity(size - (16 << 10));
    let signature = ada.sign(&content);
    let mut out =
        format!("{HEAD}Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; micalg=sha-256; boundary=\"out\"\r\n\r\n--out\r\n")
            .into_bytes();
    out.extend_from_slice(&content);
    out.extend_from_slice(b"\r\n--out\r\nContent-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"smime.p7s\"\r\n\r\n");
    out.extend_from_slice(&base64_lines(&signature));
    out.extend_from_slice(b"--out--\r\n");
    assert!(out.len() <= size && out.len() + (32 << 10) > size, "{} for {size}", out.len());
    out
}

fn tlv(tag: u8, value: &[u8]) -> Vec<u8> {
    let mut out = vec![tag, 0x84];
    out.extend_from_slice(&u32::try_from(value.len()).unwrap().to_be_bytes());
    out.extend_from_slice(value);
    out
}

fn children(mut value: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    while let Some((element, rest)) = mailcraft_ber::read(value).filter(|_| !value.is_empty()) {
        out.push(element.whole.to_vec());
        value = rest;
    }
    out
}

/// The same signature as an opaque one: the entity inside the signed data (`smime.p7m`).
fn opaque(ada: &Signer, size: usize) -> Vec<u8> {
    let content = entity(size / 4 * 3 - (1 << 20));
    let detached = ada.sign(&content);
    let info = children(mailcraft_ber::read(&detached).unwrap().0.value);
    let explicit = mailcraft_ber::read(&info[1]).unwrap().0.value.to_vec();
    let mut data = children(mailcraft_ber::read(&explicit).unwrap().0.value);
    let kind = children(mailcraft_ber::read(&data[2]).unwrap().0.value).remove(0);
    data[2] = tlv(0x30, &[kind, tlv(0xa0, &tlv(0x04, &content))].concat());
    drop(content);
    let cms = tlv(0x30, &[info[0].clone(), tlv(0xa0, &tlv(0x30, &data.concat()))].concat());
    let mut out =
        format!("{HEAD}Content-Type: application/pkcs7-mime; smime-type=signed-data; name=smime.p7m\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=smime.p7m\r\n\r\n")
            .into_bytes();
    out.extend_from_slice(&base64_lines(&cms));
    out
}

/// An OpenPGP message in armour, `size` bytes of it: a session key for some recipient, and data
/// encrypted with it (RFC 9580 §5.1.1, §5.13.1), neither of which means anything.
fn pgp_message(size: usize) -> Vec<u8> {
    let mut packets = vec![0xc1, 14, 3, 1, 2, 3, 4, 5, 6, 7, 8, 1, 0, 8, 0x80, 0];
    let data = size / 4 * 3 - (4 << 20);
    packets.extend_from_slice(&[0xd2, 0xff]);
    packets.extend_from_slice(&u32::try_from(data).unwrap().to_be_bytes());
    packets.push(1);
    packets.resize(packets.len() + data - 1, 7);
    [&b"-----BEGIN PGP MESSAGE-----\r\n\r\n"[..], &base64_lines(&packets), b"-----END PGP MESSAGE-----\r\n"].concat()
}

/// An Encrypted message of about `size` bytes: S/MIME's enveloped data, PGP/MIME, or OpenPGP in
/// the text. Nothing here reads what is inside.
fn encrypted(kind: &str, size: usize) -> Vec<u8> {
    match kind {
        "smime" => {
            let mut inner = vec![0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x03];
            inner.extend_from_slice(&tlv(0xa0, &tlv(0x30, &tlv(0x04, &vec![7u8; size / 4 * 3 - (4 << 20)]))));
            let mut out = format!(
                "{HEAD}Content-Type: application/pkcs7-mime; smime-type=enveloped-data; name=smime.p7m\r\nContent-Transfer-Encoding: base64\r\n\r\n"
            )
            .into_bytes();
            out.extend_from_slice(&base64_lines(&tlv(0x30, &inner)));
            out
        }
        "pgp" => {
            let mut out = format!("{HEAD}Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=e\r\n\r\n--e\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n--e\r\nContent-Type: application/octet-stream; name=\"encrypted.asc\"\r\n\r\n").into_bytes();
            out.extend_from_slice(&pgp_message(size));
            out.extend_from_slice(b"--e--\r\n");
            out
        }
        _ => {
            let mut out = format!("{HEAD}Content-Type: text/plain\r\n\r\n").into_bytes();
            out.extend_from_slice(&pgp_message(size));
            out
        }
    }
}

// ---- the mailbox ----

/// A mailbox kept in `dir`, of an Exchange server account whose Inbox has one message, of which
/// only the headers are here.
fn session(dir: &Temp) -> (Session, Id, Id) {
    let mut mb = Mailbox::with_local_account("Avery", "avery@example.org");
    mb.accounts[0].kind = AccountKind::Exchange;
    let (account, folder) = (mb.accounts[0].id, mb.inbox().unwrap());
    let server = ServerMessage { id: "AAkA1".into(), folder: "F".into(), ..Default::default() };
    let id = mb.add_message(Message { folder, unfetched: true, server: Some(server), ..Default::default() }).unwrap();
    let mut s = Session::new(mb);
    s.clock.now = Some(NOW);
    s.run("file.save", &json!({"path": dir.0.join("mailbox.mailcraft")})).unwrap();
    (s, account, id)
}

fn download(s: &mut Session, account: Id, mime: &[u8]) {
    assert!(graph_down::take_fetched(&mut s.mailbox, &mut Default::default(), account, "AAkA1", mime));
}

/// The mailbox saved, let go of, and opened again from its file.
fn reopened(mut s: Session, dir: &Temp) -> Session {
    s.run("file.save", &json!({})).unwrap();
    drop(s);
    let mut s = Session::new(Mailbox::with_local_account("", ""));
    s.clock.now = Some(NOW);
    s.run("file.open", &json!({"path": dir.0.join("mailbox.mailcraft")})).unwrap();
    s
}

fn checked(s: &mut Session, id: Id, ada: &Signer) -> (Verdict, Option<Why>) {
    s.set_trust_anchors([&ada.root]);
    let d = s.digital_signature(id).expect("a result");
    (d.verdict, d.why)
}

fn signed_message_is_kept_and_checked(name: &str, size: usize) {
    let _one = one_at_a_time();
    let (dir, ada) = (Temp::new(name), ada());
    let (mut s, account, id) = session(&dir);
    let mime = signed(&ada, size);
    download(&mut s, account, &mime);
    assert_eq!(checked(&mut s, id, &ada), (Verdict::Verified, None));
    let mut s = reopened(s, &dir);
    assert_eq!(checked(&mut s, id, &ada), (Verdict::Verified, None));
    assert!(*s.content(id, Part::Original).unwrap() == mime, "the bytes it came as");
}

#[test]
fn a_large_signed_message_is_checked_now_and_after_the_mailbox_is_opened_again() {
    signed_message_is_kept_and_checked("signed", LARGE);
}

#[test]
fn the_largest_signed_message_an_exchange_server_gives_is_checked() {
    signed_message_is_kept_and_checked("signed-largest", LARGEST);
}

/// An opaque `smime.p7m` is its text only once it is read: with nothing inside it read it is a
/// message with no words.
#[test]
fn a_large_opaque_signed_message_shows_its_text_and_is_checked() {
    let _one = one_at_a_time();
    let (dir, ada) = (Temp::new("opaque"), ada());
    let (mut s, account, id) = session(&dir);
    // (More than 64 MB in the part itself.)
    download(&mut s, account, &opaque(&ada, 100 << 20));
    let m = s.mailbox.message(id).unwrap();
    assert!(m.body.html.as_deref().is_some_and(|html| html.contains("The survey is attached.")), "{:?}", m.body);
    assert!(m.attachments.iter().any(|a| a.name == "survey.bin"));
    assert_eq!(checked(&mut s, id, &ada), (Verdict::Verified, None));
    let mut s = reopened(s, &dir);
    assert_eq!(checked(&mut s, id, &ada), (Verdict::Verified, None));
}

fn encrypted_message_is_kept_and_opened(kind: &str, format: SignatureFormat, size: usize) {
    let _one = one_at_a_time();
    let dir = Temp::new(kind);
    let (mut s, account, id) = session(&dir);
    download(&mut s, account, &encrypted(kind, size));
    assert_eq!(s.decryption(id), Decryption::Waiting(format), "{kind}");
    let mut s = reopened(s, &dir);
    assert_eq!(s.decryption(id), Decryption::Waiting(format), "{kind}, opened again");
    let job = s.begin_decrypt(id).unwrap();
    assert!(job.original.len() > size / 10 * 9);
    // What it opens to is about as large as it is.
    let data = zeroize::Zeroizing::new([&b"MIME-Version: 1.0\r\n"[..], &entity(size / 4 * 3)].concat());
    s.finish_decrypt(id, job.token, Ok(Plain { data, inline: false, signatures: Vec::new(), authenticated: true }));
    assert_eq!(s.decryption(id), Decryption::Opened(format), "{kind}");
    assert!(s.decrypted_message(id).unwrap().attachments.iter().any(|a| a.name == "survey.bin"));
}

#[test]
fn a_large_smime_encrypted_message_is_opened_now_and_after_the_mailbox_is_opened_again() {
    encrypted_message_is_kept_and_opened("smime", SignatureFormat::Smime, LARGE);
}

#[test]
fn the_largest_pgp_mime_encrypted_message_an_exchange_server_gives_is_opened() {
    encrypted_message_is_kept_and_opened("pgp", SignatureFormat::OpenPgp, LARGEST);
}

#[test]
fn a_large_encrypted_text_is_opened() {
    encrypted_message_is_kept_and_opened("inline", SignatureFormat::OpenPgp, LARGE);
}

/// An OpenPGP packet of `tag` holding `body` (RFC 9580 section 4.2).
fn packet(tag: u8, body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len()).unwrap().to_be_bytes();
    [&[0xc0 | tag, 0xff][..], &len, body].concat()
}

/// What `data`, compressed inside an Encrypted message, opens to, and how many bytes it was
/// compressed to: read as the host reads what it decrypted.
fn compressed(data: &[u8], inline: bool) -> (Plain, usize) {
    use std::io::Write;
    // (Literal data: binary, no file name, no date. ZIP: 1, and raw DEFLATE.)
    let literal = packet(11, &[&[b'b', 0, 0, 0, 0, 0][..], data].concat());
    let mut deflate = flate2::write::DeflateEncoder::new(vec![1u8], flate2::Compression::best());
    deflate.write_all(&literal).unwrap();
    let small = packet(8, &deflate.finish().unwrap());
    let opened = mailcraft_openpgp::read_opened(&small).unwrap();
    assert!(opened.data.as_slice() == data);
    (Plain { data: opened.data, inline, signatures: opened.signatures, authenticated: true }, small.len())
}

/// What a small message opening to `plain` ends as.
fn opened_small(kind: &str, plain: Plain) -> (Session, Id) {
    let dir = Temp::new(kind);
    let (mut s, account, id) = session(&dir);
    download(&mut s, account, &encrypted(kind, 6 << 20));
    let token = s.begin_decrypt(id).unwrap().token;
    s.finish_decrypt(id, token, Ok(plain));
    (s, id)
}

/// A few hundred kilobytes that open to a hundred megabytes of text, which anyone who has the
/// owner's public key can send, are refused as too large, however the text comes; nothing of it is
/// kept.
#[test]
fn a_small_message_that_opens_to_a_very_large_text_is_refused() {
    let _one = one_at_a_time();
    let words = b"All work and no play makes Jack a dull boy.\r\n".repeat((100 << 20) / 45);
    let half = words.get(..words.len() / 2).unwrap();
    let part = |kind: &str, text: &[u8]| [format!("--b\r\nContent-Type: text/{kind}\r\n\r\n").as_bytes(), text, b"\r\n"].concat();
    let mixed = |parts: &[Vec<u8>]| [&b"Content-Type: multipart/mixed; boundary=b\r\n\r\n"[..], &parts.concat(), b"--b--\r\n"].concat();
    let cases = [
        ("inline", words.clone()),
        ("pgp", [&b"Content-Type: text/plain\r\n\r\n"[..], &words].concat()),
        ("pgp", [&b"Content-Type: text/html\r\n\r\n"[..], &words].concat()),
        ("pgp", mixed(&[part("plain", half), part("html", half)])),
    ];
    for (kind, data) in cases {
        let (plain, size) = compressed(&data, kind == "inline");
        assert!(size < 1 << 20, "{size}");
        let (mut s, id) = opened_small(kind, plain);
        assert_eq!(s.decryption(id), Decryption::Failed(SignatureFormat::OpenPgp, Failure::TooLarge), "{kind}");
        assert!(s.decrypted_message(id).is_none());
    }
}

/// The same size in a file is opened, and so is as much text as the reading pane shows: HTML with
/// pictures written into it.
#[test]
fn a_small_message_that_opens_to_a_large_file_or_a_long_text_is_opened() {
    let _one = one_at_a_time();
    let (plain, size) = compressed(&entity(100 << 20), false);
    assert!(size < 1 << 20, "{size}");
    let (s, id) = opened_small("pgp", plain);
    assert!(s.decrypted_message(id).unwrap().attachments.iter().any(|a| a.name == "survey.bin"));

    let picture = [&b"Content-Type: text/html\r\n\r\n<p>The site.</p><img src=\"data:image/png;base64,"[..], &vec![b'Q'; 50 << 20], b"\">"].concat();
    let (s, id) = opened_small("pgp", compressed(&picture, false).0);
    assert!(s.decrypted_message(id).unwrap().body.html.as_deref().is_some_and(|html| html.len() > 50 << 20));
}

/// One an earlier build read: its parts are here, and the bytes it came as were over the cap
/// that build kept, with or without Check again asked there (which wrote that its server had
/// none). Check again downloads them once, and it is checked.
#[test]
fn a_large_message_an_earlier_build_left_without_its_bytes_is_recovered_by_check_again() {
    let _one = one_at_a_time();
    let (dir, ada) = (Temp::new("earlier"), ada());
    let (mut s, account, id) = session(&dir);
    let mime = signed(&ada, LARGE);
    download(&mut s, account, &mime);
    let mut value = serde_json::to_value(s.mailbox.message(id).unwrap()).unwrap();
    let object = value.as_object_mut().unwrap();
    object.remove("original");
    object.insert("originalAsked".into(), json!(true));
    *s.mailbox.message_mut(id).unwrap() = serde_json::from_value(value).unwrap();
    // The signature isn't passed over in silence, though the message shows HTML.
    assert_eq!(checked(&mut s, id, &ada), (Verdict::Unchecked, Some(Why::NoOriginal)));
    s.run("mail.checkAgain", &json!({"id": id})).unwrap();
    download(&mut s, account, &mime);
    assert_eq!(checked(&mut s, id, &ada), (Verdict::Verified, None));
    assert!(s.run("mail.checkAgain", &json!({"id": id})).is_err());
}
