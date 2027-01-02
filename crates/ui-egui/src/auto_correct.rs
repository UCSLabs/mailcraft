// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Autocorrect in the window: the owner's list in File › Options, the Subject and a table's
//! cells, and the item of a misspelt word's menu that adds to the list.
//!
//! The list and its rules are the engine's (`autoCorrect.*`, `mailcraft_model::auto_correct`). In
//! the message's text `compose.type` goes by them. The Subject and a cell are text
//! boxes of egui's, whose typing never passes through a command, so what was typed in them is
//! followed here, by the same rules: only what the keyboard put there, up to the caret, and
//! nothing pasted.

use egui::text::{CCursor, CCursorRange};
use egui::widgets::text_edit::{TextEditOutput, TextEditState};
use egui::{Context, Event, Key, Ui, vec2};
use mailcraft_model::auto_correct::{CONTEXT, Correction, Entry, List, Run, ends_word, runs_on};
use serde_json::{Value, json};

use crate::MailApp;
use crate::theme::Tokens;

/// The typing followed in one text box.
#[derive(Clone, Default)]
struct Followed {
    /// What the box says after it.
    text: String,
    run: Run,
    /// The text up to the caret as it was typed, before the last replacement.
    as_typed: Vec<char>,
    /// All of it as it was typed, after a frame that replaced something: what Undo puts back.
    undo: Vec<char>,
}

/// A box left with a word just typed at its end, which was replaced: what it says since, and what
/// was typed, for an undo once it is come back to.
#[derive(Clone)]
struct Ended {
    text: String,
    typed: String,
}

/// What this frame's input did in a text box.
#[derive(Debug, PartialEq, Eq)]
enum Did {
    Typed(String),
    Erased,
    Other,
}

fn did(events: &[Event]) -> Did {
    let (mut typed, mut erased) = (String::new(), 0usize);
    for event in events {
        match event {
            Event::Text(text) if text != "\n" && text != "\r" => typed.push_str(text),
            // (In a box of several lines. One of a single line is left by it.)
            Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if !modifiers.command => typed.push('\n'),
            Event::Ime(egui::ImeEvent::Commit(text)) => typed.push_str(text),
            Event::Ime(egui::ImeEvent::Preedit { text, .. }) if !text.is_empty() => return Did::Other,
            Event::Paste(_) | Event::Cut | Event::AccessKitActionRequest(_) => return Did::Other,
            Event::Key { key: Key::Backspace, pressed: true, modifiers, .. } if modifiers.is_none() => erased += 1,
            Event::Key { key: Key::Backspace | Key::Delete, pressed: true, .. } => return Did::Other,
            Event::Key { pressed: true, modifiers, .. } if modifiers.command && !modifiers.alt => return Did::Other,
            _ => {}
        }
    }
    match (typed.is_empty(), erased) {
        (false, 0) => Did::Typed(typed),
        (true, 1) => Did::Erased,
        _ => Did::Other,
    }
}

/// What was typed, gone through a character at a time.
struct Typing {
    chars: Vec<char>,
    run: Run,
    as_typed: Vec<char>,
    /// The same without any of the replacements: what differs from `chars` is for Undo.
    raw: Vec<char>,
}

/// `typed` put between `before` and `next`, with the words it ends replaced from `list`.
fn follow(list: &List, language: &str, (before, next): (&[char], Option<char>), typed: &str, run: Option<Run>, as_typed: Vec<char>) -> Typing {
    let start = run.unwrap_or_else(|| Run::typed(None, before.len(), 0));
    let mut t = Typing { chars: before.to_vec(), run: start, as_typed, raw: before.to_vec() };
    let mut typed = typed.chars().peekable();
    let mut first = true;
    while let Some(c) = typed.next() {
        if t.run.takes_back(c) {
            t.chars = std::mem::take(&mut t.as_typed);
            t.run = t.run.back(t.chars.len());
            // (A replacement of an earlier frame: what stood before it is what this one goes on from.)
            if first {
                t.raw = t.chars.clone();
            }
        }
        first = false;
        let at = t.chars.len();
        // (What is typed next takes a replacement back; what stands there already never comes.)
        let part = typed.peek().is_none() && next.is_some_and(|next| runs_on(c, next));
        let found = if ends_word(c) && !part { correction(list, language, &t.chars, t.run) } else { None };
        t.chars.push(c);
        t.raw.push(c);
        t.run = Run::typed(Some(t.run), at, 1);
        if let Some(found) = found {
            t.as_typed = t.chars.clone();
            t.chars.splice(at.saturating_sub(found.chars)..at, found.with.chars());
            let caret = t.chars.len();
            t.run = t.run.replaced(caret.saturating_sub(1), caret, c);
        }
    }
    t
}

