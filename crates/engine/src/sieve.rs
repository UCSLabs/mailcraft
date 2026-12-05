// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Sieve (RFC 5228) as MailCraft reads and quotes it (#2057): the bounded reader of a script's
//! tokens and comments, with where each is ([`lex_or_why`], which says where and why a text stops
//! being Sieve), and a value as one quoted string ([`quoted`]).
//!
//! **Nothing in a value becomes Sieve.** A value goes into a script as one quoted string: a quote
//! or a backslash in it is escaped, and a line break is a line break inside the string; nothing
//! else of the language means anything inside one, so no value can end it early and add a command
//! of its own. The reader ([`tokens`]) is the same grammar read back, bounded, and is what the
//! tests check every value against.
//!
//! **A script is hostile.** It is read within [`MAX_SCRIPT`] bytes and [`MAX_TOKENS`] tokens, and
//! nothing here panics on junk.

use std::ops::Range;

/// The largest script read back, in bytes (what the ManageSieve client takes).
pub const MAX_SCRIPT: usize = 1 << 20;
/// Most tokens read back from one script.
const MAX_TOKENS: usize = 100_000;

/// One token of a script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tok {
    Ident(String),
    /// `:days`, without its colon.
    Tag(String),
    /// A quoted string or a `text:` block, as its value (escapes and dot-stuffing taken out).
    Str(String),
    Num(u64),
    /// `[` `]` `(` `)` `{` `}` `,` `;`
    Punct(char),
}

/// A value as a Sieve quoted string: `"` and `\` escaped, every line break CRLF, and nothing but
/// tabs among the control characters (a NUL could end the string in some readers).
pub fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_add(2));
    out.push('"');
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push_str("\r\n");
            }
            '\n' => out.push_str("\r\n"),
            '\t' => out.push('\t'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A string list (`["a", "b"]`) of values, each one [`quoted`].
pub fn list<S: AsRef<str>>(items: &[S]) -> String {
    let items: Vec<String> = items.iter().map(|i| quoted(i.as_ref())).collect();
    format!("[{}]", items.join(", "))
}

/// What [`quoted`] makes of a value, as the reader gives it back: line breaks as `\n` (the
/// reader's own), the control characters it leaves out gone.
pub fn as_written(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push('\n');
            }
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// The tokens of a script (RFC 5228 §8.1), or `None` for one that isn't Sieve, or is larger than
/// [`MAX_SCRIPT`] or has more than [`MAX_TOKENS`]. Line breaks inside strings come back as `\n`.
pub fn tokens(script: &str) -> Option<Vec<Tok>> {
    Some(lex(script)?.toks.into_iter().map(|(t, _)| t).collect())
}

/// A comment of a script, where it is: its bytes, from its `#` or `/*` to the end of its line
/// (the line break not included) or past its `*/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub at: Range<usize>,
    /// A `/* … */` one (else a `#` one).
    pub bracketed: bool,
}

impl Comment {
    /// What it says, without its `#` or `/*` and `*/`: a part of `script`, the text it was read
    /// from (empty for another text).
    pub fn text<'a>(&self, script: &'a str) -> &'a str {
        let inner = if self.bracketed {
            self.at.start.checked_add(2).zip(self.at.end.checked_sub(2)).filter(|(a, b)| a <= b)
        } else {
            self.at.start.checked_add(1).map(|a| (a, self.at.end)).filter(|(a, b)| a <= b)
        };
        inner.and_then(|(a, b)| script.get(a..b)).unwrap_or_default()
    }
}

/// A script's tokens with where each is (its bytes), and its comments, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lexed {
    pub toks: Vec<(Tok, Range<usize>)>,
    pub comments: Vec<Comment>,
}

/// [`tokens`] with where each is, and the comments between them (counted with the tokens towards
/// [`MAX_TOKENS`]).
pub fn lex(script: &str) -> Option<Lexed> {
    lex_or_why(script).ok()
}

/// Why a script couldn't be read into tokens ([`lex_or_why`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LexFault {
    /// Larger than [`MAX_SCRIPT`].
    TooLarge,
    /// More than [`MAX_TOKENS`] tokens and comments.
    TooMany,
    /// A `/*` with no `*/`.
    Comment,
    /// A `"` with no closing one.
    String,
    /// A `text:` block with no line that is a lone `.`.
    Text,
    /// Something other than spaces and a comment after `text:` on its line.
    TextStart,
    /// A `:` that no name follows.
    Tag,
    /// A number larger than 2⁶⁴ − 1 (with its K, M or G).
    Number,
    /// A character that begins no token.
    Char,
}

/// Where a script stopped being Sieve, and why: `at` is the bytes of what is wrong (the opening
/// `"`, `/*` or `text:` of what isn't closed), on character boundaries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LexError {
    pub at: Range<usize>,
    pub fault: LexFault,
}

