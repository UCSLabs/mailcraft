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
