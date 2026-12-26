// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Rich text (`mailcraft_model::rich`) to HTML and back.
//!
//! [`to_html`] writes the owner's text as the HTML part of a message: `<div>` paragraphs (an
//! indented one inside a 40-pixel left margin a level, a centred or right one with `text-align`
//! on it, inline, as Outlook writes it), `<ul>` and `<ol>` lists, `<b>`, `<i>`, `<u>`,
//! `<span style="…">` with a font size, a colour and a font from the model's list, `<a href>`,
//! and pictures as `<img src="cid:…">` when the text's holder says which ([`to_html_with`]), one
//! with a link inside its `<a href>` as text with one is, and bounded tables. Every character of
//! text and of an address is escaped, and a link is written only when its address is one the
//! model accepts (`rich::safe_link`: any scheme but `javascript`, `vbscript`, `data`, `file` and
//! `cid`). [`signature_html`] lays a signature out, its first picture beside or above the text
//! when it asks for that, in a two-cell table, as Outlook writes it.
//!
//! [`from_html`] is the way back: the HTML is read by `mailcraft_html` (which never runs or
//! fetches anything) and what it gives is reduced to the set, as text without pictures (a link
//! keeps only an address a reader follows, `http`, `https`, `mailto`, `tel` or `cid`).
//! A paste and a draft are read with [`from_html_with_pictures_and_others`] and
//! [`from_html_with_pictures`], the original a reply or forward carries (Edit Original, #1006)
//! with [`from_quote_with_pictures`]: there the reader asks about each attached picture it
//! shows, and one that is taken stands in the text where it was. A draft of this program's keeps any link
//! the model accepts; a paste holds to what a reader follows.
//! [`from_html_for_compose`], a paste into a message's body and draft reopening preserve bounded
//! text tables with cell alignment, colours, and merged cells. [`from_html`] and tables outside
//! those bounds give their cells' paragraphs in reading order. Colours, the model's fonts, a
//! paragraph's indent and its alignment (a list item's excepted) are kept; rules and everything
//! else are dropped.

use mailcraft_html::{Block, BlockKind, Marker, Span};
use mailcraft_model::rich::{
    Align, CellAlignment, CellText, Font, LINE_BREAK, ListKind, MAX_LEVEL, MAX_PARAGRAPHS, MAX_PASTED_CELLS, MAX_PASTED_COLUMNS, MAX_PASTED_ROWS,
    MAX_PASTED_SPANS, MAX_SIZE, MIN_SIZE, Paragraph, PastedTable, RichText, Run, Style, TableCell, safe_color, safe_link,
};
use mailcraft_model::signature::{Layout, Picture, Signature};

/// Clean an owner's HTML signature, carrying its embedded raster pictures as inline parts.
/// Uses the same bounded reader as quoted mail; nothing is fetched. Only pictures still
/// referenced by the cleaned HTML are returned, with IDs supplied by the caller.
pub fn html_signature_parts(html: &str, content_id: &dyn Fn(usize) -> String) -> (String, Vec<mailcraft_model::Attachment>) {
    let mut pictures = Vec::new();
    let html = mailcraft_html::signature_html(
        html,
        Some(&mut |mime, picture| {
            let id = content_id(pictures.len().saturating_add(1));
            let mime = if picture.get(..4) == Some(b"RIFF") && picture.get(8..12) == Some(b"WEBP") {
                "image/webp"
            } else {
                mailcraft_model::signature::picture_mime(picture).unwrap_or(mime)
            };
            let extension = match mime {
                "image/jpeg" => "jpg",
                "image/gif" => "gif",
                "image/webp" => "webp",
                _ => "png",
            };
            pictures.push(mailcraft_model::Attachment {
                content_id: id.clone(),
                inline: true,
                data: picture.0.clone(),
                ..mailcraft_model::Attachment::new(format!("signature-{}.{extension}", pictures.len().saturating_add(1)), mime, Vec::new())
            });
            Some(id)
        }),
    );
    pictures.retain(|p| html.contains(&format!("src=\"cid:{}\"", mailcraft_html::escape(&p.content_id))));
    (html, pictures)
}

/// How a picture of the text is written: its `cid:` address (without the scheme), the width it
/// is shown at and its description.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Img {
    pub content_id: String,
    pub width: Option<u16>,
    pub alt: String,
}

impl Img {
    /// A signature's picture, sent as the inline part `content_id`.
    pub fn of(picture: &Picture, content_id: impl Into<String>) -> Img {
        Img { content_id: content_id.into(), width: picture.width, alt: picture.alt.clone() }
    }
}

/// The text as an HTML fragment (what goes inside `<body>`). A list item a level deeper than the
/// one before it is in a list of its own inside that item (`<ul><li>a<ul><li>b</li></ul></li></ul>`),
/// as Outlook, Word and the web's editors write nested lists; so an item is never aligned, or the
/// items inside it would be too.
pub fn to_html(text: &RichText) -> String {
    to_html_with(text, &|_| None)
}

