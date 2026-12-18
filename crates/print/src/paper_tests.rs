// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The papers a print is laid out for (#32): their names, sizes and what the printer is told.
use super::*;

/// The MediaBox of a PDF's first page, as its four numbers.
pub(crate) fn media_box(pdf: &[u8]) -> [f32; 4] {
    let text = String::from_utf8_lossy(pdf);
    let at = text.find("/MediaBox [").unwrap() + "/MediaBox [".len();
    let end = at + text[at..].find(']').unwrap();
    let numbers: Vec<f32> = text[at..end].split_whitespace().map(|n| n.parse().unwrap()).collect();
    [numbers[0], numbers[1], numbers[2], numbers[3]]
}

pub(crate) fn fonts() -> Fonts {
    bundled(Vec::new()).unwrap()
}

pub(crate) fn doc(html: &str) -> Doc {
    Doc { title: "Quarterly figures".into(), blocks: mailcraft_html::parse(html), ..Doc::default() }
}

#[test]
fn every_paper_has_its_name_and_size() {
    let inch = 72.0;
    let mm = 72.0 / 25.4;
    let sizes: Vec<(PaperName, f32, f32, &str)> = vec![
        (PaperName::A4, 210.0 * mm, 297.0 * mm, "A4"),
        (PaperName::Letter, 8.5 * inch, 11.0 * inch, "Letter"),
        (PaperName::Legal, 8.5 * inch, 14.0 * inch, "Legal"),
        (PaperName::A5, 148.0 * mm, 210.0 * mm, "A5"),
    ];
    for (name, width, height, media) in sizes {
        let paper = name.paper();
        assert!((paper.width - width).abs() < 0.01 && (paper.height - height).abs() < 0.01, "{name:?}: {paper:?}");
        assert_eq!(name.media(), media);
        assert_eq!(PaperName::parse(name.key()), Some(name));
    }
    assert_eq!(Paper::LEGAL, Paper { width: 612.0, height: 1008.0 });
}

#[test]
fn paper_names_are_read_in_any_case_and_nothing_else_is() {
    assert_eq!(PaperName::parse("LEGAL"), Some(PaperName::Legal));
    assert_eq!(PaperName::parse(" a5 "), Some(PaperName::A5));
    assert_eq!(PaperName::parse("Letter"), Some(PaperName::Letter));
    for bad in ["", "a3", "legal paper", "A 5", "tabloid"] {
        assert_eq!(PaperName::parse(bad), None, "{bad}");
    }
    assert_eq!(PaperName::for_region("us"), PaperName::Letter);
    assert_eq!(PaperName::for_region("DE"), PaperName::A4);
    assert_eq!(PaperName::default(), PaperName::A4);
}

#[test]
fn the_pdf_s_pages_are_the_paper_s_size() {
    for name in PaperName::ALL {
        let paper = name.paper();
        let (bytes, pages, _) = pdf(&[doc("<p>Hello</p>")], &fonts(), &Options { paper, ..Options::default() }).unwrap();
        assert_eq!(pages, 1);
        let [x, y, w, h] = media_box(&bytes);
        assert_eq!((x, y), (0.0, 0.0));
        assert!((w - paper.width).abs() < 0.01 && (h - paper.height).abs() < 0.01, "{name:?}: {w} × {h}");
    }
}

#[test]
fn a_longer_paper_holds_more_and_a_smaller_one_less() {
    let body: String = (1..=200).map(|n| format!("<p>Paragraph number {n} of the quarterly figures.</p>")).collect();
    let count = |name: PaperName| page_text(&[doc(&body)], &fonts(), &Options { paper: name.paper(), ..Options::default() }).unwrap().len();
    assert!(count(PaperName::Legal) < count(PaperName::Letter), "Legal is longer than Letter");
    assert!(count(PaperName::A5) > count(PaperName::A4), "A5 is half of A4");
}
