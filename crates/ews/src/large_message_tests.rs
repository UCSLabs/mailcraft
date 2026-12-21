// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message with large attachments, fetched whole: `GetItem` carries the whole message in base64
//! in one answer, so a message of 12 MB or so already makes an answer past the 16 MiB any other
//! answer is read at. The whole message's answer is read up to [`http::MAX_RESPONSE_LIMIT`], the
//! base64 of a message of [`MAX_EWS_MESSAGE`] (50 MiB), decoded as it is read rather than kept as
//! text; a larger message is said to be too large, not merely refused.

use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use mailcraft_model::sync::{EwsFetchRequest, MAX_EWS_MESSAGE};

use crate::standin::{AUTHORIZATION, StandIn, block_on};
use crate::*;

const URL: &str = "https://mail.example.org/EWS/Exchange.asmx";

fn client() -> Client {
    Client::new(URL, Secret::new(AUTHORIZATION)).unwrap()
}

/// A message in the Inbox whose whole MIME is `octets` long (a photo's worth of `A`s in its
/// body), its id.
fn deliver_of(standin: &StandIn, subject: &str, octets: usize) -> String {
    let mut s = standin.state();
    let id = s.deliver("inbox", subject, false);
    let item = s.items.iter_mut().find(|item| item.id == id).unwrap();
    let head = format!("From: Zoe Park <zoe@example.org>\r\nTo: Ada <ada@example.org>\r\nSubject: {subject}\r\n\r\n");
    let mut mime = head.into_bytes();
    mime.resize(octets, b'A');
    item.mime = mime;
    id
}

/// A message in the Inbox with a file attached whose base64 runs to `lines` lines of 76
/// characters: its id and its MIME.
fn deliver_with_file(standin: &StandIn, subject: &str, lines: usize) -> (String, Vec<u8>) {
    let mut s = standin.state();
    let id = s.deliver("inbox", subject, false);
    let item = s.items.iter_mut().find(|item| item.id == id).unwrap();
    let mut mime = format!(
        "From: Zoe Park <zoe@example.org>\r\nTo: Ada <ada@example.org>\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: text/plain\r\n\r\nThe photos.\r\n--b1\r\n\
         Content-Type: application/zip; name=\"photos.zip\"\r\nContent-Transfer-Encoding: base64\r\n\r\n"
    )
    .into_bytes();
    // (Every line a different one: what comes down is the message, byte for byte, not a pattern.)
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    mime.reserve(lines * 78 + 16);
    for n in 0..lines {
        mime.extend((0..76).map(|k| alphabet[(n * 7 + k * 13) % 64]));
        mime.extend_from_slice(b"\r\n");
    }
    mime.extend_from_slice(b"--b1--\r\n");
    item.mime = mime.clone();
    (id, mime)
}

fn fetch(ids: &[String]) -> EwsFetchRequest {
    EwsFetchRequest { email: "ada@example.org".into(), url: URL.into(), ids: ids.to_vec(), ..Default::default() }
}

/// The stand-in, remembering the most of an answer each request allowed, by operation.
struct Limits<'a>(&'a StandIn, Mutex<Vec<(String, usize)>>);

impl HttpExchange for Limits<'_> {
    fn exchange(&self, request: &HttpRequest) -> impl std::future::Future<Output = Result<HttpResponse, TransportError>> {
        let body = String::from_utf8_lossy(request.body());
        let operation = if body.contains("IncludeMimeContent>true") { "whole" } else { "other" };
        self.1.lock().unwrap().push((operation.to_owned(), request.max_response_bytes()));
        std::future::ready(block_on(self.0.exchange(request)).unwrap())
    }
}

