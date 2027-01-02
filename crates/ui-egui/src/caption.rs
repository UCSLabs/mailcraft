// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The window's caption drawn by MailCraft itself (#1851).
//!
//! On Windows the system's title bar is gone, and MailCraft's own top row is the window's title
//! bar: minimise, maximise (restore when maximised) and close at its right, the window dragged
//! by the row's empty parts and maximised or restored by a double click there, the window's menu
//! on a right click there or Alt+Space, and the window resized from a thin band inside each of its
//! edges and corners. The host makes the window without the system's caption and sets
//! [`MailApp::drawn_caption`]; it also shows the window's menu where [`MailApp::take_window_menu`]
//! says. Everywhere else (macOS, Linux, the BSDs, the browser) the system draws the caption, and
//! all that runs of this is the drag and the double click on the row's empty parts ([`drag_area`]).
//!
//! A dialog's shade covers the whole window, the row too, but the row is still the caption: over the
//! shade it is dragged and its three buttons work ([`over_shade`]), as with a caption of the system's.
//! Its other controls stay under the shade with the rest of the window.
//!
//! When maximised the window fills the work area exactly (the window layer sets it so), so the
//! row needs no inset there, and there are no resize edges: the close button reaches the
//! screen's top right corner.

use egui::viewport::ResizeDirection;
use egui::{Event, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::theme::Tokens;
use crate::{MailApp, icons};

/// How wide each of the three buttons is; they are as tall as the row.
pub(crate) const BUTTON_W: f32 = 46.0;
/// How far inside each edge of the window the pointer resizes it.
pub(crate) const EDGE: f32 = 5.0;
/// How far along an edge from a corner the pointer resizes from the corner.
pub(crate) const CORNER: f32 = 14.0;

/// One of the window's own buttons, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Button {
    Minimize,
    Maximize,
    Close,
}

/// What a point of the window is, for the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    /// An edge or a corner: a press there resizes the window.
    Edge(ResizeDirection),
    /// One of the window's own buttons.
    Button(Button),
    /// A control in the row (the quick buttons, the search box, the account, the pills).
    Control,
    /// The row's empty parts: a drag moves the window, a double click maximises or restores it.
    Drag,
    /// Below the row: the window's content.
    Content,
}

/// The title row as it was last drawn: where it is and where its controls are.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub rect: Rect,
    pub controls: Vec<Rect>,
}

impl Default for Row {
    fn default() -> Self {
        Row { rect: Rect::NOTHING, controls: Vec::new() }
    }
}

/// What the caption keeps from one frame to the next.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// The title row as last drawn.
    pub row: Row,
    /// A press on an edge, taken out of the input before the frame: the resize to start.
    pub resize: Option<ResizeDirection>,
    /// The edge under the pointer, for its cursor.
    pub hover: Option<ResizeDirection>,
    /// The window's menu, asked for at this point of the window.
    pub menu: Option<Pos2>,
}

/// The edge or corner of `window` that `p` is on, when the window can be resized from there:
/// never while it is maximised or fills the screen.
pub(crate) fn edge_at(window: Rect, p: Pos2, maximized: bool) -> Option<ResizeDirection> {
    if maximized || !window.contains(p) {
        return None;
    }
    let (left, right, top, bottom) = (p.x - window.min.x, window.max.x - p.x, p.y - window.min.y, window.max.y - p.y);
    let (on_left, on_right, on_top, on_bottom) = (left < EDGE, right < EDGE, top < EDGE, bottom < EDGE);
    if !(on_left || on_right || on_top || on_bottom) {
        return None;
    }
    let (near_left, near_right, near_top, near_bottom) = (left < CORNER, right < CORNER, top < CORNER, bottom < CORNER);
    Some(if (on_top && near_left) || (on_left && near_top) {
        ResizeDirection::NorthWest
    } else if (on_top && near_right) || (on_right && near_top) {
        ResizeDirection::NorthEast
    } else if (on_bottom && near_left) || (on_left && near_bottom) {
        ResizeDirection::SouthWest
    } else if (on_bottom && near_right) || (on_right && near_bottom) {
        ResizeDirection::SouthEast
    } else if on_top {
        ResizeDirection::North
    } else if on_bottom {
        ResizeDirection::South
    } else if on_left {
        ResizeDirection::West
    } else {
        ResizeDirection::East
    })
}

