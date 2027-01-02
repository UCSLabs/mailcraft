// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `*bold*` and `_italic_` in a message of plain text, as people write them and as mail programs
//! write a formatted text that they send without its formatting.

use std::ops::ControlFlow;

use mailcraft_names::extends_a_letter;

use crate::{Block, Span, text_blocks};

/// The most characters from one mark of a pair to the other, the first mark counted: a heading or a
/// sentence, not a page.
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
/// and closes at the end of one, in the same paragraph, with no other of its kind between them, and a
/// letter or a digit stands just inside each (after the last one a sentence may end: `*Now!*`). So
/// `2 * 3`, `*.txt`, `copy *.*`, `count(*)`, `snake_case`, `_a_.txt`, `_a = a_`, `**`, `___` and `*_*_`
/// stay as they are, and so does a web address.
pub fn mail_text_blocks(text: &str) -> Vec<Block> {
    let mut blocks = text_blocks(text);
    if !text.contains(is_mark) {
        return blocks;
    }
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
    /// How many `=` are before it: with one between them, two `_` belong to two names in a program.
    equals: usize,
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
    let (mut offset, mut dot, mut in_word) = (0, None, false);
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
            if token.address.is_none() && span.link.is_none() && begins_an_address(&span.text, at) && !in_word {
                token.address = Some(here);
            }
            in_word = ends_in_a_word(in_word, c);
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

/// Whether `c`, after a mark, would be part of a word, or go with the mark as an accent does.
fn continues_a_word(c: char) -> bool {
    c.is_alphanumeric() || extends_a_letter(c)
}

/// Whether `c` is a letter of a script that puts no space between words, or, as Korean does, writes
/// what follows a name right against it: after a closing `*`, one begins something new. (Not before an
/// opening one: `数量*单价*折扣` is a sum, and looks just like a word made bold.)
fn stands_unspaced(c: char) -> bool {
    matches!(c,
        '\u{e01}'..='\u{eff}' // Thai, Lao
        | '\u{1000}'..='\u{109f}' // Myanmar
        | '\u{1780}'..='\u{17ff}' // Khmer
        | '\u{3005}'..='\u{3007}' | '\u{3041}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{ff66}'..='\u{ff9f}' // kana
        | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}' // Han
        | '\u{ac00}'..='\u{d7a3}' // Hangul
    ) && !extends_a_letter(c)
}

/// Whether what ends with `c` ends inside a word, when what stands before `c` does or not (`in_word`):
/// an accent written as a character of its own goes on with a word, in any script, and what an emoji is
/// followed by (its variation selector, its skin tone) begins none.
fn ends_in_a_word(in_word: bool, c: char) -> bool {
    c.is_alphanumeric() || (in_word && extends_a_letter(c))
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
    let read = marks(spans, |mark| {
        let Some(waiting) = open.get_mut(usize::from(mark.star)) else { return ControlFlow::Continue(()) };
        match waiting.take() {
            Some(first)
                if mark.closes
                    && mark.words > first.words
                    && (mark.star || mark.equals == first.equals)
                    && mark.letters - first.letters <= MAX_MARKED =>
            {
                edges.push((first, true));
                edges.push((mark, false));
            }
            _ => *waiting = mark.opens.then_some(mark),
        }
        // (One pair too many is enough to know: a hostile paragraph may have a million.)
        if edges.len() / 2 > *left { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    });
    let pairs = edges.len() / 2;
    if pairs == 0 || read.is_break() {
        return None;
    }
    *left = left.saturating_sub(pairs);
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

/// Tells `found` the marks of a paragraph, in order, until it has enough. One inside a link is a
/// letter of the address.
fn marks(spans: &[Span], mut found: impl FnMut(Mark) -> ControlFlow<()>) -> ControlFlow<()> {
    if !spans.iter().any(|s| s.link.is_none() && s.text.contains(is_mark)) {
        return ControlFlow::Continue(());
    }
    let (mut before, mut in_word): (Option<char>, bool) = (None, false);
    let (mut offset, mut letters, mut words, mut equals) = (0, 0, 0, 0);
    // (Whether what is read so far ends with a letter or a digit, a sentence's end after it or not.)
    let mut said = false;
    let mut tokens = tokens(spans).into_iter().peekable();
    for (n, span) in spans.iter().enumerate() {
        if span.link.is_some() {
            before = span.text.chars().next_back().or(before);
            in_word = span.text.chars().fold(in_word, ends_in_a_word);
            offset += span.text.len();
            letters += span.text.chars().count();
            words += 1;
            said = true;
            continue;
        }
        for (at, c) in span.text.char_indices() {
            if is_mark(c) {
                let here = offset + at;
                while tokens.next_if(|t| t.end <= here).is_some() {}
                let token = tokens.peek().filter(|t| t.start <= here);
                if token.is_some_and(|t| t.address.is_some_and(|from| from < here)) {
                    (before, in_word, letters, words) = (Some(c), false, letters + 1, words + 1);
                    continue;
                }
                let next = spans.get(n + 1).map_or("", |s| s.text.as_str());
                let mut ahead = span.text.get(at + 1..).unwrap_or_default().chars().chain(next.chars());
                let after = ahead.next();
                // (In `*_both_*` the word begins after the other mark.)
                let first = if after.is_some_and(|a| a != c && is_mark(a)) { ahead.next() } else { after };
                found(Mark {
                    span: n,
                    at,
                    offset: here,
                    letters,
                    words,
                    equals,
                    star: c == '*',
                    opens: !in_word && before.is_none_or(|b| b != c && !closes_a_word(b)) && after != Some(c) && first.is_some_and(begins_a_sentence),
                    closes: said
                        && before.is_some_and(|b| b != c)
                        && after.is_none_or(|a| a != c && (!continues_a_word(a) || (c == '*' && stands_unspaced(a))) && !opens_a_word(a))
                        && !token.is_some_and(|t| t.dot.is_some_and(|dot| dot > here)),
                })?;
            } else if !c.is_whitespace() {
                words += 1;
            }
            equals += usize::from(c == '=');
            said = c.is_alphanumeric() || (said && (is_mark(c) || ends_a_sentence(c) || extends_a_letter(c)));
            (before, in_word) = (Some(c), ends_in_a_word(in_word, c));
            letters += 1;
        }
        offset += span.text.len();
    }
    ControlFlow::Continue(())
}

/// What may stand just after the first mark of a pair.
fn begins_a_sentence(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '\u{a1}' | '\u{bf}')
}

/// What may stand between the last letter and the second mark of a pair.
fn ends_a_sentence(c: char) -> bool {
    matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | '\u{2026}' | '\u{3002}' | '\u{ff01}' | '\u{ff1f}' | '\u{61f}')
}

/// Signs that stand at a word's end, or inside a path or a sum, and not in front of a word.
fn closes_a_word(c: char) -> bool {
    matches!(c, '.' | ',' | ';' | ')' | ']' | '}' | '/' | '\\' | '%' | '=' | '+' | '$' | '#' | '@' | '&')
}

/// Signs that stand in front of a word, or inside a path or a sum, and not at its end.
fn opens_a_word(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '/' | '\\' | '=' | '+' | '$' | '#' | '@' | '&')
}
