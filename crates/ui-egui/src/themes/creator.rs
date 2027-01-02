// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Create Theme (#1203): a name, light or dark, five colours and a picture of what they make.
//!
//! What is made goes through the reader of theme files like one from a stranger, before the button
//! can be pressed: what the reader would refuse is said here, while it can still be put right.

use egui::{Color32, Sense, Stroke, Ui, pos2, vec2};
use mailcraft_model::theme_file::{Refused, ThemeFile};
use serde_json::{Value, json};

use super::{built_in, why};
use crate::MailApp;
use crate::theme::{Themed, Tokens, hex_string, parse_hex_color, regular};

/// The colours asked for, by their names in a theme file.
const KEYS: [&str; 5] = ["window", "panel", "surface", "ribbon", "accent"];
const LIGHT: [Color32; 5] = [
    Color32::from_rgb(0xEC, 0xEF, 0xF3),
    Color32::from_rgb(0xF4, 0xF6, 0xF8),
    Color32::from_rgb(0xFF, 0xFF, 0xFF),
    Color32::from_rgb(0xFA, 0xFB, 0xFC),
    Color32::from_rgb(0x1F, 0x5F, 0x99),
];
const DARK: [Color32; 5] = [
    Color32::from_rgb(0x26, 0x2B, 0x33),
    Color32::from_rgb(0x2C, 0x32, 0x3B),
    Color32::from_rgb(0x33, 0x3A, 0x45),
    Color32::from_rgb(0x3B, 0x43, 0x50),
    Color32::from_rgb(0x7F, 0xB4, 0xE6),
];

/// One colour, and its hex field as it was typed: a half-typed code stays as it is.
#[derive(Clone, Debug)]
struct Choice {
    color: Color32,
    text: String,
}

impl Choice {
    fn new(color: Color32) -> Choice {
        Choice { color, text: hex_string(color) }
    }
}

/// The theme being made. Light and dark have colours of their own: a light theme's backgrounds
/// are refused in a dark one, and the other way round.
#[derive(Clone, Debug)]
struct Draft {
    name: String,
    dark: bool,
    light_colors: [Choice; 5],
    dark_colors: [Choice; 5],
    /// The colour the picker changes.
    picking: usize,
    /// Why the theme wasn't added, when it was asked for.
    refused: Option<String>,
}

impl Default for Draft {
    fn default() -> Self {
        Draft { name: String::new(), dark: true, light_colors: LIGHT.map(Choice::new), dark_colors: DARK.map(Choice::new), picking: 0, refused: None }
    }
}

impl Draft {
    fn colors(&self) -> &[Choice; 5] {
        if self.dark { &self.dark_colors } else { &self.light_colors }
    }

    fn colors_mut(&mut self) -> &mut [Choice; 5] {
        if self.dark { &mut self.dark_colors } else { &mut self.light_colors }
    }

    /// The theme as a file has it, under `name`.
    fn value(&self, name: &str) -> Value {
        let colors: serde_json::Map<String, Value> =
            KEYS.into_iter().zip(self.colors()).map(|(key, choice)| (key.to_string(), hex_string(choice.color).into())).collect();
        json!({"mailcraftTheme": 1, "name": name, "base": if self.dark { "dark" } else { "light" }, "colors": colors})
    }
}

/// The colours' names in the window, and what each is for.
fn labels() -> [(&'static str, &'static str); 5] {
    [
        (tl!("Window"), tl!("The space between panes, module bar and status bar.")),
        (tl!("Panel"), tl!("The folder pane.")),
        (tl!("Surface"), tl!("The message list, reading pane and calendar.")),
        (tl!("Ribbon"), tl!("The ribbon and menus.")),
        (tl!("Accent"), tl!("Selections, unread items, links and the main highlight color.")),
    ]
}

