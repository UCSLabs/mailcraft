// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A JMAP account's calendars (#1072) from end to end: the engine's request and `apply_jmap_mail`, with
//! `mailcraft_jmap`'s run in between, against the crate's JMAP server in the process (`stand-in`). The
//! calendars come in as a Microsoft account's do, read only, a shared person's among them; a repeating
//! event comes as its occurrences; a change here is refused; an event deleted on the server goes; and the
//! calendars are read again only a quarter of an hour on. Nothing here leaves the process; every person
//! and event is invented.
#![cfg(not(target_arch = "wasm32"))]

use std::sync::atomic::AtomicBool;

use mailcraft_engine::Session;
use mailcraft_engine::cmd::jmap_mail::{CALENDARS_EVERY, apply_jmap_mail, jmap_mail_request};
use mailcraft_jmap::standin::{ACCOUNT, SESSION, StandIn, TOKEN};
use mailcraft_jmap::{Connection, Credentials, block_on, sync_mail};
use mailcraft_model::{Calendar, Event, Id, Mailbox, Rights};
use serde_json::{Value, json};

const ME: &str = "ada@example.org";
const ZOE: &str = "zoe@example.org";
/// 2027-01-15 08:00 UTC.
const NOW: i64 = 1_800_000_000;

struct Rig {
    server: StandIn,
    s: Session,
    account: Id,
    /// The server's ids of the calendars Work and Home, and of the event Review.
    ids: [String; 3],
}

fn event(title: &str, start: &str, calendar: &str) -> Value {
    json!({"@type": "Event", "uid": format!("urn:uuid:{title}"), "title": title, "start": start, "duration": "PT1H",
        "timeZone": "Etc/UTC", "calendarIds": {calendar: true}})
}

impl Rig {
    fn new() -> Rig {
        let server = StandIn::new();
        let ids = server.with(|d| {
            d.mailbox("Inbox", None, Some("inbox"));
            d.calendars.on = true;
            d.calendars.shared = Some(("A2".into(), ZOE.into()));
            let work = d.calendars.calendar(ACCOUNT, "Work", true);
            let home = d.calendars.calendar(ACCOUNT, "Home", false);
            let zoes = d.calendars.calendar("A2", "Zoe's", true);
            let review = d.calendars.event(ACCOUNT, event("Review", "2027-02-01T10:00:00", &work));
            let mut swim = event("Swim", "2027-02-02T18:00:00", &home);
            swim["recurrenceRule"] = json!({"@type": "RecurrenceRule", "frequency": "weekly", "count": 3});
            d.calendars.event(ACCOUNT, swim);
            d.calendars.event("A2", event("Trip", "2027-03-01T08:00:00", &zoes));
            [work, home, review]
        });
        let mut s = Session::at(Mailbox::with_local_account("", ""), NOW, 0);
        let added = s.run("account.add", &json!({"email": ME, "kind": "jmap", "jmap": {"session": SESSION, "bearer": true}})).unwrap();
        Rig { server, s, account: added["id"].as_u64().unwrap(), ids }
    }

    fn run(&mut self) -> Vec<Value> {
        let request = jmap_mail_request(&self.s, self.account, true).unwrap();
        let connection = block_on(Connection::connect(self.server.clone(), SESSION, Credentials::bearer(TOKEN).unwrap())).unwrap();
        let mut pieces = Vec::new();
        block_on(sync_mail(&connection, &request, &AtomicBool::new(false), &mut |piece| pieces.push(piece)));
        pieces.into_iter().map(|piece| apply_jmap_mail(&mut self.s, piece).unwrap()).collect()
    }

    fn calendar(&self, name: &str) -> Option<&Calendar> {
        self.s.mailbox.calendars.iter().find(|c| c.name == name && c.origin.account == self.account)
    }

    fn events(&self, title: &str) -> Vec<&Event> {
        self.s.mailbox.events.values().map(|e| &**e).filter(|e| e.title == title).collect()
    }
}