/// The three buttons at the right end of `row`, left to right, each as tall as the row.
pub(crate) fn buttons(row: Rect) -> [(Button, Rect); 3] {
    let at = |i: f32| Rect::from_min_max(pos2(row.max.x - BUTTON_W * (3.0 - i), row.min.y), pos2(row.max.x - BUTTON_W * (2.0 - i), row.max.y));
    [(Button::Minimize, at(0.0)), (Button::Maximize, at(1.0)), (Button::Close, at(2.0))]
}

/// What `p` is in a window `window` whose title row is `row`: an edge before anything else (as the
/// system's frame is outside everything), then a button, a control, the row's empty parts, and
/// last the content.
pub(crate) fn part_at(window: Rect, row: &Row, p: Pos2, maximized: bool) -> Part {
    if let Some(edge) = edge_at(window, p, maximized) {
        return Part::Edge(edge);
    }
    if !row.rect.contains(p) {
        return Part::Content;
    }
    if let Some((button, _)) = buttons(row.rect).into_iter().find(|(_, r)| r.contains(p)) {
        return Part::Button(button);
    }
    if row.controls.iter().any(|r| r.contains(p)) { Part::Control } else { Part::Drag }
}

/// What a click on `button` asks of the window, `maximized` or not: what the system's own
/// buttons do. Close is the window's close request, which asks about a message being written
/// first, or keeps MailCraft in the tray, as the system's does.
pub(crate) fn command(button: Button, maximized: bool) -> egui::ViewportCommand {
    match button {
        Button::Minimize => egui::ViewportCommand::Minimized(true),
        Button::Maximize => egui::ViewportCommand::Maximized(!maximized),
        Button::Close => egui::ViewportCommand::Close,
    }
}

/// A button's name, for its tooltip and a screen reader, and its icon.
fn named(button: Button, maximized: bool) -> (&'static str, &'static str, &'static str) {
    match button {
        Button::Minimize => (tl!("Minimize"), "windowMinimize", "captionMinimize"),
        Button::Maximize if maximized => (tl!("Restore"), "windowRestore", "captionMaximize"),
        Button::Maximize => (tl!("Maximize"), "windowMaximize", "captionMaximize"),
        Button::Close => (tl!("Close"), "windowClose", "captionClose"),
    }
}

/// The pointer shape over an edge.
pub(crate) fn cursor(edge: ResizeDirection) -> egui::CursorIcon {
    match edge {
        ResizeDirection::North | ResizeDirection::South => egui::CursorIcon::ResizeVertical,
        ResizeDirection::East | ResizeDirection::West => egui::CursorIcon::ResizeHorizontal,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => egui::CursorIcon::ResizeNwSe,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => egui::CursorIcon::ResizeNeSw,
    }
}

/// Takes the presses of the primary button on an edge of `window` out of `events`, so that nothing
/// under the edge takes them as well, and says the edge of the first: the resize to start.
pub(crate) fn take_edge_press(events: &mut Vec<Event>, window: Rect, row: &Row, maximized: bool) -> Option<ResizeDirection> {
    let mut found = None;
    events.retain(|e| match e {
        Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => match part_at(window, row, *pos, maximized) {
            Part::Edge(edge) => {
                found = found.or(Some(edge));
                false
            }
            _ => true,
        },
        _ => true,
    });
    found
}

/// Takes Alt+Space out of `events`, with the space it would type, and says whether it was pressed:
/// the window's menu, as the system's caption opens it. (Not with Ctrl, which is AltGr.)
pub(crate) fn take_alt_space(events: &mut Vec<Event>) -> bool {
    let is_alt_space = |e: &Event| matches!(e, Event::Key { key: egui::Key::Space, modifiers, .. } if modifiers.alt && !modifiers.ctrl && !modifiers.command && !modifiers.shift);
    let pressed = events.iter().any(|e| is_alt_space(e) && matches!(e, Event::Key { pressed: true, .. }));
    let held = events.iter().any(is_alt_space);
    if held {
        events.retain(|e| !is_alt_space(e) && !(pressed && matches!(e, Event::Text(t) if t == " ")));
    }
    pressed
}

