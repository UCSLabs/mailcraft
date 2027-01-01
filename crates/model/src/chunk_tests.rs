// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mail put away comes back as it was, and nobody who follows it can tell (`chunk.rs`).

use std::sync::Arc;

use crate::chunk_follower::ChunkFollower;
use crate::{Attachment, ContentRef, Id, KeptBody, Mail, Message, Messages};

fn name(n: u64) -> ContentRef {
    ContentRef { sha256: [n as u8; 32], len: n }
}

fn message(id: Id) -> Message {
    let mut m = Message {
        id,
        account: 1,
        folder: id % 5,
        subject: format!("Subject {id}"),
        date: id as i64,
        read: id.is_multiple_of(2),
        ..Message::default()
    };
    m.from.email = format!("someone{}@example.com", id % 9).into();
    m.kept =
        (id.is_multiple_of(3)).then(|| Box::new(KeptBody { text: Some(name(id)), html: Some(name(id + 1)), text_hash: id, ..Default::default() }));
    m.header_block.kept = (id.is_multiple_of(2)).then(|| name(id + 2));
    m.rule_alert = id.is_multiple_of(11);
    if id.is_multiple_of(7) {
        m.attachments =
            vec![Attachment::new("a.txt", "text/plain", Vec::new()), Attachment { kept: Some(name(id)), ..Attachment::new("b", "x/y", Vec::new()) }];
    }
    if id == 20 {
        // Its bytes are in memory: it stays there.
        m.attachments = vec![Attachment::new("c.txt", "text/plain", vec![b'h'; 2000])];
    }
    m
}

fn mailbox(n: u64) -> Messages {
    (1..=n).map(|id| (id, Mail::new(message(id)))).collect()
}

/// Everything nobody reads is put away, after two looks.
fn away(messages: &mut Messages) -> crate::messages::PutAway {
    messages.look();
    messages.look();
    messages.put_away(usize::MAX)
}

fn all_away(messages: &Messages) -> bool {
    messages.chunks().values().all(|c| c.is_away())
}

#[test]
fn mail_put_away_comes_back_as_it_was() {
    let mut messages = mailbox(3000);
    let stamps: Vec<_> = messages.values().map(Mail::stamp_named).collect();
    assert!(!away(&mut messages).is_empty() && all_away(&messages));
    // Known without being unpacked.
    assert!(messages.len() == 3000 && messages.contains_key(&77) && !messages.contains_key(&3001) && all_away(&messages));
    assert!(stamps.iter().all(|s| s.alive() && s.with_named(|_| ()).is_some()));
    for (m, stamp) in messages.values().zip(&stamps) {
        let was = message(m.id);
        assert_eq!(**m, was);
        assert_eq!((m.kept.is_some(), m.header_block.kept, m.rule_alert), (was.kept.is_some(), was.header_block.kept, was.rule_alert));
        assert_eq!(
            m.attachments.iter().map(|a| (a.kept, a.data.len())).collect::<Vec<_>>(),
            was.attachments.iter().map(|a| (a.kept, a.data.len())).collect::<Vec<_>>()
        );
        assert!(stamp.is(m), "it is the same state of the message");
    }
}

#[test]
fn what_was_read_since_stays_in_memory() {
    let mut messages = mailbox(3000);
    let _ = away(&mut messages);
    assert!((5..15).all(|id| messages.get(&id).unwrap().subject == format!("Subject {id}")), "many of one chunk");
    messages.look();
    assert!(messages.put_away(usize::MAX).is_empty(), "read a moment ago");
    assert_eq!(messages.chunks().values().filter(|c| !c.is_away()).count(), 1);
    messages.look();
    assert!(!messages.put_away(usize::MAX).is_empty() && all_away(&messages));
}

#[test]
fn a_follower_sees_no_change_in_mail_put_away() {
    let mut messages = mailbox(3000);
    let mut follower = ChunkFollower::default();
    for c in follower.step(&messages).changed {
        follower.keep(c.chunk, c.chunk.len());
    }
    let _ = away(&mut messages);
    assert!(follower.step(&messages).changed.is_empty());
    assert!(all_away(&messages), "following unpacks nothing");
    Mail::make_mut(messages.get_mut(&2000).unwrap()).read = true;
    assert_eq!(follower.step(&messages).changed.len(), 1);
}

