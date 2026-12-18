// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! How a print is laid out (#32): the paper `file.print` and `file.saveAsPdf` are asked for,
//! which way up, and the margins.
use serde_json::{Value, json};

use crate::Session;
use crate::cmd::base64_decode;

fn sample() -> (Session, u64) {
    let s = Session::new(crate::sample::mailbox(1_791_993_600, 0));
    let id = s.mailbox.messages.values().find(|m| m.subject == "Lunch next week?").map(|m| m.id).unwrap();
    (s, id)
}

/// The MediaBox of the first page of the PDF `r` answers with: its width and height.
fn page_size(r: &Value) -> (f32, f32) {
    let pdf = base64_decode(r["data"].as_str().unwrap()).unwrap();
    let text = String::from_utf8_lossy(&pdf).into_owned();
    let at = text.find("/MediaBox [").unwrap() + "/MediaBox [".len();
    let end = at + text[at..].find(']').unwrap();
    let n: Vec<f32> = text[at..end].split_whitespace().map(|n| n.parse().unwrap()).collect();
    assert_eq!((n[0], n[1]), (0.0, 0.0));
    (n[2], n[3])
}

fn near(got: (f32, f32), want: (f32, f32)) -> bool {
    (got.0 - want.0).abs() < 0.01 && (got.1 - want.1).abs() < 0.01
}

#[test]
fn legal_and_a5_are_printed_on_as_named_in_any_case() {
    let (mut s, id) = sample();
    for cmd in ["file.saveAsPdf", "file.print"] {
        let legal = page_size(&s.run(cmd, &json!({"id": id, "paper": "legal"})).unwrap());
        assert_eq!(legal, (612.0, 1008.0), "{cmd}");
        let a5 = page_size(&s.run(cmd, &json!({"id": id, "paper": "A5"})).unwrap());
        assert!(near(a5, (419.53, 595.28)), "{cmd}: {a5:?}");
        let letter = page_size(&s.run(cmd, &json!({"id": id, "paper": "Letter"})).unwrap());
        assert_eq!(letter, (612.0, 792.0), "{cmd}");
        let a4 = page_size(&s.run(cmd, &json!({"id": id, "paper": "a4"})).unwrap());
        assert!(near(a4, (595.28, 841.89)), "{cmd}: {a4:?}");
    }
}

#[test]
fn a_paper_not_known_is_refused() {
    let (mut s, id) = sample();
    for paper in [json!("a3"), json!("tabloid"), json!(""), json!(5), json!(["legal"]), json!({"name": "a5"})] {
        for cmd in ["file.saveAsPdf", "file.print"] {
            assert!(s.run(cmd, &json!({"id": id, "paper": paper})).is_err(), "{cmd} {paper}");
        }
    }
}

#[test]
fn without_a_paper_the_region_s_is_used() {
    let (mut s, id) = sample();
    s.date_region = Some("US".into());
    assert_eq!(page_size(&s.run("file.saveAsPdf", &json!({"id": id})).unwrap()), (612.0, 792.0));
    s.date_region = Some("FR".into());
    assert!(near(page_size(&s.run("file.saveAsPdf", &json!({"id": id})).unwrap()), (595.28, 841.89)));
}

#[test]
fn landscape_turns_the_pages_on_their_side() {
    let (mut s, id) = sample();
    for cmd in ["file.saveAsPdf", "file.print"] {
        let letter = page_size(&s.run(cmd, &json!({"id": id, "paper": "letter", "orientation": "landscape"})).unwrap());
        assert_eq!(letter, (792.0, 612.0), "{cmd}");
        let legal = page_size(&s.run(cmd, &json!({"id": id, "paper": "legal", "orientation": "Landscape"})).unwrap());
        assert_eq!(legal, (1008.0, 612.0), "{cmd}");
        let a5 = page_size(&s.run(cmd, &json!({"id": id, "paper": "a5", "orientation": "LANDSCAPE"})).unwrap());
        assert!(near(a5, (595.28, 419.53)), "{cmd}: {a5:?}");
        let upright = page_size(&s.run(cmd, &json!({"id": id, "paper": "letter", "orientation": "portrait"})).unwrap());
        assert_eq!(upright, (612.0, 792.0), "{cmd}");
    }
}

#[test]
fn an_orientation_not_known_is_refused() {
    let (mut s, id) = sample();
    for orientation in [json!("sideways"), json!(""), json!(true), json!(90)] {
        for cmd in ["file.saveAsPdf", "file.print"] {
            assert!(s.run(cmd, &json!({"id": id, "orientation": orientation})).is_err(), "{cmd} {orientation}");
        }
    }
}

#[test]
fn narrower_margins_print_on_fewer_pages() {
    let (mut s, _) = sample();
    let inbox = s.mailbox.inbox().unwrap();
    let words: String = (1..=60).map(|n| format!("word{n} ")).collect();
    let mut m = mailcraft_model::Message { folder: inbox, subject: "Long".into(), ..Default::default() };
    m.body.html = Some((1..=120).map(|n| format!("<p>{n}: {words}</p>")).collect::<String>());
    let id = s.mailbox.add_message(m).unwrap();
    let pages = |s: &mut Session, margins: &str| s.run("file.saveAsPdf", &json!({"id": id, "margins": margins})).unwrap()["pages"].as_u64().unwrap();
    let normal = s.run("file.saveAsPdf", &json!({"id": id})).unwrap()["pages"].as_u64().unwrap();
    assert_eq!(pages(&mut s, "normal"), normal, "normal is the default");
    let narrow = pages(&mut s, "Narrow");
    let least = pages(&mut s, "MINIMUM");
    assert!(least < narrow && narrow < normal, "{least} {narrow} {normal}");
    let r = s.run("file.print", &json!({"id": id, "margins": "minimum", "paper": "a5", "orientation": "landscape"})).unwrap();
    assert!(near(page_size(&r), (595.28, 419.53)));
}

#[test]
fn margins_not_known_are_refused() {
    let (mut s, id) = sample();
    for margins in [json!("wide"), json!(""), json!(18), json!(null), json!({"top": 1})] {
        for cmd in ["file.saveAsPdf", "file.print"] {
            let r = s.run(cmd, &json!({"id": id, "margins": margins}));
            assert_eq!(r.is_err(), !margins.is_null(), "{cmd} {margins}");
        }
    }
}
