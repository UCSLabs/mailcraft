// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of `taskbar_count.rs`.

use super::*;

#[test]
fn the_dot_is_a_red_point_on_a_clear_square() {
    let bytes = super::dot_icon();
    assert_eq!(&bytes[..6], &[0, 0, 1, 0, 1, 0]);
    assert_eq!(bytes.len(), 22 + 40 + 16 * 16 * 4 + 4 * 16);
    let at = |x: usize, y: usize| {
        let row = 15 - y;
        let i = 62 + row * 64 + x * 4;
        [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
    };
    assert_eq!(at(0, 0), [0, 0, 0, 0]);
    assert_eq!(at(15, 15), [0, 0, 0, 0]);
    assert_eq!(at(7, 7), [32, 32, 220, 255]);
}

#[test]
fn the_label_is_the_count_up_to_99_and_nothing_at_zero() {
    assert_eq!(label(0), None);
    assert_eq!(label(1).as_deref(), Some("1"));
    assert_eq!(label(99).as_deref(), Some("99"));
    assert_eq!(label(100).as_deref(), Some("99+"));
    assert_eq!(label(12_345).as_deref(), Some("99+"));
    assert_eq!(label(usize::MAX).as_deref(), Some("99+"));
}

#[test]
fn what_the_overlay_shows_for_each_badge() {
    use mailcraft_ui_egui::alerts::TaskbarBadge;
    assert_eq!(shown(TaskbarBadge::Nothing, String::new()), Shown::Nothing);
    assert_eq!(shown(TaskbarBadge::Dot, "New mail".into()), Shown::Dot { words: "New mail".into() });
    assert_eq!(
        shown(TaskbarBadge::Count(250), "250 unread messages".into()),
        Shown::Count { label: "99+".into(), words: "250 unread messages".into() }
    );
    assert_eq!(shown(TaskbarBadge::Count(0), String::new()), Shown::Nothing);
}

#[test]
fn windows_is_told_only_when_what_is_shown_changes() {
    let now = std::time::Instant::now();
    let soon = Some(now + std::time::Duration::from_secs(30));
    let later = Some(now + std::time::Duration::from_secs(3));
    let dot = Shown::Dot { words: "New mail".into() };
    let seven = Shown::Count { label: "7".into(), words: "7 unread messages".into() };
    let eight = Shown::Count { label: "8".into(), words: "8 unread messages".into() };
    // The same dot waits to be sent again; a change does not.
    assert!(!send_overlay(&dot, &dot, now, None, soon));
    assert!(send_overlay(&dot, &dot, now + std::time::Duration::from_secs(30), None, soon));
    assert!(send_overlay(&Shown::Nothing, &dot, now, None, soon));
    assert!(!send_overlay(&Shown::Nothing, &dot, now, later, None), "a failure waits out its retry");
    assert!(!send_overlay(&Shown::Nothing, &Shown::Nothing, now, None, None));
    assert!(!send_overlay(&Shown::Nothing, &Shown::Nothing, now + std::time::Duration::from_secs(30), None, soon));
    // The count: an unchanged number is not sent on every frame; a new one, or the dot, is.
    assert!(!send_overlay(&seven, &seven, now, None, soon));
    assert!(send_overlay(&seven, &eight, now, None, soon));
    assert!(send_overlay(&seven, &dot, now, None, soon));
    assert!(send_overlay(&seven, &Shown::Nothing, now, None, soon));
}

#[test]
fn the_count_follows_the_unread_mail_in_the_inboxes() {
    use mailcraft_model::{Account, AccountKind, FolderKind, Mailbox, Message};
    let mut mailbox = Mailbox::default();
    let account = mailbox.add_account(Account { kind: AccountKind::Imap, email: "avery@example.org".into(), ..Default::default() });
    let inbox = mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let ids: Vec<_> = (0..3).map(|_| mailbox.add_message(Message { account, folder: inbox, ..Default::default() }).unwrap()).collect();
    let mut session = mailcraft_engine::Session::new(mailbox);
    let count = |session: &mut mailcraft_engine::Session| label(crate::tray::unread_inbox_count(session));
    assert_eq!(count(&mut session).as_deref(), Some("3"));
    session.run("mail.markRead", &serde_json::json!({"id": ids[0]})).unwrap();
    assert_eq!(count(&mut session).as_deref(), Some("2"), "reading one takes the count down");
    for id in &ids[1..] {
        session.run("mail.markRead", &serde_json::json!({"id": id})).unwrap();
    }
    assert_eq!(count(&mut session), None, "nothing unread shows nothing");
}

/// The pixel at `(x, y)` of a picture `side` wide.
fn pixel(rgba: &[u8], side: usize, x: usize, y: usize) -> [u8; 4] {
    let i = (y * side + x) * 4;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

#[test]
fn the_count_is_white_figures_on_a_red_disc_at_every_size() {
    for side in [16, 20, 24, 32] {
        for text in ["1", "7", "42", "99", "99+"] {
            let rgba = count_rgba(text, side);
            assert_eq!(rgba.len(), side * side * 4);
            // The corners are clear, the edge's middle is red, and some of the inside is white.
            assert_eq!(pixel(&rgba, side, 0, 0)[3], 0, "{text} at {side}");
            assert_eq!(pixel(&rgba, side, side - 1, side - 1)[3], 0, "{text} at {side}");
            assert_eq!(pixel(&rgba, side, side / 2, 0), [220, 32, 32, 255], "{text} at {side}");
            let white = (0..side * side).filter(|i| pixel(&rgba, side, i % side, i / side) == [255, 255, 255, 255]).count();
            assert!(white > 4, "{text} at {side}: {white} white pixels");
            // The figures keep inside the disc: no white pixel is part clear.
            assert!((0..side * side).all(|i| {
                let p = pixel(&rgba, side, i % side, i / side);
                p[..3] != [255, 255, 255] || p[3] == 255
            }));
        }
    }
    // Every count up to 99, and 99+, has figures at 16 pixels.
    for n in 1..=100 {
        let Some(text) = label(n) else { panic!("{n}") };
        assert!(figures(&text, 16).iter().any(|lit| *lit), "{text}");
    }
    // A figure that isn't drawn gives the plain disc rather than a part of the label.
    assert!(!figures("1x", 16).iter().any(|lit| *lit));
}

#[test]
fn the_count_icon_is_an_ico_of_one_picture() {
    for side in [16, 24, 32] {
        let rgba = count_rgba("42", side);
        let bytes = ico(side, &rgba);
        let mask_row = side.div_ceil(32) * 4;
        assert_eq!(&bytes[..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(usize::from(bytes[6]), side);
        assert_eq!(bytes.len(), 22 + 40 + side * side * 4 + mask_row * side);
        // Bottom row first, blue green red alpha: the top row's middle is the disc's red.
        let top = 62 + (side - 1) * side * 4 + (side / 2) * 4;
        assert_eq!(&bytes[top..top + 4], &[32, 32, 220, 255]);
    }
    // Too few bytes give a clear square, not a panic.
    assert!(ico(16, &[]).len() > 62);
}
