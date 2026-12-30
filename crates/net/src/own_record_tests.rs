// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's record on a server's file storage: a server in memory that answers as Stalwart was
//! seen to (1.3.2). The names and passwords are invented.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use mailcraft_dav::http::{HttpRequest, HttpResponse, Method, Secret, TransportError};
use mailcraft_model::auto_correct::List;
use serde_json::{Value, json};

use super::*;

const HOST: &str = "https://mail.example.org";
const HOME: &str = "https://mail.example.org/dav/cal/ada%40example.org/";
const FILE: &str = "/dav/file/ada%40example.org/mailcraft-settings.json";
const OTHER_FILE: &str = "/dav/file/ada%40example.org/other.json";
const T: u64 = 1_797_580_800_000;

/// What the server does otherwise than it should.
#[derive(Clone, Copy, Default, PartialEq)]
enum Odd {
    #[default]
    No,
    /// It has no file storage.
    NoFiles,
    /// It says who signed in, but by another layout.
    OtherLayout,
    /// Files can be read there, not written.
    ReadOnly,
    NoRoom,
    /// Its tags are weak ones.
    Weak,
    NoTag,
    Down,
    /// 503 with `Retry-After`.
    Busy,
    Broken,
    /// It sends every write on to another address.
    Redirects,
    /// It sends a read of the file on to another host, or to the same one without TLS.
    SendsReadsTo(&'static str),
    /// It says that who signed in is at another host.
    PrincipalElsewhere,
    /// The answer to a write is lost, after it was done.
    LostWrite,
    /// Another computer writes before every write of this one.
    AlwaysChanged,
}

#[derive(Default)]
struct Server {
    files: RefCell<BTreeMap<String, (u32, Vec<u8>)>>,
    tags: Cell<u32>,
    odd: Cell<Odd>,
    /// Put there just before the next write comes in: another computer was faster.
    meanwhile: RefCell<Option<Vec<u8>>>,
    asked: RefCell<Vec<String>>,
}

impl Server {
    fn put(&self, body: &[u8]) {
        self.tags.set(self.tags.get() + 1);
        self.files.borrow_mut().insert(FILE.into(), (self.tags.get(), body.to_vec()));
    }
    fn body(&self) -> Option<Vec<u8>> {
        self.files.borrow().get(FILE).map(|(_, body)| body.clone())
    }
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body().unwrap()).unwrap()
    }
    fn writes(&self) -> usize {
        self.asked.borrow().iter().filter(|a| a.starts_with("PUT")).count()
    }
}

fn status(code: u16) -> Result<HttpResponse, TransportError> {
    Ok(HttpResponse::new(code, Vec::new()))
}

impl HttpExchange for Server {
    fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let odd = self.odd.get();
        assert!(request.url().starts_with("https://mail.example.org/"), "{}", request.url());
        let path = request.url().strip_prefix(HOST).unwrap_or("elsewhere").to_string();
        self.asked.borrow_mut().push(format!("{} {path}", request.method().as_str()));
        match odd {
            Odd::Down => return Err(TransportError::Unreachable),
            Odd::Busy => return Ok(HttpResponse::new(503, Vec::new()).with_field("retry-after", "120")),
            Odd::Broken => return status(500),
            _ => {}
        }
        if request.field("authorization") != Some(Secret::basic("ada@example.org", "pw").unwrap().expose()) {
            return Ok(HttpResponse::new(401, Vec::new()).with_field("www-authenticate", "Basic realm=\"mail\""));
        }
        match request.method() {
            Method::Propfind => {
                let known = path == "/dav/cal/ada%40example.org/" || (path == "/dav/file/ada%40example.org/" && odd != Odd::NoFiles);
                if !known {
                    return status(404);
                }
                let who = match odd {
                    Odd::OtherLayout => "/principals/ada/",
                    Odd::PrincipalElsewhere => "https://files.example.net/dav/pal/ada%40example.org/",
                    _ => "/dav/pal/ada%40example.org/",
                };
                let body = format!(
                    "<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>{path}</D:href><D:propstat><D:prop><D:current-user-principal><D:href>{who}</D:href></D:current-user-principal><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"
                );
                Ok(HttpResponse::new(207, body.into_bytes()))
            }
            Method::Get => {
                if let Odd::SendsReadsTo(place) = odd
                    && path == FILE
                {
                    return Ok(HttpResponse::new(302, Vec::new()).with_field("location", place));
                }
                let files = self.files.borrow();
                let Some((tag, body)) = files.get(&path) else { return status(404) };
                if body.len() > request.max_response_bytes() {
                    return Err(TransportError::BodyTooLarge);
                }
                let answer = HttpResponse::new(200, body.clone());
                Ok(match odd {
                    Odd::NoTag => answer,
                    Odd::Weak => answer.with_field("etag", &format!("W/\"{tag}\"")),
                    _ => answer.with_field("etag", &format!("\"{tag}\"")),
                })
            }
            Method::Put => {
                if let Some(other) = self.meanwhile.borrow_mut().take() {
                    self.put(&other);
                }
                match odd {
                    Odd::ReadOnly => return status(403),
                    Odd::NoRoom => return status(507),
                    Odd::Redirects => return Ok(HttpResponse::new(307, Vec::new()).with_field("location", "/dav/file/bob%40example.org/x.json")),
                    Odd::AlwaysChanged => self.put(br#"{"v":1,"dictionary":[{"word":"Kelpie","at":1}]}"#),
                    _ => {}
                }
                let there = self.files.borrow().get(&path).map(|(tag, _)| format!("\"{tag}\""));
                let (over, new) = (request.field("if-match"), request.field("if-none-match"));
                assert!(over.is_some() != (new == Some("*")), "never without a condition");
                if over != there.as_deref() {
                    return status(412);
                }
                assert_eq!(path, FILE);
                self.put(request.body());
                if odd == Odd::LostWrite { Err(TransportError::Lost) } else { status(if there.is_some() { 204 } else { 201 }) }
            }
            other => panic!("{other:?}"),
        }
    }
}

