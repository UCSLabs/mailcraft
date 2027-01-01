// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use crate::{BlockKind, Env, images, parse_in};

/// The addresses, each with whether it is one openings are counted by: the test corpus of the list.
static CORPUS: &str = include_str!("../corpus/trackers.txt");

#[test]
fn the_corpus_is_told_apart() {
    let mut said = [0, 0];
    for line in CORPUS.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let (what, url) = line.split_once(' ').unwrap();
        assert!(matches!(what, "counts" | "shows"), "{line}");
        assert_eq!(is_tracker(url), what == "counts", "{url}");
        said[usize::from(what == "counts")] += 1;
    }
    assert!(said.iter().all(|n| *n >= 10), "{said:?}");
}

/// Every line of the list is read, has its source above it, and is tried by the corpus.
#[test]
fn every_line_of_the_list_is_read_and_tried() {
    let lines = LIST.lines().filter(|line| !line.trim().is_empty() && !line.starts_with('#')).count();
    assert_eq!(ENTRIES.len(), lines);
    let counted: Vec<&str> = CORPUS.lines().filter_map(|line| line.strip_prefix("counts ")).collect();
    for entry in ENTRIES.iter() {
        assert!(entry.start.starts_with('/'), "{} {}", entry.host, entry.start);
        // (An entry for any host says more than how a path begins.)
        assert!(entry.host != "*" || !entry.query.is_empty(), "{}", entry.start);
        assert!(
            counted.iter().any(|url| parts(url).is_some_and(|(host, rest)| entry.holds(&host, &rest))),
            "{} {} isn't in the corpus",
            entry.host,
            entry.start
        );
    }
    for part in LIST.split("\n\n").skip(1) {
        assert!(part.contains("# https://") || part.contains(": https://"), "no source: {part}");
    }
}

const COUNTS: &str = "https://abc.emltrk.com/abc?d=1";

fn read(html: &str, load: bool) -> (Vec<String>, Vec<String>) {
    let read = parse_in(html, &Env::default().with_trackers(load));
    let drawn = images(&read.blocks)
        .into_iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Image { src, .. } => Some(src.clone()),
            _ => None,
        })
        .collect();
    (drawn, read.trackers)
}

#[test]
fn a_tracking_picture_takes_no_place_and_is_counted() {
    let html = format!("<p>Hi</p><img src=\"https://shop.example/hat.png\" width=200><img src=\"{COUNTS}\" alt=\"x\">");
    assert_eq!(read(&html, false), (vec!["https://shop.example/hat.png".into()], vec![COUNTS.to_string()]));
    // The owner said to load them: one that can be seen is a picture like the others.
    assert_eq!(read(&html, true), (vec!["https://shop.example/hat.png".into(), COUNTS.into()], vec![COUNTS.to_string()]));
}

#[test]
fn pixels_and_hidden_ones_are_counted_each_once() {
    let pixel = "https://shop.example/open?id=7";
    for html in [
        format!("<img src=\"{pixel}\" width=1 height=1>"),
        format!("<img src=\"{pixel}\" style=\"width:0;height:0\"><img src=\"{pixel}\" width=1 height=1>"),
        format!("<div style=\"display:none\"><img src=\"{pixel}\" width=1 height=1></div>"),
        "<img src=\"//shop.example/open?id=7\" width=1>".to_string(),
        // The style's size, not the attribute's share.
        format!("<img src=\"{pixel}\" width=1 height=\"100%\" style=\"height:1px\">"),
        format!("<img src=\"{pixel}\" width=\"100%\" height=1 style=\"width:1px\">"),
    ] {
        for load in [false, true] {
            assert_eq!(read(&html, load), (Vec::new(), vec![pixel.to_string()]), "{html}");
        }
    }
    assert_eq!(read(&format!("<div style=\"display:none\"><img src=\"{COUNTS}\"></div>"), false).1, [COUNTS]);
}

