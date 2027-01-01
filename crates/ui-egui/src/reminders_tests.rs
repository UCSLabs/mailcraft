// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Reminders window in a window of the system, while the main window has no passes (#771).

use egui::{RawInput, ViewportCommand, pos2, vec2};
use mailcraft_engine::Session;

use super::*;

// Wednesday 2026-10-14 16:00 UTC: the sample has reminders due then.
const NOW: i64 = 1_791_993_600;

fn app() -> MailApp {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), crate::Services::default());
    app.autosave = false;
    app
}

fn screen() -> Option<egui::Rect> {
    Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0)))
}

/// A pass of the main window, logic and layout, as eframe runs it while the window is on screen;
/// answers the Reminders window's own pass, when it has one.
fn main_pass(ctx: &egui::Context, app: &mut MailApp, time: &mut f64) -> Option<std::sync::Arc<egui::DeferredViewportUiCallback>> {
    *time += 1.0 / 60.0;
    let output = ctx.run_ui(RawInput { screen_rect: screen(), time: Some(*time), ..Default::default() }, |ui| {
        let ctx = ui.ctx().clone();
        app.logic(&ctx);
        app.ui(ui);
    });
    let paint = output.viewport_output.get(&viewport()).and_then(|v| v.viewport_ui_cb.clone());
    output.drop_without_applying_deltas();
    paint
}

/// The main window's logic alone, as eframe runs it while the window is minimized and the
/// compositor gives it no frames; answers the commands it sent to the Reminders window.
fn logic_only(ctx: &egui::Context, app: &mut MailApp) -> Vec<ViewportCommand> {
    let mut output = ctx.run_logic(&RawInput::default(), |ctx| app.logic(ctx));
    output.viewport_commands.remove(&viewport()).unwrap_or_default()
}

/// A pass of the Reminders window of its own, with `events`.
fn reminders_pass(ctx: &egui::Context, paint: &egui::DeferredViewportUiCallback, time: &mut f64, events: Vec<egui::Event>) {
    *time += 1.0 / 60.0;
    let mut input = RawInput {
        viewport_id: viewport(),
        screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(420.0, 300.0))),
        time: Some(*time),
        events,
        ..Default::default()
    };
    input.viewports.insert(viewport(), egui::ViewportInfo::default());
    ctx.run_ui(input, |ui| paint(ui)).drop_without_applying_deltas();
}

fn click(ctx: &egui::Context, paint: &egui::DeferredViewportUiCallback, time: &mut f64, pos: egui::Pos2) {
    reminders_pass(ctx, paint, time, vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        let button = egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        reminders_pass(ctx, paint, time, vec![egui::Event::PointerMoved(pos), button]);
    }
}

/// Dismiss in the Reminders window is carried out by the main window's logic alone, with no
/// pass of the main window; and a window no longer wanted is put out of sight the same way.
#[test]
fn a_reminder_is_dismissed_while_the_main_window_has_no_passes() {
    let mut app = app();
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    let mut time = 0.0;
    let mut paint = None;
    for _ in 0..6 {
        paint = main_pass(&ctx, &mut app, &mut time).or(paint);
    }
    let paint = paint.expect("the Reminders window has passes of its own");
    let before = app.reminders.showing.clone();
    assert!(before.len() >= 2, "the sample has reminders due: {before:?}");
    let first = before[0].clone();

    // The main window is minimized from here on: its logic runs, its layout doesn't.
    reminders_pass(&ctx, paint.as_ref(), &mut time, Vec::new());
    let row = lock(&app.reminders.shared).hits.iter().find(|(kind, id, _)| *kind == "reminder" && *id == first.event).map(|h| h.2);
    let row = row.expect("the reminder is laid out in its window");
    let next = lock(&app.reminders.shared).hits.iter().find(|(kind, id, _)| *kind == "reminder" && *id == before[1].event).map(|h| h.2);
    assert_eq!(next.map(|n| n.min.y - row.max.y), Some(GAP), "the cards don't overlap");
    // Dismiss is at the card's right end.
    click(&ctx, paint.as_ref(), &mut time, pos2(row.max.x - 20.0, row.center().y));
    assert_eq!(lock(&app.reminders.shared).actions, [Action::Dismiss(first.event, first.start.iso())]);
    assert!(logic_only(&ctx, &mut app).is_empty());
    assert!(app.ui.dismissed_reminders.contains(&key_of(&app, &first)));
    assert!(!app.reminders.showing.contains(&first));
    // What the window shows follows at once, for its next pass.
    assert_eq!(lock(&app.reminders.shared).rows.len(), before.len() - 1);
    assert!(lock(&app.reminders.shared).actions.is_empty(), "carried out once");

    // Dismiss All: nothing is left to show, and with no pass of the main window to take the
    // window away it is minimized, once.
    lock(&app.reminders.shared).actions.push(Action::DismissAll);
    assert!(logic_only(&ctx, &mut app).is_empty(), "the main window's next pass may yet take it away");
    assert!(app.reminders.showing.is_empty());
    assert_eq!(logic_only(&ctx, &mut app), [ViewportCommand::Minimized(true)]);
    assert!(logic_only(&ctx, &mut app).is_empty());

    // Back on screen, the main window lets it go.
    assert!(main_pass(&ctx, &mut app, &mut time).is_none());
    assert!(!app.reminders.minimized && !app.reminders.on_screen);
}

