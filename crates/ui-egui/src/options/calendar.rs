// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options › Calendar: the week and its hours, appointments and meetings, time zones.

use egui::Ui;
use mailcraft_engine::cmd::{calendar_extra, zones};
use mailcraft_time::{Weekday, Zone};
use serde_json::{Value, json};

use super::{BASE, Choice, Kind, Row, Section, Setting, choice, run};
use crate::{MailApp, widgets};

const PAGE: Setting = Setting { page: Section::Calendar, ..BASE };
const WEEK: Setting = Setting { group: tl_later!("Week and hours"), ..PAGE };
const ITEMS: Setting = Setting { group: tl_later!("Appointments and meetings"), ..PAGE };
const ZONES: Setting = Setting { group: tl_later!("Time zones"), ..PAGE };

pub(super) static SETTINGS: &[Setting] = &[
    Setting {
        label: tl_later!("Week starts on"),
        words: tl_later!("first day of the week"),
        kind: Kind::Pick {
            choices: |app| {
                let now = app.session.prefs.week_start;
                Weekday::ALL.into_iter().map(|d| choice(tl!(d.name()), d.name(), d == now)).collect()
            },
            set: |app, value| run(app, "file.options", json!({"weekStart": value})),
            few: false,
        },
        ..WEEK
    },
    Setting { label: tl_later!("Working hours"), words: tl_later!("office, day, start, end"), kind: Kind::Own(working_hours), ..WEEK },
    // (The mailbox's own working hours are the ones in effect unless this says otherwise.)
    Setting {
        label: tl_later!("Use my own working hours"),
        words: tl_later!("Microsoft 365, mailbox, office"),
        tip: tl_later!("Instead of those in your Microsoft 365 mailbox"),
        sub: true,
        kind: Kind::Switch { on: |app| app.session.prefs.own_work_hours, set: |app, on| run(app, "view.workHours", json!({"own": on})) },
        below: Some(crate::calendar_view::mailbox_hours),
        ..WEEK
    },
    // What one row of the calendar's hours stands for.
    Setting {
        label: tl_later!("Time scale"),
        words: tl_later!("grid, slots, minutes, zoom"),
        kind: Kind::Pick {
            choices: |app| {
                let now = calendar_extra::time_scale(&app.session);
                calendar_extra::TIME_SCALES.into_iter().map(|n| choice(tln!(n, "{n} minute", "{n} minutes"), n, n == now)).collect()
            },
            set: |app, value| run(app, "view.timeScale", json!({"minutes": value})),
            few: false,
        },
        ..WEEK
    },
    Setting {
        label: tl_later!("Show week numbers in the Month view and the date navigator"),
        words: tl_later!("calendar week"),
        kind: Kind::Switch { on: |app| app.session.prefs.week_numbers, set: |app, on| run(app, "view.weekNumbers", json!({"value": on})) },
        ..WEEK
    },
    Setting {
        label: tl_later!("Reminder for new appointments"),
        words: tl_later!("alert, alarm, snooze, default"),
        kind: Kind::Pick { choices: reminders, set: |app, value| run(app, "file.options", json!({"defaultReminder": value})), few: false },
        ..ITEMS
    },
    Setting {
        label: crate::reading::DELETE_ANSWERED,
        words: tl_later!("invitation, accept, decline"),
        tip: crate::reading::DELETE_ANSWERED_TIP,
        kind: Kind::Switch {
            on: |app| app.session.prefs.delete_answered_requests,
            set: |app, on| run(app, "calendar.deleteAnsweredRequests", json!({"value": on})),
        },
        ..ITEMS
    },
    // The time zone the calendar is shown in, and a second one for its time bar, each with a
    // label for the bar: this computer's own zone unless another is chosen.
    Setting {
        label: tl_later!("Follow this computer's time zone"),
        words: tl_later!("travel, automatic"),
        tip: tl_later!("This computer's, wherever it goes"),
        kind: Kind::Switch {
            on: |app| Zone::named(&app.session.prefs.time_zone).is_none(),
            set: |app, on| {
                // (Switched off, the calendar stays in the zone it is in now, wherever the computer goes.)
                let zone = if on { Value::Null } else { json!(app.session.zone().id()) };
                run(app, "view.timeZone", json!({"zone": zone}));
            },
        },
        ..ZONES
    },
    Setting {
        label: tl_later!("Time zone"),
        words: tl_later!("travel, label, UTC"),
        sub: true,
        kind: Kind::Own(|app, ui, row| {
            let (zone, label) = (app.session.zone(), app.session.prefs.zone_label.clone());
            zone_fields(app, ui, row, zone, &label, ["opt_zone", "label", "zone"]);
        }),
        ..ZONES
    },
    Setting {
        label: tl_later!("Second time zone in the time bar"),
        words: tl_later!("travel, two time zones"),
        kind: Kind::Switch {
            on: |app| zones::second_zone(&app.session).is_some(),
            set: |app, on| {
                let zone = if on { json!("UTC") } else { Value::Null };
                run(app, "view.timeZone", json!({"second": zone}));
            },
        },
        ..ZONES
    },
    Setting {
        label: tl_later!("Second time zone"),
        words: tl_later!("travel, label, UTC"),
        shown: |app| zones::second_zone(&app.session).is_some(),
        sub: true,
        kind: Kind::Own(|app, ui, row| {
            let Some(zone) = zones::second_zone(&app.session) else { return };
            let label = app.session.prefs.second_zone_label.clone();
            zone_fields(app, ui, row, zone, &label, ["opt_second_zone", "secondLabel", "second"]);
        }),
        ..ZONES
    },
];

