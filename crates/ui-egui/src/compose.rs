// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Writing a message: recipients, subject, attachments and the body, in place of the reading pane.

use egui::{Align2, Rect, Sense, Stroke, Ui, pos2, vec2};
use mailcraft_engine::{BodyFormat, ComposeMode};
use serde_json::json;

use crate::theme::{Tokens, paint_clipped, regular};
use crate::{MailApp, icons};

#[cfg(test)]
mod align_tests;
#[cfg(test)]
mod alt_letter_tests;
#[cfg(test)]
mod attachment_tests;
#[cfg(test)]
mod chips_tests;
pub(crate) mod editor;
#[cfg(test)]
mod follow_link_tests;
#[cfg(test)]
mod font_tests;
#[cfg(test)]
mod forwarded_logo_tests;
pub(crate) mod from_list;
#[cfg(test)]
mod from_list_tests;
mod picture_size;
#[cfg(test)]
mod picture_tests;
#[cfg(test)]
mod several_tests;
#[cfg(test)]
mod signature_room_tests;
#[cfg(test)]
mod tests;

const MIN_LABEL_WIDTH: f32 = 62.0;

/// How the lines of a message being written are drawn: their height, the room before a label and
/// after the text, a label's size and the rule under each. The card look's are the design's,
/// roomier, with a fainter rule.
struct Lines {
    h: f32,
    left: f32,
    right: f32,
    label: f32,
    rule: egui::Color32,
}

fn lines(t: &Tokens) -> Lines {
    if t.cards {
        Lines { h: 40.0, left: 20.0, right: 20.0, label: 13.0, rule: t.border_faint }
    } else {
        Lines { h: 30.0, left: 16.0, right: 12.0, label: 12.0, rule: t.border }
    }
}

pub(crate) fn header_id(compose: u64, field: &str) -> egui::Id {
    egui::Id::unique("mailcraft-compose-header").with((compose, field))
}

/// The draft's single-line field with the keyboard, if any.
pub(crate) fn focused_header(ctx: &egui::Context, compose: u64) -> Option<egui::Id> {
    let focus = ctx.memory(|m| m.focused())?;
    ["to", "cc", "bcc", "replyTo", "subject"].iter().any(|key| header_id(compose, key) == focus).then_some(focus)
}

/// The Subject line. The text is the same single-line editor as To and Cc, shown so its galley
/// is available for spelling. Its id is [`header_id`], so the ribbon acts on it while it has the
/// keyboard. To and Cc stay on [`recipient_field`].
fn subject_field(app: &mut MailApp, ui: &mut Ui, label: &str, text: &str, label_width: f32) {
    let at = line(ui, label, label_width);
    let id = header_id(app.session.compose_id().unwrap_or_default(), "subject");
    let mut buf = text.to_string();
    // (The card look's subject stands out, as the design has it.)
    let font = if Tokens::get(ui.ctx()).cards { crate::theme::semibold(14.0) } else { regular(13.0) };
    let edit = line_edit(&mut buf, id, "", at.width()).font(font);
    // `Ui::put` is this with the text centred in the line. `show` keeps that and yields the galley.
    let out = in_line(ui, at, |ui| edit.show(ui));
    let replaced = crate::spelling_subject::decorate(app, ui, &out, &buf);
    if !replaced && out.response.changed() {
        let _ = app.execute("compose.set", json!({"subject": buf}));
    }
}

/// A labelled line, with the rule under it; where its text goes.
fn line(ui: &mut Ui, label: &str, label_width: f32) -> Rect {
    let t = Tokens::get(ui.ctx());
    let m = lines(&t);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), m.h), Sense::hover());
    let end = r.max.x - m.right;
    let start = (r.min.x + m.left + label_width).min(end);
    paint_clipped(ui.painter(), pos2(r.min.x + m.left, r.center().y), (start - r.min.x - m.left - 8.0).max(0.0), label, regular(m.label), t.text_dim);
    ui.painter().line_segment([pos2(r.min.x + m.left, r.max.y), pos2(r.max.x - m.right, r.max.y)], Stroke::new(1.0, m.rule));
    let inset = (m.h - 24.0) / 2.0;
    Rect::from_min_max(pos2(start, r.min.y + inset), pos2(end, r.max.y - inset))
}

/// A line's field, `add`, centred in `at`, where [`line`] says its text goes. In the card look
/// what follows stays under the whole line: a scope would go on from the field's end, which is
/// higher (the other themes' lines are drawn so).
fn in_line<R>(ui: &mut Ui, at: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let field = egui::UiBuilder::new().max_rect(at).layout(egui::Layout::centered_and_justified(egui::Direction::TopDown));
    if Tokens::get(ui.ctx()).cards { add(&mut ui.new_child(field)) } else { ui.scope_builder(field, add).inner }
}

/// The text of a labelled line, `width` wide.
fn line_edit<'t>(text: &'t mut String, id: egui::Id, hint: &str, width: f32) -> egui::TextEdit<'t> {
    egui::TextEdit::singleline(text)
        .id(id)
        .frame(egui::Frame::NONE)
        .hint_text(hint)
        .font(regular(13.0))
        .align(egui::Align2::LEFT_CENTER)
        .desired_width(width)
}

/// What takes the place of the name being typed on a line of recipients when the suggestion
/// `who` is taken: the name and the address, then `; ` for the next one; after a space, unless it
/// is the line's `first`.
/// The name takes at most this much of a suggestion's row; more is cut with an ellipsis.
const SUGGESTED_NAME_WIDTH: f32 = 240.0;
/// Most characters of a suggested person's name, as People shows a name.
const SUGGESTED_NAME: usize = 200;

/// A suggestion's row: the name, then the address at the far side. Both stay on one line. egui's
/// own `content(..).description(..)` lets the name be the part that shrinks, so a long address
/// squeezed it to a letter per line (#2352). Here the address is the part that shrinks, and it is
/// cut with an ellipsis; a finite maximum width is what makes egui truncate rather than wrap.
pub(crate) fn suggestion_row(insert: String, who: mailcraft_engine::cmd::compose::Suggestion) -> egui::Suggestion {
    use egui::{Atom, AtomExt as _, RichText};
    let address = Atom::from(RichText::new(who.email).weak()).atom_shrink(true).atom_max_size(vec2(100_000.0, f32::INFINITY));
    let row = egui::Suggestion::new(insert);
    // (The name as names are shown, #454: one that shows nothing is none.)
    let name = crate::forms::kit::shown(&who.name, SUGGESTED_NAME);
    if name.is_empty() {
        return row.content(address);
    }
    let name = Atom::from(name).atom_max_size(vec2(SUGGESTED_NAME_WIDTH, f32::INFINITY));
    row.content((name, Atom::grow(), address))
}

pub(crate) fn completed(first: bool, who: &mailcraft_engine::cmd::compose::Suggestion) -> String {
    let name: String = who.name.chars().filter(|c| !c.is_control() && !"\"<>".contains(*c)).collect();
    let name = name.trim();
    let written = if name.is_empty() || name.eq_ignore_ascii_case(&who.email) {
        who.email.clone()
    } else if name.contains([',', ';']) {
        format!("\"{name}\" <{}>", who.email)
    } else {
        format!("{name} <{}>", who.email)
    };
    let gap = if first { "" } else { " " };
    format!("{gap}{written}; ")
}

