// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Closing MailCraft while whoever drives it through the control channel still waits: every request
//! is answered, and a message they began is in Drafts.

use serde_json::{Value, json};

use crate::{ControlRequest, MailApp};

impl MailApp {
    /// `answer` is what the control channel's `req` came to: a message it began with something
    /// written in it is kept, whatever closes it before it is sent
    /// ([`mailcraft_engine::Session::note_begun`]).
    pub(crate) fn note_written(&mut self, req: &ControlRequest, answer: &Value) {
        let Some(result) = answer.get("result") else { return };
        // (A command is named in the params, with params of its own, or is the method itself, as
        // `control::handle` reads a request.)
        let params = match req.method.as_str() {
            "engine.execute" | "command" => req.params.get("params").unwrap_or(&Value::Null),
            _ => &req.params,
        };
        self.session.note_begun(params, result);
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
