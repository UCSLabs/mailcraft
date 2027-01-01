// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of what keeps a message's record small ([`Rare`], [`Shared`], [`Message::fit`], #2883).

use std::mem::size_of;

use crate::{Address, Message, Rare, Shared, Snooze};

#[test]
fn a_rare_thing_reads_and_compares_as_an_option() {
    let mut rare: Rare<u32> = Rare::default();
    assert!(rare.is_none());
    assert_eq!(rare, None);
    assert_eq!(rare.take(), None);
    // Changed in place, and emptied in place: nothing again, whatever room it took.
    *rare = Some(4);
    assert_eq!((rare.as_ref(), rare.clone().into_option()), (Some(&4), Some(4)));
    *rare = None;
    assert_eq!(rare, Rare::default());
    let mut rare: Rare<u32> = Some(7).into();
    assert_eq!(rare.take(), Some(7));
    assert!(rare.is_none());
}

#[test]
fn a_rare_thing_is_written_as_an_option_is() {
    for value in [None, Some(3u32)] {
        let text = serde_json::to_string(&Rare::<u32>::from(value)).unwrap();
        assert_eq!(text, serde_json::to_string(&value).unwrap());
        assert_eq!(serde_json::from_str::<Rare<u32>>(&text).unwrap(), value);
    }
    // A message without any says nothing of them, and one that holds something else there reads.
    let text = serde_json::to_string(&Message::default()).unwrap();
    for name in ["snooze", "followUp", "movingOut", "serverDraft", "answers", "original", "signWith", "encryptWith"] {
        assert!(!text.contains(&format!("\"{name}\"")), "{name}");
    }
    let odd: Message = serde_json::from_str(r#"{"id":4,"snooze":"never","movingOut":7,"answers":null}"#).unwrap();
    assert!(odd.snooze.is_none() && odd.moving_out.is_none() && odd.answers.is_none());
    let snoozed = Message { snooze: Some(Snooze::default()).into(), ..Message::default() };
    let back: Message = serde_json::from_str(&serde_json::to_string(&snoozed).unwrap()).unwrap();
    assert_eq!(back, snoozed);
}

#[test]
fn a_message_takes_little_room() {
    assert_eq!(size_of::<Rare<[u64; 40]>>(), size_of::<usize>());
    // Every message of the mailbox is in memory: what few of them have goes in a `Rare`.
    assert!(size_of::<Message>() <= 1104, "{}", size_of::<Message>());
}

#[test]
fn the_same_word_is_kept_once() {
    let (a, b) = (Shared::from("AAMkAGI-the-inbox"), Shared::from("AAMkAGI-the-inbox".to_string()));
    assert_eq!(a, b);
    assert!(std::ptr::eq(a.as_str(), b.as_str()));
    assert_eq!(serde_json::to_string(&a).unwrap(), "\"AAMkAGI-the-inbox\"");
    let read: Shared = serde_json::from_str("\"AAMkAGI-the-inbox\"").unwrap();
    assert!(std::ptr::eq(a.as_str(), read.as_str()));
    assert!(Shared::default().is_empty());
}

#[test]
fn more_words_than_are_shared_read_the_same() {
    let long = "x".repeat(100_000);
    assert_eq!(Shared::from(long.as_str()), long);
    let words: Vec<Shared> = (0..20_000).map(|i| Shared::from(format!("folder {i}"))).collect();
    assert!(words.iter().enumerate().all(|(i, w)| *w == format!("folder {i}")));
}

#[test]
fn a_message_that_is_fitted_says_the_same() {
    let mut to = Vec::with_capacity(64);
    to.push(Address::new("Ada", "ada@example.org"));
    let mut subject = String::with_capacity(500);
    subject.push_str("Lunch");
    let mut m = Message { to, subject, ..Message::default() };
    let before = m.clone();
    m.fit();
    assert_eq!(m, before);
    assert!(m.to.capacity() < 64 && m.subject.capacity() < 500);
}

#[test]
fn asking_to_change_what_is_not_there_makes_no_room_for_it() {
    let mut nothing: crate::Rare<u64> = None.into();
    assert!(nothing.as_mut().is_none() && nothing.is_none());
    let mut some: crate::Rare<u64> = Some(1).into();
    *some.as_mut().unwrap() = 2;
    assert_eq!(some, Some(2));
}
