// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A reminder dismissed or snoozed in Outlook, and how it rests here (#2860). The server's side is
//! written out by hand, as `mailcraft-net` brings it from Microsoft Graph; everyone and everything
//! is invented.

use mailcraft_model::remote::{EventCheck, EventResult, EventsDownload, RemoteEvent};
use mailcraft_model::remote_reminders::{MAX_REMINDERS_SETTLED, ReminderAction, ReminderDo, ReminderState};
use mailcraft_model::{Freq, Id, Mailbox, Recurrence};
use mailcraft_time::Timestamp;
use serde_json::json;

use super::tests::{OFFSET, Rig, answer, at, now, october, rig, run};
use crate::Session;
use crate::cmd::remote::{apply_event_outcomes, apply_events, event_upload, events_waiting};
use crate::cmd::view::{UpcomingFor, due_reminders, upcoming_reminders};

const ONCE: &str = "AAMkOnce-1=";
const SERIES: &str = "AAMkSeries-1=";

/// The server's word that `event` reminds next at `signal`, asked for now.
fn says(event: &str, signal: Timestamp) -> ReminderState {
    ReminderState { event: event.into(), signal, zone: "UTC".into(), read_at: now() + 1 }
}

/// October comes down again, with `states`.
fn comes_down(s: &mut Session, account: Id, states: &[ReminderState]) {
    apply_events(s, &EventsDownload { reminders: states.to_vec(), ..october(account, None) }).unwrap();
}

/// The titles of the server's reminders that are due and don't rest (not the walk's, which no
/// server keeps).
fn due(s: &Session) -> Vec<String> {
    let mut due: Vec<String> = due_reminders(s, s.local_now()).into_iter().map(|r| r.title).filter(|title| title != "Walk").collect();
    due.sort();
    due
}

#[test]
fn what_is_due_is_asked_about_and_nothing_else() {
    let Rig { mut s, account, once, .. } = rig();
    let asked = |s: &Session| s.calendar_asks(account, true, None).into_iter().flat_map(|ask| ask.reminders).collect::<Vec<_>>();
    // (The walk is this computer's own.)
    run(&mut s, "calendar.new", json!({"title": "Tea", "start": "2026-10-14T09:00", "end": "2026-10-14T10:00", "reminder": 15}));
    let mut both = asked(&s);
    both.sort();
    assert_eq!(both, [ONCE, SERIES]);
    // Put off, it may have been dismissed in Outlook since; dismissed, there is nothing to ask.
    run(&mut s, "calendar.snoozeReminder", json!({"event": once, "minutes": 10}));
    assert_eq!(asked(&s).len(), 2);
    run(&mut s, "calendar.dismissReminder", json!({"event": once}));
    assert_eq!(asked(&s), [SERIES]);
    // Nothing is due in the evening of the day after; nor is an account asked that isn't Microsoft's.
    s.clock.now = Some(at(10, 15, 23, 0));
    assert!(asked(&s).is_empty());
    s.clock.now = Some(now());
    s.mailbox.accounts.iter_mut().find(|a| a.id == account).unwrap().oauth = None;
    assert!(asked(&s).is_empty());
}

#[test]
fn a_reminder_snoozed_in_outlook_waits_until_its_new_time() {
    let Rig { mut s, account, .. } = rig();
    assert_eq!(due(&s), ["Budget review", "Stand-up"]);
    let events = s.mailbox.events.clone();
    let states = [says(ONCE, now() + 600), says(SERIES, now() + 300)];
    comes_down(&mut s, account, &states);
    assert!(due(&s).is_empty(), "{:?}", s.mailbox.reminders_settled);
    assert_eq!(s.mailbox.events, events, "nothing of an event changes");
    assert!(s.mailbox.reminder_actions.is_empty() && !s.can_undo(), "the server is told nothing, and it is no step to undo");
    // Said again, nothing changes.
    let (rev, kept) = (s.rev(), s.mailbox.reminders_settled.clone());
    comes_down(&mut s, account, &states);
    assert_eq!((s.rev(), &s.mailbox.reminders_settled), (rev, &kept));
    // They come up again when Outlook has them do, each at its own time.
    s.clock.now = Some(now() + 300);
    assert_eq!(due(&s), ["Stand-up"]);
    s.clock.now = Some(now() + 600);
    assert_eq!(due(&s), ["Budget review", "Stand-up"]);
    // Snoozed there once more, and for less than before.
    for (minutes, waits) in [(60, true), (20, true), (10, false)] {
        let state = ReminderState { read_at: now() + 700 - minutes, ..says(ONCE, now() + minutes * 60) };
        comes_down(&mut s, account, &[state]);
        assert_eq!(due(&s).len(), if waits { 1 } else { 2 }, "{minutes}");
    }
}

