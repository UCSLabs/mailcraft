// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The conversation of the selected message, stacked in the reading pane (#1778): in conversation
//! view with View › Conversation Settings › Show Whole Conversation in Reading Pane on (Gmail's
//! way, beyond Outlook's, so off by default: `view.conversationSettings`), a message that is one of several of its conversation ([`Session::conversation`]: its
//! account's messages of the same topic linked by their headers or their server's conversation
//! id, oldest first, but for those in Deleted Items and Junk E-mail) is read with the rest of its
//! conversation in one column that scrolls, under the conversation's subject and actions.
//!
//! The selected message is shown whole, at [`Place::Pane`], as it is when it is read alone; so is
//! each one not read yet, and each one the owner opened, each at a [`Place::Thread`] of its own,
//! with a selection and a layout of its own. Every other is one row (who sent it, when, the
//! beginning of its text) that opens it when clicked; a click on the line of who sent an open one
//! and when closes it again. Expand All and Collapse All open and close them all, but the
//! selected one. When File › Options marks what is opened as read, selecting reads the selected
//! message alone (`mail.select`), so passing over a conversation with the arrow keys leaves the
//! rest of it unread; another message of the column is read when the owner opens it, or when it
//! is in view once the owner has scrolled the column ([`read_in_column`]). When File › Options
//! waits some seconds before marking read (#1757), the selected message waits as it does read
//! alone (`mail.markShownRead`), and each other one is read once it has been in view that long
//! ([`read_due`]). Opening or closing a message of the column changes nothing else of the
//! mailbox, nor what is selected.
//!
//! The earlier messages a message quotes under its own text (the conversation, which is all here
//! already) are left out of it, with a line under its text that shows them, and hides them again
//! ([`mailcraft_html::history`]).
//!
//! [`Session::conversation`]: mailcraft_engine::Session::conversation

use std::sync::Arc;

use egui::{Rect, Sense, Stroke, Ui, pos2, vec2};
use mailcraft_model::{Id, Message};

use serde_json::json;

use super::conversation_state::{Open, listed};
use super::{Place, select, view};
use crate::MailApp;
use crate::theme::{Tokens, paint_clipped, regular, semibold};

/// A closed message's row.
pub(crate) const ROW_HEIGHT: f32 = 54.0;
/// Most characters of a closed message's text its row shows.
const PREVIEW_CHARS: usize = 200;
/// How many bodies of the column are made new in one frame, besides the selected message's: one
/// that hasn't been read in, parsed and laid out yet waits its turn as its row, so that a column
/// of 49 large newsletters opens over a few frames, not in one long one.
pub(crate) const NEW_BODIES_PER_FRAME: usize = 6;

fn key() -> egui::Id {
    egui::Id::unique("mailcraft-conversation-stack")
}

/// The conversation the reading pane stacks for the selected message `focus`: in conversation
/// view with Conversation Settings › Show Whole Conversation in Reading Pane on (Gmail's way, not
/// Outlook's, so off by default), when it is one of more than one. `None` reads it alone.
pub(crate) fn stacked(app: &mut MailApp, focus: Id) -> Option<Arc<Vec<Id>>> {
    if !(app.session.view.conversations && app.session.view.whole_conversation) {
        return None;
    }
    let thread = app.session.conversation(focus);
    (thread.len() > 1 && thread.contains(&focus)).then_some(thread)
}

