// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message with large attachments, fetched whole: `GetItem` carries the whole message in base64
//! in one answer, so a message of 12 MB or so already makes an answer past the 16 MiB any other
//! answer is read at. The whole message's answer is read up to [`http::MAX_RESPONSE_LIMIT`], the
//! base64 of a message of [`MAX_EWS_MESSAGE`] (150 MiB, Exchange Online's own limit), decoded as it
//! is read rather than kept as text; a larger message is said to be too large, not merely refused.
//!
//! The large messages are made here as the test runs, and let go of as soon as they are done
//! with: the heaviest test holds about 560 MiB at its peak.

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
fn deliver_with_file(standin: &StandIn, subject: &str, lines: usize) -> (String, usize, u64) {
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
    let (len, sum) = (mime.len(), checksum(&mime));
    item.mime = mime;
    (id, len, sum)
}

/// FNV-1a of `bytes`: what a message came down as is compared by it, rather than by a second copy
/// of it held for the comparison.
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, b| (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

/// The stand-in lets go of message `id`.
fn forget(standin: &StandIn, id: &str) {
    standin.state().items.retain(|item| item.id != id);
}

fn fetch(ids: &[String]) -> EwsFetchRequest {
    EwsFetchRequest { email: "ada@example.org".into(), url: URL.into(), ids: ids.to_vec(), ..Default::default() }
}

/// [`fetch`] with the size the server listed each at.
fn fetch_listed(ids: &[(String, u64)]) -> EwsFetchRequest {
    EwsFetchRequest { sizes: ids.iter().map(|(_, size)| *size).collect(), ..fetch(&ids.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>()) }
}

fn fetched<E: HttpExchange>(exchange: &E, request: &EwsFetchRequest) -> mailcraft_model::sync::GraphFetchResult {
    block_on(fetch_messages(&client(), exchange, request, &AtomicBool::new(false), &mut |_| true)).unwrap()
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
    let got = fetched(&standin, &fetch_listed(&[(photos.clone(), 10 << 20), (small.clone(), 1_000)]));
    assert!(got.failed.is_empty() && got.too_large.is_empty() && got.errors.is_empty(), "{:?} {:?}", got.failed, got.errors);
    assert_eq!(got.fetched.iter().map(|f| f.id.clone()).collect::<Vec<_>>(), [photos, small]);
    assert_eq!(got.fetched[0].mime.len(), 13 * 1024 * 1024);
}

#[test]
fn a_message_of_about_140_mebibytes_comes_down_whole_with_its_attachment() {
    let standin = StandIn::new();
    standin.state().transport_caps_bodies = true;
    // Some 187 MiB of base64: past the 32 MiB the answer was read at before, and Graph's 160 MiB.
    let (photos, len, sum) = deliver_with_file(&standin, "Holiday photos", (140 << 20) / 78);
    assert!(len > 139 << 20);
    let got = fetched(&standin, &fetch(std::slice::from_ref(&photos)));
    forget(&standin, &photos);
    assert!(got.failed.is_empty() && got.too_large.is_empty() && got.errors.is_empty(), "{:?} {:?}", got.failed, got.errors);
    assert_eq!(got.fetched.len(), 1);
    let mime = &got.fetched[0].mime;
    assert!(got.fetched[0].id == photos && mime.len() == len && checksum(mime) == sum, "not the message, byte for byte");
    // (Held at what it is, not at the room its base64 was given.)
    assert!(mime.capacity() < len + (1 << 20));
}

#[test]
fn a_message_of_the_largest_size_comes_down_and_one_byte_more_is_too_large() {
    let standin = StandIn::new();
    standin.state().transport_caps_bodies = true;
    let largest = deliver_of(&standin, "Every photo of the year", MAX_EWS_MESSAGE);
    let got = fetched(&standin, &fetch(std::slice::from_ref(&largest)));
    forget(&standin, &largest);
    assert_eq!(got.fetched.iter().map(|f| (f.id.clone(), f.mime.len())).collect::<Vec<_>>(), [(largest, MAX_EWS_MESSAGE)]);
    drop(got);
    // One byte more: its answer is within what is read, and what it decodes to is too large.
    assert!((MAX_EWS_MESSAGE + 1).div_ceil(3) * 4 < http::MAX_RESPONSE_LIMIT);
    let over = deliver_of(&standin, "Every photo of the year and one", MAX_EWS_MESSAGE + 1);
    let small = deliver_of(&standin, "Kickoff", 1_000);
    let got = fetched(&standin, &fetch(&[over.clone(), small.clone()]));
    assert_eq!((got.too_large.clone(), got.failed.clone()), (vec![over.clone()], vec![over]));
    // (The one after it is still asked for: nothing of the one too large is held.)
    assert_eq!(got.fetched.iter().map(|f| f.id.clone()).collect::<Vec<_>>(), [small]);
    assert!(got.errors.is_empty() && !got.offline, "{:?}", got.errors);
}

/// The stand-in, but an answer to a whole message's `GetItem` of `huge` passes the limit on the
/// way, as the transport says of an answer heavier than the request allows.
struct Heavy<'a>(&'a StandIn, String);