fn correction(list: &List, language: &str, before: &[char], run: Run) -> Option<Correction> {
    let from = before.len().saturating_sub(CONTEXT);
    let context: String = before.get(from..)?.iter().collect();
    list.correction(&context, from > 0, run.open(before.len()), language)
}

/// The language that is written: its rules are those of the capitals of what goes in, and the
/// list there is to start with is only for English. A signature has none of its own chosen, and the
/// message behind it has nothing to say of it.
pub(crate) fn language(app: &MailApp, ctx: &Context) -> String {
    let written = if app.session.signature_edit.is_some() {
        crate::spelling::default_locale(app)
    } else {
        crate::spelling::locale(app, ctx).or_else(|| crate::spelling::writing_locale(app, ctx))
    };
    written.filter(|locale| !locale.is_empty()).unwrap_or_else(|| app.language().code().to_string())
}

fn on(app: &MailApp) -> bool {
    app.session.prefs.auto_correct && !app.session.prefs.auto_correct_list.is_empty()
}

/// After a frame of the text box `out`, which said `before` and says `now`: a word this frame
/// ended is replaced in `now`, the caret after it. One undo in the box puts back what was typed:
/// that text is the answer, where there was a replacement.
pub(crate) fn field(app: &MailApp, ctx: &Context, out: &TextEditOutput, before: &str, now: &mut String) -> Option<String> {
    let id = out.response.id;
    let key = id.with("auto-correct");
    let followed = ctx.data_mut(|d| d.remove_temp::<Followed>(key));
    let caret = out.cursor_range.filter(|r| r.is_empty()).map(|r| usize::from(r.primary.index));
    let caret = caret.filter(|_| on(app) && out.response.has_focus())?;
    let followed = followed.filter(|f| f.text == before);
    if !out.response.changed() {
        // (The caret was moved: what is typed next isn't of that run.)
        if let Some(f) = followed.filter(|f| f.run.caret() == caret) {
            ctx.data_mut(|d| d.insert_temp(key, f));
        }
        return None;
    }
    let (was, chars): (Vec<char>, Vec<char>) = (before.chars().collect(), now.chars().collect());
    match ctx.input(|i| did(&i.events)) {
        Did::Typed(typed) => {
            let start = caret.checked_sub(typed.chars().count())?;
            let (Some(head), Some(put), Some(tail)) = (chars.get(..start), chars.get(start..caret), chars.get(caret..)) else { return None };
            if !put.iter().copied().eq(typed.chars()) {
                return None;
            }
            // (More of the run only where nothing was selected and typed over.)
            let more = was.len() + put.len() == chars.len() && was.get(..start) == Some(head) && was.get(start..) == Some(tail);
            let (run, as_typed) = followed.filter(|f| more && f.run.caret() == start).map(|f| (f.run, f.as_typed)).unzip();
            let list = &app.session.prefs.auto_correct_list;
            let done = follow(list, &language(app, ctx), (head, tail.first().copied()), &typed, run, as_typed.unwrap_or_default());
            let raw = if done.raw == done.chars { Vec::new() } else { done.raw };
            let mut as_typed = None;
            if Some(done.chars.as_slice()) != chars.get(..caret) {
                let text = |front: &[char]| front.iter().chain(tail).collect::<String>();
                let undo = (!raw.is_empty()).then(|| (raw.len(), text(&raw)));
                as_typed = undo.as_ref().map(|(_, text)| text.clone());
                *now = text(&done.chars);
                put_caret(ctx, id, done.chars.len(), undo);
            }
            ctx.data_mut(|d| d.insert_temp(key, Followed { text: now.clone(), run: done.run, as_typed: done.as_typed, undo: raw }));
            as_typed
        }
        Did::Erased if was.len() == chars.len() + 1 && was.get(..caret) == chars.get(..caret) => {
            if let Some(f) = followed
                && let Some(run) = f.run.erased(caret.saturating_add(1))
            {
                ctx.data_mut(|d| d.insert_temp(key, Followed { text: now.clone(), run, ..Default::default() }));
            }
            None
        }
        Did::Erased | Did::Other => None,
    }
}

