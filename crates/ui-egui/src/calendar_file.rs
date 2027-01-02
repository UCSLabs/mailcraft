// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Add to Calendar: what a calendar file (`.ics`) holds, shown before any of it is added, however
//! the owner opened it (from the system, File › Import, dropped on the window). One appointment
//! is shown whole, with its day beside it; several as a list. The file is read once, when the
//! dialog opens, by `calendar.readFile`, and Add runs `file.import` with the same bytes, so that
//! what is added is what was shown. Nothing the file says is followed or fetched: its web page
//! opens on a click, by the rules every link goes by.

use egui::{Rect, RichText, Sense, Ui, pos2, vec2};
use mailcraft_model::Id;
use mailcraft_time::{Date, DateTime};
use serde::Deserialize;
use serde_json::json;

use crate::dates;
use crate::forms::kit;
use crate::reading::invitation::{STRIP_W, Slot, When, day_strip, listed};
use crate::theme::{Tokens, c32, paint_clipped_from, regular, semibold};
use crate::{MailApp, icons, rtl};

/// How wide the dialog is: with one item, and with several.
const ONE_W: f32 = 640.0;
const MANY_W: f32 = 560.0;
/// The narrowest dialog with room for the day beside what is said.
const WITH_DAY: f32 = 540.0;
const DAY_H: f32 = 196.0;
/// How many of several are listed at first, the height of one, and how much of the whole list
/// shows at a time.
const FEW: usize = 3;
const ROW_H: f32 = 48.0;
const LIST_H: f32 = 7.0 * ROW_H;
/// The column of the days in the list.
const DAYS_W: f32 = 116.0;
/// The space round what the dialog says, beside the window's own.
const PAD: i8 = 9;
/// How much of the notes shows at first, in characters.
const NOTES: usize = 120;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum State {
    #[default]
    New,
    Changed,
    Already,
}

/// Where something of the file is on the calendar already.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct There {
    calendar: Id,
    start: String,
    end: String,
    all_day: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Item {
    kind: String,
    title: String,
    start: String,
    end: String,
    all_day: bool,
    location: String,
    link: Option<String>,
    own_time: Option<String>,
    repeats: Option<String>,
    cancelled: bool,
    due: Option<String>,
    notes: String,
    state: State,
    there: Option<There>,
}

impl Item {
    fn is_task(&self) -> bool {
        self.kind == "task"
    }

    fn when(&self) -> Option<When> {
        When::read(&self.start, &self.end, self.all_day)
    }
}

/// What `calendar.readFile` says of a file.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Info {
    events: usize,
    tasks: usize,
    new: usize,
    changed: usize,
    from: Option<String>,
    to: Option<String>,
    items: Vec<Item>,
    conflicts: Vec<Slot>,
    day: Vec<Slot>,
    calendars: Vec<Choice>,
    calendar: Option<Id>,
    notes: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Choice {
    id: Id,
    name: String,
}

/// The dialog's state.
pub struct CalendarFile {
    /// Which file it is: its path, or its name when it came as bytes.
    of: String,
    name: String,
    /// The file, as base64: what is added is what was shown.
    data: String,
    info: Info,
    /// Where what is new goes; `Some(0)` for a calendar on this computer yet to be made, `None`
    /// when there is nothing to put in one.
    calendar: Option<Id>,
    /// The whole list is shown, and the whole of the notes.
    all: bool,
    notes: bool,
    error: String,
}

impl CalendarFile {
    /// Reads the file `name` (`data`, base64). Why there is nothing to show, when it holds nothing.
    pub(crate) fn read(app: &mut MailApp, of: &str, name: &str, data: String) -> Result<CalendarFile, String> {
        let said = app.execute("calendar.readFile", json!({"name": name, "data": data}))?;
        let info: Info = serde_json::from_value(said).map_err(|e| e.to_string())?;
        let calendar = info.calendar.filter(|id| info.calendars.iter().any(|c| c.id == *id));
        Ok(CalendarFile { of: of.to_string(), name: name.to_string(), data, info, calendar, all: false, notes: false, error: String::new() })
    }

    /// Whether it shows the file at `path`.
    pub(crate) fn is_of(&self, path: &str) -> bool {
        self.of == path
    }

