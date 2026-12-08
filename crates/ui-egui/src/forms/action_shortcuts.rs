// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Action Shortcuts (#2335): Manage Action Shortcuts lists the mailbox's shortcuts, in the order
//! Home › Action Shortcuts shows them, with Move Up, Move Down, Edit and Delete; Create Action
//! Shortcut and Edit open the editor in the same dialog: a name, an icon, a key and the steps.
//!
//! Every change is a command (`quickSteps.new`, `quickSteps.edit`, `quickSteps.move`,
//! `quickSteps.remove`); the engine checks what the editor sends, so a refusal is shown under
//! the fields and the editor stays open.

use egui::{Align2, Sense, Stroke, Ui, vec2};
use mailcraft_engine::Session;
use mailcraft_model::action_shortcuts::{ICONS, MAX_KEY, MAX_STEPS};
use mailcraft_model::{ActionShortcut, Id, ShortcutStep};
use serde_json::{Map, Value, json};

use super::kit::{ROW_H, body, close_button, error, field_id, footer, row, shown};
use crate::MailApp;
use crate::theme::{Tokens, regular};
use crate::widgets::icon_button;

/// The form's width ([`super::Form::width`]), in points.
pub const WIDTH: f32 = 560.0;
/// The list's height in Manage Action Shortcuts, in points.
const LIST_H: f32 = 260.0;

/// The steps the editor offers, in the order it lists them, with what it calls each. The engine's
/// list of what a step may be (`mailcraft_engine::cmd::action_shortcuts::STEPS`) has the same.
pub const STEP_CHOICES: &[(&str, &str)] = &[
    ("mail.markRead", tl_later!("Mark as Read")),
    ("mail.markUnread", tl_later!("Mark as Unread")),
    ("mail.flag", tl_later!("Flag")),
    ("mail.clearFlag", tl_later!("Clear Flag")),
    ("mail.complete", tl_later!("Mark Complete")),
    ("mail.categorize", tl_later!("Categorize")),
    ("mail.clearCategories", tl_later!("Clear All Categories")),
    ("mail.pin", tl_later!("Pin")),
    ("mail.move", tl_later!("Move to Folder")),
    ("mail.copy", tl_later!("Copy to Folder")),
    ("mail.delete", tl_later!("Delete")),
    ("mail.archive", tl_later!("Archive")),
    ("mail.reply", tl_later!("Reply")),
    ("mail.replyAll", tl_later!("Reply All")),
    ("mail.forward", tl_later!("Forward")),
    ("mail.forwardAsAttachment", tl_later!("Forward as Attachment")),
    ("compose.set", tl_later!("Fill In the Message")),
    ("compose.highImportance", tl_later!("High Importance")),
    ("compose.lowImportance", tl_later!("Low Importance")),
];

/// What Fill In the Message can fill in, and what the editor calls each field.
const FILL_IN: [(&str, &str); 4] = [("to", tl_later!("To")), ("cc", tl_later!("Cc")), ("subject", tl_later!("Subject")), ("body", tl_later!("Text"))];

/// What the editor calls a step's command, in the interface language (the id itself for one it
/// doesn't offer, as a file can name).
pub fn step_label(command: &str) -> String {
    STEP_CHOICES.iter().find(|(id, _)| *id == command).map_or_else(|| shown(command, 64), |(_, label)| tl!(label).to_string())
}

/// What a shortcut's icon is called, for its tooltip in the editor.
fn icon_label(icon: &str) -> &'static str {
    match icon {
        "folder" => tl_later!("Folder"),
        "read" => tl_later!("Read"),
        "flag" => tl_later!("Flag"),
        "reply" => tl_later!("Reply"),
        "forward" => tl_later!("Forward"),
        "tag" => tl_later!("Tag"),
        "delete" => tl_later!("Delete"),
        "archive" => tl_later!("Archive"),
        "check" => tl_later!("Done"),
        "star" => tl_later!("Star"),
        "pin" => tl_later!("Pin"),
        _ => tl_later!("Lightning"),
    }
}

/// A shortcut as the editor holds it while it is changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    /// The shortcut it changes; `None` for a new one.
    pub id: Option<u32>,
    pub name: String,
    pub icon: String,
    /// Ctrl+Shift+`key` runs it; 0: none.
    pub key: u8,
    pub steps: Vec<ShortcutStep>,
}

