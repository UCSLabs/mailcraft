// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Grammar and style from a LanguageTool server on this computer.

use std::net::Ipv4Addr;
use std::ops::Range;
use std::time::Duration;

use serde_json::Value;

use crate::{NetError, http};

/// At most this many bytes from the editable draft are checked.
pub const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_REPLY_BYTES: usize = 1024 * 1024;
const MAX_MATCHES: usize = 256;
const MAX_SUGGESTIONS: usize = 5;
const MAX_DISPLAY_CHARS: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Grammar,
    Style,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// A range in Unicode scalar values, for the composer.
    pub chars: Range<usize>,
    pub kind: Kind,
    pub message: String,
    pub suggestions: Vec<String>,
}

/// Check plain draft text with a server listening on the standard loopback port.
pub fn check(language: &str, text: &str) -> Result<Vec<Issue>, NetError> {
    check_at(8081, language, text)
}

pub(crate) fn check_at(port: u16, language: &str, text: &str) -> Result<Vec<Issue>, NetError> {
    if language.is_empty() || language.len() > 35 || !language.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
        return Err(config("The proofreading language is invalid"));
    }
    let text = text.get(..text.floor_char_boundary(MAX_TEXT_BYTES)).unwrap_or_default();
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    // No name to resolve, settings URL, proxy, authorization header or redirect.
    let url = http::Url { host: Ipv4Addr::LOCALHOST.to_string(), port, secure: false, path: "/v2/check".into() };
    let body = http::form(&[("language", language), ("text", text)]);
    let reply = http::request(
        &url,
        &http::Request {
            method: "POST",
            headers: &[("Accept", "application/json"), ("Content-Type", "application/x-www-form-urlencoded")],
            body: Some(body.as_bytes()),
            patience: Duration::from_secs(8),
            max_body: MAX_REPLY_BYTES,
        },
    )?;
    if reply.status != 200 {
        return Err(config("The local LanguageTool server did not complete the check"));
    }
    read_reply(&reply.body, text)
}

fn config(message: &'static str) -> NetError {
    NetError::Config(message.into())
}

pub(crate) fn read_reply(bytes: &[u8], sent: &str) -> Result<Vec<Issue>, NetError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| config("Invalid response from the local LanguageTool server"))?;
    let matches = value.get("matches").and_then(Value::as_array).ok_or_else(|| config("The LanguageTool response has no matches list"))?;
    // The server counts UTF-16 code units. A boundary inside a surrogate pair
    // must never name half of a character in the document.
    let mut boundaries = vec![Some(0)];
    for (index, ch) in sent.chars().enumerate() {
        if ch.len_utf16() == 2 {
            boundaries.push(None);
        }
        boundaries.push(Some(index + 1));
    }
    Ok(matches.iter().take(MAX_MATCHES).filter_map(|entry| read_issue(entry, &boundaries)).collect())
}

fn read_issue(entry: &Value, boundaries: &[Option<usize>]) -> Option<Issue> {
    let rule = entry.get("rule")?;
    let kind = match rule.get("issueType")?.as_str()? {
        "grammar" => Kind::Grammar,
        "style" => Kind::Style,
        _ => return None,
    };
    let start = usize::try_from(entry.get("offset")?.as_u64()?).ok()?;
    let length = usize::try_from(entry.get("length")?.as_u64()?).ok()?;
    let begin = (*boundaries.get(start)?)?;
    let end = (*boundaries.get(start.checked_add(length)?)?)?;
    if begin == end {
        return None;
    }
    let message = entry.get("message")?.as_str()?.chars().take(MAX_DISPLAY_CHARS).collect();
    let suggestions = entry
        .get("replacements")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_SUGGESTIONS)
        .filter_map(|replacement| replacement.get("value")?.as_str())
        .filter(|text| !text.chars().any(char::is_control) && text.chars().count() <= MAX_DISPLAY_CHARS)
        .map(str::to_owned)
        .collect();
    Some(Issue { chars: begin..end, kind, message, suggestions })
}
