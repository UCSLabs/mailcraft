// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The papers a print is laid out for (#32): their names, sizes and what the printer is told,
//! which way up, and the margins round the text.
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

#[test]
fn landscape_puts_every_paper_on_its_side() {
    assert_eq!(PaperName::Letter.sized(Orientation::Landscape), Paper { width: 792.0, height: 612.0 });
    assert_eq!(PaperName::Legal.sized(Orientation::Landscape), Paper { width: 1008.0, height: 612.0 });
    assert_eq!(PaperName::A5.sized(Orientation::Landscape), Paper { width: 595.28, height: 419.53 });
    assert_eq!(PaperName::A4.sized(Orientation::Landscape), Paper { width: 841.89, height: 595.28 });
    for name in PaperName::ALL {
        assert_eq!(name.sized(Orientation::Portrait), name.paper());
        let turned = name.sized(Orientation::Landscape);
        assert!(turned.width > turned.height, "{name:?} lies on its side");
        let (bytes, _, _) = pdf(&[doc("<p>Hello</p>")], &fonts(), &Options { paper: turned, ..Options::default() }).unwrap();
        let [_, _, w, h] = media_box(&bytes);
        assert!((w - turned.width).abs() < 0.01 && (h - turned.height).abs() < 0.01, "{name:?}: {w} × {h}");
    }
}

#[test]
fn orientations_are_read_in_any_case_and_nothing_else_is() {
    assert_eq!(Orientation::parse("Landscape"), Some(Orientation::Landscape));
    assert_eq!(Orientation::parse(" PORTRAIT "), Some(Orientation::Portrait));
    for bad in ["", "sideways", "land scape", "upright"] {
        assert_eq!(Orientation::parse(bad), None, "{bad}");
    }
    assert_eq!(Orientation::default(), Orientation::Portrait);
}

#[test]
fn a_page_on_its_side_holds_longer_lines_and_fewer_of_them() {
    let words: String = (1..=60).map(|n| format!("word{n} ")).collect();
    let body: String = (1..=120).map(|n| format!("<p>{n}: {words}</p>")).collect();
    let pages = |o: Orientation| page_text(&[doc(&body)], &fonts(), &Options { paper: PaperName::Letter.sized(o), ..Options::default() }).unwrap();
    let upright = pages(Orientation::Portrait);
    let turned = pages(Orientation::Landscape);
    let lines = |pages: &[String]| pages.iter().map(|p| p.lines().count()).sum::<usize>();
    assert!(lines(&turned) < lines(&upright), "longer lines: fewer of them");
    let first = |pages: &[String]| pages[0].lines().count();
    assert!(first(&turned) < first(&upright), "a shorter page holds fewer lines");
}

#[test]
fn margins_are_named_and_measured() {
    assert_eq!(Margins::ALL.map(Margins::points), [54.0, 36.0, 18.0]);
    assert_eq!(Margins::default(), Margins::Normal);
    assert_eq!(Options::default().margins, Margins::Normal);
    for m in Margins::ALL {
        assert_eq!(Margins::parse(&m.key().to_uppercase()), Some(m));
    }
    for bad in ["", "wide", "none", "0", "narrow margins"] {
        assert_eq!(Margins::parse(bad), None, "{bad}");
    }
}

#[test]
fn every_paper_upright_and_turned_holds_every_margin() {
    for name in PaperName::ALL {
        for orientation in Orientation::ALL {
            for margins in Margins::ALL {
                let paper = name.sized(orientation);
                assert!(layout::fits(paper, margins.points()), "{name:?} {orientation:?} {margins:?}");
                let options = Options { paper, margins, ..Options::default() };
                let (_, pages, _) = pdf(&[doc("<p>Hello</p>")], &fonts(), &options).unwrap();
                assert_eq!(pages, 1, "{name:?} {orientation:?} {margins:?}");
            }
        }
    }
}

/// The lines of text on the first page laid out with `margins`: where each starts and its
/// baseline, without the page number.
fn first_page(body: &str, margins: Margins) -> (Vec<layout::Page>, Vec<(f32, f32, String)>) {
    let options = Options { paper: Paper::LETTER, margins, page_label: "PageNumber{n}".into(), ..Options::default() };
    let mut faces = font::FaceSet::new(&fonts()).unwrap();
    let mut pictures = picture::Pictures::default();
    let pages = layout::pages(&[doc(body)], &mut faces, &mut pictures, &options);
    let runs = pages[0]
        .ops
        .iter()
        .filter_map(|op| match op {
            layout::Op::Text { x, y, text, .. } => Some((*x, *y, text.clone())),
            _ => None,
        })
        .collect();
    (pages, runs)
}

#[test]
fn narrower_margins_hold_more_on_a_line_and_on_a_page() {
    let words: String = (1..=80).map(|n| format!("word{n} ")).collect();
    let body: String = (1..=150).map(|n| format!("<p>{n}: {words}</p>")).collect();
    let count = |margins: Margins| {
        let options = Options { paper: Paper::LETTER, margins, ..Options::default() };
        let pages = page_text(&[doc(&body)], &fonts(), &options).unwrap();
        let lines: usize = pages.iter().map(|p| p.lines().count()).sum();
        (pages.len(), lines)
    };
    let (normal_pages, normal_lines) = count(Margins::Normal);
    let (narrow_pages, narrow_lines) = count(Margins::Narrow);
    let (least_pages, least_lines) = count(Margins::Minimum);
    assert!(least_lines < narrow_lines && narrow_lines < normal_lines, "more on each line: {least_lines} {narrow_lines} {normal_lines}");
    assert!(least_pages < narrow_pages && narrow_pages < normal_pages, "more on each page: {least_pages} {narrow_pages} {normal_pages}");
}

#[test]
fn the_text_keeps_inside_its_margins_and_the_page_number_in_the_bottom_one() {
    let words: String = (1..=80).map(|n| format!("word{n} ")).collect();
    let body: String = (1..=150).map(|n| format!("<p>{n}: {words}</p>")).collect();
    for margins in Margins::ALL {
        let m = margins.points();
        let (_, runs) = first_page(&body, margins);
        let (label, text): (Vec<_>, Vec<_>) = runs.into_iter().partition(|(_, _, t)| t.starts_with("PageNumber"));
        assert!(text.iter().all(|(x, y, _)| *x >= m - 0.01 && *y >= m && *y <= Paper::LETTER.height - m), "{margins:?}");
        let least_left = text.iter().map(|(x, _, _)| *x).fold(f32::MAX, f32::min);
        assert!((least_left - m).abs() < 0.5, "the text starts at the margin: {least_left} for {m}");
        let (x, y, _) = label.first().cloned().unwrap();
        assert!(y > Paper::LETTER.height - m && y < Paper::LETTER.height, "{margins:?}: the page number at {y}");
        assert!(x < Paper::LETTER.width - m, "{margins:?}");
    }
}
