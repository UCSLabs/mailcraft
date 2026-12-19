// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A same-file reload that cancels a running Exchange browse: the kept listing sends the account
//! back into the round at once, instead of the browse waiting for a whole later round (#1270
//! review round 28).

use mailcraft_engine::Session;

use crate::{MailApp, Services};

const NOW: i64 = 1_791_993_600;

/// A window mid-browse on account 9: the run carries the older opening (the same file reopened
/// advanced the mailbox), and its pieces hold the last piece of that superseded run.
fn running_browse(browse: bool, asked: bool) -> (MailApp, std::sync::mpsc::Sender<mailcraft_model::sync::EwsMailResult>) {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    a.autosave = false;
    if asked {
        a.session.public_folders.insert(9, mailcraft_engine::cmd::public_folders::Listing { asked: true, ..Default::default() });
    }
    let (tx, rx) = std::sync::mpsc::channel();
    a.sync_rx =
        Some(crate::MailRun::Ews { account: 9, opening: a.session.openings() + 1, browse, picks: Vec::new(), caches: Vec::new(), pieces: rx });
    (a, tx)
}

/// The reload throws the running browse read away, but the listing is still asked: the account
/// goes back first in line, so a fresh run asks the browse again instead of the browse waiting
/// for the next whole round (#1270 review round 28).
#[test]
fn a_same_file_reload_sends_the_asked_browse_back_into_the_round() {
    let (mut a, tx) = running_browse(true, true);
    tx.send(mailcraft_model::sync::EwsMailResult::default()).unwrap();
    a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
    assert!(a.sync_rx.is_none(), "the superseded run is dropped");
    assert_eq!(a.session.driver.round.round(), vec![9], "the account with the kept browse goes back first in line");
}

/// Siblings: a run of an account with nothing asked — and a run that never browsed — are simply
/// dropped; only the pending browse is worth a place in the line.
#[test]
fn a_reload_without_a_pending_browse_leaves_the_line_alone() {
    let (mut a, tx) = running_browse(true, false);
    tx.send(mailcraft_model::sync::EwsMailResult::default()).unwrap();
    a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
    assert!(a.sync_rx.is_none());
    assert!(a.session.driver.round.round().is_empty(), "nothing asked, nothing to redo");
    let (mut a, tx) = running_browse(false, true);
    tx.send(mailcraft_model::sync::EwsMailResult::default()).unwrap();
    a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
    assert!(a.session.driver.round.round().is_empty(), "a run without a browse gives the line nothing");
}
