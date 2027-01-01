// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message is known again by its stamp, and a stamp keeps no message (`mail_handle.rs`).

use crate::{ContentRef, Mail, Message, Stamp};

fn mail(subject: &str) -> Mail {
    Mail::new(Message { subject: subject.into(), ..Message::default() })
}

#[test]
fn a_change_gives_a_message_another_stamp() {
    let mut m = mail("one");
    let (was, copy) = (m.stamp(), m.clone());
    assert!(was.is(&m) && was.is(&copy) && was == copy.stamp());
    Mail::make_mut(&mut m).read = true;
    assert!(!was.is(&m) && was.is(&copy) && !Mail::same(&m, &copy));
    // Changed back, it says the same and is still another state.
    Mail::make_mut(&mut m).read = false;
    assert!(m == copy && !was.is(&m));
}

#[test]
fn a_stamp_holds_nothing_and_is_never_taken_for_another() {
    let m = mail("one");
    let was = m.stamp();
    assert!(was.alive());
    drop(m);
    assert!(!was.alive());
    for _ in 0..100 {
        assert!(!was.is(&mail("two")));
    }
    assert!(!Stamp::default().alive() && !Stamp::default().is(&mail("one")));
}

#[test]
fn what_a_message_names_is_known_while_anything_holds_it() {
    let r = |n: u8| ContentRef { sha256: [n; 32], len: 5 };
    let kept = Some(Box::new(crate::KeptBody { text: Some(r(1)), ..Default::default() }));
    let mut m = Message { kept, ..Message::default() };
    m.header_block.kept = Some(r(2));
    let mut m = Mail::new(m);
    let was = m.stamp_named();
    let named = |s: &Stamp| s.with_named(|n| (n.content.to_vec(), n.block, n.on_server));
    assert_eq!(named(&was), Some((vec![r(1)], Some(r(2)), false)));
    let copy = m.clone();
    Mail::make_mut(&mut m).kept = None;
    assert_eq!(named(&was), Some((vec![r(1)], Some(r(2)), false)), "a copy kept to undo to still names it");
    assert_eq!(named(&m.stamp_named()), Some((vec![], Some(r(2)), false)));
    drop(copy);
    assert_eq!(named(&was), None);
}