#[test]
fn a_change_after_it_was_put_away_is_the_only_one() {
    let before = mailbox(3000);
    let mut messages = before.clone();
    let packed = away(&mut messages);
    assert!(messages.changes(&before).is_empty() && all_away(&messages));
    Mail::make_mut(messages.get_mut(&1500).unwrap()).subject = "Changed".into();
    messages.remove(&1501);
    let changed: Vec<Id> = messages.changes(&before).iter().map(|(id, ..)| *id).collect();
    assert_eq!(changed, [1500, 1501]);
    assert_eq!(before.get(&1500).unwrap().subject, "Subject 1500");
    // The copy kept to undo to is put away too, where it shares what was.
    let mut copy = before.clone();
    copy.follow(&packed);
    assert!(all_away(&copy));
    assert!(copy == before);
}

#[test]
fn a_changed_message_put_away_again_keeps_its_change() {
    let mut messages = mailbox(1500);
    let _ = away(&mut messages);
    Mail::make_mut(messages.get_mut(&9).unwrap()).categories.push("Red".into());
    let _ = away(&mut messages);
    assert!(all_away(&messages));
    assert_eq!(*messages.get(&9).unwrap().categories, ["Red".to_string()]);
    let whole: Vec<(Id, Mail)> = messages.into_iter().collect();
    assert_eq!(whole.len(), 1500);
    assert!(whole.iter().any(|(id, m)| *id == 9 && m.categories.len() == 1));
}

#[test]
fn a_mailbox_put_away_is_written_as_it_was() {
    let mut messages = mailbox(1500);
    let written = serde_json::to_string(&messages).unwrap();
    let _ = away(&mut messages);
    assert_eq!(serde_json::to_string(&messages).unwrap(), written);
}

#[test]
fn a_file_in_memory_is_not_copied() {
    let mut messages = mailbox(1500);
    let held = messages.get(&20).unwrap().attachments[0].data.clone();
    let _ = away(&mut messages);
    assert!(Arc::ptr_eq(&held, &messages.get(&20).unwrap().attachments[0].data));
}

#[test]
fn a_short_file_is_packed_with_its_message() {
    let mut messages: Messages = (1..=1500u64)
        .map(|id| {
            let attachments = vec![Attachment::new("a.txt", "text/plain", vec![id as u8; id as usize % 1024])];
            (id, Mail::new(Message { attachments, ..message(id) }))
        })
        .collect();
    let was: Vec<Mail> = messages.values().cloned().collect();
    let _ = away(&mut messages);
    assert!(messages.chunks().values().all(|c| c.is_away() && c.beside().is_empty()));
    assert!(messages.values().zip(&was).all(|(m, was)| m.attachments[0].data == was.attachments[0].data && Mail::same(m, was)));
}

#[test]
fn mail_just_read_is_put_away_at_once_and_each_message_ends_by_itself() {
    let was = mailbox(5000);
    let mut messages: Messages = was.values().map(|m| (m.id, Mail::new(Message::clone(m)))).collect();
    messages.settle();
    assert!(all_away(&messages));
    let mut stamps: std::collections::BTreeMap<Id, crate::Stamp> = messages.stamps_named().collect();
    assert!(all_away(&messages), "the stamps are known without unpacking it");
    assert_eq!(stamps.keys().copied().collect::<Vec<_>>(), (1..=5000).collect::<Vec<_>>());
    for (id, m) in &was {
        let named = |n: &crate::Named<'_>| (n.content.to_vec(), n.block, n.on_server);
        assert_eq!(stamps[id].with_named(named), m.stamp_named().with_named(named), "message {id}");
    }
    assert!(messages == was);
    assert!(messages.values().all(|m| stamps[&m.id].is(m)));
    // One changed and one gone: theirs end, and no other.
    Mail::make_mut(messages.get_mut(&1500).unwrap()).read = true;
    messages.remove(&1501);
    let ended: Vec<Id> = {
        // (What was unpacked of them is held while the chunk stays unpacked.)
        let _ = away(&mut messages);
        stamps.retain(|_, s| !s.alive());
        stamps.into_keys().collect()
    };
    assert!(ended.iter().all(|id| [1500, 1501].contains(id)), "{ended:?}");
    drop(messages);
}

#[test]
fn it_takes_far_less_packed() {
    let mut messages = mailbox(1024);
    let _ = away(&mut messages);
    let packed: usize = messages.chunks().values().map(|c| c.packed_len()).sum();
    assert!(packed > 0 && packed < 1024 * 60, "{packed} bytes");
}