/// Put the caret of the text box `id` at `caret`, and `undo` (a caret and a text) on its undo.
fn put_caret(ctx: &Context, id: egui::Id, caret: usize, undo: Option<(usize, String)>) {
    let one = |at: usize| CCursorRange::one(CCursor::new(at));
    if let Some(mut state) = TextEditState::load(ctx, id) {
        if let Some((at, text)) = undo {
            let mut undoer = state.undoer();
            undoer.add_undo(&(one(at), text));
            state.set_undoer(undoer);
        }
        state.cursor.set_char_range(Some(one(caret)));
        state.store(ctx, id);
    }
    ctx.request_repaint();
}

/// The box `id`, which says `text`, is left: what it says once a word just typed at its end is
/// replaced, the caret after it for when it is come back to. `None` when nothing is.
pub(crate) fn ended(app: &MailApp, ctx: &Context, id: egui::Id, text: &str) -> Option<String> {
    let f = ctx.data_mut(|d| d.remove_temp::<Followed>(id.with("auto-correct")))?;
    let (from, found) = last_word(app, ctx, &f, text)?;
    let replaced: String = text.chars().take(from).chain(found.with.chars()).collect();
    put_caret(ctx, id, replaced.chars().count(), None);
    ctx.data_mut(|d| d.insert_temp(id.with("auto-correct-ended"), Ended { text: replaced.clone(), typed: text.to_string() }));
    Some(replaced)
}

/// The replacement of a word just typed at the end of `text`, and where it starts.
fn last_word(app: &MailApp, ctx: &Context, f: &Followed, text: &str) -> Option<(usize, Correction)> {
    let chars: Vec<char> = text.chars().collect();
    if !on(app) || f.text != text || f.run.caret() != chars.len() {
        return None;
    }
    let found = correction(&app.session.prefs.auto_correct_list, &language(app, ctx), &chars, f.run)?;
    Some((chars.len().saturating_sub(found.chars), found))
}

/// An undo that isn't the box's own had the box `id` say `text`: where that took back the last
/// replacement, the caret goes after what was typed.
pub(crate) fn undone(ctx: &Context, id: egui::Id, text: &str) {
    if let Some(f) = ctx.data_mut(|d| d.remove_temp::<Followed>(id.with("auto-correct"))) {
        let typed = f.undo.len();
        if typed > 0 && f.text != text && text.chars().take(typed).eq(f.undo.iter().copied()) {
            put_caret(ctx, id, typed, None);
            return;
        }
    }
    // (Or the one that was made when the box was left. What was typed since goes first.)
    let key = id.with("auto-correct-ended");
    let Some(left) = ctx.data(|d| d.get_temp::<Ended>(key)).filter(|left| left.text != text) else { return };
    ctx.data_mut(|d| d.remove::<Ended>(key));
    if left.typed == text {
        put_caret(ctx, id, text.chars().count(), None);
    }
}

/// The Subject was left (Enter, Tab, a click elsewhere) with a word just typed at its end: that
/// ends the word too. The replacement is one step of the message's Undo.
pub(crate) fn left(app: &mut MailApp, out: &TextEditOutput, subject: &str) {
    let ctx = &out.response.ctx;
    let key = out.response.id.with("auto-correct-left");
    if out.response.has_focus() {
        // (The box's own note goes with the keyboard: this one is of the frame before.)
        let now = ctx.data(|d| d.get_temp::<Followed>(out.response.id.with("auto-correct")));
        ctx.data_mut(|d| match now {
            Some(now) => {
                d.insert_temp(key, now);
            }
            None => d.remove::<Followed>(key),
        });
    }
    if !crate::text_menu::left(&out.response.response) || !on(app) {
        return;
    }
    let Some(f) = ctx.data_mut(|d| d.remove_temp::<Followed>(key)) else { return };
    let Some((from, found)) = last_word(app, ctx, &f, subject) else { return };
    let expected: String = subject.chars().skip(from).collect();
    let to = from.saturating_add(found.chars);
    let caret = from.saturating_add(found.with.chars().count());
    if app.execute("compose.replaceSubject", json!({"from": from, "to": to, "expected": expected, "text": found.with})).is_ok() {
        put_caret(ctx, out.response.id, caret, None);
    }
}

