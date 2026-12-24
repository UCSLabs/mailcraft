// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A picture the HTML names but the reading pane draws in none of the message's looks (#2806: in
//! a `<template>`, hidden by an attribute or a style, past the most blocks it lays out) is listed
//! as an attachment, so that no file is hidden by what the body says of it (AU3-15).

use proptest::prelude::*;

use crate::search::Query;
use crate::shown::{remembered, remembered_ids, shown_ids};
use crate::{Attachment, Body, Condition, Message};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
const ID: &str = "logo@a.example";
const IMG: &str = "<img src=\"cid:logo@a.example\">";

/// A message of `html` with an inline PNG whose `Content-ID` is [`ID`].
fn message(html: &str) -> Message {
    let logo = Attachment { content_id: ID.into(), inline: true, ..Attachment::new("logo.png", "image/png", PNG.to_vec()) };
    Message { body: Body { text: String::new(), html: Some(html.into()) }, attachments: vec![logo], ..Default::default() }
}

/// Whether the picture is listed: in the list, the paperclip, `has:attachment` and a rule's "has
/// an attachment", which must agree.
fn listed(html: &str) -> bool {
    let m = message(html);
    let all = [
        m.listed_attachments().count() == 1,
        m.has_attachments(),
        Query::parse("has:attachment").matches(&m, 0),
        Condition::HasAttachment.matches(&m),
        !shown_ids(html).shows(ID),
    ];
    assert!(all.iter().all(|x| *x == all[0]), "{all:?}: {}", html.get(..200).unwrap_or(html));
    all[0]
}

#[test]
fn a_picture_hidden_in_every_look_is_listed() {
    let mut wrong = Vec::new();
    for html in [
        format!("<template>{IMG}</template>"),
        format!("<div hidden>{IMG}</div>"),
        "<img hidden src=\"cid:logo@a.example\">".into(),
        format!("<div style=\"display:none\">{IMG}</div>"),
        "<img style=\"display:none\" src=\"cid:logo@a.example\">".into(),
        format!("<style>.h {{ display: none }}</style><p class=h>{IMG}</p>"),
        format!("<div style=\"display:none;mso-hide:all\"><table><tr><td>{IMG}</td></tr></table></div>"),
        format!("<table><tr><td>Hello</td><td style=\"display:none\">{IMG}</td></tr></table>"),
        format!("<table><tr hidden><td>{IMG}</td></tr><tr><td>Hello</td></tr></table>"),
        // Two ways of hiding it, one in each look of the message.
        format!("<style>.h {{ display: none }} @media (max-width: 600px) {{ p {{ color: red }} }}</style><p class=h>{IMG}</p>"),
        // Hidden, whatever size it says it has.
        "<div hidden><img width=1 height=1 src=\"cid:logo@a.example\"></div>".into(),
        "<img hidden width=1 height=1 src=\"cid:logo@a.example\">".into(),
        // Past the most blocks the pane lays out.
        format!("{}{IMG}", "<p>x</p>".repeat(mailcraft_html::MAX_BLOCKS)),
    ] {
        if !listed(&html) {
            wrong.push(html.get(..120).unwrap_or(&html).to_string());
        }
    }
    assert!(wrong.is_empty(), "drawn in no look, and not listed:\n{}", wrong.join("\n"));
}

#[test]
fn a_picture_some_look_draws_and_a_spacer_are_not_listed() {
    for html in [
        IMG.to_string(),
        // Hidden in the wide pane, drawn in the narrow one; and the other way round.
        format!("<style>.n {{ display: none }} @media (max-width: 600px) {{ .n {{ display: block }} }}</style><div class=n>{IMG}</div>"),
        format!("<style>@media (max-width: 600px) {{ .w {{ display: none }} }}</style><div class=w>{IMG}</div>"),
        // Hidden in one place, drawn in another.
        format!("<div style=\"display:none\">{IMG}</div><p>{IMG}</p>"),
        // Beside what is hidden.
        format!("<div style=\"display:none\">Preview text</div><p>{IMG}</p>"),
        "<img width=1 height=1 src=\"cid:logo@a.example\">".into(),
    ] {
        assert!(!listed(&html), "{html}");
    }
}