#[test]
fn a_message_whose_answer_passes_sixteen_mebibytes_is_fetched_whole() {
    let standin = StandIn::new();
    // (As the real transport does: an answer heavier than the request allows never arrives.)
    standin.state().transport_caps_bodies = true;
    // 13 MB of message is over 17 MB of base64: past the 16 MiB of any other answer.
    let photos = deliver_of(&standin, "Holiday photos", 13 * 1024 * 1024);
    let small = deliver_of(&standin, "Kickoff", 1_000);
    let got =
        block_on(fetch_messages(&client(), &standin, &fetch(&[photos.clone(), small.clone()]), &AtomicBool::new(false), &mut |_| true)).unwrap();
    assert!(got.failed.is_empty() && got.too_large.is_empty() && got.errors.is_empty(), "{:?} {:?}", got.failed, got.errors);
    assert_eq!(got.fetched.iter().map(|f| f.id.clone()).collect::<Vec<_>>(), [photos, small]);
    assert_eq!(got.fetched[0].mime.len(), 13 * 1024 * 1024);
}

#[test]
fn a_message_of_forty_mebibytes_comes_down_whole_with_its_attachment() {
    let standin = StandIn::new();
    standin.state().transport_caps_bodies = true;
    // Over 53 MiB of base64: past the 32 MiB a whole message's answer was read at before.
    let (photos, mime) = deliver_with_file(&standin, "Holiday photos", (40 << 20) / 78);
    assert!(mime.len() > 39 << 20);
    let got = block_on(fetch_messages(&client(), &standin, &fetch(std::slice::from_ref(&photos)), &AtomicBool::new(false), &mut |_| true)).unwrap();
    assert!(got.failed.is_empty() && got.too_large.is_empty() && got.errors.is_empty(), "{:?} {:?}", got.failed, got.errors);
    assert_eq!(got.fetched.len(), 1);
    assert!(got.fetched[0].id == photos && got.fetched[0].mime == mime, "not the message, byte for byte");
    // (Held at what it is, not at the room its base64 was given.)
    assert!(got.fetched[0].mime.capacity() < mime.len() + (1 << 20));
}

#[test]
fn a_message_of_the_largest_size_comes_down_and_one_byte_more_is_too_large() {
    let standin = StandIn::new();
    standin.state().transport_caps_bodies = true;
    let largest = deliver_of(&standin, "Every photo of the year", MAX_EWS_MESSAGE);
    let over = deliver_of(&standin, "Every photo of the year and one", MAX_EWS_MESSAGE + 1);
    // (Its answer is within what is read: what it decodes to is what is too large.)
    assert!((MAX_EWS_MESSAGE + 1).div_ceil(3) * 4 < http::MAX_RESPONSE_LIMIT);
    let got =
        block_on(fetch_messages(&client(), &standin, &fetch(&[largest.clone(), over.clone()]), &AtomicBool::new(false), &mut |_| true)).unwrap();
    assert_eq!(got.fetched.iter().map(|f| (f.id.clone(), f.mime.len())).collect::<Vec<_>>(), [(largest, MAX_EWS_MESSAGE)]);
    // (Not asked for: the batch held all it may. The next fetch asks for it on its own.)
    assert!(got.too_large.is_empty() && got.failed.is_empty(), "{:?}", got.failed);
    let got = block_on(fetch_messages(&client(), &standin, &fetch(std::slice::from_ref(&over)), &AtomicBool::new(false), &mut |_| true)).unwrap();
    assert_eq!((got.too_large.clone(), got.failed.clone()), (vec![over.clone()], vec![over]));
    assert!(got.fetched.is_empty() && got.errors.is_empty() && !got.offline, "{:?}", got.errors);
}

#[test]
fn a_fetch_stops_asking_once_one_more_message_of_the_largest_size_would_pass_what_it_holds() {
    let standin = StandIn::new();
    let first = deliver_of(&standin, "Holiday photos", 20 << 20);
    let second = deliver_of(&standin, "More photos", 1_000);
    let got = block_on(fetch_messages(&client(), &standin, &fetch(&[first.clone(), second]), &AtomicBool::new(false), &mut |_| true)).unwrap();
    // 20 MiB held and 50 MiB more could pass the 64 MiB a fetch holds: the second waits, in no list.
    assert_eq!(got.fetched.iter().map(|f| f.id.clone()).collect::<Vec<_>>(), [first]);
    assert!(got.failed.is_empty() && got.missing.is_empty() && got.too_large.is_empty());
}