#[test]
fn what_is_asked_of_all_mail_passes_over_what_is_put_away() {
    use crate::messages::Trait;
    let mut messages = mailbox(5000);
    {
        let m = Mail::make_mut(messages.get_mut(&3000).unwrap());
        m.sending = true;
        (m.folder, m.account) = (77, 9);
    }
    let _ = away(&mut messages);
    let asleep = |m: &Messages| m.chunks().values().filter(|c| c.is_away()).count();
    let all = asleep(&messages);
    assert_eq!(all, messages.chunks().len());
    assert_eq!((messages.with(Trait::Snooze).count(), messages.last_id(), messages.ids().count()), (0, Some(5000), 5000));
    assert_eq!(asleep(&messages), all, "nothing was unpacked");
    assert_eq!(messages.with(Trait::Sending).map(|m| m.id).collect::<Vec<_>>(), [3000]);
    assert_eq!(messages.in_folder(77).map(|m| m.id).collect::<Vec<_>>(), [3000]);
    assert_eq!(messages.of_account(9).map(|m| m.id).collect::<Vec<_>>(), [3000]);
    assert_eq!(asleep(&messages), all - 1, "only the chunk that has it was");
    messages.wake(None);
    assert!(messages.values().map(|m| m.id).eq(1..=5000));
}

#[test]
fn copies_that_differ_little_share_what_is_packed_and_what_is_read_of_it() {
    let mut now = mailbox(3000);
    let mut steps = Vec::new();
    for id in 1..=20 {
        steps.push(now.clone());
        Mail::make_mut(now.get_mut(&id).unwrap()).read ^= true;
    }
    let before: Vec<Messages> = steps.clone();
    let first = now.chunks().keys().next().copied().unwrap();
    let idle = |m: &Messages| {
        m.look();
        m.look();
    };
    idle(&now);
    steps.iter().for_each(idle);
    let packed = now.put_away(usize::MAX);
    steps.iter_mut().for_each(|s| s.follow(&packed));
    assert!(steps.iter().all(|s| s.chunks().values().all(|c| c.is_away())), "each step is put away beside the mailbox");
    // Read again, all read one copy of what none of them changed.
    let whole = |m: &Messages| m.chunks()[&first][&500].clone();
    let shared = whole(&now);
    assert!(steps.iter().all(|s| std::ptr::eq(whole(s).as_ref(), shared.as_ref())));
    assert!(steps.iter().all(|s| std::ptr::eq(s.get(&500).unwrap().as_ref(), shared.as_ref())));
    assert!(steps.iter().zip(&before).all(|(a, b)| a == b), "each step is as it was");
    // One message taken away and one changed since: the same pack, with those beside it.
    now.remove(&40);
    Mail::make_mut(now.get_mut(&41).unwrap()).read ^= true;
    let was: Vec<(Id, Mail)> = now.iter().map(|(id, m)| (*id, m.clone())).collect();
    idle(&now);
    assert!(!now.put_away(usize::MAX).is_empty());
    assert!(now.chunks()[&first].is_away());
    assert!(!now.contains_key(&40) && now.contains_key(&41) && now.ids().eq(was.iter().map(|(id, _)| *id)));
    assert!(now.iter().map(|(id, m)| (*id, m.clone())).eq(was));
}

#[test]
fn mail_read_over_and_over_is_put_away_all_the_same() {
    let mut messages = mailbox(1000);
    for _ in 0..crate::chunk::LONGEST {
        assert!(messages.put_away(usize::MAX).is_empty());
        messages.look();
        assert_eq!(messages.values().count(), 1000);
    }
    assert!(!messages.put_away(usize::MAX).is_empty());
    assert!(messages.chunks().values().all(|c| c.is_away()));
}

#[test]
fn questions_asked_again_and_again_dont_keep_mail_from_being_put_away() {
    use crate::messages::Trait;
    let mut messages = mailbox(3000);
    let ask = |messages: &Messages| {
        assert_eq!(messages.in_folder(9_999).count() + messages.of_account(9_999).count() + messages.with(Trait::Sending).count(), 0);
    };
    for _ in 0..2 {
        ask(&messages);
        messages.look();
        ask(&messages);
    }
    assert!(!messages.put_away(usize::MAX).is_empty() && all_away(&messages));
    ask(&messages);
    assert!(all_away(&messages), "asked without being unpacked");
}

