// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Folder Properties › Customization: the folder's icon in the folder pane, one that goes with its
//! kind or name or one picked here, and the icon's colour: its account's, black or white as the
//! folder's name, or any other. Each choice is a `folder.setIcon` of its own, seen at once in the
//! pane behind the dialog.

use egui::{Color32, Rect, Sense, Stroke, Ui, vec2};
use mailcraft_engine::cmd::folder::shown_icon;
use mailcraft_model::{Folder, FolderIcon, FolderIconColor, Id, Rgb};
use serde_json::{Value, json};

use crate::theme::{Tokens, c32, hex_string, parse_hex_color};
use crate::{MailApp, icons};

/// An icon's button, the icon in it, and the space between two.
const CELL: f32 = 30.0;
const ICON: f32 = 20.0;
const GAP: f32 = 4.0;

pub struct FolderLook {
    folder: Id,
    /// The colour Custom stands for: the folder's, or the one Custom starts with. While the picker
    /// is dragged it runs ahead of the folder's, which gets it once the pointer is let go.
    custom: Color32,
    /// What the field of the colour's digits holds.
    hex: String,
    /// That field has the keyboard: what is typed there stays until it is left.
    typing: bool,
    /// `custom` is yet to be given to the folder.
    waiting: bool,
}

impl FolderLook {
    pub fn new(f: &Folder) -> FolderLook {
        let custom = match f.icon_color {
            FolderIconColor::Custom(color) => c32(color),
            _ => c32(mailcraft_model::PALETTE.first().copied().unwrap_or_default()),
        };
        FolderLook { folder: f.id, custom, hex: hex_string(custom), typing: false, waiting: false }
    }

    fn set(&self, app: &mut MailApp, key: &str, value: Value) {
        // (A refusal is said by `run`, as for any command.)
        let _ = app.run("folder.setIcon", json!({"id": self.folder, key: value}));
    }

    pub fn show(&mut self, app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
        // (A Send/Receive may take the folder away while the dialog is open.)
        let Some(f) = app.session.mailbox.folder(self.folder) else {
            ui.label(tl!("This folder is no longer there."));
            return;
        };
        let (chosen, color, shown) = (f.icon, f.icon_color, shown_icon(&app.session, f));
        // Changed elsewhere meanwhile (Undo, an agent): Custom stands for the folder's colour still.
        if let FolderIconColor::Custom(now) = color
            && !self.waiting
            && c32(now) != self.custom
        {
            self.custom = c32(now);
            if !self.typing {
                self.hex = hex_string(self.custom);
            }
        }
        ui.label(egui::RichText::new(tl!("Icon")).color(t.text_dim));
        let mut automatic = chosen.is_none();
        if ui.checkbox(&mut automatic, tl!("Choose it by the folder's name")).changed() {
            self.set(app, "icon", if automatic { Value::Null } else { json!(shown.code()) });
        }
        crate::rtl::line_wrapped(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(GAP, GAP);
            for icon in FolderIcon::ALL {
                if icon_cell(ui, t, icon, icon == shown) {
                    self.set(app, "icon", json!(icon.code()));
                }
            }
        });
        ui.label(egui::RichText::new(tl!("Colour")).color(t.text_dim));
        crate::rtl::line_wrapped(ui, |ui| {
            // (Either lets go of digits still in the field: leaving it for them gives no colour.)
            if ui.radio(color == FolderIconColor::Account, tl!("The account's colour")).clicked() {
                self.hex = hex_string(self.custom);
                self.set(app, "color", json!("account"));
            }
            if ui.radio(color == FolderIconColor::Text, tl!("Black or white")).on_hover_text(tl!("The same colour as the text")).clicked() {
                self.hex = hex_string(self.custom);
                self.set(app, "color", json!("text"));
            }
            let custom = matches!(color, FolderIconColor::Custom(_));
            if ui.radio(custom, tl!("Custom")).clicked() {
                self.take_short();
                self.waiting = true;
            }
            self.custom_ui(ui);
        });
        // One change for a whole drag in the picker, not one for each step of it.
        if self.waiting && !ui.input(|i| i.pointer.any_down()) {
            self.waiting = false;
            let picked = FolderIconColor::Custom(Rgb(self.custom.r(), self.custom.g(), self.custom.b()));
            if picked != color {
                self.set(app, "color", json!(picked.code()));
            }
        }
    }

    /// The custom colour: a button that opens a picker, and its digits to type or paste.
    fn custom_ui(&mut self, ui: &mut Ui) {
        let name = tl!("Custom color");
        let mut rgb = [self.custom.r(), self.custom.g(), self.custom.b()];
        let button = ui.color_edit_button_srgb(&mut rgb);
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColorWell, true, name));
        if button.changed() {
            let [r, g, b] = rgb;
            self.custom = Color32::from_rgb(r, g, b);
            self.hex = hex_string(self.custom);
            self.waiting = true;
        }
        let field = ui.add(egui::TextEdit::singleline(&mut self.hex).desired_width(70.0).char_limit(16).hint_text("#RRGGBB"));
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
        if field.changed()
            && short(&self.hex).is_none()
            && let Some(color) = parse_hex_color(&self.hex)
        {
            self.custom = color;
            self.waiting = true;
        }
        let left = self.typing && !field.has_focus();
        self.typing = field.has_focus();
        if left {
            self.take_short();
            self.hex = hex_string(self.custom);
        }
    }

    /// Takes the three digits the field was left with, if that is what it holds.
    fn take_short(&mut self) {
        if let Some(color) = short(&self.hex) {
            self.custom = color;
            self.waiting = true;
        }
    }
}

