// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options › Calendar: which days of the week are working days, and from when to when
//! each is (#2831). A day has the usual working hours (the row above) until it is given others.

use egui::Ui;
use mailcraft_engine::cmd::calendar_settings::own_hours;
use mailcraft_time::Weekday;
use serde_json::json;

use crate::MailApp;

const DAY_MINUTES: u16 = 24 * 60;

/// A line for each day of the week, in the order of the week as it is counted here.
pub(crate) fn rows(app: &mut MailApp, ui: &mut Ui) {
    let prefs = app.session.prefs.clone();
    let clock =
        |minutes: u16| crate::dates::time(u8::try_from(minutes / 60 % 24).unwrap_or(0), u8::try_from(minutes % 60).unwrap_or(0), prefs.twelve_hour);
    let iso = |minutes: u16| format!("{:02}:{:02}", minutes / 60, minutes % 60);
    for n in 0..7u8 {
        let day = Weekday::from_index(i64::from(prefs.week_start.index()) + i64::from(n));
        let mut works = prefs.work_days.contains(&day);
        let usual = (u16::from(prefs.work_start) * 60, u16::from(prefs.work_end) * 60);
        let (start, end) = own_hours(&prefs, day).map_or(usual, |own| (own.start, own.end));
        crate::backstage::row(ui, if n == 0 { tl!("Working days") } else { "" }, |ui| {
            // (The last working day stays one: a week without any has no Work Week.)
            let only = works && prefs.work_days.len() == 1;
            let width = ui.available_width();
            let tick = ui.add_enabled(!only, egui::Checkbox::new(&mut works, tl!(day.name())));
            if tick.changed() {
                let days: Vec<&str> =
                    Weekday::ALL.iter().filter(|d| if **d == day { works } else { prefs.work_days.contains(d) }).map(|d| d.name()).collect();
                let _ = app.run("file.options", json!({"workDays": days}));
            }
            if !prefs.work_days.contains(&day) {
                return;
            }
            // (The times stand under one another, whatever the days are called.)
            ui.add_space((130.0 - (width - ui.available_width())).max(0.0));
            let mut chosen = None;
            // One of the two times, named for a screen reader by its day.
            let mut time = |ui: &mut Ui, id: &str, name: &str, now: u16, from: u16, to: u16| {
                let combo = egui::ComboBox::from_id_salt((id, n)).width(80.0).selected_text(clock(now)).show_ui(ui, |ui| {
                    for at in (0..=48u16).map(|half| half * 30).filter(|at| (from..=to).contains(at)) {
                        if ui.selectable_label(at == now, clock(at)).clicked() {
                            chosen = Some(if id == "opt_day_start" { (at, end) } else { (start, at) });
                        }
                    }
                });
                combo.response.widget_info(|| {
                    let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, true, format!("{}: {name}", tl!(day.name())));
                    info.current_text_value = Some(clock(now));
                    info
                });
            };
            time(ui, "opt_day_start", tl!("Start"), start, 0, end.saturating_sub(1));
            ui.label("–");
            time(ui, "opt_day_end", tl!("End"), end, start.saturating_add(1), DAY_MINUTES);
            if let Some((start, end)) = chosen {
                let _ = app.run("file.options", json!({"workHours": {day.name(): [iso(start), iso(end)]}}));
            }
        });
    }
}
