// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The colour picker of the owner's own accent (#3167): a square with every shade of one hue, and
//! a bar with every hue. The colour's code is in the row beside it, not here a second time.

use egui::ecolor::HsvaGamma;
use egui::{Color32, Event, EventFilter, Key, Pos2, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use serde_json::json;

use super::run;
use crate::MailApp;
use crate::theme::{Accent, Tokens};

const WIDTH: f32 = 224.0;
const SHADES_H: f32 = 140.0;
const HUES_H: f32 = 14.0;
/// The radius of a handle, and the room around the picker that it needs at an edge.
const HANDLE: f32 = 7.0;
/// How far an arrow key goes, of the whole way.
const STEP: f32 = 0.02;

/// The picker while it is open: the colour as hue, saturation and brightness (a grey or black has
/// no hue of its own, so going there and back keeps it), and the saved colour it stands for.
#[derive(Clone, Copy)]
struct Picking {
    at: HsvaGamma,
    saved: Color32,
}

/// The picker under `dot`, the dot of the owner's own accent, to change it while it is in use.
pub(super) fn show(app: &mut MailApp, ui: &Ui, dot: &Response, t: &Tokens) {
    let popup = egui::Popup::default_response_id(dot);
    // A command can set another accent while the picker is open (the control channel, MCP),
    // which no click closes it with: close it when Custom is no longer the accent.
    if app.ui.accent != Accent::Custom && egui::Popup::is_id_open(ui.ctx(), popup) {
        egui::Popup::close_id(ui.ctx(), popup);
    }
    let id = egui::Id::unique("accent-custom-picker");
    let saved = app.ui.custom_accent_color();
    let shown = egui::Popup::from_toggle_button_response(dot)
        .align(egui::RectAlign::BOTTOM_END)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .accessible_name(tl!("Custom color"))
        .show(|ui| {
            // It follows the saved colour when that changes from outside while it is open.
            let kept = ui.data(|d| d.get_temp::<Picking>(id)).filter(|p| p.saved == saved);
            let mut at = kept.map_or_else(|| HsvaGamma::from(saved), |p| p.at);
            let mut changed = false;
            egui::Frame::new().inner_margin(HANDLE - 2.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;
                changed |= shades(ui, &mut at, t);
                changed |= hues(ui, &mut at, t);
            });
            let color = if changed { Color32::from(at) } else { saved };
            ui.data_mut(|d| d.insert_temp(id, Picking { at, saved: color }));
            if changed && color != saved {
                run(app, "ui.accent", json!({"accent": "custom", "color": crate::theme::hex_string(color)}));
            }
        });
    if shown.is_none() {
        // Closed: the next open starts from the saved colour.
        ui.data_mut(|d| d.remove::<Picking>(id));
    }
}

/// Every shade of one hue: from grey to full colour across, from black to bright upwards.
fn shades(ui: &mut Ui, at: &mut HsvaGamma, t: &Tokens) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(WIDTH, SHADES_H), Sense::click_and_drag());
    let moved = follow(ui, &resp, r);
    if let Some(p) = moved.pointer {
        (at.s, at.v) = (p.x, 1.0 - p.y);
    }
    at.s = (at.s + moved.keys.x).clamp(0.0, 1.0);
    at.v = (at.v - moved.keys.y).clamp(0.0, 1.0);
    grid(ui, r, 24, 16, |x, y| HsvaGamma { s: x, v: 1.0 - y, ..*at }.into());
    finish(ui, &resp, r, pos2(r.left() + at.s * r.width(), r.bottom() - at.v * r.height()), (*at).into(), t);
    resp.widget_info(|| egui::WidgetInfo::slider(true, f64::from(at.v) * 100.0, tl!("Shade")));
    resp.on_hover_text(tl!("Shade"));
    moved.any()
}

/// Every hue, in one bar.
fn hues(ui: &mut Ui, at: &mut HsvaGamma, t: &Tokens) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(WIDTH, HUES_H), Sense::click_and_drag());
    let moved = follow(ui, &resp, r);
    if let Some(p) = moved.pointer {
        at.h = p.x;
    }
    at.h = (at.h + moved.keys.x).clamp(0.0, 1.0);
    let hue = |h: f32| Color32::from(HsvaGamma { h, s: 1.0, v: 1.0, a: 1.0 });
    grid(ui, r, 48, 1, |x, _| hue(x));
    finish(ui, &resp, r, pos2(r.left() + at.h * r.width(), r.center().y), hue(at.h), t);
    resp.widget_info(|| egui::WidgetInfo::slider(true, f64::from(at.h) * 360.0, tl!("Hue")));
    resp.on_hover_text(tl!("Hue"));
    moved.any()
}

/// Where the pointer put a handle, as parts of the way across and down, and how far keys moved it.
struct Moved {
    pointer: Option<egui::Vec2>,
    keys: egui::Vec2,
}

impl Moved {
    fn any(&self) -> bool {
        self.pointer.is_some() || self.keys != egui::Vec2::ZERO
    }
}

fn follow(ui: &Ui, resp: &Response, r: Rect) -> Moved {
    let pressed = resp.is_pointer_button_down_on() || resp.clicked();
    let pointer = resp.interact_pointer_pos().filter(|_| pressed).map(|p| ((p - r.min) / r.size()).clamp(egui::Vec2::ZERO, egui::Vec2::splat(1.0)));
    let mut keys = egui::Vec2::ZERO;
    if resp.has_focus() {
        let arrows = EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, arrows));
        ui.input(|i| {
            for event in &i.events {
                keys += match event {
                    Event::Key { key: Key::ArrowLeft, pressed: true, .. } => vec2(-STEP, 0.0),
                    Event::Key { key: Key::ArrowRight, pressed: true, .. } => vec2(STEP, 0.0),
                    Event::Key { key: Key::ArrowUp, pressed: true, .. } => vec2(0.0, -STEP),
                    Event::Key { key: Key::ArrowDown, pressed: true, .. } => vec2(0.0, STEP),
                    _ => egui::Vec2::ZERO,
                };
            }
        });
    }
    Moved { pointer, keys }
}

/// `r` filled by `color`, told how far across and down each of its points is.
fn grid(ui: &Ui, r: Rect, across: u32, down: u32, color: impl Fn(f32, f32) -> Color32) {
    let mut mesh = egui::epaint::Mesh::default();
    for j in 0..=down {
        for i in 0..=across {
            let (x, y) = (i as f32 / across as f32, j as f32 / down as f32);
            mesh.colored_vertex(r.min + vec2(x, y) * r.size(), color(x, y));
            if i > 0 && j > 0 {
                let at = j * (across + 1) + i;
                let above = at - across - 1;
                mesh.add_triangle(above - 1, above, at);
                mesh.add_triangle(above - 1, at, at - 1);
            }
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// The edge of `r`, the handle at `at`, and the ring of the one the keyboard is on.
fn finish(ui: &Ui, resp: &Response, r: Rect, at: Pos2, color: Color32, t: &Tokens) {
    let p = ui.painter();
    p.rect_stroke(r, 0.0, Stroke::new(1.0, t.border), egui::StrokeKind::Outside);
    p.circle(at, HANDLE, color, Stroke::new(2.0, Color32::WHITE));
    p.circle_stroke(at, HANDLE + 1.5, Stroke::new(1.0, Color32::from_black_alpha(140)));
    if resp.has_focus() {
        p.circle_stroke(at, HANDLE + 3.5, Stroke::new(2.0, t.focus_ring));
    }
}