impl HttpExchange for Heavy<'_> {
    fn exchange(&self, request: &HttpRequest) -> impl std::future::Future<Output = Result<HttpResponse, TransportError>> {
        let body = String::from_utf8_lossy(request.body());
        let heavy = body.contains("IncludeMimeContent>true") && body.contains(&self.1);
        std::future::ready(if heavy { Err(TransportError::BodyTooLarge) } else { block_on(self.0.exchange(request)).unwrap() })
    }
}

#[test]
fn a_message_past_the_largest_answer_is_said_to_be_too_large_and_the_rest_is_fetched() {
    let standin = StandIn::new();
    let huge = deliver_of(&standin, "Every photo of the year", 1_000);
    let small = deliver_of(&standin, "Kickoff", 1_000);
    let got = fetched(&Heavy(&standin, huge.clone()), &fetch(&[huge.clone(), small.clone()]));
    assert_eq!(got.too_large, std::slice::from_ref(&huge));
    assert_eq!(got.failed, [huge], "too large is one of those it wouldn't give");
    assert_eq!(got.fetched.iter().map(|f| f.id.clone()).collect::<Vec<_>>(), [small]);
    assert!(!got.offline && got.errors.is_empty(), "{:?}", got.errors);
    // An answer that came whole and is past the limit is judged too large all the same.
    let past = HttpResponse::new(200, vec![b' '; 1_001]);
    assert!(matches!(crate::reply::Reply::judge(&past, 1_000), Err(Error::TooLarge)));
}

#[test]
fn a_fetch_asks_for_as_many_as_it_may_hold_by_the_sizes_listed() {
    let standin = StandIn::new();
    let first = deliver_of(&standin, "Holiday photos", 20 << 20);
    let second = deliver_of(&standin, "Kickoff", 1_000);
    let third = deliver_of(&standin, "More photos", 1_000);
    // 20 MiB held, a kilobyte more fits; one listed at 40 MiB (as MIME, a third more) would pass the
    // 64 MiB a fetch holds: it waits for the next, in no list.
    let request = fetch_listed(&[(first.clone(), 15 << 20), (second.clone(), 1_000), (third.clone(), 40 << 20)]);
    let got = fetched(&standin, &request);
    assert_eq!(got.fetched.iter().map(|f| f.id.clone()).collect::<Vec<_>>(), [first.clone(), second.clone()]);
    assert!(got.failed.is_empty() && got.missing.is_empty() && got.too_large.is_empty());
    // One whose size wasn't listed could be the largest: nothing more is asked once anything is held.
    let got = fetched(&standin, &fetch(&[first.clone(), second]));
    assert_eq!(got.fetched.iter().map(|f| f.id.clone()).collect::<Vec<_>>(), [first]);
    // The first is always asked for, whatever it was listed at.
    let got = fetched(&standin, &fetch_listed(&[(third.clone(), 1 << 40)]));
    assert_eq!(got.fetched.iter().map(|f| f.id.clone()).collect::<Vec<_>>(), [third]);
}

