// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Interface direction: where a window reads from the right (Arabic), rows start at the right,
//! the panes that stand at the left stand at the right, and text that begins a line begins at
//! the right.
//!
//! This is the direction of the *interface*. The direction of a message's own text follows the
//! message (`dir`, or the first strong letter), never the window's language: an English message
//! in an Arabic window reads from the left, an Arabic one in an English window from the right.
//! The reading pane lays out its content by that rule and does not use these helpers.

use egui::{Align, Color32, FontId, InnerResponse, Layout, Painter, Panel, Pos2, Rect, TextBuffer, TextEdit, Ui, vec2};

/// Whether the interface reads from the right.
pub fn rtl() -> bool {
    crate::i18n::rtl()
}

/// The side an item at the start of a line stands on.
pub fn start_align() -> Align {
    if rtl() { Align::Max } else { Align::Min }
}

/// A panel at the start of the window: the left, or the right in a right-to-left window.
pub fn start_panel(id: impl egui::AsIdSalt) -> Panel {
    if rtl() { Panel::right(id) } else { Panel::left(id) }
}

/// A panel at the end of the window: the right, or the left in a right-to-left window.
pub fn end_panel(id: impl egui::AsIdSalt) -> Panel {
    if rtl() { Panel::left(id) } else { Panel::right(id) }
}

/// A row whose items follow one another from the start: `Ui::left_to_right` or, mirrored, its opposite.
pub fn start_to_end(cross: Align) -> Layout {
    if rtl() { Layout::right_to_left(cross) } else { Layout::left_to_right(cross) }
}

/// A row whose items are put at the end of the line, the first one last: `Layout::right_to_left`
/// or, mirrored, its opposite.
pub fn end_to_start(cross: Align) -> Layout {
    if rtl() { Layout::left_to_right(cross) } else { Layout::right_to_left(cross) }
}

/// A column whose widgets stand at the start of the line.
pub fn column() -> Layout {
    Layout::top_down(start_align())
}

/// `Ui::horizontal`, from the right in a right-to-left window.
pub fn horizontal<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    if !rtl() {
        return ui.horizontal(add);
    }
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), add)
}

/// `Ui::horizontal_wrapped`, from the right in a right-to-left window.
pub fn horizontal_wrapped<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    if !rtl() {
        return ui.horizontal_wrapped(add);
    }
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center).with_main_wrap(true), add)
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
#[path = "rtl_tests.rs"]
mod rtl_tests;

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
