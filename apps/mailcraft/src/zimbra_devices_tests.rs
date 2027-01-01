// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The sign-in ledger: a job goes with the newest token its device brought, jobs of one
//! account sign in one at a time, and what happens to a token the server answered badly.

use std::sync::mpsc::channel;
use std::thread;

use super::*;

fn credentials(token: &str, device: &str) -> Credentials {
    Credentials { password: Secret::new("open sesame"), trusted: Some((Secret::new(token), device.to_string())), ..Default::default() }
}

fn trusted(credentials: &Credentials) -> (String, String) {
    let (token, device) = credentials.trusted.as_ref().unwrap();
    (token.expose().to_string(), device.clone())
}

fn brought(token: &str, device: &str) -> mailcraft_zimbra::Trust {
    mailcraft_zimbra::Trust { token: Some(Secret::new(token)), device: device.to_string() }
}

#[test]
fn a_turn_goes_with_the_newest_token_its_device_brought() {
    let devices = Devices::default();
    let k = key(" https://post.example.example/ ", "klara", "klara@post.example.example");

    let mut first = credentials("T0", "device-a");
    let mut turn = devices.turn(k.clone(), &mut first);
    turn.keep(&brought("T1", "device-a"));
    assert_eq!(trusted(&first), ("T0".to_string(), "device-a".to_string()), "the first turn goes with what it had");
    drop(turn);

    let mut second = credentials("T0", "device-a");
    let turn = devices.turn(k.clone(), &mut second);
    assert_eq!(trusted(&second), ("T1".to_string(), "device-a".to_string()), "the same device's next sign-in goes with what the first brought");
    drop(turn);

    let mut another_device = credentials("T0", "device-b");
    let turn = devices.turn(k.clone(), &mut another_device);
    assert_eq!(trusted(&another_device), ("T0".to_string(), "device-b".to_string()), "a different device isn't given the token");
    drop(turn);

    let mut another_user = credentials("T0", "device-a");
    let turn = devices.turn(key("https://post.example.example/", "nils", "klara@post.example.example"), &mut another_user);
    assert_eq!(trusted(&another_user).0, "T0".to_string(), "another account isn't given the token");
    drop(turn);

    let mut another_server = credentials("T0", "device-a");
    let turn = devices.turn(key("https://other.example.example/", "klara", "klara@post.example.example"), &mut another_server);
    assert_eq!(trusted(&another_server).0, "T0".to_string(), "another server isn't given the token");
    drop(turn);

    let mut with_a_code = Credentials { password: Secret::new("open sesame"), code: Some(Secret::new("482910")), ..Default::default() };
    let turn = devices.turn(k.clone(), &mut with_a_code);
    assert!(with_a_code.trusted.is_none(), "a sign-in with a code isn't given the token");
    drop(turn);
}

#[test]
fn a_second_turn_waits_for_the_firsts_sign_in_to_be_over() {
    let devices = Devices::default();
    let k = key("https://post.example.example/", "klara", "klara@post.example.example");

    let mut first = credentials("T0", "device-a");
    let mut first_turn = devices.turn(k.clone(), &mut first);

    let (started, ready) = channel::<()>();
    let (in_with, got_in) = channel::<String>();
    thread::scope(|s| {
        s.spawn(|| {
            let mut second = credentials("T0", "device-a");
            let _ = started.send(());
            let turn = devices.turn(k.clone(), &mut second);
            let _ = in_with.send(trusted(&second).0);
            drop(turn);
        });
        ready.recv().unwrap();
        // While the first turn is held the second can't be in (the entry's lock has it wait);
        // the channel can't have fired — no waiting is needed to know that.
        assert!(got_in.try_recv().is_err());
        first_turn.keep(&brought("T1", "device-a"));
        drop(first_turn);
        assert_eq!(got_in.recv().unwrap(), "T1".to_string(), "let in once the first let go, going with the brought token");
    });
}

#[test]
fn a_refused_token_ends_the_entry_a_lost_network_doesnt() {
    let devices = Devices::default();
    let k = key("https://post.example.example/", "klara", "klara@post.example.example");

    let mut first = credentials("T0", "device-a");
    let mut turn = devices.turn(k.clone(), &mut first);
    turn.keep(&brought("T1", "device-a"));
    drop(turn);

    // The next sign-in goes with T1 and is refused for it: the entry forgets the dead token.
    let mut second = credentials("T0", "device-a");
    let mut turn = devices.turn(k.clone(), &mut second);
    assert_eq!(trusted(&second).0, "T1".to_string());
    turn.clear();
    drop(turn);

    let mut third = credentials("T0", "device-a");
    let turn = devices.turn(k.clone(), &mut third);
    assert_eq!(trusted(&third).0, "T0".to_string(), "the refused token isn't handed on");
    drop(turn);

    // A sign-in that never got an answer keeps the entry for the next job.
    let mut fourth = credentials("T0", "device-a");
    let mut turn = devices.turn(k.clone(), &mut fourth);
    turn.keep(&brought("T2", "device-a"));
    drop(turn);
    let mut fifth = credentials("T0", "device-a");
    let turn = devices.turn(k.clone(), &mut fifth);
    assert_eq!(trusted(&fifth).0, "T2".to_string(), "a token isn't lost to a network failure");
    drop(turn);
}

#[test]
fn a_give_back_empties_the_entry() {
    let devices = Devices::default();
    let k = key("https://post.example.example/", "klara", "klara@post.example.example");

    let mut job = credentials("T0", "device-a");
    let mut turn = devices.turn(k.clone(), &mut job);
    turn.keep(&brought("T1", "device-a"));
    drop(turn);

    let mut revoke = credentials("T0", "device-a");
    let mut turn = devices.turn(k.clone(), &mut revoke);
    assert_eq!(trusted(&revoke).0, "T1".to_string(), "the give-back goes with the newest token too");
    turn.clear();
    drop(turn);

    let mut next = credentials("T0", "device-a");
    let turn = devices.turn(k.clone(), &mut next);
    assert_eq!(trusted(&next).0, "T0".to_string(), "the given-back token isn't handed on");
    drop(turn);
    assert!(devices.entries.lock().unwrap().get(&k).unwrap().lock().unwrap().is_none(), "the entry stays, empty");
}
