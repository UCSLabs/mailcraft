// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The line above the status bar while the disk the mailbox is kept on is nearly full (#2571):
//! said before a save fails for want of room, and gone by itself once there is some again.

use egui::Ui;

use crate::MailApp;

pub(crate) fn bar(app: &mut MailApp, ui: &mut Ui) {
    let low = app.services.saver.as_ref().zip(app.session.path.as_deref()).and_then(|(saver, path)| saver.low_space(path));
    let Some(free) = low else {
        app.low_space_hidden = false;
        return;
    };
    if app.low_space_hidden {
        return;
    }
    let said = crate::i18n::fmt(
        tl!("The disk your mailbox is kept on is nearly full: {free} free. Make room on it, or your mail and changes can't be saved."),
        &[("free", &mailcraft_model::size_label_in(crate::i18n::current(), free))],
    );
    crate::updates::bar(app, ui, "low_space", &said, &[("lowSpaceDismiss", tl!("Dismiss"), false)], |app, _| app.low_space_hidden = true);
}
