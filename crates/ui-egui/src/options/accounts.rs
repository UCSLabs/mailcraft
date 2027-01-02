// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options › Accounts and sync: sending and receiving, signing in, and the ids MailCraft
//! signs in with.

use egui::Ui;
use serde_json::json;

use super::{BASE, Kind, Row, Section, Setting, note, numbers, run};
use crate::MailApp;
use crate::theme::Tokens;

const PAGE: Setting = Setting { page: Section::Accounts, ..BASE };
const SYNC: Setting = Setting { group: tl_later!("Send and receive"), ..PAGE };
const SIGN_IN: Setting = Setting { group: tl_later!("Signing in"), ..PAGE };
const IDS: Setting = Setting { group: tl_later!("Application IDs"), ..PAGE };

pub(super) static SETTINGS: &[Setting] = &[
    Setting {
        label: tl_later!("Send and receive automatically"),
        words: tl_later!("check mail, refresh, interval, minutes, how often"),
        kind: Kind::Pick {
            choices: |app| {
                numbers(&[1, 5, 15, 30, 60, 0], app.session.prefs.sync_minutes, |n| match n {
                    0 => tl!("Only when I ask").to_string(),
                    1 => tl!("Every minute").to_string(),
                    n => crate::i18n::fmt(tl!("Every {n} minutes"), &[("n", &n.to_string())]),
                })
            },
            set: |app, value| run(app, "file.options", json!({"syncMinutes": value})),
            few: false,
        },
        ..SYNC
    },
    Setting {
        label: tl_later!("Messages to download per folder"),
        words: tl_later!("offline, limit, keep, IMAP"),
        tip: tl_later!("IMAP accounts only. Others use Mail to keep offline, in File › Info."),
        kind: Kind::Pick {
            choices: |app| {
                numbers(&[100, 500, 2000, 10_000, 0], app.session.prefs.sync_limit, |n| if n == 0 { tl!("All").to_string() } else { n.to_string() })
            },
            set: |app, value| run(app, "file.options", json!({"syncLimit": value})),
            few: false,
        },
        ..SYNC
    },
    Setting {
        label: tl_later!("Remember passwords and sign-ins on this computer"),
        words: tl_later!("credentials, keychain, login, log in, stay signed in"),
        tip: tl_later!("Kept in the system's credential store, never in the mailbox or its settings"),
        kind: Kind::Switch { on: |app| app.ui.remember_sign_in, set: |app, on| run(app, "ui.rememberSignIn", json!({"value": on})) },
        below: Some(kept),
        ..SIGN_IN
    },
    Setting {
        group: tl_later!("Your organisation"),
        label: tl_later!("Domains of your organisation"),
        words: tl_later!("internal, external, colleagues, warning"),
        tip: tl_later!("Mail from these domains is not marked External"),
        on_heading: true,
        kind: Kind::Own(crate::organisation::read_from_server),
        below: Some(crate::organisation::domains_list),
        ..PAGE
    },
    // What Microsoft knows this installation by when an account signs in on its page; an
    // identifier from an app registration, not a secret.
    Setting {
        label: tl_later!("Microsoft"),
        words: tl_later!("application ID, OAuth, Office 365, Outlook, client ID"),
        tip: tl_later!("Needed for Outlook.com and Microsoft 365 accounts"),
        kind: Kind::Own(|app, ui, row| {
            let mut id = app.ui.microsoft_client_id.clone();
            let own = !app.services.microsoft_client_id.is_empty();
            let hint = if own { tl!("The one this build came with") } else { tl!("Needed for Outlook.com and Microsoft 365 accounts") };
            if id_field(ui, &mut id, tl!("Microsoft application ID"), hint, row) {
                let _ = app.execute("ui.microsoftClientId", json!({"value": id.trim()}));
            }
        }),
        ..IDS
    },
    Setting {
        label: tl_later!("Google Desktop"),
        words: tl_later!("application ID, OAuth, Gmail, client ID"),
        kind: Kind::Own(|app, ui, row| {
            let mut id = app.ui.google_client_id.clone();
            let own = !app.services.google_client_id.is_empty();
            let hint = if own { tl!("The one this build came with") } else { tl!("Waiting for MailCraft's Google registration") };
            if id_field(ui, &mut id, tl!("Google Desktop application ID"), hint, row) {
                let _ = app.execute("ui.googleClientId", json!({"value": id.trim()}));
            }
        }),
        ..IDS
    },
];

/// The field of an application id, called `name`; whether it was typed in.
fn id_field(ui: &mut Ui, id: &mut String, name: &str, hint: &'static str, row: &Row<'_>) -> bool {
    let resp = ui.add(egui::TextEdit::singleline(id).hint_text(hint).desired_width(340.0));
    let now = id.clone();
    resp.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, true, name);
        info.current_text_value = Some(now.clone());
        info.hint_text = Some(hint.to_string());
        info
    });
    let changed = resp.changed();
    let resp = if row.tip.is_empty() { resp } else { resp.on_hover_text(row.tip) };
    crate::text_menu::field(resp);
    changed
}

/// What the credential store said, or that sign-ins are still kept in it. (Said in the status bar
/// once; kept in sight here for as long as the session lasts.)
fn kept(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    if app.ui.remember_sign_in
        && let Some(trouble) = app.secrets_trouble
    {
        note(ui, &crate::store_trouble_notice(trouble), t);
    } else if let Some(said) = app.kept_notice() {
        note(ui, said, t);
        crate::rtl::line_wrapped(ui, |ui| {
            if ui.button(tl!("Remove Sign-ins")).clicked() {
                run(app, "ui.rememberSignIn", json!({"value": false}));
            }
            // (For entries that aren't there any more, or in a store that is gone.)
            if ui
                .button(tl!("Stop Tracking"))
                .on_hover_text(tl!("They may still be in the system's credential store, in entries named MailCraft"))
                .clicked()
            {
                run(app, "ui.rememberSignIn", json!({"forgetNames": true}));
            }
        });
    }
}
