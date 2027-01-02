// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The line above the status bar while the disk the mailbox is kept on is nearly full (#2571):
//! said before a save fails for want of room, and gone by itself once there is some again.

use egui::Ui;

use crate::MailApp;

/// The bytes free on the mailbox's disk while they are few. Asked in every frame, behind File
/// too: a disk that has room again takes back the owner's Dismiss.
pub(crate) fn low(app: &mut MailApp) -> Option<u64> {
    let low = app.services.saver.as_ref().zip(app.session.path.as_deref()).and_then(|(saver, path)| saver.low_space(path));
    app.low_space_hidden &= low.is_some();
    low
}

pub(crate) fn bar(app: &mut MailApp, ui: &mut Ui, low: Option<u64>) {
    let Some(free) = low.filter(|_| !app.low_space_hidden) else { return };
    let said = crate::i18n::fmt(
        tl!("The disk your mailbox is kept on is nearly full: {free} free. Make room on it, or your mail and changes can't be saved."),
        &[("free", &mailcraft_model::size_label_in(crate::i18n::current(), free))],
    );
    crate::updates::bar(app, ui, "low_space", &said, &[("lowSpaceDismiss", tl!("Dismiss"), false)], |app, _| app.low_space_hidden = true);
}