/// A message that doesn't come back as it was is read from beside the pack, however often its
/// chunk is changed and packed again.
#[test]
fn a_message_that_does_not_come_back_the_same_is_never_read_from_the_pack() {
    let mut messages = mailbox(1000);
    crate::chunk::TEST_ODD.set(500);
    for id in [100, 101, 102] {
        assert!(!away(&mut messages).is_empty() && all_away(&messages));
        assert_eq!(**messages.get(&500).unwrap(), message(500));
        Mail::make_mut(messages.get_mut(&id).unwrap()).read ^= true;
        assert_eq!(**messages.get(&500).unwrap(), message(500));
    }
    crate::chunk::TEST_ODD.set(0);
}

/// Mail with thousands of addresses or lines stays as it is: it isn't packed by the hundred.
#[test]
fn heavy_mail_is_not_packed_and_a_chunk_that_cannot_be_is_not_tried_again() {
    let mut messages = mailbox(1000);
    for id in 1..=1000 {
        let m = Mail::make_mut(messages.get_mut(&id).unwrap());
        m.to = (0..2000).map(|n| crate::Address { email: format!("a{n}@example.org").into(), ..Default::default() }).collect();
    }
    assert!(away(&mut messages).is_empty());
    assert!(messages.to_pack(usize::MAX).is_empty(), "not tried again as it is");
    for id in 1..=1000 {
        Mail::make_mut(messages.get_mut(&id).unwrap()).to = Vec::new();
    }
    assert!(!away(&mut messages).is_empty(), "once it changed it is");
}

/// What another thread packed is taken in only where nothing changed meanwhile.
#[test]
fn what_was_packed_meanwhile_is_not_put_over_what_changed() {
    let mut messages = mailbox(3000);
    messages.look();
    messages.look();
    let mut packing = messages.to_pack(usize::MAX);
    let packing = std::thread::spawn(move || {
        packing.pack();
        packing
    })
    .join()
    .unwrap();
    Mail::make_mut(messages.get_mut(&1).unwrap()).subject = "Changed".into();
    let all = messages.chunks().len();
    assert_eq!(messages.adopt(&packing).len(), all - 1);
    assert_eq!(messages.get(&1).unwrap().subject, "Changed");
    assert!(messages.values().skip(1).all(|m| **m == message(m.id)));
}

#[test]
fn many_threads_read_one_chunk_put_away() {
    let mut messages = mailbox(1000);
    assert!(!away(&mut messages).is_empty());
    let messages = &messages;
    std::thread::scope(|scope| {
        for from in 0..8u64 {
            scope.spawn(move || {
                (1..=1000).for_each(|n| assert_eq!(messages.get(&((n + from * 97) % 1000 + 1)).unwrap().id, (n + from * 97) % 1000 + 1))
            });
        }
    });
}

