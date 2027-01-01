// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #1699: `account.setStart` chooses the account whose Inbox a session opens on.

use serde_json::{Value, json};

use crate::Session;
use crate::agent::{self, Access};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

#[test]
fn a_session_opens_on_the_inbox_chosen() {
    let mut s = Session::empty();
    let mut add = |email: &str| run(&mut s, "account.add", json!({"email": email}))["id"].as_u64().unwrap();
    let (a, b) = (add("a@example.org"), add("b@example.org"));
    let opened = |s: &Session| {
        let next = Session::new(s.mailbox.clone());
        next.mailbox.folder(next.view.folder).unwrap().account
    };
    let starts = |s: &mut Session| {
        let list = run(s, "account.list", json!({}));
        list["accounts"].as_array().unwrap().iter().filter(|x| x["isStart"] == json!(true)).map(|x| x["id"].as_u64().unwrap()).collect::<Vec<_>>()
    };
    assert_eq!((opened(&s), starts(&mut s)), (a, vec![]));
    let shown = s.view.folder;
    assert_eq!(run(&mut s, "account.setStart", json!({"id": b})), json!({"changed": true, "start": b}));
    assert_eq!((opened(&s), starts(&mut s), s.view.folder), (b, vec![b], shown));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(opened(&s), a);
    run(&mut s, "edit.redo", json!({}));
    for junk in [json!({}), json!({"id": "b"}), json!({"id": 999_999}), json!([]), json!(null)] {
        assert!(s.run("account.setStart", &junk).is_err(), "{junk}");
        assert_eq!(opened(&s), b);
    }
    assert_eq!(run(&mut s, "account.setStart", json!({"id": null})), json!({"changed": true, "start": null}));
    assert_eq!(opened(&s), a);
    assert_eq!(agent::access("account.setStart"), Some(Access::Safe));
}