/// Why the colours can't be used, by the names they have in the window.
fn colors_refused(draft: &Draft, read: &Result<ThemeFile, Refused>) -> Option<String> {
    let label = |key: &str| KEYS.into_iter().zip(labels()).find(|(k, _)| *k == key).map_or("", |(_, (label, _))| label);
    if let Some((key, _)) = KEYS.into_iter().zip(draft.colors()).find(|(_, c)| parse_hex_color(&c.text).is_none()) {
        return Some(why(Refused::Color(label(key))));
    }
    match read {
        Err(Refused::Background(key)) => Some(why(Refused::Background(label(key)))),
        Err(other) => Some(why(*other)),
        Ok(_) => None,
    }
}

/// The popup under `button`.
pub(super) fn show(app: &mut MailApp, ui: &mut Ui, button: &egui::Response) {
    let popup_id = egui::Popup::default_response_id(button);
    let draft_id = ui.scope_id().with("theme-creator-draft");
    egui::Popup::from_toggle_button_response(button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .accessible_name(tl!("Create Theme"))
        .show(|ui| {
            ui.set_width(410.0);
            let mut draft = ui.ctx().data_mut(|d| d.get_temp::<Draft>(draft_id).unwrap_or_default());
            // In a low window what doesn't fit is scrolled to. (Up to there the popup grows with a
            // reason that appears, rather than let the button slip out of sight under it.)
            let room = (ui.ctx().content_rect().height() - 40.0).max(120.0);
            let made = egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| form(app, ui, &mut draft)).inner;
            if made {
                ui.ctx().data_mut(|d| d.remove::<Draft>(draft_id));
                egui::Popup::close_id(ui.ctx(), popup_id);
            } else {
                ui.ctx().data_mut(|d| d.insert_temp(draft_id, draft));
            }
        });
}

/// The form; whether the theme was made.
fn form(app: &mut MailApp, ui: &mut Ui, draft: &mut Draft) -> bool {
    let t = Tokens::get(ui.ctx());
    let before = (draft.name.clone(), draft.dark);
    ui.horizontal(|ui| {
        let label = ui.label(tl!("Name"));
        ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(180.0)).labelled_by(label.id);
    });
    ui.horizontal(|ui| {
        ui.label(tl!("Base"));
        ui.radio_value(&mut draft.dark, false, tl!("Light"));
        ui.radio_value(&mut draft.dark, true, tl!("Dark"));
    });
    let mut changed = before != (draft.name.clone(), draft.dark);

    // Side by side, so that the whole form fits in a low window.
    ui.horizontal_top(|ui| {
        changed |= color_list(ui, draft, &t);
        changed |= color_picker(ui, draft);
    });
    if changed {
        draft.refused = None;
    }

    // The picture needs no name: it is there from the start.
    let read = ThemeFile::from_value(&draft.value("Preview"));
    let refused = colors_refused(draft, &read);
    let preview = match read {
        Ok(theme) => Tokens::build_themed(&Themed::from(&theme), app.ui.accent, app.ui.custom_accent, app.ui.high_contrast),
        Err(_) if draft.dark => Tokens::dark(),
        Err(_) => Tokens::light(),
    };
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(vec2(260.0, 86.0), Sense::hover());
    picture(ui, rect, &draft.name, &preview);
    ui.add_space(4.0);

    let name = mailcraft_names::incoming(draft.name.trim(), mailcraft_model::theme_file::MAX_NAME).filter(|n| !n.is_empty());
    let named = |themes: &[ThemeFile]| name.as_deref().is_some_and(|n| themes.iter().any(|theme| theme.is_named(n)));
    let taken = named(built_in());
    let replaces = named(&app.ui.themes);
    if let Some(refused) = &refused {
        ui.colored_label(t.red, refused);
    }
    if name.is_none() {
        ui.label(tl!("Enter a name to create the theme."));
    } else if taken {
        ui.colored_label(t.red, tl!("A theme that comes with MailCraft has that name. Give yours another one."));
    } else if replaces {
        ui.label(tl!("You already have a theme with that name. Replacing it can't be undone."));
    }
    if let Some(refused) = &draft.refused {
        ui.colored_label(t.red, refused);
    }
    let button = if replaces { tl!("Replace Theme") } else { tl!("Create Theme") };
    let ready = refused.is_none() && !taken && name.is_some();
    if ui.add_enabled(ready, egui::Button::new(button)).clicked()
        && let Some(name) = name
    {
        match app.run("ui.importTheme", json!({"theme": draft.value(&name)})) {
            Ok(_) => return true,
            Err(e) => draft.refused = Some(e),
        }
    }
    false
}