impl Draft {
    fn new() -> Draft {
        Draft { id: None, name: String::new(), icon: ICONS[0].into(), key: 0, steps: Vec::new() }
    }

    fn of(s: &ActionShortcut) -> Draft {
        Draft { id: Some(s.id), name: s.name.clone(), icon: s.icon.clone(), key: s.key, steps: s.steps.clone() }
    }

    /// What is still missing before it can be saved, in English (shown through `tl!`); `None`
    /// when nothing is. The engine checks the rest.
    pub fn lacks(&self) -> Option<&'static str> {
        if self.name.trim().is_empty() {
            return Some(tl_later!("Give the shortcut a name"));
        }
        if self.steps.is_empty() {
            return Some(tl_later!("Add at least one step"));
        }
        for step in &self.steps {
            match step.command.as_str() {
                "mail.move" | "mail.copy" if !step.params.contains_key("folder") => {
                    return Some(tl_later!("Choose a folder for each Move or Copy step"));
                }
                "mail.categorize" if !step.params.contains_key("category") => return Some(tl_later!("Choose a category for each Categorize step")),
                _ => {}
            }
        }
        None
    }

    /// The command that saves it: `quickSteps.new` for a new one, `quickSteps.edit` for one that
    /// exists.
    pub fn save_command(&self) -> (&'static str, Value) {
        let steps: Vec<Value> = self
            .steps
            .iter()
            .map(|s| if s.params.is_empty() { json!({"command": s.command}) } else { json!({"command": s.command, "params": s.params}) })
            .collect();
        let mut v = json!({"name": self.name.trim(), "icon": self.icon, "steps": steps});
        match self.id {
            Some(id) => {
                v["id"] = json!(id);
                v["key"] = json!(self.key);
                ("quickSteps.edit", v)
            }
            None => {
                if self.key != 0 {
                    v["key"] = json!(self.key);
                }
                ("quickSteps.new", v)
            }
        }
    }
}

/// Manage Action Shortcuts, and the editor of one.
#[derive(Clone, Debug, PartialEq)]
pub struct ShortcutsForm {
    /// The shortcut being made or changed; `None` while the list is in view.
    pub draft: Option<Draft>,
    /// Opened on the editor (Create Action Shortcut): saving or Cancel closes the dialog, rather
    /// than going back to the list.
    pub alone: bool,
    error: String,
    focus: bool,
}

impl ShortcutsForm {
    /// Manage Action Shortcuts: the list.
    pub fn list() -> ShortcutsForm {
        ShortcutsForm { draft: None, alone: false, error: String::new(), focus: false }
    }

    /// Create Action Shortcut, or with `params.id` the editor of that shortcut, alone in the
    /// dialog. `None` when `params.id` names no shortcut.
    pub fn editor(s: &Session, params: &Value) -> Option<ShortcutsForm> {
        let draft = match params.get("id") {
            None | Some(Value::Null) => Draft::new(),
            Some(id) => {
                let id = id.as_u64()?;
                Draft::of(s.mailbox.action_shortcuts.iter().find(|s| u64::from(s.id) == id)?)
            }
        };
        Some(ShortcutsForm { draft: Some(draft), alone: true, error: String::new(), focus: true })
    }

    /// The dialog's title.
    pub fn title(&self) -> String {
        match &self.draft {
            None => tl!("Manage Action Shortcuts").to_string(),
            Some(Draft { id: None, .. }) => tl!("Create Action Shortcut").to_string(),
            Some(_) => tl!("Edit Action Shortcut").to_string(),
        }
    }

    fn open_editor(&mut self, draft: Draft) {
        self.draft = Some(draft);
        self.error.clear();
        self.focus = true;
    }

    /// Lay out the form. Returns `true` when the dialog should close.
    pub fn show(&mut self, app: &mut MailApp, ui: &mut Ui) -> bool {
        if self.draft.is_some() { self.show_editor(app, ui) } else { self.show_list(app, ui) }
    }