    pub(crate) fn title(&self) -> &'static str {
        if self.info.events == 0 { tl!("Add to Tasks") } else { tl!("Add to Calendar") }
    }

    pub(crate) fn width(&self, ctx: &egui::Context) -> f32 {
        let own = if self.one().is_some() { ONE_W } else { MANY_W };
        own.min(ctx.content_rect().width() - 48.0).max(240.0)
    }

    /// The one item of a file that holds no more.
    fn one(&self) -> Option<&Item> {
        self.info.items.first().filter(|_| self.info.events.saturating_add(self.info.tasks) == 1)
    }

    /// What the button that goes ahead says; nothing when all of the file is here already.
    fn action(&self) -> Option<String> {
        let n = |text: &str, n: usize| crate::i18n::fmt(text, &[("n", &n.to_string())]);
        Some(match (self.info.new, self.info.changed) {
            (0, 0) => return None,
            (_, 0) if self.one().is_some() => tl!("Add").to_string(),
            (0, _) if self.one().is_some() => tl!("Update").to_string(),
            (new, 0) => n(tl!("Add {n}"), new),
            (0, changed) => n(tl!("Update {n}"), changed),
            (new, changed) => crate::i18n::fmt(tl!("Add {n}, update {changed}"), &[("n", &new.to_string()), ("changed", &changed.to_string())]),
        })
    }

    /// Runs `file.import` with the file and the calendar chosen. Whether the dialog is done.
    pub(crate) fn add(&mut self, app: &mut MailApp) -> bool {
        let mut params = json!({"name": self.name, "data": self.data, "skipKnown": true});
        if let Some(calendar) = self.calendar.filter(|id| *id != 0) {
            params["calendar"] = json!(calendar);
        }
        match app.execute("file.import", params) {
            Ok(said) => {
                if let Some(said) = crate::feedback("file.import", &said) {
                    crate::files::say_of_file(app, &said);
                }
                true
            }
            Err(e) => {
                self.error = app.refusal_said(&e);
                false
            }
        }
    }

    /// The dialog's body. `enter` is the frame's Enter, with nothing of the dialog focused.
    /// Whether it is done.
    pub(crate) fn show(&mut self, app: &mut MailApp, ui: &mut Ui, enter: bool) -> bool {
        let t = Tokens::get(ui.ctx());
        let most = (ui.ctx().content_rect().height() - 200.0).max(140.0);
        let padded = |top: i8, bottom: i8| egui::Frame::NONE.inner_margin(egui::Margin { left: PAD, right: PAD, top, bottom });
        padded(PAD, 4).show(ui, |ui| {
            egui::ScrollArea::vertical().max_height(most).auto_shrink([false, true]).show(ui, |ui| {
                rtl::body(ui, |ui| if self.one().is_some() { self.show_one(app, ui, &t) } else { self.show_many(app, ui, &t) });
            });
            if !self.error.is_empty() {
                ui.label(RichText::new(self.error.as_str()).color(t.red));
            }
        });
        ui.separator();
        let action = self.action();
        let (mut go, mut close) = (false, false);
        padded(2, 4).show(ui, |ui| {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), rtl::leading_layout(egui::Align::Center), |ui| {
                if !self.info.calendars.is_empty() {
                    ui.label(RichText::new(tl!("Calendar")).font(regular(13.0)).color(t.text_dim));
                    self.choose(app, ui, &t);
                }
                ui.with_layout(rtl::trailing_layout(egui::Align::Center), |ui| match &action {
                    Some(action) => {
                        close = crate::widgets::plain_button(ui, tl!("Cancel")).clicked();
                        go = crate::widgets::primary_button(ui, action, true).clicked();
                    }
                    None => close = crate::widgets::primary_button(ui, tl!("Close"), true).clicked(),
                });
            });
        });
        if action.is_some() && (go || enter) {
            return self.add(app);
        }
        close || enter
    }

    /// The calendar what is new goes into, of those that can take it.
    fn choose(&mut self, app: &MailApp, ui: &mut Ui, t: &Tokens) {
        const DOT: f32 = 16.0;
        // Each with its colour before its name.
        let said = |choice: &Choice, color: egui::Color32| {
            let name = match app.session.mailbox.calendar(choice.id) {
                Some(c) => crate::calendar_view::calendar_label(&app.session, c),
                None => tl!(choice.name.as_str()).to_string(),
            };
            let mut job = egui::text::LayoutJob::default();
            job.append(&kit::shown(&name, 80), DOT, egui::TextFormat { font_id: regular(13.0), color, ..Default::default() });
            job
        };
        let dot = |ui: &Ui, r: Rect, id: Id| {
            let color = app.session.mailbox.calendar(id).map_or(t.accent, |c| c32(c.shown_color()));
            ui.painter().circle_filled(pos2(r.min.x + ui.spacing().button_padding.x + 5.0, r.center().y), 5.0, color);
        };
        let Some(chosen) = self.info.calendars.iter().find(|c| Some(c.id) == self.calendar) else { return };
        let room = (ui.available_width() - 210.0).clamp(90.0, 260.0);
        let was = chosen.id;
        let combo = egui::ComboBox::from_id_salt("calendar_file_calendar").width(room.min(170.0)).selected_text(said(chosen, t.text)).truncate();
        let shown = combo.show_ui(ui, |ui| {
            for choice in self.info.calendars.iter() {
                let item = ui.selectable_label(Some(choice.id) == self.calendar, said(choice, t.text));
                dot(ui, item.rect, choice.id);
                if item.clicked() {
                    self.calendar = Some(choice.id);
                }
            }
        });
        dot(ui, shown.response.rect, was);
    }

    fn show_one(&mut self, app: &MailApp, ui: &mut Ui, t: &Tokens) {
        let Some(item) = self.one().cloned() else { return };
        let width = ui.available_width();
        let when = item.when().filter(|_| !item.is_task());
        let day = when.filter(|when| !when.all_day && width >= WITH_DAY);
        let left = if day.is_some() { width - STRIP_W - 18.0 } else { width };
        rtl::row(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            rtl::column(ui, |ui| {
                ui.set_width(left);
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                ui.add(egui::Label::new(RichText::new(titled(&item.title)).font(semibold(18.0)).color(t.text)).wrap());
                self.details(app, ui, t, &item, when.as_ref(), left);
            });
            if let Some(when) = &day {
                let (r, _) = ui.allocate_exact_size(vec2(STRIP_W, DAY_H), Sense::hover());
                day_strip(ui, r, &self.info.day, tl!("This event"), when, t, app.session.prefs.twelve_hour);
            }
        });
    }

    /// The rows of the one item: each only when there is something to say.
    fn details(&mut self, app: &MailApp, ui: &mut Ui, t: &Tokens, item: &Item, when: Option<&When>, width: f32) {
        let (twelve, today) = (app.session.prefs.twelve_hour, app.session.today());
        let strong = |ui: &mut Ui, text: &str| ui.add(egui::Label::new(RichText::new(text).font(semibold(13.0)).color(t.text)).wrap());
        let plain = |ui: &mut Ui, text: &str| ui.add(egui::Label::new(RichText::new(text).font(regular(13.0)).color(t.text)).wrap());
        let dim = |ui: &mut Ui, text: &str| ui.add(egui::Label::new(RichText::new(text).font(regular(13.0)).color(t.text_dim)).wrap());
        let row = |ui: &mut Ui, icon: &str, color: egui::Color32, add: &mut dyn FnMut(&mut Ui)| {
            rtl::row(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 2.0);
                let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                icons::paint(ui.painter(), r.shrink(1.0), icon, color, color);
                rtl::column(ui, |ui| {
                    ui.set_width((width - 28.0).max(80.0));
                    add(ui);
                });
            });
        };
        if item.is_task() {
            let due = item.due.as_deref().and_then(Date::parse_iso);
            row(ui, "tasks", t.text_dim, &mut |ui| match due {
                Some(due) => {
                    strong(ui, &crate::i18n::fmt(tl!("Due {when}"), &[("when", &day_name(due, today))]));
                    if (0..=1).contains(&today.days_until(due)) {
                        dim(ui, &dates::long(due));
                    }
                }
                None => {
                    strong(ui, tl!("No due date"));
                }
            });
        }
        if let Some(when) = when {
            row(ui, "calendar", t.text_dim, &mut |ui| {
                strong(ui, &short_when(when, today, twelve));
                if let Some(said) = long_when(when, today) {
                    dim(ui, &said);
                }
                for said in item.own_time.iter().chain(self.info.notes.iter().take(2)).filter(|said| !said.trim().is_empty()) {
                    dim(ui, &kit::shown(said, 200));
                }
            });
        }
        if let Some(repeats) = item.repeats.as_deref().filter(|r| !r.trim().is_empty()) {
            row(ui, "recurrence", t.text_dim, &mut |ui| {
                plain(ui, &kit::shown(repeats, 200));
            });
        }
        if item.cancelled {
            row(ui, "meetingCancelled", t.text_dim, &mut |ui| {
                plain(ui, tl!("Cancelled"));
            });
        }
        if let Some(said) = self.is_there(app, item, today) {
            row(ui, "accept", t.text_dim, &mut |ui| {
                plain(ui, &said);
            });
        }
        let taking: Vec<&Slot> = self.info.conflicts.iter().filter(|slot| slot.show_as != mailcraft_model::ShowAs::Free).collect();
        if let Some(said) = same_time(&taking, twelve).filter(|_| item.state != State::Already) {
            row(ui, "attention", t.orange, &mut |ui| {
                plain(ui, &said);
            });
        }
        if !item.location.trim().is_empty() {
            row(ui, "address", t.text_dim, &mut |ui| {
                plain(ui, &kit::shown(item.location.trim(), 300));
            });
        }
        // Only an address a link in a message could have, opened as those are.
        if let Some(link) = item.link.as_deref().and_then(mailcraft_link::WebLink::parse) {
            row(ui, "link", t.text_dim, &mut |ui| {
                let url = link.as_str();
                let rules = crate::links::Rules::new(app.ui.remove_tracking_codes);
                let target = rules.clean(url).unwrap_or_else(|| url.to_string());
                let shown = target.strip_prefix("https://").or_else(|| target.strip_prefix("http://")).unwrap_or(&target).trim_end_matches('/');
                let text = RichText::new(kit::shown(shown, 48)).font(regular(13.0));
                let response = ui.add(egui::Link::new(text)).on_hover_text(crate::links::tip(&rules, url));
                crate::links::menu(&response, url, &rules);
                if response.clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(target));
                }
            });
        }
        if !item.notes.trim().is_empty() {
            let mut whole = self.notes;
            row(ui, "notes", t.text_dim, &mut |ui| notes(ui, t, &item.notes, &mut whole));
            self.notes = whole;
        }
    }

    /// That the one item is on the calendar already, where, and when it differs, how.
    fn is_there(&self, app: &MailApp, item: &Item, today: Date) -> Option<String> {
        if item.state == State::New {
            return None;
        }
        let Some(there) = &item.there else {
            return Some(tl!("Already in Tasks").to_string());
        };
        let calendar = app.session.mailbox.calendar(there.calendar);
        let calendar = calendar.map_or_else(|| tl!("Calendar").to_string(), |c| crate::calendar_view::calendar_label(&app.session, c));
        let calendar = kit::shown(&calendar, 80);
        let was = When::read(&there.start, &there.end, there.all_day);
        Some(match was.filter(|was| item.when().as_ref() != Some(was)) {
            Some(was) => {
                let when = short_when(&was, today, app.session.prefs.twelve_hour);
                crate::i18n::fmt(tl!("Already in {calendar}: {when}"), &[("calendar", &calendar), ("when", &when)])
            }
            None if item.state == State::Changed => crate::i18n::fmt(tl!("Already in {calendar}, with other details"), &[("calendar", &calendar)]),
            None => crate::i18n::fmt(tl!("Already in {calendar}"), &[("calendar", &calendar)]),
        })
    }

    fn show_many(&mut self, app: &MailApp, ui: &mut Ui, t: &Tokens) {
        let info = &self.info;
        let mut said = Vec::new();
        if info.events > 0 {
            said.push(tln!(info.events, "{n} appointment", "{n} appointments"));
        }
        if info.tasks > 0 {
            said.push(tln!(info.tasks, "{n} task", "{n} tasks"));
        }
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(RichText::new(said.join(", ")).font(semibold(18.0)).color(t.text));
        let read = |day: &Option<String>| day.as_deref().and_then(Date::parse_iso);
        if let (Some(from), Some(to)) = (read(&info.from), read(&info.to)) {
            let from_said = dates::long_without_weekday(from);
            let span = if from >= to { from_said } else { format!("{from_said} – {}", dates::long_without_weekday(to)) };
            ui.label(RichText::new(span).font(regular(13.0)).color(t.text_dim));
        }
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let (today, twelve) = (app.session.today(), app.session.prefs.twelve_hour);
        let items = &info.items;
        if !self.all && items.len() > FEW + 1 {
            items.iter().take(FEW).for_each(|item| list_row(ui, t, item, today, twelve, 0.0));
            ui.add_space(8.0);
            let total = info.events.saturating_add(info.tasks);
            let more = RichText::new(crate::i18n::fmt(tl!("Show all {n}"), &[("n", &total.to_string())])).font(regular(13.0));
            if ui.link(more).clicked() {
                self.all = true;
            }
            ui.add_space(4.0);
            return;
        }
        // (Only the rows in view are laid out.)
        egui::ScrollArea::vertical().id_salt("calendar_file_items").max_height(LIST_H).auto_shrink([false, true]).show_rows(
            ui,
            ROW_H,
            items.len(),
            // (Clear of the scroll bar, which is drawn over the list's edge.)
            |ui, rows| items.get(rows).into_iter().flatten().for_each(|item| list_row(ui, t, item, today, twelve, 12.0)),
        );
        let left = info.events.saturating_add(info.tasks).saturating_sub(items.len());
        if left > 0 {
            ui.add_space(6.0);
            ui.label(RichText::new(tln!(left, "and {n} more", "and {n} more")).font(regular(13.0)).color(t.text_dim));
        }
    }
}

