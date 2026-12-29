// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A reminder dismissed or snoozed in Outlook, and how it rests here (#2860). The server's side is
//! written out by hand, as `mailcraft-net` brings it from Microsoft Graph; everyone and everything
//! is invented.

use mailcraft_model::remote::{EventResult, EventsDownload, RemoteEvent};
use mailcraft_model::remote_reminders::{MAX_REMINDERS_SETTLED, ReminderAction, ReminderDo, ReminderState};
use mailcraft_model::{Id, Mailbox};
use mailcraft_time::Timestamp;
use serde_json::json;

use super::tests::{OFFSET, Rig, answer, at, now, october, rig, run};
use crate::Session;
use crate::cmd::remote::{apply_event_outcomes, apply_events};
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