/// Before the frame: the presses on the window's edges and Alt+Space are the caption's (the main
/// window only).
pub(crate) fn input(app: &mut MailApp, raw: &mut egui::RawInput) {
    if !app.drawn_caption || raw.viewport_id != egui::ViewportId::ROOT {
        return;
    }
    let info = raw.viewport();
    let maximized = info.maximized == Some(true) || info.fullscreen == Some(true);
    let Some(window) = raw.screen_rect else { return };
    if let Some(edge) = take_edge_press(&mut raw.events, window, &app.caption.row, maximized) {
        app.caption.resize = Some(edge);
    }
    if take_alt_space(&mut raw.events) {
        app.caption.menu = Some(pos2(window.min.x, app.caption.row.rect.max.y.clamp(window.min.y, window.max.y)));
    }
    let pointer = raw.events.iter().rev().find_map(|e| match e {
        Event::PointerMoved(p) => Some(Some(*p)),
        Event::PointerGone => Some(None),
        _ => None,
    });
    if let Some(at) = pointer {
        app.caption.hover = at.and_then(|p| edge_at(window, p, maximized));
    }
    if maximized {
        app.caption.hover = None;
    }
}

/// At the start of the frame: the resize a press on an edge asked for.
pub(crate) fn begin(app: &mut MailApp, ctx: &egui::Context) {
    if let Some(edge) = app.caption.resize.take() {
        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(edge));
    }
}

/// At the end of the frame: the caption over a dialog's shade, and the edge's pointer shape over
/// whatever is under it.
pub(crate) fn finish(app: &mut MailApp, ctx: &egui::Context) {
    if !app.drawn_caption {
        return;
    }
    over_shade(app, ctx);
    let bottom = app.caption.row.rect.max.y;
    ctx.data_mut(|d| d.insert_temp(bottom_key(), bottom));
    if let Some(edge) = app.caption.hover {
        ctx.set_cursor_icon(cursor(edge));
    }
}

/// Where the bottom of the drawn caption is kept, for the dialogs to stand under.
fn bottom_key() -> egui::Id {
    egui::Id::unique("caption_bottom")
}

/// How far from the middle of the main window a dialog `height` high stands, when `offset` is where
/// it would: further down when it would cover the drawn caption, as far as the window has room.
pub(crate) fn clear_of_row(ctx: &egui::Context, height: f32, offset: f32) -> f32 {
    let bottom = ctx.data(|d| d.get_temp::<f32>(bottom_key())).filter(|_| ctx.viewport_id() == egui::ViewportId::ROOT);
    let Some(bottom) = bottom else { return offset };
    let screen = ctx.content_rect();
    let middle = (screen.height() - height) / 2.0;
    offset.max((bottom - screen.min.y).min(screen.height() - height) - middle)
}

/// The room a dialog `height` high may be placed in ([`crate::dialogs::window_at`]): the window
/// without the drawn caption, or all of it when the dialog doesn't fit under that.
pub(crate) fn below_row(ctx: &egui::Context, height: f32) -> Rect {
    let mut room = ctx.content_rect();
    let bottom = ctx.data(|d| d.get_temp::<f32>(bottom_key())).filter(|_| ctx.viewport_id() == egui::ViewportId::ROOT);
    if let Some(bottom) = bottom.filter(|b| room.max.y - b >= height) {
        room.min.y = room.min.y.max(bottom);
    }
    room
}

/// Where the layer of the last shade drawn in the main window is kept, with the pass it was drawn in.
fn shade_key() -> egui::Id {
    egui::Id::unique("caption_shade")
}

/// A shade was drawn over the window, in `layer` ([`crate::dialogs::scrim`]).
pub(crate) fn shaded(ctx: &egui::Context, layer: egui::LayerId) {
    if ctx.viewport_id() == egui::ViewportId::ROOT {
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| d.insert_temp(shade_key(), (pass, layer)));
    }
}

/// While something shades the window (a dialog's shade, one of egui's modals), the caption again
/// just above the shade: the drag area over the whole row, whose own controls are out of reach, and
/// the three buttons. A dialog stands above its shade, so where one reaches into the row it is on
/// top; a modal is one layer with its shade, and the row is over it.
fn over_shade(app: &mut MailApp, ctx: &egui::Context) {
    let pass = ctx.cumulative_pass_nr();
    let shade = ctx.data(|d| d.get_temp::<(u64, egui::LayerId)>(shade_key())).filter(|(at, _)| *at == pass).map(|(_, layer)| layer);
    let Some(under) = ctx.memory(|m| m.top_modal_layer()).or(shade) else { return };
    let row = app.caption.row.rect;
    let over = egui::Area::new(egui::Id::unique("caption_over_shade")).order(under.order).fixed_pos(row.min).constrain(false).sense(Sense::hover());
    ctx.set_sublayer(under, over.layer());
    over.show(ctx, |ui| {
        ui.set_min_size(row.size());
        drag_area(app, ui, row);
        // (Not reached with Tab, which stays in the dialog.)
        show_buttons(app, ui, row, Sense::CLICK);
    });
}

