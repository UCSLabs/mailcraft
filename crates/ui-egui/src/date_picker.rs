// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A calendar to pick a day from, behind a button after a date field, as Outlook's date fields
//! have (#329): the month between arrows to the one before and after, six weeks of days from the
//! first day of the week in the options, today outlined, the field's day filled, and Today (and
//! None, where the field may be empty) under it.
//!
//! The keyboard is in the month's grid while it is open, on one day at a time, as in Outlook: the
//! arrow keys move a day or a week, Enter picks the day, Escape closes the calendar (an open list
//! keeps Escape, #406), and the keyboard goes back to the field; Tab goes on to Today. Page Up and
//! Page Down move a month, which Outlook's don't; Space does nothing, as in Outlook.

use egui::accesskit::Role;
use egui::{Align2, Color32, Id, Key, Modifiers, Painter, Rect, Sense, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2};
use mailcraft_time::{Date, Weekday};

use crate::theme::{Tokens, regular, semibold};
use crate::widgets::{button_fill, icon_button, paint_button_fill};
use crate::{icons, motion};

/// The size of a day in the grid.
const CELL: egui::Vec2 = egui::Vec2::new(30.0, 24.0);

/// What was picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picked {
    Day(Date),
    /// None: the field emptied.
    None,
}

/// The calendar of one date field.
pub struct Calendar<'a> {
    /// The field it fills: its state is kept under this id, and the keyboard goes back to it.
    pub field: Id,
    /// The day the field holds, when it holds one.
    pub current: Option<Date>,
    pub today: Date,
    pub week_start: Weekday,
    /// Whether None is offered: where the field may be empty.
    pub offer_none: bool,
    /// The button's name, for its tooltip and for screen readers.
    pub name: &'a str,
}

/// The month shown and the day the keyboard is on, while the calendar is open.
#[derive(Clone, Copy, Debug)]
struct Open {
    month: Date,
    active: Date,
    /// The keyboard was in the grid the last frame.
    focused: bool,
    /// Just opened: the keyboard goes into the grid.
    fresh: bool,
    /// Another month has been shown since it opened: a month coming in fades in from then on.
    turned: bool,
    /// The ring round the keyboard's day, as it was last drawn.
    ring: Option<Ring>,
}

/// The ring round the keyboard's day as it was last drawn: on which day, where it set out from when
/// that day was moved to, and where it was drawn (both from the grid's corner, so that the window
/// moving doesn't move it). It glides from day to day within a month, and is in place at once when
/// the calendar opens or turns a page.
#[derive(Clone, Copy, Debug)]
struct Ring {
    day: Date,
    from: Vec2,
    at: Vec2,
    /// How far (0 → 1) the change to its day had come.
    gone: f32,
}

/// The first and last days of `Date`'s range.
fn first_day() -> Date {
    Date::from_days(i64::MIN)
}

fn last_day() -> Date {
    Date::from_days(i64::MAX)
}

/// The grid's id for the field's calendar.
pub fn grid_id(field: Id) -> Id {
    field.with("date_picker_grid")
}

/// `day` moved by `key` in the month's grid; `None` for a key the grid doesn't take. Page Up and
/// Page Down keep the day of the month, the month's last when it hasn't got it.
pub fn moved(day: Date, key: Key) -> Option<Date> {
    Some(match key {
        Key::ArrowLeft => day.add_days(-1),
        Key::ArrowRight => day.add_days(1),
        Key::ArrowUp => day.add_days(-7),
        Key::ArrowDown => day.add_days(7),
        Key::PageUp => day.add_months(-1),
        Key::PageDown => day.add_months(1),
        _ => return None,
    })
}