/// On screen, the main window's pass takes a window no longer wanted away itself: nothing is
/// minimized. And one that was minimized is made afresh when it is wanted again.
#[test]
fn a_window_on_screen_closes_without_being_minimized() {
    let mut app = app();
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    let mut time = 0.0;
    for _ in 0..6 {
        main_pass(&ctx, &mut app, &mut time);
    }
    assert!(app.reminders.on_screen);
    lock(&app.reminders.shared).actions.push(Action::Close);
    // Closed with reminders showing: they are put off.
    assert!(main_pass(&ctx, &mut app, &mut time).is_none());
    assert!(app.reminders.showing.is_empty() && !app.reminders.snoozed.is_empty());
    for _ in 0..3 {
        assert!(logic_only(&ctx, &mut app).is_empty());
        main_pass(&ctx, &mut app, &mut time);
    }
    assert!(!app.reminders.minimized);

    // Asked for again after it was minimized: let go for a pass, then made afresh.
    app.reminders.minimized = true;
    app.reminders.asked_for = true;
    assert!(main_pass(&ctx, &mut app, &mut time).is_none());
    assert!(main_pass(&ctx, &mut app, &mut time).is_some());
    // Its Close with nothing due takes the request back.
    lock(&app.reminders.shared).actions.push(Action::Close);
    assert!(main_pass(&ctx, &mut app, &mut time).is_none());
    assert!(!app.reminders.asked_for);
}

/// A reminder of an item that repeats, opened and dismissed, leaves its occurrence selected; a
/// message opened after it opens, and nothing asks about the reminder's series (#1152). Nor does
/// a new appointment's window, or a draft's.
#[test]
fn a_message_opened_after_a_reminder_opens_without_asking_about_the_series() {
    let mut app = app();
    let daily =
        json!({"title": "Daily sync", "start": "2026-10-12T16:10", "end": "2026-10-12T16:30", "recurrence": {"freq": "daily"}, "reminder": 15});
    let daily = app.execute("calendar.new", daily).unwrap()["id"].as_u64().unwrap();
    refresh(&mut app);
    let due = app.reminders.showing.iter().find(|r| r.event == daily).cloned().expect("the series' reminder is due");
    // Opened from the Reminders window, its form closed, and the reminder dismissed.
    open(&mut app, daily, due.start);
    assert_eq!(app.session.sel.event, Some(daily));
    if let Some(window) = app.windows.of_event(daily) {
        app.execute("ui.closeWindow", json!({"window": window})).unwrap();
    }
    app.dialog = None;
    app.execute("ui.dismissReminder", json!({"all": true})).unwrap();
    assert!(app.reminders.showing.is_empty());
    assert_eq!(app.session.sel.event, Some(daily), "the occurrence is still the selected one");

    // Back in the mail, a message is opened.
    app.execute("view.mail", json!({})).unwrap();
    let message = *app.session.mailbox.messages.keys().next().expect("the sample has mail");
    for params in [json!({"message": message}), json!({"new": "appointment"})] {
        assert!(crate::dialogs::confirmation(&app, "ui.openWindow", &params).is_none(), "nothing asked for {params}");
    }
    app.run("ui.openWindow", json!({"message": message})).unwrap();
    assert!(app.dialog.is_none(), "no question about the series: {:?}", app.dialog.as_ref().map(|d| d.name()));
    assert!(app.windows.of_message(message).is_some(), "the message opened");
    assert!(app.windows.of_event(daily).is_none(), "the reminder's item didn't open again");
    // The appointment itself is still asked about, as it is from the calendar.
    assert!(crate::dialogs::confirmation(&app, "ui.openWindow", &json!({"event": daily})).is_some());
}