/// Replace the misspelt `word` with the suggestion `with` from now on. A word that is only written
/// with capitals is put in the list in small letters, so that it is replaced however it is typed;
/// what goes in keeps its capitals where it needs them (`right`: whether a word is spelt right).
pub(crate) fn always(app: &mut MailApp, word: &str, with: &str) {
    let capitals = |w: &str| w.chars().any(char::is_uppercase) && !w.chars().skip(1).any(char::is_uppercase) || !w.chars().any(char::is_lowercase);
    // (The capital of Turkish `i` becomes that letter alone, as the list looks for it.)
    let lower = |w: &str| w.replace('\u{130}', "i").to_lowercase();
    let (mut replace, mut put) = (word.to_string(), with.to_string());
    if capitals(word) {
        replace = lower(word);
        let small = lower(with);
        let locale = app.ctx.as_ref().and_then(|ctx| crate::spelling::locale(app, ctx));
        let right = |host: &dyn mailcraft_spell::HostChecker, locale: &str| host.check(locale, &small).is_some_and(|wrong| wrong.is_empty());
        if capitals(with) && app.services.spelling.as_deref().zip(locale).is_some_and(|(host, locale)| right(host, &locale)) {
            put = small;
        }
    }
    let _ = app.run("autoCorrect.set", json!({"replace": replace, "with": put}));
}

/// Bring in the text file `params` names or holds, and say what came of it.
pub(crate) fn import(app: &mut MailApp, params: Value) -> Result<Value, String> {
    let done = app.run("autoCorrect.import", params)?;
    let n = |k: &str| done.get(k).and_then(Value::as_u64).unwrap_or(0).to_string();
    app.status(crate::i18n::fmt(
        tl!("Autocorrect: {added} added, {changed} changed, {left} left out"),
        &[("added", &n("added")), ("changed", &n("changed")), ("left", &n("leftOut"))],
    ));
    Ok(done)
}

/// The pair in the two fields under the list.
#[derive(Clone, Default)]
struct Draft {
    replace: String,
    with: String,
    /// The entry that is being changed, by what it replaces.
    was: Option<String>,
}

/// How wide the texts replaced are shown, and what goes in for them, where there is room.
const REPLACE_WIDTH: f32 = 150.0;
const WITH_WIDTH: f32 = 250.0;
const ROW: f32 = 24.0;
/// How tall the list gets before it scrolls: five entries, and the edge of the next.
const LIST: f32 = 172.0;
/// A longer list starts folded, so that it doesn't stand in the way of the rest of the page.
const SHORT: usize = 20;