impl Calendar<'_> {
    /// Draws the calendar button and, while it is open, the calendar; gives back what was picked.
    pub fn show(self, ui: &mut Ui) -> Option<Picked> {
        let state_id = self.field.with("date_picker");
        let grid = grid_id(self.field);
        let button = icon_button(ui, "calendar", self.name, 14.0, true);
        button.widget_info(|| WidgetInfo::labeled(Role::Button, true, self.name));
        let popup_id = egui::Popup::default_response_id(&button);
        let was: Option<Open> = ui.ctx().data(|d| d.get_temp(state_id));
        if !egui::Popup::is_id_open(ui.ctx(), popup_id) {
            // Until it opens, it opens on the field's day.
            let day = self.current.unwrap_or(self.today);
            let open = Open { month: day.start_of_month(), active: day, focused: false, fresh: true, turned: false, ring: None };
            ui.ctx().data_mut(|d| d.insert_temp(state_id, open));
        }
        let mut picked = None;
        let shown = egui::Popup::from_toggle_button_response(&button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| picked = self.month(ui, state_id, grid));
        let open = shown.is_some() && egui::Popup::is_id_open(ui.ctx(), popup_id);
        if picked.is_some() {
            egui::Popup::close_id(ui.ctx(), popup_id);
        }
        // Closed by a pick, Today, None or Escape while the keyboard was in it: the keyboard
        // goes back to the field. (A click elsewhere leaves it where the click put it.)
        let closed = was.is_some_and(|w| w.focused) && (!open || picked.is_some());
        let clicked_elsewhere = ui.input(|i| i.pointer.any_click()) && picked.is_none();
        // (Today or None picked from the keyboard has the keyboard as it goes.)
        let lost = picked.is_some() || ui.ctx().memory(|m| m.focused().is_none_or(|f| f == grid));
        if closed && !clicked_elsewhere && lost {
            ui.ctx().memory_mut(|m| m.request_focus(self.field));
            // And a held Escape keeps it there.
            crate::keys::give_back_on_escape(ui.ctx(), self.field);
        }
        if !open {
            ui.ctx().data_mut(|d| d.remove::<Open>(state_id));
        }
        picked
    }

    /// The open calendar: the month's heading with its arrows, the weekdays, the days, Today and
    /// None.
    fn month(&self, ui: &mut Ui, state_id: Id, grid: Id) -> Option<Picked> {
        let t = Tokens::get(ui.ctx());
        let mut open = ui.ctx().data(|d| d.get_temp::<Open>(state_id))?;
        let was = open.month;
        let mut picked = None;
        let width = 7.0 * CELL.x;
        ui.set_width(width);
        // The heading: the month between the arrows to the months either side, which stop at the
        // calendar's ends. (Its name is painted with the days, once the month is settled.)
        let (heading, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
        let arrows = [
            ("previous", tl!("Previous Month"), -1, heading.min.x + 12.0, open.month != first_day().start_of_month()),
            ("next", tl!("Next Month"), 1, heading.max.x - 12.0, open.month != last_day().start_of_month()),
        ];
        let rtl = crate::rtl::is_rtl();
        for (icon, tip, by, x, enabled) in arrows {
            // Mirrored in Hebrew: the previous month's arrow at the right, and pointing right.
            let x = if rtl { heading.min.x + heading.max.x - x } else { x };
            let br = Rect::from_center_size(pos2(x, heading.center().y), vec2(24.0, 24.0));
            let resp = ui.interact(br, state_id.with(by), if enabled { Sense::CLICK } else { Sense::hover() });
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, tip));
            if enabled {
                paint_button_fill(ui, br, 4.0, &resp, &t);
            }
            let ink = if enabled { t.icon } else { t.text_disabled };
            let glyph = if rtl { if by < 0 { "next" } else { "previous" } } else { icon };
            icons::paint(ui.painter(), Rect::from_center_size(br.center(), vec2(12.0, 12.0)), glyph, ink, if enabled { t.accent } else { ink });
            if enabled && resp.on_hover_text(tip).clicked() {
                open.month = open.month.add_months(by);
                // The keyboard's day follows, to the same day of that month.
                open.active = open.month.add_days(i64::from(open.active.day.min(open.month.end_of_month().day)) - 1);
                // And the keyboard stays in the grid.
                open.fresh = true;
            }
        }
        // The weekdays, from the first day of the week in the options, as the language writes them.
        let (r, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
        for i in 0..7u8 {
            let weekday = Weekday::from_index(i64::from(self.week_start.index()) + i64::from(i));
            let x = r.min.x + (f32::from(column(i)) + 0.5) * CELL.x;
            ui.painter().text(pos2(x, r.center().y), Align2::CENTER_CENTER, tl!(weekday.short()), regular(10.0), t.text_dim);
        }
        // The days: one widget has the keyboard, on one day; each day is clicked, and named for
        // screen readers, on its own.
        let (area, _) = ui.allocate_exact_size(vec2(width, 6.0 * CELL.y), Sense::hover());
        let keys = ui.interact(area, grid, Sense::click());
        if open.fresh {
            keys.request_focus();
            open.fresh = false;
        }
        let has_keys = keys.has_focus();
        if has_keys {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(grid, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: false, escape: false })
            });
            for key in [Key::ArrowLeft, Key::ArrowRight, Key::ArrowUp, Key::ArrowDown, Key::PageUp, Key::PageDown] {
                if ui.input_mut(|i| i.consume_key(Modifiers::NONE, key))
                    // The grid runs right to left in Hebrew, so the left arrow goes to the later day.
                    && let Some(day) = moved(open.active, if !crate::rtl::is_rtl() { key } else { match key { Key::ArrowLeft => Key::ArrowRight, Key::ArrowRight => Key::ArrowLeft, k => k } })
                {
                    open.active = day;
                    open.month = day.start_of_month();
                }
            }
            // egui clicks what has the keyboard on Enter and on Space; only Enter picks, so a held
            // Space can't pick and then type into the field.
            let space = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Space, pressed: true, .. })));
            if keys.clicked() && keys.interact_pointer_pos().is_none() && !space {
                picked = Some(Picked::Day(open.active));
            }
        }
        keys.widget_info(|| WidgetInfo::selected(Role::Grid, true, self.current == Some(open.active), crate::dates::long(open.active)));
        // Another month (turned to with the arrows or the keys) comes in, fading in with its name;
        // the one the calendar opens on is there at once.
        open.turned |= open.month != was;
        let coming = motion::appear(ui, grid.with("motion.month"), open.month.to_days(), motion::APPEAR);
        let mut painter = ui.painter().clone();
        if open.turned && coming < 1.0 {
            painter.multiply_opacity(0.25 + 0.75 * coming);
        }
        painter.text(heading.center(), Align2::CENTER_CENTER, crate::dates::month_year(open.month), semibold(13.0), t.text);
        // Six weeks from the start of the week the month begins in; none past the calendar's ends.
        let back = (i64::from(open.month.weekday().index()) - i64::from(self.week_start.index())).rem_euclid(7);
        for n in 0..42i64 {
            let days = open.month.to_days() - back + n;
            if days < first_day().to_days() || days > last_day().to_days() {
                continue;
            }
            let day = Date::from_days(days);
            let cell = Rect::from_min_size(area.min + cell_offset(n), CELL);
            let resp = ui.interact(cell, state_id.with(("day", days)), Sense::CLICK);
            let current = self.current == Some(day);
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, current, crate::dates::long(day)));
            // Under the pointer it fades in, and it gives when pressed.
            let (under, fill) = button_fill(ui, dot(cell), &resp, Color32::TRANSPARENT, t.hover, t.pressed);
            let fill = if current { t.accent } else { fill };
            paint_day(&painter, &t, cell, (under, fill), day, open.month, current, day == self.today);
            if resp.clicked() {
                picked = Some(Picked::Day(day));
            }
        }
        // The ring round the keyboard's day, while the keyboard is in the grid.
        let place = open.active.to_days().checked_sub(open.month.to_days()).and_then(|d| d.checked_add(back)).filter(|n| (0..42).contains(n));
        open.ring = match place {
            Some(n) if has_keys => {
                let ring = ring(ui, grid, open, cell_offset(n));
                painter.rect_stroke(
                    dot(Rect::from_min_size(area.min + ring.at, CELL)).expand(1.0),
                    5.0,
                    Stroke::new(2.0, t.text),
                    egui::StrokeKind::Outside,
                );
                Some(ring)
            }
            _ => None,
        };
        ui.add_space(4.0);
        let mut in_buttons = false;
        crate::rtl::line(ui, |ui| {
            let today = ui.button(tl!("Today"));
            in_buttons |= today.has_focus();
            if today.clicked() {
                picked = Some(Picked::Day(self.today));
            }
            if self.offer_none {
                let none = ui.button(tl!("None"));
                in_buttons |= none.has_focus();
                if none.clicked() {
                    picked = Some(Picked::None);
                }
            }
        });
        open.focused = has_keys || in_buttons;
        ui.ctx().data_mut(|d| d.insert_temp(state_id, open));
        picked
    }
}

