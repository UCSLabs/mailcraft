// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A contact's picture on a card: read from every version's form when its bytes are a picture
//! within the cap, never fetched, written back as itself.

use mailcraft_model::{Contact, ContactPicture};

use crate::{parse, write};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0";

fn b64(bytes: &[u8]) -> String {
    mailcraft_charset::base64::STANDARD.encode(bytes)
}

/// The one contact of a card of `properties` in `version`.
fn card(version: &str, properties: &str) -> Contact {
    let got = parse(&format!("BEGIN:VCARD\r\nVERSION:{version}\r\nFN:Ada\r\n{properties}\r\nEND:VCARD\r\n"));
    assert_eq!(got.len(), 1, "{properties}");
    got.into_iter().next().unwrap()
}

fn picture(version: &str, properties: &str) -> Option<ContactPicture> {
    card(version, properties).picture
}

/// The bytes are what came, folded or not, and say what it is: a card that says JPEG for a PNG has a
/// PNG, one that says PNG for text has nothing.
#[test]
fn reads_each_versions_form_and_knows_the_kind_by_the_bytes() {
    let folded = b64(PNG).chars().collect::<Vec<_>>().chunks(10).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join("\r\n ");
    let (jpeg, png) = (Some(("image/jpeg", JPEG)), Some(("image/png", PNG)));
    for (which, version, photo, want) in [
        ("2.1", "2.1", format!("PHOTO;JPEG;ENCODING=BASE64:{}", b64(JPEG)), jpeg),
        ("2.1, on the next line", "2.1", format!("PHOTO;TYPE=JPEG;ENCODING=BASE64:\r\n {}\r\n", b64(JPEG)), jpeg),
        // As old phones write it.
        ("2.1, a bare encoding", "2.1", format!("PHOTO;JPEG;BASE64:{}", b64(JPEG)), jpeg),
        ("2.1, a bare encoding, folded", "2.1", format!("PHOTO;base64;JPEG:\r\n {}\r\n", b64(JPEG)), jpeg),
        ("3.0", "3.0", format!("PHOTO;ENCODING=b;TYPE=JPEG:{}", b64(JPEG)), jpeg),
        ("3.0, folded", "3.0", format!("PHOTO;ENCODING=b;TYPE=PNG:{folded}"), png),
        ("4.0", "4.0", format!("PHOTO:data:image/png;base64,{}", b64(PNG)), png),
        ("a PNG said to be a JPEG", "3.0", format!("PHOTO;ENCODING=b;TYPE=JPEG:{}", b64(PNG)), png),
        ("text said to be a PNG", "3.0", format!("PHOTO;ENCODING=b;TYPE=PNG:{}", b64(b"<svg onload=alert(1)/>")), None),
        ("an SVG", "4.0", format!("PHOTO:data:image/svg+xml;base64,{}", b64(b"<svg/>")), None),
    ] {
        let got = picture(version, &photo);
        assert_eq!(got.as_ref().map(|p| (p.mime.as_str(), p.data.as_slice())), want, "{which}");
    }
}

#[test]
fn an_address_is_never_fetched_nor_kept() {
    for photo in [
        "PHOTO;VALUE=uri:https://example.org/ada.jpg",
        "PHOTO;VALUE=URL;TYPE=JPEG:http://example.org/ada.jpg",
        "PHOTO:https://example.org/ada.jpg",
        "PHOTO:cid:ada@example.org",
        "PHOTO:file:///etc/passwd",
        "PHOTO:data:image/png,%89PNG%0D%0A%1A%0A",
        // An address, or a text, whose end would be a picture.
        &format!("PHOTO:https://example.org/;base64,{}", b64(PNG)),
        &format!("PHOTO:data:image/png,{}", b64(PNG)),
    ] {
        let c = card("4.0", photo);
        assert_eq!((c.picture, c.display_name.as_str()), (None, "Ada"), "{photo}");
    }
}

#[test]
fn junk_and_oversized_photos_are_dropped_and_the_card_read_on() {
    let over = [PNG, &vec![0u8; ContactPicture::MAX_BYTES]].concat();
    for photo in [
        "PHOTO;ENCODING=b;TYPE=JPEG:".to_string(),
        "PHOTO;ENCODING=b;TYPE=JPEG:!!!!not base64!!!!".to_string(),
        format!("PHOTO;ENCODING=b;TYPE=JPEG:{}", b64(&JPEG[..2])),
        format!("PHOTO;ENCODING=b;TYPE=PNG:{}", b64(&over)),
        format!("PHOTO;ENCODING=b:{}", "A".repeat(3 << 20)),
        "PHOTO:data:".to_string(),
        "PHOTO:data:image/png;base64".to_string(),
        "PHOTO;ENCODING=QUOTED-PRINTABLE:=89PNG".to_string(),
    ] {
        let c = card("3.0", &format!("{photo}\r\nTITLE:After"));
        assert_eq!((c.picture.is_none(), c.title.as_str()), (true, "After"), "{}", photo.chars().take(60).collect::<String>());
    }
    // At the cap exactly, it is kept.
    let at = [PNG, &vec![0u8; ContactPicture::MAX_BYTES - PNG.len()]].concat();
    assert_eq!(picture("3.0", &format!("PHOTO;ENCODING=b;TYPE=PNG:{}", b64(&at))).map(|p| p.data.len()), Some(ContactPicture::MAX_BYTES));
}

