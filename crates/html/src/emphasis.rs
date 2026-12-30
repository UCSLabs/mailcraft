// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `*bold*` and `_italic_` in a message of plain text, as people write them and as mail programs
//! write a formatted text that they send without its formatting.

use mailcraft_names::is_part_of_a_letter;

use crate::{Block, Span, text_blocks};

/// The longest text one pair of marks is read around, in characters: a heading or a sentence, not a page.
const MAX_MARKED: usize = 400;
/// The most pairs read in a message. A paragraph that would bring more stays as it is written.
const MAX_PAIRS: usize = 5_000;
/// The most pieces (blocks, and spans of text in them) a message may come to by what is read here: a
/// phone shows only so many, and leaves out the rest. Links make pieces too, and count.
const MAX_PIECES: usize = 30_000;

/// The body of a message of plain text as display blocks: [`text_blocks`], with `*bold*` and
/// `_italic_` drawn as that, without the marks.
///
/// Only what can hardly be meant as anything else is read so. A mark opens at the start of a word
/// and closes at the end of one, in the same paragraph, with no other of its kind between them: so
/// `2 * 3`, `*.txt`, `snake_case`, `_a_.txt`, `**`, `___` and `*_*_` stay as they are, and so does a web address.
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
    /// How many characters before it are neither marks nor spaces.
    words: usize,
    star: bool,
    opens: bool,
    closes: bool,
}

/// What stands between two spaces, as the marks in it are read. Places are bytes of the paragraph.
#[derive(Default)]
struct Token {
    start: usize,
    end: usize,
    marked: bool,
    /// Where a web address begins that isn't a link (too long for one): what follows is its own.
    address: Option<usize>,
    /// The last `.` that a letter or a digit comes after: up to it a mark is inside the name of a
    /// file or of a site (`_report_.pdf`, `_report_-final.pdf`).
    dot: Option<usize>,
}

/// The tokens of a paragraph that say something of a mark in them, in order, read once: however long
/// they are, no mark looks ahead.
fn tokens(spans: &[Span]) -> Vec<Token> {
    let mut found = Vec::new();
    let mut token = Token::default();
    let mut ends = |token: Token| {
        if token.marked && (token.address.is_some() || token.dot.is_some()) {
            found.push(token);
        }
    };
    let (mut offset, mut dot, mut before) = (0, None, None);
    for span in spans {
        for (at, c) in span.text.char_indices() {
            let here = offset + at;
            if c.is_whitespace() {
                token.end = here;
                ends(std::mem::replace(&mut token, Token { start: here, ..Token::default() }));
                dot = None;
            } else if c == '.' {
                dot = Some(here);
            } else if c.is_alphanumeric() {
                token.dot = dot.or(token.dot);
            }
            token.marked |= is_mark(c);
            if token.address.is_none() && span.link.is_none() && begins_an_address(&span.text, at) && !before.is_some_and(continues_a_word) {
                token.address = Some(here);
            }
            before = Some(c);
        }
        offset += span.text.len();
    }
    token.end = offset;
    ends(token);
    found
}

/// Whether a web address begins at byte `at` of `text`.
fn begins_an_address(text: &str, at: usize) -> bool {
    let rest = text.as_bytes().get(at..).unwrap_or_default();
    ["https://", "http://", "www."].iter().any(|p| rest.get(..p.len()).is_some_and(|r| r.eq_ignore_ascii_case(p.as_bytes())))
}

/// Whether `c` is part of a word, an accent written as a character of its own included, in any script.
fn continues_a_word(c: char) -> bool {
    c.is_alphanumeric() || is_part_of_a_letter(c)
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
            Some(first) if mark.closes && mark.words > first.words && mark.letters - first.letters <= MAX_MARKED => {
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
    let (mut offset, mut letters, mut words) = (0, 0, 0);
    let mut tokens = tokens(spans).into_iter().peekable();
    for (n, span) in spans.iter().enumerate() {
        if span.link.is_some() {
            before = span.text.chars().next_back().or(before);
            offset += span.text.len();
            letters += span.text.chars().count();
            words += 1;
            continue;
        }
        for (at, c) in span.text.char_indices() {
            if is_mark(c) {
                let here = offset + at;
                while tokens.next_if(|t| t.end <= here).is_some() {}
                let token = tokens.peek().filter(|t| t.start <= here);
                if token.is_some_and(|t| t.address.is_some_and(|from| from < here)) {
                    (before, letters, words) = (Some(c), letters + 1, words + 1);
                    continue;
                }
                let next = spans.get(n + 1).and_then(|s| s.text.chars().next());
                let after = span.text.get(at + 1..).and_then(|rest| rest.chars().next()).or(next);
                found.push(Mark {
                    span: n,
                    at,
                    offset: here,
                    letters,
                    words,
                    star: c == '*',
                    opens: before.is_none_or(|b| b != c && !continues_a_word(b) && !closes_a_word(b))
                        && after.is_some_and(|a| a != c && !a.is_whitespace()),
                    closes: before.is_some_and(|b| b != c && !b.is_whitespace())
                        && after.is_none_or(|a| a != c && !continues_a_word(a) && !opens_a_word(a))
                        && !token.is_some_and(|t| t.dot.is_some_and(|dot| dot > here)),
                });
            } else if !c.is_whitespace() {
                words += 1;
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
