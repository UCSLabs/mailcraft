// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of [`super`]: containers built here byte by byte as APPNOTE.TXT lays them out, so that
//! cut, lying and hostile ones can be made as exactly as sound ones.

use std::io::Write as _;

use super::*;

/// A ZIP archive of `members` (name, method, bytes), the way a writer lays it out: local
/// headers, then the central directory, then its end record.
fn zip_of(members: &[(&str, u16, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, method, body) in members {
        let stored: Vec<u8> = match method {
            8 => {
                let mut c = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
                c.write_all(body).unwrap();
                c.finish().unwrap()
            }
            _ => body.to_vec(),
        };
        let local_at = out.len() as u32;
        out.extend(b"PK\x03\x04");
        out.extend(20u16.to_le_bytes()); // version
        out.extend(0u16.to_le_bytes()); // flags
        out.extend(method.to_le_bytes());
        out.extend([0u8; 8]); // time, date
        out.extend((stored.len() as u32).to_le_bytes());
        out.extend((body.len() as u32).to_le_bytes());
        out.extend((name.len() as u16).to_le_bytes());
        out.extend(0u16.to_le_bytes()); // extra
        out.extend(name.as_bytes());
        out.extend(&stored);
        central.extend(b"PK\x01\x02");
        central.extend(20u16.to_le_bytes()); // made by
        central.extend(20u16.to_le_bytes()); // needed
        central.extend(0u16.to_le_bytes()); // flags
        central.extend(method.to_le_bytes());
        central.extend([0u8; 8]); // time, date
        central.extend((stored.len() as u32).to_le_bytes());
        central.extend((body.len() as u32).to_le_bytes());
        central.extend((name.len() as u16).to_le_bytes());
        central.extend(0u16.to_le_bytes()); // extra len
        central.extend(0u16.to_le_bytes()); // comment len
        central.extend(0u16.to_le_bytes()); // disk start
        central.extend(0u16.to_le_bytes()); // internal attrs
        central.extend(0u32.to_le_bytes()); // external attrs
        central.extend(local_at.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let cd_at = out.len() as u32;
    out.extend(&central);
    out.extend(b"PK\x05\x06");
    out.extend([0u8; 4]); // disks
    out.extend((members.len() as u16).to_le_bytes());
    out.extend((members.len() as u16).to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(cd_at.to_le_bytes());
    out.extend(0u16.to_le_bytes()); // comment
    out
}

const DOC: &[u8] = br#"<?xml version="1.0"?><w:document xmlns:w="x"><w:body><w:p><w:r><w:t>Rechnung 2026</w:t></w:r></w:p><w:p><w:r><w:t>f&#252;r Timelkam</w:t></w:r></w:p></w:body></w:document>"#;

#[test]
fn a_docx_gives_its_documents_text() {
    let zip = zip_of(&[("word/document.xml", 8, DOC), ("word/styles.xml", 8, b"<x>no</x>")]);
    let text = text("Rechnung.docx", "application/vnd.openxmlformats-officedocument.wordprocessingml.document", &zip).unwrap();
    assert_eq!(text.trim(), "Rechnung 2026 f\u{fc}r Timelkam");
}

#[test]
fn a_stored_member_reads_too() {
    let zip = zip_of(&[("word/document.xml", 0, DOC)]);
    let text = text("a.docm", "application/octet-stream", &zip).unwrap();
    assert!(text.contains("Rechnung 2026"));
}

#[test]
fn a_sheet_reads_strings_and_sheets() {
    let zip = zip_of(&[
        ("xl/sharedStrings.xml", 8, b"<sst><si><t>Gesamt</t></si></sst>"),
        ("xl/worksheets/sheet1.xml", 8, b"<worksheet><v>762.00</v></worksheet>"),
        ("xl/styles.xml", 8, b"<styleSheet><t>no</t></styleSheet>"),
    ]);
    let text = text("miete.xlsx", "", &zip).unwrap();
    assert!(text.contains("Gesamt") && text.contains("762.00") && !text.contains("no"));
}

#[test]
fn cut_and_lying_containers_are_errors_not_panics() {
    assert!(text("a.docx", "", b"").is_err());
    assert!(text("a.docx", "", b"PK\x05\x06").is_err());
    let zip = zip_of(&[("word/document.xml", 8, DOC)]);
    for cut in [zip.len() - 1, zip.len() / 2, 40] {
        let _ = text("a.docx", "", &zip[..cut]); // an error or less text; never a panic
    }
    // A central directory that points past the end.
    let mut lying = zip.clone();
    let n = lying.len();
    lying[n - 6..n - 2].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(text("a.docx", "", &lying).is_err());
    // Garbage that is no container at all.
    assert!(text("a.pptx", "", &[0xAA; 500]).is_err());
}

#[test]
fn a_zip_bomb_ends_at_the_cap() {
    // 64 MB of zeros deflate to a few KB; the member must be cut at MAX_MEMBER_OUT.
    let zeros = vec![0u8; 64 << 20];
    let zip = zip_of(&[("word/document.xml", 8, &zeros)]);
    assert!(zip.len() < 1 << 20, "the test's own file stays small: {} bytes", zip.len());
    let member = {
        let mut z = Zip::open(&zip).unwrap();
        z.next().unwrap().unwrap()
    };
    let out = member.read_capped(MAX_MEMBER_OUT).unwrap();
    assert_eq!(out.len(), MAX_MEMBER_OUT);
}

#[test]
fn text_files_decode_as_their_charset_says() {
    let t = text("notiz.txt", "text/plain", "Gr\u{fc}\u{df}e".as_bytes()).unwrap();
    assert_eq!(t, "Gr\u{fc}\u{df}e");
    // Windows-1252 bytes: no error, and the ASCII parts survive whatever `guess` decides.
    let t = text("alt.csv", "", b"Gr\xfc\xdfe, das dauerte l\xe4nger;betrag;12,50").unwrap();
    assert!(t.contains("betrag;12,50"), "{t}");
    // A kind nobody reads: no text, no error.
    assert_eq!(text("bild.png", "image/png", &[1, 2, 3]).unwrap(), "");
}

#[test]
fn long_text_is_cut_at_the_cap() {
    let long = "a".repeat(MAX_TEXT + 1000);
    let t = text("l.log", "", long.as_bytes()).unwrap();
    assert_eq!(t.len(), MAX_TEXT);
}

#[test]
fn inline_runs_do_not_split_a_word() {
    // Word splits a run wherever it pleases; only block ends separate words.
    let doc = br#"<w:document xmlns:w="x"><w:body><w:p><w:r><w:t>In</w:t></w:r><w:r><w:t>voice</w:t></w:r></w:p><w:p><w:r><w:t>zwei</w:t></w:r></w:p></w:body></w:document>"#;
    let zip = zip_of(&[("word/document.xml", 8, doc)]);
    let text = text("a.docx", "", &zip).unwrap();
    assert_eq!(text.trim(), "Invoice zwei");
}

#[test]
fn cdata_is_read_too() {
    let doc = br#"<sst><si><t>vor</t></si><si><![CDATA[Im Vertrag <steht>]]></si></sst>"#;
    let zip = zip_of(&[("xl/sharedStrings.xml", 8, doc)]);
    let text = text("a.xlsx", "", &zip).unwrap();
    assert!(text.contains("Im Vertrag <steht>"), "{text}");
}

#[test]
fn an_end_record_signature_in_a_comment_leads_nowhere() {
    let mut zip = zip_of(&[("word/document.xml", 8, DOC)]);
    // Junk after the record, holding the record's own signature: not a candidate that counts.
    zip.extend(b"trailing junk PK\x05\x06 and more");
    let text = text("a.docx", "", &zip).unwrap();
    assert!(text.contains("Rechnung 2026"), "{text}");
}

#[test]
fn a_document_without_its_main_part_is_refused() {
    let zip = zip_of(&[("word/styles.xml", 8, b"<w:styles xmlns:w=\"x\"/>")]);
    assert!(text("a.docx", "", &zip).is_err());
    let zip = zip_of(&[("unrelated.txt", 0, b"hello")]);
    assert!(text("a.pptx", "", &zip).is_err());
}

#[test]
fn the_text_cap_counts_characters() {
    let long = "\u{e9}".repeat(MAX_TEXT + 5_000);
    let t = text("l.log", "", long.as_bytes()).unwrap();
    assert_eq!(t.chars().count(), MAX_TEXT);
}

#[test]
fn sheet_cells_stay_apart() {
    // Inline strings in adjacent cells: neither </t>, </is> nor </v> carries whitespace.
    let doc = br#"<worksheet><sheetData><row><c><is><t>Alpha</t></is></c><c><is><t>Beta</t></is></c></row></sheetData></worksheet>"#;
    let zip = zip_of(&[("xl/worksheets/sheet1.xml", 8, doc)]);
    let text = text("a.xlsx", "", &zip).unwrap();
    assert_eq!(text.trim(), "Alpha Beta");
}

#[test]
fn an_end_record_pointing_past_the_end_is_passed_over() {
    // count says there are entries, the directory's offset is near the 32-bit ceiling:
    // no candidate to believe, and no arithmetic on it that could overflow.
    let mut zip = zip_of(&[("word/document.xml", 8, DOC)]);
    let n = zip.len();
    zip[n - 6..n - 2].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
    assert!(text("a.docx", "", &zip).is_err());
}