#[test]
fn a_reminder_dismissed_in_outlook_goes_and_the_next_occurrences_comes_up() {
    let Rig { mut s, account, .. } = rig();
    // A series reminds next at Friday's occurrence; Budget review has no reminder any more, which
    // comes with the event itself.
    let mut said = october(account, None);
    said.events[0].reminder_minutes = None;
    said.reminders = vec![says(SERIES, at(10, 16, 12, 45))];
    apply_events(&mut s, &said).unwrap();
    assert!(due(&s).is_empty());
    let [kept] = s.mailbox.reminders_settled.as_slice() else { panic!("{:?}", s.mailbox.reminders_settled) };
    assert_eq!((kept.action, kept.start), (ReminderDo::Dismiss, at(10, 14, 13, 0)));
    s.clock.now = Some(at(10, 16, 12, 45));
    let r = due_reminders(&s, s.local_now());
    assert_eq!(due(&s), ["Stand-up"]);
    assert_eq!(r.iter().map(|r| (r.title.as_str(), r.start.iso())).collect::<Vec<_>>(), [("Stand-up", "2026-10-16T09:00:00".to_string())]);
    // The last one there is, or one Outlook has remind in the year 4501: gone as well.
    comes_down(&mut s, account, &[ReminderState { read_at: at(10, 16, 12, 46), ..says(SERIES, 79_873_084_800) }]);
    assert!(due(&s).is_empty());
}

#[test]
fn a_time_that_wasnt_moved_on_or_makes_no_sense_leaves_every_reminder() {
    let Rig { mut s, account, .. } = rig();
    let before = s.mailbox.clone();
    let good = says(ONCE, now() + 600);
    for states in [
        vec![],
        // As the reminders were set, to the minute, or earlier.
        vec![says(ONCE, at(10, 14, 12, 45)), says(SERIES, at(10, 14, 12, 45) + 59)],
        vec![says(ONCE, at(10, 14, 12, 0)), says(SERIES, at(10, 12, 12, 45))],
        vec![says(ONCE, 0), says(ONCE, -1), says(SERIES, Timestamp::MIN)],
        // A host that doesn't say when it asked; events that aren't here.
        vec![ReminderState { read_at: 0, ..good.clone() }],
        vec![says("", now() + 600), says("AAMkElse-1=", now() + 600), says("user:bo@example.org", now() + 600)],
    ] {
        comes_down(&mut s, account, &states);
        assert_eq!(due(&s), ["Budget review", "Stand-up"], "{states:?}");
        assert_eq!(s.mailbox.reminders_settled, [], "{states:?}");
    }
    assert_eq!(s.mailbox.events, before.events);
    // Any number at all is taken without a panic.
    for signal in [Timestamp::MAX, Timestamp::MIN, 1, -1] {
        let zones =
            ["", "Mars", "Pacific Standard Time"].map(|zone| ReminderState { signal, zone: zone.into(), read_at: Timestamp::MAX, ..good.clone() });
        comes_down(&mut s, account, &zones);
    }
    // An answer the calendar's own events didn't come with is not taken in at all.
    let stranger = EventsDownload { email: "bo@example.org".into(), reminders: vec![good], ..october(account, None) };
    let Rig { mut s, .. } = rig();
    assert!(apply_events(&mut s, &stranger).is_err());
    assert_eq!(due(&s).len(), 2);
}