/// A line of recipients (a message's To, Cc and Bcc, a meeting's attendees), `edit`, given the
/// id `id`: as a name is typed in it, egui's list under it suggests who it could be (contacts,
/// then whoever mail was exchanged with). The arrow keys choose; Enter, Tab or a click takes one,
/// and the keyboard stays in the line, after it; Escape closes the list until something else is
/// typed. `offer`: whether anything is suggested now.
pub(crate) fn recipient_line(
    ui: &mut Ui,
    s: &mailcraft_engine::Session,
    id: egui::Id,
    edit: egui::TextEdit<'_>,
    offer: bool,
) -> egui::CompletionOutput {
    let ctx = ui.ctx().clone();
    let shown = id.with("suggestions_shown");
    // The line keeps Tab while the list shows, for the list (below); Shift+Tab still goes back.
    if ctx.data(|d| d.get_temp::<bool>(shown)).unwrap_or(false)
        && ctx.memory(|m| m.has_focus(id))
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab))
    {
        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::Previous));
    }
    let filter = edit.get_event_filter();
    let mut out = egui::CompletionPopup::new(id).word_boundary(|c| c == ';' || c == ',').align(egui::RectAlign::BOTTOM_START).show(ui, edit, |q| {
        let typed = q.word.trim_start();
        if !offer || typed.trim().is_empty() {
            return Vec::new();
        }
        suggestions(&ctx, s, id, typed).into_iter().map(|who| suggestion_row(completed(q.is_at_start(), &who), who)).collect()
    });
    // The line keeps the keyboard on Escape and Tab while the list is open, for the list, and only
    // then. egui's list asks for it as the list was in the pass before, a pass late both ways: an
    // Escape right after the list came up would go to the window as well, and a Tab right after it
    // closed would be nobody's. (egui changes the filter only of a line that had the keyboard in
    // the pass before.)
    out.text_edit.response.response = crate::text_menu::field(out.text_edit.response.response);
    let open = out.is_open;
    ctx.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { tab: filter.tab || open, escape: filter.escape || open, ..filter }));
    ctx.data_mut(|d| d.insert_temp(shown, out.is_open));
    out
}

/// The recipients suggested for `typed` on the line `id`. They are asked for again only when what is
/// typed or the mailbox changes ([`Session::rev`], [`Session::openings`]): a line with the
/// keyboard is drawn at least twice a second (its cursor blinks), and asking reads the whole
/// mailbox.
///
/// [`Session::rev`]: mailcraft_engine::Session::rev
/// [`Session::openings`]: mailcraft_engine::Session::openings
fn suggestions(ctx: &egui::Context, s: &mailcraft_engine::Session, id: egui::Id, typed: &str) -> Vec<mailcraft_engine::cmd::compose::Suggestion> {
    type Asked = ((String, u64, u64), Vec<mailcraft_engine::cmd::compose::Suggestion>);
    let kept = id.with("suggestions");
    let asking = (typed.to_string(), s.rev(), s.openings());
    if let Some((at, found)) = ctx.data(|d| d.get_temp::<Asked>(kept))
        && at == asking
    {
        return found;
    }
    let found = mailcraft_engine::cmd::compose::suggest(s, typed, 6);
    ctx.data_mut(|d| d.insert_temp::<Asked>(kept, (asking, found.clone())));
    found
}

/// A recipient line, with the recipient suggestions under it ([`recipient_line`]).
fn recipient_field(app: &mut MailApp, ui: &mut Ui, key: &str, label: &str, text: &str, label_width: f32, focus: bool) {
    let id = header_id(app.session.compose_id().unwrap_or_default(), key);
    let at = line(ui, label, label_width);
    // In the card look a line without the keyboard shows its recipients as chips, as the design
    // has them; with the keyboard it is its text, to edit.
    if Tokens::get(ui.ctx()).cards && !focus && !ui.memory(|m| m.has_focus(id)) && !crate::text_menu::menu_up(ui.ctx(), id) {
        recipient_chips(app, ui, key, id, at, text);
        return;
    }
    let mut buf = text.to_string();
    let edit = line_edit(&mut buf, id, tl!("Names or addresses, separated by ;"), at.width());
    // Nothing is suggested while a dialog is open (Check Names' choice): one list of people at a
    // time.
    let offer = app.dialog.is_none();
    let out = in_line(ui, at, |ui| recipient_line(ui, &app.session, id, edit, offer));
    if focus {
        out.text_edit.response.request_focus();
    }
    // (A suggestion taken changes the text after the line has said whether it changed.)
    if out.accepted.is_some() || out.text_edit.response.changed() {
        let _ = app.execute("compose.set", json!({ key: buf }));
    }
}

/// A recipient chip's height, the room between two, the widest its name is shown, and its
/// avatar's radius.
const CHIP_H: f32 = 24.0;
const CHIP_GAP: f32 = 6.0;
const CHIP_NAME_MAX: f32 = 200.0;
const CHIP_AVATAR: f32 = 9.0;

/// The card look's line of recipients without the keyboard (`text`, the line `key`, its field
/// `id`, laid out in `at`), as the design has it ([`chips_line`]); a chip taken off changes the
/// message.
fn recipient_chips(app: &mut MailApp, ui: &mut Ui, key: &str, id: egui::Id, at: Rect, text: &str) {
    let hint = tl!("Names or addresses, separated by ;");
    let name_of = |who: &mailcraft_model::Address| who.display().to_string();
    if let Some(rest) = chips_line(ui, Some((&mut app.hit, key)), id, at, text, hint, "", name_of) {
        let _ = app.execute("compose.set", json!({ key: rest }));
    }
}