    fn show_list(&mut self, app: &mut MailApp, ui: &mut Ui) -> bool {
        let t = Tokens::get(ui.ctx());
        let shortcuts = app.session.mailbox.action_shortcuts.clone();
        let mut run: Option<(&'static str, Value)> = None;
        let mut edit: Option<Draft> = None;
        body(ui, |ui| {
            ui.label(
                egui::RichText::new(tl!("Each shortcut runs its steps in order on the selected messages. One Undo takes back all it did."))
                    .color(t.text_dim),
            );
            ui.add_space(6.0);
            egui::Frame::NONE.fill(t.input).stroke(Stroke::new(1.0, t.input_border)).inner_margin(4.0).corner_radius(3.0).show(ui, |ui| {
                ui.set_width(ui.available_width().min(WIDTH) - 8.0);
                ui.set_height(LIST_H);
                egui::ScrollArea::vertical().id_salt("shortcut_list").max_height(LIST_H).auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if shortcuts.is_empty() {
                        ui.label(egui::RichText::new(tl!("No Action Shortcuts yet")).color(t.text_dim));
                    }
                    let last = shortcuts.len().saturating_sub(1);
                    for (i, s) in shortcuts.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(ROW_H, ROW_H), Sense::hover());
                            crate::icons::paint(ui.painter(), r.shrink(3.0), &s.icon, t.icon, t.accent);
                            let keys = if s.key == 0 { String::new() } else { crate::widgets::key_text(&format!("Mod+Shift+{}", s.key)) };
                            let room = (ui.available_width() - 4.0 * (ROW_H + 8.0) - 8.0).max(60.0);
                            let (r, resp) = ui.allocate_exact_size(vec2(room, ROW_H), Sense::click());
                            let steps = s.steps.iter().map(|st| step_label(&st.command)).collect::<Vec<_>>().join(" › ");
                            let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                            p.text(r.left_center(), Align2::LEFT_CENTER, shown(&s.name, 80), regular(13.0), t.text);
                            if !keys.is_empty() {
                                p.text(r.right_center(), Align2::RIGHT_CENTER, &keys, regular(12.0), t.text_dim);
                            }
                            let resp = resp.on_hover_text(shown(&steps, 400));
                            if resp.double_clicked() {
                                edit = Some(Draft::of(s));
                            }
                            if icon_button(ui, "moveUp", tl!("Move Up"), 16.0, i > 0).clicked() && i > 0 {
                                run = Some(("quickSteps.move", json!({"id": s.id, "to": i - 1})));
                            }
                            if icon_button(ui, "moveDown", tl!("Move Down"), 16.0, i < last).clicked() && i < last {
                                run = Some(("quickSteps.move", json!({"id": s.id, "to": i + 1})));
                            }
                            if icon_button(ui, "edit", tl!("Edit"), 16.0, true).clicked() {
                                edit = Some(Draft::of(s));
                            }
                            if icon_button(ui, "delete", tl!("Delete"), 16.0, true).clicked() {
                                run = Some(("quickSteps.remove", json!({"id": s.id})));
                            }
                        });
                    }
                });
            });
            ui.add_space(8.0);
            let room = shortcuts.len() < mailcraft_model::action_shortcuts::MAX_SHORTCUTS;
            if ui.add_enabled(room, egui::Button::new(tl!("New Action Shortcut…"))).clicked() {
                edit = Some(Draft::new());
            }
        });
        if let Some(draft) = edit {
            self.open_editor(draft);
        }
        if let Some((command, params)) = run {
            match app.execute(command, params) {
                Ok(_) => self.error.clear(),
                Err(e) => self.error = app.refusal_said(&e),
            }
        }
        error(ui, &self.error);
        close_button(ui)
    }

    fn show_editor(&mut self, app: &mut MailApp, ui: &mut Ui) -> bool {
        let t = Tokens::get(ui.ctx());
        let folders = folder_choices(&app.session);
        let categories: Vec<String> = app.session.mailbox.every_category().into_iter().map(|c| c.name).collect();
        let taken: Vec<(u8, String)> = app
            .session
            .mailbox
            .action_shortcuts
            .iter()
            .filter(|s| s.key != 0 && Some(s.id) != self.draft.as_ref().and_then(|d| d.id))
            .map(|s| (s.key, s.name.clone()))
            .collect();
        let focus = std::mem::take(&mut self.focus);
        let Some(draft) = self.draft.as_mut() else { return false };
        body(ui, |ui| {
            let width = (ui.available_width().min(WIDTH) - super::kit::LABEL_W - 8.0).max(160.0);
            row(ui, tl!("Name"), |ui| {
                let resp = ui.add(egui::TextEdit::singleline(&mut draft.name).id(field_id("shortcut_name")).char_limit(200).desired_width(width));
                let resp = crate::text_menu::field(resp);
                if focus {
                    resp.request_focus();
                }
            });
            row(ui, tl!("Icon"), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for icon in ICONS {
                    let on = draft.icon == icon;
                    let (r, resp) = ui.allocate_exact_size(vec2(ROW_H + 2.0, ROW_H + 2.0), Sense::click());
                    let fill = if on {
                        t.checked
                    } else if resp.hovered() {
                        t.hover
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    ui.painter().rect(
                        r,
                        4.0,
                        fill,
                        Stroke::new(1.0, if on { t.accent } else { egui::Color32::TRANSPARENT }),
                        egui::StrokeKind::Inside,
                    );
                    crate::icons::paint(ui.painter(), r.shrink(5.0), icon, t.icon, t.accent);
                    let label = tl!(icon_label(icon));
                    let resp = resp.on_hover_text(label);
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label));
                    if resp.clicked() {
                        draft.icon = icon.to_string();
                    }
                }
            });
            row(ui, tl!("Shortcut key"), |ui| {
                let text = |key: u8| if key == 0 { tl!("None").to_string() } else { crate::widgets::key_text(&format!("Mod+Shift+{key}")) };
                egui::ComboBox::from_id_salt("shortcut_key").width(140.0).selected_text(text(draft.key)).show_ui(ui, |ui| {
                    for key in 0..=MAX_KEY {
                        let other = taken.iter().find(|(k, _)| *k == key && key != 0);
                        let resp = ui.add_enabled(other.is_none(), egui::Button::selectable(draft.key == key, text(key)));
                        let resp = match other {
                            Some((_, name)) => resp.on_disabled_hover_text(crate::i18n::fmt(tl!("Taken by {name}"), &[("name", &shown(name, 80))])),
                            None => resp,
                        };
                        if resp.clicked() {
                            draft.key = key;
                        }
                    }
                });
            });
            ui.add_space(6.0);
            ui.label(egui::RichText::new(tl!("Steps, in the order they run")).strong());
            ui.label(egui::RichText::new(tl!("Nothing is sent: a reply or forward a shortcut starts stays open for you to send.")).color(t.text_dim));
            ui.add_space(4.0);
            let mut drop: Option<usize> = None;
            let mut swap: Option<(usize, usize)> = None;
            let last = draft.steps.len().saturating_sub(1);
            for (i, step) in draft.steps.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_sized(vec2(22.0, ROW_H), egui::Label::new(format!("{}.", i.saturating_add(1))));
                    egui::ComboBox::from_id_salt(("shortcut_step", i)).width(180.0).selected_text(step_label(&step.command)).truncate().show_ui(
                        ui,
                        |ui| {
                            for (id, label) in STEP_CHOICES {
                                if ui.selectable_label(step.command == *id, tl!(label)).clicked() && step.command != *id {
                                    step.command = (*id).to_string();
                                    step.params = Map::new();
                                }
                            }
                        },
                    );
                    let field_w = (ui.available_width() - 3.0 * (16.0 + 8.0 + ui.spacing().item_spacing.x) - 24.0).max(80.0);
                    step_fields(ui, i, step, &folders, &categories, field_w);
                    ui.with_layout(crate::rtl::trailing_layout(egui::Align::Center), |ui| {
                        if icon_button(ui, "delete", tl!("Remove this step"), 16.0, true).clicked() {
                            drop = Some(i);
                        }
                        if icon_button(ui, "moveDown", tl!("Move Down"), 16.0, i < last).clicked() && i < last {
                            swap = Some((i, i + 1));
                        }
                        if icon_button(ui, "moveUp", tl!("Move Up"), 16.0, i > 0).clicked() && i > 0 {
                            swap = Some((i - 1, i));
                        }
                    });
                });
                if step.command == "compose.set" {
                    fill_in_fields(ui, i, step, width);
                }
            }
            if let Some(i) = drop.filter(|i| *i < draft.steps.len()) {
                draft.steps.remove(i);
            }
            if let Some((a, b)) = swap.filter(|(_, b)| *b < draft.steps.len()) {
                draft.steps.swap(a, b);
            }
            ui.add_space(4.0);
            ui.add_enabled_ui(draft.steps.len() < MAX_STEPS, |ui| {
                egui::ComboBox::from_id_salt("shortcut_add_step").width(180.0).selected_text(tl!("+ Add a step")).show_ui(ui, |ui| {
                    for (id, label) in STEP_CHOICES {
                        if ui.selectable_label(false, tl!(label)).clicked() {
                            draft.steps.push(ShortcutStep { command: (*id).to_string(), params: Map::new() });
                        }
                    }
                });
            });
        });
        let lacks = draft.lacks();
        if let Some(why) = lacks {
            ui.label(egui::RichText::new(tl!(why)).color(t.text_dim));
        }
        error(ui, &self.error);
        let label = if draft.id.is_some() { tl!("Save") } else { tl!("Create") };
        let f = footer(ui, label, lacks.is_none(), false);
        if f.ok && lacks.is_none() {
            let (command, params) = draft.save_command();
            match app.execute(command, params) {
                Ok(_) => {
                    self.error.clear();
                    if self.alone {
                        return true;
                    }
                    self.draft = None;
                }
                Err(e) => self.error = app.refusal_said(&e),
            }
        } else if f.cancel {
            if self.alone {
                return true;
            }
            self.draft = None;
            self.error.clear();
        }
        false
    }
}