/// One computer.
struct Pc {
    list: List,
    words: Vec<String>,
    record: OwnRecord,
}

impl Pc {
    fn new() -> Pc {
        Pc { list: List::default(), words: Vec::new(), record: OwnRecord::default() }
    }
    fn word(mut self, word: &str, at: u64) -> Pc {
        self.words.push(word.into());
        self.record.note(&self.list, &self.words, at, false);
        self
    }
    fn unword(&mut self, word: &str, at: u64) {
        self.words.retain(|w| w != word);
        self.record.note(&self.list, &self.words, at, false);
    }
    fn ask(&self) -> OwnRecordAsk {
        OwnRecordAsk { homes: vec![HOME.into()], username: "ada@example.org".into(), record: self.record.clone(), now: T, ..Default::default() }
    }
    fn keep(&mut self, server: &Server) -> Problem {
        let done = keep_through(&self.ask(), &|origin| (origin == HOST).then(|| "pw".to_string()), server);
        if let Some(record) = done.record {
            (self.list, self.words) = record.give(&self.list, &self.words);
            self.record = record;
        }
        done.problem
    }
}

#[test]
fn the_first_computer_makes_the_file_and_the_next_takes_it() {
    let server = Server::default();
    let mut a = Pc::new().word("Vexillary", T);
    assert_eq!(a.keep(&server), Problem::None);
    assert_eq!(server.json(), json!({"v": 1, "dictionary": [{"word": "Vexillary", "at": T}]}));
    // A new computer with nothing of its own takes what is there, and writes nothing.
    let mut empty = Pc::new();
    assert_eq!((empty.keep(&server), empty.words.as_slice(), server.writes()), (Problem::None, ["Vexillary".to_string()].as_slice(), 1));
    // One that has a list of its own adds it.
    let mut filled = Pc::new().word("Kelpie", T);
    assert_eq!((filled.keep(&server), filled.words.len()), (Problem::None, 2));
    assert_eq!(a.keep(&server), Problem::None);
    assert_eq!(a.words, ["Vexillary", "Kelpie"]);
    let writes = server.writes();
    for pc in [&mut a, &mut empty, &mut filled] {
        assert_eq!((pc.keep(&server), pc.words.len()), (Problem::None, 2));
    }
    assert_eq!(server.writes(), writes, "what is the same isn't written again");
}

#[test]
fn nothing_to_keep_makes_no_file() {
    let server = Server::default();
    assert_eq!(Pc::new().keep(&server), Problem::None);
    assert_eq!((server.body(), server.writes()), (None, 0));
}

