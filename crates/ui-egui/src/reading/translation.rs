// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Translate the subject and the text of the reading pane's own display blocks.

use std::sync::{Arc, Weak, mpsc::TryRecvError};

use egui::{RichText, Ui};
use mailcraft_html::{Block, BlockKind, Span};
use mailcraft_model::Message;
use serde_json::{Value, json};

use super::{Place, view::Doc};
use crate::{
    MailApp,
    theme::{Tokens, semibold},
    translation::{Answer, Error, Language, MAX_INPUT_BYTES, MAX_PARTS, Reply, Request},
};

#[derive(Clone)]
struct View {
    message: Weak<Message>,
    doc: Weak<Doc>,
    place: Place,
}

impl View {
    fn new(message: &Arc<Message>, doc: &Arc<Doc>, place: Place) -> Self {
        Self { message: Arc::downgrade(message), doc: Arc::downgrade(doc), place }
    }

    fn matches(&self, other: &Self) -> bool {
        self.place == other.place && self.message.ptr_eq(&other.message) && self.doc.ptr_eq(&other.doc)
    }
}

struct Job {
    view: View,
    target: Language,
    plan: Plan,
    answer: Answer,
}

struct Ready {
    view: View,
    result: Result<Translated, Error>,
}

struct Translated {
    target: Language,
    subject: String,
    paragraphs: Vec<Vec<Span>>,
}

#[derive(Default)]
pub(crate) struct State {
    /// Set around the command from a button in a message actually on screen.
    clicked: Option<(View, Option<Language>, Language)>,
    job: Option<Job>,
    ready: Option<Ready>,
}

impl State {
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub(crate) fn clear(&mut self) {
        self.ready = None;
        if let Some(job) = &mut self.job {
            job.view.doc = Weak::new();
        }
    }
}

#[derive(Default)]
struct Plan {
    parts: Vec<String>,
    subject: Vec<Part>,
    paragraphs: Vec<Vec<Part>>,
}

enum Part {
    Original(Span),
    Translation(usize),
}

impl Plan {
    fn from_message(message: &Message, doc: &Doc) -> Result<Self, Error> {
        let mut plan = Self::default();
        let mut size = 0;
        plan.subject = plan.plan_line(mailcraft_html::autolink(&message.subject), &mut size)?;
        plan.blocks(&doc.blocks, &mut size)?;
        if plan.parts.is_empty() {
            return Err(Error::InvalidInput);
        }
        Ok(plan)
    }

    fn blocks(&mut self, blocks: &[Block], size: &mut usize) -> Result<(), Error> {
        for block in blocks.iter().filter(|block| block.quote == 0) {
            match &block.kind {
                BlockKind::Table(table) => {
                    for cell in table.rows.iter().flat_map(|row| &row.cells).filter(|cell| !cell.held) {
                        self.blocks(&cell.blocks, size)?;
                    }
                }
                BlockKind::Image { .. } | BlockKind::Rule => {}
                _ => {
                    let bytes = block.spans.iter().map(|span| span.text.len()).sum::<usize>();
                    if size.saturating_add(bytes) > MAX_INPUT_BYTES {
                        return Err(Error::TooLong);
                    }
                    let mut spans = Vec::new();
                    let mut prose = String::new();
                    for span in &block.spans {
                        if span.link.is_some() || span.code || matches!(block.kind, BlockKind::Preformatted) {
                            spans.extend(mailcraft_html::autolink(&prose));
                            prose.clear();
                            let mut kept = span.clone();
                            kept.code |= matches!(block.kind, BlockKind::Preformatted);
                            spans.push(kept);
                        } else {
                            prose.push_str(&span.text);
                        }
                    }
                    spans.extend(mailcraft_html::autolink(&prose));
                    let paragraph = self.plan_line(spans, size)?;
                    if !paragraph.is_empty() {
                        self.paragraphs.push(paragraph);
                    }
                }
            }
        }
        Ok(())
    }