#[test]
fn a_jmap_accounts_calendars_come_in_read_only_and_a_change_here_is_refused() {
    let mut rig = Rig::new();
    let answers = rig.run();
    assert_eq!(answers.last().unwrap()["errors"], json!([]), "{answers:?}");

    // The default calendar is the account's main one, shown; the others listed unticked.
    let main = rig.s.mailbox.calendars.iter().find(|c| c.origin.account == rig.account && c.origin.id.is_empty()).cloned().unwrap();
    assert_eq!((main.name.as_str(), main.visible, main.rights), ("Work", true, Rights::Read));
    let home = rig.calendar("Home").cloned().unwrap();
    assert_eq!((home.origin.id.as_str(), home.visible, home.rights), (rig.ids[1].as_str(), false, Rights::Read));
    let zoes = rig.calendar("Zoe's").cloned().unwrap();
    assert_eq!((zoes.rights, zoes.owner.as_ref().map(|o| o.address.as_str())), (Rights::Read, Some(ZOE)));

    // The events, a repeating one as its occurrences, each an event of its own.
    let review = rig.events("Review");
    assert_eq!(review.len(), 1);
    assert_eq!((review[0].calendar, review[0].origin.id.as_str()), (main.id, rig.ids[2].as_str()));
    let swims = rig.events("Swim");
    assert_eq!(swims.len(), 3, "{swims:?}");
    assert!(swims.iter().all(|e| e.recurrence.is_none() && e.calendar == home.id));
    assert_eq!(rig.events("Trip").first().map(|e| e.calendar), Some(zoes.id));

    // Read only: a change, a deletion, a new event put there are refused, and say why.
    let id = review[0].id;
    let refused = rig.s.run("calendar.edit", &json!({"id": id, "title": "Changed"})).unwrap_err().to_string();
    assert!(refused.contains("JMAP server") && refused.contains("can't send changes"), "{refused}");
    assert!(rig.s.run("calendar.delete", &json!({"id": id})).is_err());
    assert!(rig.s.run("calendar.new", &json!({"title": "Mine", "start": "2027-02-03T09:00", "calendar": main.id})).is_err());
    assert!(rig.s.mailbox.event_changes.is_empty());

    // A new event made without saying where stays on this computer, never in the JMAP calendar.
    let made = rig.s.run("calendar.new", &json!({"title": "Dentist", "start": "2027-02-03T09:00"})).unwrap();
    let dentist = rig.s.mailbox.event(made["id"].as_u64().unwrap()).unwrap();
    let there = rig.s.mailbox.calendar(dentist.calendar).unwrap();
    assert!(there.origin.is_local(), "{there:?}");
    assert!(rig.s.mailbox.event_changes.is_empty(), "nothing waits to go to the server");
}

#[test]
fn the_calendars_are_read_again_a_quarter_of_an_hour_on_and_what_went_on_the_server_goes() {
    let mut rig = Rig::new();
    rig.run();
    assert_eq!(rig.events("Review").len(), 1);
    let review = rig.ids[2].clone();
    rig.server.with(|d| d.calendars.remove(&review));

    // Not yet: the run after leaves the calendars alone.
    let before = rig.server.calls().len();
    rig.s.clock.now = Some(NOW + 60);
    assert!(jmap_mail_request(&rig.s, rig.account, true).unwrap().calendars.is_none());
    rig.run();
    assert!(rig.server.calls().iter().skip(before).all(|c| !c.starts_with("Calendar")));
    assert_eq!(rig.events("Review").len(), 1);

    // A quarter of an hour on, they are read again, and the event deleted there goes.
    rig.s.clock.now = Some(NOW + CALENDARS_EVERY + 1);
    let asked = jmap_mail_request(&rig.s, rig.account, true).unwrap().calendars.unwrap();
    assert!(asked.from < NOW && asked.to > NOW + 300 * 86_400, "a month back and a year ahead");
    rig.run();
    assert!(rig.events("Review").is_empty());
    assert_eq!(rig.events("Swim").len(), 3);
}

#[test]
fn a_server_without_calendars_leaves_the_calendar_as_it_was() {
    let mut rig = Rig::new();
    rig.server.with(|d| d.calendars.on = false);
    let before: Vec<Id> = rig.s.mailbox.calendars.iter().map(|c| c.id).collect();
    let answers = rig.run();
    assert_eq!(answers.last().unwrap()["errors"], json!([]), "{answers:?}");
    let after: Vec<Id> = rig.s.mailbox.calendars.iter().map(|c| c.id).collect();
    assert_eq!(before, after);
    assert!(rig.server.calls().iter().all(|c| !c.starts_with("Calendar")));
}

#[test]
fn every_calendar_unsubscribed_from_takes_every_event_away_and_the_main_calendar_stays() {
    let mut rig = Rig::new();
    rig.run();
    assert_eq!((rig.events("Review").len(), rig.events("Swim").len(), rig.events("Trip").len()), (1, 3, 1));
    rig.server.with(|d| d.calendars.calendars.iter_mut().for_each(|c| c.subscribed = false));
    rig.s.clock.now = Some(NOW + CALENDARS_EVERY + 1);
    let answers = rig.run();
    assert_eq!(answers.last().unwrap()["errors"], json!([]), "{answers:?}");
    let ours: Vec<&Calendar> = rig.s.mailbox.calendars.iter().filter(|c| c.origin.account == rig.account).collect();
    assert_eq!(ours.len(), 1, "the main one stays: {ours:?}");
    assert!(ours[0].origin.id.is_empty());
    assert!(rig.events("Review").is_empty() && rig.events("Swim").is_empty() && rig.events("Trip").is_empty());
}