#[test]
fn what_a_listed_size_may_come_to_is_a_third_more_and_never_past_the_largest() {
    let room = MAX_EWS_MESSAGE;
    assert_eq!(crate::run::listed_room(0, room), room, "not listed: the largest");
    assert_eq!(crate::run::listed_room(3 << 20, room), (4 << 20) + (64 << 10));
    assert_eq!(crate::run::listed_room(u64::MAX, room), room);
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
    // One that decodes to more than a message is downloaded at is cut, and said to be cut for its
    // length: here at 3 MiB (the largest size is the end-to-end tests').
    let at = |groups: usize| format!("<a><MimeContent>{}</MimeContent></a>", "QUJD".repeat(groups));
    let whole = xml::parse_within(at(1 << 20).as_bytes(), 3 << 20).unwrap().0.children[0].clone();
    assert_eq!(whole.content.len(), 3 << 20);
    let cut = &xml::parse_within(at((1 << 20) + 1).as_bytes(), 3 << 20).unwrap().0.children[0];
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

/// #3003 review: a message larger than its server listed it at isn't read beside the messages the
/// batch already holds: its answer has the room that is left, and it is left for the next fetch,
/// where it comes first and has the whole room.
#[test]
fn a_message_listed_smaller_than_it_is_waits_for_a_fetch_of_its_own() {
    let standin = StandIn::new();
    standin.state().transport_caps_bodies = true;
    let small = deliver_of(&standin, "Kickoff", 40 << 20);
    let large = deliver_of(&standin, "Holiday photos", 60 << 20);
    let last = deliver_of(&standin, "Minutes", 1_000);
    let limits = Limits(&standin, Mutex::default());
    let got = fetched(&limits, &fetch_listed(&[(small.clone(), 30 << 20), (large.clone(), 1_000), (last.clone(), 1_000)]));
    assert_eq!(got.fetched.iter().map(|f| f.id.clone()).collect::<Vec<_>>(), [small]);
    assert!(got.failed.is_empty() && got.too_large.is_empty() && got.missing.is_empty() && got.errors.is_empty(), "{:?}", got.errors);
    let asked: Vec<usize> = limits.1.lock().unwrap().iter().map(|(_, limit)| *limit).collect();
    // (24 MiB are left of the batch's 64: base64 makes them 34 or so.)
    assert!(asked.len() == 2 && asked[0] == http::MAX_RESPONSE_LIMIT && asked[1] < 36 << 20, "{asked:?}");
    drop(got);
    let got = fetched(&standin, &fetch_listed(&[(large.clone(), 1_000), (last.clone(), 1_000)]));
    assert_eq!(got.fetched.iter().map(|f| (f.id.clone(), f.mime.len())).collect::<Vec<_>>(), [(large, 60 << 20), (last, 1_000)]);
}

/// #3003 review: base64 comes in lines, by any of the ways XML has to write a line's end, or in
/// pieces of any size: it is the same message.
#[test]
fn base64_in_lines_or_in_small_pieces_is_the_same_message() {
    let lines = 20_000;
    let line = "QUJD".repeat(19);
    let message = "ABC".repeat(19 * lines);
    for end in ["\r\n", "\n", "\r", "&#xD;\n", "&#13;&#10;", " ", "<!-- -->", "\u{1}", "\r\n\u{1}"] {
        let base64: String = (0..lines).flat_map(|_| [line.as_str(), end]).collect();
        let tree = xml::parse(format!("<a><MimeContent>{base64}</MimeContent></a>").as_bytes()).unwrap();
        let node = &tree.children[0];
        assert!(!node.text_cut && node.content.as_slice() == message.as_bytes(), "{end:?}: {} octets", node.content.len());
        assert!(node.content.capacity() < node.content.len() + 1024, "{end:?}: {} kept for {}", node.content.capacity(), node.content.len());
    }
    let sections = format!("<![CDATA[{line}\r\n]]>").repeat(lines);
    let tree = xml::parse(format!("<a><MimeContent>{sections}</MimeContent></a>").as_bytes()).unwrap();
    assert!(tree.children[0].content.as_slice() == message.as_bytes(), "in CDATA sections");
}

/// #3003 review: a message in many small pieces is given room that doubles, up to the most one may
/// be, not a little more for each piece: that would copy what is held so far again and again.
#[test]
fn a_message_in_many_pieces_is_given_room_that_doubles() {
    // The first piece has the room it needs and no more: nearly every message comes in one.
    assert_eq!(xml::room_for(0, 1_000, 10_000), 1_000);
    // What is there already is used first.
    assert_eq!(xml::room_for(1_000, 900, 10_000), 1_000);
    // Then twice as much, or what the piece needs when that is more, and never past the most.
    assert_eq!(xml::room_for(1_000, 1_003, 10_000), 2_000);
    assert_eq!(xml::room_for(1_000, 3_000, 10_000), 3_000);
    assert_eq!(xml::room_for(6_000, 6_003, 10_000), 10_000);
    assert_eq!(xml::room_for(usize::MAX, usize::MAX, 10_000), usize::MAX);
}

/// The stand-in, but there is no memory for the answer that has the message `huge` whole.
struct NoRoom<'a>(&'a StandIn, String);

impl HttpExchange for NoRoom<'_> {
    fn exchange(&self, request: &HttpRequest) -> impl std::future::Future<Output = Result<HttpResponse, TransportError>> {
        let body = String::from_utf8_lossy(request.body());
        let huge = body.contains("IncludeMimeContent>true") && body.contains(&self.1);
        std::future::ready(if huge { Err(TransportError::OutOfMemory) } else { block_on(self.0.exchange(request)).unwrap() })
    }
}

/// #3003 review: a message there wasn't the memory for is not one too large to download: it is
/// passed over, and the rest comes.
#[test]
fn a_message_there_was_no_memory_for_is_not_too_large() {
    let standin = StandIn::new();
    let huge = deliver_of(&standin, "Every photo of the year", 1_000);
    let small = deliver_of(&standin, "Kickoff", 1_000);
    let got = fetched(&NoRoom(&standin, huge.clone()), &fetch(&[huge.clone(), small.clone()]));
    assert!(got.too_large.is_empty(), "{:?}", got.too_large);
    assert_eq!(got.failed, [huge]);
    assert_eq!(got.fetched.iter().map(|f| f.id.clone()).collect::<Vec<_>>(), [small]);
    assert!(!got.offline && got.errors.is_empty(), "{:?}", got.errors);
}