/// A title as one line, cut for a label.
fn titled(title: &str) -> String {
    let title = kit::shown(title.trim(), 200);
    if title.trim().is_empty() { tl!("(no title)").to_string() } else { title }
}

/// `Today`, `Tomorrow`, or the day by its name (with its year, when that isn't this one).
fn day_name(day: Date, today: Date) -> String {
    match today.days_until(day) {
        0 => tl!("Today").to_string(),
        1 => tl!("Tomorrow").to_string(),
        _ if day.year == today.year => dates::weekday_month_day_long(day),
        _ => dates::long(day),
    }
}

fn last_day(when: &When) -> Date {
    if when.all_day { when.end.add_minutes(-1).date.max(when.start.date) } else { when.end.date }
}

/// `Today, 18:30 – 20:30`.
fn short_when(when: &When, today: Date, twelve: bool) -> String {
    let (first, last) = (when.start.date, last_day(when));
    let (from, to) = (day_name(first, today), day_name(last, today));
    if when.all_day {
        let days = if first == last { from } else { format!("{from} – {to}") };
        return crate::i18n::fmt(tl!("{days} (all day)"), &[("days", &days)]);
    }
    let clock = |at: DateTime| dates::clock(at, twelve);
    match (first == last, when.start == when.end) {
        (true, true) => format!("{from}, {}", clock(when.start)),
        (true, false) => format!("{from}, {} – {}", clock(when.start), clock(when.end)),
        (false, _) => format!("{from}, {} – {to}, {}", clock(when.start), clock(when.end)),
    }
}