#[test]
fn a_dismissed_server_reminder_stays_dismissed_when_a_read_gives_it_a_new_id_here() {
    use mailcraft_model::{Event, Origin};
    use mailcraft_time::DateTime;
    let s = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    let start = DateTime::from_timestamp(NOW, 0);
    let event = Event {
        title: "Exchange reminder".into(),
        start,
        end: start.add_minutes(30),
        reminder_minutes: Some(15),
        uid: "server-uid".into(),
        origin: Origin { account: 1, id: "remote-1".into(), ..Default::default() },
        ..Default::default()
    };
    let mut app = MailApp::new(s, crate::Services::default());
    app.autosave = false;
    let old: Vec<u64> = app.session.mailbox.events.keys().copied().collect();
    for id in old {
        app.session.mailbox.remove_event(id).unwrap();
    }
    let id = app.session.mailbox.add_event(event.clone()).unwrap();
    refresh(&mut app);
    assert!(app.reminders.showing.iter().any(|r| r.event == id));
    assert_eq!(dismiss(&mut app, Some((id, &start.iso()))), 1);
    assert!(app.reminders.showing.is_empty());

    // The same Exchange item read again, now with another local id.
    app.session.mailbox.remove_event(id).unwrap();
    let again = app.session.mailbox.add_event(event).unwrap();
    assert_ne!(again, id);
    refresh(&mut app);
    assert!(app.reminders.showing.is_empty(), "the dismissal follows the server's item, not the local id");
}

/// The sample's events taken out, and `events` put in: their ids here.
fn only(app: &mut MailApp, events: Vec<mailcraft_model::Event>) -> Vec<u64> {
    let old: Vec<u64> = app.session.mailbox.events.keys().copied().collect();
    for id in old {
        app.session.mailbox.remove_event(id).unwrap();
    }
    events.into_iter().map(|e| app.session.mailbox.add_event(e).unwrap()).collect()
}

fn invitation(uid: &str, origin: &str) -> mailcraft_model::Event {
    use mailcraft_time::DateTime;
    let start = DateTime::from_timestamp(NOW, 0);
    mailcraft_model::Event {
        title: "Invited meeting".into(),
        start,
        end: start.add_minutes(30),
        reminder_minutes: Some(15),
        uid: uid.into(),
        origin: mailcraft_model::Origin { account: if origin.is_empty() { 0 } else { 1 }, id: origin.into(), ..Default::default() },
        ..Default::default()
    }
}

/// #2432: a server's event moved to another calendar keeps its dismissal.
#[test]
fn a_dismissed_reminder_stays_dismissed_when_its_event_moves_to_another_calendar() {
    let mut app = app();
    let ids = only(&mut app, vec![invitation("meeting-uid", "remote-1")]);
    let id = ids[0];
    let start = mailcraft_time::DateTime::from_timestamp(NOW, 0).iso();
    refresh(&mut app);
    assert_eq!(dismiss(&mut app, Some((id, &start))), 1);
    assert!(app.reminders.showing.is_empty());
    let other = app.session.mailbox.event(id).unwrap().calendar + 1;
    app.session.mailbox.event_mut(id).unwrap().calendar = other;
    refresh(&mut app);
    assert!(app.reminders.showing.is_empty(), "the move brought the dismissed reminder back");
}

/// #2432: an invitation's UID is the sender's to choose: two kept here only, with the same UID
/// and start, are dismissed one by one.
#[test]
fn local_invitations_sharing_a_uid_are_dismissed_one_by_one() {
    let mut app = app();
    let ids = only(&mut app, vec![invitation("same-uid", ""), invitation("same-uid", "")]);
    let start = mailcraft_time::DateTime::from_timestamp(NOW, 0).iso();
    refresh(&mut app);
    assert_eq!(app.reminders.showing.len(), 2);
    assert_eq!(dismiss(&mut app, Some((ids[0], &start))), 1);
    let left: Vec<u64> = app.reminders.showing.iter().map(|r| r.event).collect();
    assert_eq!(left, vec![ids[1]], "one invitation's dismissal took the other's too");
}