/// The column: the conversation's subject and actions, then its messages, oldest first.
pub(crate) fn show(app: &mut MailApp, ui: &mut Ui, focus: &Arc<Message>, thread: &[Id]) {
    let t = Tokens::get(ui.ctx());
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let kept = ui.data(|d| d.get_temp::<Open>(key()));
    let listed = listed(thread, focus.id);
    let mut open = Open::for_frame(kept, focus.id, ui.ctx().cumulative_frame_nr());
    // Scrolled to the selected message in a frame before this one: from here on, the column moves
    // only when the owner scrolls it.
    let settled = open.scrolled;
    title(app, ui, focus, &listed, thread.len(), &t, &mut open);
    let older = thread.len().saturating_sub(listed.len());
    let whole = open.shown_whole(&listed, |id| app.session.mailbox.message(id));
    // Bodies made new this frame, and whether one above the selected message waits for a later
    // frame (it will push the selected message down when it comes).
    let mut fresh = 0usize;
    let mut waited_above = false;
    // The messages not read yet shown whole besides the selected one, in view this frame.
    let mut in_view: Vec<Id> = Vec::new();
    let room = ui.available_rect_before_wrap().intersect(ui.clip_rect());
    let offset = ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt(("conversation", thread.first().copied().unwrap_or_default()))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                ui.set_width(ui.available_width());
                if older > 0 {
                    let said =
                        tln!(older, "{n} older message of this conversation isn't shown", "{n} older messages of this conversation aren't shown");
                    egui::Frame::NONE.inner_margin(egui::Margin { left: 20, right: 20, top: 8, bottom: 8 }).show(ui, |ui| {
                        ui.label(egui::RichText::new(said).font(regular(11.5)).color(t.text_dim));
                    });
                    rule(ui, &t);
                }
                for id in &listed {
                    let Some(m) = app.session.mailbox.messages.get(id).cloned() else { continue };
                    if whole.contains(&m.id) {
                        let place = if m.id == focus.id { Place::Pane } else { Place::Thread(m.id) };
                        let new = place != Place::Pane && view::with_laid(ui.ctx(), place, m.id, |_| ()).is_none();
                        let wait = new && fresh >= NEW_BODIES_PER_FRAME;
                        let top = ui.cursor().min.y;
                        if wait {
                            // Its row until its turn, at the next frames.
                            let _ = row(app, ui, &m, &t, &mut open);
                            waited_above |= !open.scrolled;
                            ui.ctx().request_repaint();
                        } else {
                            fresh += usize::from(new);
                            if card(app, ui, &m, place, &mut open) {
                                open.close(m.id);
                            }
                        }
                        let shown = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().min.y.max(top + 1.0));
                        if place != Place::Pane {
                            let seen = shown.intersect(ui.clip_rect());
                            app.hit.add("conversationCard", m.id, seen);
                            if !wait && seen.height() > 0.0 && !m.read && !m.draft {
                                in_view.push(m.id);
                            }
                        }
                        if m.id == focus.id && !open.scrolled {
                            // At once, not over a few frames: the column moves by itself only here.
                            ui.scroll_to_rect_animation(shown.with_max_y(top + 1.0), Some(egui::Align::TOP), egui::style::ScrollAnimation::none());
                            // Again at the next frame while what is above it is still coming.
                            open.scrolled = !waited_above;
                        }
                    } else if row(app, ui, &m, &t, &mut open).clicked() {
                        open.open(m.id);
                        opened_by_owner(app, &mut open, &[m.id]);
                    }
                    rule(ui, &t);
                }
                // The keys that scroll a message (the arrows, Page Up and Page Down, Home and
                // End) after a click in one of the column's: they scroll the column, which is
                // what scrolls here.
                let ours = |p: &Place| *p == Place::Pane || matches!(p, Place::Thread(id) if listed.contains(id));
                if let Some(place) = app.text_selection.focus().filter(ours) {
                    super::keyed_scroll(app, ui, place);
                }
            })
            .state
            .clamped_offset()
            .y
    });
    if settled {
        open.note_offset(offset.inner);
    }
    read_due(app, ui.ctx(), &mut open, &in_view);
    ui.data_mut(|d| d.insert_temp(key(), open));
}

