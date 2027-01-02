// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options › Appearance: colours, messages in the dark theme, size and movement.

use egui::{Color32, Rect, Sense, Stroke, Ui, vec2};
use serde_json::json;

use super::{BASE, Kind, Row, Section, Setting, choice, run};
use crate::MailApp;
use crate::theme::{Accent, Tokens};

const PAGE: Setting = Setting { page: Section::Appearance, ..BASE };
const COLOURS: Setting = Setting { group: tl_later!("Colours"), ..PAGE };
const MESSAGES: Setting = Setting { group: tl_later!("Messages in the dark theme"), ..PAGE };
const SIZE: Setting = Setting { group: tl_later!("Size and movement"), ..PAGE };

pub(super) static SETTINGS: &[Setting] = &[
    Setting {
        label: tl_later!("Interface theme"),
        words: tl_later!("dark mode, night mode, light, color"),
        kind: Kind::Pick {
            choices: |app| {
                let now = app.ui.theme;
                crate::theme::Appearance::ALL.into_iter().map(|a| choice(tl!(a.label()), a.code(), a == now)).collect()
            },
            set: |app, value| run(app, "ui.theme", json!({"value": value})),
            few: true,
        },
        ..COLOURS
    },
    Setting { label: tl_later!("Accent"), words: tl_later!("color, blue, teal, violet, graphite, custom, hex"), kind: Kind::Own(accent), ..COLOURS },
    // The greys of the dark theme (#1384): neutral, or tinted blue as before #1242.
    Setting {
        label: tl_later!("Dark theme"),
        words: tl_later!("night mode, gray, color"),
        tip: tl_later!("The greys of the dark theme"),
        hit: "optionDarkStyle",
        kind: Kind::Pick {
            choices: |app| {
                let now = app.ui.dark_style;
                crate::theme::DarkStyle::ALL.into_iter().map(|s| choice(tl!(s.label()), s.code(), s == now)).collect()
            },
            set: |app, value| run(app, "ui.darkStyle", json!({"value": value})),
            few: true,
        },
        ..COLOURS
    },
    Setting {
        label: tl_later!("High contrast"),
        words: tl_later!("accessibility, bold, readable"),
        tip: tl_later!("Stronger text and edges"),
        kind: Kind::Switch { on: |app| app.ui.high_contrast, set: |app, on| run(app, "ui.highContrast", json!({"on": on})) },
        ..COLOURS
    },
    Setting {
        label: tl_later!("Show messages on a light background"),
        words: tl_later!("white page, night mode, reading"),
        tip: tl_later!("A white page, with the colours the sender chose"),
        kind: Kind::Switch { on: |app| app.ui.light_messages, set: |app, on| run(app, "ui.lightMessages", json!({"value": on})) },
        ..MESSAGES
    },
    Setting {
        label: tl_later!("Write messages on a light background"),
        words: tl_later!("white page, night mode, compose"),
        tip: tl_later!("What is sent doesn't change"),
        kind: Kind::Switch { on: |app| app.ui.light_compose, set: |app, on| run(app, "ui.lightCompose", json!({"value": on})) },
        ..MESSAGES
    },
    Setting {
        label: tl_later!("Interface size"),
        words: tl_later!("zoom, scale, font size, bigger text, percent"),
        kind: Kind::Pick {
            choices: |app| {
                let now = app.ui.interface_size.percent();
                let mut all: Vec<u32> = crate::theme::InterfaceSize::PRESETS.into_iter().map(u32::from).collect();
                // (Any percentage can be set by a script.)
                if !all.contains(&u32::from(now)) {
                    all.push(u32::from(now));
                    all.sort_unstable();
                }
                all.into_iter().map(|p| choice(format!("{p}%"), p, p == u32::from(now))).collect()
            },
            set: |app, value| run(app, "ui.interfaceSize", json!({"value": value})),
            few: false,
        },
        ..SIZE
    },
    Setting {
        label: tl_later!("Animations"),
        words: tl_later!("motion, movement, effects"),
        tip: tl_later!("Where the system's setting can't be read, animations play"),
        hit: "optionAnimations",
        kind: Kind::Pick {
            choices: |app| {
                let now = app.ui.animations;
                crate::motion::Motion::ALL.into_iter().map(|m| choice(tl!(m.label()), m.code(), m == now)).collect()
            },
            set: |app, value| run(app, "ui.animations", json!({"value": value})),
            few: false,
        },
        ..SIZE
    },
];

/// The diameter of an accent's dot.
const DOT: f32 = 23.0;
/// How wide the field of the owner's own accent is.
const HEX_W: f32 = 78.0;
/// The room it has on top of the dots' own, for the ring around the last of them.
const HEX_GAP: f32 = 5.0;