/// Where the texts that start with `start` are drawn.
fn drawn(shapes: &[egui::Shape], start: &str, out: &mut Vec<egui::Rect>) {
    for s in shapes {
        match s {
            egui::Shape::Text(t) if t.galley.text().starts_with(start) => out.push(t.galley.rect.translate(t.pos.to_vec2())),
            egui::Shape::Vec(v) => drawn(v, start, out),
            _ => {}
        }
    }
}

/// A long title keeps clear of how long ago the reminder was, and of Join, in a narrow window as
/// in a wide one: it used to run under "2 hours ago" until the window was widened (#2930).
#[test]
fn a_long_title_keeps_clear_of_how_long_ago() {
    let _language = crate::i18n::RestoreLanguage::hold();
    let day = mailcraft_time::Date::new(2026, 12, 17).unwrap();
    let start = mailcraft_time::DateTime::new(day, 2, 0, 0).unwrap();
    let title = "Medicine Department Morning Report Meeting with a longer name still";
    let reminder =
        Reminder { event: 1, start, end: start, all_day: false, title: title.into(), location: "Conference Room 4th Floor".into(), minutes: -120 };
    let ago = when(-120);
    for join in [None, Some("https://meet.example.com/1".to_string())] {
        for width in [340.0, 420.0, 640.0] {
            let shared = Mutex::new(Shared { rows: vec![Row { reminder: reminder.clone(), join: join.clone() }], ..Default::default() });
            let ctx = egui::Context::default();
            let input = RawInput { screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 200.0))), ..Default::default() };
            let output = ctx.run_ui(input, |ui| paint(ui, egui::ViewportClass::Deferred, &shared));
            let shapes: Vec<egui::Shape> = output.shapes.iter().map(|c| c.shape.clone()).collect();
            output.drop_without_applying_deltas();
            let (mut titles, mut agos) = (Vec::new(), Vec::new());
            drawn(&shapes, "Medicine", &mut titles);
            drawn(&shapes, &ago, &mut agos);
            assert_eq!((titles.len(), agos.len()), (1, 1), "one title and one \"{ago}\" at {width}: {shapes:?}");
            let joins = lock(&shared).hits.iter().find(|h| h.0 == "reminderJoin").map(|h| h.2);
            assert_eq!(joins.is_some(), join.is_some());
            for other in joins.into_iter().chain([agos[0]]) {
                assert!(!titles[0].intersects(other), "at {width} wide, the title at {} runs into {other}", titles[0]);
            }
        }
    }
}

/// How soon a meeting is, and the pin of its place, stop short of Join in the narrowest window,
/// whatever Join is called.
#[test]
fn nothing_runs_under_join_in_any_language() {
    let _language = crate::i18n::RestoreLanguage::hold();
    let day = mailcraft_time::Date::new(2026, 12, 17).unwrap();
    let start = mailcraft_time::DateTime::new(day, 2, 0, 0).unwrap();
    for lang in crate::i18n::Lang::ALL {
        crate::i18n::set_current(lang);
        let reminder = Reminder { event: 1, start, end: start, all_day: false, title: "Call".into(), location: "Room".into(), minutes: -119 };
        let row = Row { reminder, join: Some("https://meet.example.com/1".into()) };
        let shared = Mutex::new(Shared { rows: vec![row], ..Default::default() });
        let ctx = egui::Context::default();
        let input = RawInput { screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(340.0, 200.0))), ..Default::default() };
        let output = ctx.run_ui(input, |ui| paint(ui, egui::ViewportClass::Deferred, &shared));
        let shapes: Vec<egui::Shape> = output.shapes.iter().map(|c| c.shape.clone()).collect();
        output.drop_without_applying_deltas();
        let join = lock(&shared).hits.iter().find(|h| h.0 == "reminderJoin").map(|h| h.2).unwrap();
        // (The card lies under the whole button; the button has its own shapes.)
        let bare = join.shrink(2.0);
        for shape in &shapes {
            let r = shape.visual_bounding_rect();
            let own = join.expand(2.0).contains_rect(r) && matches!(shape, egui::Shape::Rect(_))
                || matches!(shape, egui::Shape::Text(t) if t.galley.text() == tl!("Join"));
            assert!(own || r.contains_rect(bare) || !r.intersects(bare), "{lang:?}: {r} runs under Join at {join}");
        }
    }
}