/// Of the unread messages of the column in view this frame (`in_view`, but the selected one),
/// those to be read are read ([`Open::readable`]): at once, or, when File › Options waits some
/// seconds before marking read (#1757), once each has been in view that long ([`Open::due`]),
/// with a frame asked for when the next one is due. Not while File is open over the mail: the
/// seconds start again when the column is back in sight, as the selected message's do.
fn read_due(app: &mut MailApp, ctx: &egui::Context, open: &mut Open, in_view: &[Id]) {
    let readable = open.readable(in_view);
    let delay = app.session.prefs.read_delay;
    if delay == 0 {
        read_in_column(app, open, &readable);
        return;
    }
    if app.ui.backstage {
        open.stop_waiting();
        return;
    }
    let (due, next) = open.due(&readable, ctx.input(|i| i.time), f64::from(delay));
    read_in_column(app, open, &due);
    if let Some(next) = next {
        crate::software::repaint_after(ctx, next);
    }
}

/// The owner opened `ids` (a row, Expand All): read at once, or, when File › Options waits some
/// seconds before marking read, once each has been in view that long ([`read_due`]).
fn opened_by_owner(app: &mut MailApp, open: &mut Open, ids: &[Id]) {
    if app.session.prefs.read_delay == 0 {
        read_in_column(app, open, ids);
    } else {
        for id in ids {
            open.ask(*id);
        }
    }
}

/// The conversation's subject, how many messages it has, Expand All and Collapse All, and the
/// actions on the selected message.
fn title(app: &mut MailApp, ui: &mut Ui, focus: &Arc<Message>, listed: &[Id], total: usize, t: &Tokens, open: &mut Open) {
    egui::Frame::NONE.inner_margin(egui::Margin { left: 20, right: 12, top: 12, bottom: 8 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        let topic = mailcraft_model::normalize_subject(&focus.subject);
        let subject = if topic.trim().is_empty() { tl!("(no subject)").to_string() } else { topic };
        let show_subject = |ui: &mut Ui| {
            ui.add(egui::Label::new(egui::RichText::new(subject.as_str()).font(semibold(17.0)).color(t.text)).wrap().selectable(false));
        };
        super::subject_with_actions(app, ui, focus, &subject, t, show_subject);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(12.0, 0.0);
            let count = tln!(total, "{n} message in this conversation", "{n} messages in this conversation");
            ui.label(egui::RichText::new(count).font(regular(11.5)).color(t.text_dim));
            let expand = ui.link(egui::RichText::new(tl!("Expand All")).font(regular(11.5)));
            app.hit.add("conversationExpandAll", 0, expand.rect);
            if expand.clicked() {
                open.expand_all(listed);
                let whole: Vec<Id> = open.shown_whole(listed, |id| app.session.mailbox.message(id)).into_iter().collect();
                opened_by_owner(app, open, &whole);
            }
            let collapse = ui.link(egui::RichText::new(tl!("Collapse All")).font(regular(11.5)));
            app.hit.add("conversationCollapseAll", 0, collapse.rect);
            if collapse.clicked() {
                open.collapse_all(listed);
            }
        });
    });
    rule(ui, t);
}

/// A message shown whole in the column: its header (without the subject, said above), the bars
/// under it, and its body, which scrolls sideways when a table in it is wider than the pane,
/// without the earlier messages it quotes unless the owner asked for them. Whether the owner
/// clicked its header to close it.
fn card(app: &mut MailApp, ui: &mut Ui, m: &Arc<Message>, place: Place, open: &mut Open) -> bool {
    let (access, close) = super::above_body(app, ui, m, place, true);
    let whole = open.quoted(m.id);
    view::page(app, place, ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::horizontal().auto_shrink([false, true]).id_salt(("body", place, m.id)).show(ui, |ui| {
            egui::Frame::NONE.inner_margin(egui::Margin { left: 20, right: 20, top: 12, bottom: 12 }).show(ui, |ui| {
                // Each body of the column in a scope of its own: what it senses is its own.
                ui.push_id(("stackedBody", m.id), |ui| view::show_in(app, ui, m, place, access, true, !whole));
            });
        });
    });
    // The earlier messages it quotes, to show or hide.
    if view::has_history(ui.ctx(), place, m.id) {
        let t = Tokens::get(ui.ctx());
        egui::Frame::NONE.inner_margin(egui::Margin { left: 20, right: 20, top: 0, bottom: 12 }).show(ui, |ui| {
            let said = if whole { tl!("Hide quoted text") } else { tl!("··· Show quoted text") };
            let link = ui.link(egui::RichText::new(said).font(regular(11.5)).color(t.text_dim));
            app.hit.add("conversationQuoted", m.id, link.rect);
            if link.clicked() {
                open.toggle_quoted(m.id);
            }
        });
    }
    select::settle(app, ui, place);
    close
}