/// The accent choices: five dots, four of a named colour and one of the owner's own, which has
/// every hue around it and opens a picker under it. The one in use has a ring around it, each is
/// reachable and pressable from the keyboard, and the owner's own has its code beside it.
fn accent(app: &mut MailApp, ui: &mut Ui, row: &Row<'_>) {
    let t = row.t;
    let own = app.ui.accent == Accent::Custom;
    let dots = (DOT + 7.0) * Accent::ALL.len() as f32;
    let width = 3.0 + if own { dots + HEX_GAP + HEX_W } else { dots - 7.0 };
    // (Laid out from its start, whichever end of the row it is at.)
    let layout = crate::rtl::leading_layout(egui::Align::Center).with_main_wrap(width > ui.available_width());
    ui.allocate_ui_with_layout(vec2(width.min(ui.available_width()), 30.0), layout, |ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        ui.add_space(3.0);
        for (i, a) in Accent::ALL.into_iter().enumerate() {
            dot(app, ui, i, a, t);
        }
        if own {
            ui.add_space(HEX_GAP);
            hex_field(app, ui, t);
        }
    });
}

fn dot(app: &mut MailApp, ui: &mut Ui, i: usize, a: Accent, t: &Tokens) {
    let name = match a {
        Accent::Blue => tl!("Blue"),
        Accent::Teal => tl!("Teal"),
        Accent::Violet => tl!("Violet"),
        Accent::Graphite => tl!("Graphite"),
        Accent::Custom => tl!("Custom color"),
    };
    let on = a == app.ui.accent;
    // The dot of a custom colour shows the colour itself, not the shade the theme fits it to.
    let color = if a == Accent::Custom { app.ui.custom_accent_color() } else { a.ink(t.dark, app.ui.high_contrast, app.ui.custom_accent).accent };
    let (r, resp) = ui.allocate_exact_size(vec2(DOT, DOT), Sense::click());
    app.hit.add("optionAccent", i as u64, r);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
    let (c, radius) = (r.center(), DOT / 2.0);
    if a == Accent::Custom {
        wheel(ui, c, radius, t.panel);
        ui.painter().circle_filled(c, radius - 3.0, t.panel);
        ui.painter().circle_filled(c, radius - 5.0, color);
    } else {
        ui.painter().circle_filled(c, radius, color);
    }
    if on {
        ui.painter().circle_stroke(c, radius + 2.75, Stroke::new(1.75, t.text));
    } else if resp.hovered() {
        ui.painter().circle_stroke(c, radius + 2.5, Stroke::new(1.0, t.text_dim));
    }
    if resp.has_focus() {
        let around = Rect::from_center_size(c, vec2(DOT + 9.0, DOT + 9.0));
        ui.painter().rect_stroke(around, 4.0, Stroke::new(2.0, t.focus_ring), egui::StrokeKind::Inside);
    }
    let resp = resp.on_hover_text(name);
    if resp.clicked() {
        run(app, "ui.accent", json!({"accent": a.code()}));
    }
    if a == Accent::Custom {
        super::accent_picker::show(app, ui, &resp, t);
    }
}

/// Every hue in a disc around `c`, its edge smoothed against `behind`.
fn wheel(ui: &Ui, c: egui::Pos2, radius: f32, behind: Color32) {
    const STEPS: u32 = 72;
    let mut disc = egui::epaint::Mesh::default();
    for i in 0..=STEPS {
        let turn = i as f32 / STEPS as f32;
        let (sin, cos) = ((turn - 0.25) * std::f32::consts::TAU).sin_cos();
        let hue = crate::theme::wheel(turn);
        disc.colored_vertex(c, hue);
        disc.colored_vertex(c + radius * vec2(cos, sin), hue);
        if i > 0 {
            let at = 2 * i;
            disc.add_triangle(at - 2, at - 1, at + 1);
        }
    }
    ui.painter().add(egui::Shape::mesh(disc));
    ui.painter().circle_stroke(c, radius, Stroke::new(1.0, behind));
}

/// The code of the owner's own accent, beside its dot: to read, and to type or paste another over.
/// What is typed is applied once it is a colour, and forgotten when the field is left.
fn hex_field(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let id = egui::Id::unique("accent-custom-code");
    let typing = ui.memory(|m| m.has_focus(id));
    let saved = crate::theme::hex_string(app.ui.custom_accent_color());
    let kept = ui.data(|d| d.get_temp::<String>(id)).filter(|_| typing);
    let mut text = kept.unwrap_or(saved);
    let edit = egui::TextEdit::singleline(&mut text).id(id).desired_width(HEX_W).char_limit(16).hint_text("#RRGGBB").text_color(t.text);
    let resp = ui.add(edit);
    let now = text.clone();
    resp.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, true, tl!("Custom color as hex"));
        info.current_text_value = Some(now.clone());
        info
    });
    let changed = resp.changed();
    crate::text_menu::field(resp.on_hover_text(tl!("Custom color as hex")));
    if changed && let Some(c) = crate::theme::parse_hex_color(&text) {
        run(app, "ui.accent", json!({"accent": "custom", "color": crate::theme::hex_string(c)}));
    }
    ui.data_mut(|d| d.insert_temp(id, text));
}