#[test]
fn a_write_that_another_computer_was_faster_than_is_merged_and_sent_again() {
    // The first file: both find none, and the other's is there first.
    let server = Server::default();
    let other = Pc::new().word("Kelpie", T).record.to_file();
    *server.meanwhile.borrow_mut() = other;
    let mut a = Pc::new().word("Vexillary", T + 1);
    assert_eq!(a.keep(&server), Problem::None);
    assert_eq!((a.words.len(), server.writes()), (2, 2));
    // And over a file that is there.
    let mut b = Pc::new();
    b.keep(&server);
    b.unword("Kelpie", T + 2);
    *server.meanwhile.borrow_mut() = b.record.to_file();
    a.words.push("Zebulon".into());
    a.record.note(&a.list, &a.words, T + 3, false);
    assert_eq!(a.keep(&server), Problem::None);
    assert_eq!(a.words, ["Vexillary", "Zebulon"], "what the other removed is gone, what both have stays");
    assert_eq!(server.json()["dictionary"].as_array().unwrap().len(), 3);
}

#[test]
fn a_file_that_changes_at_every_try_is_left_for_later() {
    let server = Server::default();
    server.odd.set(Odd::AlwaysChanged);
    let mut a = Pc::new().word("Vexillary", T);
    assert_eq!(a.keep(&server), Problem::NotNow);
    assert_eq!((server.writes(), a.words.len()), (TRIES, 1));
    server.odd.set(Odd::No);
    assert_eq!((a.keep(&server), a.words.len()), (Problem::None, 2));
}

#[test]
fn an_answer_to_a_write_that_is_lost_harms_nothing() {
    let server = Server::default();
    server.odd.set(Odd::LostWrite);
    let mut a = Pc::new().word("Vexillary", T);
    assert_eq!((a.keep(&server), server.writes()), (Problem::NotNow, 1));
    server.odd.set(Odd::No);
    assert_eq!((a.keep(&server), server.writes()), (Problem::None, 1), "it was done");
}