    fn plan_line(&mut self, spans: Vec<Span>, size: &mut usize) -> Result<Vec<Part>, Error> {
        let mut line = Vec::new();
        for span in spans {
            *size = size.saturating_add(span.text.len());
            if *size > MAX_INPUT_BYTES {
                return Err(Error::TooLong);
            }
            if span.link.is_some() || span.code {
                line.push(Part::Original(span));
                continue;
            }
            for (index, text) in span.text.split('\n').enumerate() {
                if index > 0 {
                    line.push(Part::Original(Span::plain("\n")));
                }
                let source = text.trim();
                if !source.chars().any(char::is_alphabetic) {
                    line.push(Part::Original(Span::plain(text)));
                    continue;
                }
                let leading = text.len() - text.trim_start().len();
                let trailing = text.trim_end().len();
                if leading > 0 {
                    line.push(Part::Original(Span::plain(text.get(..leading).unwrap_or_default())));
                }
                if self.parts.len() >= MAX_PARTS {
                    return Err(Error::TooLong);
                }
                line.push(Part::Translation(self.parts.len()));
                self.parts.push(source.to_string());
                if trailing < text.len() {
                    line.push(Part::Original(Span::plain(text.get(trailing..).unwrap_or_default())));
                }
            }
        }
        Ok(line)
    }

    fn finish(self, translations: &[String], target: Language) -> Result<Translated, Error> {
        let fill = |parts: Vec<Part>| {
            let mut text = String::new();
            let mut spans = Vec::new();
            for part in parts {
                match part {
                    Part::Original(span) if span.link.is_some() => {
                        if !text.is_empty() {
                            spans.push(Span::plain(std::mem::take(&mut text)));
                        }
                        spans.push(span);
                    }
                    Part::Original(span) => text.push_str(&span.text),
                    Part::Translation(index) => {
                        let translated = translations.get(index).filter(|text| !text.trim().is_empty()).ok_or(Error::Failed)?;
                        text.extend(translated.trim().chars().filter(|ch| !ch.is_control()));
                    }
                }
            }
            if !text.is_empty() {
                spans.push(Span::plain(text));
            }
            Ok(spans)
        };
        let subject = fill(self.subject)?.into_iter().map(|span| span.text).collect();
        let paragraphs = self.paragraphs.into_iter().map(fill).collect::<Result<_, _>>()?;
        Ok(Translated { target, subject, paragraphs })
    }
}

pub(crate) fn poll(app: &mut MailApp) {
    let state = &mut app.message_translation;
    let Some(job) = &state.job else { return };
    let received = match job.answer.try_recv() {
        Ok(received) => received,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err(Error::Failed),
    };
    let Some(job) = state.job.take() else { return };
    let result = received.and_then(|reply| match reply {
        Reply::Translation(parts) => job.plan.finish(&parts, job.target),
        Reply::Models(_) => Err(Error::Failed),
    });
    if job.view.doc.strong_count() > 0 && app.ui.local_translation {
        state.ready = Some(Ready { view: job.view, result });
    }
}

pub(crate) fn command(app: &mut MailApp, id: &str) -> Option<Result<Value, String>> {
    match id {
        "ui.translateMessage" => {
            let Some((view, source, target)) = app.message_translation.clicked.take() else {
                return Some(Err(tl!("Use Translate on the message you are reading.").into()));
            };
            if app.message_translation.busy() || app.translation_models.busy() {
                return Some(Err(Error::Busy.label()));
            }
            let Some(host) = &app.services.translation else { return Some(Err(tl!("Local translation is available in the desktop app.").into())) };
            let (Some(message), Some(doc)) = (view.message.upgrade(), view.doc.upgrade()) else { return Some(Err(Error::InvalidInput.label())) };
            match Plan::from_message(&message, &doc) {
                Ok(mut plan) => {
                    let answer = host(Request::Translate { source, target, parts: std::mem::take(&mut plan.parts) });
                    app.message_translation.ready = None;
                    app.message_translation.job = Some(Job { view, target, plan, answer });
                }
                Err(error) => app.message_translation.ready = Some(Ready { view, result: Err(error) }),
            }
            Some(Ok(json!({})))
        }
        "ui.showOriginalMessage" => {
            app.message_translation.ready = None;
            Some(Ok(json!({})))
        }
        _ => None,
    }
}

