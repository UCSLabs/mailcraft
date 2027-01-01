// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Category changes in the agent gate beside a public-folder mirror.

use mailcraft_model::{Calendar, Event, Id, Origin, PUBLIC_GROUP, PublicFolder, PublicFolderKind, Rights};
use serde_json::json;

use super::{Class, Verdict, check};
use crate::Session;

const URL: &str = "https://exchange.example.org/EWS/Exchange.asmx";

fn add_exchange(s: &mut Session, email: &str) -> Id {
    s.run("account.add", &json!({"email": email, "kind": "exchange", "ews": {"url": URL}})).unwrap()["id"].as_u64().unwrap()
}

#[test]
fn category_gate_uses_the_events_account_beside_another_accounts_public_mirror() {
    let mut s = Session::empty();
    let own = add_exchange(&mut s, "own@example.org");
    let other = add_exchange(&mut s, "other@example.org");
    let number = 50_000;
    s.mailbox.calendars.push(Calendar {
        id: number,
        name: "Own".into(),
        rights: Rights::Edit,
        origin: Origin { account: own, id: "own-cal".into(), ..Default::default() },
        ..Default::default()
    });
    let event = s
        .mailbox
        .add_event(Event {
            calendar: number,
            title: "Local".into(),
            origin: Origin { account: own, id: "own-event".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    s.mailbox.account_mut(other).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    // The other account's read-only mirror is the first row under the shared number.
    s.mailbox.calendars.insert(
        0,
        Calendar {
            id: number,
            name: "Other mirror".into(),
            group: PUBLIC_GROUP.into(),
            rights: Rights::Read,
            origin: Origin { account: other, id: "pf-h".into(), ..Default::default() },
            ..Default::default()
        },
    );
    for account in [own, other] {
        s.mailbox.account_categories.insert(account, Vec::new());
        s.mailbox.server_categories.insert(account, Vec::new());
        s.mailbox.category_writes.insert(account);
    }
    let params = json!({"id": event, "categories": ["Blue"]});
    match check(&s, "calendar.edit", &params, &[]) {
        Verdict::Ask(Class::Send, text) => {
            assert!(text.contains("own@example.org"), "{text}");
            assert!(!text.contains("other@example.org"), "{text}");
        }
        other => panic!("expected the category change to ask for the owner: {other:?}"),
    }
}