/// [`to_html`], with each picture written as `pictures` says (left out when it says nothing).
pub fn to_html_with(text: &RichText, pictures: &dyn Fn(u32) -> Option<Img>) -> String {
    let mut out = String::new();
    // The lists open, outermost first: each with its kind and whether an item of it is open.
    let mut open: Vec<(ListKind, bool)> = Vec::new();
    let paragraphs = text.paragraphs();
    for (i, p) in paragraphs.iter().enumerate() {
        if p.list == ListKind::None {
            close_to(&mut out, &mut open, 0);
            // Increased indent (#1658): a left margin a level, each in a block of its own, as a
            // reader takes no more than 64 pixels from one. A blank line is a blank line however
            // far in it is, and reads back as one at the margin; it is written as it always was,
            // left, so that blank lines at the edges are known again ([`edge_blank_lines`]).
            let levels = if p.is_empty() { 0 } else { usize::from(p.level.min(MAX_LEVEL)) };
            out.push_str(&INDENT_OPEN.repeat(levels));
            out.push_str(div(if p.is_empty() { Align::Left } else { p.align }));
            paragraph(&mut out, p, pictures);
            out.push_str("</div>");
            out.push_str(&"</div>".repeat(levels));
            out.push_str("\r\n");
            continue;
        }
        let depth = usize::from(p.level.min(MAX_LEVEL)) + 1;
        close_to(&mut out, &mut open, depth);
        // A list of the other kind at this level ends the one that is open there.
        if open.len() == depth && open.last().is_some_and(|(kind, _)| *kind != p.list) {
            close_to(&mut out, &mut open, depth - 1);
        }
        // The item before at this level ends here.
        if open.len() == depth
            && let Some((_, item)) = open.last_mut()
            && *item
        {
            out.push_str("</li>");
            *item = false;
        }
        while open.len() < depth {
            out.push_str(if p.list == ListKind::Numbered {
                "<ol style=\"margin-top:0;margin-bottom:0\">"
            } else {
                "<ul style=\"margin-top:0;margin-bottom:0\">"
            });
            open.push((p.list, false));
        }
        out.push_str("<li>");
        if let Some((_, item)) = open.last_mut() {
            *item = true;
        }
        paragraph(&mut out, p, pictures);
        // The item stays open for a deeper list that follows it.
        let deeper = paragraphs.get(i + 1).is_some_and(|next| next.list != ListKind::None && next.level > p.level);
        if !deeper {
            out.push_str("</li>");
            if let Some((_, item)) = open.last_mut() {
                *item = false;
            }
        }
        out.push_str("\r\n");
    }
    close_to(&mut out, &mut open, 0);
    out
}

/// The `<div>` a paragraph aligned `align` opens with (`text-align` inline, nothing for left).
fn div(align: Align) -> &'static str {
    match align {
        Align::Left => "<div>",
        Align::Center => "<div style=\"text-align:center\">",
        Align::Right => "<div style=\"text-align:right\">",
    }
}

/// How far each level of Increase Indent moves an ordinary paragraph in, in CSS pixels: what Outlook
/// on the web and Gmail write, and a browser's own step for a quote or a list.
const INDENT_PX: u32 = 40;

/// What opens one level of Increase Indent ([`INDENT_PX`]).
const INDENT_OPEN: &str = "<div style=\"margin-left:40px\">";

/// The indent level of an ordinary paragraph that stands `inset` CSS pixels in from the left: whole
/// steps of [`INDENT_PX`], a step counted from 32 pixels on, so a little padding round the text
/// isn't an indent and Outlook's half inch (48 pixels) a step is one. The reading stops at 255
/// pixels, which is anything from there on: the deepest level, which is written further in.
fn level_of_inset(inset: u8) -> u8 {
    if inset == u8::MAX {
        return MAX_LEVEL;
    }
    let steps = (u32::from(inset) + INDENT_PX / 5) / INDENT_PX;
    u8::try_from(steps).unwrap_or(MAX_LEVEL).min(MAX_LEVEL)
}

/// Close lists (and their open items) until `depth` are left open.
fn close_to(out: &mut String, open: &mut Vec<(ListKind, bool)>, depth: usize) {
    while open.len() > depth {
        let Some((kind, item)) = open.pop() else { break };
        if item {
            out.push_str("</li>");
        }
        out.push_str(if kind == ListKind::Numbered { "</ol>" } else { "</ul>" });
    }
}

/// A paragraph's runs, or a line break for an empty one.
fn paragraph(out: &mut String, p: &Paragraph, pictures: &dyn Fn(u32) -> Option<Img>) {
    if p.is_empty() {
        out.push_str("<br>");
    } else {
        runs(out, p, pictures);
    }
}