/// The folders a Move or Copy step can name: every account's, in the folder pane's order, named
/// with their account when there is more than one.
fn folder_choices(s: &Session) -> Vec<(Id, String)> {
    let accounts: Vec<(Id, String)> =
        s.mailbox.accounts_in_order().into_iter().map(|a| (a.id, if a.email.is_empty() { a.name.clone() } else { a.email.clone() })).collect();
    let many = accounts.len() > 1;
    let mut out = Vec::new();
    for (account, name) in accounts {
        for (id, path) in super::rules::folder_choices(&s.mailbox, account) {
            out.push((id, if many { format!("{name} › {path}") } else { path }));
        }
    }
    out
}

/// What a step needs beside its command, after its choice: the folder of a Move or Copy, the
/// category of a Categorize.
fn step_fields(ui: &mut Ui, i: usize, step: &mut ShortcutStep, folders: &[(Id, String)], categories: &[String], width: f32) {
    let width = width.min(240.0);
    match step.command.as_str() {
        "mail.move" | "mail.copy" => {
            let chosen = step.params.get("folder").and_then(Value::as_u64);
            let current = match chosen {
                Some(id) => {
                    folders.iter().find(|f| f.0 == id).map_or_else(|| tl!("The folder is gone: choose another").to_string(), |f| shown(&f.1, 200))
                }
                None => tl!("Choose a folder").to_string(),
            };
            egui::ComboBox::from_id_salt(("shortcut_folder", i)).width(width).selected_text(current).truncate().show_ui(ui, |ui| {
                for (id, path) in folders {
                    if ui.selectable_label(chosen == Some(*id), shown(path, 200)).clicked() {
                        step.params.insert("folder".into(), json!(id));
                    }
                }
            });
        }
        "mail.categorize" => {
            let chosen = step.params.get("category").and_then(Value::as_str).map(str::to_string);
            let current = chosen.as_deref().map_or_else(|| tl!("Choose a category").to_string(), |c| shown(c, 200));
            egui::ComboBox::from_id_salt(("shortcut_category", i)).width(width).selected_text(current).truncate().show_ui(ui, |ui| {
                for name in categories {
                    let on = chosen.as_deref().is_some_and(|c| mailcraft_model::sync::same_category(c, name));
                    if ui.selectable_label(on, shown(name, 200)).clicked() {
                        step.params.insert("category".into(), json!(name));
                    }
                }
            });
        }
        _ => {}
    }
}

/// Fill In the Message's fields, under its step: what is left empty is left as the reply or
/// forward has it.
fn fill_in_fields(ui: &mut Ui, i: usize, step: &mut ShortcutStep, width: f32) {
    for (key, label) in FILL_IN {
        row(ui, tl!(label), |ui| {
            let mut text = step.params.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
            let resp = ui.add(egui::TextEdit::singleline(&mut text).id(field_id(("shortcut_fill", i, key))).char_limit(1000).desired_width(width));
            let resp = crate::text_menu::field(resp);
            if resp.changed() {
                if text.is_empty() {
                    step.params.remove(key);
                } else {
                    step.params.insert(key.into(), json!(text));
                }
            }
        });
    }
}