/// A text of `n` cards, each with a picture of exactly [`ContactPicture::MAX_BYTES`].
fn cards_with_pictures_at_the_cap(n: usize) -> String {
    let photo = b64(&[PNG, &vec![0u8; ContactPicture::MAX_BYTES - PNG.len()]].concat());
    (0..n).map(|i| format!("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:C{i}\r\nPHOTO;ENCODING=b;TYPE=PNG:{photo}\r\nEND:VCARD\r\n")).collect()
}

#[test]
fn pictures_are_capped_per_text_and_the_cards_past_it_kept_without_one() {
    let text = cards_with_pictures_at_the_cap(6);
    let room = crate::read::Room { pictures: 3 * ContactPicture::MAX_BYTES + 100, ..crate::read::Room::FULL };
    let got = crate::read::parse_keeping(&text, room);
    assert_eq!(
        got.iter().map(|c| (c.display_name.as_str(), c.picture.is_some())).collect::<Vec<_>>(),
        [("C0", true), ("C1", true), ("C2", true), ("C3", false), ("C4", false), ("C5", false)]
    );
    // A smaller one still fits in what is left after a large one didn't.
    let small = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Small\r\nPHOTO;ENCODING=b;TYPE=PNG:{}\r\nEND:VCARD\r\n", b64(PNG));
    let got = crate::read::parse_keeping(&format!("{text}{small}"), room);
    assert_eq!(got.last().map(|c| (c.display_name.as_str(), c.picture.is_some())), Some(("Small", true)));
}

#[test]
fn a_file_of_many_pictures_at_the_cap_keeps_64_mib_of_them() {
    // More cards than the allowance has room for, each picture at the cap: every card is read,
    // the pictures kept add up to no more than the allowance.
    let fit = crate::read::MAX_PICTURE_BYTES / ContactPicture::MAX_BYTES;
    let got = parse(&cards_with_pictures_at_the_cap(fit + 4));
    assert_eq!(got.len(), fit + 4);
    let kept: usize = got.iter().filter_map(|c| c.picture.as_ref()).map(|p| p.data.len()).sum();
    assert_eq!(kept, fit * ContactPicture::MAX_BYTES);
    assert!(kept <= 64 << 20);
    assert!(got.iter().skip(fit).all(|c| c.picture.is_none()));
}

#[test]
fn the_first_picture_is_kept() {
    let c = card("3.0", &format!("PHOTO;ENCODING=b;TYPE=JPEG:{}\r\nPHOTO;ENCODING=b;TYPE=PNG:{}", b64(JPEG), b64(PNG)));
    assert_eq!(c.picture.map(|p| p.mime), Some("image/jpeg".into()));
}

#[test]
fn a_picture_alone_makes_no_contact() {
    let text = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nPHOTO;ENCODING=b;TYPE=PNG:{}\r\nEND:VCARD\r\n", b64(PNG));
    assert!(parse(&text).is_empty());
}

#[test]
fn round_trips() {
    for bytes in [PNG, JPEG, b"GIF89a\x01\0\x01\0\0\0\0;"] {
        let c = Contact { display_name: "Ada".into(), picture: ContactPicture::new(bytes.to_vec()), ..Default::default() };
        let text = write(&[&c]);
        assert!(text.contains("PHOTO;ENCODING=b;TYPE="), "{text}");
        assert!(text.split("\r\n").all(|l| l.len() <= 75));
        let back = parse(&text);
        assert_eq!(back.first().and_then(|b| b.picture.clone()), c.picture);
    }
}

#[test]
fn a_mailbox_files_picture_that_is_none_is_not_written() {
    let forged = ContactPicture { mime: "image/png".into(), data: std::sync::Arc::new(b"<script>".to_vec()) };
    let lying = ContactPicture { mime: "image/png".into(), data: std::sync::Arc::new(JPEG.to_vec()) };
    for picture in [forged, lying] {
        let c = Contact { display_name: "Ada".into(), picture: Some(picture), ..Default::default() };
        assert!(!write(&[&c]).contains("PHOTO"));
    }
}