fn reminders(app: &MailApp) -> Vec<Choice> {
    let now = app.session.prefs.default_reminder;
    let name = |m: Option<u32>| match m {
        None => tl!("None").to_string(),
        Some(0) => tl!("At start time").to_string(),
        Some(m) => crate::dates::duration(i64::from(m)),
    };
    let mut all = vec![None, Some(0), Some(5), Some(10), Some(15), Some(30), Some(60)];
    if !all.contains(&now) {
        all.push(now);
    }
    all.into_iter().map(|m| choice(name(m), m, m == now)).collect()
}

/// From one hour to another, each a drop-down.
fn working_hours(app: &mut MailApp, ui: &mut Ui, row: &Row<'_>) {
    let (from, to, twelve) = (app.session.prefs.work_start, app.session.prefs.work_end, app.session.prefs.twelve_hour);
    let hour = |h: u8| crate::dates::time(h % 24, 0, twelve);
    let names: Vec<String> = (0u8..24).map(hour).collect();
    let room = ((ui.available_width() - 28.0) / 2.0).max(40.0);
    let width = widgets::drop_down_width(ui, names.iter().map(String::as_str)).min(room);
    // (Laid out from the start of the row's end, so that the first hour comes first.)
    let layout = crate::rtl::leading_layout(egui::Align::Center);
    let dash = crate::theme::text_width(ui.painter(), "–", &crate::theme::regular(widgets::SETTING_TEXT), 0.0, row.t.text).ceil();
    ui.allocate_ui_with_layout(egui::vec2(2.0 * width + dash + 16.0, 26.0), layout, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let name = format!("{}: {}", row.label, tl!("Start"));
        widgets::drop_down(ui, "opt_work_start", &name, &hour(from), width, row.tip, |ui| {
            for h in 0u8..to.min(23) {
                if ui.selectable_label(h == from, hour(h)).clicked() {
                    run(app, "file.options", json!({"workStart": h}));
                }
            }
        });
        ui.label(egui::RichText::new("–").font(crate::theme::regular(widgets::SETTING_TEXT)));
        let name = format!("{}: {}", row.label, tl!("End"));
        widgets::drop_down(ui, "opt_work_end", &name, &hour(to), width, row.tip, |ui| {
            for h in from.saturating_add(1)..=24 {
                if ui.selectable_label(h == to, hour(h)).clicked() {
                    run(app, "file.options", json!({"workEnd": h}));
                }
            }
        });
    });
}

/// A time zone's label for the time bar, and the zone; `keys` are its list's id and the two
/// parameters of `view.timeZone`.
fn zone_fields(app: &mut MailApp, ui: &mut Ui, row: &Row<'_>, zone: Zone, label: &str, keys: [&'static str; 3]) {
    // (Both give way in a window too narrow for them.)
    let room = (ui.available_width() - 8.0).max(60.0);
    let label_w = (room * 0.3).min(84.0);
    let list_w = (room - label_w).min(250.0);
    let [id, label_key, zone_key] = keys;
    let layout = crate::rtl::leading_layout(egui::Align::Center);
    ui.allocate_ui_with_layout(egui::vec2(label_w + list_w + 8.0, 26.0), layout, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let mut text = label.to_string();
        let edit = ui.add(egui::TextEdit::singleline(&mut text).hint_text(tl!("Label")).desired_width(label_w).char_limit(24));
        let (now, name) = (text.clone(), format!("{}: {}", row.label, tl!("Label")));
        edit.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, true, name.as_str());
            info.current_text_value = Some(now.clone());
            info
        });
        if crate::text_menu::field(edit).changed() {
            run(app, "view.timeZone", json!({(label_key): text}));
        }
        widgets::drop_down_style(ui);
        // What is typed into the zone's list, kept from frame to frame.
        let query_id = egui::Id::unique(("opt_zone_query", id));
        let mut query = ui.data(|data| data.get_temp::<String>(query_id)).unwrap_or_default();
        if let Some(zone) = crate::zones::picker_called(ui, egui::Id::unique(id), row.label, &app.session, zone, &mut query, list_w) {
            run(app, "view.timeZone", json!({(zone_key): zone.id()}));
        }
        ui.data_mut(|data| data.insert_temp(query_id, query));
    });
}
