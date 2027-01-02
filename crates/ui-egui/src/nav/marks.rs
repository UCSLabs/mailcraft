// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Marks that move to what is chosen (the underline of the tab in view, the highlight of the
//! folder in view, the bar beside the module in front) and pages that come in when they change,
//! for the ribbon, the panes on the left, the status bar and File. They are built on
//! [`crate::motion`]'s helpers, so File › Options › Animations stops them too.
//!
//! Unlike [`crate::motion::glide`], a mark moves only when what it marks changes. While that stays
//! the same, the mark is where its row or tab is: a list that scrolls, a folder folded above the
//! one in view or a pane being resized takes it along at once. And what was out of sight for a
//! frame comes back where it ends, as the first time it is seen.

use std::fmt::Debug;
use std::hash::Hash;

use egui::{Id, Pos2, Rect, Ui};

use crate::motion;

/// What a mark keeps between frames, relative to its container: what it marks, where it set out
/// from when that last changed and where that is, where it was painted last, and in which pass.
#[derive(Clone, Copy, Debug)]
struct Mark {
    key: Id,
    from: Rect,
    to: Rect,
    last: Rect,
    pass: u64,
}

/// Where to paint the mark `id` of `key` (the tab, row or module it marks) whose place is `target`
/// now, in a container whose top left is `origin` (a scrolled list's content, a panel): when `key`
/// changes it glides there from where it was ([`motion::GLIDE`]), else it is at `target`; one
/// still on its way when its place moves goes along with it, all of the glide at once. In place
/// at once the first time, after a frame out of sight, and with animations off.
pub(crate) fn follow(ui: &Ui, id: Id, key: impl Hash + Debug, origin: Pos2, target: Rect) -> Rect {
    let key = Id::unique(key);
    let shown = motion::appear(ui, id, key, motion::GLIDE);
    let pass = ui.ctx().cumulative_pass_nr();
    let to = target.translate(-origin.to_vec2());
    let here = ui.ctx().data_mut(|d| {
        let fresh = Mark { key, from: to, to, last: to, pass };
        let mark = d.get_temp_mut_or_insert_with(id.with("marks.follow"), || fresh);
        // (Out of sight in the last frame: where it ends, as the first time.)
        if mark.pass.saturating_add(1) < pass {
            *mark = fresh;
        }
        if mark.key != key {
            mark.from = mark.last;
            mark.key = key;
        } else if mark.to != to {
            // The same one, moved: where it set out from moves as far. (A size that changes is
            // glided to: a bar in a track made narrower never starts from less than nothing.)
            mark.from = mark.from.translate(to.min - mark.to.min);
        }
        mark.to = to;
        // (Once there it stays there, whatever comes after: animations turned on, say.)
        if shown >= 1.0 || !mark.from.is_finite() {
            mark.from = to;
        }
        let here = mark.from.lerp_towards(&to, shown);
        mark.last = here;
        mark.pass = pass;
        here
    });
    here.translate(origin.to_vec2())
}

/// What a page keeps between frames: what it shows, whether that was in at once, and in which
/// pass it was shown.
#[derive(Clone, Copy, Debug)]
struct Page {
    key: Id,
    whole: bool,
    pass: u64,
}

/// As [`motion::fade_in`]: what `ui` goes on to show fades in, where it is, when `key` (what it
/// shows) changes. But what comes back after a frame out of sight (File opened again on another
/// page, the ribbon unfolded on another tab) is in at once, as the first time.
pub(crate) fn fade_in(ui: &mut Ui, id: Id, key: impl Hash + Debug) {
    let key = Id::unique(key);
    let shown = motion::appear(ui, id, key, motion::APPEAR);
    let pass = ui.ctx().cumulative_pass_nr();
    let whole = ui.ctx().data_mut(|d| {
        let page = d.get_temp_mut_or_insert_with(id.with("marks.page"), || Page { key, whole: true, pass });
        let away = page.pass.saturating_add(1) < pass;
        if page.key != key {
            page.key = key;
            page.whole = away;
        }
        // (Once in it stays in, whatever comes after: animations turned on, say.)
        page.whole |= shown >= 1.0;
        page.pass = pass;
        page.whole
    });
    if !whole && shown < 1.0 {
        ui.multiply_opacity(0.25 + 0.75 * shown);
    }
}

/// `t` of the way along a quarter turn from pointing right (0) to pointing down (1), of `p`
/// about `c` (a chevron's points as it folds and unfolds).
pub(crate) fn turned(p: Pos2, c: Pos2, t: f32) -> Pos2 {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 1.0 };
    let (sin, cos) = (t * std::f32::consts::FRAC_PI_2).sin_cos();
    let v = p - c;
    egui::pos2(c.x + v.x * cos - v.y * sin, c.y + v.x * sin + v.y * cos)
}