/// A card's buttons keep clear of each other however narrow the window is: Join joins, and Dismiss,
/// named for screen readers though it shows only a cross, dismisses.
#[test]
fn a_meeting_is_joined_and_dismissed_from_its_card() {
    let mut app = app();
    let mut meeting = invitation("online", "remote-1");
    meeting.title = "A planning meeting with a title far longer than the window is wide".into();
    meeting.location = "A room whose name is every bit as long as the title of the meeting".into();
    let id = only(&mut app, vec![meeting])[0];
    refresh(&mut app);
    let due = app.reminders.showing[0].clone();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let shared = Mutex::new(Shared {
        rows: vec![Row { reminder: due.clone(), join: Some("https://meet.example.org/room".into()) }],
        today: Some(app.session.today()),
        ..Default::default()
    });
    let mut time = 0.0;
    let mut pass = |events: Vec<egui::Event>| {
        time += 1.0 / 60.0;
        let screen_rect = Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(340.0, 150.0)));
        let mut output = ctx.run_ui(RawInput { screen_rect, time: Some(time), events, ..Default::default() }, |ui| {
            paint(ui, egui::ViewportClass::Deferred, &shared);
        });
        let named = output.platform_output.accesskit_update.take().map(|u| format!("{:?}", u.nodes)).unwrap_or_default();
        output.drop_without_applying_deltas();
        named
    };
    pass(Vec::new());
    let named = pass(Vec::new());
    assert!(named.contains("\"Dismiss\"") && named.contains("\"Join\""), "{named}");
    let rect = |kind: &str| lock(&shared).hits.iter().find(|h| h.0 == kind && h.1 == id).map(|h| h.2).unwrap();
    let (row, join) = (rect("reminder"), rect("reminderJoin"));
    let dismiss = pos2(row.max.x - 23.0, row.center().y);
    assert!(row.contains_rect(join) && !join.contains(dismiss), "{row:?} {join:?}");
    for pos in [join.center(), dismiss] {
        pass(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let button = egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            pass(vec![button]);
        }
    }
    assert_eq!(lock(&shared).actions, [Action::Join(id), Action::Dismiss(id, due.start.iso())]);
}

#[test]
fn a_card_names_the_days_about_today() {
    let day = |d: u8| mailcraft_time::Date::new(2026, 10, d).unwrap();
    let said: Vec<String> = [12, 13, 14, 15, 16].iter().map(|d| day_label(day(*d), Some(day(14)))).collect();
    assert_eq!(said, ["Oct 12", "Yesterday", "Today", "Tomorrow", "Oct 16"]);
}

#[test]
fn overdue_calendar_reminders_stay_until_dismissed_only_when_enabled() {
    for keep in [false, true] {
        let mut app = app();
        let event = invitation("raised", "");
        let start = event.start.iso();
        let id = only(&mut app, vec![event.clone()])[0];
        let saved = app.execute("file.options", json!({"keepCalendarReminders": keep})).unwrap();
        assert_eq!(saved.get("keepCalendarReminders").and_then(serde_json::Value::as_bool).unwrap_or_default(), keep);
        refresh(&mut app);
        assert_eq!(app.reminders.showing.len(), 1);
        app.session.clock.now = Some(NOW + 2 * 86_400);
        let never_raised = app.session.mailbox.add_event(event).unwrap();
        refresh(&mut app);
        assert!(!app.reminders.showing.iter().any(|r| r.event == never_raised));
        assert_eq!(app.reminders.showing.len(), usize::from(keep));
        if keep {
            assert_eq!(app.reminders.showing[0].event, id);
            assert!(app.reminders.showing[0].minutes < -1_440);
            assert_eq!(dismiss(&mut app, Some((id, &start))), 1);
            assert!(app.reminders.raised.is_empty());
            assert!(app.reminders.showing.is_empty());
        }
    }
}

#[test]
fn a_snoozed_calendar_reminder_can_return_after_the_usual_window() {
    let mut app = app();
    app.session.prefs.keep_calendar_reminders = true;
    let event = invitation("snoozed", "");
    let start = event.start.iso();
    let id = only(&mut app, vec![event])[0];
    refresh(&mut app);
    assert_eq!(snooze(&mut app, Some((id, &start)), 2 * 1_440), 1);
    assert!(app.reminders.showing.is_empty());
    assert_eq!(app.reminders.raised.len(), 1);
    app.session.clock.now = Some(NOW + 2 * 86_400);
    // Expire the same snooze on the UI's clock without waiting two days.
    let key = key(&app, id, &start);
    app.reminders.snoozed.insert(key, now_ms() - 1.0);
    refresh(&mut app);
    assert_eq!(app.reminders.showing.len(), 1);
    assert_eq!(app.reminders.showing[0].event, id);
    app.session.mailbox.event_mut(id).unwrap().reminder_minutes = None;
    refresh(&mut app);
    assert!(app.reminders.raised.is_empty());
    assert!(app.reminders.showing.is_empty());
}