#[test]
fn what_the_owner_did_here_since_the_server_was_asked_counts() {
    let Rig { mut s, account, once, .. } = rig();
    let named = json!({"event": once});
    // Dismissed here: whatever the server says, then or later, it doesn't come back.
    run(&mut s, "calendar.dismissReminder", named.clone());
    assert_eq!(due(&s), ["Stand-up"]);
    let told = answer(&s, account, EventResult::Done);
    for signal in [now() + 60, at(10, 14, 12, 45)] {
        comes_down(&mut s, account, &[says(ONCE, signal)]);
        assert_eq!(due(&s), ["Stand-up"]);
        apply_event_outcomes(&mut s, &told).unwrap();
    }
    comes_down(&mut s, account, &[says(ONCE, now() + 60)]);
    s.clock.now = Some(now() + 120);
    assert_eq!(due(&s), ["Stand-up"]);

    // Put off here for an hour while the server's answer (ten minutes, from Outlook) was on its way.
    let Rig { mut s, account, once, .. } = rig();
    run(&mut s, "calendar.snoozeReminder", json!({"event": once, "minutes": 60}));
    let until = |s: &Session| s.mailbox.reminders_settled.iter().find(|kept| kept.remote == ONCE).map(|kept| kept.until);
    comes_down(&mut s, account, &[says(ONCE, now() + 600)]);
    assert_eq!(until(&s), Some(now() + 3_600), "the server is yet to be told");
    let told = answer(&s, account, EventResult::Done);
    apply_event_outcomes(&mut s, &told).unwrap();
    comes_down(&mut s, account, &[ReminderState { read_at: now(), ..says(ONCE, now() + 600) }]);
    assert_eq!(until(&s), Some(now() + 3_600), "asked before");
    // A server that is behind, with the time it had, or one that has passed.
    for signal in [at(10, 14, 12, 45), now() - 60] {
        comes_down(&mut s, account, &[says(ONCE, signal)]);
        assert_eq!(until(&s), Some(now() + 3_600));
    }
    // The same minute is no other time.
    comes_down(&mut s, account, &[says(ONCE, now() + 3_600 + 30)]);
    assert_eq!(until(&s), Some(now() + 3_600));
    // Snoozed in Outlook since, that is the word that counts.
    comes_down(&mut s, account, &[ReminderState { read_at: now() + 2, ..says(ONCE, now() + 600) }]);
    assert_eq!(until(&s), Some(now() + 600));
}

#[test]
fn a_reminder_set_anew_in_outlook_comes_up_again() {
    let Rig { mut s, account, .. } = rig();
    comes_down(&mut s, account, &[says(ONCE, now() + 3_600)]);
    assert_eq!(due(&s), ["Stand-up"]);
    comes_down(&mut s, account, &[ReminderState { read_at: now() + 5, ..says(ONCE, at(10, 14, 12, 45)) }]);
    assert_eq!(due(&s), ["Budget review", "Stand-up"]);
}

#[test]
fn an_event_moved_since_reminds_at_its_new_time() {
    let Rig { mut s, account, .. } = rig();
    // Moved in Outlook by a quarter of an hour. This download still has the old start of both: they
    // wait until the server's time, and with the new start they are due as that says.
    comes_down(&mut s, account, &[says(ONCE, at(10, 14, 13, 0)), says(SERIES, at(10, 16, 12, 45))]);
    assert!(due(&s).is_empty());
    let mut moved = october(account, Some(14));
    moved.events[0].start += 900;
    moved.events[0].end += 900;
    apply_events(&mut s, &moved).unwrap();
    s.clock.now = Some(at(10, 14, 12, 59));
    assert!(due(&s).is_empty());
    s.clock.now = Some(at(10, 14, 13, 0));
    assert_eq!(due(&s), ["Budget review"]);
    // The occurrence of the stand-up put off by an hour on its own, dismissed as it was before.
    s.clock.now = Some(at(10, 14, 13, 45));
    assert_eq!(due(&s), ["Budget review", "Stand-up"]);
    // Asked about as its series; dismissed at its new time, it goes.
    let asks = s.calendar_asks(account, true, None);
    assert!(asks[0].reminders.contains(&SERIES.to_string()), "{asks:?}");
    let dismissed = ReminderState { read_at: at(10, 14, 13, 46), ..says(SERIES, at(10, 16, 12, 45)) };
    apply_events(&mut s, &EventsDownload { reminders: vec![dismissed], ..moved }).unwrap();
    assert_eq!(due(&s), ["Budget review"]);
}

#[test]
fn a_change_that_waits_is_not_what_the_servers_time_is_about() {
    let Rig { mut s, account, once, .. } = rig();
    run(&mut s, "calendar.edit", json!({"id": once, "start": "2026-10-14T09:05", "end": "2026-10-14T09:35"}));
    assert!(!s.mailbox.event_changes.is_empty());
    comes_down(&mut s, account, &[says(ONCE, now() + 3_600)]);
    assert_eq!(due(&s), ["Budget review", "Stand-up"]);
}