#[test]
fn a_server_that_cannot_keep_it_says_why_and_changes_nothing_here() {
    for (odd, problem) in [
        (Odd::NoFiles, Problem::NoStorage),
        (Odd::OtherLayout, Problem::NoStorage),
        (Odd::Weak, Problem::NoStorage),
        (Odd::NoTag, Problem::NoStorage),
        (Odd::ReadOnly, Problem::Refused),
        (Odd::NoRoom, Problem::Refused),
        (Odd::Down, Problem::NotNow),
        (Odd::Busy, Problem::NotNow),
        (Odd::Broken, Problem::NotNow),
        (Odd::Redirects, Problem::NotNow),
        (Odd::SendsReadsTo("https://files.example.net/dav/file/ada%40example.org/mailcraft-settings.json"), Problem::NotNow),
        (Odd::SendsReadsTo("http://mail.example.org/dav/file/ada%40example.org/mailcraft-settings.json"), Problem::NotNow),
        (Odd::SendsReadsTo("https://mail.example.org:8443/mailcraft-settings.json"), Problem::NotNow),
        (Odd::PrincipalElsewhere, Problem::NoStorage),
    ] {
        let server = Server::default();
        server.put(br#"{"v":1}"#);
        let before = server.body();
        server.odd.set(odd);
        let mut a = Pc::new().word("Vexillary", T);
        let record = a.record.clone();
        assert_eq!(a.keep(&server), problem, "{:?}", server.asked);
        assert_eq!((a.words.as_slice(), a.record == record), (["Vexillary".to_string()].as_slice(), true));
        assert_eq!(server.body(), before);
        assert!(server.asked.borrow().iter().all(|asked| !asked.contains("bob") && !asked.contains("elsewhere")));
    }
}

#[test]
fn what_another_address_of_the_server_answers_is_not_the_file() {
    let server = Server::default();
    server.put(br#"{"v":1}"#);
    let other = br#"{"v":1,"dictionary":[{"word":"Kelpie","at":5}]}"#.to_vec();
    server.files.borrow_mut().insert(OTHER_FILE.into(), (7, other));
    server.odd.set(Odd::SendsReadsTo(OTHER_FILE));
    let mut a = Pc::new().word("Vexillary", T);
    assert_eq!((a.keep(&server), a.words.as_slice(), server.writes()), (Problem::NotNow, ["Vexillary".to_string()].as_slice(), 0));
}

#[test]
fn a_server_that_is_busy_is_left_alone_as_long_as_it_asks() {
    let server = Server::default();
    server.odd.set(Odd::Busy);
    assert_eq!(keep_through(&Pc::new().ask(), &|_| None, &server).wait, 120);
}

#[test]
fn what_can_be_read_and_not_written_is_taken_in_all_the_same() {
    let server = Server::default();
    server.put(br#"{"v":1,"dictionary":[{"word":"Kelpie","at":5}]}"#);
    server.odd.set(Odd::ReadOnly);
    let mut a = Pc::new().word("Vexillary", T);
    assert_eq!((a.keep(&server), a.words.len()), (Problem::Refused, 2));
}

#[test]
fn a_file_that_is_no_record_or_too_large_is_never_written_over() {
    let large = [br#"{"v":1,"x":""#.to_vec(), vec![b'x'; MAX_BYTES], br#""}"#.to_vec()].concat();
    let many =
        json!({"v": 1, "dictionary": (0..10_000).map(|n| json!({"word": format!("w{n}"), "at": 1})).collect::<Vec<_>>()}).to_string().into_bytes();
    for (body, problem) in [
        (b"not one".to_vec(), Problem::Unreadable),
        (br#"{"v":2,"dictionary":{"new":"form"}}"#.to_vec(), Problem::Unreadable),
        (br#"{"v":1,"dictionary":7}"#.to_vec(), Problem::Unreadable),
        (large, Problem::TooLarge),
        (many, Problem::TooLarge),
    ] {
        let server = Server::default();
        server.put(&body);
        let mut a = Pc::new().word("Vexillary", T);
        assert_eq!(a.keep(&server), problem);
        assert_eq!((a.words.len(), server.writes()), (1, 0));
        assert_eq!(server.body(), Some(body));
    }
}

#[test]
fn an_empty_file_is_filled() {
    let server = Server::default();
    server.put(b"");
    assert_eq!(Pc::new().word("Vexillary", T).keep(&server), Problem::None);
    assert_eq!(server.json()["dictionary"][0]["word"], "Vexillary");
}

#[test]
fn a_part_of_a_newer_version_stays_and_goes_along_to_another_server() {
    let server = Server::default();
    server.put(br#"{"v":1,"folderOrder":[3,1],"signatures":{"Work":{"at":4}}}"#);
    let mut a = Pc::new().word("Vexillary", T);
    assert_eq!(a.keep(&server), Problem::None);
    let there = json!({"v": 1, "folderOrder": [3, 1], "signatures": {"Work": {"at": 4}}, "dictionary": [{"word": "Vexillary", "at": T}]});
    assert_eq!(server.json(), there);
    let next = Server::default();
    assert_eq!(a.keep(&next), Problem::None);
    assert_eq!(next.json(), there);
}

#[test]
fn the_password_goes_only_to_the_accounts_own_server_and_a_wrong_one_once() {
    let server = Server::default();
    let ask = Pc::new().word("Vexillary", T).ask();
    let wrong = keep_through(&ask, &|_| Some("other".into()), &server);
    assert_eq!((wrong.problem, wrong.record), (Problem::WrongPassword, None));
    assert_eq!(server.asked.borrow().len(), 2, "asked without one, then once with it");
    // Not for an address that isn't one a password goes to, and without a password nothing is sent.
    for home in ["http://mail.example.org/dav/cal/ada/", "https://outlook.office365.com/dav/cal/ada/", "nonsense"] {
        let server = Server::default();
        let done = keep_through(&OwnRecordAsk { homes: vec![home.into()], ..ask.clone() }, &|_| panic!("asked"), &server);
        assert_eq!((done.problem, server.asked.borrow().len()), (Problem::NoStorage, 0));
    }
    assert_eq!(keep_through(&ask, &|_| None, &Server::default()).problem, Problem::NotNow);
}

#[test]
fn a_calendar_home_somebody_shares_never_leads_to_their_files() {
    // The settings name bob's calendars, which are lent to ada: the files are those of who signs in.
    let server = Server::default();
    let ask = OwnRecordAsk { homes: vec![format!("{HOST}/dav/cal/bob%40example.org/"), HOME.into()], ..Pc::new().word("Vexillary", T).ask() };
    assert_eq!(keep_through(&ask, &|_| Some("pw".into()), &server).problem, Problem::None);
    assert!(server.body().is_some());
    assert!(server.asked.borrow().iter().all(|asked| !asked.contains("file/bob")));
}