/// Each question asked of the mail put away is answered as by the mail itself.
#[test]
fn every_trait_is_answered_alike_put_away_or_not() {
    use crate::FlagStatus;
    use crate::messages::Trait;
    use crate::sync::ServerMessage;
    let server = || ServerMessage { id: "S".into(), folder: "F".into(), thread: "T".into(), ..Default::default() };
    let changes: Vec<(Trait, fn(&mut Message))> = vec![
        (Trait::Flagged, |m| m.flag = FlagStatus::Complete),
        (Trait::SentClear, |m| (m.sent_clear, m.server) = (true, Default::default())),
        (Trait::Original, |m| m.original_wanted = true),
        (Trait::AsItCame, |m| m.original = Some(crate::Original { data: std::sync::Arc::new(vec![1; 10]), ..Default::default() }).into()),
        (Trait::AsItCame, |m| m.original = Some(crate::Original { kept: Some(name(1)), ..Default::default() }).into()),
        (Trait::Sending, |m| m.sending = true),
        (Trait::Gone, |m| m.server.as_mut().unwrap().gone = true),
        (Trait::Threadless, |m| m.server.as_mut().unwrap().thread = String::new()),
        (Trait::Marks, |m| m.read = !m.server.as_ref().unwrap().read.unwrap_or(false)),
        (Trait::Marks, |m| m.answered = true),
        (Trait::Marks, |m| m.forwarded = true),
        (Trait::ForwardedMark, |m| (m.synced, m.forwarded) = (Some(Default::default()), true)),
        (Trait::ForwardedMark, |m| (m.synced, m.keywords.words) = (Some(Default::default()), vec![crate::keywords::FORWARDED.into()])),
        (Trait::Categories, |m| (m.synced, m.categories) = (Some(Default::default()), vec!["Blue".to_string()].into())),
        (Trait::Categories, |m| (m.synced, m.keywords.words) = (Some(Default::default()), vec!["Blue".into()])),
        (Trait::Filing, |m| m.server.as_mut().unwrap().filing = Some(Default::default())),
    ];
    for (what, change) in changes {
        let mut messages = mailbox(3000);
        for id in 1..=3000 {
            let m = Mail::make_mut(messages.get_mut(&id).unwrap());
            (m.server, m.uid, m.read) = (Some(server()), 1, false);
        }
        change(Mail::make_mut(messages.get_mut(&1500).unwrap()));
        assert!(messages.with(what).any(|m| m.id == 1500), "{what:?} in memory");
        assert!(!away(&mut messages).is_empty());
        let mut other = messages.clone();
        assert!(messages.with(what).any(|m| m.id == 1500), "{what:?} put away");
        assert!(other.with_mut(what).any(|m| m.id == 1500), "{what:?} to change");
        let mut other = messages.clone();
        other.remove_with(what, |m| m.id == 1500);
        assert!(!other.contains_key(&1500) && other.len() == 2999, "{what:?} to take away");
    }
}

#[test]
fn the_messages_of_an_account_are_taken_away_without_unpacking_the_others() {
    let mut messages = mailbox(5000);
    Mail::make_mut(messages.get_mut(&3000).unwrap()).account = 9;
    let _ = away(&mut messages);
    let all = messages.chunks().len();
    messages.remove_of(|account| account == 9);
    assert!(messages.len() == 4999 && !messages.contains_key(&3000));
    assert!(messages.chunks().values().filter(|c| c.is_away()).count() >= all - 1);
}

#[test]
fn a_message_is_read_by_itself_and_many_unpack_their_chunk() {
    let was = mailbox(3000);
    let mut messages = was.clone();
    let _ = away(&mut messages);
    // The first and the last of a chunk, one in between and one kept beside.
    for id in [1024, 2047, 1500, 1024, 2047] {
        let m = messages.get(&id).unwrap();
        assert!(*m == *was.get(&id).unwrap() && Mail::same(m, was.get(&id).unwrap()));
        assert_eq!((m.kept.is_some(), m.header_block.kept), (id % 3 == 0, message(id).header_block.kept));
    }
    assert!(messages.get(&20).is_some() && messages.get(&5000).is_none());
    assert!(all_away(&messages), "a few messages don't unpack a thousand");
    for id in 1024..1034 {
        assert_eq!(messages.get(&id).unwrap().subject, format!("Subject {id}"));
    }
    assert_eq!(messages.chunks().values().filter(|c| !c.is_away()).count(), 1);
    // Changed and taken away after it was read by itself.
    let mut copy = was.clone();
    let _ = away(&mut copy);
    assert_eq!(copy.get(&2100).unwrap().subject, "Subject 2100");
    Mail::make_mut(copy.get_mut(&2100).unwrap()).subject = "Changed".into();
    assert_eq!(copy.get(&2100).unwrap().subject, "Changed");
    copy.remove(&2100);
    let _ = away(&mut copy);
    assert!(copy.get(&2100).is_none() && copy.get(&2101).is_some());
}

#[test]
fn a_message_taken_away_is_held_by_nothing_packed() {
    let mut messages = mailbox(3000);
    let _ = away(&mut messages);
    assert!(messages.get(&1500).is_some());
    let stamp = messages.stamps_named().find(|(id, _)| *id == 1500).unwrap().1;
    assert!(stamp.alive());
    messages.remove(&1500);
    assert!(!stamp.alive(), "not by the pack, nor as read by itself");
    let _ = away(&mut messages);
    assert!(messages.get(&1500).is_none() && messages.len() == 2999 && all_away(&messages));
}

#[test]
fn many_small_files_keep_a_message_out_of_the_pack() {
    let mut messages = mailbox(3000);
    let file = Attachment { name: "a.txt".into(), data: std::sync::Arc::new(vec![7; 1000]), ..Default::default() };
    Mail::make_mut(messages.get_mut(&1500).unwrap()).attachments = vec![file; 500];
    let _ = away(&mut messages);
    let chunk = messages.chunks().values().find(|c| c.has(1500)).unwrap();
    assert!(chunk.is_away() && chunk.beside().contains_key(&1500));
}

