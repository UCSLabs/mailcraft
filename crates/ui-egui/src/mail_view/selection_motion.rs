// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The message list's selection as it changes (#1183): stepped to the next row or the one
//! before, its card glides there; picked anywhere else, it comes in on the new row while the row
//! it left lets it go. Worked out once for the whole list from the row the focus is on, so the
//! rows themselves keep nothing for it, and in the list's own coordinates, so that scrolling
//! never leaves it behind. Only what is painted moves: every row is clicked where it is.

use egui::Ui;
use mailcraft_model::Id;

/// What is selected, as far as the card's moves go: the folder listed, and the row the focus is
/// on (its message and which of that message's rows).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    folder: Id,
    row: Option<(Id, u16)>,
}

/// What the list keeps from one frame to the next.
#[derive(Clone, Copy, Debug)]
struct Kept {
    key: Key,
    /// Whether the row with the focus was drawn selected, with nothing else selected.
    selected: bool,
    single: bool,
    /// Where its card was last drawn, from the top of the list's rows.
    shown: f32,
    /// The row the selection left at its last change, whether that row was drawn selected, and
    /// where a glide from it started (none when the card doesn't glide).
    left: Option<(Option<(Id, u16)>, bool, Option<f32>)>,
}

/// How the selection's card is drawn in this frame.
#[derive(Clone, Copy, Debug)]
pub(super) struct Moving {
    /// The row it comes to.
    to: Option<(Id, u16)>,
    /// The row it leaves, while that lets its card go.
    from: Option<(Id, u16)>,
    /// How far it has come (0 → 1, eased); 1 once it is in.
    t: f32,
    /// While it glides to the next row or the one before: its card's top, as that row's top is
    /// given ([`Moving::at`] makes it the screen's).
    glide: Option<f32>,
}

impl Default for Moving {
    fn default() -> Self {
        Moving { to: None, from: None, t: 1.0, glide: None }
    }
}

impl Moving {
    /// The selection in `folder` with the focus on `focus`, whose row starts `top` below the top
    /// of the list's rows; `selected`: that row is drawn selected; `single`: nothing else is
    /// selected. The first time the list is seen nothing moves.
    pub(super) fn of(ui: &Ui, folder: Id, focus: Option<((Id, u16), f32)>, selected: bool, single: bool, row_h: f32) -> Moving {
        let id = ui.scope_id().with("message_list_selection");
        let key = Key { folder, row: focus.map(|(row, _)| row) };
        let top = focus.map_or(0.0, |(_, top)| top);
        // (The change is seen here and by `appear` in the same frame: they keep the same key.)
        let t = crate::motion::appear(ui, id, key, crate::motion::GLIDE);
        ui.ctx().data_mut(|d| {
            let kept = d.get_temp_mut_or_insert_with(id, || Kept { key, selected, single, shown: top, left: None });
            if kept.key != key {
                // To the row next to it, in the same list, one message selected before and after,
                // and no heading in between: it glides from where it was last drawn.
                let next = (top - kept.shown).abs() <= row_h + 0.5;
                let glides = kept.key.folder == folder
                    && kept.key.row.is_some()
                    && key.row.is_some()
                    && kept.selected
                    && selected
                    && kept.single
                    && single
                    && next;
                kept.left = Some((kept.key.row, kept.selected, glides.then_some(kept.shown)));
                kept.key = key;
            }
            (kept.selected, kept.single) = (selected, single);
            let moving = match kept.left.filter(|_| t < 1.0) {
                Some((row, was_selected, from)) => Moving {
                    to: key.row,
                    from: row.filter(|_| was_selected),
                    t,
                    glide: from.map(|from| from + (top - from) * t).filter(|y| y.is_finite()),
                },
                None => Moving::default(),
            };
            kept.shown = moving.glide.unwrap_or(top);
            moving
        })
    }

    /// The same, with the card's top where the screen has it: the list's rows start at `origin`.
    pub(super) fn at(self, origin: f32) -> Moving {
        Moving { glide: self.glide.map(|y| y + origin), ..self }
    }

