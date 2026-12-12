// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The attached pictures of a read for the composer ([`crate::parse_text_with`]): the blocks are
//! the reading pane's, read once by its own reader, and this only walks them afterwards. Each
//! attached picture the pane shows is put to the hook in the order the pane shows them; one it
//! takes stands in its line as a span ([`Span::picture`]), one it refuses is gone, and the line
//! the pane draws as a picture with text beside it is one block of text. What the pane shows or
//! hides was decided by the read, and stays so: the walk adds no line break, and a list item's
//! marker goes to the first of the item's lines that is kept, whatever the answers.

use std::collections::HashSet;

use crate::{Aside, Attached, Block, BlockKind, Marker, Picture, Span};

/// `blocks` with each attached picture put to `ask`, table cells walked, in the order they are
/// shown. `breaks`: a line break left out beside a picture is put back as one (the owner's own
/// draft, whose `<br>` there is a manual line break, #1278); otherwise none is.
pub(crate) fn place(blocks: Vec<Block>, breaks: bool, ask: &mut dyn FnMut(&Attached<'_>) -> Option<u32>) -> Vec<Block> {
    place_in(blocks, ask, &mut HashSet::new(), breaks)
}

/// A block of the walk's result, as it is being made.
struct Line {
    block: Block,
    /// A picture started it here, and no text has joined it yet.
    made: bool,
    /// The list item (by its start tag) whose marker a picture taken gave it.
    holds: Option<usize>,
    /// It holds no picture and no text yet (only white space, if anything).
    blank: bool,
}

/// [`place`] of one list of blocks; `given` holds the list items (by their start tags) whose
/// marker a line kept has already.
fn place_in(blocks: Vec<Block>, ask: &mut dyn FnMut(&Attached<'_>) -> Option<u32>, given: &mut HashSet<usize>, breaks: bool) -> Vec<Block> {
    let mut out: Vec<Line> = Vec::with_capacity(blocks.len());
    // Whether the last line of `out` is one that a block standing beside it goes on in.
    let mut open = false;
    // The line of `out` the line being shown starts with: blocks beside it are shown in that line
    // whether or not they go on in its block (a picture not put to the hook, a placeholder or one
    // on the web, stands there as a block of its own, and what comes after it is another).
    let mut start = 0usize;
    for mut block in blocks {
        if let BlockKind::Table(table) = &mut block.kind {
            for cell in table.rows.iter_mut().flat_map(|row| &mut row.cells) {
                cell.blocks = place_in(std::mem::take(&mut cell.blocks), ask, given, breaks);
            }
        }
        if let Some((cid, data)) = attached_of(&block) {
            let alt = block.text();
            let width = match &block.kind {
                BlockKind::Image { width, .. } => *width,
                _ => None,
            };
            let picture = ask(&Attached { cid, data, alt: &alt, width }).map(|n| picture_span(&block, n));
            // (Or after a line break in that line, a manual one in the owner's own draft.)
            let joins = block.beside || (breaks && block.aside.broke);
            match out.last_mut().filter(|_| joins && open) {
                // (A refused picture puts back nothing of what was around it; a taken one the
                // white space before it, no line break: the pane shows none in a line.)
                Some(line) => {
                    if let Some(picture) = picture {
                        // A picture taken in a line that holds no list item's marker yet, the item's
                        // marker still to come at it: the line is the item's, as it would be had
                        // the picture started it (a line of refused pictures alone, a further
                        // paragraph of an item that has its marker).
                        if line.holds.is_none()
                            && let Some((kind, at)) = block.aside.item.take()
                        {
                            if given.insert(at) {
                                (line.block.kind, line.holds) = (kind, Some(at));
                            } else if line.blank {
                                line.block.kind = further(&kind);
                            }
                        }
                        let style = line_style(&line.block);
                        // (After a break that ended the line, the white space before it too: a
                        // space typed after the break.)
                        let gap = match block.beside {
                            true => spaces(&block.aside.gap, breaks),
                            false if line.blank => String::new(),
                            false => broken(false) + &spaces(&block.aside.gap, breaks),
                        };
                        push_text(&mut line.block.spans, &gap, style);
                        join(&mut line.block.spans, Some(picture));
                        line.blank = false;
                    }
                }
                // The picture starts its line: a line of its own, in the picture's place; taken,
                // it is the list item's, when the item's marker was still to come there and no
                // line of the item kept has it.
                None => {
                    let (kind, holds) = match (block.aside.item.take(), &picture) {
                        (Some((kind, at)), Some(_)) if given.insert(at) => (kind, Some(at)),
                        (Some((kind, _)), Some(_)) => (further(&kind), None),
                        _ => (BlockKind::Paragraph, None),
                    };
                    let blank = picture.is_none();
                    let block = Block { kind, spans: picture.into_iter().collect(), aside: Aside::default(), ..block };
                    if starts(&block, &out) {
                        start = out.len();
                    }
                    out.push(Line { block, made: true, holds, blank });
                }
            }
            open = true;
            continue;
        }
        let text = !matches!(block.kind, BlockKind::Image { .. } | BlockKind::Table(_) | BlockKind::Rule);
        // What the text said a line a picture started is, when it went on in it.
        let mut said = None;
        let joins = block.beside || (breaks && block.aside.broke);
        match out.last_mut().filter(|_| text && joins && open) {
            Some(line) => {
                // (A break that ended the line is in the line's look, not the text's after it.)
                let break_look = line_style(&line.block);
                let mut spans = std::mem::take(&mut line.block.spans);
                match block.beside {
                    true => push_text(&mut spans, &spaces(&block.aside.gap, breaks), block.spans.first().map(look_of).unwrap_or_default()),
                    false => push_text(&mut spans, &broken(line.blank), break_look),
                }
                join(&mut spans, std::mem::take(&mut block.spans));
                if line.made {
                    // A line a picture started is what the text that goes on in it is (a list
                    // item's, a heading's), as it would be had the picture been text; the
                    // marker it holds stays with it.
                    let kind = match line.holds {
                        Some(_) => line.block.kind.clone(),
                        None => marked(&block.kind, block.aside.marker_of, given),
                    };
                    let (space, gap, beside) = (line.block.space, line.block.gap, line.block.beside);
                    line.block = Block { kind, spans, space, gap, beside, aside: Aside::default(), ..block };
                    line.made = false;
                    said = Some(line.block.kind.clone());
                } else {
                    line.block.spans = spans;
                }
                // (The pane gives no block that is white space alone.)
                line.blank = false;
            }
            None => {
                open = text;
                let kind = marked(&block.kind, block.aside.marker_of, given);
                let block = Block { kind, aside: Aside::default(), ..block };
                if starts(&block, &out) {
                    start = out.len();
                } else if text {
                    let at = out.len();
                    take_kind(&mut out, start, at, &block.kind);
                }
                out.push(Line { block, made: false, holds: None, blank: false });
            }
        }
        if let Some(kind) = said {
            let at = out.len().saturating_sub(1);
            take_kind(&mut out, start, at, &kind);
        }
    }
    // A line refused pictures started, with nothing but the white space between them, is no line;
    // what stood beside it starts its line.
    let mut kept: Vec<Block> = Vec::with_capacity(out.len());
    // Whether the lines just left out all stood beside what was before them (else what comes
    // after them starts its line).
    let mut dropped: Option<bool> = None;
    for mut line in out {
        if line.made && line.blank {
            dropped = Some(dropped.unwrap_or(true) && line.block.beside);
            continue;
        }
        if let Some(beside) = dropped.take()
            && line.block.beside
        {
            line.block.beside = beside;
        }
        kept.push(line.block);
    }
    kept
}

/// Whether `block`, put after `out`, starts a line of its own: it doesn't stand beside what is
/// before it, or that is a table or a rule, which no line goes on past.
fn starts(block: &Block, out: &[Line]) -> bool {
    !block.beside || out.last().is_none_or(|line| matches!(line.block.kind, BlockKind::Table(_) | BlockKind::Rule))
}

/// The first line kept of those from `start` to `at` of `out` (the line shown so far, before the
/// line `at` whose text is `kind`), when pictures alone started it and no text has said yet what
/// it is, is what that text is: as it would be had the text gone on in its block. A line only
/// refused pictures started is no line, and is dropped; a picture not put to the hook is no text.
fn take_kind(out: &mut [Line], start: usize, at: usize, kind: &BlockKind) {
    let first = out
        .get_mut(start..at)
        .and_then(|lines| lines.iter_mut().find(|line| !(line.made && line.blank) && !matches!(line.block.kind, BlockKind::Image { .. })));
    if let Some(line) = first.filter(|line| line.made && line.holds.is_none()) {
        line.block.kind = kind.clone();
        line.made = false;
    }
}

/// `kind` of a block that took the marker of the list item `marker_of`: the item's, unless a
/// line of the item kept has it already, when it is the item's further paragraph.
fn marked(kind: &BlockKind, marker_of: Option<usize>, given: &mut HashSet<usize>) -> BlockKind {
    match marker_of {
        Some(at) if !given.insert(at) => further(kind),
        _ => kind.clone(),
    }
}

/// A further paragraph of the list item `kind` is: no marker of its own.
fn further(kind: &BlockKind) -> BlockKind {
    match kind {
        BlockKind::ListItem { depth, .. } => BlockKind::ListItem { marker: Marker::None, depth: *depth },
        kind => kind.clone(),
    }
}

/// What the hook is asked about the picture `block` is: its address without `cid:` when it is an
/// attached one; the bytes the pane decoded (and no address) when it is written into the HTML (a
/// PNG, JPEG, GIF or WebP file, or an SVG the pane draws: [`Attached::data`]). `None` for any
/// other picture, a placeholder included.
fn attached_of(block: &Block) -> Option<(&str, Option<&Picture>)> {
    match &block.kind {
        BlockKind::Image { data: Some(picture), .. } => Some(("", Some(picture))),
        BlockKind::Image { src, .. } => src.get(..4).filter(|p| p.eq_ignore_ascii_case("cid:")).and_then(|_| src.get(4..)).map(|cid| (cid, None)),
        _ => None,
    }
}

/// The span a picture taken as `n` is in its line: one U+FFFC in the look of its description,
/// with the link it is in.
fn picture_span(block: &Block, n: u32) -> Span {
    let link = match &block.kind {
        BlockKind::Image { link, .. } => link.clone(),
        _ => None,
    };
    let look = block.spans.first().map(look_of).unwrap_or_default();
    Span { text: "\u{fffc}".to_string(), picture: Some(n), link, bare: false, ..look }
}

/// What is put back of `gap`, the white space the pane left out beside a picture: one space when
/// it held any but line breaks (the pane shows no line break in a line, and white space in a line
/// as one space), else nothing. With `breaks`, each line break as well, in its place, and each
/// run of other white space between them as one space.
fn spaces(gap: &str, breaks: bool) -> String {
    if !breaks {
        let any = gap.chars().any(|c| !matches!(c, '\n' | '\r'));
        return if any { " ".to_string() } else { String::new() };
    }
    let mut out = String::new();
    for c in gap.chars().filter(|c| *c != '\r') {
        if c == '\n' {
            out.push('\n');
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

/// What is put in the line for a manual line break that ended it after a picture: the break,
/// unless the line is still `blank` (only refused pictures), when it is no line.
fn broken(blank: bool) -> String {
    if blank { String::new() } else { "\n".to_string() }
}

/// The look white space takes at the end of `line`: its last span's.
fn line_style(line: &Block) -> Span {
    line.spans.last().filter(|s| s.picture.is_none()).map(look_of).unwrap_or_default()
}

/// Add `text` (white space the pane left out of the line) to `spans`, in the look of `style`.
fn push_text(spans: &mut Vec<Span>, text: &str, style: Span) {
    if !text.is_empty() {
        join(spans, Some(Span { text: text.to_string(), picture: None, ..style }));
    }
}

/// Add `more` to `spans`, text in the look of the span before it going on in that span, as the
/// reader makes one span of a run of text in one look.
fn join(spans: &mut Vec<Span>, more: impl IntoIterator<Item = Span>) {
    for span in more {
        match spans.last_mut() {
            Some(last) if last.picture.is_none() && span.picture.is_none() && same_look(last, &span) => last.text.push_str(&span.text),
            _ => spans.push(span),
        }
    }
}

/// Whether `a` and `b` look alike (all but their text), compared in place: a line's last span may
/// hold much of the text.
fn same_look(a: &Span, b: &Span) -> bool {
    let Span { text: _, bold, weight, italic, underline, strike, code, link, bare, color, background, size, font, picture } = a;
    (bold, weight, italic, underline, strike, code, link) == (&b.bold, &b.weight, &b.italic, &b.underline, &b.strike, &b.code, &b.link)
        && (bare, color, background, size, font, picture) == (&b.bare, &b.color, &b.background, &b.size, &b.font, &b.picture)
}

/// `span`'s look, without its text (which a line's last span may hold much of).
fn look_of(span: &Span) -> Span {
    let Span { text: _, bold, weight, italic, underline, strike, code, link, bare, color, background, size, font, picture } = span;
    Span {
        text: String::new(),
        bold: *bold,
        weight: *weight,
        italic: *italic,
        underline: *underline,
        strike: *strike,
        code: *code,
        link: link.clone(),
        bare: *bare,
        color: *color,
        background: *background,
        size: *size,
        font: font.clone(),
        picture: *picture,
    }
}