#[test]
fn a_message_past_the_largest_answer_is_said_to_be_too_large_and_the_rest_is_fetched() {
    for caps in [true, false] {
        let standin = StandIn::new();
        // Whether the transport stops reading, or the answer comes whole and is judged after.
        standin.state().transport_caps_bodies = caps;
        // 60 MiB of message is 80 MiB of base64: past the most any answer may weigh.
        let huge = deliver_of(&standin, "Every photo of the year", 60 << 20);
        let small = deliver_of(&standin, "Kickoff", 1_000);
        let got =
            block_on(fetch_messages(&client(), &standin, &fetch(&[huge.clone(), small.clone()]), &AtomicBool::new(false), &mut |_| true)).unwrap();
        assert_eq!(got.too_large, std::slice::from_ref(&huge), "caps {caps}");
        assert_eq!(got.failed, [huge], "caps {caps}: too large is one of those it wouldn't give");
        assert_eq!(got.fetched.iter().map(|f| f.id.clone()).collect::<Vec<_>>(), [small]);
        assert!(!got.offline && got.errors.is_empty(), "{:?}", got.errors);
    }
}

#[test]
fn only_the_whole_message_is_read_past_sixteen_mebibytes() {
    let standin = StandIn::new();
    let id = deliver_of(&standin, "Kickoff", 1_000);
    let limits = Limits(&standin, Mutex::new(Vec::new()));
    let got = block_on(fetch_messages(&client(), &limits, &fetch(&[id]), &AtomicBool::new(false), &mut |_| true)).unwrap();
    assert_eq!(got.fetched.len(), 1);
    assert_eq!(*limits.1.lock().unwrap(), [("whole".to_owned(), http::MAX_RESPONSE_LIMIT)]);
    // Any other request is read at the usual limit, and given the usual time.
    let other = client().request(&crate::GetFolder::new(&[DistinguishedFolder::Inbox]).element()).unwrap();
    assert_eq!(other.max_response_bytes(), http::RESPONSE_LIMIT);
    assert!(!other.carries_whole_message());
    assert!(other.with_larger_response_limit(usize::MAX).carries_whole_message());
    // The largest message's base64 fits in the answer, with room for the envelope around it.
    assert!(MAX_EWS_MESSAGE.div_ceil(3) * 4 + (64 << 10) <= http::MAX_RESPONSE_LIMIT);
}

#[test]
fn a_mime_content_is_decoded_as_it_is_read_and_its_base64_never_kept() {
    // 20 MiB of base64, 15 MiB of message.
    let base64 = "QUJD".repeat(5 << 20);
    let answer = format!("<a><MimeContent>{base64}</MimeContent></a>");
    let (tree, cost) = xml::parse_with_cost(answer.as_bytes()).unwrap();
    let content = &tree.children[0];
    assert_eq!((content.text.len(), content.content.len()), (0, 15 << 20));
    assert!(content.content.chunks(3).all(|abc| abc == b"ABC"));
    // What reading it cost is what it decoded to, with no copy of its text beside it.
    assert!(cost < (15 << 20) + (1 << 20), "{cost} for 15 MiB");
    // One that decodes to more than a message is downloaded at is cut, and said to be cut for
    // its length.
    let over = format!("<a><MimeContent>{}</MimeContent></a>", "QUJD".repeat(MAX_EWS_MESSAGE / 3 + 1));
    let cut = &xml::parse(over.as_bytes()).unwrap().children[0];
    assert!(cut.content.is_empty() && cut.text_cut && cut.text_too_long);
    assert_eq!(xml::MAX_MIME_BYTES, MAX_EWS_MESSAGE);
}