#[test]
fn a_whole_day_begins_where_it_was_made() {
    // Thursday, in Auckland (13 hours ahead), Los Angeles and nowhere; fifteen minutes before.
    for (zone, midnight) in [("New Zealand Standard Time", at(10, 14, 11, 0)), ("America/Los_Angeles", at(10, 15, 7, 0)), ("Mars", at(10, 15, 0, 0))]
    {
        let Rig { mut s, account, .. } = rig();
        let fair = RemoteEvent {
            id: "AAMkFair-1=".into(),
            title: "Fair".into(),
            all_day: true,
            start: at(10, 15, 0, 0),
            end: at(10, 16, 0, 0),
            reminder_minutes: Some(15),
            ..Default::default()
        };
        let download = EventsDownload { events: vec![fair], ..october(account, None) };
        apply_events(&mut s, &download).unwrap();
        // Eight in the morning here of that day.
        s.clock.now = Some(at(10, 15, 12, 0));
        let said = |signal: Timestamp, read_at: Timestamp| ReminderState { zone: zone.into(), read_at, ..says("AAMkFair-1=", signal) };
        let fair = |s: &Session| due(s).iter().any(|title| title == "Fair");
        let take = |s: &mut Session, state: ReminderState| {
            apply_events(s, &EventsDownload { reminders: vec![state], ..download.clone() }).unwrap();
        };
        take(&mut s, said(midnight - 900, at(10, 15, 12, 1)));
        assert!(fair(&s), "{zone}: as it was set");
        take(&mut s, said(at(10, 15, 13, 0), at(10, 15, 12, 2)));
        assert_eq!(fair(&s), zone == "Mars", "{zone}: snoozed; of a zone nobody knows nothing is taken");
        s.clock.now = Some(at(10, 15, 13, 0));
        assert!(fair(&s), "{zone}");
    }
}

#[test]
fn what_rests_outlasts_a_restart_and_an_undo_and_goes_with_its_account() {
    let Rig { mut s, account, series, .. } = rig();
    run(&mut s, "calendar.snoozeReminder", json!({"event": series, "occurrence": "2026-10-14T09:00", "minutes": 10}));
    run(&mut s, "calendar.new", json!({"title": "Tea", "start": "2026-10-20T16:00", "end": "2026-10-20T16:30"}));
    comes_down(&mut s, account, &[says(ONCE, now() + 300)]);
    run(&mut s, "edit.undo", json!({}));
    assert!(due(&s).is_empty() && s.mailbox.reminders_settled.len() == 2);
    // The mailbox opened again.
    let mut file = serde_json::to_value(&s.mailbox).unwrap();
    file["remindersSettled"].as_array_mut().unwrap().push(json!("not one"));
    let again: Mailbox = serde_json::from_value(file).unwrap();
    let mut again = Session::at(again, now() + 60, OFFSET);
    assert!(due(&again).is_empty());
    again.clock.now = Some(now() + 600);
    assert_eq!(due(&again), ["Budget review", "Stand-up"]);
    // No more of them than there may be, and none without its account.
    let filler = |n: usize| ReminderAction { account, remote: format!("AAMkOther-{n}="), ..Default::default() };
    again.mailbox.reminders_settled = (0..MAX_REMINDERS_SETTLED + 9).map(filler).collect();
    comes_down(&mut again, account, &[ReminderState { read_at: now() + 700, ..says(ONCE, now() + 3_600) }]);
    assert_eq!(again.mailbox.reminders_settled.len(), MAX_REMINDERS_SETTLED);
    assert_eq!(again.mailbox.reminders_settled.last().unwrap().remote, ONCE);
    again.mailbox.remove_account(account).unwrap();
    assert!(again.mailbox.reminders_settled.is_empty());
}

/// What a phone has its system raise: not what was dismissed, and what was put off at its new time.
#[test]
fn the_reminders_still_to_come_know_what_rests() {
    let Rig { mut s, account, .. } = rig();
    let today = |s: &Session| -> Vec<(String, Timestamp)> {
        let ours =
            |u: &&crate::cmd::view::Upcoming| matches!(u.what, UpcomingFor::Event { .. }) && u.title != "Walk" && u.starts == at(10, 14, 13, 0);
        upcoming_reminders(s, s.now(), 100).iter().filter(ours).map(|u| (u.title.clone(), u.at)).collect()
    };
    assert_eq!(today(&s).len(), 2);
    comes_down(&mut s, account, &[says(ONCE, at(10, 14, 13, 5)), says(SERIES, at(10, 16, 12, 45))]);
    assert_eq!(today(&s), [("Budget review".to_string(), at(10, 14, 13, 5))]);
    s.clock.now = Some(at(10, 14, 13, 1));
    assert_eq!(today(&s).len(), 1, "begun, and still to come up");
    s.clock.now = Some(at(10, 14, 13, 5));
    assert!(today(&s).is_empty());
}

/// The rig with the stand-up every day of October, reminding `minutes` before.
fn every_day(minutes: u32) -> Rig {
    let mut rig = rig();
    apply_events(&mut rig.s, &daily(rig.account, minutes)).unwrap();
    rig
}