/// Write the table using fixed markup and the same escaped text runs as the rest of the body.
fn write_table(out: &mut String, table: &PastedTable) {
    // The fixed grid makes cell boundaries visible in the editor and in the mail it sends.
    out.push_str("<table data-mailcraft-grid=\"1\" border=\"1\" cellpadding=\"4\" cellspacing=\"0\" style=\"border-collapse:collapse\">");
    for row in table.rows() {
        out.push_str("<tr>");
        for cell in row {
            let tag = if cell.header { "th" } else { "td" };
            let align = match cell.alignment {
                CellAlignment::Left => "left",
                CellAlignment::Center => "center",
                CellAlignment::Right => "right",
            };
            out.push_str(&format!("<{tag} colspan=\"{}\" rowspan=\"{}\" align=\"{align}\"", cell.colspan, cell.rowspan));
            let color = cell.background.as_deref().and_then(safe_color);
            if cell.header || color.is_some() {
                out.push_str(" style=\"");
                if cell.header {
                    out.push_str("font-weight:normal;");
                }
                if let Some(color) = color {
                    out.push_str(&format!("background-color:{color}"));
                }
                out.push('"');
            }
            out.push('>');
            for (i, line) in cell.lines.iter().enumerate() {
                if i > 0 {
                    out.push_str("<br>");
                }
                let text = Paragraph::new(line.iter().map(|run| Run::new(&run.text, run.style.clone())).collect(), ListKind::None);
                runs(out, &text, &|_| None);
            }
            out.push_str(&format!("</{tag}>"));
        }
        out.push_str("</tr>");
    }
    out.push_str("</table>");
}

/// A picture as `<img>`: its `cid:` address, width and description, all escaped.
fn img(out: &mut String, img: &Img) {
    let cid: String = img.content_id.chars().filter(|c| c.is_ascii_graphic() && !matches!(c, '<' | '>' | '"')).collect();
    out.push_str("<img src=\"cid:");
    out.push_str(&mailcraft_html::escape(&cid));
    out.push('"');
    if let Some(w) = img.width {
        out.push_str(&format!(" width=\"{}\"", w.clamp(mailcraft_model::pictures::MIN_SHOWN_WIDTH, mailcraft_model::pictures::MAX_SHOWN_WIDTH)));
    }
    out.push_str(" alt=\"");
    out.push_str(&mailcraft_html::escape(&img.alt.chars().filter(|c| !c.is_control()).collect::<String>()));
    out.push_str("\" style=\"border:0\">");
}

/// A picture as [`img`] writes it, inside `<a href>` when it has a link (one [`Style::clean`]
/// kept), its address escaped as a text link's is.
fn linked_img(out: &mut String, found: &Img, link: Option<&str>) {
    let Some(url) = link else {
        img(out, found);
        return;
    };
    out.push_str("<a href=\"");
    out.push_str(&mailcraft_html::escape(url));
    out.push_str("\">");
    img(out, found);
    out.push_str("</a>");
}

/// A signature as HTML, its pictures written as `content_id` names them. Laid out with its first
/// picture on the left of the text or above it when it asks for that: a two-cell table, or the
/// picture in a paragraph of its own, aligned as the one it stood in. That picture keeps its link.
pub fn signature_html(sig: &Signature, content_id: &dyn Fn(&Picture) -> String) -> String {
    let pictures = |id: u32| sig.picture(id).map(|p| Img::of(p, content_id(p)));
    let first = sig.body().pictures().first().copied().filter(|_| sig.layout != Layout::Inline);
    let Some((first, lead)) = first.and_then(|id| pictures(id).map(|i| (id, i))) else {
        return to_html_with(sig.body(), &pictures);
    };
    // The text without that picture where it first stands (the paragraph it stood in kept as it
    // was), how that paragraph is aligned, and the picture's link.
    let mut found = None;
    let rest = RichText::from_paragraphs(
        sig.body()
            .paragraphs()
            .iter()
            .map(|p| {
                let mut runs = p.runs.clone();
                if found.is_none()
                    && let Some(i) = runs.iter().position(|r| r.picture == Some(first))
                {
                    found = Some((p.align, runs.remove(i).style.clean().link));
                }
                p.with_runs(runs)
            })
            .collect(),
    );
    let (align, link) = found.unwrap_or_default();
    let text = to_html_with(&rest, &pictures);
    let mut out = String::new();
    if sig.layout == Layout::PictureLeft {
        out.push_str("<table cellpadding=\"0\" cellspacing=\"0\" border=\"0\"><tr><td style=\"vertical-align:top;padding-right:12px\">");
        linked_img(&mut out, &lead, link.as_deref());
        out.push_str("</td><td style=\"vertical-align:top\">\r\n");
        out.push_str(&text);
        out.push_str("</td></tr></table>\r\n");
    } else {
        out.push_str(div(align));
        linked_img(&mut out, &lead, link.as_deref());
        out.push_str("</div>\r\n");
        out.push_str(&text);
    }
    out
}

