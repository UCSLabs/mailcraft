// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mail that a server took away stays in a large mailbox file until it is written whole again, which isn't at
//! every save. (What the owner removes goes with the next one: the engine's `store_removed_tests.rs`.)

use super::*;

/// What the file says of `what`, in its bytes.
fn holds(path: &Path, what: &str) -> bool {
    fs::read(path).unwrap().windows(what.len()).any(|w| w == what.as_bytes())
}

/// Mail a server took out: a large file waits a while before it is written whole again, and a new
/// run knows that there is some in it.
#[test]
fn mail_a_server_removed_goes_with_the_first_save_after_a_while_and_in_a_new_run() {
    let tmp = Temp::new("removed-by-server");
    let path = tmp.file();
    let mut mb = mailbox(3);
    let inbox = mb.inbox().unwrap();
    let ids: Vec<Id> = (0..900)
        .map(|i| {
            let mut m = Message { folder: inbox, subject: format!("Bulk {i}."), ..Default::default() };
            m.body.text = "x".repeat(INLINE_MAX - 24);
            mb.add_message(m).unwrap()
        })
        .collect();
    save(&path, &mb).unwrap();
    assert!(!whole_again_after(fs::metadata(&path).unwrap().len()).is_zero());
    let later = || lock(&shared(&path).state).whole_at = None;
    mb.remove_messages(&ids[..1]).unwrap();
    assert!(!save(&path, &mb).unwrap().compacted, "just written whole");
    assert!(holds(&path, "Bulk 0."));
    later();
    mb.message_mut(ids[5]).unwrap().read ^= true;
    assert!(save(&path, &mb).unwrap().compacted);
    assert!(!holds(&path, "Bulk 0."));
    // Left in the file when the program ends: the next run's first save takes it out.
    mb.remove_messages(&ids[1..2]).unwrap();
    assert!(!save(&path, &mb).unwrap().compacted);
    later();
    let mut mb = open(&path).unwrap().mailbox;
    assert!(holds(&path, "Bulk 1."));
    mb.message_mut(ids[5]).unwrap().read ^= true;
    assert!(save(&path, &mb).unwrap().compacted);
    assert!(!holds(&path, "Bulk 1."));
}

#[test]
fn a_large_mailbox_waits_longer_than_a_small_one_and_an_hour_at_most() {
    assert_eq!(whole_again_after(200 << 10), Duration::ZERO);
    assert_eq!(whole_again_after(64 << 20), Duration::from_secs(256));
    assert_eq!(whole_again_after(u64::MAX), Duration::from_secs(3600));
}

#[test]
fn the_pause_grows_to_six_hours() {
    let of = |tries, live| NotWhole { at: Instant::now(), tries, why: String::new() }.pause(live).as_secs();
    assert_eq!([of(1, 0), of(2, 0), of(5, 0), of(40, 0), of(1, 1 << 30), of(u32::MAX, u64::MAX)], [60, 120, 960, 21_600, 3600, 21_600]);
}
