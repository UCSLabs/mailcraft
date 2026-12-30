// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The menu of a message (a right click on its row) in the card look, as the design has it: the
//! quick actions side by side at its top, then what is done to the message in groups, each item
//! with its icon, the categories under Categorize with a heading of their own, and what is done
//! less often under More Actions. Every item runs the command the classic look's menu runs.

use egui::{Rect, Sense, Ui, pos2, vec2};
use mailcraft_model::{FolderKind, Id, Message};
use serde_json::json;

use crate::theme::{Tokens, paint_clipped, regular};
use crate::widgets::{menu_heading, menu_icon_row, mi_icon, shortcut_text, sub_menu};
use crate::{MailApp, icons};

/// The width of the menu with its frame, and of a submenu's, as the design has them.
const MENU_W: f32 = 272.0;

/// What the menu is about: the message whose row was clicked, and what is true of it.
#[derive(Clone, Copy)]
pub(super) struct About<'a> {
    pub m: &'a Message,
    pub id: Id,
    pub read: bool,
    pub pinned: bool,
}

/// The card look's menu of a message, into the menu's `ui`.
pub(super) fn show(ui: &mut Ui, app: &mut MailApp, about: About<'_>) {
    let t = Tokens::get(ui.ctx());
    let About { m, id, read, pinned } = about;
    // Its frame is drawn outside what is put in it: the design's 272 in all.
    let width = MENU_W - 2.0 * f32::from(ui.spacing().menu_margin.left) - 2.0;
    ui.set_min_width(width);
    quick_actions(
        ui,
        app,
        width,
        &[
            ("reply", "Reply", "mail.reply", false),
            ("replyAll", "Reply All", "mail.replyAll", false),
            ("forward", "Forward", "mail.forward", false),
            ("archive", "Archive", "mail.archive", false),
            ("delete", "Delete", "mail.delete", true),
        ],
    );
    ui.separator();
    // A draft is first of all to be written on.
    if m.draft {
        mi_icon(ui, app, "editDraft", None, "Open Draft", "mail.editDraft", json!({}));
    }
    if read {
        mi_icon(ui, app, "unread", None, tl_later!("Mark as Unread"), "mail.markUnread", json!({}));
    } else {
        mi_icon(ui, app, "read", None, tl_later!("Mark as Read"), "mail.markRead", json!({}));
    }
    // Follow Up's own menu, as the ribbon has it: the dates, the reminder, Mark Complete and
    // Clear Flag.
    sub_menu(ui, Some("flag"), Some(t.icon_red), tl!("Follow Up"), |ui| {
        crate::ribbon::menu_contents(ui, app, crate::ribbon::Menu::FollowUp);
    });
    sub_menu(ui, Some("categorize"), Some(t.icon_purple), tl!("Categorize"), |ui| {
        menu_heading(ui, tl!("Categories"));
        let ids = app.session.sel.messages.clone();
        let accounts = crate::ribbon::selected_accounts(app);
        let carried = crate::ribbon::selected_categories(app);
        crate::ribbon::category_menu(
            ui,
            app,
            &accounts,
            &carried,
            "mail.categorize",
            |app, name| ids.iter().all(|id| app.session.mailbox.message(*id).is_some_and(|m| m.has_category(name))),
            Some("mail.clearCategories"),
        );
    });
    mi_icon(ui, app, "pin", None, if pinned { tl_later!("Unpin") } else { tl_later!("Pin") }, "mail.pin", json!({}));
    reminder_items(ui, app);
    // Snooze, and Return Now for mail that is snoozed (#949).
    sub_menu(ui, Some("snooze"), None, tl!("Snooze"), |ui| crate::snooze::items(ui, app));
    if crate::snooze::any_waiting(app) {
        mi_icon(ui, app, "inbox", None, "Return Now", "mail.unsnooze", json!({}));
    }
    ui.separator();
    // (Greyed for mail a JMAP account's server has, which stays where it is for now.)
    let movable = app.session.enabled("mail.move");
    ui.add_enabled_ui(movable, |ui| {
        sub_menu(ui, Some("move"), None, tl!("Move"), |ui| {
            crate::ribbon::folder_menu_all(ui, app, |app, folder| {
                let _ = app.run("mail.move", json!({"folder": folder}));
            });
        });
    });
    // Copy to Folder beside Move, where it is looked for first (#1772), as Home › Move has it.
    ui.add_enabled_ui(app.session.enabled("mail.copy"), |ui| {
        sub_menu(ui, Some("copy"), None, tl!("Copy to Folder"), |ui| {
            crate::ribbon::folder_menu_copy(ui, app, |app, folder| {
                let _ = app.run("mail.copy", json!({"folder": folder}));
            });
        });
    });
    // Create Rule… and Always Move for this message, as Home › Rules has them (#2257).
    sub_menu(ui, Some("rules"), None, tl!("Rules"), |ui| crate::ribbon::rules_menu(ui, app, Some(id)));
    // Gmail's categories, for mail of a Gmail Inbox, where moves between them are on (#911).
    crate::gmail_move::menu(app, ui);
    sub_menu(ui, Some("junk"), None, tl!("Junk"), |ui| crate::ribbon::junk_menu(ui, app));
    ui.separator();
    mi_icon(ui, app, "newTask", None, "Add to Tasks", "tasks.fromMessage", json!({}));
    mi_icon(ui, app, "newContact", None, "Add Sender to Contacts", "people.fromMessage", json!({}));
    sub_menu(ui, Some("search"), None, tl!("Find Related"), |ui| {
        mi_icon(ui, app, "findRelated", None, "Find Related Messages", "mail.findRelated", json!({}));
        mi_icon(ui, app, "findFromSender", None, "Messages from Sender", "mail.findFromSender", json!({"id": id}));
    });
    ui.separator();
    sub_menu(ui, Some("more"), None, tl!("More Actions"), |ui| more(ui, app, m, id));
}

