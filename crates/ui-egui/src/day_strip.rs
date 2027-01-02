// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The small picture of a day beside a meeting: the frame, the day's name, the hours round the
//! meeting, and where in it a time is. Propose New Time and an invitation in the reading pane each
//! put their own items on it.

use egui::{Painter, Rect, Stroke, StrokeKind, Ui, pos2};
use mailcraft_time::{Date, DateTime};

use crate::theme::{Tokens, paint_clipped, regular, semibold};

/// When `at` is, in minutes from the start of `day`: before 0 or past 24 hours for a meeting that
/// goes over midnight, and no more than a day before or two after.
pub(crate) fn minutes_from(day: Date, at: DateTime) -> i64 {
    day.days_until(at.date).clamp(-1, 2) * 24 * 60 + i64::from(at.minutes_of_day())
}

/// The picture with its frame and its hours drawn.
pub(crate) struct DayStrip {
    /// Paints inside the picture alone.
    pub painter: Painter,
    /// Where items go: beside the hours.
    pub lane: Rect,
    /// The hours shown, from `first` up to `last`.
    first: i64,
    last: i64,
    per_minute: f32,
}

impl DayStrip {
    /// Draw it in `rect`, headed `heading`, with the hours from the one before a meeting that is
    /// from `starts` to `ends` ([`minutes_from`]) to the one after it: three at least, `most` at most.
    /// `hours_w` is the least width of the column that names them: some languages need more.
    pub(crate) fn paint(ui: &Ui, rect: Rect, heading: &str, (starts, ends): (i64, i64), most: i64, hours_w: f32, t: &Tokens, twelve: bool) -> Self {
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        p.rect(rect, 4.0, t.surface, Stroke::new(1.0, t.border), StrokeKind::Inside);
        let head = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.min.y + 20.0));
        paint_clipped(&p, pos2(head.min.x + 8.0, head.center().y), head.width() - 16.0, heading, semibold(11.0), t.text_dim);
        p.line_segment([pos2(rect.min.x, head.max.y), pos2(rect.max.x, head.max.y)], Stroke::new(1.0, t.border));
        let grid = Rect::from_min_max(pos2(rect.min.x, head.max.y), rect.max);
        let first = (starts.div_euclid(60) - 1).clamp(0, 24 - most);
        let last = ((ends + 59).div_euclid(60) + 1).clamp(first + 3, first + most).min(24);
        let named = |hour: i64| {
            let label = crate::dates::time(u8::try_from(hour).unwrap_or(0), 0, twelve);
            p.layout_no_wrap(label, regular(10.0), t.text_dim)
        };
        let names: Vec<_> = (first..last).map(|hour| (hour, named(hour))).collect();
        let hours_w = names.iter().fold(hours_w, |w, (_, name)| w.max((name.size().x + 10.0).ceil()));
        let strip = DayStrip {
            painter: p,
            lane: Rect::from_min_max(pos2(grid.min.x + hours_w + 2.0, grid.min.y), pos2(grid.max.x - 3.0, grid.max.y)),
            first,
            last,
            per_minute: grid.height() / ((last - first) * 60) as f32,
        };
        let p = &strip.painter;
        for (hour, name) in names {
            let y = strip.y_of(hour * 60);
            if hour > first {
                p.line_segment([pos2(grid.min.x, y), pos2(grid.max.x, y)], Stroke::new(1.0, t.border));
            }
            p.galley(pos2(grid.min.x + hours_w - 6.0 - name.size().x, y + 2.0), name, t.text_dim);
        }
        p.line_segment([pos2(grid.min.x + hours_w, grid.min.y), pos2(grid.min.x + hours_w, grid.max.y)], Stroke::new(1.0, t.border));
        strip
    }

    /// How far down `minute` is, at the edge when it is outside the hours shown.
    fn y_of(&self, minute: i64) -> f32 {
        self.lane.min.y + (minute - self.first * 60).clamp(0, (self.last - self.first) * 60) as f32 * self.per_minute
    }

    /// Whether anything from `from` to `to` is in the hours shown.
    pub(crate) fn shows(&self, from: i64, to: i64) -> bool {
        to > self.first * 60 && from < self.last * 60 && to > from
    }

    /// The block of an item from `from` to `to`, between `left` and `right`: never too low to see.
    pub(crate) fn block(&self, from: i64, to: i64, left: f32, right: f32) -> Rect {
        let (top, bottom) = (self.y_of(from), self.y_of(to));
        Rect::from_min_max(pos2(left, top + 1.0), pos2(right, bottom.max(top + 12.0) - 1.0))
    }
}