fn daily(account: Id, minutes: u32) -> EventsDownload {
    let mut said = october(account, None);
    let mut days: Vec<RemoteEvent> = Vec::new();
    for day in 5..=31 {
        let mut one = said.events[2].clone();
        (one.id, one.start, one.end) = (format!("AAMkSeries-1-{day}="), at(10, day, 13, 0), at(10, day, 13, 30));
        one.original = Some(one.start);
        days.push(one);
    }
    said.events.truncate(2);
    said.events[1].recurrence = Some(Recurrence::every(Freq::Daily));
    said.events.extend(days);
    said.events.iter_mut().skip(1).for_each(|e| e.reminder_minutes = Some(minutes));
    said
}

/// The days of October whose stand-up is due and doesn't rest.
fn standups(s: &Session) -> Vec<u8> {
    due_reminders(s, s.local_now()).into_iter().filter(|r| r.title == "Stand-up").map(|r| r.start.date.day).collect()
}

fn standup_on(series: Id, day: u8) -> serde_json::Value {
    json!({"event": series, "occurrence": format!("2026-10-{day:02}T09:00")})
}

/// The server's one time for the whole series, `day`'s own reminder, comes with the calendar.
fn moved_on_to(s: &mut Session, account: Id, day: u8, minutes: u32) {
    let state = ReminderState { read_at: s.now() + 1, ..says(SERIES, at(10, day, 13, 0) - i64::from(minutes) * 60) };
    apply_events(s, &EventsDownload { reminders: vec![state], ..daily(account, minutes) }).unwrap();
}

/// What goes up now: the days, and whether each is dismissed.
fn goes_up(s: &Session, account: Id) -> Vec<(u8, bool)> {
    let up = event_upload(s, account).unwrap().reminders;
    assert_eq!(events_waiting(s, account).due, up.len(), "what waits is what goes");
    up.iter().map(|a| (s.local(a.start).date.day, a.action == ReminderDo::Dismiss)).collect()
}

/// The review of #3505: yesterday's stand-up shows until a day after its end, beside today's; the
/// server has one time for both, and a dismissal moves it past every one that has come up.
#[test]
fn answering_yesterdays_leaves_todays_here_and_in_outlook() {
    let Rig { mut s, account, series, .. } = every_day(15);
    assert_eq!(standups(&s), [13, 14]);
    run(&mut s, "calendar.dismissReminder", standup_on(series, 13));
    assert_eq!(goes_up(&s, account), [], "it would silence today's in Outlook");
    moved_on_to(&mut s, account, 15, 15);
    assert_eq!(standups(&s), [14]);
    // Once today's is answered as well, the server is told of both.
    s.clock.now = Some(now() + 120);
    run(&mut s, "calendar.dismissReminder", standup_on(series, 14));
    assert_eq!(goes_up(&s, account), [(13, true), (14, true)]);

    // A Snooze of yesterday's would put today's off as well.
    let Rig { mut s, account, series, .. } = every_day(15);
    let mut snooze = standup_on(series, 13);
    snooze["minutes"] = json!(60);
    run(&mut s, "calendar.snoozeReminder", snooze.clone());
    assert_eq!(goes_up(&s, account), []);
    moved_on_to(&mut s, account, 15, 15);
    assert_eq!(standups(&s), [14]);
    s.clock.now = Some(now() + 3_600);
    assert_eq!(standups(&s), [13, 14]);

    // Today's put off, then yesterday's dismissed: today's comes back at its time, there and here.
    let Rig { mut s, account, series, .. } = every_day(15);
    snooze["occurrence"] = json!("2026-10-14T09:00");
    run(&mut s, "calendar.snoozeReminder", snooze);
    run(&mut s, "calendar.dismissReminder", standup_on(series, 13));
    assert_eq!(goes_up(&s, account), [(14, false)]);
    moved_on_to(&mut s, account, 15, 15);
    s.clock.now = Some(now() + 3_600);
    assert_eq!(standups(&s), [14]);
}

#[test]
fn all_that_are_due_answered_at_once_reach_the_server() {
    for (command, dismissed) in [("calendar.dismissReminder", true), ("calendar.snoozeReminder", false)] {
        let Rig { mut s, account, series, .. } = every_day(15);
        let mut all = json!({"reminders": [standup_on(series, 13), standup_on(series, 14)]});
        if !dismissed {
            all["minutes"] = json!(30);
        }
        run(&mut s, command, all);
        assert_eq!(goes_up(&s, account), [(13, dismissed), (14, dismissed)]);
        let told = answer(&s, account, EventResult::Done);
        apply_event_outcomes(&mut s, &told).unwrap();
        // The server says what was made of it, twice: both are back when they were put off to.
        for read_at in [now() + 1, now() + 2] {
            let signal = if dismissed { at(10, 15, 12, 45) } else { now() + 1_800 };
            let state = ReminderState { read_at, ..says(SERIES, signal) };
            apply_events(&mut s, &EventsDownload { reminders: vec![state], ..daily(account, 15) }).unwrap();
        }
        assert_eq!(standups(&s), [] as [u8; 0]);
        s.clock.now = Some(now() + 1_800);
        assert_eq!(standups(&s), if dismissed { vec![] } else { vec![13, 14] });
    }
    // Dismissed in Outlook with nothing done here: both go.
    let Rig { mut s, account, .. } = every_day(15);
    moved_on_to(&mut s, account, 15, 15);
    assert_eq!(standups(&s), [] as [u8; 0]);
}