/// A whole HTML document holding the text, and under it `below` as it is (a quoted original).
pub fn to_html_document(text: &RichText, below: Option<&str>) -> String {
    document(&to_html(text), below)
}

/// A whole HTML document holding `fragment` (HTML this module wrote), and under it `below` as it
/// is.
pub fn document(fragment: &str, below: Option<&str>) -> String {
    let mut out = String::from("<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\"></head><body>\r\n");
    out.push_str(fragment);
    if let Some(below) = below {
        out.push_str(below);
        out.push_str("\r\n");
    }
    out.push_str("</body></html>\r\n");
    out
}

/// The runs of a paragraph. White space is kept as typed: a space at the start or the end of the
/// paragraph, or after another, is a no-break space, and a tab is four.
fn runs(out: &mut String, p: &Paragraph, pictures: &dyn Fn(u32) -> Option<Img>) {
    let total: usize = p.runs.iter().map(|r| r.text.chars().count()).sum();
    let mut index = 0usize;
    let mut after_space = true;
    for run in &p.runs {
        let style = run.style.clone().clean();
        if let Some(table) = &run.table {
            write_table(out, table);
            index += 1;
            after_space = true;
            continue;
        }
        if let Some(id) = run.picture {
            index += 1;
            after_space = false;
            if let Some(found) = pictures(id) {
                linked_img(out, &found, style.link.as_deref());
            }
            continue;
        }
        let mut close: Vec<&str> = Vec::new();
        if let Some(url) = &style.link {
            out.push_str("<a href=\"");
            out.push_str(&mailcraft_html::escape(url));
            out.push_str("\">");
            close.push("</a>");
        }
        for (on, open, end) in [(style.bold, "<b>", "</b>"), (style.italic, "<i>", "</i>"), (style.underline, "<u>", "</u>")] {
            if on {
                out.push_str(open);
                close.push(end);
            }
        }
        if let Some(size) = style.size {
            out.push_str(&format!("<span style=\"font-size:{}pt\">", size.clamp(MIN_SIZE, MAX_SIZE)));
            close.push("</span>");
        }
        if let Some(color) = style.color.as_deref().and_then(safe_color) {
            out.push_str(&format!("<span style=\"color:{color}\">"));
            close.push("</span>");
        }
        if let Some(font) = &style.font {
            out.push_str(&format!("<span style=\"font-family:{}\">", mailcraft_html::escape(&font.css())));
            close.push("</span>");
        }
        if let Some(highlight) = style.highlight.as_deref().and_then(safe_color) {
            out.push_str(&format!("<span style=\"background-color:{highlight}\">"));
            close.push("</span>");
        }
        for c in run.text.chars() {
            index += 1;
            match c {
                ' ' if after_space || index == total => out.push_str("&nbsp;"),
                ' ' => out.push(' '),
                '\t' => out.push_str("&nbsp;&nbsp;&nbsp;&nbsp;"),
                // A manual line break stays inside the paragraph (`<br>`), never a mark.
                LINE_BREAK => out.push_str("<br>"),
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&#39;"),
                c if c.is_control() => {}
                c => out.push(c),
            }
            after_space = c == ' ' || c == '\t' || c == LINE_BREAK;
        }
        for end in close.iter().rev() {
            out.push_str(end);
        }
    }
}

/// Any HTML (a message, or what was pasted) reduced to rich text.
///
/// Blank lines at the very start and end of the text are kept when they are written the way
/// [`to_html`] writes them (`<div><br></div>`): a reader shows nothing there, but the owner put
/// them there.
pub fn from_html(html: &str) -> RichText {
    read(html, None, false, false, false, false).0
}

/// Paste into a message body, keeping the cells of a table as an editor object.
pub fn from_html_for_compose(html: &str) -> RichText {
    read(html, None, false, true, false, false).0
}

/// An `<img src="cid:…">` of an HTML draft this program wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImgRef {
    /// The Content-ID, without `cid:`.
    pub cid: String,
    /// The `width` it was written with.
    pub width: Option<u16>,
    /// The `alt` it was written with.
    pub alt: String,
    /// A picture written into the HTML (`data:`): its bytes as the reading pane decoded them, a
    /// PNG, JPEG, GIF or WebP, or an SVG the pane draws, within the pane's caps (whoever claims
    /// one checks its kind); `cid` is then empty.
    pub data: Option<std::sync::Arc<Vec<u8>>>,
}