/// Where the `n`th day of the grid's six weeks is, from the grid's corner (its weekday's
/// [`column`], so from the right in Hebrew).
fn cell_offset(n: i64) -> Vec2 {
    vec2(f32::from(column(n.rem_euclid(7) as u8)) * CELL.x, n.div_euclid(7) as f32 * CELL.y)
}

/// The column a weekday (0 = the week's first) is drawn in: from the right in Hebrew.
fn column(i: u8) -> u8 {
    if crate::rtl::is_rtl() { 6 - i.min(6) } else { i }
}

/// The part of a day's cell that is filled, outlined and ringed.
fn dot(cell: Rect) -> Rect {
    cell.shrink2(vec2(2.0, 1.0))
}

/// The ring round the keyboard's day, which is at `to` in the grid of `open`'s month: it glides
/// there from where it was when the day moved within the month, and is there at once when it was
/// not drawn the last frame, the month is another or the day before it hadn't been reached yet: an
/// arrow key held down steps faster than the ring glides, and it would fall behind.
fn ring(ui: &Ui, grid: Id, open: Open, to: Vec2) -> Ring {
    let from = match open.ring {
        Some(r) if r.day == open.active => r.from,
        Some(r) if r.day.start_of_month() == open.month && r.gone >= 1.0 => r.at,
        _ => to,
    };
    let gone = motion::appear(ui, grid.with("motion.ring"), open.active.to_days(), motion::GLIDE);
    Ring { day: open.active, from, at: from + (to - from) * gone, gone }
}

/// One day of the grid: `fill` painted in `under` (the field's day in the accent, another under
/// the pointer), outlined when it is today, dimmed when it is another month's than `month`.
#[allow(clippy::too_many_arguments)]
fn paint_day(p: &Painter, t: &Tokens, cell: Rect, (under, fill): (Rect, Color32), day: Date, month: Date, current: bool, today: bool) {
    if fill.a() > 0 {
        p.rect_filled(under, 4.0, fill);
    }
    if today && !current {
        p.rect_stroke(dot(cell), 4.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    }
    let other_month = day.month != month.month || day.year != month.year;
    let ink = if current {
        t.on_accent
    } else if other_month {
        t.text_dim
    } else {
        t.text
    };
    p.text(cell.center(), Align2::CENTER_CENTER, day.day.to_string(), regular(12.0), ink);
}

#[cfg(test)]
#[path = "date_picker_tests.rs"]
mod date_picker_tests;

#[cfg(test)]
#[path = "date_picker_motion_tests.rs"]
mod date_picker_motion_tests;