/// Add Reminder… and, when one of the selected messages has a reminder, Remove Reminder, each
/// with its icon (#948).
fn reminder_items(ui: &mut Ui, app: &mut MailApp) {
    let selected = !app.session.sel.messages.is_empty();
    if menu_icon_row(ui, selected, "reminder", None, tl!("Add Reminder…"), "").clicked() {
        let _ = app.run("ui.dialog", json!({"name": "addReminder"}));
        ui.close();
    }
    let any = app.session.sel.messages.iter().any(|id| app.session.mailbox.message(*id).is_some_and(|m| m.follow_up.is_some()));
    if any {
        mi_icon(ui, app, "reminder", None, "Remove Reminder", "mail.clearReminder", json!({}));
    }
}

/// What is done to a message less often, under More Actions, as the design has it, with Resend
/// Message for one that was sent and Unsubscribe where a sender offers it.
fn more(ui: &mut Ui, app: &mut MailApp, m: &Message, id: Id) {
    if !m.draft {
        mi_icon(ui, app, "popOut", None, "Open in a Window", "ui.openWindow", json!({"message": id}));
    }
    if in_sent(app, m) {
        mi_icon(ui, app, "send", None, "Resend Message", "mail.resend", json!({}));
    }
    mi_icon(ui, app, "forwardAsAttachment", None, "Forward as Attachment", "mail.forwardAsAttachment", json!({}));
    mi_icon(ui, app, "delete", None, "Reply and Delete", "mail.replyAndDelete", json!({}));
    ui.separator();
    mi_icon(ui, app, "findFromSender", None, "Messages from Sender", "mail.findFromSender", json!({"id": id}));
    // Only when it can be done: the bar above the message says the same (#1207). With several
    // messages selected, each sender of theirs once.
    let picked = app.session.sel.messages.clone();
    if picked.len() > 1 {
        if crate::reading::unsubscribe::any_offered(app, &picked) {
            mi_icon(ui, app, "close", None, "Unsubscribe from Their Lists", "ui.unsubscribeMany", json!({}));
        }
    } else if crate::reading::unsubscribe::offered(app, m) {
        mi_icon(ui, app, "close", None, "Unsubscribe", "ui.unsubscribe", json!({"message": id}));
    }
    mi_icon(ui, app, "save", None, "Save Message As…", "file.exportMessage", json!({}));
    mi_icon(ui, app, "notes", None, "View Source", "mail.viewSource", json!({}));
    // The message's details, as the classic look's menu has them (#2097).
    mi_icon(ui, app, "info", None, "Details", "mail.details", json!({"id": id}));
}

/// Whether the message is in a Sent Items folder (its menu offers Resend Message).
fn in_sent(app: &MailApp, m: &Message) -> bool {
    app.session.mailbox.folder(m.folder).is_some_and(|f| f.kind == FolderKind::Sent)
}

/// The row of quick actions at the top of the menu, as the design has it: each an icon over its
/// name, side by side; the one that is `danger` with its icon in red. Each runs its command and
/// closes the menu. The row is `width` wide (the menu's); (`icon`, `label`, `id`, `danger`).
fn quick_actions(ui: &mut Ui, app: &mut MailApp, width: f32, items: &[(&'static str, &'static str, &'static str, bool)]) {
    let t = Tokens::get(ui.ctx());
    let gap = 2.0;
    let count = items.len().max(1) as f32;
    let w = ((width - gap * (count - 1.0)) / count).floor();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(gap, 0.0);
        for (icon, label, id, danger) in items {
            let enabled = app.enabled(id);
            let (r, resp) = ui.allocate_exact_size(vec2(w, 48.0), if enabled { Sense::click() } else { Sense::hover() });
            let name = tl!(label);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
            if resp.hovered() && enabled {
                let fill = if resp.is_pointer_button_down_on() { t.pressed } else { t.hover };
                ui.painter().rect_filled(r, f32::from(t.control_radius.saturating_sub(2)), fill);
            }
            let ink = match (enabled, danger) {
                (false, _) => t.text_disabled,
                (true, true) => t.icon_red,
                (true, false) => t.icon,
            };
            icons::paint(ui.painter(), Rect::from_center_size(pos2(r.center().x, r.min.y + 16.0), vec2(18.0, 18.0)), icon, ink, ink);
            let font = regular(11.0);
            let room = w - 4.0;
            let text_w = ui.ctx().fonts_mut(|f| f.layout_no_wrap(name.to_string(), font.clone(), egui::Color32::WHITE).size().x);
            let x = r.center().x - text_w.min(room) / 2.0;
            paint_clipped(ui.painter(), pos2(x, r.min.y + 36.0), room, name, font, if enabled { t.text_dim } else { t.text_disabled });
            let sc = shortcut_text(app, id);
            let resp = resp.on_hover_text(if sc.is_empty() { name.to_string() } else { format!("{name} ({sc})") });
            if resp.clicked() && enabled {
                let _ = app.run(id, json!({}));
                ui.close();
            }
        }
    });
}
