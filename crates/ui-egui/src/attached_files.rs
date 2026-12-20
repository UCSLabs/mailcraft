// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The files inside an attached message (#3026), from the menu of the attached message's own
//! chip: Files in This Message, with each file's Open and Save As…, and Save All Files in This
//! Message…. Each runs the command an agent runs (`mail.openAttachment`, `mail.saveAttachment`
//! with `inner`; `mail.saveAllAttachments` with `index`), so a program inside is refused and a
//! macro file asked about as any attachment is.
//!
//! The listing is read from the attached message's bytes once per message and mailbox version,
//! not every frame a menu stays open. The names are the sender's: each is shown as the file is
//! saved, never as written (a right-to-left override can make `fdp.exe` read as `exe.pdf`).

use egui::Ui;
use mailcraft_engine::cmd::mail::attached::{AttachedFile, is_attached_message};
use mailcraft_model::Id;
use serde_json::json;

use crate::MailApp;

/// Most characters of a file's name shown in the menu.
const MAX_SHOWN: usize = 60;

/// The listing last read: the message, the attachment, the mailbox version it was read at, and
/// the files (or why they couldn't be read).
pub(crate) type Listing = Option<((Id, usize, u64), Result<Vec<AttachedFile>, String>)>;

/// Whether attachment `index` of message `id` is an attached message.
pub(crate) fn is_attached(app: &MailApp, id: Id, index: usize) -> bool {
    app.session.mailbox.message(id).and_then(|m| m.attachments.get(index)).is_some_and(is_attached_message)
}

/// The files inside attachment `index` of message `id`, read once per mailbox version.
fn listing(app: &mut MailApp, id: Id, index: usize) -> Result<Vec<AttachedFile>, String> {
    let key = (id, index, app.session.rev());
    if let Some((at, files)) = &app.attached_files
        && *at == key
    {
        return files.clone();
    }
    let files = app.session.attached_files(id, index).map_err(|e| e.to_string());
    app.attached_files = Some((key, files.clone()));
    files
}

/// The name a file inside is shown by: the one it is saved under, cut short.
fn shown(f: &AttachedFile) -> String {
    let name = mailcraft_engine::opening::save_name(&f.name);
    if name.chars().count() > MAX_SHOWN { name.chars().take(MAX_SHOWN - 1).chain(['…']).collect() } else { name }
}

/// The entries an attached message's chip menu adds: greyed when it lists no file, or can't be
/// read (the reason shown on hover).
pub(crate) fn menu(ui: &mut Ui, app: &mut MailApp, id: Id, index: usize) {
    let files = listing(app, id, index);
    let any = files.as_ref().is_ok_and(|f| !f.is_empty());
    let inner = ui.add_enabled_ui(any, |ui| {
        ui.menu_button(tl!("Files in This Message"), |ui| {
            for f in files.iter().flatten() {
                ui.menu_button(shown(f), |ui| {
                    let params = json!({"id": id, "index": index, "inner": f.inner});
                    crate::widgets::mi(ui, app, "Open", "mail.openAttachment", params.clone());
                    crate::widgets::mi(ui, app, "Save As…", "mail.saveAttachment", params);
                });
            }
        });
    });
    match &files {
        Err(why) => {
            inner.response.on_disabled_hover_text(why.as_str());
        }
        Ok(list) if list.is_empty() => {
            inner.response.on_disabled_hover_text(tl!("The attached message has no files"));
        }
        Ok(_) => {}
    }
    ui.add_enabled_ui(any, |ui| {
        crate::widgets::mi(ui, app, "Save All Files in This Message…", "mail.saveAllAttachments", json!({"id": id, "index": index}));
    });
}