/// The five colours, each a swatch, its name and its code; whether one changed.
fn color_list(ui: &mut Ui, draft: &mut Draft, t: &Tokens) -> bool {
    let mut changed = false;
    let mut picking = draft.picking;
    egui::Grid::new("theme-creator-colors").num_columns(3).show(ui, |ui| {
        for (i, (choice, (label, what))) in draft.colors_mut().iter_mut().zip(labels()).enumerate() {
            if swatch(ui, choice.color, label, picking == i, t).on_hover_text(what).clicked() {
                picking = i;
            }
            let name = ui.label(label).on_hover_text(what);
            let field = ui.add(egui::TextEdit::singleline(&mut choice.text).desired_width(76.0).hint_text("#RRGGBB")).labelled_by(name.id);
            if field.gained_focus() {
                picking = i;
            }
            if field.changed() {
                changed = true;
                if let Some(color) = parse_hex_color(&choice.text) {
                    choice.color = color;
                }
            }
            ui.end_row();
        }
    });
    draft.picking = picking;
    changed
}

/// The picker of the colour chosen in the list; whether it changed it.
fn color_picker(ui: &mut Ui, draft: &mut Draft) -> bool {
    let picking = draft.picking;
    let Some(choice) = draft.colors_mut().get_mut(picking) else { return false };
    let mut color = choice.color;
    // (Each colour has a picker of its own, which remembers the hue of a grey.)
    let moved = ui
        .push_id(("theme-creator-picker", picking), |ui| {
            ui.vertical(|ui| egui::widgets::color_picker::color_picker_color32(ui, &mut color, egui::widgets::color_picker::Alpha::Opaque)).inner
        })
        .inner;
    if moved {
        *choice = Choice::new(color);
    }
    moved
}

/// A colour to press, which the picker then changes.
fn swatch(ui: &mut Ui, color: Color32, label: &str, picking: bool, t: &Tokens) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(34.0, 22.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, picking, label));
    let edge = if picking || response.has_focus() { Stroke::new(2.0, t.focus_ring) } else { Stroke::new(1.0, t.input_border) };
    ui.painter().rect(rect.shrink(2.0), 3.0, color, edge, egui::StrokeKind::Outside);
    response
}

/// A small window in the theme's colours.
fn picture(ui: &Ui, rect: egui::Rect, name: &str, preview: &Tokens) {
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, 5.0, preview.canvas);
    painter.rect_filled(egui::Rect::from_min_size(rect.min, vec2(rect.width(), 14.0)), 5.0, preview.ribbon);
    let panel = egui::Rect::from_min_size(pos2(rect.min.x, rect.min.y + 14.0), vec2(64.0, rect.height() - 22.0));
    painter.rect_filled(panel, 0.0, preview.panel);
    let surface = egui::Rect::from_min_size(pos2(panel.max.x, panel.min.y), vec2(rect.width() - panel.width(), panel.height()));
    painter.rect_filled(surface, 0.0, preview.surface);
    painter.text(pos2(surface.min.x + 8.0, surface.min.y + 14.0), egui::Align2::LEFT_CENTER, name, regular(12.0), preview.text);
    painter.rect_filled(egui::Rect::from_min_size(pos2(surface.min.x + 8.0, surface.min.y + 28.0), vec2(110.0, 6.0)), 3.0, preview.accent);
    painter.rect_stroke(rect, 5.0, Stroke::new(1.0, preview.border), egui::StrokeKind::Inside);
}
