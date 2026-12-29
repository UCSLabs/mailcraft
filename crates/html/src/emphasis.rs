// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `*bold*` and `_italic_` in a message of plain text, as people write them and as mail programs
//! write a formatted text that they send without its formatting.

use crate::{Block, Span, text_blocks};

/// The longest text one pair of marks is read around, in characters: a heading or a sentence, not a page.
const MAX_MARKED: usize = 400;
/// The most pairs read in a message. A paragraph that would bring more stays as it is written.
const MAX_PAIRS: usize = 5_000;
/// The most pieces (blocks, and spans of text in them) a message may come to by what is read here: a
/// phone shows only so many, and leaves out the rest. Links make pieces too, and count.
const MAX_PIECES: usize = 30_000;
/// The most characters after a mark that are looked at for the ending of a file's name.
const MAX_NAME: usize = 100;

/// The body of a message of plain text as display blocks: [`text_blocks`], with `*bold*` and
/// `_italic_` drawn as that, without the marks.
///
/// Only what can hardly be meant as anything else is read so. A mark opens at the start of a word
/// and closes at the end of one, in the same paragraph, with no other of its kind between them: so
/// `2 * 3`, `*.txt`, `snake_case`, `_a_.txt`, `**` and `___` stay as they are, and so does a web address.
pub fn mail_text_blocks(text: &str) -> Vec<Block> {
    let mut blocks = text_blocks(text);
    let pieces = blocks.iter().fold(blocks.len(), |n, block| n.saturating_add(block.spans.len()));
    // (A pair makes two pieces more: what it stands around, and what follows.)
    let mut left = (MAX_PIECES.saturating_sub(pieces) / 2).min(MAX_PAIRS);
    for block in &mut blocks {
        if let Some(spans) = emphasised(&block.spans, &mut left) {
            block.spans = spans;
        }
    }
    blocks
}

/// One mark: which span it is in and the byte there, whether it is `*` (else `_`), and whether it
/// may open and close.
#[derive(Clone, Copy)]
struct Mark {
    span: usize,
    at: usize,
    /// The bytes and the characters of the paragraph before it.
    offset: usize,
    letters: usize,
    star: bool,
    opens: bool,
    closes: bool,
}

/// Whether the word goes on, after a mark, to the ending of a file's name or of a site's:
/// `_report_.pdf`, `_report_-final.pdf`.
fn in_a_name(rest: impl Iterator<Item = char>) -> bool {
    let mut word = rest.take(MAX_NAME).take_while(|c| !c.is_whitespace());
    word.any(|c| c == '.') && word.any(char::is_alphanumeric)
}

fn is_mark(c: char) -> bool {
    matches!(c, '*' | '_')
}

/// `spans` with what stands between marks bold or italic, and the marks gone; `None` when there is
/// nothing of the kind, or more pairs than are `left`.
fn emphasised(spans: &[Span], left: &mut usize) -> Option<Vec<Span>> {
    // (Bold and italic: the mark still waiting for the next of its kind.)
    let mut open: [Option<Mark>; 2] = [None, None];
    let mut edges: Vec<(Mark, bool)> = Vec::new();
    for mark in marks(spans) {
        let Some(waiting) = open.get_mut(usize::from(mark.star)) else { continue };
        match waiting.take() {
            Some(first) if mark.closes && mark.offset - first.offset > 1 && mark.letters - first.letters <= MAX_MARKED => {
                edges.push((first, true));
                edges.push((mark, false));
            }
            _ => *waiting = mark.opens.then_some(mark),
        }
    }
    let pairs = edges.len() / 2;
    if pairs == 0 || pairs > *left {
        return None;
    }
    *left -= pairs;
    edges.sort_by_key(|(mark, _)| mark.offset);
    let mut edges = edges.into_iter().peekable();
    let (mut bold, mut italic) = (false, false);
    let mut out = Vec::with_capacity(spans.len());
    for (n, span) in spans.iter().enumerate() {
        let mut from = 0;
        // (Its look alone: the whole text isn't copied for each piece.)
        let look = Span { text: String::new(), ..span.clone() };
        let mut put = |text: Option<&str>, bold: bool, italic: bool| {
            if let Some(text) = text.filter(|t| !t.is_empty()) {
                out.push(Span { text: text.to_string(), bold, italic, ..look.clone() });
            }
        };
        while let Some((mark, opens)) = edges.next_if(|(mark, _)| mark.span == n) {
            put(span.text.get(from..mark.at), bold, italic);
            from = mark.at + 1;
            if mark.star {
                bold = opens;
            } else {
                italic = opens;
            }
        }
        put(span.text.get(from..), bold, italic);
    }
    Some(out)
}

/// The marks of a paragraph, in order. One inside a link is a letter of the address.
fn marks(spans: &[Span]) -> Vec<Mark> {
    let mut found = Vec::new();
    let mut before: Option<char> = None;
    let (mut offset, mut letters) = (0, 0);
    for (n, span) in spans.iter().enumerate() {
        if span.link.is_some() {
            before = span.text.chars().next_back().or(before);
            offset += span.text.len();
            letters += span.text.chars().count();
            continue;
        }
        for (at, c) in span.text.char_indices() {
            if is_mark(c) {
                let rest = || span.text.get(at + 1..).unwrap_or_default().chars().chain(spans.get(n + 1).into_iter().flat_map(|s| s.text.chars()));
                let after = rest().next();
                found.push(Mark {
                    span: n,
                    at,
                    offset: offset + at,
                    letters,
                    star: c == '*',
                    opens: before.is_none_or(|b| b != c && !b.is_alphanumeric() && !closes_a_word(b))
                        && after.is_some_and(|a| a != c && !a.is_whitespace()),
                    closes: before.is_some_and(|b| b != c && !b.is_whitespace())
                        && after.is_none_or(|a| a != c && !a.is_alphanumeric() && !opens_a_word(a))
                        && !in_a_name(rest()),
                });
            }
            before = Some(c);
            letters += 1;
        }
        offset += span.text.len();
    }
    found
}

/// Signs that stand at a word's end, or inside a path or a sum, and not in front of a word.
fn closes_a_word(c: char) -> bool {
    matches!(c, '.' | ',' | ';' | ')' | ']' | '}' | '/' | '\\' | '%' | '=' | '+' | '$' | '#' | '@' | '&')
}

/// Signs that stand in front of a word, or inside a path or a sum, and not at its end.
fn opens_a_word(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '/' | '\\' | '=' | '+' | '$' | '#' | '@' | '&')
}