/// [`lex`], saying where and why a script that isn't Sieve stops being it.
pub fn lex_or_why(script: &str) -> Result<Lexed, LexError> {
    if script.len() > MAX_SCRIPT {
        return Err(LexError { at: 0..0, fault: LexFault::TooLarge });
    }
    let mut out = Lexed::default();
    let mut rest = script;
    let at = |rest: &str| script.len().saturating_sub(rest.len());
    loop {
        rest = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        let start = at(rest);
        if out.toks.len().saturating_add(out.comments.len()) > MAX_TOKENS {
            return Err(LexError { at: start..start, fault: LexFault::TooMany });
        }
        let Some(c) = rest.chars().next() else { return Ok(out) };
        let one = start..start.saturating_add(c.len_utf8());
        let fail = |fault: LexFault, len: usize| LexError { at: start..start.saturating_add(len), fault };
        let char_fault = LexError { at: one.clone(), fault: LexFault::Char };
        match c {
            '#' => {
                let line = rest.find('\n').unwrap_or(rest.len());
                let line = if rest.get(..line).is_some_and(|l| l.ends_with('\r')) { line.saturating_sub(1) } else { line };
                rest = rest.get(line..).ok_or(char_fault)?;
                out.comments.push(Comment { at: start..at(rest), bracketed: false });
                continue;
            }
            '/' if rest.starts_with("/*") => {
                let end = rest.get(2..).and_then(|r| r.find("*/")).ok_or(fail(LexFault::Comment, 2))?;
                rest = end.checked_add(4).and_then(|e| rest.get(e..)).ok_or(fail(LexFault::Comment, 2))?;
                out.comments.push(Comment { at: start..at(rest), bracketed: true });
                continue;
            }
            '[' | ']' | '(' | ')' | '{' | '}' | ',' | ';' => {
                rest = rest.get(1..).ok_or(char_fault)?;
                out.toks.push((Tok::Punct(c), start..at(rest)));
            }
            '"' => {
                let (value, after) = rest.get(1..).and_then(quoted_value).ok_or(fail(LexFault::String, 1))?;
                rest = after;
                out.toks.push((Tok::Str(value), start..at(rest)));
            }
            ':' => {
                let word = rest.get(1..).and_then(identifier).ok_or(fail(LexFault::Tag, 1))?;
                rest = word.len().checked_add(1).and_then(|e| rest.get(e..)).ok_or(fail(LexFault::Tag, 1))?;
                out.toks.push((Tok::Tag(word.to_ascii_lowercase()), start..at(rest)));
            }
            '0'..='9' => {
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                let number = fail(LexFault::Number, digits);
                let mut n: u64 = rest.get(..digits).and_then(|d| d.parse().ok()).ok_or(number.clone())?;
                rest = rest.get(digits..).ok_or(number.clone())?;
                let scale = match rest.chars().next() {
                    Some('K' | 'k') => 1 << 10,
                    Some('M' | 'm') => 1 << 20,
                    Some('G' | 'g') => 1 << 30,
                    _ => 1,
                };
                if scale > 1 {
                    n = n.checked_mul(scale).ok_or(fail(LexFault::Number, digits.saturating_add(1)))?;
                    rest = rest.get(1..).ok_or(number)?;
                }
                out.toks.push((Tok::Num(n), start..at(rest)));
            }
            _ => {
                let word = identifier(rest).ok_or(char_fault)?;
                rest = rest.get(word.len()..).ok_or(fail(LexFault::Char, word.len()))?;
                if word.eq_ignore_ascii_case("text") && rest.starts_with(':') {
                    let (value, after) = text_block(rest.get(1..).unwrap_or_default()).map_err(|fault| fail(fault, 5))?;
                    rest = after;
                    out.toks.push((Tok::Str(value), start..at(rest)));
                } else {
                    out.toks.push((Tok::Ident(word.to_ascii_lowercase()), start..at(rest)));
                }
            }
        }
    }
}

/// The identifier at the start of `s` (a letter or `_`, then letters, digits and `_`).
fn identifier(s: &str) -> Option<&str> {
    let first = s.chars().next()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    let len = s.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count();
    s.get(..len)
}

/// A quoted string's value from just after its opening quote, and what follows it.
fn quoted_value(s: &str) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut chars = s.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return Some((value, s.get(at.checked_add(1)?..)?)),
            // `\"` and `\\`; any other escaped character is itself (RFC 5228 §2.4.2).
            '\\' => value.push(chars.next()?.1),
            '\r' => {}
            c => value.push(c),
        }
    }
    None
}

/// A `text:` block from just after its colon: the lines up to the one that is a lone `.`, with a
/// line's leading dot of two taken out (RFC 5228 §2.4.2), and what follows it.
fn text_block(s: &str) -> Result<(String, &str), LexFault> {
    // Spaces, and a comment, may follow `text:` on its line.
    let line_end = s.find('\n').ok_or(LexFault::Text)?;
    let first = s.get(..line_end).unwrap_or_default().trim_matches([' ', '\t', '\r']);
    if !(first.is_empty() || first.starts_with('#')) {
        return Err(LexFault::TextStart);
    }
    let mut rest = line_end.checked_add(1).and_then(|e| s.get(e..)).ok_or(LexFault::Text)?;
    let mut value = String::new();
    loop {
        let end = rest.find('\n').ok_or(LexFault::Text)?;
        let whole = rest.get(..end).ok_or(LexFault::Text)?;
        let line = whole.strip_suffix('\r').unwrap_or(whole);
        rest = end.checked_add(1).and_then(|e| rest.get(e..)).ok_or(LexFault::Text)?;
        if line == "." {
            return Ok((value, rest));
        }
        value.push_str(line.strip_prefix('.').filter(|_| line.starts_with("..")).unwrap_or(line));
        value.push('\n');
    }
}
