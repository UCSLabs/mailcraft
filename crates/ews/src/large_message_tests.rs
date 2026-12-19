// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message with large attachments, fetched whole: `GetItem` carries the whole message in base64
//! in one answer, so a message of 12 MB or so already makes an answer past the 16 MiB any other
//! answer is read at. The whole message's answer is read up to [`http::MAX_RESPONSE_LIMIT`], and
//! one past even that is said to be too large, not merely refused.

use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use mailcraft_model::sync::EwsFetchRequest;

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
fn a_message_past_the_largest_answer_is_said_to_be_too_large_and_the_rest_is_fetched() {
    for caps in [true, false] {
        let standin = StandIn::new();
        // Whether the transport stops reading, or the answer comes whole and is judged after.
        standin.state().transport_caps_bodies = caps;
        // 25 MB of message is over 33 MB of base64: past the most any answer may weigh.
        let huge = deliver_of(&standin, "Every photo of the year", 25 * 1024 * 1024);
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
    // Any other request is read at the usual limit.
    let other = client().request(&crate::GetFolder::new(&[DistinguishedFolder::Inbox]).element()).unwrap();
    assert_eq!(other.max_response_bytes(), http::RESPONSE_LIMIT);
}

#[test]
fn a_mime_content_of_the_largest_answer_is_read_and_one_past_it_is_cut() {
    let under = format!("<a><MimeContent>{}</MimeContent></a>", "x".repeat(20 * 1024 * 1024));
    assert_eq!(xml::parse(under.as_bytes()).unwrap().children[0].text.len(), 20 * 1024 * 1024);
    // (The text of an answer is never longer than the answer: the two limits are one.)
    assert_eq!(xml::MAX_MIME_TEXT, http::MAX_RESPONSE_LIMIT);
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