/// Whether the window is maximised (or fills the screen).
fn maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized == Some(true) || i.viewport().fullscreen == Some(true))
}

/// The row's empty parts, `area`: a drag moves the window, a double click maximises or restores
/// it, and a right click opens the window's menu. Drawn before the row's controls, which are over
/// it and keep their own clicks.
pub(crate) fn drag_area(app: &mut MailApp, ui: &mut Ui, area: Rect) {
    let drag = ui.interact(area, ui.scope_id().with("title_drag"), Sense::click_and_drag());
    if drag.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if drag.double_clicked() {
        let max = maximized(ui.ctx());
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
    }
    if app.drawn_caption
        && drag.secondary_clicked()
        && let Some(at) = drag.interact_pointer_pos().or(drag.hover_pos())
    {
        app.caption.menu = Some(at);
    }
}

/// The three buttons over the right end of `row`, whose room the row's layout keeps free.
pub(crate) fn show_buttons(app: &mut MailApp, ui: &mut Ui, row: Rect, sense: Sense) {
    let t = Tokens::get(ui.ctx());
    let max = maximized(ui.ctx());
    for (button, r) in buttons(row) {
        let (label, icon, kind) = named(button, max);
        let resp = ui.interact(r, ui.scope_id().with("caption_button").with(kind), sense);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        app.hit.add(kind, 0, r);
        let down = resp.is_pointer_button_down_on();
        let (fill, ink) = match button {
            // Close turns red under the pointer, its cross in the ink that reads on it.
            Button::Close if down || resp.hovered() => {
                let red = if t.high_contrast { t.text } else { CLOSE_RED };
                let ink = if t.high_contrast { t.title_bar } else { egui::Color32::WHITE };
                (Some(if down { red.gamma_multiply(0.85) } else { red }), ink)
            }
            _ if down => (Some(t.pressed), t.icon),
            _ if resp.hovered() => (Some(t.hover), t.icon),
            _ => (None, t.icon),
        };
        if let Some(fill) = fill {
            ui.painter().rect_filled(r, 0.0, fill);
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(r.shrink(2.0), 2.0, Stroke::new(2.0, t.focus_ring), egui::StrokeKind::Inside);
        }
        icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(16.0, 16.0)), icon, ink, ink);
        if crate::widgets::tip(resp, label).clicked() {
            ui.ctx().send_viewport_cmd(command(button, max));
        }
    }
}

/// The red behind Close under the pointer: MailCraft's own light theme red, which white reads on
/// in both themes.
const CLOSE_RED: egui::Color32 = egui::Color32::from_rgb(0xD1, 0x3B, 0x3B);

/// The caption alone, for the screens without the title row (File, the opening screen): the row's
/// height and colour, MailCraft's mark, the drag area and the three buttons.
pub(crate) fn strip(app: &mut MailApp, ui: &mut Ui) {
    if !app.drawn_caption {
        return;
    }
    let t = Tokens::get(ui.ctx());
    egui::Panel::top("caption_strip")
        .exact_size(crate::chrome::TITLE_BAR)
        .show_separator_line(false)
        .frame(egui::Frame::NONE.fill(t.title_bar))
        .show(ui, |ui| {
            let row = ui.max_rect();
            drag_area(app, ui, Rect::from_min_max(row.min, pos2(row.max.x - 3.0 * BUTTON_W, row.max.y)));
            let mark = Rect::from_center_size(pos2(row.min.x + 10.0 + 11.0, row.center().y), vec2(22.0, 22.0));
            crate::chrome::paint_mark(ui, mark);
            show_buttons(app, ui, row, Sense::click());
            app.caption.row = Row { rect: row, controls: Vec::new() };
        });
}

#[cfg(test)]
#[path = "caption_tests.rs"]
mod caption_tests;
