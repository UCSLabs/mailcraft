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
fn no_share_holds_only_while_the_answer_is_fresh() {
    use crate::screen_cast::{CASTING, FRESH_MS, NONE, shows_mail};
    assert!(shows_mail(NONE, 0));
    assert!(shows_mail(NONE, FRESH_MS));
    // pw-cli hung after its last "no share": hide, as an unknown answer does.
    assert!(!shows_mail(NONE, FRESH_MS + 1));
    assert!(!shows_mail(CASTING, 0));
}