/// A line of recipients without the keyboard (`text`, its field `id`, laid out in `at`), as the
/// card look's design has it: each recipient a chip with its initials, its name (`name_of`; its
/// address under the pointer) and an × that takes it off the line; those that don't fit counted
/// at the end, the `hint` when there are none, and `after` (when it isn't empty) after them all
/// where it has room. A click on the line gives it the keyboard, and it is its text again. It is
/// read out as its text. `hit`: the map its parts go in, and the line's key there. The line's text
/// without the chip taken off, when one was.
#[allow(clippy::too_many_arguments)]
pub(crate) fn chips_line(
    ui: &mut Ui,
    mut hit: Option<(&mut crate::control::HitMap, &str)>,
    id: egui::Id,
    at: Rect,
    text: &str,
    hint: &str,
    after: &str,
    mut name_of: impl FnMut(&mailcraft_model::Address) -> String,
) -> Option<String> {
    let t = Tokens::get(ui.ctx());
    let line = ui.interact(at, id.with("chips"), Sense::click()).on_hover_cursor(egui::CursorIcon::Text);
    line.widget_info(|| egui::WidgetInfo::text_edit(true, text, text, hint));
    if let Some((map, key)) = hit.as_mut() {
        map.add("recipientChips", crate::ribbon::hit_id(key), at);
    }
    if line.clicked() || line.has_focus() {
        ui.memory_mut(|m| m.request_focus(id));
        ui.ctx().request_repaint();
    }
    let parts = mailcraft_model::Address::split_list(text);
    let mid = at.center().y;
    if parts.is_empty() {
        paint_clipped(ui.painter(), pos2(at.min.x, mid), at.width(), hint, regular(13.0), t.text_disabled);
        return None;
    }
    let painter = ui.painter().with_clip_rect(at.intersect(ui.clip_rect()));
    let more_w = |n: usize| painter.layout_no_wrap(format!("+{n}"), regular(12.5), t.text_dim).size().x + 4.0;
    let mut x = at.min.x;
    let mut removed = None;
    let mut counted = false;
    for (n, part) in parts.iter().enumerate() {
        let who = mailcraft_model::Address::parse(part).unwrap_or_else(|| mailcraft_model::Address::new("", *part));
        let name = name_of(&who);
        let name_w = painter.layout_no_wrap(name.clone(), regular(13.0), t.text).size().x.min(CHIP_NAME_MAX);
        let w = 3.0 + 2.0 * CHIP_AVATAR + 6.0 + name_w + 6.0 + 16.0 + 4.0;
        // The rest are counted when this one would leave no room for the count.
        let left = parts.len() - n;
        let room = at.max.x - x - if left > 1 { more_w(left - 1) + CHIP_GAP } else { 0.0 };
        if w > room && n > 0 {
            painter.text(pos2(x, mid), Align2::LEFT_CENTER, format!("+{left}"), regular(12.5), t.text_dim);
            counted = true;
            break;
        }
        let chip = Rect::from_min_size(pos2(x, mid - CHIP_H / 2.0), vec2(w.min(room).max(CHIP_H), CHIP_H));
        painter.rect(chip, CHIP_H / 2.0, t.surface_sunken, Stroke::new(1.0, t.border_faint), egui::StrokeKind::Inside);
        let face = pos2(chip.min.x + 3.0 + CHIP_AVATAR, mid);
        let named = mailcraft_model::Address::new(name.as_str(), who.email.as_str());
        painter.circle_filled(face, CHIP_AVATAR, crate::theme::avatar_color(if who.email.is_empty() { &named.name } else { &who.email }, &t));
        let initials = named.initials();
        painter.text(face, Align2::CENTER_CENTER, if initials.is_empty() { "?".into() } else { initials }, crate::theme::semibold(7.5), t.on_avatar);
        let name_x = face.x + CHIP_AVATAR + 6.0;
        let room = (chip.max.x - 26.0 - name_x).max(0.0);
        paint_clipped(&painter, pos2(name_x, mid), name_w.min(room), &name, regular(13.0), t.text);
        // Its address (or what was typed) under the pointer.
        let body = Rect::from_min_max(chip.min, pos2(chip.max.x - 20.0, chip.max.y));
        let _ = ui.interact(body, id.with(("chip", n)), Sense::hover()).on_hover_text(*part);
        let x_at = Rect::from_center_size(pos2(chip.max.x - 4.0 - 8.0, mid), vec2(16.0, 16.0));
        let remove = ui.interact(x_at, id.with(("chipRemove", n)), Sense::click());
        if remove.hovered() {
            painter.circle_filled(x_at.center(), 8.0, t.hover);
        }
        icons::paint(&painter, x_at.shrink(4.0), "close", t.text_dim, t.text_dim);
        let label = crate::i18n::fmt(tl!("Remove {name}"), &[("name", &name)]);
        remove.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        if let Some((map, key)) = hit.as_mut() {
            map.add_key(format!("recipientChipRemove:{key}:{n}"), x_at);
        }
        if remove.on_hover_text(&label).clicked() {
            removed = Some(n);
        }
        x = chip.max.x + CHIP_GAP;
    }
    // (Where the design has it: the way to invite more, after the people invited.)
    let room = at.max.x - x - 4.0;
    if !counted && !after.is_empty() && room > 40.0 {
        paint_clipped(&painter, pos2(x + 4.0, mid), room, after, regular(13.0), t.text_disabled);
    }
    removed.map(|gone| {
        let rest: Vec<&str> = parts.iter().enumerate().filter(|(n, _)| *n != gone).map(|(_, p)| *p).collect();
        rest.join("; ")
    })
}

/// What the window shows of the message being written besides its body (copied out of the
/// session once a frame, so the commands it runs can change the message meanwhile).
struct Shown {
    id: u64,
    mode: ComposeMode,
    dirty: bool,
    draft: bool,
    account: u64,
    /// The account's sender address it is from (#797); empty for its own.
    from: String,
    to: String,
    cc: String,
    bcc: String,
    reply_to: String,
    subject: String,
    /// Each attachment's name, as it is written to a file (a forward carries the sender's), and size.
    attachments: Vec<(String, String)>,
    quote: bool,
    /// What it will be at Send (#30 R16a): signed with the key named, unsigned (`Ok(None)`), or
    /// to be signed and it can't be yet (why).
    signing: Result<Option<String>, &'static str>,
    /// Delay Delivery: not sent before this time.
    send_at: Option<i64>,
}

impl Shown {
    fn of(app: &MailApp) -> Option<Shown> {
        let c = app.session.compose.as_ref()?;
        Some(Shown {
            id: c.id,
            mode: c.mode,
            send_at: c.send_at,
            dirty: c.dirty,
            draft: c.draft.is_some(),
            account: c.account,
            from: c.from.clone(),
            to: c.to.clone(),
            cc: c.cc.clone(),
            bcc: c.bcc.clone(),
            reply_to: c.reply_to.clone(),
            subject: c.subject.clone(),
            attachments: c
                .attachments
                .iter()
                .map(|a| (mailcraft_engine::opening::file_name(&a.name), mailcraft_model::size_label_in(crate::i18n::current(), a.size() as u64)))
                .collect(),
            quote: c.quote.is_some(),
            signing: mailcraft_engine::cmd::signing::will_sign(&app.session, c)
                .map(|key| key.as_ref().map(mailcraft_model::signing::SigningKey::shown)),
        })
    }
}

/// The message being written in the reading pane.
pub fn show(app: &mut MailApp, ui: &mut Ui) {
    show_in(app, ui, None, true);
}

/// Under the Subject, right after a paste that brought a look of its own (a colour, a font, a
/// size…): keep it, or take it off that text alone, so that it is written as the rest of the
/// message is (a link keeps its address). Text a page or another program
/// wrote for its own background can be unreadable on the white one a message goes out on. It goes
/// with the next edit.
fn pasted_look_bar(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    // (The signature editor answers for the edits while it is open: the bar is the message's.)
    if app.session.signature_edit.is_some() || !app.session.enabled("edit.pastedLook") {
        return;
    }
    // (Set off from the line under the Subject, and ruled off from what is written below, like the
    // attachments are.)
    egui::Frame::NONE.inner_margin(egui::Margin { left: 16, right: 12, top: 10, bottom: 8 }).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
            ui.label(egui::RichText::new(tl!("Pasted text has a look of its own.")).color(t.text));
            // The theme's colour for what can be chosen, as Edit original and Remove original have it,
            // and a line round each, so that they read as buttons.
            let choice = |text: String| egui::Button::new(egui::RichText::new(text).color(t.accent_text)).stroke(Stroke::new(1.0, t.accent_text));
            let keep = ui.add(choice(tl!("Keep Style").to_string()));
            let remove = ui.add(choice(tl!("Remove Style").to_string()));
            app.hit.add("pastedLookKeep", 0, keep.rect);
            app.hit.add("pastedLookRemove", 0, remove.rect);
            let keep_it = if keep.clicked() {
                Some(true)
            } else if remove.clicked() {
                Some(false)
            } else {
                None
            };
            // The writing goes on in the message, not on the button; a failure shows in the status bar.
            if let Some(keep_it) = keep_it
                && app.run("edit.pastedLook", json!({"keep": keep_it})).is_ok()
            {
                app.want_body_focus();
            }
        });
    });
    let r = ui.available_rect_before_wrap();
    ui.painter().line_segment([pos2(r.min.x + 16.0, r.min.y), pos2(r.max.x - 12.0, r.min.y)], Stroke::new(1.0, t.border));
}