/// `Thursday, October 15, 2026, 2 hours`: the days only when [`short_when`] has called one of them
/// Today or Tomorrow, else how long it is alone.
fn long_when(when: &When, today: Date) -> Option<String> {
    let (first, last) = (when.start.date, last_day(when));
    let near = [first, last].iter().any(|day| (0..=1).contains(&today.days_until(*day)));
    let days = match first == last {
        _ if !near => None,
        true => Some(dates::long(first)),
        false => Some(format!("{} – {}", dates::long(first), dates::long(last))),
    };
    // (A single whole day has said how long it is.)
    let minutes = when.start.minutes_until(when.end);
    let long = (minutes > 0 && !(when.all_day && first == last)).then(|| dates::duration(minutes));
    let said: Vec<String> = days.into_iter().chain(long).collect();
    (!said.is_empty()).then(|| said.join(", "))
}

/// What is on at the same time, when something is.
fn same_time(slots: &[&Slot], twelve: bool) -> Option<String> {
    let one = match slots {
        [] => return None,
        [one] => When::read(&one.start, &one.end, false).filter(|_| !one.all_day).map(|when| (one, when)),
        _ => None,
    };
    Some(match one {
        Some((slot, when)) if when.start.date == when.end.date => crate::i18n::fmt(
            tl!("At the same time as {title}, {from} – {to}"),
            &[("title", &kit::shown(&titled(&slot.title), 60)), ("from", &dates::clock(when.start, twelve)), ("to", &dates::clock(when.end, twelve))],
        ),
        _ => crate::i18n::fmt(tl!("At the same time: {items}"), &[("items", &listed(slots, twelve))]),
    })
}