/// [`from_html`] for a draft of this program's: each `<img src="cid:…">` that `claim` takes (it
/// answers the id the picture has in the text) stands in the text where it was, as a picture
/// run. `claim` is asked only for a picture the reading pane shows, in the order they are written
/// ([`mailcraft_html::parse_text_own_with`]). Any other picture is left out, as in [`from_html`].
/// (A draft's picture written 1 or 2 pixels wide, which the reading pane hides as a tracker, is
/// not taken: it stays among the draft's attachments.)
///
/// The HTML is the owner's own, so a link keeps any address [`safe_link`] accepts (a link to
/// `ms-settings:` they wrote comes back); [`from_html`] holds to what a reader follows. A `<br>`
/// inside a block stays a manual line break in that paragraph (a list item stays one item);
/// a block that is only `<br>` stays an empty paragraph. [`from_html`] still starts a paragraph
/// at each `<br>`. Never for received mail.
pub fn from_html_with_pictures(html: &str, claim: &mut dyn FnMut(&ImgRef) -> Option<u32>) -> RichText {
    read(html, Some(claim), true, true, true, false).0
}

/// [`from_html_with_pictures`] for the original a reply or forward carries (#1006), received
/// mail made fit to quote: its pictures that `claim` takes stand in the text, and a link keeps
/// only an address a reader follows, as in [`from_html`].
///
/// `None` when the original would not be taken whole, so a caller can refuse instead of sending
/// the shorter text. Longer than [`mailcraft_html::MAX_INPUT`] is not whole: the read stops there
/// (`data:` picture text is not credited against it; a quote does not carry it). So is a read
/// that reaches [`mailcraft_html::MAX_BLOCKS`], rich text cut at [`mailcraft_model::rich::MAX_CHARS`]
/// or [`mailcraft_model::rich::MAX_PARAGRAPHS`], or a link left off because the copy allowance ran
/// out. A table past its row, column or cell cap keeps the further text in the last cell, so that
/// stays whole.
pub fn from_quote_with_pictures(html: &str, claim: &mut dyn FnMut(&ImgRef) -> Option<u32>) -> Option<RichText> {
    // Past what the read looks at, the tail is dropped before any block is built.
    if html.len() > mailcraft_html::MAX_INPUT {
        return None;
    }
    // Received mail: a `<br>` starts a paragraph, as in [`from_html`], so the paragraph cap covers it.
    let (rich, _, whole) = read(html, Some(claim), false, true, false, true);
    whole.then_some(rich)
}

/// [`from_html_with_pictures`] for a paste, whose links are held to what a reader follows as in
/// [`from_html`], its tables kept as [`from_html_for_compose`] keeps them when `tables` (a paste
/// into a message's body). `claim` is asked about the pictures written into the HTML that the
/// pane shows as well, by their bytes ([`ImgRef::data`]), where it shows them. Also how many
/// pictures the reading pane shows there that `claim` is never asked about (on the web, or one
/// written into the HTML that the pane shows as a placeholder): a text never holds them.
pub fn from_html_with_pictures_and_others(html: &str, tables: bool, claim: &mut dyn FnMut(&ImgRef) -> Option<u32>) -> (RichText, usize) {
    let (rich, others, _) = read(html, Some(claim), false, tables, false, false);
    (rich, others)
}

/// The text, how many pictures shown there it leaves out ([`pictures_among`]), and, when
/// `report`, whether `html` was taken whole: no block cap, no rich-text cap, no link dropped for
/// the copy allowance, and, when `keep_breaks`, no line left out because the paragraph or the
/// document already holds [`MAX_PARAGRAPHS`] lines (the text is the same either way). `tables`:
/// a table's cells are kept as a table where they can be (a draft keeps only its own).
/// A `<br>` inside a block stays a manual line break when `keep_breaks` (a draft of this
/// program's); otherwise it starts a paragraph.
///
/// No more pictures are taken than a text can hold ([`mailcraft_model::rich::MAX_CHARS`], one
/// each): `claim` is not asked about one past them, which is left out, as one it does not take.
/// (The block cap is told only for a read with `claim`, `tables` and no link of the owner's
/// kept, a quote's; any other read is never counted capped.)
fn read(
    html: &str,
    claim: Option<&mut dyn FnMut(&ImgRef) -> Option<u32>>,
    own: bool,
    tables: bool,
    keep_breaks: bool,
    report: bool,
) -> (RichText, usize, bool) {
    // The look and the text only: pictures written into the HTML are not decoded for this.
    // A draft of this program's keeps the links its owner wrote; anything else, what a reader
    // follows.
    let own_link: Option<fn(&str) -> Option<String>> = own.then_some(safe_link);
    // Whether the read stopped at the block cap, so that what follows is not in `blocks`: told by
    // the read itself, which counts before the pictures are put in their lines (that takes blocks
    // away). Only a quote's read, with its tables and no link of the owner's, asks.
    let (blocks, capped) = match claim {
        Some(claim) => {
            let mut taken = 0usize;
            let mut ask = |p: &mailcraft_html::Attached<'_>| {
                if taken >= mailcraft_model::rich::MAX_CHARS {
                    return None;
                }
                let id = claim(&ImgRef {
                    cid: p.cid.to_string(),
                    width: p.width,
                    alt: p.alt.to_string(),
                    data: p.data.map(|d| std::sync::Arc::clone(&d.0)),
                });
                taken = taken.saturating_add(usize::from(id.is_some()));
                id
            };
            match own_link {
                Some(accept) => (mailcraft_html::parse_text_own_with(html, accept, &mut ask), false),
                // (A quote's, alone reported, keeps a line break beside a picture.)
                None if tables && report => mailcraft_html::parse_quote_with(html, &mut ask),
                None if tables => mailcraft_html::parse_text_with_tables_asking_capped(html, &mut ask),
                None => (mailcraft_html::parse_text_with(html, &mut ask), false),
            }
        }
        None if tables => (mailcraft_html::parse_text_with_tables(html, own_link), false),
        None => (mailcraft_html::parse_text(html), false),
    };
    let capped = report && capped;
    let read = html.len().min(mailcraft_html::MAX_INPUT_WITH_PICTURES);
    let copies = read.saturating_mul(COPY_ALLOWANCE).saturating_add(COPY_FLOOR);
    let mut reader = Reader { out: Vec::new(), copies, tables, short: false, keep_breaks, lines: 0 };
    reader.blocks(&blocks);
    let short = reader.short;
    let (lead, trail) = edge_blank_lines(html);
    let found = !reader.out.is_empty();
    let mut out: Vec<Paragraph> = std::iter::repeat_with(Paragraph::default).take(lead).collect();
    out.append(&mut reader.out);
    if found {
        out.extend(std::iter::repeat_with(Paragraph::default).take(trail));
    }
    // [`RichText::from_paragraphs`] drops text past its own caps. Counted before it runs, and high,
    // so a miss is a refusal near the cap rather than a shorter original.
    let over = report && !paragraphs_fit(&out);
    let whole = !capped && !short && !over;
    (RichText::from_paragraphs(out), pictures_among(&blocks), whole)
}

