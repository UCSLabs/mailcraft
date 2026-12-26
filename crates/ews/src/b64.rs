// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Base64 (RFC 4648), strictly read: what a server sends as a message's `MimeContent`.

/// The bytes `text` stands for, or none when it is not base64: only the alphabet, white space
/// between the groups, and the padding at the end. At most `limit` bytes of text are looked at
/// (more is no answer). (The stand-in reads a request's attachments with it; an answer's
/// `MimeContent` is read with a [`Decoder`] as it arrives.)
#[cfg(any(test, feature = "stand-in"))]
pub(crate) fn decode(text: &str, limit: usize) -> Option<Vec<u8>> {
    if text.len() > limit {
        return None;
    }
    let mut out = Vec::with_capacity(text.len().saturating_mul(3) / 4);
    let mut decoder = Decoder::default();
    if decoder.feed(text.as_bytes(), &mut out, usize::MAX) != Fed::Taken || !decoder.finish() {
        return None;
    }
    // (The room asked for above went by the text, white space and all: what is kept is only what
    // it decoded to, so that whoever counts what it holds by the length counts all of it.)
    out.shrink_to_fit();
    Some(out)
}

/// What a piece of text fed to a [`Decoder`] came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fed {
    /// Decoded onto what came before it.
    Taken,
    /// It is not base64 (or nothing may follow what came before it): nothing more is taken.
    NotBase64,
    /// What it decodes to would pass the most that is kept: nothing more is taken.
    TooLong,
}

/// Base64 read a piece at a time, as it arrives (the text of an element, which the reader of an
/// answer hands over in pieces), straight onto the bytes it stands for: the text itself is never
/// kept. Read as strictly as [`decode`].
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Decoder {
    bits: u32,
    have: u32,
    pad: usize,
}

impl Decoder {
    /// Decodes `text` onto `out`, which may hold at most `most` bytes in all.
    pub(crate) fn feed(&mut self, text: &[u8], out: &mut Vec<u8>, most: usize) -> Fed {
        for b in text {
            let value = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                b'=' => {
                    self.pad = self.pad.saturating_add(1);
                    continue;
                }
                b' ' | b'\t' | b'\r' | b'\n' => continue,
                _ => return Fed::NotBase64,
            };
            // (Nothing follows padding.)
            if self.pad > 0 {
                return Fed::NotBase64;
            }
            self.bits = (self.bits << 6) | u32::from(value);
            self.have += 6;
            if self.have >= 8 {
                self.have -= 8;
                if out.len() >= most {
                    return Fed::TooLong;
                }
                let Ok(byte) = u8::try_from((self.bits >> self.have) & 0xff) else { return Fed::NotBase64 };
                out.push(byte);
                self.bits &= (1 << self.have) - 1;
            }
        }
        Fed::Taken
    }

    /// Whether what was fed ends as base64 may: with no more than two of padding.
    pub(crate) fn finish(&self) -> bool {
        self.pad <= 2
    }
}
