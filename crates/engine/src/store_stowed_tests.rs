// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What is kept of every message's content names while the mailbox is open (#2883).

use super::super::*;

fn part(n: u8, held: bool) -> Option<Part> {
    Some(Part { r: Ref::of(&[n]), held })
}

#[test]
fn parts_come_back_as_they_were_stowed() {
    let all = Parts {
        text: part(1, true),
        html: part(2, false),
        hidden: part(3, true),
        attachments: vec![None, part(4, false), None, None, part(5, true)],
        original: part(6, false),
        headers: part(7, true),
        headers_at: Some(pack::Loc { pack: 3, at: 99 }),
    };
    assert_eq!(Stowed::of(&all).parts(), all);
    assert_eq!(Stowed::of(&all).packed(), Some((Ref::of(&[7]), pack::Loc { pack: 3, at: 99 })));
    for some in [Parts::default(), Parts { html: part(2, true), ..Parts::default() }, Parts { attachments: vec![part(4, true)], ..Parts::default() }]
    {
        assert_eq!(Stowed::of(&some).parts(), some);
        assert_eq!(Stowed::of(&some).packed(), None);
    }
    // One in a content file of its own is in no pack, and attachments all in the record are none.
    assert_eq!(Stowed::of(&Parts { headers: part(7, true), ..Parts::default() }).packed(), None);
    assert!(Stowed::of(&Parts { attachments: vec![None; 3], ..Parts::default() }).parts().is_empty());
}

#[test]
fn a_message_with_no_content_outside_costs_little() {
    // (Nor in memory of its own: that of an opening's messages lies together.)
    assert!(size_of::<Msg>() <= 88, "{}", size_of::<Msg>());
}

#[test]
fn the_parts_of_many_messages_lie_together_and_come_back_each_its_own() {
    let text = |n: u8| Parts { text: part(n, false), html: part(n, n.is_multiple_of(2)), ..Parts::default() };
    let all: Vec<Parts> = (0..50).map(|n| if n % 3 == 0 { Parts::default() } else { text(n) }).collect();
    let stowed = Stowed::all(all.iter());
    assert_eq!(stowed.iter().map(Stowed::parts).collect::<Vec<_>>(), all);
    assert!(stowed.iter().all(|s| Arc::ptr_eq(&s.pieces, &stowed[0].pieces)));
}