/// The controls for a received message, and whether to draw its translated text below them.
pub(super) fn bar(app: &mut MailApp, ui: &mut Ui, message: &Arc<Message>, doc: &Arc<Doc>, place: Place) -> bool {
    if !app.ui.local_translation
        || app.services.translation.is_none()
        || message.unfetched
        || message.draft
        || !matches!(place, Place::Pane | Place::Window(_))
    {
        return false;
    }
    let view = View::new(message, doc, place);
    let busy = app.message_translation.job.as_ref().is_some_and(|job| job.view.matches(&view));
    let ready = app.message_translation.ready.as_ref().filter(|ready| ready.view.matches(&view));
    let translated_to = ready.and_then(|ready| ready.result.as_ref().ok()).map(|translation| translation.target);
    let error = ready.and_then(|ready| ready.result.as_ref().err()).copied();
    let t = Tokens::get(ui.ctx());
    let key = ui.scope_id().with(("message_translation", place, message.id));
    let mut source = ui.ctx().data(|data| data.get_temp::<Language>(key.with("source")));
    let mut target = ui.ctx().data(|data| data.get_temp::<Language>(key.with("target"))).unwrap_or_else(|| crate::translation::target(app));
    egui::Frame::NONE.fill(t.ribbon).inner_margin(egui::Margin { left: 20, right: 20, top: 5, bottom: 5 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
            if busy {
                ui.spinner();
                ui.label(tl!("Translating…"));
            } else if let Some(language) = translated_to {
                ui.label(crate::i18n::fmt(tl!("Translated to {language}"), &[("language", language.name())]));
                if ui.button(tl!("Show Original")).clicked() {
                    let _ = app.run("ui.showOriginalMessage", json!({}));
                }
            } else {
                let enabled = !app.message_translation.busy() && !app.translation_models.busy();
                let button = ui.add_enabled(enabled, egui::Button::new(tl!("Translate")));
                app.hit.add("translateMessage", message.id, button.rect);
                if button.clicked() {
                    app.message_translation.clicked = Some((view.clone(), source, target));
                    let _ = app.run("ui.translateMessage", json!({}));
                    app.message_translation.clicked = None;
                }
                ui.menu_button(tl!("Translation Options"), |ui| {
                    ui.label(tl!("Message language"));
                    egui::ComboBox::from_id_salt(key.with("from")).selected_text(source.map_or(tl!("Detect automatically"), Language::name)).show_ui(
                        ui,
                        |ui| {
                            ui.selectable_value(&mut source, None, tl!("Detect automatically"));
                            for language in Language::ALL {
                                ui.selectable_value(&mut source, Some(language), language.name());
                            }
                        },
                    );
                    ui.label(tl!("Translate to"));
                    egui::ComboBox::from_id_salt(key.with("to")).selected_text(target.name()).show_ui(ui, |ui| {
                        for language in Language::ALL {
                            if ui.selectable_value(&mut target, language, language.name()).clicked() {
                                ui.ctx().data_mut(|data| data.insert_temp(key.with("target"), target));
                            }
                        }
                    });
                    ui.ctx().data_mut(|data| {
                        if let Some(language) = source {
                            data.insert_temp(key.with("source"), language);
                        } else {
                            data.remove::<Language>(key.with("source"));
                        }
                    });
                    ui.separator();
                    if ui.button(tl!("Translation Settings")).clicked() {
                        ui.close();
                        let _ = app.run("ui.backstage", json!({"value": true, "page": "translation"}));
                    }
                });
            }
            if let Some(error) = error {
                ui.label(RichText::new(error.label()).color(t.orange));
                if matches!(error, Error::RuntimeMissing | Error::PackMissing(_)) && ui.button(tl!("Translation Settings")).clicked() {
                    let _ = app.run("ui.backstage", json!({"value": true, "page": "translation"}));
                }
            }
        });
    });
    app.message_translation.ready.as_ref().is_some_and(|ready| ready.view.matches(&view) && ready.result.is_ok())
}

pub(super) fn body(app: &MailApp, ui: &mut Ui, t: &Tokens) {
    let Some(Ok(translation)) = app.message_translation.ready.as_ref().map(|ready| &ready.result) else { return };
    ui.spacing_mut().item_spacing.y = 8.0;
    if !translation.subject.is_empty() {
        ui.add(egui::Label::new(RichText::new(&translation.subject).font(semibold(16.0)).color(t.text)).wrap().selectable(true));
    }
    for paragraph in &translation.paragraphs {
        if let [span] = paragraph.as_slice()
            && span.link.is_none()
        {
            ui.add(egui::Label::new(RichText::new(&span.text).color(t.text)).wrap().selectable(true));
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);
                for span in paragraph {
                    if let Some(href) = span.link.as_ref().filter(|href| mailcraft_html::is_safe_url(href)) {
                        ui.hyperlink_to(span.text.as_str(), href.as_ref()).on_hover_text(super::view::link_tip(href));
                    } else {
                        ui.add(egui::Label::new(RichText::new(&span.text).color(t.text)).wrap().selectable(true));
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests;