#[test]
fn a_reminder_days_ahead_isnt_lost_to_a_later_ones_dismissal() {
    let minutes = 2 * 1440;
    let Rig { mut s, account, series, .. } = every_day(minutes);
    assert_eq!(standups(&s), [13, 14, 15]);
    run(&mut s, "calendar.dismissReminder", standup_on(series, 15));
    assert_eq!(goes_up(&s, account), []);
    moved_on_to(&mut s, account, 17, minutes);
    assert_eq!(standups(&s), [13, 14]);
}

/// Noted before today's came up, and still here when it does (no connection, say).
#[test]
fn what_waits_to_be_told_is_held_when_the_next_one_comes_up() {
    let Rig { mut s, account, series, .. } = every_day(15);
    s.clock.now = Some(at(10, 14, 12, 30));
    run(&mut s, "calendar.dismissReminder", standup_on(series, 13));
    assert_eq!(goes_up(&s, account), [(13, true)]);
    // (A few minutes before too: what goes up now gets there a little later.)
    for minute in [42, 45, 55] {
        s.clock.now = Some(at(10, 14, 12, minute));
        assert_eq!(goes_up(&s, account), [], "{minute}");
    }
    // A later day's dismissal afterwards says today's was dealt with in Outlook.
    let Rig { mut s, account, series, .. } = every_day(15);
    s.clock.now = Some(at(10, 14, 12, 30));
    run(&mut s, "calendar.dismissReminder", standup_on(series, 13));
    s.clock.now = Some(now());
    moved_on_to(&mut s, account, 15, 15);
    assert_eq!(standups(&s), [] as [u8; 0]);
}

/// A snooze given here past the next one's reminder: the server has the earlier of the two, which is
/// no word that this one was dismissed.
#[test]
fn a_snooze_past_the_next_reminder_isnt_taken_for_a_dismissal() {
    let Rig { mut s, account, series, .. } = every_day(15);
    s.clock.now = Some(at(10, 14, 12, 30));
    let mut snooze = standup_on(series, 13);
    snooze["minutes"] = json!(45);
    run(&mut s, "calendar.snoozeReminder", snooze);
    assert_eq!(goes_up(&s, account), [(13, false)]);
    let told = answer(&s, account, EventResult::Done);
    apply_event_outcomes(&mut s, &told).unwrap();
    moved_on_to(&mut s, account, 14, 15);
    s.clock.now = Some(at(10, 14, 13, 15));
    assert_eq!(standups(&s), [13, 14]);
}

/// The review of #3505: put off past the time an event is looked at, it is back at its new time, for
/// a day.
#[test]
fn a_snooze_long_past_the_end_comes_back() {
    let today = at(10, 14, 13, 0);
    let days = |n: i64| now() + n * 86_400;
    let phone = |s: &Session| {
        let ours = |u: &&crate::cmd::view::Upcoming| u.starts == today && u.title == "Budget review";
        upcoming_reminders(s, s.now(), 100).iter().filter(ours).map(|u| u.at).collect::<Vec<_>>()
    };
    let budget = |s: &Session| due(s).contains(&"Budget review".to_string());
    // Snoozed in Outlook for two days, and for a week; and here, the evening after, for a day.
    for (n, here) in [(2, false), (7, false), (1, true)] {
        let Rig { mut s, account, once, .. } = rig();
        let mut until = days(n);
        if here {
            s.clock.now = Some(now() + 40_000);
            until += 40_000;
            run(&mut s, "calendar.snoozeReminder", json!({"event": once, "minutes": 1440}));
        } else {
            comes_down(&mut s, account, &[says(ONCE, until)]);
        }
        assert!(!budget(&s));
        assert_eq!(phone(&s), [until]);
        s.clock.now = Some(until - 60);
        assert!(!budget(&s) && phone(&s) == [until], "{n}");
        // (Still asked about: it may have been dismissed in Outlook since.)
        assert!(s.calendar_asks(account, true, None).iter().any(|ask| ask.reminders.contains(&ONCE.to_string())), "{n}");
        for later in [0, 86_399] {
            s.clock.now = Some(until + later);
            assert!(budget(&s), "{n} {later}");
        }
        assert!(phone(&s).is_empty());
        s.clock.now = Some(until);
        run(&mut s, "calendar.dismissReminder", json!({"event": once}));
        assert!(!budget(&s), "{n}");
        s.clock.now = Some(until + 86_400);
        s.mailbox.reminders_settled.iter_mut().for_each(|kept| (kept.action, kept.until) = (ReminderDo::Snooze, until));
        assert!(!budget(&s), "{n}: for a day");
    }
    // One occurrence of a series, listed once.
    let Rig { mut s, series, .. } = rig();
    run(&mut s, "calendar.snoozeReminder", json!({"event": series, "occurrence": "2026-10-14T09:00", "minutes": 2 * 1440 + 30}));
    s.clock.now = Some(days(2) + 1_800);
    assert_eq!(standups(&s), [14, 16]);
}

