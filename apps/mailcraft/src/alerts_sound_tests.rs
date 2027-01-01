// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which sound an alert plays (#3467).

use mailcraft_ui_egui::alerts::AlertKind;

use super::windows_sound;

#[test]
fn new_mail_and_a_reminder_play_the_sounds_the_owner_gave_them() {
    assert_eq!(windows_sound(AlertKind::Mail), "ms-winsoundevent:Notification.Mail");
    assert_eq!(windows_sound(AlertKind::Reminder), "ms-winsoundevent:Notification.Reminder");
    // One Windows doesn't know would play none.
    assert_eq!(windows_sound(AlertKind::Outbox), "ms-winsoundevent:Notification.Default");
}

#[test]
fn only_files_the_system_plays_are_offered_each_once_by_name() {
    let dir = std::env::temp_dir().join(format!("mailcraft-sounds-{}", std::process::id()));
    let (own, system) = (dir.join("own"), dir.join("system"));
    std::fs::create_dir_all(own.join("Folder.wav")).unwrap();
    std::fs::create_dir_all(&system).unwrap();
    for name in ["gong.WAV", "Song.mp3", ".wav", "._Gong.wav", "notes", "Bell.aiff"] {
        std::fs::write(own.join(name), b"").unwrap();
    }
    std::fs::write(system.join("Bell.aiff"), b"").unwrap();
    std::fs::write(system.join("Chime.caf"), b"").unwrap();
    let found = super::sound_files(&[own, system, dir.join("none")]);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(found, ["Bell.aiff", "Chime.caf", "gong.WAV"]);
}
