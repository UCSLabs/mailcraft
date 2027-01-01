// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of `taskbar_count.rs`.

use super::*;

#[test]
fn the_dot_is_a_red_point_on_a_clear_square() {
    let bytes = ico(16, &dot_rgba(16));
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
    // Nine pixels across, with a hard edge.
    assert!((0..16).all(|x| at(x, 7)[3] == if (3..=11).contains(&x) { 255 } else { 0 }));
}

/// On a scaled screen the dot is drawn at the size it is shown at, not stretched (#3132 review).
#[test]
fn the_dot_is_the_same_share_of_the_icon_at_every_size() {
    for side in [20, 24, 32, 40, 48, 64] {
        let rgba = dot_rgba(side);
        assert_eq!(rgba.len(), side * side * 4);
        let covers: Vec<f32> = (0..side * side).map(|at| f32::from(pixel(&rgba, side, at % side, at / side)[3]) / 255.0).collect();
        let share = covers.iter().sum::<f32>() / (side * side) as f32;
        let round = std::f32::consts::PI * 4.5 * 4.5 / 256.0;
        assert!((share - round).abs() < 0.01, "{side}: {share} of the icon, not {round}");
        assert!(covers.iter().any(|c| *c > 0.0 && *c < 1.0), "{side}: a smooth edge");
        assert_eq!(pixel(&rgba, side, 0, 0), [0; 4], "{side}: a clear corner");
        let middle = side * 15 / 32;
        assert_eq!(pixel(&rgba, side, middle, middle), [220, 32, 32, 255], "{side}: a full middle");
    }
}

/// Windows takes the icons from the file they are handed over in, and the file is gone after.
#[cfg(target_os = "windows")]
#[test]
fn windows_loads_the_icons_at_every_size() {
    for side in [16usize, 20, 24, 32, 64] {
        assert!(load_icon(&ico(side, &dot_rgba(side)), side as i32).is_ok(), "the dot at {side}");
        assert!(load_icon(&ico(side, &count_rgba("12", side)), side as i32).is_ok(), "a count at {side}");
    }
    assert!(load_icon(b"no icon", 16).is_err());
}

/// What goes to the taskbar is drawn at the side asked for, and again for another (#3132 review).
#[cfg(target_os = "windows")]
#[test]
fn the_icon_handed_over_is_of_the_size_of_the_screen() {
    let dot = Shown::Dot { words: "New mail".into() };
    let seven = Shown::Count { label: "7".into(), words: "7 unread messages".into() };
    let mut icons = Icons::new();
    for side in [16, 24, 20] {
        for want in [&dot, &seven] {
            let info = icons.icon(want, side).unwrap().unwrap().GetIconInfo().unwrap();
            assert_eq!(info.hbmColor.GetObject().unwrap().bmWidth, side, "{want:?} at {side}");
        }
        assert_eq!(icons.dot.as_ref().unwrap().0, side);
    }
    assert_eq!(icons.counts.len(), 3);
    assert!(icons.icon(&Shown::Nothing, 24).unwrap().is_none());
    assert_eq!([1.0, 1.25, 1.5, 2.0].map(small_icon_side), [16, 20, 24, 32]);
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
    assert!(!send_overlay((&dot, 16), (&dot, 16), now, None, soon));
    assert!(send_overlay((&dot, 16), (&dot, 16), now + std::time::Duration::from_secs(30), None, soon));
    assert!(send_overlay((&Shown::Nothing, 16), (&dot, 16), now, None, soon));
    assert!(!send_overlay((&Shown::Nothing, 16), (&dot, 16), now, later, None), "a failure waits out its retry");
    assert!(!send_overlay((&Shown::Nothing, 16), (&Shown::Nothing, 16), now, None, None));
    assert!(!send_overlay((&Shown::Nothing, 16), (&Shown::Nothing, 16), now + std::time::Duration::from_secs(30), None, soon));
    // The count: an unchanged number is not sent on every frame; a new one, or the dot, is.
    assert!(!send_overlay((&seven, 16), (&seven, 16), now, None, soon));
    assert!(send_overlay((&seven, 16), (&eight, 16), now, None, soon));
    assert!(send_overlay((&seven, 16), (&dot, 16), now, None, soon));
    assert!(send_overlay((&seven, 16), (&Shown::Nothing, 16), now, None, soon));
    // On a screen of another scale the same icon is drawn again at once; nothing needs none.
    for same in [&dot, &seven] {
        assert!(send_overlay((same, 16), (same, 24), now, None, soon));
        assert!(!send_overlay((same, 16), (same, 24), now, later, soon), "a failure waits out its retry");
    }
    assert!(!send_overlay((&Shown::Nothing, 16), (&Shown::Nothing, 24), now, None, None));
}

