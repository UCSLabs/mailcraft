// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Local grammar checks for text the composer can identify as the owner's.

use std::ops::Range;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{Context, Id, Ui};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::MailApp;

const QUIET_SECONDS: f64 = 1.0;
const RETRY_SECONDS: f64 = 15.0;
const MAX_DRAFT_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub chars: Range<usize>,
    pub style: bool,
    pub message: String,
    pub suggestions: Vec<String>,
}

pub type Answer = Result<Vec<Issue>, ()>;
pub type Check = Box<dyn Fn(String, String) -> Option<Receiver<Answer>> + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Input {
    language: String,
    text: String,
    revision: (u64, usize),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) issue: Issue,
    words: String,
}

#[derive(Default)]
struct State {
    input: Option<Input>,
    ready_at: f64,
    pending: Option<Receiver<Answer>>,
    complete: bool,
    failed: bool,
    marks: Vec<Mark>,
}

impl State {
    fn update(&mut self, input: Option<Input>, now: f64) {
        if self.input != input {
            *self = Self { input, ready_at: now + QUIET_SECONDS, ..Self::default() };
        }
    }

    fn receive(&mut self, now: f64) {
        let Some(pending) = self.pending.take() else { return };
        match pending.try_recv() {
            Ok(Ok(issues)) => {
                if let Some(input) = &self.input {
                    self.marks = issues.into_iter().filter_map(|issue| mark(&input.text, issue)).collect();
                }
                self.complete = true;
                self.failed = false;
            }
            Ok(Err(())) | Err(TryRecvError::Disconnected) => {
                self.ready_at = now + RETRY_SECONDS;
                self.failed = true;
            }
            Err(TryRecvError::Empty) => self.pending = Some(pending),
        }
    }
}

fn mark(text: &str, issue: Issue) -> Option<Mark> {
    let mut positions = text.char_indices().map(|(at, _)| at).chain(std::iter::once(text.len()));
    let start = positions.nth(issue.chars.start)?;
    let length = issue.chars.end.checked_sub(issue.chars.start)?;
    let end = positions.nth(length.checked_sub(1)?)?;
    Some(Mark { words: text.get(start..end)?.to_owned(), issue })
}

fn language_tag(locale: Option<&str>) -> String {
    let mut tag = locale.unwrap_or("auto").replace('_', "-");
    // System dictionaries can use underscore separators and private-use
    // suffixes, including the one MailCraft uses for its built-in dictionary.
    if let Some(at) = tag.as_bytes().windows(3).position(|bytes| bytes.eq_ignore_ascii_case(b"-x-")) {
        tag.truncate(at);
    }
    tag
}

fn input(app: &MailApp, ctx: &Context) -> Option<Input> {
    if !app.ui.check_grammar_as_you_type {
        return None;
    }
    let text = app.session.grammar_text(MAX_DRAFT_BYTES)?;
    let body = &app.session.compose.as_ref()?.body;
    if text.trim().is_empty() {
        return None;
    }
    let language = language_tag(crate::spelling::writing_locale(app, ctx).as_deref());
    Some(Input { language, text, revision: (body.undo_pushes(), body.undo_len()) })
}

pub(crate) fn tick(app: &MailApp, ctx: &Context, editor: Id) -> Vec<Mark> {
    let Some(check) = &app.services.grammar else { return Vec::new() };
    let state: Arc<Mutex<State>> = ctx.data_mut(|data| data.get_temp_mut_or_default::<Arc<Mutex<State>>>(editor.with("grammar")).clone());
    let Ok(mut state) = state.lock() else { return Vec::new() };
    let now = ctx.input(|i| i.time);
    let previously_failed = state.failed;
    state.update(input(app, ctx), now);
    state.receive(now);
    if previously_failed != state.failed {
        ctx.request_repaint();
    }
    if let Some(input) = &state.input
        && !state.complete
        && state.pending.is_none()
    {
        if now >= state.ready_at {
            state.pending = check(input.language.clone(), input.text.clone());
            if state.pending.is_none() {
                state.ready_at = now + 0.25;
            }
        }
        if state.pending.is_none() {
            ctx.request_repaint_after(Duration::from_secs_f64((state.ready_at - now).max(0.0)));
        }
    }
    state.marks.clone()
}

pub(crate) fn notice(app: &MailApp, ctx: &Context, editor: Id) -> Option<String> {
    if !app.ui.check_grammar_as_you_type || app.services.grammar.is_none() {
        return None;
    }
    if !app.session.can_check_grammar() {
        return Some(tl!("Grammar checking is paused because this message may contain an inline quote or saved signature.").to_string());
    }
    let state = ctx.data(|data| data.get_temp::<Arc<Mutex<State>>>(editor.with("grammar")))?;
    let failed = state.lock().ok()?.failed;
    failed.then(|| tl!("Grammar check failed. Check the local LanguageTool server at 127.0.0.1:8081.").to_string())
}

impl Mark {
    pub(crate) fn menu(&self, ui: &mut Ui, choice: &mut Option<String>) -> bool {
        ui.label(&self.issue.message);
        let mut focused = false;
        if !self.words.contains('\n') && self.words.chars().count() <= 255 {
            for text in self.issue.suggestions.iter().filter(|text| text.chars().count() <= 255) {
                let response = ui.button(if text.is_empty() { tl!("Remove text") } else { text });
                focused |= response.has_focus();
                if response.clicked() {
                    *choice = Some(text.clone());
                    ui.close();
                }
            }
        }
        ui.separator();
        focused
    }

    pub(crate) fn apply(&self, app: &mut MailApp, text: String) {
        let Range { start, end } = self.issue.chars.clone();
        if app.run("compose.replaceText", json!({"from": start, "to": end, "expected": self.words, "text": text})).is_ok() {
            app.want_body_focus();
        }
    }
}

pub(crate) fn option(app: &mut MailApp, params: &Value) -> Result<Value, String> {
    if let Some(enabled) = params.get("enabled") {
        let enabled = enabled.as_bool().ok_or_else(|| "enabled must be true or false".to_string())?;
        if enabled && app.services.grammar.is_none() {
            return Err(tl!("Local grammar checking is unavailable on this platform.").into());
        }
        app.ui.check_grammar_as_you_type = enabled;
    }
    Ok(json!({"enabled": app.ui.check_grammar_as_you_type}))
}

pub(crate) fn read_off<'de, D: serde::Deserializer<'de>>(value: D) -> Result<bool, D::Error> {
    Ok(Value::deserialize(value)?.as_bool().unwrap_or_default())
}

#[cfg(test)]
#[path = "grammar_tests.rs"]
mod tests;