/// The current message being written: in the reading pane, or in the window of its own numbered
/// `window` (#286), which has its own way to close (and nothing to pop out of). `keyboard`: it may
/// take the keyboard when it has just opened and nothing has it (not one that opened behind the
/// owner's window).
pub(crate) fn show_in(app: &mut MailApp, ui: &mut Ui, window: Option<u64>, keyboard: bool) {
    // Before the frame is laid out, so an original that becomes body text is drawn at full height
    // on the first frame, with no flash of the links above a read-only quote.
    maybe_edit_quote_on_open(app);
    let t = Tokens::get(ui.ctx());
    let Some(c) = Shown::of(app) else { return };
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

    if let Some(warning) = app.session.compose.as_ref().map(|c| c.signature_file_warning.clone()).filter(|w| !w.is_empty()) {
        ui.colored_label(t.orange, warning);
    }
    if app.session.compose.as_ref().is_some_and(|c| c.earlier_draft) {
        ui.colored_label(t.orange, crate::reading::earlier_draft_said());
    }
    if app.session.compose.as_ref().is_some_and(|c| c.names_left_out) {
        // (Learnt from what the message opened to: no picture of it is an agent's, `issue_screenshots`.)
        app.decrypted_drawn = Some(app.epoch);
        ui.colored_label(
            t.orange,
            tl!(
                "The message you are answering names people only inside its encryption, in Cc or Reply-To. They were not added to your reply: add them yourself if it should go to them."
            ),
        );
    }
    if app.session.compose.as_ref().is_some_and(|c| c.format == BodyFormat::Plain && c.omits_pictures_in_plain_text()) {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(t.orange, tl!("Pictures are not included in plain-text messages. Switch to HTML to include them."));
            if ui.button(tl!("Switch to HTML")).clicked() {
                let _ = app.run("compose.formatHtml", json!({}));
            }
        });
    }

    // In the reading pane, what this is and the actions; a window of its own has them in its
    // ribbon, and Send beside the lines, as a message's window has it (#286).
    if window.is_none() {
        action_bar(app, ui, &c, window);
    }
    // A message that just opened has the keyboard: To for a new one, the body for a reply. Not
    // while a dialog is over it: what is typed would go under the dialog, and the keyboard goes
    // back to what had it when the dialog closes (#406).
    let fresh = keyboard && !c.dirty && ui.memory(|m| m.focused().is_none() && m.allows_interaction(ui.layer_id()));

    let requested_to = keyboard
        && ui.memory(|memory| memory.allows_interaction(ui.layer_id()))
        && app.recipient_focus_wanted == app.session.compose_id()
        && app.recipient_focus_wanted.is_some();
    if requested_to {
        app.recipient_focus_wanted = None;
    }
    let focus_to = c.to.is_empty() && (fresh || requested_to);

    if window.is_some() {
        ui.horizontal_top(|ui| {
            send_beside(app, ui);
            ui.vertical(|ui| header(app, ui, &c, focus_to));
        });
    } else {
        header(app, ui, &c, focus_to);
    }

    pasted_look_bar(app, ui, &t);
    signing_line(app, ui, &c);
    encryption_line(app, ui);

    // Attachments, with separate targets to open and remove each one.
    if !c.attachments.is_empty() {
        let m = lines(&t);
        egui::Frame::NONE.inner_margin(egui::Margin { left: m.left as i8, right: m.right as i8, top: 6, bottom: 6 }).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (i, (name, size)) in c.attachments.iter().enumerate() {
                    attachment_chip(app, ui, &t, c.id, i, name, size);
                }
            });
        });
        let r = ui.available_rect_before_wrap();
        ui.painter().line_segment([pos2(r.min.x + m.left, r.min.y), pos2(r.max.x - m.right, r.min.y)], Stroke::new(1.0, m.rule));
    }

    picture_size::show(app, ui);

    if app.session.enabled("compose.removeForwardHeaders") {
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            if ui.button(tl!("Remove Forwarded Headers")).clicked() {
                let _ = app.execute("compose.removeForwardHeaders", json!({"compose": c.id}));
            }
        });
    }

    // The body takes what is left: the owner's text, and under it the original of a reply or
    // forward in HTML, as the reading pane shows it; on a light page when the owner asked for one
    // (#2172), as the original under it is.
    let page = crate::reading::page(app, crate::reading::Place::Quote, ui);
    page.show(ui, |ui| body_area(app, ui, &c, fresh, focus_to));
}

/// The scrolling body of the message being written: its text, its signature and the original.
fn body_area(app: &mut MailApp, ui: &mut Ui, c: &Shown, fresh: bool, focus_to: bool) {
    let t = Tokens::get(ui.ctx());
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("compose_body").show(ui, |ui| {
        // (Its text starts where the lines' labels do.)
        let left = lines(&t).left as i8;
        egui::Frame::NONE.inner_margin(egui::Margin { left, right: left, top: if t.cards { 14 } else { 10 }, bottom: 16 }).show(ui, |ui| {
            let below = c.quote || editor::signature_below_text(app);
            // A displayed HTML signature follows the text, growing down as more is typed.
            // A signature laid out in the text likewise ends a reply before its original.
            // Neither needs empty editor room that would look like unsent blank lines.
            let room = if editor::html_signature(app).is_some() || (editor::signature_in_text(app) && c.quote) {
                0.0
            } else if below {
                8.0 * 19.0
            } else {
                (ui.available_height() - 26.0).max(8.0 * 19.0)
            };
            editor::show(app, ui, room, fresh && !focus_to);
            signature(app, ui);
            if c.quote {
                ui.add_space(8.0);
                quote_links(app, ui);
                // The original senses the pointer over all of the view it is drawn in: kept to
                // below where it begins, so that it doesn't lie over the owner's text and take a
                // click meant for it (the body then never got the keyboard back, #158).
                let top = ui.cursor().min.y;
                let below = Rect::everything_below(top);
                ui.scope(|ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(below));
                    crate::reading::show_quote(app, ui);
                });
                app.hit.add("composeQuote", 0, Rect::from_min_max(pos2(ui.min_rect().min.x, top), pos2(ui.min_rect().max.x, ui.cursor().min.y)));
            }
        });
    });
}