/// A time to try again that has passed is let go of once nothing is to be sent: it would ask for
/// frame after frame.
#[cfg(target_os = "windows")]
#[test]
fn a_failure_is_not_waited_out_once_nothing_is_wanted() {
    let mut icons = Icons::new();
    // (No window to mark: it fails.)
    assert!(icons.hand(Shown::Dot { words: "New mail".into() }, None).is_some_and(|at| at > std::time::Instant::now()));
    icons.retry_at = Some(std::time::Instant::now());
    assert_eq!(icons.hand(Shown::Nothing, None), None);
}

/// The badge goes on the window whose number it is given and on no other, whichever is in front.
/// (Any program's windows do for the look-up; none is opened or marked here.)
#[cfg(target_os = "windows")]
#[test]
fn the_badges_window_is_the_one_with_its_number() {
    let mut all = Vec::new();
    let _ = winsafe::EnumWindows(|hwnd| {
        all.push(hwnd.ptr().addr().cast_signed());
        all.len() < 20
    });
    for number in all {
        // (One of another program may have closed meanwhile.)
        assert!(numbered(number).is_none_or(|hwnd| hwnd.ptr().addr().cast_signed() == number));
    }
    assert!(numbered(0).is_none(), "no window, rather than another one");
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
fn the_count_is_white_figures_on_a_red_disc_in_a_ring_at_every_size() {
    for side in [16, 20, 24, 32] {
        let ring = side / 16;
        for text in ["1", "7", "42", "99", "99+"] {
            let rgba = count_rgba(text, side);
            assert_eq!(rgba.len(), side * side * 4);
            // The corners are clear; the top of the edge is the ring, and just inside it the red.
            assert_eq!(pixel(&rgba, side, 0, 0)[3], 0, "{text} at {side}");
            assert_eq!(pixel(&rgba, side, side - 1, side - 1)[3], 0, "{text} at {side}");
            let top = pixel(&rgba, side, side / 2, 0);
            assert!(top[..3] == RING && top[3] > 200, "{text} at {side}: {top:?}");
            assert_eq!(pixel(&rgba, side, side / 2, ring + 1), [RED[0], RED[1], RED[2], 255], "{text} at {side}");
            // The figures are there, and keep inside the red disc.
            let room = side as f32 - 2.0 * side as f32 / 16.0;
            let lit = figures(text, side, room);
            assert!(lit.iter().filter(|c| **c > 0.5).count() > 3, "{text} at {side}");
            let centre = side as f32 / 2.0;
            for (i, c) in lit.iter().enumerate() {
                let (dx, dy) = ((i % side) as f32 + 0.5 - centre, (i / side) as f32 + 0.5 - centre);
                assert!(*c == 0.0 || (dx * dx + dy * dy).sqrt() < room / 2.0, "{text} at {side}: a figure leaves the disc");
            }
        }
    }
    // Every count up to 99, and 99+, has figures at 16 pixels.
    for n in 1..=100 {
        let Some(text) = label(n) else { panic!("{n}") };
        assert!(figures(&text, 16, 14.0).iter().any(|c| *c > 0.5), "{text}");
    }
    // A figure that isn't in the face gives the plain disc rather than part of the label.
    assert!(figures("1\u{10fffd}", 16, 14.0).iter().all(|c| *c == 0.0));
    assert!(figures("", 16, 14.0).iter().all(|c| *c == 0.0));
}

/// The figures' ink box in a `side` square, to a fraction of a pixel: from the first inked column
/// to the last and the first inked row to the last, an edge column or row counting for as much
/// of it as is covered. Its middle's distance from the square's middle.
fn ink_box_offset(lit: &[f32], side: usize) -> (f32, f32) {
    let (mut cols, mut rows) = (vec![0.0f32; side], vec![0.0f32; side]);
    for (i, c) in lit.iter().enumerate() {
        cols[i % side] = cols[i % side].max(*c);
        rows[i / side] = rows[i / side].max(*c);
    }
    let extent = |m: &[f32]| {
        let first = m.iter().position(|v| *v > 0.05).unwrap();
        let last = m.iter().rposition(|v| *v > 0.05).unwrap();
        (first as f32 + 1.0 - m[first], last as f32 + m[last])
    };
    let ((l, r), (t, b)) = (extent(&cols), extent(&rows));
    let centre = side as f32 / 2.0;
    ((l + r) / 2.0 - centre, (t + b) / 2.0 - centre)
}

/// How far the middle of the whole picture (by alpha) is from the square's middle.
fn disc_offset(rgba: &[u8], side: usize) -> (f32, f32) {
    let centre = side as f32 / 2.0;
    let (mut all, mut ax, mut ay) = (0.0f32, 0.0f32, 0.0f32);
    for y in 0..side {
        for x in 0..side {
            let a = f32::from(pixel(rgba, side, x, y)[3]);
            (all, ax, ay) = (all + a, ax + a * (x as f32 + 0.5), ay + a * (y as f32 + 0.5));
        }
    }
    (ax / all - centre, ay / all - centre)
}

#[test]
fn the_figures_and_the_disc_sit_in_the_middle() {
    for side in [16, 20, 24, 32] {
        let room = side as f32 - 2.0 * side as f32 / 16.0;
        for text in ["1", "7", "42", "99", "99+"] {
            let (fx, fy) = ink_box_offset(&figures(text, side, room), side);
            let (dx, dy) = disc_offset(&count_rgba(text, side), side);
            eprintln!("{side} px {text:>3}: ink box {fx:+.3}, {fy:+.3}; disc {dx:+.3}, {dy:+.3}");
            assert!(dx.abs() <= 0.01 && dy.abs() <= 0.01, "{text} at {side}: disc {dx}, {dy} from the middle");
            // Two figures stay where "42" and "99" were judged right; the others' ink box is in
            // the middle.
            let kept = [
                (16, "42", (-0.126, -0.201)),
                (16, "99", (0.101, 0.045)),
                (20, "42", (-0.160, -0.292)),
                (20, "99", (0.060, 0.171)),
                (24, "42", (-0.474, -0.134)),
                (24, "99", (0.038, -0.079)),
                (32, "42", (-0.538, -0.469)),
                (32, "99", (0.003, -0.062)),
            ];
            match kept.iter().find(|(s, t, _)| *s == side && *t == text) {
                Some((_, _, (x, y))) => assert!((fx - x).abs() <= 0.01 && (fy - y).abs() <= 0.01, "{text} at {side} moved: {fx}, {fy}"),
                // A lone "1" is centred on its upright (its flag sticks out to the left).
                None if text == "1" => assert!(fy.abs() <= 0.5, "1 at {side}: ink box {fx}, {fy} from the middle"),
                None => assert!(fx.abs() <= 0.5 && fy.abs() <= 0.5, "{text} at {side}: ink box {fx}, {fy} from the middle"),
            }
        }
    }
}

#[test]
fn a_lone_one_stands_half_a_pixel_right_of_the_middle_and_sharp_where_it_can() {
    for side in [16, 20, 24, 32] {
        let room = side as f32 - 2.0 * side as f32 / 16.0;
        let lit = figures("1", side, room);
        // The row through the middle of the figure holds the upright alone.
        let row = &lit[(side / 2) * side..(side / 2 + 1) * side];
        let ink: f32 = row.iter().sum();
        let middle = row.iter().enumerate().map(|(x, c)| c * (x as f32 + 0.5)).sum::<f32>() / ink - side as f32 / 2.0;
        let solid = row.iter().filter(|c| **c > 0.95).count();
        let sharp = row.iter().all(|c| *c > 0.95 || *c < 0.05);
        eprintln!("{side} px 1: upright {ink:.2} px wide, {middle:+.3} px from the middle, sharp {sharp}");
        assert!((middle - 0.5).abs() <= 0.05, "1 at {side}: upright {middle} from the middle");
        // Where it is sharp: whole pixels, an odd number of them about a pixel's middle.
        if sharp {
            assert!(!solid.is_multiple_of(2), "1 at {side}: {row:?}");
        }
    }
    // Sharp at 100 %, where an odd upright is within three quarters of a pixel of its own width.
    let row = figures("1", 16, 14.0);
    assert!(row[8 * 16..9 * 16].iter().all(|c| *c > 0.95 || *c < 0.05));
}

#[test]
fn white_figures_read_on_the_red() {
    // WCAG 2's contrast ratio: at least 4.5 to 1.
    let channel = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let luminance = 0.2126 * channel(RED[0]) + 0.7152 * channel(RED[1]) + 0.0722 * channel(RED[2]);
    assert!(1.05 / (luminance + 0.05) >= 4.5);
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
        // Bottom row first, blue green red alpha: a row near the top is the disc's red.
        let row = side - 1 - (side / 16 + 1);
        let at = 62 + row * side * 4 + (side / 2) * 4;
        assert_eq!(&bytes[at..at + 4], &[RED[2], RED[1], RED[0], 255]);
    }
    // Too few bytes give a clear square, not a panic.
    assert!(ico(16, &[]).len() > 62);
}