/// Whether [`RichText::from_paragraphs`] would keep `paragraphs`. The cost is high: every
/// character counts, and each `\n` or `\r` counts again as a paragraph it may start, so a text
/// near the cap can be refused when it would have fitted. A table costs its stored size plus one
/// (it is dropped unless that size is under the budget), a picture costs one, and each paragraph
/// costs one.
fn paragraphs_fit(paragraphs: &[Paragraph]) -> bool {
    if paragraphs.len() >= mailcraft_model::rich::MAX_PARAGRAPHS {
        return false;
    }
    let mut cost = 0usize;
    let mut made = paragraphs.len();
    for paragraph in paragraphs {
        cost = cost.saturating_add(1);
        for run in &paragraph.runs {
            let add = if let Some(table) = &run.table {
                table.size().saturating_add(1)
            } else if run.picture.is_some() {
                1
            } else {
                let breaks = run.text.chars().filter(|c| matches!(c, '\n' | '\r')).count();
                made = made.saturating_add(breaks);
                run.text.chars().count().saturating_add(breaks)
            };
            cost = cost.saturating_add(add);
        }
    }
    made < mailcraft_model::rich::MAX_PARAGRAPHS && cost < mailcraft_model::rich::MAX_CHARS
}

/// The empty paragraphs [`to_html`] wrote before the first paragraph with text and after the last.
fn edge_blank_lines(html: &str) -> (usize, usize) {
    const BLANK: &str = "<div><br></div>";
    let start = html.find("<body>").map_or(0, |at| at + "<body>".len());
    let end = html.rfind("</body>").unwrap_or(html.len());
    let Some(inner) = html.get(start..end.max(start)) else { return (0, 0) };
    let mut lead = 0;
    let mut rest = inner.trim_start();
    while let Some(r) = rest.strip_prefix(BLANK) {
        lead += 1;
        rest = r.trim_start();
    }
    let mut trail = 0;
    let mut rest = inner.trim_end();
    while let Some(r) = rest.strip_suffix(BLANK) {
        trail += 1;
        rest = r.trim_end();
    }
    (lead, trail)
}

/// What the runs of one document may repeat of the link addresses they carry, all told: this
/// many times the HTML read, and [`COPY_FLOOR`] besides. Every line of a span is a run of its own
/// with the span's link (as is each picture in it); past this, a run keeps its text and style but not the link, so what is
/// made stays a small multiple of what was read.
const COPY_ALLOWANCE: usize = 4;

/// What the runs of a short document may repeat besides ([`COPY_ALLOWANCE`]).
const COPY_FLOOR: usize = 64 * 1024;

#[cfg(test)]
mod table_tests;

