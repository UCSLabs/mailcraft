// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use crate::{MAX_INPUT, corpus};

/// Every attribute in `html`, read back with the tokenizer: name and value.
fn attributes(html: &str) -> Vec<(String, String)> {
    Tokenizer::new(html)
        .filter_map(|t| match t {
            Token::Open(tag) => Some(tag.attributes().map(|(n, v)| (n.to_ascii_lowercase(), v)).collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn attribute_names(html: &str) -> Vec<String> {
    attributes(html).into_iter().map(|(n, _)| n).collect()
}

/// Every link and picture address in `html` is one that may be followed or shown.
fn addresses_are_safe(html: &str) -> bool {
    attributes(html).iter().all(|(n, v)| !matches!(n.as_str(), "href" | "src") || is_safe_url(v))
}

/// What never goes out, whatever came in.
fn assert_inert(out: &str, what: &str) {
    let lower = out.to_ascii_lowercase();
    for bad in ["<script", "<style", "<iframe", "<object", "<embed", "<svg", "<form", "<input", "<link", "<meta", "<base", "javascript:", "<!--"] {
        assert!(!lower.contains(bad), "{what}: {bad} in {}", out.get(..2000).unwrap_or(out));
    }
    assert!(addresses_are_safe(out), "{what}");
    for name in attribute_names(out) {
        assert!(!name.starts_with("on") && !["srcset", "background", "ping", "formaction", "hidden"].contains(&name.as_str()), "{what}: {name}");
    }
}

#[test]
fn layout_and_pictures_keep_their_look() {
    let html = "<table width=\"600\" cellpadding=\"0\" style=\"border-collapse:collapse\" bgcolor=\"#ffffff\"><tr>\
                <td align=\"center\" valign=\"top\" style=\"color:#336;font-family:Calibri\" colspan=\"2\"><img src=\"cid:logo@news.example\" width=\"120\" height=\"40\"></td></tr>\
                <tr><td><p class=\"MsoNormal\"><b>Five</b> <font color=\"#c00\" face=\"Arial\" size=\"2\">new</font> arrivals<br></p></td>\
                <td><ul><li>one</li><li>two</li></ul><a href=\"https://shop.example/a?b=1&amp;c=2\" id=\"Shop\">Shop</a></td></tr></table>";
    assert_eq!(quotable(html), html);
    // Unquoted values are quoted, names are lower case, and a remote picture of a size stays.
    assert_eq!(
        quotable("<P ALIGN=right>x</P><IMG SRC=https://example.org/a.png WIDTH=40>"),
        "<p align=\"right\">x</p><img src=\"https://example.org/a.png\" width=\"40\">"
    );
}

#[test]
fn only_the_body_goes() {
    let html = "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>T</title><style>.a{color:red}</style>\
                <link rel=stylesheet href=https://evil.example/x.css><base href=https://evil.example/></head>\
                <body bgcolor=#fff onload=\"x()\"><p>Hello</p></body></html>";
    assert_eq!(quotable(html), "<p>Hello</p>");
    // Without a body, the whole document; a head with no end goes all the same.
    assert_eq!(quotable("<p>a</p>"), "<p>a</p>");
    assert_eq!(quotable("<head><title>t</title><p>gone"), "");
    assert_eq!(quotable("before<body>after<body>again"), "afteragain");
}

#[test]
fn what_runs_or_embeds_goes_with_its_content() {
    for (html, kept) in [
        ("a<script>alert(1)</script>b", "ab"),
        ("a<SCRIPT src=https://evil.example/x.js></SCRIPT>b", "ab"),
        ("a<style>p{color:red}</style>b", "ab"),
        ("a<iframe src=https://evil.example>fallback</iframe>b", "ab"),
        ("a<object data=x.swf><param name=a value=b>fallback</object>b", "ab"),
        ("a<embed src=x.swf>b", "ab"),
        ("a<applet code=x>fallback</applet>b", "ab"),
        ("a<frameset><frame src=x></frameset>b", "ab"),
        ("a<svg><image href=https://evil.example/s.png /></svg>b", "ab"),
        ("a<math><mi>x</mi></math>b", "ab"),
        ("a<template><img src=https://evil.example/t.png></template>b", "ab"),
        ("a<noscript><img src=https://evil.example/n.png></noscript>b", "ab"),
        ("a<button>Press</button><select><option>1<option>2</select><textarea>t</textarea><input value=v>b", "ab"),
        ("a<link rel=preload href=x><meta http-equiv=refresh content=0><base href=x>b", "ab"),
        ("a<!-- <img src=https://evil.example/c.png> -->b<!--[if mso]><p>word</p><![endif]-->", "ab"),
    ] {
        assert_eq!(quotable(html), kept, "{html}");
    }
    // A form's own tag goes and its controls with it; what it lays out stays.
    assert_eq!(quotable("<form action=https://evil.example/c><p>Text</p><input name=x></form>"), "<p>Text</p>");
    // Unknown elements lose their tags and keep their text.
    assert_eq!(quotable("<o:p>x</o:p><marquee>m</marquee><video src=v.mp4>fallback</video>"), "xmfallback");
}

#[test]
fn what_the_sender_hid_goes_with_its_content() {
    for (html, kept) in [
        ("a<div style=\"display:none\">preheader <b>x</b></div>b", "ab"),
        ("a<span style=\"VISIBILITY: hidden\">x</span>b", "ab"),
        ("a<div style=\"max-height:0;overflow:hidden\">x</div>b", "ab"),
        ("a<div hidden><div>inner</div>still hidden</div>b", "ab"),
        ("a<img src=\"cid:x\" hidden>b", "ab"),
        ("a<o:p style=\"display:none\">x</o:p>b", "ab"),
    ] {
        assert_eq!(quotable(html), kept, "{html}");
    }
    // An element whose end tag is left out ends where the next one starts.
    assert_eq!(quotable("<p hidden>x<p>y</p>"), "<p>y</p>");
    assert_eq!(quotable("<table><tr><td hidden>x<td>y</td></tr></table>"), "<table><tr><td>y</td></tr></table>");
    assert_eq!(quotable("<ul><li style=display:none>x<li>y</ul>"), "<ul><li>y</li></ul>");
    assert_eq!(
        quotable("<table><tr><td>a</td><td hidden>x</tr><tr><td>b</td></tr></table>"),
        "<table><tr><td>a</td></tr><tr><td>b</td></tr></table>"
    );
}

#[test]
fn attributes_go_by_list() {
    assert_eq!(quotable("<p onclick=\"x()\" OnMouseOver=y id=a data-x=1 xmlns=z>t</p>"), "<p id=\"a\">t</p>");
    assert_eq!(quotable("<td background=\"https://evil.example/bg.gif\" bgcolor=#eee>t</td>"), "<td bgcolor=\"#eee\">t</td>");
    assert_eq!(quotable("<img src=cid:a srcset=\"https://evil.example/2x.png 2x\" loading=lazy>"), "<img src=\"cid:a\">");
    assert_eq!(quotable("<a href=mailto:a@example.org ping=https://evil.example/p target=_blank>m</a>"), "<a href=\"mailto:a@example.org\">m</a>");
    // The first of a name counts.
    assert_eq!(quotable("<p align=left align=right>t</p>"), "<p align=\"left\">t</p>");
    // Values are escaped again.
    assert_eq!(quotable("<p lang='say \"hi\" &amp; <go>'>t</p>"), "<p lang=\"say &quot;hi&quot; &amp; &lt;go&gt;\">t</p>");
}

#[test]
fn links_lead_only_where_links_may() {
    for bad in
        ["javascript:alert(1)", "  JAVA&#9;SCRIPT&#58;alert(1)", "vbscript:x", "data:text/html,x", "file:///etc/passwd", "/relative", "ms-msdt:x"]
    {
        assert_eq!(quotable(&format!("<a href=\"{bad}\">t</a>")), "<a>t</a>", "{bad}");
    }
    for good in ["https://example.org/", "http://example.org", "mailto:a@example.org", "tel:+15550100"] {
        assert_eq!(quotable(&format!("<a href=\"{good}\">t</a>")), format!("<a href=\"{good}\">t</a>"));
    }
    // `href` belongs to links only.
    assert_eq!(quotable("<div href=https://example.org>t</div>"), "<div>t</div>");
}

#[test]
fn pictures_from_the_message_or_the_web_and_never_trackers() {
    for gone in [
        "<img src=\"https://evil.example/p.gif\" width=\"1\" height=\"1\">",
        "<img src=\"https://evil.example/p.gif\" width=2>",
        "<img src=\"https://evil.example/p.gif\" style=\"width:1px;height:1px\">",
        "<img src=\"https://evil.example/p.gif\" height=\"0\">",
        "<img src=\"data:image/gif;base64,R0lGOD\">",
        "<img src=\"file:///c:/secret.png\">",
        "<img src=\"\\\\evil.example\\share\\s.png\">",
        "<img src=\"javascript:x\">",
        "<img alt=no-address>",
        "<img src=\"https://evil.example/x.png\" style=\"display:none\">",
    ] {
        assert_eq!(quotable(gone), "", "{gone}");
    }
    // (One in the message too small to see isn't drawn either.)
    assert_eq!(quotable("<img src=\"cid:dot\" width=1>"), "");
    assert_eq!(quotable("<img src=\"HTTPS://example.org/hero.jpg\" width=600>"), "<img src=\"HTTPS://example.org/hero.jpg\" width=\"600\">");
    // An address is read the way the reading pane reads it, and carried that way.
    assert_eq!(quotable("<img src=\"//example.org/a.png\">"), "<img src=\"https://example.org/a.png\">");
    assert_eq!(quotable("<img src=\" https://example.org/\r\nb.png\">"), "<img src=\"https://example.org/b.png\">");
}

#[test]
fn styles_that_fetch_or_run_go_whole() {
    for bad in [
        "background:url(https://evil.example/bg.gif)",
        "background: URL ( 'x' )",
        "background:u\\72l(x)",
        "background:\\75 rl(x)",
        "background:u/**/rl(x)",
        "width:expression(alert(1))",
        "@import 'x'",
        "behavior:url(x.htc)",
        "-moz-binding:url(x)",
        "background-image:image-set('x' 1x)",
        "x:java\tscript:alert(1)",
    ] {
        assert_eq!(quotable(&format!("<p style=\"{bad}\">t</p>")), "<p>t</p>", "{bad}");
    }
    assert_eq!(quotable("<p style=\"color:#336;font-family:'Segoe UI'\">t</p>"), "<p style=\"color:#336;font-family:&#39;Segoe UI&#39;\">t</p>");
}

#[test]
fn text_is_escaped_again() {
    assert_eq!(quotable("a &lt;script&gt; &amp; b < c &nbsp;\u{e9}"), "a &lt;script&gt; &amp; b &lt; c \u{a0}\u{e9}");
    // `xmp` is raw text: its markup is text, shown as such.
    assert_eq!(quotable("<xmp><b>x</b></xmp>"), "&lt;b&gt;x&lt;/b&gt;");
    assert_eq!(quotable("\r\nline\r\n"), "\r\nline\r\n");
}

#[test]
fn tags_left_open_are_closed_and_stray_ends_dropped() {
    assert_eq!(quotable("<b><i>x"), "<b><i>x</i></b>");
    assert_eq!(quotable("x</b></div></table>"), "x");
    assert_eq!(quotable("<b><i>x</b>y</i>"), "<b><i>x</i></b>y");
    assert_eq!(quotable("<p>a<p>b<div>c</div>"), "<p>a</p><p>b</p><div>c</div>");
    assert_eq!(quotable("<ul><li>a<li>b</ul>"), "<ul><li>a</li><li>b</li></ul>");
    assert_eq!(quotable("<table><tr><td>a<td>b<tr><td>c</table>x"), "<table><tr><td>a</td><td>b</td></tr><tr><td>c</td></tr></table>x");
    // An end tag inside a cell doesn't reach out of the cell.
    assert_eq!(quotable("<div><table><tr><td>a</div>b</td></tr></table></div>"), "<div><table><tr><td>ab</td></tr></table></div>");
    // Void elements are never closed.
    assert_eq!(quotable("a<br>b<hr><wbr></br>"), "a<br>b<hr><wbr>");
}

#[test]
fn nesting_is_capped() {
    let deep = format!("{}x{}", "<div>".repeat(10_000), "</div>".repeat(10_000));
    let out = quotable(&deep);
    assert_eq!(out.matches("<div>").count(), MAX_DEPTH);
    assert_eq!(out.matches("</div>").count(), MAX_DEPTH);
    assert!(out.contains('x'));
}

#[test]
fn quoting_again_changes_nothing() {
    for (name, html) in corpus::messages() {
        let once = quotable(html);
        assert_eq!(quotable(&once), once, "{name}");
    }
}

#[test]
fn the_corpus_keeps_its_text_and_loses_its_trackers() {
    for (name, html) in corpus::messages() {
        let out = quotable(html);
        assert_inert(&out, name);
        // What a reader sees of it is the same (the pictures in the message drawn, not described).
        assert_eq!(crate::quote_to_text(&out), crate::quote_to_text(html), "{name}");
    }
    let remote = quotable(corpus::HOSTILE_REMOTE);
    assert!(!remote.contains("evil.example/pixel.gif") && !remote.contains("HIDDEN-ONE") && !remote.contains("phone home.</p><script"));
    for kept in ["VISIBLE-ONE", "VISIBLE-THREE", "VISIBLE-FOUR", "VISIBLE-FIVE", "https://evil.example/plain.gif", "https://evil.example/click"] {
        assert!(remote.contains(kept), "{kept}: {remote}");
    }
    for gone in [
        "url(",
        "body-bg",
        "attr-bg",
        "table-bg",
        "onload",
        "payload",
        "frame.html",
        "set-1x",
        "input.gif",
        "collect",
        "noscript.gif",
        "template.gif",
    ] {
        assert!(!remote.contains(gone), "{gone}: {remote}");
    }
}

#[test]
fn the_hostile_corpus_stays_inert_and_bounded() {
    for (name, html) in corpus::hostile() {
        let out = quotable(&html);
        assert_inert(&out, name);
        assert!(out.len() <= html.len().min(MAX_INPUT).saturating_mul(6).saturating_add(MAX_DEPTH * 16), "{name}");
    }
}

#[test]
fn hostile_runs_are_linear() {
    for s in ["<".repeat(300_000), "<a ".repeat(100_000), "<div hidden>".repeat(100_000), "<p>".repeat(200_000), "<td>".repeat(200_000)] {
        let out = quotable(&s);
        assert!(out.len() <= s.len().saturating_mul(6));
    }
}

proptest::proptest! {
    #[test]
    fn any_input_quotes_without_anything_that_runs(s in "[<>/!a-z =\"'&;:()\\\\-]{0,120}") {
        let out = quotable(&s);
        let lower = out.to_ascii_lowercase();
        proptest::prop_assert!(!lower.contains("<script") && !lower.contains("<style") && !lower.contains("<iframe"), "{}", out);
        proptest::prop_assert!(attribute_names(&out).iter().all(|n| !n.starts_with("on")), "{}", out);
    }

    #[test]
    fn tag_soup_quotes_without_anything_that_runs(parts in proptest::collection::vec(proptest::sample::select(vec![
        "<script>", "</script>", "<style>", "<iframe>", "<svg>", "<p>", "</p>", "<div hidden>", "</div>", "<td>", "<tr>", "<table>", "</table>",
        "<a href='javascript:x'>", "<img src=x onerror=y>", "<!--", "-->", "<body>", "x", "<", ">", "\"", "'", "<b onclick=", "<textarea>",
        "</textarea>", "<xmp>", "</xmp>", "<SCRIPT ", "<scr", "ipt>", "<style ", "&lt;script&gt;",
    ]), 0..40)) {
        let s: String = parts.concat();
        let out = quotable(&s);
        let lower = out.to_ascii_lowercase();
        proptest::prop_assert!(!lower.contains("<script") && !lower.contains("<style") && !lower.contains("<iframe"), "{} -> {}", s, out);
        proptest::prop_assert!(addresses_are_safe(&out), "{} -> {}", s, out);
        proptest::prop_assert!(attribute_names(&out).iter().all(|n| !n.starts_with("on")), "{}", out);
    }
}

/// #598: what the sender hid with a style sheet goes with its content, and the sheet is not carried.
#[test]
fn what_a_style_sheet_hid_is_not_carried() {
    let html = "<style>.pre{display:none}.m{visibility:hidden}</style><div class=pre>PREHEADER</div><p class=m>MOBILE</p><p class=x>KEPT</p>";
    let out = quotable(html);
    assert!(out.contains("KEPT") && !out.contains("PREHEADER") && !out.contains("MOBILE") && !out.contains("<style"), "{out}");
    assert_eq!(quotable(&out), out);
}

/// #1652: the picture an HTML signature can't be saved with, as its address is written.
#[test]
fn a_signature_names_the_first_picture_that_is_a_file_here() {
    let found = |html: &str| signature_file_picture(html);
    for src in [
        "logo.png",
        "images/a:b.png",
        "/images/logo.png",
        "./logo.png",
        "file:///home/priya/badge.png",
        "FILE:logo.png",
        "fi\nle:///logo.png",
        r"C:\Signatures\logo.png",
        "c:/logo.png",
        r"\\server\share\logo.png",
        "///share/logo.png",
        "Standard_files/image001.png",
    ] {
        let html = format!("<p>Priya</p><img src=\"https://lumen.example/a.png\"><table><tr><td><img alt=\"Logo\" src=\"{src}\"></td></tr></table>");
        assert_eq!(found(&html).as_deref(), Some(src));
        assert!(!signature_html(&html, None).contains("Logo"), "{src} is not sent");
    }
    assert_eq!(found("<img src=\"one.png\"><img src=\"two.png\">").as_deref(), Some("one.png"));
    assert_eq!(found("<img src=\"a&amp;b.png\">").as_deref(), Some("a&b.png"));
}

/// What goes out, what has no address, and what would not be sent from the web either is no
/// reason to refuse a signature.
#[test]
fn a_signature_with_no_picture_from_a_file_names_none() {
    for html in [
        "",
        "<p>logo.png</p><a href=\"logo.png\">logo</a>",
        "<img src=\"https://lumen.example/logo.png\"><img src=\"HTTP://lumen.example/logo.png\"><img src=\"//lumen.example/logo.png\">",
        "<img src=\"cid:logo\"><img src=\"data:image/png;base64,AAAA\"><img src=\"data:nonsense\">",
        "<img><img src=\"\"><img src=\" \">",
        "<!-- <img src=\"logo.png\"> --><template><img src=\"logo.png\"></template><noscript><img src=\"logo.png\"></noscript>",
        "<!--[if gte vml 1]><v:imagedata src=\"Standard_files/image001.png\"/><![endif]-->",
        "<img hidden src=\"logo.png\"><img style=\"display:none\" src=\"logo.png\"><div hidden><img src=\"logo.png\"></div>",
        "<style>.no{display:none}</style><img class=\"no\" src=\"logo.png\">",
        "<img width=\"1\" height=\"1\" src=\"spacer.gif\">",
        "<img src=\"logo.png\"><body><p>Priya</p></body>",
    ] {
        assert_eq!(signature_file_picture(html), None, "{html}");
    }
}

/// `html` as the owner's signature goes out.
fn signed(html: &str) -> String {
    signature_html(html, None)
}

/// #1652: what a signature's style sheet says of its elements goes out on them, so that it keeps
/// its look and can't give one to the rest of the message.
#[test]
fn a_signature_keeps_the_look_its_style_sheet_gives_it() {
    let html = "<style>.card { color:#1f4e79; font-weight:bold }</style>\n<div class=\"card\">Northwind Studio</div>\n<div>Priya Raman</div>";
    let out = signed(html);
    assert_eq!(out.trim(), "<div style=\"color:#1f4e79;font-weight:bold\" class=\"card\">Northwind Studio</div>\n<div>Priya Raman</div>");
    assert_eq!(signed(&out), out, "cleaned again, it stays as it is");
    // Mail being quoted carries nothing of its sheets, as before.
    assert!(!quotable(html).contains("color"));
}

/// The order of the cascade: specificity, the element's own `style`, then `!important`.
#[test]
fn a_signatures_own_styles_and_important_rules_keep_their_order() {
    let html = "<style>td.a{color:red;padding:4px} td{color:green;width:50px!important} #x{margin:0}</style>\
                <table><tr><td id=\"x\" class=\"a\" style=\"color:blue;width:10px\">Priya</td><td>Raman</td></tr></table>";
    let out = signed(html);
    assert!(out.contains("<td style=\"color:red;padding:4px;margin:0;color:blue;width:10px;width:50px\""), "{out}");
    assert!(out.contains("<td style=\"color:green;width:50px\">Raman"), "{out}");
}

/// Declarations MailCraft itself has no use for are the recipient's to show; those that load or
/// run something, and Word's notes to itself, go nowhere.
#[test]
fn a_signatures_sheet_is_carried_beyond_what_is_drawn_here_and_never_loads_anything() {
    let html = "<style><!--\r\n@page WordSection1 {size:612.0pt 792.0pt;}\r\n@font-face {font-family:Calibri; src:url(https://t.example/f.woff)}\r\n\
                P.MsoNormal {mso-style-parent:\"\"; margin:0cm;\r\n letter-spacing:.5pt; font-family:\"Calibri\",sans-serif}\r\n\
                .MsoNormal {background:#eef url(https://t.example/p.png) no-repeat; list-style:url(https://t.example/l.png); --brand:red;\
                behavior:url(x.htc); cursor:u\\72l(https://t.example/c)}\r\n--></style>\
                <p class=MsoNormal>Priya Raman</p>";
    let out = signed(html);
    for kept in ["margin:0cm", "letter-spacing:.5pt", "font-family:&quot;Calibri&quot;,sans-serif", "#eef"] {
        assert!(out.contains(kept), "{kept} missing from {out}");
    }
    for gone in ["t.example", "url", "mso-style", "--brand", "behavior", "@", "cursor"] {
        assert!(!out.contains(gone), "{gone} in {out}");
    }
}

/// Two declarations that are safe apart don't load anything together.
#[test]
fn a_signatures_declarations_make_nothing_risky_together() {
    let out = signed(
        "<style>p{color:ur/*;font-size:*/l(https://t.example/x)}</style><p style=\"letter-spacing:ur/*;font-size:*/l(https://t.example/y)\">Priya</p>",
    );
    assert!(!out.contains("t.example"), "{out}");
}

/// What a sheet hides is not sent, and what it says for another window than the one the signature
/// was written in is left out.
#[test]
fn a_signature_is_read_in_a_wide_light_window() {
    let html = "<style>.no{display:none} p{color:navy} @media (max-width:400px){p{color:red}} @media (prefers-color-scheme:dark){p{color:white}} \
                @media print{p{color:black}} a:hover{color:lime} a:link{color:teal}</style>\
                <p>Priya</p><p class=\"no\">Hidden</p><a href=\"https://lumen.example\">Lumen</a>";
    let out = signed(html);
    assert_eq!(out, "<p style=\"color:navy\">Priya</p><a style=\"color:teal\" href=\"https://lumen.example\">Lumen</a>");
}

/// The `<body>` is not carried; what its text took over from it is.
#[test]
fn a_signatures_body_leaves_its_text_look() {
    let html = "<html><head><style>BODY{font-family:Georgia;margin:40px;width:800px} p{margin:0}</style></head>\
                <body style=\"color:#333;padding:9px\"><p>Priya</p></body></html>";
    assert_eq!(signed(html), "<div style=\"font-family:Georgia;color:#333\"><p style=\"margin:0\">Priya</p></div>");
    assert_eq!(signed("<body style=\"margin:0\"><p>Priya</p></body>"), "<p>Priya</p>");
    assert_eq!(quotable(html), "<p>Priya</p>");
}

/// A piece pasted out of a page has no `<body>`, and a browser makes one, so what the sheet says of
/// it counts all the same.
#[test]
fn a_signature_without_a_body_keeps_what_its_sheet_says_of_one() {
    assert_eq!(
        signed("<style>body{font-family:Arial;margin:9px} body > p{color:#333}</style><p>Regards</p>Priya"),
        "<div style=\"font-family:Arial\"><p style=\"color:#333\">Regards</p>Priya</div>"
    );
    // Nothing is put around one whose sheet says nothing of it, or that has no sheet.
    assert_eq!(signed("<style>p{color:#333}</style><p>Priya</p>"), "<p style=\"color:#333\">Priya</p>");
    assert_eq!(signed("<p>Priya</p>"), "<p>Priya</p>");
    // One of its own is not put in another.
    assert_eq!(signed("<style>body{color:red}</style><body><p>Priya</p>"), "<div style=\"color:red\"><p>Priya</p></div>");
}

/// The body made for one goes inside the `<html>` it has: what its sheet hides from the root down
/// stays hidden, and isn't sent.
#[test]
fn a_signatures_made_up_body_leaves_its_html_the_root() {
    let sheet = "<style>:root .private{display:none} html > body{color:navy}</style>";
    let text = "<p>Regards</p><p class=\"private\">Internal note</p>";
    let sent = "<div style=\"color:navy\"><p>Regards</p></div>";
    for html in [
        format!("<html>{sheet}{text}</html>"),
        format!("<!DOCTYPE html>\n<html lang=en><head><title>Mine</title>{sheet}</head>\n{text}</html>"),
        format!("<html><head><noscript><p>x</p></noscript>{sheet}</head>{text}"),
        format!("<html><head>{sheet}{text}"),
    ] {
        assert_eq!(signed(&html).trim(), sent, "{html}");
    }
    // Also what it hides only where it stood without that body, and never what it hides only in it.
    for hides in ["html > .private", "body > .private", "html > p + .private"] {
        let html = format!("<html><style>{hides}{{display:none}}</style>{text}<img src=\"https://example.org/a.png\"></html>");
        assert_eq!(signed(&html), "<p>Regards</p><img src=\"https://example.org/a.png\">", "{hides}");
    }
    // Text that begins one, before its sheet.
    assert_eq!(signed("<html>Regards<style>body{color:navy}</style></html>"), "<div style=\"color:navy\">Regards</div>");
}

/// What the reading pane shows is sent, and sent to be seen, however much the sheet says beside it
/// that MailCraft draws nothing for.
#[test]
fn a_signatures_unknown_declarations_push_out_none_that_shows_it() {
    let many: String = (0..80).map(|n| format!("x{n}:0!important;")).collect();
    let out = signed(&format!("<style>p{{display:block!important;{many}}}</style><p style=\"display:none\">Priya</p>"));
    assert!(out.contains(">Priya</p>") && out.contains("display:none;display:block;x"), "{out}");
}

/// Nor where the sheet is read less far than what it says to show it: past what an element takes of
/// it, or past what a signature's styles may add. Its look is left out then, not its words.
#[test]
fn a_signature_is_never_sent_hidden_where_it_was_shown() {
    let many: String = (0..700).map(|n| format!("x{n}:0!important;")).collect();
    let shown = "<p style=\"display:none\">Priya</p>";
    assert_eq!(signed(&format!("<style>p{{display:block!important;{many}}}</style>{shown}")), "<p>Priya</p>");
    let full = "<b style=\"color:red\">a</b>".repeat(4_000);
    let out = signed(&format!("<style>b{{font-weight:bold}} p{{display:block!important}}</style>{full}{shown}"));
    assert!(out.ends_with("<b style=\"color:red\">a</b><p>Priya</p>"), "{}", out.get(out.len() - 90..).unwrap_or(&out));
    // One that nothing shows stays out.
    assert_eq!(signed(&format!("<style>p{{color:red}}</style>{shown}<hr hidden><p>Raman</p>")), "<p style=\"color:red\">Raman</p>");
}

/// A value that only its escapes make an address is no value: the one before it stands.
#[test]
fn a_signatures_escaped_address_leaves_the_colour_before_it() {
    for (sheet, look) in [
        ("p{color:red} p{color:u\\72l(https://t.example/x)}", "color:red"),
        ("p{color:red} p{color:\\62lue}", "color:\\62lue"),
        ("p{background:red} p{background:navy url(https://t.example/x)}", "background:navy"),
    ] {
        assert_eq!(signed(&format!("<style>{sheet}</style><p>Priya</p>")), format!("<p style=\"{look}\">Priya</p>"));
    }
}

/// The colours a `<body>` gives in its attributes go with those it gives in CSS, which count for
/// more: white text isn't left without the black it was to be read on.
#[test]
fn a_signatures_body_colours_stay_together() {
    for (body, look) in [
        ("<body bgcolor=\"#000000\" style=\"color:#ffffff\">", "background-color:#000000;color:#ffffff"),
        ("<style>body{background:black}</style><body text=\"FFFFFF\">", "color:#ffffff;background:black"),
        ("<body text=\"red\" style=\"color:blue\">", "color:#ff0000;color:blue"),
    ] {
        assert_eq!(signed(&format!("{body}<p>Priya</p></body>")), format!("<div style=\"{look}\"><p>Priya</p></div>"));
    }
    assert_eq!(signed("<body text=\"red;x:url(a)\" bgcolor=\"nonsense\"><p>Priya</p></body>"), "<p>Priya</p>");
}

/// A picture the reading pane takes for a spacer is one here too, however much its sheet says of
/// it that MailCraft has no use for.
#[test]
fn a_spacer_with_a_long_rule_is_no_picture_from_a_file() {
    let more: String = (0..40).map(|n| format!("x{n}:0;")).collect();
    let html = |width: &str| format!("<style>img{{width:{width};{more}}}</style><p>Priya</p><img src=\"logo.png\">");
    assert_eq!(signature_file_picture(&html("1px")), None);
    assert_eq!(signature_file_picture(&html("90px")).as_deref(), Some("logo.png"));
}

/// A sheet can't make a signature grow without end: past the cap, elements keep their own `style`.
#[test]
fn a_signatures_styles_are_bounded() {
    let html = format!("<style>b{{font-family:\"{}\"}}</style>{}", "x".repeat(1_000), "<b style=\"color:red\">a</b>".repeat(2_000));
    let out = signed(&html);
    assert!(out.len() < MAX_SIGNATURE_STYLES + html.len(), "{}", out.len());
    assert_eq!(
        out.matches("<b style=\"color:red\">a</b>").count()
            + out.matches("xxx;color:red\">a</b>").count()
            + out.matches("x&quot;;color:red\">a</b>").count(),
        2_000
    );
    // The attribute itself counts too, on many elements that say little.
    let text = "<b>a</b>".repeat(10_000);
    let out = signed(&format!("<style>b{{color:red}}</style>{text}"));
    assert!(out.contains("color:red") && out.len() <= MAX_SIGNATURE_STYLES + text.len(), "{}", out.len());
}
