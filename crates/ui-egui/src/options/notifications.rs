// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options › Notifications: desktop alerts, where the system can show them (not in the
//! browser), and the Dock's icon on a Mac.

use serde_json::json;

use super::{BASE, Kind, Section, Setting, run};

const PAGE: Setting = Setting { page: Section::Notifications, ..BASE };
const ALERTS: Setting = Setting {
    group: tl_later!("Desktop alerts"),
    shown: |app| app.services.alert.is_some(),
    // (Under any of them, as a search may show one alone.)
    foot: Some(crate::alerts::option_trouble),
    ..PAGE
};

pub(super) static SETTINGS: &[Setting] = &[
    Setting {
        label: tl_later!("When new mail arrives"),
        words: tl_later!("desktop alert, notification, popup, toast, banner, sound"),
        tip: tl_later!("For your own Inboxes, while another window is in front"),
        kind: Kind::Switch { on: |app| app.ui.alert_new_mail, set: |app, on| run(app, "ui.desktopAlerts", json!({"newMail": on})) },
        ..ALERTS
    },
    Setting {
        label: tl_later!("For reminders"),
        words: tl_later!("desktop alert, notification, popup, toast, banner, appointment, task"),
        kind: Kind::Switch { on: |app| app.ui.alert_reminders, set: |app, on| run(app, "ui.desktopAlerts", json!({"reminders": on})) },
        ..ALERTS
    },
    Setting {
        label: tl_later!("Hide names and subjects in desktop alerts and window titles"),
        words: tl_later!("privacy, lock screen, shared screen, notification"),
        tip: tl_later!("Alerts say only that mail arrived or a reminder is due"),
        kind: Kind::Switch { on: |app| app.ui.private_titles, set: |app, on| run(app, "ui.privateTitles", json!({"value": on})) },
        ..ALERTS
    },
    // The number on the Dock icon (#2859): the unread mail in the Inboxes of the owner's accounts.
    Setting {
        group: tl_later!("Dock"),
        label: tl_later!("Show the unread count on the Dock icon"),
        words: tl_later!("badge, number, app icon"),
        tip: tl_later!("Counts your own Inboxes. macOS's notification settings can hide it too."),
        shown: |_| cfg!(target_os = "macos"),
        hit: "optionDockBadge",
        kind: Kind::Switch { on: |app| app.ui.dock_badge, set: |app, on| run(app, "ui.dockBadge", json!({"value": on})) },
        ..PAGE
    },
];