struct Reader {
    out: Vec<Paragraph>,
    /// What the runs still to be made may repeat of links ([`COPY_ALLOWANCE`]).
    copies: usize,
    tables: bool,
    /// A cap dropped text, or a link the copy allowance could not keep. While `keep_breaks`, a
    /// line past [`MAX_PARAGRAPHS`] in the paragraph or in the document counts too: it never
    /// becomes a paragraph, so the paragraph cap would not see it.
    short: bool,
    /// A `<br>` inside a block stays [`LINE_BREAK`] in that paragraph. A table's cells always
    /// split on `<br>`, because that is how one cell holds several lines.
    keep_breaks: bool,
    /// Visual lines kept while `keep_breaks`. A manual break starts a line and does not open a
    /// paragraph, so the paragraph cap does not count it. The same cap applies to the whole
    /// document: each paragraph may keep [`MAX_PARAGRAPHS`] lines, and the document may keep
    /// that many in total. Past it, a later line is not made into a run.
    lines: usize,
}

/// The pictures among `blocks` that stand in a block of their own, which the text never holds
/// (read with a `claim`, those that are not attached), however many paragraphs the text keeps.
fn pictures_among(blocks: &[Block]) -> usize {
    blocks.iter().fold(0usize, |n, b| match &b.kind {
        BlockKind::Image { .. } => n.saturating_add(1),
        BlockKind::Table(table) => n.saturating_add(table.rows.iter().flat_map(|r| &r.cells).map(|c| pictures_among(&c.blocks)).sum::<usize>()),
        _ => n,
    })
}

impl Reader {
    fn blocks(&mut self, blocks: &[Block]) {
        for b in blocks {
            if self.out.len() >= mailcraft_model::rich::MAX_PARAGRAPHS {
                self.short = true;
                return;
            }
            match &b.kind {
                BlockKind::Table(table) => {
                    self.gap(b.space);
                    if self.tables
                        && table.compose_grid
                        && let Some(table) = self.table(table)
                    {
                        self.out.push(Paragraph::new(vec![Run::table(std::sync::Arc::new(table))], ListKind::None));
                    } else {
                        for cell in table.rows.iter().flat_map(|r| &r.cells) {
                            self.blocks(&cell.blocks);
                        }
                    }
                }
                BlockKind::Rule | BlockKind::Image { .. } => {}
                kind => {
                    // A nested list keeps its level, as deep as the model goes; an item is left,
                    // and so is everything inside one, whatever it looks like (a further paragraph
                    // is an ordinary paragraph here, and so are a heading and preformatted text).
                    let (list, level) = match kind {
                        BlockKind::ListItem { marker: Marker::Bullet, depth } => (ListKind::Bullet, *depth),
                        BlockKind::ListItem { marker: Marker::Number(_) | Marker::Label(_), depth } => (ListKind::Numbered, *depth),
                        BlockKind::ListItem { .. } => (ListKind::None, 0),
                        // A paragraph moved in from the left keeps its indent (#1658).
                        _ => (ListKind::None, level_of_inset(b.inset[0])),
                    };
                    let align = match b.align {
                        _ if b.in_item || matches!(kind, BlockKind::ListItem { .. }) => Align::Left,
                        mailcraft_html::Align::Left => Align::Left,
                        mailcraft_html::Align::Center => Align::Center,
                        mailcraft_html::Align::Right => Align::Right,
                    };
                    self.gap(b.space);
                    self.paragraph(&b.spans, list, level.min(MAX_LEVEL), align);
                }
            }
        }
    }

