// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options › General: starting and closing, language and time.

use serde_json::json;

use super::{BASE, Choice, Kind, Section, Setting, choice, run};
use crate::MailApp;

const PAGE: Setting = Setting { page: Section::General, ..BASE };
const START: Setting = Setting { group: tl_later!("Starting and closing"), ..PAGE };
const LOCALE: Setting = Setting { group: tl_later!("Language and time"), ..PAGE };

pub(super) static SETTINGS: &[Setting] = &[
    // Mail, or what was open when MailCraft was closed (#1400).
    Setting {
        label: tl_later!("When MailCraft starts, show"),
        words: tl_later!("startup, launch, open"),
        tip: tl_later!("Mail, or what was open when MailCraft was closed"),
        hit: "optionStartView",
        kind: Kind::Pick {
            choices: |app| {
                let now = app.ui.start_view;
                crate::start_view::StartView::ALL.into_iter().map(|s| choice(tl!(s.label()), s.code(), s == now)).collect()
            },
            set: |app, value| run(app, "ui.startView", json!({"value": value})),
            few: false,
        },
        ..START
    },
    Setting {
        label: tl_later!("Close to system tray"),
        words: tl_later!("background, keep running, quit, exit, minimise, minimize, notification area"),
        tip: tl_later!("Mail and reminders keep coming after you close the window. To quit, use the icon's menu."),
        tip_now: Some(|_| {
            cfg!(any(target_os = "linux", target_os = "freebsd"))
                .then(|| tl!("On Wayland, this needs XWayland, a system tray and a restart of MailCraft.").to_string())
        }),
        shown: |_| cfg!(not(target_arch = "wasm32")),
        hit: "optionCloseToTray",
        kind: Kind::Switch { on: |app| app.ui.close_to_tray, set: |app, on| run(app, "ui.closeToTray", json!({"value": on})) },
        ..START
    },
    Setting {
        label: tl_later!("Language"),
        words: tl_later!("translation, interface language"),
        kind: Kind::Pick { choices: languages, set: |app, value| run(app, "ui.language", json!({"language": value})), few: false },
        ..LOCALE
    },
    Setting {
        label: tl_later!("Clock"),
        words: tl_later!("time format, am, pm"),
        kind: Kind::Pick { choices: clocks, set: |app, value| run(app, "file.options", json!({"clock": value})), few: true },
        ..LOCALE
    },
];

/// Each language by its own name, so the owner finds theirs whatever the window speaks.
fn languages(app: &MailApp) -> Vec<Choice> {
    let auto = app.ui.language == crate::i18n::AUTO;
    let now = app.language();
    let mut all = vec![choice(tl!("Automatic"), crate::i18n::AUTO, auto)];
    all.extend(crate::i18n::Lang::available().into_iter().map(|l| choice(l.picker_name(), l.code(), !auto && l == now)));
    all
}

fn clocks(app: &MailApp) -> Vec<Choice> {
    let prefs = &app.session.prefs;
    let now = (prefs.clock_chosen == Some(true)).then_some(prefs.twelve_hour);
    vec![
        Choice { tip: tl!("Automatic (the language's)"), ..choice(tl!("Automatic"), "auto", now.is_none()) },
        Choice { tip: tl!("12-hour (3:05 PM)"), ..choice(tl!("12-hour"), "12", now == Some(true)) },
        Choice { tip: tl!("24-hour (15:05)"), ..choice(tl!("24-hour"), "24", now == Some(false)) },
    ]
}
