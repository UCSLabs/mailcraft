// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Bounded HTTPS for the model downloads explicitly requested by the desktop owner.

use std::{io::Write, time::Duration};

use crate::http::{self, MAX_LONG_URL, StreamPatience, Url};

/// Stream one pinned model to a staging file. The caller separately verifies its SHA-256 before use.
pub fn download(address: &str, bytes: u64, sink: &mut dyn Write) -> bool {
    let parse = |text: &str| Url::parse_within(text, MAX_LONG_URL).ok().filter(is_model_host);
    let Some(mut url) = parse(address) else { return false };
    let patience = StreamPatience { connect: Duration::from_secs(10), idle: Duration::from_secs(15), total: Duration::from_secs(300) };
    for _ in 0..5 {
        let single_response = |head: &http::Streamed| head.status == 200 && head.length.is_none_or(|length| length == bytes);
        let Ok(response) = http::stream(&url, &[("Accept", "application/octet-stream")], patience, bytes, &single_response, sink) else {
            return false;
        };
        match response.status {
            200 => return response.written == bytes,
            301 | 302 | 303 | 307 | 308 => {
                let Some(next) = response.location.as_deref().and_then(parse) else { return false };
                url = next;
            }
            _ => return false,
        }
    }
    false
}

fn is_model_host(url: &Url) -> bool {
    url.secure
        && matches!(url.port, 0 | 443)
        && matches!(url.host.as_str(), "argos-net.com" | "data.argosopentech.com" | "github.com" | "release-assets.githubusercontent.com")
}

#[cfg(test)]
#[path = "translation_download_tests.rs"]
mod tests;