/// What the message will be at Send, shown before it (#30 R16a): Digitally signed, with which
/// key and in which form, or why it can't be yet, with a way to choose the key. Nothing for a
/// message that goes unsigned.
fn signing_line(app: &mut MailApp, ui: &mut Ui, c: &Shown) {
    let t = Tokens::get(ui.ctx());
    let (text, problem) = match &c.signing {
        Ok(None) => return,
        Ok(Some(key)) => (crate::i18n::fmt(tl!("Digitally signed at Send with {key} (clear-signed)"), &[("key", key)]), false),
        // (The line itself opens Digital Signatures: it says so, rather than where else it is.)
        Err(why) if *why == mailcraft_engine::cmd::signing::NO_KEY => {
            (tl!("Click here to choose the certificate or key to sign with, or turn Sign off").to_string(), true)
        }
        Err(why) => (crate::i18n::t(why).to_string(), true),
    };
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let icon = Rect::from_center_size(pos2(r.min.x + 24.0, r.center().y), vec2(16.0, 16.0));
    icons::paint(ui.painter(), icon, "digitalSign", if problem { t.red } else { t.icon }, t.accent);
    let resp = ui.interact(r, ui.scope_id().with("compose_signing"), Sense::click());
    // Read out as what it says, a button that opens Digital Signatures.
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &text));
    let colour = if problem { t.red } else { t.text_dim };
    paint_clipped(ui.painter(), pos2(r.min.x + 40.0, r.center().y), (r.width() - 52.0).max(0.0), &text, regular(12.0), colour);
    if resp.on_hover_text(tl!("Digital Signatures")).clicked() {
        let _ = app.run("ui.dialog", json!({"name": "digitalSignatures", "account": c.account}));
    }
    let m = lines(&t);
    ui.painter().line_segment([pos2(r.min.x + m.left, r.max.y), pos2(r.max.x - m.right, r.max.y)], Stroke::new(1.0, m.rule));
}

/// What Encrypt will do to the message at Send, shown before it (#30 R16a): Encrypted, to how many
/// and in which form, or why it can't be; nothing for a message that goes as it is.
fn encryption_line(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let will = crate::encryption::shown(app);
    let mut line = will.as_ref().and_then(crate::encryption::words);
    // What became of the draft last saved (#30 part 7): kept Encrypted, or on this computer only.
    if let Some(note) = crate::encryption::draft_note(app) {
        line = Some(match line {
            Some((text, problem)) => (format!("{text} · {note}"), problem),
            None => (note, false),
        });
    }
    let Some((text, problem)) = line else { return };
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let icon = Rect::from_center_size(pos2(r.min.x + 24.0, r.center().y), vec2(16.0, 16.0));
    icons::paint(ui.painter(), icon, "lock", if problem { t.red } else { t.icon }, t.accent);
    let colour = if problem { t.red } else { t.text_dim };
    paint_clipped(ui.painter(), pos2(r.min.x + 40.0, r.center().y), (r.width() - 52.0).max(0.0), &text, regular(12.0), colour);
    // (The whole line on hover, as a long one is cut short; and read out, CodeRabbit on #1116.)
    let resp = ui.interact(r, ui.scope_id().with("compose_encrypting"), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
    resp.on_hover_text(format!("{}: {text}", tl!("Encrypt")));
    ui.painter().line_segment([pos2(r.min.x + 16.0, r.max.y), pos2(r.max.x - 12.0, r.max.y)], Stroke::new(1.0, t.border));
}

/// With Edit the original on, a reply or forward the owner opened, that has not been touched
/// yet, has its HTML original made into body text as it opens. A refusal (the original is too
/// large to take in whole, over the editor's size, or a picture would be lost) is remembered
/// for this compose id and left silent: the read-only original and its links stay.
/// An open signature is not remembered, so the original converts once File › Signatures closes.
/// A message an agent or a script started is left as it is, so `compose.set` of the body cannot
/// wipe the original.
fn maybe_edit_quote_on_open(app: &mut MailApp) {
    if !app.session.prefs.edit_original || app.session.signature_edit.is_some() {
        return;
    }
    let Some(id) = app
        .session
        .compose
        .as_ref()
        .filter(|c| c.quote.is_some() && c.format == BodyFormat::Html && !c.dirty && c.body.undo_len() == 0 && !c.body.can_redo() && !c.agent_started)
        .map(|c| c.id)
    else {
        return;
    };
    if !app.quote_owner_opened.contains(&id) {
        return;
    }
    if app.quote_auto_edited.contains(&id) {
        return;
    }
    app.quote_auto_edited.retain(|&kept| app.session.composing_by_id(kept).is_some());
    app.quote_auto_edited.insert(id);
    // `session.run`, not `MailApp::run`: a refusal must not flash in the status bar or clear `last_error`.
    if let Ok(answer) = app.session.run("compose.editQuote", &json!({"opening": true})) {
        note_pictures_left_out(app, &answer);
    }
}

/// Pictures from the web (or too large to keep) that Edit original left out of the text.
fn note_pictures_left_out(app: &mut MailApp, answer: &serde_json::Value) {
    let n = answer["picturesLeftOut"].as_u64().unwrap_or(0);
    if n > 0 {
        app.status(tln!(
            n,
            "{n} picture of the original couldn't be put in your text (from the web, or too large).",
            "{n} pictures of the original couldn't be put in your text (from the web, or too large)."
        ));
    }
}

/// Above the original a reply or forward in HTML carries: Edit original makes it text of the
/// message, to be cut, copied and deleted in part as any other, and Remove original leaves it
/// out (#1006). Undo puts it back either way.
fn quote_links(app: &mut MailApp, ui: &mut Ui) {
    let (edit, remove) = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(16.0, 0.0);
            let edit = ui.link(tl!("Edit original")).on_hover_text(tl!(
                "Makes the original part of your text, so that you can cut, copy and delete any of it. Undo puts it back as it was."
            ));
            let remove = ui.link(tl!("Remove original")).on_hover_text(tl!("Leaves the original out of your message. Undo puts it back."));
            (edit, remove)
        })
        .inner;
    app.hit.add("composeEditQuote", 0, edit.rect);
    app.hit.add("composeRemoveQuote", 0, remove.rect);
    ui.add_space(6.0);
    if edit.clicked()
        && let Ok(answer) = app.run("compose.editQuote", json!({}))
    {
        note_pictures_left_out(app, &answer);
    }
    if remove.clicked() {
        let _ = app.run("compose.removeQuote", json!({}));
    }
}

