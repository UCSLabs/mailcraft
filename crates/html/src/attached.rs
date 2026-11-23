// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The attached pictures of a read for the composer ([`crate::parse_text_with`]): the blocks are
//! the reading pane's, read once by its own reader, and this only walks them afterwards. Each
//! attached picture the pane shows is put to the hook in the order the pane shows them; one it
//! takes stands in its line as a span ([`Span::picture`]), one it refuses is gone, and the line
//! the pane draws as a picture with text beside it is one block of text. Nothing else is touched:
//! what the pane shows or hides was decided by the read, and stays so.

use crate::{Attached, Block, BlockKind, Span};

/// `blocks` with each attached picture put to `ask`, table cells walked, in the order they are
/// shown.
pub(crate) fn place(blocks: Vec<Block>, ask: &mut dyn FnMut(&Attached<'_>) -> Option<u32>) -> Vec<Block> {
    // Each block, and whether it is a line a picture started here that no text has joined yet.
    let mut out: Vec<(Block, bool)> = Vec::with_capacity(blocks.len());
    // Whether the last block of `out` is a line that a block standing beside it goes on in.
    let mut open = false;
    for mut block in blocks {
        if let BlockKind::Table(table) = &mut block.kind {
            for cell in table.rows.iter_mut().flat_map(|row| &mut row.cells) {
                cell.blocks = place(std::mem::take(&mut cell.blocks), ask);
            }
        }
        if let Some(cid) = attached_cid(&block) {
            let alt = block.text();
            let width = match &block.kind {
                BlockKind::Image { width, .. } => *width,
                _ => None,
            };
            let picture = ask(&Attached { cid, alt: &alt, width }).map(|n| picture_span(&block, n));
            match out.last_mut().filter(|_| block.beside && open) {
                Some((line, _)) => {
                    let style = line_style(line);
                    push_text(&mut line.spans, &block.parting, style);
                    join(&mut line.spans, picture);
                }
                // The picture starts its line: a line of its own, in the picture's place.
                None => out.push((Block { kind: BlockKind::Paragraph, spans: picture.into_iter().collect(), parting: String::new(), ..block }, true)),
            }
            open = true;
            continue;
        }
        let text = !matches!(block.kind, BlockKind::Image { .. } | BlockKind::Table(_) | BlockKind::Rule);
        match out.last_mut().filter(|_| text && block.beside && open) {
            Some((line, made)) => {
                let mut spans = std::mem::take(&mut line.spans);
                push_text(&mut spans, &block.parting, block.spans.first().cloned().unwrap_or_default());
                join(&mut spans, std::mem::take(&mut block.spans));
                if *made {
                    // A line a picture started is what the text that goes on in it is (a list
                    // item's, a heading's), as it would be had the picture been text.
                    let (space, gap, beside) = (line.space, line.gap, line.beside);
                    *line = Block { spans, space, gap, beside, parting: String::new(), ..block };
                    *made = false;
                } else {
                    line.spans = spans;
                }
            }
            None => {
                open = text;
                out.push((Block { parting: String::new(), ..block }, false));
            }
        }
    }
    // A line a refused picture started, with nothing joined to it, is no line.
    out.into_iter().filter(|(block, made)| !(*made && block.spans.is_empty())).map(|(block, _)| block).collect()
}

/// The address without `cid:` of the picture `block` is, when it is an attached one.
fn attached_cid(block: &Block) -> Option<&str> {
    match &block.kind {
        BlockKind::Image { src, .. } => src.get(..4).filter(|p| p.eq_ignore_ascii_case("cid:")).and_then(|_| src.get(4..)),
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
    let look = block.spans.first().cloned().unwrap_or_default();
    Span { text: "\u{fffc}".to_string(), picture: Some(n), link, bare: false, ..look }
}

/// The look white space takes at the end of `line`: its last span's.
fn line_style(line: &Block) -> Span {
    line.spans.last().filter(|s| s.picture.is_none()).cloned().unwrap_or_default()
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
            Some(last)
                if last.picture.is_none()
                    && span.picture.is_none()
                    && Span { text: String::new(), ..last.clone() } == Span { text: String::new(), ..span.clone() } =>
            {
                last.text.push_str(&span.text)
            }
            _ => spans.push(span),
        }
    }
}