/// One put far off the page, whatever its size, inline or by a style sheet.
#[test]
fn a_picture_off_the_page_is_counted() {
    let far = "https://shop.example/open.png";
    for html in [
        format!("<img src=\"{far}\" width=20 height=20 style=\"position:absolute;left:-9999px\">"),
        format!("<img src=\"{far}\" style=\"top:-5000px;position:fixed\">"),
        format!("<style>.o{{position:absolute;left:-9999px}}</style><img class=o src=\"{far}\" width=20>"),
        // Rules for other panes that have nothing to do with it change nothing.
        format!("<style>@media(max-width:600px){{p{{color:red}}}}</style><img src=\"{far}\" style=\"position:absolute;left:-9999px\">"),
    ] {
        assert_eq!(read(&html, false), (Vec::new(), vec![far.to_string()]), "{html}");
        assert_eq!(read(&html, true), (Vec::new(), vec![far.to_string()]), "nor is it seen when it is loaded: {html}");
    }
    // One that another look shows (a phone's, beside a desktop's) is left out here, and no tracker.
    let html = format!(
        "<style>.m{{position:absolute;left:-9999px}}@media(max-width:600px){{.m{{position:static}}}}</style><img class=m src=\"{far}\" width=300>"
    );
    assert_eq!(read(&html, false), (Vec::new(), Vec::new()));
    // Nor is one of a message with more looks than are tried: one of them may show it.
    let rules: String = (1..200).map(|i| format!("@media(max-width:{}px){{p{{color:red}}}}", i * 7)).collect();
    let html = format!("<style>{rules}</style><img src=\"{far}\" style=\"position:absolute;left:-9999px\">");
    assert_eq!(read(&html, false), (Vec::new(), Vec::new()));
    for style in ["left:-9999px", "position:absolute;left:-20px", "position:static;top:-9999px", "position:absolute;left:-9999px;left:0"] {
        assert_eq!(read(&format!("<img src=\"{far}\" width=20 style=\"{style}\">"), false).1, Vec::<String>::new(), "{style}");
    }
}

/// The message is read a second time only for a tracking picture that can be seen.
#[test]
fn only_one_that_can_be_seen_makes_another_read() {
    let reads = |html: &str| crate::parse_with_and_without_trackers(html, &Env::default()).len();
    assert_eq!(reads(&format!("<img src=\"{COUNTS}\">")), 2);
    assert_eq!(reads(&format!("<img src=\"{COUNTS}\" width=1 height=1><div style=\"display:none\"><img src=\"{COUNTS}\"></div>")), 1);
}

/// Of two sizes the last that is one counts, and a share of a height nobody said is the picture's own.
#[test]
fn a_size_in_pixels_said_last_is_a_pixel() {
    for said in [
        "width=1 style=\"height:100%;height:1px\"",
        "width=1 style=\"height:1px;height:-5%\"",
        "width=1 height=1 style=\"height:100%\"",
        "width=1 height=1 style=\"height:100%;height:auto\"",
        "height=1 style=\"width:100%;width:1px\"",
        "style=\"width:100%;width:0;height:0\"",
        "width=1 height=\"-5%\"",
        "height=1 width=\"-5%\"",
    ] {
        assert_eq!(read(&format!("<img src=\"https://shop.example/gap\" {said}>"), false).1.len(), 1, "{said}");
    }
}

/// A line, a spacer, a picture for another look, and what is in the message itself.
#[test]
fn what_nobody_counts_by_is_not_counted() {
    for html in [
        "<img src=\"https://shop.example/line.png\" width=600 height=1>",
        "<img src=\"https://shop.example/line.png\" width=\"100%\" height=1>",
        "<img src=\"https://shop.example/line.png\" style=\"width:100%;height:1px\">",
        "<img src=\"https://shop.example/line.png\" width=1 style=\"height:1px;height:100%\">",
        "<img src=\"https://shop.example/line.png\" height=1 style=\"width:1px;width:100%\">",
        "<img src=\"https://shop.example/photo.png\" style=\"height:1px;height:auto\">",
        "<img src=\"https://shop.example/gap.gif\" width=1 height=20>",
        "<img src=\"https://shop.example/phone.png\" width=300 style=\"display:none\">",
        "<img src=\"cid:pixel\" width=1 height=1>",
        "<img src=\"data:image/gif;base64,R0lGODlhAQABAAAAACw=\" width=1 height=1>",
        "<img width=1 height=1>",
    ] {
        assert_eq!(read(html, false).1, Vec::<String>::new(), "{html}");
    }
}

#[test]
fn a_flood_of_them_is_bounded() {
    let html: String = (0..MAX_TRACKERS * 3).map(|n| format!("<img src=\"https://shop.example/{n}\" width=1 height=1>")).collect();
    assert_eq!(read(&html, false).1.len(), MAX_TRACKERS);
}

/// The original under a reply takes none along.
#[test]
fn a_quote_takes_none_along() {
    let html = format!("<p>Hi</p><img src=\"{COUNTS}\" width=20 height=20>");
    assert!(!crate::quotable(&html).contains("emltrk"));
}

/// A width in pixels that a share or `auto` took the place of is no size any more.
#[test]
fn a_width_in_pixels_said_before_another_does_not_count() {
    for said in ["width:1px;width:100%;width:auto", "width:1px;width:auto", "width:1px;width:100%"] {
        assert_eq!(read(&format!("<img src=\"https://shop.example/photo.png\" style=\"{said}\">"), false).1, Vec::<String>::new(), "{said}");
    }
}