    fn table(&mut self, source: &mailcraft_html::Table) -> Option<PastedTable> {
        if !(1..=MAX_PASTED_ROWS).contains(&source.rows.len()) || !(1..=MAX_PASTED_COLUMNS).contains(&usize::from(source.columns)) {
            return None;
        }
        let cells = source.rows.iter().map(|row| row.cells.len()).sum::<usize>();
        if !(1..=MAX_PASTED_CELLS).contains(&cells) {
            return None;
        }
        let mut spans = 0;
        let mut copies = self.copies;
        let mut short = false;
        let mut rows = Vec::with_capacity(source.rows.len());
        for row in &source.rows {
            let mut cells = Vec::with_capacity(row.cells.len());
            for cell in &row.cells {
                // (A picture in a cell leaves the table out, and the cells are read again as text.)
                let mut reader = Reader { out: Vec::new(), copies, tables: false, short: false, keep_breaks: false, lines: 0 };
                reader.blocks(&cell.blocks);
                copies = reader.copies;
                short |= reader.short;
                spans += reader.out.iter().map(|p| p.runs.len()).sum::<usize>();
                if spans > MAX_PASTED_SPANS || reader.out.iter().flat_map(|p| &p.runs).any(|run| run.picture.is_some()) {
                    return None;
                }
                let lines =
                    reader.out.into_iter().map(|p| p.runs.into_iter().map(|run| CellText { text: run.text, style: run.style }).collect()).collect();
                let alignment = match cell.blocks.first().map(|block| block.align) {
                    Some(mailcraft_html::Align::Center) => CellAlignment::Center,
                    Some(mailcraft_html::Align::Right) => CellAlignment::Right,
                    _ => CellAlignment::Left,
                };
                let background = cell.background.or(source.background).map(|c| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2));
                cells.push(TableCell { lines, header: cell.header, colspan: cell.colspan, rowspan: cell.rowspan, background, alignment });
            }
            rows.push(cells);
        }
        let table = PastedTable::new(source.columns, rows)?;
        self.copies = copies;
        self.short |= short;
        Some(table)
    }

    /// The blank lines above a block, as empty paragraphs (none above the first).
    fn gap(&mut self, space: u8) {
        if self.out.is_empty() {
            return;
        }
        for _ in 0..space {
            self.out.push(Paragraph::default());
            if self.out.len() > mailcraft_model::rich::MAX_PARAGRAPHS {
                self.short = true;
            }
        }
    }

    fn paragraph(&mut self, spans: &[Span], list: ListKind, level: u8, align: Align) {
        let mut cur: Vec<Run> = Vec::new();
        // Visual lines in this paragraph. The first line is one. A later span that continues
        // that line does not count again; only a manual break starts another. A break does not
        // open a paragraph, so the paragraph cap would not apply. This many lines is the most
        // the paragraph keeps, and (`self.lines`) the most the document keeps.
        let mut lines = 1usize;
        if self.keep_breaks {
            if self.lines >= MAX_PARAGRAPHS {
                self.short = true;
                return;
            }
            self.lines = self.lines.saturating_add(1);
        }
        for span in spans {
            let style = Style {
                bold: span.bold,
                italic: span.italic,
                underline: span.underline,
                size: span.size.map(px_to_points),
                link: span.link.as_deref().and_then(safe_link),
                color: span.color.map(|c| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)),
                font: span.font.as_deref().and_then(Font::from_css),
                highlight: span.background.map(|c| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)),
            };
            if let Some(id) = span.picture {
                cur.push(Run::picture(id, self.charged(&style)));
                continue;
            }
            let text = span.text.replace('\u{a0}', " ");
            if self.keep_breaks {
                // A `<br>` the HTML reader left as `\n` inside this block is a manual line break,
                // not another paragraph (and not another item of the same list). The link is
                // charged for each line, as when a break starts a paragraph: one span must not
                // copy its link once per break with nothing counting it.
                let mut started = false;
                let mut full = false;
                for line in text.split('\n') {
                    if started {
                        if lines >= MAX_PARAGRAPHS || self.lines >= MAX_PARAGRAPHS {
                            self.short = true;
                            full = true;
                            break;
                        }
                        lines += 1;
                        self.lines = self.lines.saturating_add(1);
                    }
                    if started {
                        push_text(&mut cur, &LINE_BREAK.to_string(), &self.charged(&style));
                    }
                    started = true;
                    self.push_line(&mut cur, line, &style);
                }
                if full {
                    break;
                }
                continue;
            }
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    if self.out.len() >= mailcraft_model::rich::MAX_PARAGRAPHS {
                        self.short = true;
                        return;
                    }
                    self.out.push(Paragraph::new(std::mem::take(&mut cur), list).at_level(level).aligned(align));
                }
                self.push_line(&mut cur, line, &style);
            }
        }
        if self.out.len() < mailcraft_model::rich::MAX_PARAGRAPHS {
            self.out.push(Paragraph::new(cur, list).at_level(level).aligned(align));
        } else {
            self.short = true;
        }
    }

    /// One line of a span as one run (an empty line included, so a `<br>` that splits paragraphs
    /// leaves the empty paragraph).
    fn push_line(&mut self, cur: &mut Vec<Run>, line: &str, style: &Style) {
        cur.push(Run::new(line, self.charged(style)));
    }

    /// `style` for one more run, when what its link repeats fits in what is left
    /// ([`COPY_ALLOWANCE`]); else the same without its link.
    fn charged(&mut self, style: &Style) -> Style {
        let cost = style.link.as_deref().map_or(0, str::len);
        if cost <= self.copies {
            self.copies -= cost;
            style.clone()
        } else {
            // The text stays; the link does not, so the original was not taken whole.
            self.short = true;
            Style { link: None, ..style.clone() }
        }
    }
}

/// `text` on the run being built when it looks the same, otherwise a run of its own.
fn push_text(cur: &mut Vec<Run>, text: &str, style: &Style) {
    if let Some(run) = cur.last_mut()
        && run.picture.is_none()
        && run.table.is_none()
        && run.style == *style
    {
        run.text.push_str(text);
    } else {
        cur.push(Run::new(text, style.clone()));
    }
}

/// CSS pixels to points, within the model's sizes.
fn px_to_points(px: u8) -> u8 {
    let points = (u16::from(px) * 3 + 2) / 4;
    u8::try_from(points).unwrap_or(MAX_SIZE).clamp(MIN_SIZE, MAX_SIZE)
}

#[cfg(test)]
mod line_break_tests;
#[cfg(test)]
mod picture_link_tests;
#[cfg(test)]
mod tests;
