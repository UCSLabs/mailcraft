// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use std::collections::HashSet;

use crate::{Address, Id, Message, second_copies};

const INBOX: Id = 1;
const SENT: Id = 2;
const ARCHIVE: Id = 3;

fn copy(id: Id, folder: Id) -> Message {
    Message { id, folder, account: 9, message_id: "q@example.org".into(), from: Address::new("Avery", "avery@example.org"), ..Default::default() }
}

/// What is left out of `of` where the messages of the folders `kept` stay, in order of id.
fn out(of: &[Message], kept: &[Id]) -> Vec<Id> {
    let all: Vec<&Message> = of.iter().collect();
    let mut out: Vec<Id> = second_copies(&HashSet::from([SENT]), &all, |m| kept.contains(&m.folder)).into_iter().collect();
    out.sort_unstable();
    out
}

#[test]
fn of_two_copies_the_kept_one_stays_else_the_one_that_arrived() {
    let pair = [copy(10, SENT), copy(11, INBOX)];
    assert_eq!(out(&pair, &[INBOX]), [10]);
    assert_eq!(out(&pair, &[SENT]), [11]);
    assert_eq!(out(&pair, &[ARCHIVE]), [10], "neither is kept");
    assert!(out(&pair, &[INBOX, SENT]).is_empty(), "both are");
}

#[test]
fn each_copy_in_sent_items_is_a_second_copy() {
    for of in [[copy(10, SENT), copy(11, INBOX), copy(12, SENT)], [copy(12, SENT), copy(10, SENT), copy(11, INBOX)]] {
        assert_eq!(out(&of, &[INBOX]), [10, 12]);
        assert_eq!(out(&of, &[ARCHIVE]), [10, 12]);
        assert_eq!(out(&of, &[SENT]), [11]);
    }
}

#[test]
fn each_copy_that_arrived_goes_by_the_one_in_sent_items() {
    let of = [copy(10, SENT), copy(11, INBOX), copy(12, ARCHIVE)];
    assert_eq!(out(&of, &[SENT]), [11, 12]);
    assert_eq!(out(&of, &[INBOX]), [10], "the other that arrived stays too");
    assert_eq!(out(&of, &[SENT, INBOX]), [12]);
    assert_eq!(out(&of, &[]), [10]);
}

#[test]
fn what_is_no_second_copy_stays() {
    // Two in one folder, with none that arrived.
    assert!(out(&[copy(10, SENT), copy(12, SENT)], &[]).is_empty());
    assert!(out(&[copy(10, INBOX), copy(12, INBOX)], &[]).is_empty());
    let other = |change: fn(&mut Message)| {
        let mut m = copy(11, INBOX);
        change(&mut m);
        out(&[copy(10, SENT), m], &[INBOX])
    };
    assert!(other(|m| m.message_id = "other@example.org".into()).is_empty());
    assert!(other(|m| m.from.email = "bea@example.org".into()).is_empty());
    assert!(other(|m| m.account = 8).is_empty());
    assert!(other(|m| m.draft = true).is_empty());
    assert_eq!(other(|m| m.from.email = "Avery@Example.org".into()), [10]);
    // One that says no id is like no other.
    let none = [copy(10, SENT), copy(11, INBOX)].map(|m| Message { message_id: String::new(), ..m });
    assert!(out(&none, &[INBOX]).is_empty());
}