/// A closed message: who sent it, when, and the beginning of its text, on a row that opens it.
fn row(app: &mut MailApp, ui: &mut Ui, m: &Arc<Message>, t: &Tokens, open: &mut Open) -> egui::Response {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    app.hit.add("conversationRow", m.id, r.intersect(ui.clip_rect()));
    if !ui.is_rect_visible(r) {
        return response;
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter().clone();
    if response.hovered() {
        p.rect_filled(r, 0.0, t.hover);
    }
    let left = r.min.x + 20.0;
    if !m.read {
        p.circle_filled(pos2(r.min.x + 9.0, r.min.y + 18.0), 3.5, t.accent);
    }
    crate::sender_images::avatar(app, ui, pos2(left + 15.0, r.center().y), 15.0, m, &m.from);
    let text_left = left + 40.0;
    let when = crate::dates::list_label(m.date, app.session.now(), app.session.offset_at(m.date), app.session.prefs.twelve_hour);
    let date = p.layout_no_wrap(when, regular(11.5), t.text_dim);
    let date_left = r.max.x - 12.0 - date.size().x;
    p.galley(pos2(date_left, r.min.y + 18.0 - date.size().y / 2.0), date, t.text_dim);
    let name_font = if m.read { regular(13.0) } else { semibold(13.0) };
    paint_clipped(&p, pos2(text_left, r.min.y + 18.0), (date_left - 12.0 - text_left).max(0.0), m.from.display(), name_font, t.text);
    let preview = preview(open, m);
    paint_clipped(&p, pos2(text_left, r.min.y + 37.0), (r.max.x - 12.0 - text_left).max(0.0), &preview, regular(11.5), t.text_dim);
    response
}

/// The beginning of `m`'s text, made once while it stays the same message.
fn preview(open: &mut Open, m: &Arc<Message>) -> Arc<str> {
    if let Some((of, line)) = open.previews.get(&m.id)
        && std::ptr::eq(of.as_ptr(), Arc::as_ptr(m))
    {
        return line.clone();
    }
    let line: Arc<str> = mailcraft_engine::list::preview(m, PREVIEW_CHARS).into();
    open.previews.insert(m.id, (Arc::downgrade(m), line.clone()));
    line
}

/// The messages of the column the owner opened (`ids`: a row clicked, Expand All, or in view
/// after the owner scrolled the column) are read, when File › Options marks what is opened as
/// read: what is read is what the owner looked at, never what a selection only passed over. Each
/// stays open once read, as it was while it wasn't. Selecting reads the selected message by
/// itself (`mail.select`).
fn read_in_column(app: &mut MailApp, open: &mut Open, ids: &[Id]) {
    if !app.session.prefs.mark_read_on_open {
        return;
    }
    let unread: Vec<Id> = ids.iter().copied().filter(|id| app.session.mailbox.message(*id).is_some_and(|m| !m.read && !m.draft)).collect();
    if unread.is_empty() {
        return;
    }
    for id in &unread {
        open.open(*id);
    }
    let _ = app.run("mail.markRead", json!({"ids": unread}));
}

/// The line between two parts of the column.
fn rule(ui: &mut Ui, t: &Tokens) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment([pos2(r.min.x, r.center().y), pos2(r.max.x, r.center().y)], Stroke::new(1.0, t.border));
}
