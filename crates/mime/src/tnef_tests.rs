// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Messages with a TNEF stream (`winmail.dat`): its files come out as attachments, before it.

use mailcraft_charset::base64::STANDARD;
use mailcraft_tnef::test_writer::{Prop, Writer};

use crate::parse;

/// A message with a text part and `stream` attached the way Exchange attaches it.
fn message(text: Option<&str>, content_type: &str, name: &str, stream: &[u8]) -> Vec<u8> {
    let mut m = String::from(
        "From: Ada <ada@example.org>\r\nTo: Bob <bob@example.org>\r\nSubject: Figures\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n",
    );
    if let Some(text) = text {
        m.push_str(&format!("--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{text}\r\n"));
    }
    m.push_str(&format!(
        "--b\r\nContent-Type: {content_type}; name=\"{name}\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"{name}\"\r\n\r\n{}\r\n--b--\r\n",
        STANDARD.encode(stream)
    ));
    m.into_bytes()
}

fn names(m: &crate::Message) -> Vec<&str> {
    m.attachments.iter().map(|a| a.name.as_str()).collect()
}

#[test]
fn the_files_inside_come_before_the_stream() {
    let stream = Writer::new()
        .file("Budget 2026.xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", b"PK made up")
        .legacy_file(b"NOTES.TXT", b"notes")
        .finish();
    let m = parse(&message(Some("See the figures."), "application/ms-tnef", "winmail.dat", &stream));
    assert_eq!(names(&m), ["Budget 2026.xlsx", "NOTES.TXT", "winmail.dat"]);
    assert_eq!(m.attachments[0].mime, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet");
    assert_eq!(*m.attachments[0].data, b"PK made up");
    // No type given: by the name.
    assert_eq!(m.attachments[1].mime, "text/plain");
    assert_eq!(*m.attachments[2].data, stream, "the stream itself is kept whole");
    assert_eq!(m.body.text.trim(), "See the figures.");
}

#[test]
fn the_stream_is_known_by_its_name_or_either_type() {
    let stream = Writer::new().file("a.txt", "text/plain", b"a").finish();
    for (content_type, name) in
        [("application/octet-stream", "WINMAIL.DAT"), ("application/vnd.ms-tnef", "att00001.dat"), ("application/ms-tnef", "x")]
    {
        let m = parse(&message(Some("t"), content_type, name, &stream));
        assert_eq!(m.attachments.len(), 2, "{content_type} {name}");
        assert_eq!(m.attachments[0].name, "a.txt");
    }
    // A file of another name and type is never looked into, whatever its bytes.
    let m = parse(&message(Some("t"), "application/octet-stream", "data.bin", &stream));
    assert_eq!(names(&m), ["data.bin"]);
}

#[test]
fn a_winmail_dat_that_is_not_tnef_stays_as_it_is() {
    let m = parse(&message(Some("t"), "application/ms-tnef", "winmail.dat", b"not a TNEF stream at all"));
    assert_eq!(names(&m), ["winmail.dat"]);
}

#[test]
fn its_text_is_the_body_only_when_the_message_has_none() {
    let stream =
        Writer::new().message_props(&[Prop::Unicode(0x1000, "Text from inside\r\nline two".into())]).file("a.txt", "text/plain", b"a").finish();
    let m = parse(&message(None, "application/ms-tnef", "winmail.dat", &stream));
    assert_eq!(m.body.text, "Text from inside\nline two");
    let m = parse(&message(Some("The message's own text."), "application/ms-tnef", "winmail.dat", &stream));
    assert_eq!(m.body.text.trim(), "The message's own text.");
}

#[test]
fn a_streams_file_keeps_no_content_id_and_is_not_inline() {
    let stream = Writer::new()
        .attachment(
            1,
            &[
                Prop::Unicode(0x3707, "image001.png".into()),
                Prop::Unicode(0x3712, "image001.png@01DA".into()),
                Prop::Binary(0x3701, b"\x89PNG".to_vec()),
            ],
        )
        .finish();
    let m = parse(&message(Some("t"), "application/ms-tnef", "winmail.dat", &stream));
    assert_eq!(m.attachments[0].name, "image001.png");
    assert_eq!(m.attachments[0].content_id, "");
    assert_eq!(m.attachments[0].mime, "image/png");
    assert!(!m.attachments[0].inline);
}

#[test]
fn a_streams_content_id_never_takes_the_place_of_the_messages_picture() {
    // The message's own picture comes after the stream with the content id the stream's file
    // also gives: the message's picture is the only attachment with it, so `cid:logo@example.org`
    // can only be the message's.
    let stream = Writer::new()
        .attachment(
            1,
            &[
                Prop::Unicode(0x3707, "other.png".into()),
                Prop::Unicode(0x3712, "logo@example.org".into()),
                Prop::Binary(0x3701, b"stream's".to_vec()),
            ],
        )
        .finish();
    let mut m = message(Some("t"), "application/ms-tnef", "winmail.dat", &stream);
    let end = m.len() - "--b--\r\n".len();
    let picture =
        "--b\r\nContent-Type: image/png; name=\"logo.png\"\r\nContent-ID: <logo@example.org>\r\nContent-Disposition: inline\r\n\r\nmessage's\r\n";
    m.splice(end..end, picture.bytes());
    let m = parse(&m);
    let with: Vec<_> = m.attachments.iter().filter(|a| a.content_id == "logo@example.org").collect();
    assert_eq!(with.len(), 1);
    assert_eq!(with[0].name, "logo.png");
    assert_eq!(*with[0].data, b"message's");
}

#[test]
fn a_hostile_media_type_or_no_name_is_made_safe() {
    let stream = Writer::new()
        .attachment(1, &[Prop::Unicode(0x370E, "multipart/mixed; boundary=x".into()), Prop::Binary(0x3701, b"x".to_vec())])
        .attachment(1, &[Prop::Unicode(0x370E, "image/png".into()), Prop::Binary(0x3701, b"x".to_vec())])
        .finish();
    let m = parse(&message(Some("t"), "application/ms-tnef", "winmail.dat", &stream));
    assert_eq!(m.attachments[0].mime, "application/octet-stream");
    assert_eq!(m.attachments[0].name, "attachment");
    assert_eq!(m.attachments[1].name, "image.png");
}

#[test]
fn only_the_first_stream_is_opened() {
    let first = Writer::new().file("first.txt", "text/plain", b"1").finish();
    let second = Writer::new().file("second.txt", "text/plain", b"2").finish();
    let mut m = message(Some("t"), "application/ms-tnef", "winmail.dat", &first);
    // A second stream before the closing boundary.
    let end = m.len() - "--b--\r\n".len();
    let extra = format!(
        "--b\r\nContent-Type: application/ms-tnef; name=\"winmail.dat\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        STANDARD.encode(&second)
    );
    m.splice(end..end, extra.into_bytes());
    let m = parse(&m);
    assert_eq!(names(&m), ["first.txt", "winmail.dat", "winmail.dat"]);
}

#[test]
fn a_stream_that_cant_be_read_doesnt_keep_the_next_shut() {
    // The right signature, a version a reader may not take: it stays a file, and the good
    // stream after it is still opened.
    let mut broken = Writer::new().file("never.txt", "text/plain", b"x").finish();
    broken[17] = 2;
    broken[19] = 2;
    let good = Writer::new().file("good.txt", "text/plain", b"g").finish();
    let mut m = message(Some("t"), "application/ms-tnef", "winmail.dat", &broken);
    let end = m.len() - "--b--\r\n".len();
    let extra = format!(
        "--b\r\nContent-Type: application/ms-tnef; name=\"winmail.dat\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        STANDARD.encode(&good)
    );
    m.splice(end..end, extra.into_bytes());
    let m = parse(&m);
    assert_eq!(names(&m), ["winmail.dat", "good.txt", "winmail.dat"]);
}

#[test]
fn a_streams_files_dont_use_up_the_messages_own_parts() {
    // The root, 997 small files and a stream are 999 parts; the message's own text is the
    // 1,000th, the last a message may have read. The stream's file doesn't take its place, so
    // the text is the message's own and not the stream's.
    let stream = Writer::new().message_props(&[Prop::Unicode(0x1000, "Text from inside".into())]).file("inside.txt", "text/plain", b"i").finish();
    let mut m =
        String::from("From: Ada <ada@example.org>\r\nSubject: Many\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n");
    for i in 0..997 {
        m.push_str(&format!("--b\r\nContent-Type: application/octet-stream; name=\"f{i}.bin\"\r\n\r\nx\r\n"));
    }
    m.push_str(&format!(
        "--b\r\nContent-Type: application/ms-tnef; name=\"winmail.dat\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        STANDARD.encode(&stream)
    ));
    m.push_str("--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nThe message's own text.\r\n--b--\r\n");
    let m = parse(m.as_bytes());
    assert_eq!(m.body.text.trim(), "The message's own text.");
    assert!(m.attachments.iter().any(|a| a.name == "inside.txt"));
    assert_eq!(m.attachments.len(), 997 + 2);
}

#[test]
fn an_attached_message_inside_is_not_opened() {
    let inner = Writer::new().file("deep.txt", "text/plain", b"deep").finish();
    let stream =
        Writer::new().attachment(1, &[Prop::Int32(0x3705, 5), Prop::Object(0x3701, mailcraft_tnef::test_writer::IID_MESSAGE, inner)]).finish();
    let m = parse(&message(Some("t"), "application/ms-tnef", "winmail.dat", &stream));
    assert_eq!(names(&m), ["winmail.dat"]);
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nmade up";

/// A stream as Outlook sends one from a rich text message: HTML that draws a logo by its content
/// id, the logo, and a file.
fn formatted(html: Prop) -> Vec<u8> {
    Writer::new()
        .message_props(&[Prop::Int32(0x3FDE, 65001), html])
        .attachment(
            1,
            &[
                Prop::Unicode(0x3707, "logo.png".into()),
                Prop::Unicode(0x370E, "image/png".into()),
                Prop::Unicode(0x3712, "logo.png@01DA".into()),
                Prop::Binary(0x3701, PNG.to_vec()),
            ],
        )
        .file("figures.csv", "text/csv", b"1,2")
        .finish()
}

const HTML: &str = "<p>Gr\u{fc}\u{df}e, <b>Ada</b></p><img src=\"cid:logo.png@01DA\" width=90 height=40>";

#[test]
fn its_html_is_the_messages_and_its_pictures_are_found() {
    let rtf = b"{\\rtf1\\ansi\\fromhtml1 {\\*\\htmltag <p>}\\htmlrtf {\\b \\htmlrtf0 Hello{\\*\\htmltag </p><img src=\"cid:logo.png@01DA\">}}";
    let ways = [
        (Prop::Binary(0x1013, HTML.as_bytes().to_vec()), "Gr\u{fc}\u{df}e"),
        (Prop::Binary(0x1009, mailcraft_tnef::test_writer::uncompressed_rtf(rtf)), "Hello"),
    ];
    for (html, words) in ways {
        let stream = formatted(html);
        let m = parse(&message(Some("Plain [cid:logo.png@01DA]"), "application/ms-tnef", "winmail.dat", &stream));
        let html = m.body.html.as_deref().unwrap();
        assert!(html.contains(words), "{html}");
        assert_eq!(m.body.text.trim(), "Plain [cid:logo.png@01DA]", "the message's own text stays its text");
        assert_eq!(names(&m), ["logo.png", "figures.csv", "winmail.dat"]);
        assert_eq!(m.attachments[0].content_id, "logo.png@01DA");
        assert_eq!((m.attachments[2].inline, *m.attachments[2].data == stream), (true, true), "all of it is shown, and it is kept");
    }
}

#[test]
fn a_message_with_html_of_its_own_keeps_it() {
    let stream = formatted(Prop::Binary(0x1013, HTML.as_bytes().to_vec()));
    let m = message(Some("t"), "application/ms-tnef", "winmail.dat", &stream);
    let m = String::from_utf8(m).unwrap();
    // After the stream, where it isn't known yet as the stream is opened.
    let m = m.replace("\r\n--b--\r\n", "\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>Its own</p>\r\n--b--\r\n");
    let m = parse(m.as_bytes());
    let html = m.body.html.as_deref().unwrap();
    assert!(html.contains("<p>Its own</p>") && !html.contains("Ada"), "{html}");
    assert!(m.attachments.iter().all(|a| a.content_id.is_empty()));
    assert!(!m.attachments[2].inline, "its formatted text isn't shown: the stream stays listed");
}

#[test]
fn text_after_the_first_part_is_shown_below_the_streams_html() {
    let stream = formatted(Prop::Binary(0x1013, HTML.as_bytes().to_vec()));
    let m = String::from_utf8(message(Some("Hello"), "application/ms-tnef", "winmail.dat", &stream)).unwrap();
    let m = m.replace("\r\n--b--\r\n", "\r\n--b\r\nContent-Type: text/plain\r\n\r\nYou get this from <the list>\r\n--b--\r\n");
    let m = parse(m.as_bytes());
    let html = m.body.html.unwrap();
    assert!(html.contains("Ada") && html.contains("You get this from &lt;the list"), "{html}");
}

#[test]
fn a_stream_with_something_left_in_it_is_never_marked_as_opened() {
    let inner = Writer::new().file("deep.txt", "text/plain", b"deep").finish();
    let html = || Prop::Binary(0x1013, HTML.as_bytes().to_vec());
    let attached = Writer::new()
        .message_props(&[html()])
        .attachment(1, &[Prop::Int32(0x3705, 5), Prop::Object(0x3701, mailcraft_tnef::test_writer::IID_MESSAGE, inner)])
        .finish();
    let rich = formatted(Prop::Binary(0x1009, mailcraft_tnef::test_writer::uncompressed_rtf(b"{\\rtf1 {\\b Bold}}")));
    for (what, stream) in [("an attached message", attached), ("rich text of its own", rich), ("no stream", b"nothing".to_vec())] {
        let m = String::from_utf8(message(Some("t"), "application/ms-tnef", "winmail.dat", &stream)).unwrap();
        // (A sender can't say so of it either.)
        let m = parse(m.replace("Content-Disposition: attachment", "Content-Disposition: inline").as_bytes());
        assert!(!m.attachments.last().unwrap().inline, "{what}");
    }
    let files = Writer::new().file("a.txt", "text/plain", b"a").finish();
    let m = parse(&message(Some("t"), "application/octet-stream", "winmail.dat", &files));
    assert!(m.attachments[1].inline && m.attachments[1].mime == crate::tnef::OPENED, "nothing but files, all taken out");
    // Our mark is no sender's to give, and never written.
    let written = String::from_utf8(crate::write(&m, &crate::WriteOptions::default())).unwrap();
    assert!(written.contains("application/ms-tnef") && !written.contains(crate::tnef::OPENED), "{written}");
    let m = parse(&message(Some("t"), crate::tnef::OPENED, "x", b"nothing"));
    assert!(!m.attachments[0].inline);
}

/// `m` with one more part of plain text after the stream.
fn with_footer(m: Vec<u8>) -> Vec<u8> {
    let m = String::from_utf8(m).unwrap();
    m.replace("\r\n--b--\r\n", "\r\n--b\r\nContent-Type: text/plain\r\n\r\nYou get this from <the list>\r\n--b--\r\n").into_bytes()
}

#[test]
fn text_after_a_stream_that_is_all_the_message_has_is_shown_too() {
    let m = parse(&with_footer(message(None, "application/ms-tnef", "winmail.dat", &formatted(Prop::Binary(0x1013, HTML.as_bytes().to_vec())))));
    let html = m.body.html.unwrap();
    assert!(html.contains("Ada") && html.contains("You get this from &lt;the list"), "{html}");
    assert!(m.body.text.contains("Ada") && m.body.text.contains("the list"), "{}", m.body.text);
}

#[test]
fn a_stream_whose_own_text_is_not_shown_stays_listed() {
    let stream = Writer::new().message_props(&[Prop::Unicode(0x1000, "Words  from inside".into())]).file("a.txt", "text/plain", b"a").finish();
    let opened = |text| parse(&message(text, "application/ms-tnef", "winmail.dat", &stream)).attachments[1].inline;
    assert!(!opened(Some("Other words")), "nothing shows its text");
    assert!(opened(None), "its text is the message's");
    assert!(opened(Some("Words from\r\ninside")), "the message has the same text");
}

#[test]
fn a_picture_with_the_content_id_of_its_stream_is_found() {
    let m = String::from_utf8(message(Some("t"), "application/ms-tnef", "winmail.dat", &formatted(Prop::Binary(0x1013, HTML.as_bytes().to_vec()))))
        .unwrap();
    let m = parse(m.replace("Content-Disposition", "Content-ID: <logo.png@01DA>\r\nContent-Disposition").as_bytes());
    assert_eq!(m.attachments[0].content_id, "logo.png@01DA");
}

#[test]
fn a_stream_that_stays_listed_gives_up_its_content_id_to_the_picture() {
    let inner = Writer::new().file("deep.txt", "text/plain", b"deep").finish();
    let stream = Writer::new()
        .message_props(&[Prop::Binary(0x1013, HTML.as_bytes().to_vec())])
        .attachment(1, &[Prop::Unicode(0x3707, "logo.png".into()), Prop::Unicode(0x3712, "LOGO.png@01DA".into()), Prop::Binary(0x3701, PNG.to_vec())])
        .attachment(1, &[Prop::Int32(0x3705, 5), Prop::Object(0x3701, mailcraft_tnef::test_writer::IID_MESSAGE, inner)])
        .finish();
    let m = String::from_utf8(message(Some("t"), "application/ms-tnef", "winmail.dat", &stream)).unwrap();
    let m = parse(m.replace("Content-Disposition", "Content-ID: <logo.png@01DA>\r\nContent-Disposition").as_bytes());
    let ids: Vec<_> = m.attachments.iter().map(|a| (a.name.as_str(), a.content_id.as_str(), a.inline)).collect();
    assert_eq!(ids, [("logo.png", "LOGO.png@01DA", false), ("winmail.dat", "", false)]);
}

#[test]
fn a_stream_is_left_shut_for_the_files_as_they_were_attached() {
    let stream = Writer::new().file("a.txt", "text/plain", b"a").finish();
    let bytes = message(Some("t"), "application/ms-tnef", "winmail.dat", &stream);
    assert_eq!(names(&parse(&bytes)), ["a.txt", "winmail.dat"]);
    let shut = crate::parse_attached(&bytes);
    assert_eq!(names(&shut), ["winmail.dat"]);
    assert_eq!(*shut.attachments[0].data, stream);
    // One that came without a name is given none.
    let nameless = b"Content-Type: text/calendar\r\nContent-Disposition: attachment\r\n\r\nBEGIN:VCALENDAR\r\n";
    assert_eq!((names(&parse(nameless)), names(&crate::parse_attached(nameless))), (vec!["invite.ics"], vec![""]));
}
