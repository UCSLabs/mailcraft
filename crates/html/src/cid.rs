// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Shared rules for the MIME reader and the mailbox when matching an HTML picture to a part.
use std::collections::HashMap;

const MAX_ID_BYTES: usize = 998;

/// Index into the original sequence of message parts, including ones without a Content-ID.
pub struct Index<'a> {
    /// The first part of each `Content-ID`, as written.
    exact: HashMap<&'a str, usize>,
    /// The first part of each `Content-ID` in lower case.
    folded: HashMap<String, usize>,
}

impl<'a> Index<'a> {
    pub fn new(ids: impl Iterator<Item = &'a str>) -> Self {
        let mut exact = HashMap::new();
        let mut folded = HashMap::new();
        for (i, id) in ids.enumerate().filter(|(_, id)| !id.is_empty()) {
            exact.entry(id).or_insert(i);
            folded.entry(id.to_ascii_lowercase()).or_insert(i);
        }
        Self { exact, folded }
    }

    /// The first matching part for an unescaped Content-ID.
    pub fn first(&self, id: &str) -> Option<usize> {
        self.exact.get(id).copied()
    }

    /// Prefer exact spelling, then decoded spelling, then the earliest case-insensitive match.
    pub fn find(&self, src: &str) -> Option<usize> {
        if self.exact.is_empty() {
            return None;
        }
        let id = content_id(src.as_bytes())?;
        let decoded = percent_decode(&id);
        self.exact.get(id.as_str()).or_else(|| self.exact.get(decoded.as_str())).copied().or_else(|| {
            let either = [self.folded.get(&id.to_ascii_lowercase()), self.folded.get(&decoded.to_ascii_lowercase())];
            either.into_iter().flatten().min().copied()
        })
    }
}

/// The id a picture's address `src` names, as written and with `%xx` decoded, in lower case.
pub fn names(src: &str) -> Option<[String; 2]> {
    let id = content_id(src.as_bytes())?;
    Some([percent_decode(&id).to_ascii_lowercase(), id.to_ascii_lowercase()])
}

/// The content id a `src` value names, when it is a `cid:` address.
fn content_id(src: &[u8]) -> Option<String> {
    let src = src.trim_ascii();
    let scheme = src.get(..4)?;
    if !scheme.eq_ignore_ascii_case(b"cid:") {
        return None;
    }
    let id = src.get(4..)?.trim_ascii();
    // The angle brackets as written, or as an attribute escapes them (a quote carries `&lt;…&gt;`).
    let id = id.strip_prefix(b"<").or_else(|| strip_prefix_ignore_case(id, b"&lt;")).unwrap_or(id);
    let id = id.strip_suffix(b">").or_else(|| strip_suffix_ignore_case(id, b"&gt;")).unwrap_or(id);
    if id.is_empty() || id.len() > MAX_ID_BYTES {
        return None;
    }
    std::str::from_utf8(id).ok().map(str::to_string)
}

fn strip_prefix_ignore_case<'a>(bytes: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    let (head, rest) = bytes.split_at_checked(prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then_some(rest)
}

fn strip_suffix_ignore_case<'a>(bytes: &'a [u8], suffix: &[u8]) -> Option<&'a [u8]> {
    let (rest, tail) = bytes.split_at_checked(bytes.len().checked_sub(suffix.len())?)?;
    tail.eq_ignore_ascii_case(suffix).then_some(rest)
}

/// `%40` and the like decoded; anything that isn't a valid escape, or doesn't give UTF-8, is left.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let escape = (b == b'%').then(|| text.get(i + 1..i + 3)).flatten().and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escape {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// The type of the picture `data` is, by its own bytes.
pub fn picture_kind(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.get(..4) == Some(b"RIFF".as_slice()) && data.get(8..12) == Some(b"WEBP".as_slice()) {
        Some("image/webp")
    } else {
        None
    }
}