/// With more looks than are told apart, the picture none of those read draws is listed, yet it is
/// one the pane may draw: it is brought in with the body.
#[test]
fn past_the_most_looks_a_hidden_picture_is_listed_and_may_still_be_drawn() {
    let rules: String = (0..40).map(|i| format!("@media (max-width: {}px) {{ .x{i} {{ color: red }} }}", 300 + i * 10)).collect();
    let html = format!("<style>.h {{ display: none }} {rules}</style><p class=h>{IMG}</p>");
    assert!(listed(&html));
    let ids = shown_ids(&html);
    assert!(!ids.is_whole() && ids.may_show(ID) && !ids.may_show(""));
    let whole = shown_ids(&format!("<p hidden>{IMG}</p>"));
    assert!(whole.is_whole() && !whole.may_show(ID));
}

/// What a body shows is worked out once and stays right for another body.
#[test]
fn what_is_remembered_is_the_bodys_own() {
    let (drawn, hidden) = (format!("<p>{IMG}</p><p>one</p>"), format!("<p hidden>{IMG}</p><p>one</p>"));
    for _ in 0..3 {
        assert!(!listed(&drawn) && listed(&hidden));
    }
    assert_eq!(shown_ids(&drawn), shown_ids(&drawn.clone()));
}

#[test]
fn the_ids_remembered_stay_within_their_budget() {
    let key = |i: usize| remembered::key("", &i.to_string(), std::iter::empty());
    let ids = shown_ids(&(0..2_000).map(|i| format!("<img src=\"cid:{i}@{}\">", "x".repeat(200))).collect::<String>());
    let mut cache = remembered_ids::Cache::default();
    for i in 0..200 {
        cache.put(key(i), ids.clone());
        assert!(cache.bytes() <= remembered_ids::BUDGET, "{}", cache.bytes());
        // The first is used all along: it stays.
        assert!(cache.get(&key(0)).is_some_and(|kept| kept == ids) && cache.get(&key(i)).is_some());
    }
    assert!(cache.get(&key(1)).is_none());
    // The same body again is counted once.
    let before = cache.bytes();
    cache.put(key(199), ids);
    assert_eq!(cache.bytes(), before);
}

/// Whether some look of `html` draws the part [`ID`] names, laid out as the pane lays it out.
fn drawn(html: &str) -> bool {
    let (envs, every) = mailcraft_html::media_envs(&mailcraft_html::media_lists(html));
    assert!(every);
    envs.iter().any(|env| {
        let blocks = mailcraft_html::parse_in(html, env).blocks;
        mailcraft_html::images(&blocks).iter().any(|b| matches!(&b.kind, mailcraft_html::BlockKind::Image { src, .. } if src == "cid:logo@a.example"))
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]
    /// Tag soup that hides things: the picture is listed exactly when no look draws it.
    #[test]
    fn a_picture_is_listed_exactly_when_no_look_draws_it(pieces in proptest::collection::vec(prop_oneof![
        Just(IMG), Just(IMG), Just(IMG), Just("<img hidden src=\"cid:logo@a.example\">"), Just("<img class=n src=\"cid:logo@a.example\">"),
        Just("<template>"), Just("</template>"), Just("<div hidden>"), Just("<div style=\"display:none\">"), Just("<div class=h>"),
        Just("<div class=n>"), Just("<div class=w>"), Just("<div>"), Just("</div>"), Just("</div>"), Just("<p class=h>"), Just("<p>"), Just("</p>"),
        Just("<span style=\"visibility:hidden\">"), Just("</span>"), Just("<table><tr><td class=h>"), Just("<td>"), Just("<tr hidden>"),
        Just("</td></tr></table>"), Just("<svg>"), Just("</svg>"), Just("Hello "), Just("<!--"), Just("-->"), Just("<b>"), Just("</b>"),
    ], 0..24)) {
        let html = format!(
            "<style>.h {{ display: none }} .n {{ display: none }} @media (max-width: 600px) {{ .n {{ display: block }} .w {{ display: none }} }}</style>{}",
            pieces.concat()
        );
        prop_assert_eq!(listed(&html), !drawn(&html), "{}", html);
    }
}