    /// How strongly the card of `row` is drawn in its own place: 1 while it is selected and nothing
    /// moves, coming in on the row the selection came to, going on the row it left, and nothing
    /// while the card glides (the glide draws it, [`Moving::gliding`]).
    pub(super) fn own(&self, row: (Id, u16), selected: bool) -> f32 {
        if self.t >= 1.0 {
            return if selected { 1.0 } else { 0.0 };
        }
        if self.glide.is_some() {
            return if selected && Some(row) != self.to { 1.0 } else { 0.0 };
        }
        match (selected, Some(row) == self.to, Some(row) == self.from) {
            (true, true, _) => self.t,
            (true, false, _) => 1.0,
            (false, _, true) => 1.0 - self.t,
            (false, _, false) => 0.0,
        }
    }

    /// While the card glides: its top on the screen (once [`Moving::at`] put it there).
    pub(super) fn gliding(&self) -> Option<f32> {
        self.glide.filter(|_| self.t < 1.0)
    }
}

/// What [`marker`] keeps: what was chosen, where its mark was last drawn (from the origin it
/// was given), and where a glide started.
#[derive(Clone, Copy, Debug)]
struct Mark {
    key: u64,
    shown: Option<egui::Rect>,
    from: Option<egui::Rect>,
}

/// The mark of what is chosen (a tab's underline, the highlighted suggestion) at `target`, and how
/// strongly it is drawn: when `key` (what is chosen) changes, it glides from where it was drawn
/// to the new place, comes in there when nothing was chosen, and goes where it was when nothing
/// is any more. Otherwise it is exactly at `target`, so that a layout that changes under it (a
/// splitter dragged) never leaves it behind; and it is kept from `origin` (the top left of
/// what it is drawn in), so that what moves with its pane moves with it. The first time `id` is
/// seen, and with animations off, it is where it ends at once.
pub(crate) fn marker(
    ui: &Ui,
    id: egui::Id,
    key: impl std::hash::Hash + std::fmt::Debug,
    origin: egui::Pos2,
    target: Option<egui::Rect>,
) -> Option<(egui::Rect, f32)> {
    let hashed = egui::Id::unique(&key).value();
    let target = target.map(|r| r.translate(-origin.to_vec2()));
    // (The change is seen here and by `appear` in the same frame: they keep the same key.)
    let t = crate::motion::appear(ui, id, key, crate::motion::GLIDE);
    let drawn = ui.ctx().data_mut(|d| {
        let mark = d.get_temp_mut_or_insert_with(id.with("marker"), || Mark { key: hashed, shown: target, from: None });
        if mark.key != hashed {
            (mark.key, mark.from) = (hashed, mark.shown);
        }
        let drawn = match (mark.from.filter(|_| t < 1.0), target) {
            (Some(from), Some(to)) => Some((lerp_rect(from, to, t), 1.0)),
            (None, Some(to)) => Some((to, t)),
            (Some(from), None) => Some((from, 1.0 - t)),
            (None, None) => None,
        };
        // (A mark going away is no place for the next one to glide from: that one comes in.)
        mark.shown = target.and(drawn.map(|(r, _)| r));
        drawn
    });
    drawn.map(|(r, strength)| (r.translate(origin.to_vec2()), strength))
}

/// `from` moved `t` (0 → 1) of the way to `to`, each edge; `to` when something isn't a number.
fn lerp_rect(from: egui::Rect, to: egui::Rect, t: f32) -> egui::Rect {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 1.0 };
    let at = |a: f32, b: f32| a + (b - a) * t;
    let r = egui::Rect::from_min_max(
        egui::pos2(at(from.min.x, to.min.x), at(from.min.y, to.min.y)),
        egui::pos2(at(from.max.x, to.max.x), at(from.max.y, to.max.y)),
    );
    if r.min.is_finite() && r.max.is_finite() { r } else { to }
}