/// A draft whose words were lost while a change of it waits to go up is fetched for its words
/// alone (#3255), put away or not; one whose words are here still isn't.
#[test]
fn a_draft_that_waits_for_its_words_is_to_be_fetched_put_away_or_not() {
    let mut messages = mailbox(3000);
    for (id, earlier) in [(1400, true), (1500, false)] {
        let m = Mail::make_mut(messages.get_mut(&id).unwrap());
        (m.draft, m.unfetched) = (true, true);
        m.server_draft = Some(crate::sync::ServerDraft { pending: true, earlier, ..Default::default() }).into();
    }
    let asked = |messages: &Messages| messages.known().filter(|k| k.to_fetch).map(|k| k.id).collect::<Vec<_>>();
    assert_eq!(asked(&messages), [1400], "in memory");
    assert!(!away(&mut messages).is_empty());
    assert_eq!(asked(&messages), [1400], "put away");
}

/// A message emptied is held as it was by nobody once no copy of the map has it so, though its
/// chunk was packed: its files on disk can go with the next save (#3548 review).
#[test]
fn a_message_emptied_leaves_nothing_of_how_it_was() {
    let mail = |id: Id| crate::Mail::new(Message { id, subject: format!("Message {id}"), ..Default::default() });
    let mut messages: crate::Messages = (1..=500).map(|id| (id, mail(id))).collect();
    messages.look();
    messages.look();
    assert!(!messages.put_away(usize::MAX).is_empty());
    let (seven, eight) = (messages.get(&7).unwrap().stamp(), messages.get(&8).unwrap().stamp());
    let step = messages.clone();
    crate::Mail::make_mut(messages.get_to_empty(&7).unwrap()).subject.clear();
    assert!(seven.alive(), "a step to undo to has it still");
    drop(step);
    assert!(!seven.alive() && eight.alive());
    assert!(messages.get_to_empty(&501).is_none());
}

/// A pack still used, by a copy that follows it or by the chunk it was made of, holds no message
/// that no copy shows any more: changed, replaced or taken away, how it was is let go of, and
/// its files on disk with it.
#[test]
fn a_pack_still_used_holds_no_message_as_it_was() {
    let stamp = |messages: &Messages, id: Id| messages.get(&id).unwrap().stamp();
    for how in 0..3 {
        // (A step to undo to that shows the message otherwise, put away over the mailbox's pack.)
        let mut messages = mailbox(3000);
        let mut step = messages.clone();
        let earlier = stamp(&step, 1500);
        Mail::make_mut(messages.get_mut(&1500).unwrap()).subject = "Now".into();
        let now = stamp(&messages, 1500);
        step.look();
        step.look();
        let packed = away(&mut messages);
        step.follow(&packed);
        drop(packed);
        assert!(all_away(&step) && step.get(&1500).unwrap().subject == "Subject 1500");
        match how {
            0 => drop(messages.remove(&1500)),
            1 => Mail::make_mut(messages.get_mut(&1500).unwrap()).subject = "Later".into(),
            _ => drop(messages.insert(1500, Mail::new(message(1500)))),
        }
        assert!(!now.alive() && earlier.alive(), "way {how}: the step's pack held it");
        let _ = away(&mut messages);
        assert!(!now.alive() && all_away(&messages), "way {how}");
        assert_eq!(messages.get(&1500).map(|m| m.subject.clone()), [None, Some("Later".into()), Some("Subject 1500".into())][how]);
        assert_eq!((messages.len(), step.len()), (if how == 0 { 2999 } else { 3000 }, 3000));
        drop(step);
        assert!(!earlier.alive());
    }
}

/// Mail read all the time is put away after as long however far apart the looks are, but for the first
/// look: it may have been unpacked a moment before.
#[test]
fn a_longer_wait_between_looks_counts_for_as_long() {
    let mut messages = mailbox(1000);
    for _ in 0..3 {
        assert!(messages.put_away(usize::MAX).is_empty());
        messages.look_after(6);
        assert_eq!(messages.values().count(), 1000);
    }
    assert!(!messages.put_away(usize::MAX).is_empty());
}