/// The review of #3505: only what the owner did here is final.
#[test]
fn a_dismissal_the_server_takes_back_comes_up_again() {
    let friday = at(10, 16, 12, 45);
    let Rig { mut s, account, .. } = rig();
    comes_down(&mut s, account, &[says(SERIES, friday)]);
    assert_eq!(due(&s), ["Budget review"]);
    assert!(s.calendar_asks(account, true, None)[0].reminders.contains(&SERIES.to_string()), "asked about still");
    // An older answer changes nothing.
    comes_down(&mut s, account, &[ReminderState { read_at: now(), ..says(SERIES, at(10, 14, 12, 45)) }]);
    assert_eq!(due(&s), ["Budget review"]);
    // Its reminder set anew in Outlook, five minutes before.
    let mut anew = october(account, None);
    anew.events.iter_mut().skip(1).for_each(|e| e.reminder_minutes = Some(5));
    anew.reminders = vec![ReminderState { read_at: now() + 2, ..says(SERIES, at(10, 14, 12, 55)) }];
    apply_events(&mut s, &anew).unwrap();
    s.clock.now = Some(at(10, 14, 12, 55));
    assert_eq!(due(&s), ["Budget review", "Stand-up"]);
    // Snoozed after all, it waits.
    let Rig { mut s, account, .. } = rig();
    comes_down(&mut s, account, &[says(SERIES, friday)]);
    comes_down(&mut s, account, &[ReminderState { read_at: now() + 2, ..says(SERIES, now() + 600) }]);
    s.clock.now = Some(now() + 600);
    assert_eq!(due(&s), ["Budget review", "Stand-up"]);
}

/// The review of #3505: the next one of a monthly or yearly series is further off than is looked.
#[test]
fn a_monthly_or_yearly_reminder_dismissed_in_outlook_is_dismissed() {
    for (freq, next) in [(Freq::Monthly, at(11, 14, 12, 45)), (Freq::Yearly, at(10, 14, 12, 45) + 365 * 86_400), (Freq::Yearly, 79_873_084_800)] {
        let Rig { mut s, account, .. } = rig();
        let mut said = october(account, None);
        said.events.retain(|e| [ONCE, SERIES, "AAMkSeries-1-14="].contains(&e.id.as_str()));
        let master = &mut said.events[1];
        (master.recurrence, master.start, master.end) = (Some(Recurrence::every(freq)), at(10, 14, 13, 0), at(10, 14, 13, 30));
        master.series_day = mailcraft_time::Date::new(2026, 10, 14);
        apply_events(&mut s, &said).unwrap();
        assert_eq!(due(&s), ["Budget review", "Stand-up"], "{freq:?}");
        said.reminders = vec![says(SERIES, next)];
        apply_events(&mut s, &said).unwrap();
        assert_eq!(due(&s), ["Budget review"], "{freq:?}");
        assert_eq!(s.mailbox.reminders_settled.iter().map(|kept| kept.action).collect::<Vec<_>>(), [ReminderDo::Dismiss], "{freq:?}");
    }
}

/// The second look at #3505: an answer that is held back for a day must not have the whole calendar
/// looked through at every frame. Held against one look at everything that is due.
#[test]
fn asking_what_waits_doesnt_work_out_every_reminder() {
    let Rig { mut s, account, once, series, .. } = every_day(15);
    crowd(&mut s, once, 1_500);
    crowd(&mut s, series, 500);
    run(&mut s, "calendar.dismissReminder", standup_on(series, 13));
    assert_eq!(goes_up(&s, account), [], "held, today's is due");
    let best = |look: &dyn Fn()| {
        let once = |_| {
            let begun = std::time::Instant::now();
            look();
            begun.elapsed()
        };
        (0..5).map(once).min().unwrap()
    };
    let all = best(&|| {
        let _ = std::hint::black_box(due_reminders(&s, s.local_now()));
    });
    let waiting = best(&|| {
        let _ = std::hint::black_box(events_waiting(&s, account));
    });
    println!("everything that is due: {all:?}, what waits: {waiting:?}");
    assert!(waiting * 4 < all, "{waiting:?} of {all:?}");
}

