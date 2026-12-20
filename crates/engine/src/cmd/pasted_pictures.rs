// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pictures written into pasted HTML (`<img src="data:image/png;base64,…">`): what a copy in the
//! reading pane writes for a picture it holds, so that a logo in a signature goes with its text.
//!
//! Nothing is fetched: a picture is the bytes the reading pane decoded from its address, a
//! picture by its own bytes, and it is asked about only where the pane shows it
//! (`mailcraft_html::Attached::data`, through `ImgRef::data`): never by a name the HTML could
//! write again elsewhere. It is kept within the caps of the place it is pasted into (a
//! signature's, a message's); one that does not fit is left out, and the text is pasted without
//! it. Pictures from any pasted HTML are kept this way, not only those of a copy MailCraft made.

use std::collections::HashSet;
use std::sync::Arc;

use mailcraft_model::pictures::{self as model, MAX_PICTURE_BYTES, picture_mime};
use mailcraft_model::signature::Signature;

use super::fail;
use crate::session::{Compose, SignatureEdit};
use crate::{CmdError, Session};

/// Where the pictures written into a paste are kept: the open signature, or the message being
/// written. Each picture is kept once however often the paste shows it alike (the same bytes,
/// width and description); written with another width or description, it is a picture of its own.
/// It keeps them as the paste is read, before the paste is known to fit: a paste refused after
/// that leaves nothing behind only because `Session::run` restores the message and the open
/// signature when a command fails.
pub(super) struct Keeper<'a> {
    place: Place<'a>,
    kept: Vec<(Arc<Vec<u8>>, Option<u16>, String, u32)>,
    /// Each picture's bytes as they were made to fit where they go, or `None` when they were not
    /// kept: a paste may name one many times, and a picture is decoded and saved again once.
    fitted: Vec<(Arc<Vec<u8>>, Option<Arc<Vec<u8>>>)>,
}

enum Place<'a> {
    /// The open signature with the pictures it holds now, those its text no longer shows among
    /// them (one cut may be pasted back by the same paste: it lets them go when it is saved, or
    /// when Insert Picture needs their room), and the last picture id given out
    /// ([`SignatureEdit::picture_seq`]): a new picture's is above it, so that none takes the id
    /// of one undo may show again.
    Signature { e: &'a mut SignatureEdit, sig: Box<Signature>, seq: u32 },
    /// The message, and the ids it keeps: those its text holds, those the paste names of its own,
    /// and the pictures just added (or a later one near the cap would drop them to make room).
    Message { c: &'a mut Compose, held: HashSet<u32> },
}

impl<'a> Keeper<'a> {
    /// Where the pictures written into a paste go; `named`, the message's own pictures the paste
    /// names, which a new one never makes room by letting go of.
    pub(super) fn of(s: &'a mut Session, named: HashSet<u32>) -> Result<Self, CmdError> {
        if let Some(e) = s.signature_edit.as_mut() {
            let mut sig = Box::new(e.signature.clone());
            // Words typed since make an HTML signature rich text again, as its text replaced
            // would (`Signature::set_body`), without letting go of the pictures it holds.
            if sig.body() != e.body.text() {
                sig.set_html(None).map_err(|err| fail(err.to_string()))?;
            }
            let seq = e.picture_seq;
            return Ok(Keeper { place: Place::Signature { e, sig, seq }, kept: Vec::new(), fitted: Vec::new() });
        }
        let c = s.compose.as_mut().ok_or_else(|| fail("no message is being written"))?;
        let mut held = named;
        held.extend(super::format::message_shows(c.body.text()));
        Ok(Keeper { place: Place::Message { c, held }, kept: Vec::new(), fitted: Vec::new() })
    }

    /// The id the picture `bytes` stands by in the text, kept with its description and width;
    /// `None` when it doesn't fit, or isn't a picture.
    pub(super) fn keep(&mut self, bytes: &Arc<Vec<u8>>, alt: &str, width: Option<u16>) -> Option<u32> {
        // (The look first, then the same bytes: by their allocation, else compared.)
        let same = |b: &Arc<Vec<u8>>| Arc::ptr_eq(b, bytes) || b.as_slice() == bytes.as_slice();
        if let Some((.., id)) = self.kept.iter().find(|(b, w, a, _)| *w == width && a == alt && same(b)) {
            return Some(*id);
        }
        // A signature holding as many pictures as it may takes none, and nothing is decoded for it.
        if let Place::Signature { sig, .. } = &self.place
            && sig.pictures().len() >= mailcraft_model::signature::MAX_PICTURES
        {
            return None;
        }
        let data = match self.fitted.iter().find(|(b, _)| same(b)) {
            Some((_, done)) => Arc::clone(done.as_ref()?),
            None => {
                // Made to fit where it goes, as Insert Picture there makes one: a signature takes
                // smaller pictures than a message (a photo copied in a message is often over its
                // cap).
                let (data, _) = match self.place {
                    Place::Signature { .. } => crate::picture_fit::fit_signature(bytes.to_vec()),
                    Place::Message { .. } => crate::picture_fit::fit(bytes.to_vec()),
                };
                let data = Some(Arc::new(data)).filter(|d| d.len() <= MAX_PICTURE_BYTES);
                self.fitted.push((Arc::clone(bytes), data.clone()));
                data?
            }
        };
        let kept = self.hold(&data, alt, width);
        if kept.is_none()
            && let Some(entry) = self.fitted.iter_mut().find(|(b, _)| Arc::ptr_eq(b, bytes) || b.as_slice() == bytes.as_slice())
        {
            // Not held now, it isn't later in the same paste: the room only shrinks.
            entry.1 = None;
        }
        let id = kept?;
        self.kept.push((Arc::clone(bytes), width, alt.to_string(), id));
        Some(id)
    }

    /// `data`, made to fit, kept with its description and width where the paste goes: its id.
    fn hold(&mut self, data: &Arc<Vec<u8>>, alt: &str, width: Option<u16>) -> Option<u32> {
        let ext = match picture_mime(data)? {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            _ => "webp",
        };
        let name = format!("pasted-{}.{ext}", self.kept.len());
        // Described as the HTML has it, an empty description too: a signature would otherwise take
        // the generated name's (`pasted 0`).
        let alt = Some(alt);
        let id = match &mut self.place {
            Place::Signature { sig, seq, .. } => {
                let id = sig.hold_picture(*seq, &name, data.to_vec(), alt).ok()?;
                *seq = id;
                if let Some(width) = width {
                    let _ = sig.set_picture(id, Some(Some(width)), None);
                }
                id
            }
            Place::Message { c, held } => {
                let id = model::add(&mut c.pictures, &mut c.picture_seq, held, &name, data.to_vec(), alt, width).ok()?;
                held.insert(id);
                id
            }
        };
        Some(id)
    }

    /// The open signature keeps the pictures added beside those it held; nothing changes when
    /// none was.
    pub(super) fn finish(self) {
        if let Place::Signature { e, sig, seq } = self.place
            && !self.kept.is_empty()
        {
            e.signature = *sig;
            e.picture_seq = seq;
        }
    }
}