/// The first lines of the notes with More after them, or all of them.
fn notes(ui: &mut Ui, t: &Tokens, text: &str, whole: &mut bool) {
    let said = |text: &str| RichText::new(text).font(regular(13.0)).color(t.text_dim);
    // On one line: a file's notes are often mostly empty ones.
    let flat: String = text.split_whitespace().take(NOTES).collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).collect();
    if *whole {
        let text: String = text.trim().chars().filter(|c| *c == '\n' || !c.is_control()).collect();
        egui::ScrollArea::vertical().id_salt("calendar_file_notes").max_height(150.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.add(egui::Label::new(said(&text)).wrap());
        });
        return;
    }
    if flat.chars().count() <= NOTES && text.split_whitespace().count() <= NOTES {
        ui.add(egui::Label::new(said(&flat)).wrap());
        return;
    }
    // (Cut after a word, unless it is all one.)
    let short: String = flat.chars().take(NOTES).collect();
    let short = short.rsplit_once(' ').map_or(short.as_str(), |(words, _)| words);
    rtl::line_wrapped(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(said(&format!("{short}…")));
        if ui.link(RichText::new(tl!("More")).font(regular(13.0))).clicked() {
            *whole = true;
        }
    });
}

/// One of several: its day, what it is and when, and whether it is here already. `clear` is left
/// free at its far edge.
fn list_row(ui: &mut Ui, t: &Tokens, item: &Item, today: Date, twelve: bool, clear: f32) {
    let when = item.when().filter(|_| !item.is_task());
    let day = when.map(|when| when.start.date).or_else(|| item.due.as_deref().and_then(Date::parse_iso));
    let day = day.map(|day| if day.year == today.year { dates::weekday_month_day(day) } else { dates::weekday_medium(day) }).unwrap_or_default();
    let time = match when {
        None => tl!("Task").to_string(),
        Some(when) if when.all_day && last_day(&when) == when.start.date => tl!("All day").to_string(),
        Some(when) if when.all_day || when.start.date != when.end.date => {
            let ends = dates::weekday_month_day(last_day(&when));
            if when.all_day {
                format!("{day} – {ends}")
            } else {
                format!("{} – {ends}, {}", dates::clock(when.start, twelve), dates::clock(when.end, twelve))
            }
        }
        Some(when) if when.start == when.end => dates::clock(when.start, twelve),
        Some(when) => format!("{} – {}", dates::clock(when.start, twelve), dates::clock(when.end, twelve)),
    };
    let more = [item.location.as_str(), item.repeats.as_deref().unwrap_or("")];
    let more = more.iter().filter(|said| !said.trim().is_empty()).map(|said| kit::shown(said.trim(), 200));
    let under = std::iter::once(time).chain(more).collect::<Vec<_>>().join(", ");
    let title = titled(&item.title);
    let mark = match item.state {
        State::New if item.cancelled => tl!("Cancelled"),
        State::New => "",
        State::Changed => tl!("Changed"),
        State::Already => tl!("Already there"),
    };
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{day} {title} {under} {mark}").trim().to_string()));
    let p = ui.painter();
    p.hline(r.x_range(), r.min.y, egui::Stroke::new(1.0, t.border));
    let from_right = rtl::is_rtl();
    let mark_w = if mark.is_empty() { 0.0 } else { crate::widgets::label_width(ui, mark, 12.0) + 14.0 };
    let (upper, lower) = (r.min.y + 15.0, r.min.y + 33.0);
    let at = |inset: f32, y: f32| pos2(rtl::x_at(r, inset), y);
    paint_clipped_from(p, at(0.0, upper), DAYS_W - 8.0, &day, regular(13.0), t.text_dim, from_right);
    let width = r.width() - DAYS_W - mark_w - clear;
    paint_clipped_from(p, at(DAYS_W, upper), width, &title, regular(13.0), t.text, from_right);
    paint_clipped_from(p, at(DAYS_W, lower), width, &under, regular(12.5), t.text_dim, from_right);
    if !mark.is_empty() {
        paint_clipped_from(p, at(r.width() - mark_w + 14.0 - clear, upper), mark_w, mark, regular(12.0), t.text_dim, from_right);
    }
}

/// What the dialog shows, for `ui.inspect` and tests.
#[cfg(test)]
impl CalendarFile {
    pub(crate) fn chosen(&self) -> Option<Id> {
        self.calendar
    }

    pub(crate) fn offered(&self) -> Vec<Id> {
        self.info.calendars.iter().map(|c| c.id).collect()
    }
}
