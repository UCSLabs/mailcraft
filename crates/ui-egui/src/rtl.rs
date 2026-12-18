// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Right-to-left layout (#1683, #1563). One place that mirrors a row (icon, text, controls) when the
//! window's language reads from the right (Hebrew, Arabic); left-to-right layout is egui's own, unchanged.
//! Every right-to-left check in this crate asks [`is_rtl`], never a language code.
//!
//! This is the direction of the *interface*. The direction of a message's own text follows the
//! message (`dir`, or the first strong letter), never the window's language.

use egui::{Align, Color32, FontId, InnerResponse, Layout, Painter, Panel, Pos2, Rect, TextBuffer, TextEdit, Ui};

/// Whether the window's language is written from right to left.
pub fn is_rtl() -> bool {
    crate::i18n::current().is_rtl()
}

/// The layout of a row's cells: left to right, or right to left, tops aligned.
pub fn row_layout() -> Layout {
    if is_rtl() { Layout::right_to_left(Align::Min) } else { Layout::left_to_right(Align::Min) }
}

/// The layout of a column's lines: starting at the left, or at the right edge.
pub fn column_layout() -> Layout {
    if is_rtl() { Layout::top_down(Align::Max) } else { Layout::top_down(Align::Min) }
}

/// A row whose first cell is at the reading edge (right in Hebrew, left otherwise), like
/// `ui.horizontal_top`.
pub fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    if is_rtl() { in_row(ui, row_layout(), add) } else { ui.horizontal_top(add) }
}

/// A column whose lines start at the reading edge, like `ui.vertical`.
pub fn column<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    if is_rtl() { ui.with_layout(column_layout(), add) } else { ui.vertical(add) }
}

/// The layout of a row of buttons (over a finite width: egui can't lay a right-to-left one over an infinite one) that ends at the trailing edge (right; left in Hebrew), the
/// first added nearest that edge.
pub fn trailing_layout(cross: Align) -> Layout {
    if is_rtl() { Layout::left_to_right(cross) } else { Layout::right_to_left(cross) }
}

/// The layout of cells from the leading edge (left; right in Hebrew), the first added nearest it.
pub fn leading_layout(cross: Align) -> Layout {
    if is_rtl() { Layout::right_to_left(cross) } else { Layout::left_to_right(cross) }
}

/// Lays out `add` with its lines starting at the reading edge: the right edge in Hebrew, and
/// nothing changes in English.
pub fn body<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    if is_rtl() { ui.with_layout(column_layout(), add).inner } else { add(ui) }
}

/// A line of cells centred on its middle, first cell at the reading edge, like `ui.horizontal`.
pub fn line<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    if is_rtl() { in_row(ui, Layout::right_to_left(Align::Center), add) } else { ui.horizontal(add) }
}

/// `ui.horizontal_centered` mirrored: a row over the whole height left, its cells centred.
pub fn centered<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    if is_rtl() {
        ui.allocate_ui_with_layout(finite(ui.available_size()), Layout::right_to_left(Align::Center), add)
    } else {
        ui.horizontal_centered(add)
    }
}

/// A line that wraps, like `ui.horizontal_wrapped`.
pub fn line_wrapped<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    if is_rtl() { in_row(ui, Layout::right_to_left(Align::Center).with_main_wrap(true), add) } else { ui.horizontal_wrapped(add) }
}

/// `add` in `layout` over the width left and one line's height, growing with what is in it: what
/// `ui.horizontal` does, so a centred row doesn't take (and centre in) all the height that is left.
fn in_row<R>(ui: &mut Ui, layout: Layout, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let wide = finite(ui.available_size_before_wrap()).x;
    ui.allocate_ui_with_layout(egui::vec2(wide, ui.spacing().interact_size.y), layout, add)
}

/// `size` with a side that isn't a finite, non-negative number (a horizontal scroll area's width is
/// infinite) as nothing: egui panics on a NaN rectangle in a right-to-left layout, and the row grows
/// with what is in it anyway.
fn finite(size: egui::Vec2) -> egui::Vec2 {
    let side = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
    egui::vec2(side(size.x), side(size.y))
}

/// The x that is `inset` in from `rect`'s reading edge: from the left, or from the right in Hebrew.
pub fn x_at(rect: egui::Rect, inset: f32) -> f32 {
    if is_rtl() { rect.max.x - inset } else { rect.min.x + inset }
}

/// The anchor for text whose reading edge is at the point given to the painter.
pub fn anchor() -> egui::Align2 {
    if is_rtl() { egui::Align2::RIGHT_CENTER } else { egui::Align2::LEFT_CENTER }
}

/// Text anchor for text painted at `rect`'s reading edge: left in English, right in Hebrew.
pub fn start_anchor(rect: egui::Rect) -> (egui::Pos2, egui::Align2) {
    if is_rtl() { (rect.right_center(), egui::Align2::RIGHT_CENTER) } else { (rect.left_center(), egui::Align2::LEFT_CENTER) }
}

