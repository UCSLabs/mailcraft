// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Closing MailCraft while whoever drives it through the control channel still waits: every request
//! is answered, and a message they began is in Drafts.

use mailcraft_engine::Compose;
use serde_json::{Value, json};

use crate::{ControlRequest, MailApp};

impl MailApp {
    /// `answer` is what the control channel's `req` came to. A message it began with something
    /// written in it (`mail.new` with a subject and a body) counts as unchanged, since nobody has
    /// touched it since; if MailCraft closes before it is sent it is still kept in Drafts
    /// ([`MailApp::begun_and_unsaved`]).
    pub(crate) fn note_written(&mut self, req: &ControlRequest, answer: &Value) {
        let Some(id) = answer.pointer("/result/compose").and_then(Value::as_u64) else { return };
        let params = req.params.get("params").unwrap_or(&Value::Null);
        let written = |key: &str| params.get(key).and_then(Value::as_str).is_some_and(|text| !text.trim().is_empty());
        if ["to", "cc", "bcc", "subject", "body", "mailto"].iter().any(|key| written(key)) {
            // (Only those still open are kept in mind.)
            let session = &self.session;
            self.written_for.retain(|id| session.composing_by_id(*id).is_some());
            self.written_for.insert(id);
        }
    }

    /// Whether `c` was begun through the control channel with something written in it, and was
    /// never saved.
    pub(crate) fn begun_and_unsaved(&self, c: &Compose) -> bool {
        c.draft.is_none() && self.written_for.contains(&c.id)
    }

    /// Whoever drives the window through the control channel is told what became of what it asked:
    /// a request the window hasn't taken in isn't carried out any more (a message it was to send
    /// is in Drafts, where closing puts what is being written), nor is what the owner was still
    /// being asked about. The channel takes no other request.
    pub(crate) fn answer_before_leaving(&mut self) {
        let refused = |why: String| json!({"ok": false, "error": why});
        if let Some(rx) = self.control_rx.take() {
            for req in rx.try_iter().filter(|req| req.ticket().take()) {
                let _ = req.reply.send(refused(crate::control::NOT_BEFORE_CLOSING.into()));
            }
        }
        for asked in self.asking.drain(..) {
            asked.answer(refused(format!("MailCraft closed before the owner answered about `{}`: nothing was done", asked.id)));
        }
        for (_, _, _, reply, ..) in self.pending_shots.drain(..) {
            let _ = reply.send(refused("MailCraft closed before the screenshot was taken".into()));
        }
    }
}