#[test]
fn a_mime_content_that_is_not_base64_is_broken_and_not_too_large() {
    for text in ["QUJD!UJD", "QUJD====", "QU=JD", "QUJD*"] {
        let answer = format!("<a><MimeContent>{text}</MimeContent></a>");
        let Ok(tree) = xml::parse(answer.as_bytes()) else { continue };
        let node = &tree.children[0];
        assert!(node.content.is_empty() && node.text_cut && !node.text_too_long, "{text:?}");
    }
    // Pieces it comes in (a character reference between them) are one text.
    let tree = xml::parse(b"<a><MimeContent>QU&#74;D</MimeContent></a>").unwrap();
    assert_eq!(tree.children[0].content.as_slice(), b"ABC");
}

/// The stand-in, its answers to a whole message's `GetItem` changed by `change` on the way.
struct Changed<'a, F: Fn(String) -> String>(&'a StandIn, F);

impl<F: Fn(String) -> String> HttpExchange for Changed<'_, F> {
    fn exchange(&self, request: &HttpRequest) -> impl std::future::Future<Output = Result<HttpResponse, TransportError>> {
        let answer = block_on(self.0.exchange(request)).unwrap().map(|response| {
            let body = String::from_utf8(response.body().to_vec()).unwrap();
            if body.contains("MimeContent") { HttpResponse::new(response.status(), (self.1)(body).into_bytes()) } else { response }
        });
        std::future::ready(answer)
    }
}

const MIME_OPEN: &str = "<t:MimeContent CharacterSet=\"UTF-8\">";

#[test]
fn a_small_message_whose_answer_is_broken_is_refused_but_not_said_to_be_too_large() {
    let standin = StandIn::new();
    let id = deliver_of(&standin, "Kickoff", 1_000);
    // A reference to who knows what in its base64: the reader can't take its text, which is no
    // matter of its size.
    let broken = Changed(&standin, |body: String| body.replacen(MIME_OPEN, &format!("{MIME_OPEN}&bogus;"), 1));
    let got = block_on(fetch_messages(&client(), &broken, &fetch(std::slice::from_ref(&id)), &AtomicBool::new(false), &mut |_| true)).unwrap();
    assert_eq!(got.failed, [id]);
    assert!(got.too_large.is_empty() && got.fetched.is_empty(), "{:?}", got.too_large);
    // The reader tells the two apart: a text cut for its length is too long, one with a reference
    // in it is not, whatever its length after that.
    let cut = |text: &str| {
        let node = xml::parse(format!("<a><b>{text}</b></a>").as_bytes()).unwrap().children[0].clone();
        (node.text_cut, node.text_too_long)
    };
    assert_eq!(cut("x&bogus;y"), (true, false));
    assert_eq!(cut(&"x".repeat(xml::MAX_TEXT + 1)), (true, true));
    assert_eq!(cut(&format!("&bogus;{}", "x".repeat(xml::MAX_TEXT + 1))), (true, false));
    assert_eq!(cut("x"), (false, false));
}

#[test]
fn a_message_padded_with_white_space_holds_no_more_than_it_decoded_to() {
    let standin = StandIn::new();
    let id = deliver_of(&standin, "Kickoff", 1_000);
    // Base64 may have white space between its groups: 4 MiB of it decodes to nothing, and the
    // room the decoder asked for by the text's length is not kept with the message.
    let padded = Changed(&standin, |body: String| body.replacen(MIME_OPEN, &format!("{MIME_OPEN}{}", " ".repeat(4 << 20)), 1));
    let got = block_on(fetch_messages(&client(), &padded, &fetch(std::slice::from_ref(&id)), &AtomicBool::new(false), &mut |_| true)).unwrap();
    let mime = &got.fetched[0].mime;
    assert_eq!(mime.len(), 1_000);
    assert!(mime.capacity() < 2 * mime.len(), "{} kept for {} octets", mime.capacity(), mime.len());
}
