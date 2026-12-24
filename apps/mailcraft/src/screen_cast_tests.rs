// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use crate::screen_cast::lists_a_cast;

#[test]
fn a_shared_screen_is_seen() {
    let listing = "\tid 217, type PipeWire:Interface:Node/3\n \t\tnode.name = \"gnome-shell\"\n \t\tmedia.class = \"Stream/Output/Video\"\n";
    assert!(lists_a_cast(listing));
}

#[test]
fn a_camera_or_a_viewer_is_not_a_shared_screen() {
    let listing = "\tid 30\n \t\tmedia.class = \"Video/Source\"\n\tid 214\n \t\tmedia.class = \"Stream/Input/Video\"\n";
    assert!(!lists_a_cast(listing));
    assert!(!lists_a_cast(""));
}

#[test]
fn a_wlroots_or_hyprland_share_is_seen_and_a_camera_is_not() {
    let wlr = "\tid 80, type PipeWire:Interface:Node/3\n \t\tnode.name = \"xdpw-stream-7\"\n \t\tmedia.class = \"Video/Source\"\n";
    assert!(lists_a_cast(wlr));
    let hypr = "\tid 81, type PipeWire:Interface:Node/3\n \t\tmedia.class = \"Video/Source\"\n \t\tnode.name = \"xdph-streaming-2\"\n";
    assert!(lists_a_cast(hypr));
    // A camera before a portal's other node: the name is the camera's own, not the next node's.
    let camera = "\tid 30, type PipeWire:Interface:Node/3\n \t\tmedia.class = \"Video/Source\"\n \t\tnode.name = \"v4l2_input.usb-cam\"\n\tid 31, type PipeWire:Interface:Node/3\n \t\tnode.name = \"xdpw-stream-1\"\n \t\tmedia.class = \"Stream/Input/Video\"\n";
    assert!(!lists_a_cast(camera));
}

#[test]
fn no_share_holds_only_while_the_answer_is_fresh() {
    use crate::screen_cast::{CASTING, FRESH_MS, NONE, shows_mail};
    assert!(shows_mail(NONE, 0));
    assert!(shows_mail(NONE, FRESH_MS));
    // pw-cli hung after its last "no share": hide, as an unknown answer does.
    assert!(!shows_mail(NONE, FRESH_MS + 1));
    assert!(!shows_mail(CASTING, 0));
}

/// Streamer mode turned Off and on again while `pw-cli` was asked (#2918): its answer is dropped,
/// as a share may have started meanwhile, and the window hides until one asked since comes.
#[test]
fn an_answer_asked_before_an_off_is_dropped() {
    use crate::screen_cast::{Answer, NONE, shows_mail};
    let mut last = Answer::new();
    assert_eq!(last.take(last.offs, NONE, 1000, 1100), Some(true));
    assert_eq!(last.take(last.offs, NONE, 1500, 1600), Some(false), "the same answer, still fresh");
    let asked = last.offs;
    last.forget();
    assert_eq!(last.take(asked, NONE, 2000, 2100), None);
    assert!(!shows_mail(last.state, 0));
    assert_eq!(last.take(last.offs, NONE, 2500, 2600), Some(true));
    assert!(shows_mail(last.state, 0));
}

/// A slow `pw-cli` (#2918): the last "no share" went stale before the next came, so the window
/// hid, and the next draws it again, however soon after the last it was asked.
#[test]
fn an_answer_given_after_the_last_went_stale_draws_the_window() {
    use crate::screen_cast::{Answer, FRESH_MS, NONE};
    let mut last = Answer::new();
    assert_eq!(last.take(last.offs, NONE, 1000, 1500), Some(true));
    let given = 1000 + FRESH_MS + 200;
    assert_eq!(last.take(last.offs, NONE, 2000, given), Some(true));
    assert_eq!(last.take(last.offs, NONE, given + 500, given + 600), Some(false), "the same answer, still fresh");
}