// Helpers first written for Arabic (#1563); they ask the same [`is_rtl`].

/// Whether the interface reads from the right (the same as [`is_rtl`]).
pub fn rtl() -> bool {
    is_rtl()
}

/// The side an item at the start of a line stands on.
pub fn start_align() -> Align {
    if is_rtl() { Align::Max } else { Align::Min }
}

/// A panel at the start of the window: the left, or the right in a right-to-left window.
pub fn start_panel(id: impl egui::AsIdSalt) -> Panel {
    if is_rtl() { Panel::right(id) } else { Panel::left(id) }
}

/// A panel at the end of the window: the right, or the left in a right-to-left window.
pub fn end_panel(id: impl egui::AsIdSalt) -> Panel {
    if is_rtl() { Panel::left(id) } else { Panel::right(id) }
}

/// A row whose items follow one another from the start (the same as [`leading_layout`]).
pub fn start_to_end(cross: Align) -> Layout {
    leading_layout(cross)
}

/// A row whose items are put at the end of the line, the first one last (the same as [`trailing_layout`]).
pub fn end_to_start(cross: Align) -> Layout {
    trailing_layout(cross)
}

/// A column whose widgets stand at the start of the line (the same as [`column_layout`]).
pub fn start_column() -> Layout {
    column_layout()
}

/// `Ui::horizontal`, from the right in a right-to-left window (the same as [`line`]).
pub fn horizontal<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    line(ui, add)
}

/// `Ui::horizontal_wrapped`, from the right in a right-to-left window (the same as [`line_wrapped`]).
pub fn horizontal_wrapped<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    line_wrapped(ui, add)
}

/// A one-line text box whose text starts at the start of the line; the caret and the selection
/// follow the text as they do in any left-to-right box.
pub fn singleline(text: &mut dyn TextBuffer) -> TextEdit<'_> {
    TextEdit::singleline(text).align(egui::Align2([start_align(), Align::Center]))
}

/// A text box of several lines whose text starts at the start of the line.
pub fn multiline(text: &mut dyn TextBuffer) -> TextEdit<'_> {
    TextEdit::multiline(text).align(egui::Align2([start_align(), Align::Min]))
}

#[cfg(test)]
#[path = "rtl_arabic_tests.rs"]
mod rtl_arabic_tests;
/// A hand-painted row laid out from the left, reflected about the middle of its region in a
/// right-to-left window: what stands at the left stands at the right, and a line of text starts
/// at the right edge of the room it is given. The row is worked out as it is for a window that
/// reads from the left, and every position goes through here as it is drawn and hit-tested.
#[derive(Clone, Copy, Debug)]
pub struct Flip {
    on: bool,
    sum: f32,
}

impl Flip {
    /// The reflection about the middle of `region`; none in a window that reads from the left.
    pub fn new(region: Rect) -> Self {
        Self { on: rtl(), sum: region.min.x + region.max.x }
    }

    /// Whether the row is reflected.
    pub fn on(self) -> bool {
        self.on
    }

    /// Where the left-to-right `x` stands.
    pub fn x(self, x: f32) -> f32 {
        if self.on { self.sum - x } else { x }
    }

    /// Where the left-to-right point stands.
    pub fn pos(self, p: Pos2) -> Pos2 {
        Pos2::new(self.x(p.x), p.y)
    }

    /// Where the left-to-right rectangle stands.
    pub fn rect(self, r: Rect) -> Rect {
        if self.on { Rect::from_min_max(Pos2::new(self.x(r.max.x), r.min.y), Pos2::new(self.x(r.min.x), r.max.y)) } else { r }
    }

    /// One line of text cut to `width` with an ellipsis, starting at the left-to-right `pos` and
    /// running toward the end of the line: from the left, or from the right in a reflected row.
    /// Returns the width used.
    pub fn clipped(self, p: &Painter, pos: Pos2, width: f32, text: &str, font: FontId, color: Color32) -> f32 {
        if !self.on {
            return crate::theme::paint_clipped(p, pos, width, text, font, color);
        }
        if width <= 4.0 || text.is_empty() {
            return 0.0;
        }
        let mut job = egui::text::LayoutJob::single_section(text.to_string(), egui::text::TextFormat { font_id: font, color, ..Default::default() });
        job.wrap = egui::text::TextWrapping { max_width: width, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        let galley = p.layout_job(job);
        let size = galley.size();
        p.galley(Pos2::new(self.x(pos.x) - size.x, pos.y - size.y / 2.0), galley, color);
        size.x
    }

    /// One line of text that ends at the left-to-right `pos` (vertically centred on it): at the
    /// left of its place in a reflected row. Returns the width used.
    pub fn text_ending_at(self, p: &Painter, pos: Pos2, text: &str, font: FontId, color: Color32) -> f32 {
        let anchor = if self.on { egui::Align2::LEFT_CENTER } else { egui::Align2::RIGHT_CENTER };
        p.text(self.pos(pos), anchor, text, font, color).width()
    }
}