/// The colour three digits stand for (`#2E8`). While the field has the keyboard they may be the
/// first half of six, so they count once it is left.
fn short(hex: &str) -> Option<Color32> {
    let digits = hex.trim();
    let digits = digits.strip_prefix('#').unwrap_or(digits);
    if digits.len() == 3 { parse_hex_color(digits) } else { None }
}

/// One icon to pick, `on` when it is the one shown before the folder's name. Whether it was picked.
fn icon_cell(ui: &mut Ui, t: &Tokens, icon: FolderIcon, on: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(CELL, CELL), Sense::click());
    let name = icon_name(icon);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
    if on || resp.hovered() {
        ui.painter().rect_filled(r, 4.0, if on { t.checked } else { t.hover });
    }
    if on {
        ui.painter().rect_stroke(r, 4.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(r, 4.0, Stroke::new(2.0, t.focus_ring), egui::StrokeKind::Inside);
    }
    icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(ICON, ICON)), crate::nav::icon_drawing(icon), t.text, t.text);
    resp.on_hover_text(name).clicked()
}

fn icon_name(icon: FolderIcon) -> &'static str {
    match icon {
        FolderIcon::Folder => tl!("Folder"),
        FolderIcon::Inbox => tl!("Inbox"),
        FolderIcon::Drafts => tl!("Drafts"),
        FolderIcon::Templates => tl!("Templates"),
        FolderIcon::Sent => tl!("Sent Items"),
        FolderIcon::Outbox => tl!("Outbox"),
        FolderIcon::Archive => tl!("Archive"),
        FolderIcon::Junk => tl!("Junk Email"),
        FolderIcon::Deleted => tl!("Deleted Items"),
        FolderIcon::Snoozed => tl!("Snoozed"),
        FolderIcon::Mail => tl!("Mail"),
        FolderIcon::Star => tl!("Star"),
        FolderIcon::Flag => tl!("Flag"),
        FolderIcon::Bell => tl!("Bell"),
        FolderIcon::People => tl!("People"),
        FolderIcon::Calendar => tl!("Calendar"),
        FolderIcon::Tasks => tl!("Tasks"),
        FolderIcon::Notes => tl!("Notes"),
        FolderIcon::Work => tl!("Work"),
        FolderIcon::Attachment => tl!("Attachment"),
        FolderIcon::Picture => tl!("Picture"),
        FolderIcon::Web => tl!("Web"),
        FolderIcon::Lock => tl!("Lock"),
    }
}

#[cfg(test)]
#[path = "folder_look_tests.rs"]
mod folder_look_tests;
