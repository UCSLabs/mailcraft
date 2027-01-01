// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which sound of Windows an alert plays (#3467).

use mailcraft_ui_egui::alerts::AlertKind;

use super::windows_sound;

#[test]
fn new_mail_and_a_reminder_play_the_sounds_the_owner_gave_them() {
    assert_eq!(windows_sound(AlertKind::Mail), "ms-winsoundevent:Notification.Mail");
    assert_eq!(windows_sound(AlertKind::Reminder), "ms-winsoundevent:Notification.Reminder");
    // One Windows doesn't know would play none.
    assert_eq!(windows_sound(AlertKind::Outbox), "ms-winsoundevent:Notification.Default");
}
