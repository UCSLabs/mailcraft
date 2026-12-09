// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Address syntax typed in a recipient field.

use std::iter::Peekable;
use std::str::Chars;

struct Reader<'a> {
    chars: Peekable<Chars<'a>>,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Self {
        Self { chars: text.chars().peekable() }
    }

    fn take(&mut self, c: char) -> bool {
        self.chars.next_if_eq(&c).is_some()
    }

    fn cfws(&mut self) -> Option<()> {
        loop {
            match self.chars.peek().copied() {
                Some(' ' | '\t') => {
                    self.chars.next();
                }
                Some('\r') => {
                    self.chars.next();
                    if !self.take('\n') || !matches!(self.chars.peek(), Some(' ' | '\t')) {
                        return None;
                    }
                }
                Some('(') => {
                    self.chars.next();
                    let mut depth = 1usize;
                    while depth > 0 {
                        match self.chars.next()? {
                            '(' => {
                                depth = depth.checked_add(1)?;
                                if depth > 128 {
                                    return None;
                                }
                            }
                            ')' => depth -= 1,
                            '\\' => {
                                let c = self.chars.next()?;
                                if c.is_control() && c != '\t' {
                                    return None;
                                }
                            }
                            '\r' => {
                                if !self.take('\n') || !matches!(self.chars.peek(), Some(' ' | '\t')) {
                                    return None;
                                }
                            }
                            c if c.is_ascii_control() && c != '\t' => return None,
                            _ => {}
                        }
                    }
                }
                _ => return Some(()),
            }
        }
    }

    fn atom(&mut self) -> Option<String> {
        let mut out = String::new();
        while let Some(c) = self.chars.peek().copied() {
            if c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~".contains(c) || !c.is_ascii() {
                out.push(c);
                self.chars.next();
            } else {
                break;
            }
        }
        (!out.is_empty()).then_some(out)
    }

    fn quoted(&mut self) -> Option<String> {
        if !self.take('"') {
            return None;
        }
        let mut out = String::new();
        loop {
            match self.chars.next()? {
                '"' => return Some(out),
                '\\' => {
                    let c = self.chars.next()?;
                    if !c.is_ascii() || c.is_control() {
                        return None;
                    }
                    out.push(c);
                }
                '\r' => {
                    if !self.take('\n') || !matches!(self.chars.peek(), Some(' ' | '\t')) {
                        return None;
                    }
                }
                '\t' => out.push(' '),
                c if c.is_ascii_control() => return None,
                c => out.push(c),
            }
        }
    }

    fn domain(&mut self) -> Option<String> {
        self.cfws()?;
        if self.take('[') {
            let mut out = String::from("[");
            loop {
                match self.chars.next()? {
                    ']' => {
                        out.push(']');
                        return Some(out);
                    }
                    '\\' => {
                        let c = self.chars.next()?;
                        if !c.is_ascii() || c.is_control() {
                            return None;
                        }
                        out.push('\\');
                        out.push(c);
                    }
                    ' ' | '\t' => {}
                    '\r' => {
                        if !self.take('\n') || !matches!(self.chars.peek(), Some(' ' | '\t')) {
                            return None;
                        }
                    }
                    c if c.is_ascii_graphic() && c != '[' => out.push(c),
                    _ => return None,
                }
            }
        }
        let mut domain = self.atom()?;
        loop {
            self.cfws()?;
            if !self.take('.') {
                return Some(domain);
            }
            self.cfws()?;
            domain.push('.');
            domain.push_str(&self.atom()?);
        }
    }
}

/// Read an address as it is written in a header and produce its SMTP mailbox.
pub(crate) fn email(text: &str, allow_route: bool) -> Option<String> {
    let mut r = Reader::new(text);
    r.cfws()?;
    if allow_route && r.take('@') {
        loop {
            r.domain()?;
            r.cfws()?;
            if r.take(':') {
                break;
            }
            if !r.take(',') {
                return None;
            }
            r.cfws()?;
            if !r.take('@') {
                return None;
            }
        }
        r.cfws()?;
    }
    let mut local = String::new();
    let mut quoted = false;
    loop {
        r.cfws()?;
        if r.chars.peek() == Some(&'"') {
            quoted = true;
            local.push_str(&r.quoted()?);
        } else {
            local.push_str(&r.atom()?);
        }
        r.cfws()?;
        if !r.take('.') {
            break;
        }
        local.push('.');
    }
    if !r.take('@') {
        return None;
    }
    let domain = r.domain()?;
    r.cfws()?;
    if r.chars.next().is_some() {
        return None;
    }
    if quoted {
        local = format!("\"{}\"", local.replace('\\', "\\\\").replace('"', "\\\""));
    }
    Some(format!("{local}@{domain}"))
}

pub(crate) fn only_cfws(text: &str) -> bool {
    let mut r = Reader::new(text);
    r.cfws().is_some() && r.chars.next().is_none()
}

pub(crate) fn phrase(text: &str) -> Option<String> {
    let mut r = Reader::new(text);
    let mut out = String::new();
    while let Some(c) = r.chars.peek().copied() {
        match c {
            '"' => out.push_str(&r.quoted()?),
            '(' => {
                r.cfws()?;
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            '\r' => {
                r.cfws()?;
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c if c.is_ascii_control() && c != '\t' => return None,
            c => {
                out.push(c);
                r.chars.next();
            }
        }
    }
    Some(out.trim().to_string())
}

/// A comment at the end of a bare mailbox, for its optional display name.
pub(crate) fn trailing_comment(text: &str) -> Option<String> {
    let mut quoted = false;
    let mut escaped = false;
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut last = None;
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if (quoted || depth > 0) && c == '\\' {
            escaped = true;
        } else if depth > 0 {
            match c {
                '(' => depth = depth.checked_add(1)?,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        last = Some((start, i));
                    }
                }
                _ => {}
            }
        } else if c == '"' {
            quoted = !quoted;
        } else if !quoted && c == '(' {
            depth = 1;
            start = i;
        }
    }
    let (start, end) = last?;
    let before = text.get(..start)?;
    let after = text.get(end + 1..)?;
    if !before.contains('@') || !after.trim().is_empty() {
        return None;
    }
    Some(super::address::unescape(text.get(start + 1..end)?).trim().to_string())
}