/// File › Options › Autocorrect: the switch, the list, and the two fields that add to it.
pub(crate) fn options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let mut on = app.session.prefs.auto_correct;
    let switch = crate::rtl::line(ui, |ui| {
        let switch = ui
            .checkbox(&mut on, tl!("Replace text as you type"))
            .on_hover_text(tl!("When you finish typing a word that is in the list. Undo restores what you typed."));
        crate::own_record::mark(app, ui, t, true);
        switch
    })
    .inner;
    app.hit.add("optionAutoCorrect", 0, switch.rect);
    if switch.changed() {
        let _ = app.run("file.options", json!({"autoCorrect": on}));
    }
    let draft_id = ui.scope_id().with("auto_correct_draft");
    let mut draft = ui.ctx().data(|d| d.get_temp::<Draft>(draft_id)).unwrap_or_default();
    // (A clone shares the list.)
    let list = app.session.prefs.auto_correct_list.clone();
    // (A child of its own: it takes the column's width, however short the text.)
    let cell = |ui: &mut Ui, text: egui::RichText, width: f32| {
        let (rect, _) = ui.allocate_exact_size(vec2(width, ROW), egui::Sense::hover());
        ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(*ui.layout())).add(egui::Label::new(text).truncate())
    };
    // (From right to left the list's scroll bar is on the side the lines start at.)
    let bar = if crate::rtl::is_rtl() { ui.spacing().scroll.bar_width + ui.spacing().scroll.bar_inner_margin } else { 0.0 };
    // (In a narrow window the two columns give way, not the buttons after them.)
    let (replace_width, with_width) = {
        let button = |text: &str| {
            let font = egui::TextStyle::Button.resolve(ui.style());
            ui.painter().layout_no_wrap(text.to_string(), font, t.text).size().x + 2.0 * ui.spacing().button_padding.x + ui.spacing().item_spacing.x
        };
        let buttons = (button(tl!("Change")) + button(tl!("Remove"))).max(button(tl!("Save")) + button(tl!("Cancel")));
        let edge = ui.spacing().scroll.bar_width + ui.spacing().scroll.bar_inner_margin + 2.0 * ui.spacing().item_spacing.x;
        let room = (ui.available_width() - buttons - edge).max(120.0);
        let fits = (room / (REPLACE_WIDTH + WITH_WIDTH)).min(1.0);
        (REPLACE_WIDTH * fits, WITH_WIDTH * fits)
    };
    let entries = tln!(list.len(), "{n} entry", "{n} entries");
    let folds = egui::CollapsingHeader::new(entries).id_salt("autoCorrectEntries").default_open(list.len() <= SHORT);
    let shown = (!list.is_empty()).then(|| {
        folds.show_unindented(ui, |ui| {
            crate::rtl::line(ui, |ui| {
                ui.add_space(bar);
                for (name, width) in [(tl!("Replace"), replace_width), (tl!("With"), with_width)] {
                    cell(ui, egui::RichText::new(name).color(t.text_dim), width);
                }
            });
            egui::ScrollArea::vertical().id_salt("opt_auto_correct").min_scrolled_height(LIST).max_height(LIST).auto_shrink([false, true]).show_rows(
                ui,
                ROW,
                list.len(),
                |ui, range| {
                    for Entry { replace, with, starter } in range.filter_map(|index| list.at(index)) {
                        crate::rtl::line(ui, |ui| {
                            ui.add_space(bar);
                            for (text, width) in [(replace, replace_width), (with, with_width)] {
                                let shown = cell(ui, text.into(), width);
                                if *starter {
                                    shown.on_hover_text(tl!("Only in English text"));
                                }
                            }
                            if ui.button(tl!("Change")).clicked() {
                                draft = Draft { replace: replace.clone(), with: with.clone(), was: Some(replace.clone()) };
                            }
                            if ui.button(tl!("Remove")).clicked() && app.run("autoCorrect.remove", json!({"replace": replace})).is_ok() {
                                draft.was = draft.was.take().filter(|was| was != replace);
                            }
                        });
                    }
                },
            );
        })
    });
    if let Some(shown) = shown {
        app.hit.add("optionAutoCorrectEntries", 0, shown.header_response.rect);
    }
    crate::rtl::line(ui, |ui| {
        // (Ids of their own: the first entry puts a list above the fields, and they keep the keyboard.)
        let text = |ui: &mut Ui, id: &str, name: &str, text: &mut String, most: usize, width: f32| {
            let edit = egui::TextEdit::singleline(text).id(draft_id.with(id)).hint_text(name).char_limit(most).desired_width(width);
            crate::text_menu::field(ui.add(edit))
        };
        let replace = text(ui, "replace", tl!("Replace"), &mut draft.replace, mailcraft_model::auto_correct::MAX_REPLACE, replace_width - 8.0);
        let with = text(ui, "with", tl!("With"), &mut draft.with, mailcraft_model::auto_correct::MAX_WITH, with_width - 8.0);
        app.hit.add("optionAutoCorrectReplace", 0, replace.rect);
        app.hit.add("optionAutoCorrectWith", 0, with.rect);
        let entered = (replace.lost_focus() || with.lost_focus()) && crate::keys::enter(ui.ctx(), ui.layer_id());
        let filled = !draft.replace.trim().is_empty() && !draft.with.trim().is_empty();
        let changing = draft.was.is_some();
        let add = ui.add_enabled(filled, egui::Button::new(if changing { tl!("Save") } else { tl!("Add") }));
        app.hit.add("optionAutoCorrectAdd", 0, add.rect);
        if filled && (add.clicked() || entered) {
            let mut params = json!({"replace": draft.replace, "with": draft.with});
            if let Some(was) = &draft.was {
                params["was"] = json!(was);
            }
            if app.run("autoCorrect.set", params).is_ok() {
                draft = Draft::default();
                replace.request_focus();
            }
        }
        if changing && ui.button(tl!("Cancel")).clicked() {
            draft = Draft::default();
        }
    });
    crate::rtl::line(ui, |ui| {
        if ui.button(tl!("Import…")).on_hover_text(tl!("From a plain text file: one entry a line, with a tab between its two texts")).clicked() {
            let _ = app.run("autoCorrect.import", json!({}));
        }
        if ui.add_enabled(!list.is_empty(), egui::Button::new(tl!("Export…"))).clicked() {
            let _ = app.run("autoCorrect.export", json!({}));
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(draft_id, draft));
}