fn attachment_chip(app: &mut MailApp, ui: &mut Ui, t: &Tokens, compose: u64, index: usize, name: &str, size: &str) {
    let command = crate::attachment_open::OPEN_DRAFT;
    let can_open = app.enabled(command);
    let download = app.services.open_file.is_none();
    let label = format!("{name}  ({size})");
    let w = ui.ctx().fonts_mut(|f| f.layout_no_wrap(label.clone(), regular(12.0), t.text).size().x).min(260.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w + 52.0, 26.0), Sense::hover());
    let x = Rect::from_center_size(pos2(rect.max.x - 12.0, rect.center().y), vec2(18.0, 18.0));
    let main = Rect::from_min_max(rect.min, pos2(x.min.x, rect.max.y));
    let id = ui.scope_id().with(("draftAttachment", compose, index));
    let file = ui.interact(main, id, if can_open { Sense::click() } else { Sense::hover() });
    let remove = ui.interact(x, id.with("remove"), Sense::click());
    app.hit.add("draftAttachment", index as u64, main);
    app.hit.add("draftAttachmentRemove", index as u64, x);

    ui.painter().rect(rect, 5.0, t.panel, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    if can_open {
        crate::widgets::bg(ui, main.shrink(1.0), &file, file.has_focus(), t);
    }
    icons::paint(ui.painter(), Rect::from_center_size(pos2(rect.min.x + 13.0, rect.center().y), vec2(16.0, 16.0)), "attach", t.icon, t.accent);
    paint_clipped(ui.painter(), pos2(rect.min.x + 26.0, rect.center().y), w, &label, regular(12.0), t.text);
    crate::widgets::bg(ui, x, &remove, remove.has_focus(), t);
    icons::paint(ui.painter(), x.shrink(4.0), "close", t.text_dim, t.accent);
    remove.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Remove Attachment")));
    if remove.on_hover_text(tl!("Remove")).clicked() {
        let _ = app.execute("compose.removeAttachment", json!({"compose": compose, "index": index}));
    }

    let hint = if !can_open {
        tl!("Attachments can't be opened here.")
    } else if download {
        tl!("Double-click to download {name}")
    } else {
        tl!("Double-click to open {name}")
    };
    let file = file.on_hover_text(crate::i18n::fmt(hint, &[("name", name)]));
    file.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can_open, &label));
    let params = || json!({"compose": compose, "index": index});
    let pointer_clicked = file.clicked_by(egui::PointerButton::Primary);
    if pointer_clicked {
        file.request_focus();
    }
    // `clicked` also includes keyboard and accessibility activation, which don't need two clicks.
    if can_open && (file.double_clicked() || (file.clicked() && !pointer_clicked)) {
        let _ = app.run(command, params());
    }
    if can_open {
        file.context_menu(|ui| {
            if download {
                crate::widgets::mi(ui, app, "Download", command, params());
            } else {
                crate::widgets::mi(ui, app, "Open", command, params());
            }
        });
    }
}

/// What the message is and its actions, over its lines in the reading pane. The actions use
/// icons when their labels don't fit, and the status can have a line below them.
fn action_bar(app: &mut MailApp, ui: &mut Ui, c: &Shown, window: Option<u64>) {
    use crate::widgets::{icon_button, icon_text_button, icon_text_width, primary_button, primary_button_width};
    if Tokens::get(ui.ctx()).cards && window.is_none() {
        designed_action_bar(app, ui, c);
        return;
    }

    const ACTION_ICON: f32 = 16.0;
    const WINDOW_ICON: f32 = 14.0;
    const GAP: f32 = 6.0;
    let t = Tokens::get(ui.ctx());
    let title = match c.mode {
        ComposeMode::New => tl!("New message"),
        ComposeMode::Reply => tl!("Reply"),
        ComposeMode::ReplyAll => tl!("Reply all"),
        ComposeMode::Forward => tl!("Forward"),
        ComposeMode::Draft => tl!("Draft"),
    };
    let state = if c.dirty {
        tl!("Not saved")
    } else if c.draft {
        tl!("Saved to Drafts")
    } else {
        ""
    };
    let status = if state.is_empty() { title.to_string() } else { format!("{title}  {state}") };
    // Delay Delivery is on: said beside the rest, where it can be seen before Send is pressed.
    let status = match c.send_at.filter(|at| *at > app.session.now()) {
        Some(at) => format!("{status}  {}", crate::i18n::fmt(tl!("Delayed until {when}"), &[("when", &crate::send_later::label(app, at))])),
        None => status,
    };
    let tools = [
        ("attach", tl!("Attach"), "ui.attach", true),
        ("saveDraft", tl!("Save draft"), "compose.saveDraft", c.dirty || !c.draft),
        ("discard", tl!("Discard"), "compose.discard", true),
    ];
    let send = tl!("Send");
    // The card look's bar is the design's: a little more room, Send with its icon, a fainter rule.
    let margin = if t.cards { egui::Margin { left: 20, right: 14, top: 10, bottom: 10 } } else { egui::Margin::symmetric(12, 9) };
    let bar = egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
        let room = ui.available_width();
        ui.set_min_width(room);
        ui.spacing_mut().item_spacing = vec2(GAP, 4.0);
        let send_w = if t.cards { crate::widgets::primary_icon_button_width(ui, send) } else { primary_button_width(ui, send) };
        let send_width = send_w + 10.0 + 8.0 + GAP;
        let status_width = ui.painter().layout_no_wrap(status.clone(), regular(11.5), t.text_dim).size().x;
        let right_width = status_width + GAP + if window.is_none() { 2.0 * (WINDOW_ICON + 8.0 + GAP) } else { 0.0 };
        let recent_width = if app.services.recent_attachments.is_some() { crate::recent_attachments::ARROW + 8.0 + GAP } else { 0.0 };
        let labeled_width = tools.iter().map(|(_, label, _, _)| icon_text_width(ui, label) + GAP).sum::<f32>() + recent_width;
        let labeled = send_width + labeled_width + right_width <= room;
        let stacked = send_width + tools.len() as f32 * (ACTION_ICON + 8.0 + GAP) + recent_width + right_width > room;

        let actions = |app: &mut MailApp, ui: &mut Ui| {
            let shortcut = crate::widgets::shortcut_text(app, "compose.send");
            let button = if t.cards { crate::widgets::primary_icon_button(ui, "send", send, 30.0) } else { primary_button(ui, send, true) };
            let button = button.on_hover_text(format!("{send} ({shortcut})"));
            send_if_pressed(app, "bar", &button);
            crate::send_later::arrow(ui, app);
            for (icon, label, command, enabled) in tools {
                let button = if labeled { icon_text_button(ui, icon, label, enabled) } else { icon_button(ui, icon, label, ACTION_ICON, enabled) };
                button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
                if enabled && button.clicked() {
                    let _ = app.run(command, json!({}));
                }
                if command == "ui.attach" && app.services.recent_attachments.is_some() {
                    crate::recent_attachments::arrow(ui, app);
                }
            }
        };
        let details = |app: &mut MailApp, ui: &mut Ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if window.is_none() {
                    if icon_button(ui, "close", tl!("Close"), WINDOW_ICON, true).clicked() {
                        let _ = app.run("compose.close", json!({}));
                    }
                    let pop = icon_button(ui, "popOut", tl!("Pop Out"), WINDOW_ICON, true);
                    app.hit.add("composePopOut", 0, pop.rect);
                    if pop.clicked() {
                        let _ = app.run("compose.popOut", json!({}));
                    }
                }
                ui.add(egui::Label::new(egui::RichText::new(&status).font(regular(11.5)).color(t.text_dim)).truncate()).on_hover_text(&status);
            });
        };
        if stacked {
            ui.horizontal_wrapped(|ui| actions(app, ui));
            ui.horizontal(|ui| details(app, ui));
        } else {
            ui.horizontal(|ui| {
                actions(app, ui);
                details(app, ui);
            });
        }
    });
    let r = bar.response.rect;
    ui.painter().line_segment([pos2(r.min.x, r.max.y), pos2(r.max.x, r.max.y)], Stroke::new(1.0, lines(&t).rule));
}