/// `n` more events of the server like `event`.
fn crowd(s: &mut Session, event: Id, n: u64) {
    let like = s.mailbox.event(event).unwrap().clone();
    for id in (1..=n).map(|more| 1_000_000 * event + more) {
        let mut one = like.clone();
        (one.id, one.uid, one.origin.id) = (id, format!("more-{id}"), format!("AAMkMore-{id}="));
        s.mailbox.events.insert(id, std::sync::Arc::new(one));
    }
}

/// The second look at #3505: should a server keep the time an older one was snoozed to here, though
/// today's comes up before that, it is no word about today's.
#[test]
fn a_snooze_of_yesterdays_doesnt_put_off_todays() {
    let Rig { mut s, account, series, .. } = every_day(15);
    s.clock.now = Some(at(10, 14, 12, 35));
    let mut snooze = standup_on(series, 13);
    snooze["minutes"] = json!(30);
    run(&mut s, "calendar.snoozeReminder", snooze);
    assert_eq!(goes_up(&s, account), [(13, false)]);
    let told = answer(&s, account, EventResult::Done);
    apply_event_outcomes(&mut s, &told).unwrap();
    s.clock.now = Some(now());
    let state = ReminderState { read_at: now(), ..says(SERIES, at(10, 14, 13, 5)) };
    apply_events(&mut s, &EventsDownload { reminders: vec![state], ..daily(account, 15) }).unwrap();
    assert_eq!(standups(&s), [14]);
}

/// CodeRabbit on #3505: in the hour the clocks show twice, the second half past one is another
/// instant than the first.
#[test]
fn a_reminder_in_the_repeated_hour_rests_too() {
    let start = at(11, 1, 6, 30);
    let night = |s: &Session| due(s).contains(&"Night shift".to_string());
    for outlook in [false, true] {
        let Rig { s, account, .. } = rig();
        let mut s = Session::in_zone(s.mailbox.clone(), start - 600, mailcraft_time::Zone::named("America/New_York").unwrap());
        let event = RemoteEvent {
            id: "AAMkNight-1=".into(),
            title: "Night shift".into(),
            start,
            end: start + 1_800,
            reminder_minutes: Some(15),
            ..Default::default()
        };
        let mut said = EventsDownload { to: at(11, 30, 0, 0), events: vec![event], ..october(account, None) };
        apply_events(&mut s, &said).unwrap();
        let kept = s.mailbox.events.values().find(|e| e.title == "Night shift").unwrap();
        assert!(kept.start_repeated, "{kept:?}");
        assert!(night(&s));
        if outlook {
            // As it was set, it stays.
            said.reminders = vec![ReminderState { read_at: start - 600, ..says("AAMkNight-1=", start - 900) }];
            apply_events(&mut s, &said).unwrap();
            assert!(night(&s) && s.mailbox.reminders_settled.is_empty());
            said.reminders = vec![ReminderState { read_at: start - 599, ..says("AAMkNight-1=", start + 600) }];
            apply_events(&mut s, &said).unwrap();
        } else {
            let event = kept.id;
            run(&mut s, "calendar.snoozeReminder", json!({"event": event, "minutes": 20}));
        }
        assert!(!night(&s), "{outlook}");
        s.clock.now = Some(start + 600);
        assert!(night(&s), "{outlook}");
    }
}

/// CodeRabbit on #3505: a change the server said yes to after it was asked is newer than its answer.
#[test]
fn an_answer_from_before_a_change_went_up_is_left() {
    for (remote, series, event, taken) in [(ONCE, "", 0, false), ("", ONCE, 0, false), ("", "", 1, false), ("AAMkElse-1=", "", 0, true)] {
        let Rig { mut s, account, once, .. } = rig();
        let check = EventCheck { account, remote: remote.into(), series: series.into(), event: event * once, made: now() + 5, ..Default::default() };
        s.mailbox.event_checks.push(check);
        assert_eq!(super::take_in_states(&mut s, account, &[says(ONCE, now() + 600)]), taken, "{remote} {series} {event}");
        assert_eq!(due(&s).len(), if taken { 1 } else { 2 });
        let later = ReminderState { read_at: now() + 6, ..says(ONCE, now() + 700) };
        assert!(super::take_in_states(&mut s, account, &[later]), "asked since");
    }
}