#[test]
fn dismissing_a_retained_occurrence_leaves_the_next_occurrence() {
    let mut app = app();
    app.session.prefs.keep_calendar_reminders = true;
    only(&mut app, Vec::new());
    let id = app
        .execute(
            "calendar.new",
            json!({
                "title": "Weekly check",
                "start": "2026-10-14T16:00",
                "end": "2026-10-14T16:30",
                "recurrence": {"freq": "weekly"},
                "reminder": 15
            }),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    refresh(&mut app);
    let first = app.reminders.showing[0].start.iso();
    app.session.clock.now = Some(NOW + 7 * 86_400);
    refresh(&mut app);
    assert_eq!(app.reminders.showing.len(), 2);
    assert_eq!(dismiss(&mut app, Some((id, &first))), 1);
    assert_eq!(app.reminders.showing.len(), 1);
    assert_eq!(app.reminders.showing[0].event, id);
    assert_ne!(app.reminders.showing[0].start.iso(), first);
}

#[test]
fn the_calendar_reminder_preference_is_optional_in_saved_settings() {
    let old: crate::UiState = serde_json::from_value(json!({"options": {}})).unwrap();
    assert!(!old.options.keep_calendar_reminders);
    let mut app = app();
    app.execute("file.options", json!({"keepCalendarReminders": true})).unwrap();
    let saved: crate::UiState = serde_json::from_value(serde_json::to_value(app.prefs()).unwrap()).unwrap();
    assert!(saved.options.keep_calendar_reminders);
}

#[test]
fn a_new_reminder_is_shown_even_when_the_retained_list_is_full() {
    let mut app = app();
    app.session.prefs.keep_calendar_reminders = true;
    only(&mut app, Vec::new());
    let mut now = NOW;
    for _ in 0..4 {
        app.session.clock.now = Some(now);
        let mut event = invitation("filling the retained list", "");
        event.start = mailcraft_time::DateTime::from_timestamp(now, 0);
        event.end = event.start.add_minutes(30);
        for _ in 0..100 {
            let _ = app.session.mailbox.add_event(event.clone()).unwrap();
        }
        refresh(&mut app);
        now += 2 * 86_400;
    }
    assert_eq!(app.reminders.raised.len(), MAX_RAISED);
    app.session.clock.now = Some(now);
    let mut event = invitation("new while full", "");
    event.start = mailcraft_time::DateTime::from_timestamp(NOW - 3600, 0);
    event.end = mailcraft_time::DateTime::from_timestamp(now + 1800, 0);
    let id = app.session.mailbox.add_event(event).unwrap();
    refresh(&mut app);
    assert_eq!(app.reminders.raised.len(), MAX_RAISED);
    assert_eq!(app.reminders.showing.len(), MAX_RAISED + 1);
    assert!(app.reminders.showing.iter().any(|r| r.event == id));
    assert_eq!(dismiss(&mut app, None), MAX_RAISED + 1);
    refresh(&mut app);
    assert!(app.reminders.showing.is_empty());
    assert!(app.reminders.raised.is_empty());
}

#[test]
fn replacing_a_mailbox_forgets_its_retained_occurrences() {
    let mut app = app();
    app.session.prefs.keep_calendar_reminders = true;
    let id = only(&mut app, vec![invitation("same id in another mailbox", "")])[0];
    refresh(&mut app);
    assert!(app.reminders.showing.iter().any(|r| r.event == id));
    app.session.clock.now = Some(NOW + 2 * 86_400);
    refresh(&mut app);
    assert!(app.reminders.showing.iter().any(|r| r.event == id));
    let refused: Result<(), ()> = app.session.all_or_nothing(|s| {
        s.replace_mailbox(s.mailbox.clone(), None);
        Err(())
    });
    assert!(refused.is_err());
    refresh(&mut app);
    assert!(app.reminders.showing.iter().any(|r| r.event == id));
    app.session.replace_mailbox(app.session.mailbox.clone(), None);
    refresh(&mut app);
    assert!(app.reminders.raised.is_empty());
    assert!(app.reminders.showing.is_empty());
}

/// Carried to another time zone with the window minimized, the calendar is read by the new clock
/// before its server is told anything or a download is taken in.
#[test]
fn a_minimized_window_follows_the_time_zone() {
    let mut app = app();
    let zone = |name: &str| mailcraft_time::Zone::named(name);
    (app.session.clock.offset, app.session.clock.zone) = (None, zone("America/Chicago"));
    app.session.settle_zone();
    let made = app.execute("calendar.new", json!({"title": "Lunch", "start": "2026-10-13T12:00", "end": "2026-10-13T13:00"})).unwrap();
    let lunch = made["id"].as_u64().unwrap();
    app.session.clock.zone = zone("Europe/London");
    logic_only(&egui::Context::default(), &mut app);
    assert_eq!(app.session.mailbox.zone, "Europe/London");
    assert_eq!(app.session.mailbox.event(lunch).unwrap().start.hour, 18);
}

#[test]
fn a_retained_occurrence_follows_an_edit_but_not_a_reschedule() {
    let mut app = app();
    app.session.prefs.keep_calendar_reminders = true;
    only(&mut app, Vec::new());
    let series = app
        .execute(
            "calendar.new",
            json!({
                "title":"Weekly", "start":"2026-10-14T16:00", "end":"2026-10-14T16:30",
                "recurrence":{"freq":"weekly"}, "reminder":15
            }),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    refresh(&mut app);
    app.session.clock.now = Some(NOW + 2 * 86_400);
    let id = app
        .execute(
            "calendar.edit",
            json!({
                "id":series,"occurrence":"2026-10-14","title":"Updated","location":"Main hall"
            }),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    refresh(&mut app);
    assert_eq!(app.reminders.showing.len(), 1);
    let r = &app.reminders.showing[0];
    assert_eq!((r.event, r.title.as_str(), r.location.as_str()), (id, "Updated", "Main hall"));
    app.execute("edit.undo", json!({})).unwrap();
    refresh(&mut app);
    assert_eq!(app.reminders.showing.len(), 1);
    assert_eq!(app.reminders.showing[0].event, series);
    assert_eq!(app.reminders.showing[0].title, "Weekly");
    app.execute("edit.redo", json!({})).unwrap();
    refresh(&mut app);
    assert_eq!(app.reminders.showing[0].event, id);
    app.execute("calendar.delete", json!({"id":series,"scope":"series"})).unwrap();
    refresh(&mut app);
    assert_eq!(app.reminders.showing[0].event, id);
    app.execute("calendar.edit", json!({"id":id,"start":"2026-10-14T17:00","end":"2026-10-14T17:30"})).unwrap();
    refresh(&mut app);
    assert!(app.reminders.showing.is_empty());
}

#[test]
fn an_overdue_reminder_follows_the_display_zone() {
    let mut app = app();
    app.session.prefs.keep_calendar_reminders = true;
    only(&mut app, Vec::new());
    (app.session.clock.offset, app.session.clock.zone) = (None, mailcraft_time::Zone::named("America/Chicago"));
    app.session.settle_zone();
    app.execute("calendar.new", json!({"title":"Lunch", "start":"2026-10-14T11:00","end":"2026-10-14T12:00","reminder":15})).unwrap();
    refresh(&mut app);
    assert_eq!(app.reminders.showing.len(), 1);
    app.session.clock.now = Some(NOW + 2 * 86_400);
    app.session.clock.zone = mailcraft_time::Zone::named("Europe/London");
    app.session.settle_zone();
    refresh(&mut app);
    assert_eq!(app.reminders.showing.len(), 1);
    assert_eq!(app.reminders.showing[0].start.hour, 17);
}

#[test]
fn server_confirmation_keeps_the_snooze_and_announcement_key() {
    let mut app = app();
    app.session.prefs.keep_calendar_reminders = true;
    only(&mut app, Vec::new());
    let id = app.execute("calendar.new", json!({"title":"Lunch","start":"2026-10-14T16:00","end":"2026-10-14T16:30","reminder":15})).unwrap()["id"]
        .as_u64()
        .unwrap();
    refresh(&mut app);
    let start = app.reminders.showing[0].start.iso();
    let before = key(&app, id, &start);
    assert_eq!(snooze(&mut app, Some((id, &start)), 10), 1);
    app.reminders.announced.insert(before.clone());
    app.session.mailbox.event_mut(id).unwrap().origin.id = "confirmed".into();
    let after = key(&app, id, &start);
    assert_ne!(before, after);
    refresh(&mut app);
    assert!(app.reminders.showing.is_empty());
    assert!(app.reminders.snoozed.contains_key(&after));
    assert!(app.reminders.announced.contains(&after));
    assert!(!app.reminders.announced.contains(&before));
}

#[test]
fn a_new_snooze_before_refresh_supersedes_the_pre_confirmation_deadline() {
    let mut app = app();
    app.session.prefs.keep_calendar_reminders = true;
    only(&mut app, Vec::new());
    let id = app.execute("calendar.new", json!({"title":"Lunch","start":"2026-10-14T16:00","end":"2026-10-14T16:30","reminder":15})).unwrap()["id"]
        .as_u64()
        .unwrap();
    refresh(&mut app);
    let start = app.reminders.showing[0].start.iso();
    let before = key(&app, id, &start);
    assert_eq!(snooze(&mut app, Some((id, &start)), 10), 1);
    app.session.mailbox.event_mut(id).unwrap().origin.id = "confirmed".into();
    let after = key(&app, id, &start);
    let earliest = now_ms() + 60.0 * 60_000.0;
    assert_eq!(snooze(&mut app, Some((id, &start)), 60), 1);
    assert!(app.reminders.snoozed[&after] >= earliest);
    assert!(!app.reminders.snoozed.contains_key(&before));
    assert!(!app.reminders.announced.contains(&after));
}

#[test]
fn dismiss_all_keeps_due_occurrences_beyond_the_first_hundred() {
    let mut app = app();
    app.session.prefs.keep_calendar_reminders = true;
    only(&mut app, Vec::new());
    // Each batch sorts ahead of the preceding one. The final batch is due
    // but does not fit in the retained list.
    for batch in 0..5 {
        let mut event = invitation("still due", "");
        event.start = mailcraft_time::DateTime::from_timestamp(NOW - batch * 3600, 0);
        event.end = event.start.add_minutes(30);
        for _ in 0..100 {
            app.session.mailbox.add_event(event.clone()).unwrap();
        }
        refresh(&mut app);
    }
    assert_eq!(dismiss(&mut app, None), 500);
    // A later dismissal of an expired reminder must not displace a due one.
    app.ui.dismissed_reminders.push("expired".into());
    dismiss(&mut app, None);
    assert_eq!(app.ui.dismissed_reminders.len(), 500);
    assert!(!app.ui.dismissed_reminders.iter().any(|k| k == "expired"));
    for hour in 21..=24 {
        app.session.clock.now = Some(NOW + hour * 3600);
        refresh(&mut app);
        assert!(app.reminders.showing.is_empty());
    }
}

#[test]
fn dismiss_before_refresh_follows_a_split_calendar_occurrence() {
    for (days, full) in [(0, false), (0, true), (2, true)] {
        let mut app = app();
        if full {
            app.ui.dismissed_reminders = (0..REMEMBERED).map(|id| format!("expired-{id}")).collect();
        }
        app.session.prefs.keep_calendar_reminders = true;
        only(&mut app, Vec::new());
        let series = app
            .execute(
                "calendar.new",
                json!({
                    "title":"Weekly","start":"2026-10-14T16:00","end":"2026-10-14T16:30","recurrence":{"freq":"weekly"},"reminder":15
                }),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        refresh(&mut app);
        let start = app.reminders.showing[0].start.iso();
        app.session.clock.now = Some(NOW + days * 86_400);
        let id = app.execute("calendar.edit", json!({"id":series,"occurrence":"2026-10-14","title":"Updated"})).unwrap()["id"].as_u64().unwrap();
        let result = app.execute("ui.dismissReminder", json!({"event":series,"occurrence":start})).unwrap();
        assert_eq!(result["dismissed"], 1);
        assert!(app.reminders.showing.is_empty());
        assert!(app.reminders.raised.is_empty());
        assert!(app.ui.dismissed_reminders.contains(&key(&app, id, &start)));
        assert!(app.ui.dismissed_reminders.contains(&key(&app, series, &start)));
        assert_eq!(app.ui.dismissed_reminders.len(), if full { REMEMBERED } else { 2 });
        for command in ["edit.undo", "edit.redo"] {
            app.execute(command, json!({})).unwrap();
            refresh(&mut app);
            assert!(app.reminders.showing.is_empty(), "{command}");
        }
    }
}