/// The card look's bar over a message being written in the reading pane, as the design has it:
/// Send and Discard at its left; at its right what it is (Draft saved, Not saved, when it is
/// delayed to), Pop Out, and `…` with the rest (Send Later, Attach, Save draft, Close).
fn designed_action_bar(app: &mut MailApp, ui: &mut Ui, c: &Shown) {
    use crate::widgets::{icon_button, icon_text_button, primary_icon_button};
    let t = Tokens::get(ui.ctx());
    let state = if c.dirty {
        tl!("Not saved")
    } else if c.draft {
        tl!("Draft saved")
    } else {
        ""
    };
    let status = match c.send_at.filter(|at| *at > app.session.now()) {
        Some(at) => format!("{state}  {}", crate::i18n::fmt(tl!("Delayed until {when}"), &[("when", &crate::send_later::label(app, at))])),
        None => state.to_string(),
    };
    let send = tl!("Send");
    let bar = egui::Frame::NONE.inner_margin(egui::Margin { left: 20, right: 14, top: 10, bottom: 10 }).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        // In a narrow pane Discard is its icon alone, then it and Pop Out are under `…`.
        const ICONS: f32 = 2.0 * 6.0 + 22.0 + 24.0;
        let room = ui.available_width() - crate::widgets::primary_icon_button_width(ui, send) - 6.0 - ICONS;
        let (words, beside) = (room >= crate::widgets::icon_text_width(ui, tl!("Discard")), room >= 24.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
            let shortcut = crate::widgets::shortcut_text(app, "compose.send");
            let button = primary_icon_button(ui, "send", send, 30.0).on_hover_text(format!("{send} ({shortcut})"));
            send_if_pressed(app, "bar", &button);
            if beside {
                let discard = if words {
                    icon_text_button(ui, "discard", tl!("Discard"), true)
                } else {
                    let button = icon_button(ui, "discard", tl!("Discard"), 16.0, true);
                    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Discard")));
                    button
                };
                if discard.clicked() {
                    let _ = app.run("compose.discard", json!({}));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let more = icon_button(ui, "more", tl!("More Actions"), 16.0, true);
                app.hit.add("composeMore", 0, more.rect);
                egui::Popup::menu(&more).show(|ui| {
                    crate::widgets::mi_icon(ui, app, "clock", None, "Send Later…", "compose.sendLater", json!({}));
                    crate::widgets::mi_icon(ui, app, "attach", None, "Attach", "ui.attach", json!({}));
                    let (unsaved, shortcut) = (c.dirty || !c.draft, crate::widgets::shortcut_text(app, "compose.saveDraft"));
                    let enabled = unsaved && app.enabled("compose.saveDraft");
                    if crate::widgets::menu_icon_row(ui, enabled, "saveDraft", None, tl!("Save draft"), &shortcut).clicked() {
                        let _ = app.run("compose.saveDraft", json!({}));
                        ui.close();
                    }
                    if !beside {
                        crate::widgets::mi_icon(ui, app, "popOut", None, "Pop Out", "compose.popOut", json!({}));
                        crate::widgets::mi_icon(ui, app, "discard", None, "Discard", "compose.discard", json!({}));
                    }
                    ui.separator();
                    crate::widgets::mi_icon(ui, app, "close", None, "Close", "compose.close", json!({}));
                });
                if beside {
                    let pop = icon_button(ui, "popOut", tl!("Pop Out"), 14.0, true);
                    app.hit.add("composePopOut", 0, pop.rect);
                    if pop.clicked() {
                        let _ = app.run("compose.popOut", json!({}));
                    }
                }
                if words && !status.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(&status).font(regular(12.0)).color(t.text_dim)).truncate()).on_hover_text(&status);
                }
            });
        });
    });
    let r = bar.response.rect;
    ui.painter().line_segment([pos2(r.min.x, r.max.y), pos2(r.max.x, r.max.y)], Stroke::new(1.0, lines(&t).rule));
}

/// Send, by one of its buttons (`site`: which).
pub(crate) fn send_if_pressed(app: &mut MailApp, site: &'static str, button: &egui::Response) {
    let item = crate::agent_gate::Item::Compose(app.session.compose_id().unwrap_or(0));
    let press = crate::agent_gate::send_pressed(app, site, item, button);
    if press != crate::agent_gate::Press::No {
        let _ = crate::agent_gate::send(app, press, "compose.send", json!({}));
    }
}

/// Send, beside the lines of a message in a window of its own, as tall as To and Cc.
fn send_beside(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let label = tl!("Send");
    let (slot, _) = ui.allocate_exact_size(vec2(84.0, 84.0), Sense::hover());
    let r = Rect::from_min_size(slot.min + vec2(12.0, 8.0), vec2(64.0, 68.0));
    let resp = ui.interact(r, ui.scope_id().with("compose_send_beside"), Sense::click());
    app.hit.add("composeSend", 0, r);
    let fill = if resp.hovered() { t.accent_text } else { t.accent };
    ui.painter().rect_filled(r, 6.0, fill);
    icons::paint(ui.painter(), Rect::from_center_size(pos2(r.center().x, r.min.y + 24.0), vec2(20.0, 20.0)), "send", t.on_accent, t.on_accent);
    ui.painter().text(pos2(r.center().x, r.max.y - 16.0), Align2::CENTER_CENTER, label, crate::theme::medium(12.5), t.on_accent);
    let sc = crate::widgets::shortcut_text(app, "compose.send");
    let resp = resp.on_hover_text(format!("{label} ({sc})"));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    send_if_pressed(app, "beside", &resp);
}

/// The lines of the message: From (when there is a choice), To, Cc, Bcc, Reply to and Subject.
fn header(app: &mut MailApp, ui: &mut Ui, c: &Shown, focus_to: bool) {
    // Ribbon tabs and menus are tools for the text being edited. Clicking through them should
    // leave the field and its selection in place until the chosen action runs.
    let ctx = ui.ctx().clone();
    let tools = ["ribbonBand", "ribbonTab", "ribbonTabsMore", "ribbonPopup"];
    let keeps_focus = ctx.input(|i| i.pointer.interact_pos()).is_some_and(|pos| app.hit.contains(&tools, pos));
    let was = ctx.options(|o| o.input_options.surrender_focus_on);
    if keeps_focus {
        ctx.options_mut(|o| o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Never);
    }
    header_fields(app, ui, c, focus_to);
    if keeps_focus {
        ctx.options_mut(|o| o.input_options.surrender_focus_on = was);
    }
}

