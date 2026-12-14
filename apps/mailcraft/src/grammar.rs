// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use std::sync::mpsc::{Sender, channel, sync_channel};

use mailcraft_net::languagetool;
use mailcraft_ui_egui::grammar::{Answer, Check, Issue};

struct Job {
    language: String,
    text: String,
    answer: Sender<Answer>,
}

pub(crate) fn host(ctx: egui::Context) -> Option<Check> {
    // One worker across all drafts. No queued draft text remains when a
    // checker is busy, so the editor retries only with its current text.
    let (send, receive) = sync_channel::<Job>(0);
    std::thread::Builder::new()
        .name("local grammar".into())
        .spawn(move || {
            while let Ok(job) = receive.recv() {
                let result = languagetool::check(&job.language, &job.text)
                    .map(|matches| {
                        matches
                            .into_iter()
                            .map(|issue| Issue {
                                chars: issue.chars,
                                style: issue.kind == languagetool::Kind::Style,
                                message: issue.message,
                                suggestions: issue.suggestions,
                            })
                            .collect()
                    })
                    .map_err(|_| ());
                let _ = job.answer.send(result);
                ctx.request_repaint();
            }
        })
        .ok()?;
    Some(Box::new(move |language, text| {
        let (answer, result) = channel();
        send.try_send(Job { language, text, answer }).ok()?;
        Some(result)
    }))
}