fn header_fields(app: &mut MailApp, ui: &mut Ui, c: &Shown, focus_to: bool) {
    let t = Tokens::get(ui.ctx());
    let m = lines(&t);
    let [from, to, cc, bcc, reply_to, subject] = [tl!("From"), tl!("To"), tl!("Cc"), tl!("Bcc"), tl!("Reply to"), tl!("Subject")];
    // In a narrow pane the translated labels yield space to the address fields.
    let label_limit = ((ui.available_width() - 28.0) / 2.0).max(0.0);
    let label_width = [from, to, cc, bcc, reply_to, subject]
        .into_iter()
        .map(|label| ui.painter().layout_no_wrap(label.to_owned(), regular(m.label), t.text_dim).size().x + 8.0)
        .fold(MIN_LABEL_WIDTH, f32::max)
        .min(label_limit);
    // From, when there is a choice: another account, or another address of one (#797); in the
    // card look always, as the design has it (a choice only when there is one).
    let choice = from_list::has_choice(&app.session.mailbox);
    let from_shown = choice || t.cards;
    if from_shown && !choice {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), m.h), Sense::hover());
        paint_clipped(ui.painter(), pos2(r.min.x + m.left, r.center().y), (label_width - 8.0).max(0.0), from, regular(m.label), t.text_dim);
        let current = from_list::current(&app.session.mailbox, c.account, &c.from);
        let x = (r.min.x + m.left + label_width).min(r.max.x - m.right);
        paint_clipped(ui.painter(), pos2(x, r.center().y), (r.max.x - m.right - x).max(0.0), &current, regular(13.5), t.text);
        ui.painter().line_segment([pos2(r.min.x + m.left, r.max.y), pos2(r.max.x - m.right, r.max.y)], Stroke::new(1.0, m.rule));
    }
    if choice {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), m.h), Sense::hover());
        paint_clipped(ui.painter(), pos2(r.min.x + m.left, r.center().y), (label_width - 8.0).max(0.0), from, regular(m.label), t.text_dim);
        let current = from_list::current(&app.session.mailbox, c.account, &c.from);
        let end = r.max.x - m.right;
        let inset = (m.h - 22.0) / 2.0;
        let pick = Rect::from_min_max(pos2((r.min.x + m.left + label_width).min(end), r.min.y + inset), pos2(end, r.max.y - inset));
        app.hit.add("composeFrom", 0, pick);
        let resp = ui.interact(pick, ui.scope_id().with("compose_from"), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(pick.expand2(vec2(4.0, 0.0)), 4.0, t.hover);
        }
        paint_clipped(ui.painter(), pos2(pick.min.x, pick.center().y), pick.width(), &format!("{current} ▾"), regular(13.0), t.text);
        // (In the order of the folder pane, #702; an account's other addresses under its own.)
        let choices = from_list::choices(&app.session.mailbox);
        let opening = !egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
        egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            let out = egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for choice in choices {
                    let current = from_list::is_current(&choice, c.account, &c.from);
                    let item = ui
                        .horizontal(|ui| {
                            if !choice.from.is_empty() {
                                ui.add_space(14.0);
                            }
                            ui.selectable_label(current, &choice.label)
                        })
                        .inner;
                    if opening && current {
                        item.scroll_to_me_animation(Some(egui::Align::Center), egui::style::ScrollAnimation::none());
                    }
                    if item.clicked() {
                        let _ = app.execute("compose.set", json!({"account": choice.account, "from": choice.from}));
                        ui.close();
                    }
                }
            });
            app.hit.add("composeFromMenu", 0, out.inner_rect);
        });
        ui.painter().line_segment([pos2(r.min.x + m.left, r.max.y), pos2(r.max.x - m.right, r.max.y)], Stroke::new(1.0, m.rule));
    }
    // Cc and Bcc are shown when asked for (Options › Show Fields), when the message has such
    // recipients, or while the line is edited.
    let compose = app.session.compose_id().unwrap_or_default();
    let show_cc = app.ui.show_cc || !c.cc.is_empty() || ui.memory(|m| m.has_focus(header_id(compose, "cc")));
    let show_bcc = app.ui.show_bcc || !c.bcc.is_empty() || ui.memory(|m| m.has_focus(header_id(compose, "bcc")));
    for (key, label, text, show) in [("to", to, &c.to, true), ("cc", cc, &c.cc, show_cc), ("bcc", bcc, &c.bcc, show_bcc)] {
        if !show {
            continue;
        }
        recipient_field(app, ui, key, label, text, label_width, key == "to" && focus_to);
    }
    // Shown once Direct Replies To sets it, and if the owner empties it while editing it.
    if !c.reply_to.is_empty() || ui.memory(|m| m.has_focus(header_id(compose, "replyTo"))) {
        recipient_field(app, ui, "replyTo", reply_to, &c.reply_to, label_width, false);
    }
    subject_field(app, ui, subject, &c.subject, label_width);
}

/// An HTML signature as it goes out, under the owner's text in place of its simpler copy
/// ([`editor::html_signature`]): read-only, its pictures on the web not fetched, with a way to
/// edit it as text instead, and back while that copy is unedited.
fn signature(app: &mut MailApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let Some(html) = editor::unedited_html_signature(app).map(str::to_string) else { return };
    let parts = app.session.compose.as_ref().and_then(|c| c.signature.as_ref()).map(|s| s.parts.clone()).unwrap_or_default();
    if !editor::signature_below_text(app) {
        let back = ui
            .link(tl!("Show signature as it is sent"))
            .on_hover_text(tl!("Shows the signature as it was designed again, as long as its text is unchanged"));
        app.hit.add("composeSignatureAsHtml", 0, back.rect);
        if back.clicked() {
            let _ = app.run("compose.signatureAsText", json!({"value": false}));
        }
        return;
    }
    // The last few signatures shown (one a window being written; at least one for each window
    // open, so that none misses every frame), under one key: not one entry in
    // egui's memory for every signature ever shown.
    type Kept = Vec<(egui::Id, std::sync::Arc<mailcraft_model::Message>)>;
    const KEPT: usize = 4;
    let key = egui::Id::unique("mailcraft-compose-signature");
    let part_ids: Vec<_> = parts.iter().map(|p| (&p.content_id, std::sync::Arc::as_ptr(&p.data))).collect();
    let this = egui::Id::unique((&html, part_ids));
    let known = ctx.data(|d| d.get_temp::<Kept>(key)).unwrap_or_default();
    let message = match known.iter().find(|(of, _)| *of == this) {
        Some((_, m)) => m.clone(),
        None => {
            // As it is sent: cleaned.
            let m = std::sync::Arc::new(crate::signatures::html_message_with_parts(&html, &parts));
            let mut known = known;
            if known.len() >= KEPT.max(app.windows.len().saturating_add(2)) {
                known.remove(0);
            }
            known.push((this, m.clone()));
            ctx.data_mut(|d| d.insert_temp(key, known));
            m
        }
    };
    let top = ui.cursor().min.y;
    // Kept to below where it begins, as the quote is, so that it takes no click meant for the text.
    let below = Rect::everything_below(top);
    ui.scope(|ui| {
        ui.set_clip_rect(ui.clip_rect().intersect(below));
        crate::reading::show_plain_view(app, ui, &message, crate::reading::Place::Preview);
    });
    let shown = Rect::from_min_max(pos2(ui.min_rect().min.x, top), pos2(ui.min_rect().max.x, ui.cursor().min.y));
    app.hit.add("composeSignature", 0, shown);
    // From a linked file it is read again for each message: edits made here would be lost.
    let from_file = app.session.compose.as_ref().is_some_and(|c| {
        c.signature_file_warning.is_empty() && c.signature.as_ref().is_some_and(|s| crate::signature_files::setting_for_name(app, &s.name).enabled)
    });
    if from_file {
        return;
    }
    let edit = ui
        .link(tl!("Edit signature as text"))
        .on_hover_text(tl!("The signature is then sent as the simpler text shown here, not as it was designed"));
    app.hit.add("composeSignatureAsText", 0, edit.rect);
    if edit.clicked() {
        let _ = app.run("compose.signatureAsText", json!({"value": true}));
    }
}

#[cfg(test)]
#[path = "recipient_suggest_tests.rs"]
mod recipient_suggest_tests;
