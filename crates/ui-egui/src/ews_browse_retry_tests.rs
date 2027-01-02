// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A same-file reload that cancels a running Exchange browse: the kept listing sends the account
//! back into the round at once, instead of the browse waiting for a whole later round (#1270
//! review round 28).

use mailcraft_engine::Session;

use crate::refused_sign_in::tests::Kept;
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
    a.session.path = Some("mailbox.mailcraft".into());
    a.sync_rx = Some(crate::MailRun::Ews {
        account: 9,
        opening: a.session.openings(),
        browse: browse.then_some(0),
        picks: Vec::new(),
        caches: Vec::new(),
        pieces: rx,
    });
    let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
    a.session.replace_mailbox(mailbox, path);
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

/// A refused run displaced by a same-file reload fails its kept browse instead of putting the
/// account back in line to ask with the refused password, for the first run and one beside it.
#[test]
fn an_old_refused_run_fails_its_kept_browse_instead_of_requeueing() {
    for mode in ["piece", "disconnect"] {
        for beside in [false, true] {
            let (mut a, account) = app_with_asked_browse(4);
            let (tx, rx) = std::sync::mpsc::channel();
            if beside {
                let mut run = crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx);
                run.refused = true;
                a.ews_extra.push(run);
            } else {
                a.sync_refused = true;
                a.sync_rx = Some(crate::MailRun::Ews {
                    account,
                    opening: a.session.openings(),
                    browse: Some(4),
                    picks: Vec::new(),
                    caches: Vec::new(),
                    pieces: rx,
                });
            }
            let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
            a.session.replace_mailbox(mailbox, path);
            if mode == "piece" {
                tx.send(mailcraft_model::sync::EwsMailResult::default()).unwrap();
            } else {
                drop(tx);
            }
            if beside {
                a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            } else {
                a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            }
            let listing = a.session.public_folders.get(&account).expect("the kept listing stands");
            assert!(!listing.asked && listing.failed, "mode {mode}, beside {beside}: the refused browse failed: {listing:?}");
            assert!(a.session.driver.round.round().is_empty(), "mode {mode}, beside {beside}: no retry with the refused password");
            assert!(a.session.sync_status.is_empty(), "mode {mode}, beside {beside}: the old run changed the replacement's status");
        }
    }
}

/// A refusal in the last piece of an old run counts too: the piece is not taken into the
/// replacement, but its verdict still settles the kept browse instead of being lost.
#[test]
fn an_old_last_piece_refusal_fails_the_kept_browse() {
    for beside in [false, true] {
        for refusal in ["mail", "directory", "directory-token"] {
            let (mut a, account) = app_with_asked_browse(4);
            let signer = a.signer(a.ews_credential_account(account));
            let (tx, rx) = std::sync::mpsc::channel();
            if beside {
                let mut run = crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx);
                run.signer = signer.clone();
                a.ews_extra.push(run);
            } else {
                a.sync_signer = signer;
                a.sync_rx = Some(crate::MailRun::Ews {
                    account,
                    opening: a.session.openings(),
                    browse: Some(4),
                    picks: Vec::new(),
                    caches: Vec::new(),
                    pieces: rx,
                });
            }
            let mut piece = last_piece(&a, account, refusal == "mail");
            if refusal != "mail" {
                let account_ref = a.session.mailbox.account(account).unwrap();
                piece.directory = Some(Box::new(mailcraft_model::sync::EwsDirectoryResult {
                    account,
                    email: account_ref.email.clone(),
                    url: account_ref.ews.as_ref().map(|server| server.url.clone()).unwrap_or_default(),
                    username: account_ref.ews.as_ref().map(|server| server.username.clone()).unwrap_or_default(),
                    auth_refused: true,
                    public_browse_token: if refusal == "directory-token" { 4 } else { 0 },
                    ..Default::default()
                }));
            }
            let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
            a.session.replace_mailbox(mailbox, path);
            tx.send(piece).unwrap();
            if beside {
                a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            } else {
                a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            }
            let listing = a.session.public_folders.get(&account).expect("the kept listing stands");
            assert!(!listing.asked && listing.failed, "beside {beside}, refusal {refusal}: the piece's refusal failed the browse: {listing:?}");
            assert!(a.session.driver.round.round().is_empty(), "beside {beside}: no retry with the refused password");
        }
    }
}

/// A piece naming another account is not a refusal of this run's sign-in, even with the same
/// address and endpoint; its directory piece has to name the run's account too.
#[test]
fn a_foreign_old_piece_cannot_refuse_the_runs_browse() {
    for beside in [false, true] {
        for foreign in [
            "mail",
            "directory-account",
            "directory-email",
            "directory-url",
            "directory-username",
            "directory-token",
            "directory-token-outer",
            "directory-part",
        ] {
            let (mut a, account) = app_with_asked_browse(4);
            let signer = a.signer(a.ews_credential_account(account));
            let (tx, rx) = std::sync::mpsc::channel();
            if beside {
                let mut run = crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx);
                run.signer = signer.clone();
                a.ews_extra.push(run);
            } else {
                a.sync_signer = signer;
                a.sync_rx = Some(crate::MailRun::Ews {
                    account,
                    opening: a.session.openings(),
                    browse: Some(4),
                    picks: Vec::new(),
                    caches: Vec::new(),
                    pieces: rx,
                });
            }
            let mut piece = last_piece(&a, account, false);
            if foreign == "mail" {
                piece.account = account.wrapping_add(1);
                piece.auth_refused = true;
            } else {
                let mut directory = mailcraft_model::sync::EwsDirectoryResult { auth_refused: true, ..Default::default() };
                if foreign == "directory-account" {
                    directory.account = account.wrapping_add(1);
                } else if foreign == "directory-email" {
                    directory.email = "someone@else.example".into();
                } else if foreign == "directory-url" {
                    directory.url = "https://else.example/EWS/Exchange.asmx".into();
                } else if foreign == "directory-username" {
                    directory.username = "someone@else.example".into();
                } else if foreign == "directory-token" {
                    directory.public_browse_token = 9;
                } else if foreign == "directory-token-outer" {
                    piece.auth_refused = true;
                    directory.auth_refused = false;
                    directory.public_browse_token = 9;
                } else if foreign == "directory-part" {
                    directory.events.push(mailcraft_model::remote::EventsDownload {
                        account: account.wrapping_add(1),
                        email: "someone@else.example".into(),
                        from: 0,
                        to: 1,
                        complete: true,
                        ..Default::default()
                    });
                }
                if foreign != "directory-account" {
                    directory.account = account;
                }
                piece.directory = Some(Box::new(directory));
            }
            let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
            a.session.replace_mailbox(mailbox, path);
            tx.send(piece).unwrap();
            if beside {
                a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            } else {
                a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            }
            let listing = a.session.public_folders.get(&account).expect("the kept listing stands");
            assert!(
                listing.asked && !listing.failed,
                "beside {beside}, foreign {foreign}: another account's refusal changed this browse: {listing:?}"
            );
        }
    }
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

/// A run that carried the browse and ended without its last piece (its thread ended early) leaves
/// no result to wait for: the listing failed, and the owner can ask again, instead of the account
/// reporting `pending` until a later run happens to ask (#1270 review).
#[test]
fn a_run_that_ends_early_fails_the_browse_it_carried() {
    let (mut a, tx) = running_browse(true, true);
    a.sync_rx = a.sync_rx.take().map(|run| match run {
        crate::MailRun::Ews { account, browse, pieces, .. } => {
            crate::MailRun::Ews { account, opening: a.session.openings(), browse, picks: Vec::new(), caches: Vec::new(), pieces }
        }
        other => other,
    });
    drop(tx);
    a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
    assert!(a.sync_rx.is_none(), "the run is over");
    let listing = a.session.public_folders.get(&9).expect("the listing stands");
    assert!(!listing.asked && listing.failed, "the browse the run carried failed: {listing:?}");
}

/// A run called off to be started again whose thread ends before its last piece goes back first in
/// line with its browse asked again, as a run beside the first does (CodeRabbit on #1270).
#[test]
fn a_called_off_run_that_ends_early_asks_its_browse_again() {
    let (mut a, tx) = running_browse(true, true);
    a.sync_rx = a.sync_rx.take().map(|run| match run {
        crate::MailRun::Ews { account, browse, pieces, .. } => {
            crate::MailRun::Ews { account, opening: a.session.openings(), browse, picks: Vec::new(), caches: Vec::new(), pieces }
        }
        other => other,
    });
    a.sync_run = Some((9, None, true, false));
    // (A turn nobody asked for already waits: it becomes the owner's, not a second one.)
    a.session.driver.round.queue.push_back((9, true));
    drop(tx);
    a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
    assert!(a.sync_rx.is_none() && a.sync_run.is_none(), "the run is over");
    let listing = a.session.public_folders.get(&9).expect("the listing stands");
    assert!(listing.asked && !listing.failed, "the browse is asked again: {listing:?}");
    assert_eq!(a.session.driver.round.queue.iter().copied().collect::<Vec<_>>(), [(9, false)], "one turn, and the owner's");
}

/// A List pressed while the run was still going has queued the account already: the run that was
/// called off goes back as that same turn, the owner's.
#[test]
fn a_called_off_run_goes_back_as_the_turn_already_queued() {
    for (beside, completes) in [(false, true), (true, true), (true, false)] {
        let (mut a, account) = app_with_asked_browse(4);
        let (tx, rx) = std::sync::mpsc::channel();
        a.session.driver.round.queue.clear();
        a.session.driver.round.queue.push_back((account, true));
        if beside {
            let mut run = crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx);
            run.called_off = true;
            a.ews_extra.push(run);
        } else {
            a.sync_rx = Some(crate::MailRun::Ews {
                account,
                opening: a.session.openings(),
                browse: Some(4),
                picks: Vec::new(),
                caches: Vec::new(),
                pieces: rx,
            });
            a.sync_run = Some((account, None, true, false));
        }
        if completes {
            tx.send(last_piece(&a, account, false)).unwrap();
        }
        drop(tx);
        let mut frame = crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600));
        if beside {
            a.poll_ews_extras(&mut frame);
        } else {
            a.poll_ews(&mut frame);
        }
        let queue: Vec<_> = a.session.driver.round.queue.iter().copied().collect();
        assert_eq!(queue, [(account, false)], "beside {beside}, completes {completes}");
    }
}

/// The owner's Stop stands: a called-off run that ends early after it asks nothing again and
/// puts the account in no line.
#[test]
fn a_called_off_run_that_ends_early_after_a_stop_stays_stopped() {
    let (mut a, tx) = running_browse(true, true);
    a.sync_rx = a.sync_rx.take().map(|run| match run {
        crate::MailRun::Ews { account, browse, pieces, .. } => {
            crate::MailRun::Ews { account, opening: a.session.openings(), browse, picks: Vec::new(), caches: Vec::new(), pieces }
        }
        other => other,
    });
    (a.sync_run, a.sync_stopped) = (Some((9, None, true, false)), true);
    drop(tx);
    a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
    let listing = a.session.public_folders.get(&9).expect("the listing stands");
    assert!(listing.failed && !listing.asked, "the stopped browse failed: {listing:?}");
    assert!(a.session.driver.round.queue.is_empty(), "{:?}", a.session.driver.round.queue);
}

/// Siblings: a run that never carried the browse leaves an asked browse waiting for the run that
/// will.
#[test]
fn a_run_without_the_browse_that_ends_early_leaves_it_asked() {
    let (mut a, tx) = running_browse(false, true);
    a.sync_rx = a.sync_rx.take().map(|run| match run {
        crate::MailRun::Ews { account, browse, pieces, .. } => {
            crate::MailRun::Ews { account, opening: a.session.openings(), browse, picks: Vec::new(), caches: Vec::new(), pieces }
        }
        other => other,
    });
    drop(tx);
    a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
    let listing = a.session.public_folders.get(&9).expect("the listing stands");
    assert!(listing.asked && !listing.failed, "the browse waits for a run that carries it: {listing:?}");
}

/// The run carried an older browse of the account: the same account number can hold a newer one
/// by now (a removal undone, then asked again), which the worker never reached. Its end must not
/// fail the newer browse, and a reload must not send the account back for it (#1270 review).
#[test]
fn a_run_that_ends_early_leaves_a_newer_browse_of_the_account_alone() {
    let (mut a, tx) = running_browse(true, true);
    a.session.public_folders.insert(9, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 7, ..Default::default() });
    a.sync_rx = a.sync_rx.take().map(|run| match run {
        crate::MailRun::Ews { account, browse, pieces, .. } => {
            crate::MailRun::Ews { account, opening: a.session.openings(), browse, picks: Vec::new(), caches: Vec::new(), pieces }
        }
        other => other,
    });
    drop(tx);
    a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
    let listing = a.session.public_folders.get(&9).expect("the listing stands");
    assert!(listing.asked && !listing.failed, "the newer browse is no business of the worker that ended: {listing:?}");
}

/// The same for a run beside the first: a same-file reload that displaces its last piece sends the
/// account with the kept browse back first in line, as the first run's does, instead of the browse
/// waiting for a whole later round — and a run that carried another browse than the one the account
/// waits for gives the line nothing (#1270 review).
#[test]
fn a_reload_displacing_a_beside_run_sends_its_asked_browse_back() {
    for (carried, listing_token, goes_back) in [(Some(0), 0, true), (Some(3), 7, false), (None, 0, false)] {
        let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
        a.autosave = false;
        a.session.path = Some("mailbox.mailcraft".into());
        a.session
            .public_folders
            .insert(9, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: listing_token, ..Default::default() });
        let (tx, rx) = std::sync::mpsc::channel();
        a.ews_extra.push(crate::ews_push_lane::ExtraRun::for_test(9, a.session.openings(), carried, rx));
        let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
        a.session.replace_mailbox(mailbox, path);
        tx.send(mailcraft_model::sync::EwsMailResult::default()).unwrap();
        a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
        assert_eq!(
            a.session.driver.round.round() == vec![9],
            goes_back,
            "carried {carried:?}, listing waits for {listing_token}: the line is {:?}",
            a.session.driver.round.round()
        );
    }
}

/// An Exchange server account in the sample mailbox, as the window has it after a same-file
/// reload: a listing asked for under browse number `token`, the file's path known.
fn app_with_asked_browse(token: u64) -> (MailApp, mailcraft_model::Id) {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    a.autosave = false;
    a.session.mailbox.accounts[0].kind = mailcraft_model::AccountKind::Exchange;
    a.session.mailbox.accounts[0].ews =
        Some(mailcraft_model::EwsServer { url: "https://exchange.example.org/EWS/Exchange.asmx".into(), ..Default::default() });
    let account = a.session.mailbox.accounts[0].id;
    a.session.path = Some("mailbox.mailcraft".into());
    a.session
        .public_folders
        .insert(account, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: token, ..Default::default() });
    (a, account)
}

/// The real reload — the session swaps the mailbox, the window calls every job off — keeps the
/// account with the kept browse in line, whether the browse waited in the line, was being read
/// by the first run or by a run beside it; a reload into another file leaves the line empty
/// (#1270 review).
#[test]
fn a_same_file_reload_through_the_window_keeps_the_browse_in_line() {
    for carried in ["queued", "first run", "beside run"] {
        let (mut a, account) = app_with_asked_browse(4);
        let (tx, rx) = std::sync::mpsc::channel();
        match carried {
            "queued" => a.session.driver.round.queue.push_back((account, true)),
            "first run" => {
                a.sync_rx = Some(crate::MailRun::Ews {
                    account,
                    opening: a.session.openings(),
                    browse: Some(4),
                    picks: Vec::new(),
                    caches: Vec::new(),
                    pieces: rx,
                });
                a.sync_run = Some((account, None, false, false));
            }
            _ => a.ews_extra.push(crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx)),
        }
        let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
        a.session.replace_mailbox(mailbox, path);
        a.drop_secrets_if_replaced();
        assert!(a.sync_rx.is_none() && a.ews_extra.is_empty(), "{carried}: the runs are called off");
        assert_eq!(a.session.driver.round.round(), vec![account], "{carried}: the account with the kept browse is first in line");
        // (As it was asked for: the first run was started by the owner, the queued turn was a quiet one.)
        let owner_started = carried != "queued";
        assert_eq!(a.session.driver.round.queue.front(), Some(&(account, !owner_started)), "{carried}: its quiet flag stands as it was");
        drop(tx);
    }
    let (mut a, account) = app_with_asked_browse(4);
    let (tx, rx) = std::sync::mpsc::channel();
    a.sync_rx =
        Some(crate::MailRun::Ews { account, opening: a.session.openings(), browse: Some(4), picks: Vec::new(), caches: Vec::new(), pieces: rx });
    let other = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0).mailbox;
    a.session.replace_mailbox(other, None);
    a.drop_secrets_if_replaced();
    assert!(a.session.driver.round.round().is_empty(), "another file's mailbox has no browse waiting: {:?}", a.session.driver.round.round());
    drop(tx);
}

/// A password question waiting behind a changed form also names the browse it belongs to. A
/// same-file reload drops the question, but must put that browse back in line rather than leave the
/// listing pending without a run to carry it.
#[test]
fn a_same_file_reload_keeps_a_deferred_sync_password_browse_in_line() {
    let (mut a, account) = app_with_asked_browse(4);
    let dialog = crate::dialogs::Dialog::password_for_sync_with_browse(&a, account, false, Some(4), false, false);
    a.dialog_next = Some(crate::dialogs::Next { dialog, owner: None, asked: false });
    let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
    a.session.replace_mailbox(mailbox, path);
    a.drop_secrets_if_replaced();
    assert!(a.dialog_next.is_none(), "the old mailbox's question is dropped");
    assert_eq!(a.session.driver.round.round(), vec![account], "the deferred browse goes back in line");
    let listing = &a.session.public_folders[&account];
    assert!(listing.asked && !listing.failed && listing.browse_token == 4, "the kept listing still waits for its browse: {listing:?}");
}

/// A refused sign-in is different: requeueing would try the password the server turned down again.
/// The deferred question's browse fails instead, and the owner can ask for it again.
#[test]
fn a_same_file_reload_fails_a_deferred_browse_after_a_refused_sign_in() {
    let (mut a, account) = app_with_asked_browse(4);
    a.ews_refused.insert(account);
    let dialog = crate::dialogs::Dialog::password_for_sync_with_browse(&a, account, false, Some(4), false, true);
    a.dialog_next = Some(crate::dialogs::Next { dialog, owner: None, asked: false });
    let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
    a.session.replace_mailbox(mailbox, path);
    a.drop_secrets_if_replaced();
    assert!(a.dialog_next.is_none(), "the old mailbox's question is dropped");
    assert!(a.session.driver.round.round().is_empty(), "a refused sign-in is not queued again");
    let listing = &a.session.public_folders[&account];
    assert!(!listing.asked && listing.failed && listing.browse_token == 4, "the refused browse failed: {listing:?}");
}

/// Stop also stands when the browse is named by a deferred password question. A reload must not
/// put that stopped browse back in line after the run's own Stop handling has failed it.
#[test]
fn a_reload_after_a_stop_drops_a_deferred_browse_too() {
    for beside in [false, true] {
        let (mut a, account) = app_with_asked_browse(4);
        let dialog = crate::dialogs::Dialog::password_for_sync_with_browse(&a, account, false, Some(4), false, false);
        a.dialog_next = Some(crate::dialogs::Next { dialog, owner: None, asked: false });
        let (_tx, rx) = std::sync::mpsc::channel();
        if beside {
            a.ews_extra.push(crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx));
        } else {
            a.sync_rx = Some(crate::MailRun::Ews {
                account,
                opening: a.session.openings(),
                browse: Some(4),
                picks: Vec::new(),
                caches: Vec::new(),
                pieces: rx,
            });
            a.sync_run = Some((account, None, false, false));
        }
        a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
        assert!(a.sync_stopped, "beside {beside}: the run was stopped");
        let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
        a.session.replace_mailbox(mailbox, path);
        a.drop_secrets_if_replaced();
        assert!(a.session.driver.round.round().is_empty(), "beside {beside}: a stopped deferred browse was queued again");
        let listing = &a.session.public_folders[&account];
        assert!(!listing.asked && listing.failed, "beside {beside}: the stopped browse failed: {listing:?}");
    }
}

/// A deferred refusal settles the listing after an active run has already offered its browse back.
/// The later failure must also remove that queued entry; otherwise Stop's verdict is undone.
#[test]
fn a_deferred_refusal_does_not_requeue_an_active_browse() {
    for beside in [false, true] {
        let (mut a, account) = app_with_asked_browse(4);
        a.ews_refused.insert(account);
        let dialog = crate::dialogs::Dialog::password_for_sync_with_browse(&a, account, false, Some(4), false, true);
        a.dialog_next = Some(crate::dialogs::Next { dialog, owner: None, asked: false });
        let (_tx, rx) = std::sync::mpsc::channel();
        if beside {
            a.ews_extra.push(crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx));
        } else {
            a.sync_rx = Some(crate::MailRun::Ews {
                account,
                opening: a.session.openings(),
                browse: Some(4),
                picks: Vec::new(),
                caches: Vec::new(),
                pieces: rx,
            });
            a.sync_run = Some((account, None, false, false));
        }
        let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
        a.session.replace_mailbox(mailbox, path);
        a.drop_secrets_if_replaced();
        assert!(a.session.driver.round.round().is_empty(), "beside {beside}: a refused browse was queued again");
        let listing = &a.session.public_folders[&account];
        assert!(!listing.asked && listing.failed, "beside {beside}: the refused browse failed: {listing:?}");
    }
}

/// A refusal of browse 4 is not a refusal of a newer browse 9. A normal password question for the
/// newer listing must survive the reload and go back in line.
#[test]
fn a_newer_deferred_browse_survives_an_older_refusal() {
    let (mut a, account) = app_with_asked_browse(9);
    a.ews_refused.insert_browse(account, 4);
    let dialog = crate::dialogs::Dialog::password_for_sync_with_browse(&a, account, false, Some(9), false, false);
    a.dialog_next = Some(crate::dialogs::Next { dialog, owner: None, asked: false });
    let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
    a.session.replace_mailbox(mailbox, path);
    a.drop_secrets_if_replaced();
    assert_eq!(a.session.driver.round.round(), vec![account], "the newer browse was not queued");
    let listing = &a.session.public_folders[&account];
    assert!(listing.asked && !listing.failed && listing.browse_token == 9, "the older refusal failed the newer browse: {listing:?}");
}

/// The token-bearing refusal state also covers a manually opened Sign In Again dialog, which did
/// not originate in the run-end retry constructor.
#[test]
fn a_token_refusal_fails_a_manual_retry_dialog() {
    let (mut a, account) = app_with_asked_browse(4);
    a.ews_refused.insert_browse(account, 4);
    let dialog = crate::dialogs::Dialog::password_for_sync_with_browse(&a, account, false, Some(4), false, false);
    a.dialog_next = Some(crate::dialogs::Next { dialog, owner: None, asked: false });
    let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
    a.session.replace_mailbox(mailbox, path);
    a.drop_secrets_if_replaced();
    assert!(a.session.driver.round.round().is_empty(), "the refused manual retry was queued");
    let listing = &a.session.public_folders[&account];
    assert!(!listing.asked && listing.failed, "the refused manual retry did not fail: {listing:?}");
}

/// A password question belonging to a background run stays quiet when its browse is put back.
#[test]
fn a_reload_keeps_a_quiet_deferred_browse_quiet() {
    let (mut a, account) = app_with_asked_browse(4);
    let dialog = crate::dialogs::Dialog::password_for_sync_with_browse(&a, account, false, Some(4), true, false);
    a.dialog_next = Some(crate::dialogs::Next { dialog, owner: None, asked: false });
    let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
    a.session.replace_mailbox(mailbox, path);
    a.drop_secrets_if_replaced();
    assert_eq!(a.session.driver.round.round(), vec![account], "the quiet browse was not queued");
    assert_eq!(a.session.driver.round.queue.front(), Some(&(account, true)), "the quiet flag was lost");
}

/// A visible password question belongs to the old mailbox too. It is dropped on replacement; only
/// a kept same-file listing gets its browse back, never a reused listing in another file.
#[test]
fn a_reload_drops_a_visible_password_dialog() {
    for same_file in [false, true] {
        let (mut a, account) = app_with_asked_browse(4);
        let dialog = crate::dialogs::Dialog::password_for_sync_with_browse(&a, account, false, Some(4), false, false);
        a.dialog = Some(dialog);
        let (mailbox, path) = if same_file {
            (a.session.mailbox.clone(), a.session.path.clone())
        } else {
            (Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0).mailbox, None)
        };
        a.session.replace_mailbox(mailbox, path);
        if !same_file {
            a.session
                .public_folders
                .insert(account, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 4, ..Default::default() });
        }
        a.drop_secrets_if_replaced();
        assert!(a.dialog.is_none(), "same file {same_file}: the old password dialog survived");
        let expected = if same_file { vec![account] } else { Vec::new() };
        assert_eq!(a.session.driver.round.round(), expected, "same file {same_file}: wrong browse recovery");
        if !same_file {
            let listing = &a.session.public_folders[&account];
            assert!(listing.asked && !listing.failed, "the other file's listing was changed: {listing:?}");
        }
    }
}

/// An old active run belongs to the mailbox it was started in. Even if the replacement reuses its
/// account id and browse number, it must neither queue nor fail the replacement's listing.
#[test]
fn an_old_active_run_cannot_touch_a_reused_listing_after_a_reload() {
    let mut observed = Vec::new();
    for mode in ["cleanup", "piece", "disconnect"] {
        for same_path in [false, true] {
            for beside in [false, true] {
                for stopped in [false, true] {
                    let (mut a, account) = app_with_asked_browse(4);
                    let (_tx, rx) = std::sync::mpsc::channel();
                    if beside {
                        let mut run = crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx);
                        run.stopped = stopped;
                        a.ews_extra.push(run);
                    } else {
                        a.sync_rx = Some(crate::MailRun::Ews {
                            account,
                            opening: a.session.openings(),
                            browse: Some(4),
                            picks: Vec::new(),
                            caches: Vec::new(),
                            pieces: rx,
                        });
                        a.sync_run = Some((account, None, false, false));
                        a.sync_stopped = stopped;
                    }
                    let (mailbox, path) = if same_path {
                        let mut other = a.session.mailbox.clone();
                        other.accounts[0].email = "changed@example.org".into();
                        (other, a.session.path.clone())
                    } else {
                        (Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0).mailbox, None)
                    };
                    a.session.replace_mailbox(mailbox, path);
                    a.session
                        .public_folders
                        .insert(account, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 4, ..Default::default() });
                    if mode == "cleanup" {
                        a.drop_secrets_if_replaced();
                    } else {
                        if mode == "piece" {
                            _tx.send(mailcraft_model::sync::EwsMailResult::default()).unwrap();
                        } else {
                            drop(_tx);
                        }
                        if beside {
                            a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
                        } else {
                            a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
                        }
                    }
                    let listing = &a.session.public_folders[&account];
                    observed.push((mode, same_path, beside, stopped, a.session.driver.round.round(), listing.asked, listing.failed));
                }
            }
        }
    }
    for (mode, same_path, beside, stopped, round, asked, failed) in observed {
        assert!(
            round.is_empty() && asked && !failed,
            "mode {mode}, same path {same_path}, beside {beside}, stopped {stopped}: round {round:?}, listing asked {asked}, failed {failed}"
        );
    }
}

/// Another file can reuse an account id and even a browse number. An old refused question must not
/// fail that file's own listing; only a listing kept by a same-file reload belongs to the question.
#[test]
fn a_different_file_reload_does_not_fail_a_reused_deferred_browse() {
    let (mut a, account) = app_with_asked_browse(4);
    a.ews_refused.insert(account);
    let dialog = crate::dialogs::Dialog::password_for_sync_with_browse(&a, account, false, Some(4), false, true);
    a.dialog_next = Some(crate::dialogs::Next { dialog, owner: None, asked: false });
    let other = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0).mailbox;
    a.session.replace_mailbox(other, None);
    a.session.public_folders.insert(account, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 4, ..Default::default() });
    a.drop_secrets_if_replaced();
    let listing = &a.session.public_folders[&account];
    assert!(listing.asked && !listing.failed, "the new file's listing was failed by the old question: {listing:?}");
    assert!(a.session.driver.round.round().is_empty(), "the old question gives the new file no run");
}

/// The same path with a changed account is not a kept-listing reload either: account and server
/// identity, not just the path, decides whether the old question may touch the new listing.
#[test]
fn a_same_path_with_changed_account_does_not_fail_a_reused_deferred_browse() {
    let (mut a, account) = app_with_asked_browse(4);
    a.ews_refused.insert(account);
    let dialog = crate::dialogs::Dialog::password_for_sync_with_browse(&a, account, false, Some(4), false, true);
    a.dialog_next = Some(crate::dialogs::Next { dialog, owner: None, asked: false });
    let mut other = a.session.mailbox.clone();
    other.accounts[0].email = "other@example.org".into();
    let path = a.session.path.clone();
    a.session.replace_mailbox(other, path);
    a.session.public_folders.insert(account, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 4, ..Default::default() });
    a.drop_secrets_if_replaced();
    let listing = &a.session.public_folders[&account];
    assert!(listing.asked && !listing.failed, "the changed account's new listing was failed: {listing:?}");
    assert!(a.session.driver.round.round().is_empty(), "the old question gives the changed account no run");
}

/// A reload may change one account while another keeps its identity and listing. The deferred
/// question of the unchanged account still belongs to its kept browse and goes back in line.
#[test]
fn a_reload_with_one_changed_account_keeps_an_unchanged_deferred_browse() {
    let (mut a, both, _started) = two_that_need_the_store();
    let account = both[0];
    let dialog = crate::dialogs::Dialog::password_for_sync_with_browse(&a, account, false, Some(4), false, false);
    a.dialog_next = Some(crate::dialogs::Next { dialog, owner: None, asked: false });
    let mut other = a.session.mailbox.clone();
    other.accounts[1].email = "changed@example.org".into();
    let path = a.session.path.clone();
    a.session.replace_mailbox(other, path);
    a.drop_secrets_if_replaced();
    assert_eq!(a.session.driver.round.round(), vec![account], "the unchanged account's browse was left out");
    assert!(a.session.public_folders[&account].asked, "the unchanged listing remains asked");
}

/// A Send/Receive the owner asked for, of the account or of all, that still waits for the credential
/// store when the file is read again: it is neither in line nor under way, and the account with the
/// kept browse goes in line as the owner's. One without a browse, or for another file, doesn't
/// (CodeRabbit on #1270).
#[test]
fn a_reload_keeps_a_browse_that_waits_for_the_credential_store() {
    for (named, browse, same_file) in [(true, true, true), (false, true, true), (true, false, true), (true, true, false)] {
        let (mut a, account) = app_with_asked_browse(4);
        a.services.ews = Some(Box::new(|_: crate::ews_mail::EwsJob| std::sync::mpsc::channel().1));
        a.services.secrets = Some(std::sync::Arc::new(Kept::default()));
        if !browse {
            a.session.public_folders.clear();
        }
        let p = if named { serde_json::json!({"account": account}) } else { serde_json::json!({}) };
        assert_eq!(a.start_sync(&p).unwrap()["pending"], "secrets");
        assert!(a.sync_rx.is_none() && a.session.driver.round.queue.is_empty(), "neither under way nor in line");
        let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
        a.session.replace_mailbox(mailbox, path.filter(|_| same_file));
        a.drop_secrets_if_replaced();
        let line: Vec<_> = a.session.driver.round.queue.iter().copied().collect();
        let back = if browse && same_file { vec![(account, false)] } else { Vec::new() };
        assert_eq!(line, back, "named {named}, browse {browse}, same file {same_file}");
    }
}

/// The runs a window started: the account of each, and the password it went with.
type Started = std::rc::Rc<std::cell::RefCell<Vec<(mailcraft_model::Id, String)>>>;

/// Two accounts with a browse asked for, their passwords in the credential store alone, and a host
/// that notes each run, which ends at once.
fn two_that_need_the_store() -> (MailApp, [mailcraft_model::Id; 2], Started) {
    let (mut a, first) = app_with_asked_browse(4);
    a.own_mailbox = Some(crate::unconfirmed::kept_path("mailbox.mailcraft"));
    let mut twin = a.session.mailbox.accounts[0].clone();
    twin.id = 77;
    twin.email = "twin@example.org".into();
    a.session.mailbox.accounts.push(twin);
    a.session.public_folders.insert(77, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 5, ..Default::default() });
    a.session.driver.set_auto_sync(false);
    let started = Started::default();
    let noted = started.clone();
    a.services.ews = Some(Box::new(move |job: crate::ews_mail::EwsJob| {
        noted.borrow_mut().push((job.request.account, job.secret.as_str().to_string()));
        std::sync::mpsc::channel().1
    }));
    let store = std::sync::Arc::new(Kept::default());
    for account in [first, 77] {
        let key = MailApp::secret_key("password", a.session.mailbox.account(account).unwrap());
        store.0.lock().unwrap().insert(key, format!("made up for {account}"));
    }
    a.services.secrets = Some(store);
    (a, [first, 77], started)
}

/// A held Send/Receive of all, with a browse in two accounts: after the reload both have their run,
/// one after the other, with the password the store gives. The second waits in line while the first is
/// held for the store, which the owner's prompt may keep for long (#1270 review).
#[test]
fn two_browses_that_wait_for_the_credential_store_both_go_on_after_a_reload() {
    let (mut a, both, started) = two_that_need_the_store();
    assert_eq!(a.start_sync(&serde_json::json!({})).unwrap()["pending"], "secrets");
    let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
    a.session.replace_mailbox(mailbox, path);
    a.drop_secrets_if_replaced();
    assert_eq!(a.session.driver.round.round(), both);
    // (Two frames with no answer yet.)
    a.auto_sync();
    a.auto_sync();
    assert_eq!((a.sync_after_secrets.len(), a.session.driver.round.round()), (1, vec![both[1]]), "one is held, the other in line");
    for _ in 0..4 {
        crate::secret_read_tests::settle(&mut a);
        a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
        a.auto_sync();
    }
    assert_eq!(*started.borrow(), both.map(|account| (account, format!("made up for {account}"))));
}

/// List pressed for one account and then for another while the store is read: the one that can't start
/// beside the first keeps its turn (#1270 review).
#[test]
fn of_two_lists_held_for_the_credential_store_the_second_keeps_its_turn() {
    let (mut a, both, started) = two_that_need_the_store();
    for account in both {
        assert_eq!(a.start_sync(&serde_json::json!({"account": account})).unwrap()["pending"], "secrets");
    }
    crate::secret_read_tests::settle(&mut a);
    assert_eq!(started.borrow().len(), 1, "one run at a time");
    let line: Vec<_> = a.session.driver.round.queue.iter().copied().collect();
    assert_eq!(line, [(both[1], false)], "the other is the owner's next");
    // List pressed twice for one account: the run it started reads it, and no other is to follow.
    let (mut a, [first, _], started) = two_that_need_the_store();
    for _ in 0..2 {
        assert_eq!(a.start_sync(&serde_json::json!({"account": first})).unwrap()["pending"], "secrets");
    }
    crate::secret_read_tests::settle(&mut a);
    assert_eq!((started.borrow().len(), a.session.driver.round.queue.len()), (1, 0));
}

/// Three Lists held for the store: one can start, and the others wait in the order they were pressed in,
/// also when one of them already had a turn in line (CodeRabbit on #1270).
#[test]
fn lists_held_for_the_credential_store_keep_their_order() {
    for has_turn in [false, true] {
        let (mut a, [first, second], started) = two_that_need_the_store();
        let mut third = a.session.mailbox.account(second).unwrap().clone();
        third.id = 78;
        third.email = "third@example.org".into();
        a.session.mailbox.accounts.push(third);
        a.session.public_folders.insert(78, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 6, ..Default::default() });
        // (A turn nobody asked for, which the owner's List makes his.)
        a.session.driver.round.queue.extend(has_turn.then_some((second, true)));
        for account in [first, second, 78, second] {
            assert_eq!(a.start_sync(&serde_json::json!({"account": account})).unwrap()["pending"], "secrets");
        }
        crate::secret_read_tests::settle(&mut a);
        assert_eq!(started.borrow().len(), 1, "has_turn {has_turn}");
        assert_eq!(a.session.driver.round.queue, [(second, false), (78, false)], "has_turn {has_turn}");
    }
}

/// Two accounts held for a store that has neither password: the question for the first stays, and the
/// second waits in line until it is answered, with a listing asked for or not. The one asked about
/// doesn't: closing the question would else bring it back at once (CodeRabbit on #1270).
#[test]
fn a_password_question_is_not_put_over_by_the_next_held_run() {
    for browse in [true, false] {
        let (mut a, both, started) = two_that_need_the_store();
        a.services.secrets = Some(std::sync::Arc::new(Kept::default()));
        if !browse {
            a.session.public_folders.clear();
        }
        for account in [both[0], both[1], both[0]] {
            assert_eq!(a.start_sync(&serde_json::json!({"account": account})).unwrap()["pending"], "secrets");
        }
        crate::secret_read_tests::settle(&mut a);
        let asks = |a: &MailApp| match &a.dialog {
            Some(crate::dialogs::Dialog::Password { account, .. }) => Some(*account),
            _ => None,
        };
        assert_eq!(asks(&a), Some(both[0]), "browse {browse}: the first one's question stays");
        assert_eq!(a.session.driver.round.queue, [(both[1], false)], "browse {browse}");
        a.auto_sync();
        assert_eq!((asks(&a), a.session.driver.round.queue.len()), (Some(both[0]), 1), "browse {browse}: the line waits for the answer");
        a.dialog = None;
        a.start_sync(&serde_json::json!({"account": both[0], "password": "made up"})).unwrap();
        assert_eq!(*started.borrow(), [(both[0], "made up".to_string())], "browse {browse}");
        assert_eq!(a.session.driver.round.queue, [(both[1], false)], "browse {browse}: the other's turn is still to come");
    }
}

/// A run that comes with its outgoing server's password waits for the store, and then behind the
/// question for another account, or can't start beside that one's run: the password isn't lost with it,
/// and isn't asked for again. Nor does it take the place of one typed since. An account whose outgoing
/// server takes the incoming one's sign-in has none of its own (CodeRabbit on #3287 and #3184).
#[test]
fn an_outgoing_password_is_kept_when_its_held_run_cant_start() {
    for (own, question, newer) in
        [(true, true, false), (true, false, false), (false, true, false), (false, false, false), (true, true, true), (true, false, true)]
    {
        let (mut a, both, started) = two_that_need_the_store();
        if question {
            a.services.secrets = Some(std::sync::Arc::new(Kept::default()));
        }
        a.session.public_folders.clear();
        let second = a.session.mailbox.account_mut(both[1]).unwrap();
        (second.kind, second.ews, second.outgoing_own_sign_in) = (mailcraft_model::AccountKind::Imap, None, own);
        for asked_for in [serde_json::json!({"account": both[0]}), serde_json::json!({"account": both[1], "smtpPassword": "made up"})] {
            assert_eq!(a.start_sync(&asked_for).unwrap()["pending"], "secrets");
        }
        if newer {
            a.type_password(both[1], true, "newer".into());
        }
        crate::secret_read_tests::settle(&mut a);
        let asks = matches!(&a.dialog, Some(crate::dialogs::Dialog::Password { account, .. }) if *account == both[0]);
        assert_eq!((asks, started.borrow().len()), (question, usize::from(!question)), "the first one's question, or its run");
        let kept = a.outgoing_passwords.get(&both[1]).map(|kept| kept.as_str().to_string());
        assert_eq!(
            kept.as_deref(),
            own.then_some(if newer { "newer" } else { "made up" }),
            "its own sign-in: {own}, question: {question}, newer: {newer}"
        );
    }
}

/// Stop while one account's run is under way and another's waits for the credential store: the one that
/// waits doesn't start once the store has answered, its listing has failed, and the password the store
/// gave is there for the next (CodeRabbit on #1270).
#[test]
fn stop_ends_a_run_held_for_the_credential_store() {
    for browse in [true, false] {
        let (mut a, [first, second], started) = two_that_need_the_store();
        a.passwords.insert(second, "made up".into());
        a.session.public_folders.remove(&second);
        if !browse {
            a.session.public_folders.clear();
        }
        // (The run stays under way until its sender goes.)
        let senders = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (noted, kept) = (started.clone(), senders.clone());
        a.services.ews = Some(Box::new(move |job: crate::ews_mail::EwsJob| {
            noted.borrow_mut().push((job.request.account, job.secret.as_str().to_string()));
            let (tx, rx) = std::sync::mpsc::channel();
            kept.borrow_mut().push(tx);
            rx
        }));
        assert_eq!(a.start_sync(&serde_json::json!({"account": first})).unwrap()["pending"], "secrets");
        a.start_sync(&serde_json::json!({"account": second})).unwrap();
        assert_eq!(started.borrow().len(), 1, "the other goes with the password in memory");
        let mut frame = crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600));
        a.poll_ews(&mut frame);
        a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
        assert!(a.sync_rx.is_some() && a.sync_stopped, "the run is still under way, and told to stop");
        assert!(a.sync_after_secrets.is_empty(), "browse {browse}: the held one is dropped");
        assert_eq!(a.session.public_folders.get(&first).map(|listing| (listing.asked, listing.failed)), browse.then_some((false, true)));
        crate::secret_read_tests::settle(&mut a);
        assert_eq!(started.borrow().len(), 1, "browse {browse}: the store's answer starts nothing");
        senders.borrow_mut().clear();
        a.poll_ews(&mut frame);
        assert!(a.sync_rx.is_none(), "the stopped run is over");
        a.auto_sync();
        assert_eq!(started.borrow().len(), 1, "browse {browse}: nothing starts after Stop");
        assert!(!a.store_may_know(first), "the store's answer is kept");
    }
}

/// Stop with nothing under way but a Send/Receive that waits for the credential store: Cancel All is
/// offered, the store's answer starts nothing, no run is said to be stopping, and what the status line
/// says of something else stays. The next List goes as ever (CodeRabbit on #1270).
#[test]
fn stop_is_offered_while_only_the_credential_store_is_waited_for() {
    let (mut a, [first, _], started) = two_that_need_the_store();
    assert!(!a.enabled("sync.cancel"));
    assert_eq!(a.start_sync(&serde_json::json!({"account": first})).unwrap()["pending"], "secrets");
    assert!(a.enabled("sync.cancel") && a.enabled("ui.cancelSync"));
    // (What a sign-in under way says, with its own Cancel beside it.)
    a.session.sync_status = "Sign in on the page".into();
    a.execute("sync.cancel", serde_json::json!({})).unwrap();
    assert!(!a.enabled("sync.cancel") && !a.enabled("ui.cancelSync"), "nothing is left to stop");
    let listing = &a.session.public_folders[&first];
    assert!(!listing.asked && listing.failed, "{listing:?}");
    let cancel = a.services.sync_cancel.load(std::sync::atomic::Ordering::Relaxed);
    assert!(!a.sync_stopped && !cancel && a.session.sync_status == "Sign in on the page", "no run was told to stop");
    crate::secret_read_tests::settle(&mut a);
    a.auto_sync();
    assert!(started.borrow().is_empty(), "the store's answer starts nothing");
    a.start_sync(&serde_json::json!({"account": first})).unwrap();
    assert_eq!(started.borrow().len(), 1);
}

/// The same once the store has answered and one account's password is asked for: the other's turn in
/// line can be stopped, whether the owner asked for it or its listing waits. A turn nobody asked for is
/// nothing to stop (CodeRabbit on #1270).
#[test]
fn stop_is_offered_for_a_turn_in_line_behind_a_question() {
    for browse in [true, false] {
        let (mut a, both, started) = two_that_need_the_store();
        a.services.secrets = Some(std::sync::Arc::new(Kept::default()));
        if !browse {
            a.session.public_folders.clear();
        }
        for account in both {
            assert_eq!(a.start_sync(&serde_json::json!({"account": account})).unwrap()["pending"], "secrets");
        }
        crate::secret_read_tests::settle(&mut a);
        assert_eq!(a.session.driver.round.queue, [(both[1], false)]);
        a.session.sync_status = String::new();
        assert!(a.enabled("sync.cancel") && a.enabled("ui.cancelSync"), "browse {browse}");
        // (A message on its way through Graph, before the account's run: Stop doesn't reach it.)
        a.graph_rx = Some((both[0], false, false, a.session.openings(), std::sync::mpsc::channel().1));
        assert!(!a.enabled("ui.cancelSync"), "browse {browse}");
        a.graph_rx = None;
        // (A sign-in page has its own Cancel.)
        let (_tx, rx) = std::sync::mpsc::channel();
        a.signing_in = Some(crate::SigningIn {
            graph: false,
            favorites: false,
            quiet: false,
            account: both[0],
            snapshot: a.session.mailbox.account(both[0]).cloned(),
            shared: None,
            sync: false,
            browser: true,
            opening: a.session.openings(),
            client: String::new(),
            refresh_refused: Default::default(),
            rx,
            cancel: Default::default(),
        });
        assert!(!a.enabled("ui.cancelSync") && a.enabled("ui.cancelSignIn"), "browse {browse}");
        a.signing_in = None;
        // (The first account's password is being asked for.)
        assert!(matches!(a.dialog, Some(crate::dialogs::Dialog::Password { account, .. }) if account == both[0]), "browse {browse}");
        a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
        assert!(a.session.driver.round.queue.is_empty() && !a.enabled("ui.cancelSync"), "browse {browse}: nothing is left to stop");
        for account in both {
            assert_eq!(a.session.public_folders.get(&account).map(|listing| (listing.asked, listing.failed)), browse.then_some((false, true)));
        }
        assert!(!a.sync_stopped && a.session.sync_status.is_empty(), "browse {browse}: no run was told to stop");
        a.dialog = None;
        a.auto_sync();
        assert!(started.borrow().is_empty(), "browse {browse}: nothing starts after Stop");
        // (A turn by itself: offered only where a listing waits for it.)
        a.session.public_folders.clear();
        if browse {
            let listing = mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 7, ..Default::default() };
            a.session.public_folders.insert(both[1], listing);
        }
        a.session.driver.round.queue.push_back((both[1], true));
        assert_eq!(a.enabled("ui.cancelSync"), browse, "a turn nobody asked for");
    }
}

/// Stop also reaches a sync password question waiting behind a changed form: its listing is the one
/// this question was opened for, even though it is not the dialog on screen.
#[test]
fn stop_fails_the_listing_behind_a_deferred_sync_password_question() {
    let (mut a, both, _started) = two_that_need_the_store();
    let dialog = crate::dialogs::Dialog::password_for_sync(&a, both[0], false, false, false);
    assert!(matches!(&dialog, crate::dialogs::Dialog::Password { browse: Some(4), .. }));
    a.dialog_next = Some(crate::dialogs::Next { dialog, owner: None, asked: false });
    a.session.driver.round.queue.push_back((both[1], false));
    a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
    let listing = &a.session.public_folders[&both[0]];
    assert!(!listing.asked && listing.failed, "the deferred question's browse was left pending: {listing:?}");
}

/// A sync password question on its own is enough to stop: without another turn in line, Stop still
/// fails the listing the question was opened for (#1270 review).
#[test]
fn stop_fails_the_listing_behind_a_standalone_sync_password_question() {
    let (mut a, both, _started) = two_that_need_the_store();
    a.services.secrets = Some(std::sync::Arc::new(Kept::default()));
    assert_eq!(a.start_sync(&serde_json::json!({"account": both[0]})).unwrap()["pending"], "secrets");
    crate::secret_read_tests::settle(&mut a);
    assert!(a.sync_rx.is_none() && a.session.driver.round.queue.is_empty(), "no other run or turn to stop");
    assert!(matches!(&a.dialog, Some(crate::dialogs::Dialog::Password { account, browse: Some(4), .. }) if *account == both[0]));
    a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
    let listing = &a.session.public_folders[&both[0]];
    assert!(!listing.asked && listing.failed, "the standalone question's browse was left pending: {listing:?}");
    assert!(a.session.public_folders[&both[1]].asked, "another account's listing is not this question's");
}

/// A Stop that only drops waiting work must not erase the per-run bookkeeping of a Graph run
/// without a piece stream (#3543).
#[test]
fn stop_without_a_run_keeps_run_had_for_a_graph_run_without_pieces() {
    let (mut a, both, _started) = two_that_need_the_store();
    let account = both[0];
    a.graph_rx = Some((account, false, false, a.session.openings(), std::sync::mpsc::channel().1));
    a.sync_after_secrets.push((serde_json::json!({}), None));
    a.session.driver.round.run_had.insert(account, std::iter::once("message@example.org".to_string()).collect());
    assert!(!a.stoppable_run() && a.stoppable(), "only waiting work is stoppable");
    a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
    assert!(a.session.driver.round.run_had.contains_key(&account), "a run that was not stopped lost its bookkeeping");
}

/// A password dialog opened by name is not evidence of somebody's Send/Receive. Stop of another
/// account's turn must not fail this account's listing.
#[test]
fn a_named_password_dialog_does_not_stop_another_listing() {
    let (mut a, both, _started) = two_that_need_the_store();
    a.session.driver.round.queue.push_back((both[1], false));
    a.execute("ui.dialog", serde_json::json!({"name": "password", "account": both[0]})).unwrap();
    assert!(matches!(&a.dialog, Some(crate::dialogs::Dialog::Password { browse: None, .. })));
    a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
    let first = &a.session.public_folders[&both[0]];
    assert!(first.asked && !first.failed, "an unrelated named dialog stopped the listing: {first:?}");
    let second = &a.session.public_folders[&both[1]];
    assert!(!second.asked && second.failed, "the queued turn still stops: {second:?}");
}

/// A retry after a refusal keeps the provenance of the run that was refused. A newer listing asked
/// for meanwhile belongs to a later run, not to this password question, and Stop of another account
/// must not fail it (#1270 review).
#[test]
fn a_delayed_retry_does_not_capture_a_newer_browse() {
    let (mut a, both, _started) = two_that_need_the_store();
    let [first, second] = both;
    a.passwords.insert(first, "turned down".into());
    let signer = a.signer(a.ews_credential_account(first));
    let (tx, rx) = std::sync::mpsc::channel();
    a.sync_password = Some("turned down".into());
    a.sync_signer = signer;
    a.sync_rx = Some(crate::MailRun::Ews {
        account: first,
        opening: a.session.openings(),
        browse: Some(4),
        picks: Vec::new(),
        caches: Vec::new(),
        pieces: rx,
    });
    a.sync_run = Some((first, None, false, false));
    // Another question is open, so the refusal's password question waits for it to close.
    a.dialog = crate::dialogs::Dialog::open("account", &a, &serde_json::json!({}));
    assert!(a.dialog.is_some());
    tx.send(last_piece(&a, first, true)).unwrap();
    a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
    assert!(a.sync_rx.is_none() && a.ews_ask_again == Some((first, Some(4))), "the retry is waiting for the open question");
    // Ask for a different browse before the delayed question is allowed to open.
    a.session.run("publicFolders.list", &serde_json::json!({"account": first})).unwrap();
    let newer = a.session.public_folders[&first].browse_token;
    assert_ne!(newer, 4, "the new ask has its own number");
    a.dialog = None;
    assert!(a.ask_ews_again(), "the delayed password question opens");
    assert!(matches!(&a.dialog, Some(crate::dialogs::Dialog::Password { account, browse: Some(4), .. }) if *account == first));
    a.session.driver.round.queue.push_back((second, false));
    a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
    let listing = &a.session.public_folders[&first];
    assert!(listing.asked && !listing.failed, "Stop of another account failed the newer browse: {listing:?}");
    let other = &a.session.public_folders[&second];
    assert!(!other.asked && other.failed, "the queued turn of the other account still stops: {other:?}");
}

/// The immediate retry of a refusal has the same provenance rule: a listing asked for while that
/// run was under way belongs to the next run, not to this password question.
#[test]
fn an_immediate_retry_does_not_capture_a_newer_browse() {
    let (mut a, both, _started) = two_that_need_the_store();
    let [first, second] = both;
    a.passwords.insert(first, "turned down".into());
    let signer = a.signer(a.ews_credential_account(first));
    let (tx, rx) = std::sync::mpsc::channel();
    a.sync_password = Some("turned down".into());
    a.sync_signer = signer;
    a.sync_rx = Some(crate::MailRun::Ews {
        account: first,
        opening: a.session.openings(),
        browse: Some(4),
        picks: Vec::new(),
        caches: Vec::new(),
        pieces: rx,
    });
    a.sync_run = Some((first, None, false, false));
    a.session.public_folders.insert(first, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 9, ..Default::default() });
    tx.send(last_piece(&a, first, true)).unwrap();
    a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
    assert!(a.sync_rx.is_none(), "the refused run is over");
    assert!(matches!(&a.dialog, Some(crate::dialogs::Dialog::Password { account, browse: Some(4), .. }) if *account == first));
    a.session.driver.round.queue.push_back((second, false));
    a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
    let listing = &a.session.public_folders[&first];
    assert!(listing.asked && !listing.failed, "Stop of another account failed the newer browse: {listing:?}");
    let other = &a.session.public_folders[&second];
    assert!(!other.asked && other.failed, "the queued turn of the other account still stops: {other:?}");
}

/// A newer browse of the same account is not the older question's to stop.
#[test]
fn a_stale_sync_password_question_does_not_stop_a_newer_browse() {
    let (mut a, both, _started) = two_that_need_the_store();
    let dialog = crate::dialogs::Dialog::password_for_sync(&a, both[0], false, false, false);
    a.session.public_folders.insert(both[0], mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 9, ..Default::default() });
    a.dialog = Some(dialog);
    a.session.driver.round.queue.push_back((both[1], false));
    a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
    let listing = &a.session.public_folders[&both[0]];
    assert!(listing.asked && !listing.failed, "the older question stopped a newer browse: {listing:?}");
}

/// A quiet run reads the listing while the owner's Send/Receive of the account waits for the store: a
/// reload makes one turn of the two, the owner's (CodeRabbit on #1270).
#[test]
fn a_reload_keeps_the_owners_asking_beside_a_quiet_run() {
    let (mut a, account) = app_with_asked_browse(4);
    a.services.ews = Some(Box::new(|_: crate::ews_mail::EwsJob| std::sync::mpsc::channel().1));
    let (_tx, rx) = std::sync::mpsc::channel();
    a.sync_rx =
        Some(crate::MailRun::Ews { account, opening: a.session.openings(), browse: Some(4), picks: Vec::new(), caches: Vec::new(), pieces: rx });
    a.sync_run = Some((account, None, false, true));
    a.sync_after_secrets.push((serde_json::json!({}), None));
    let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
    a.session.replace_mailbox(mailbox, path);
    a.drop_secrets_if_replaced();
    assert_eq!(a.session.driver.round.queue, [(account, false)]);
}

/// The line keeps its order through the reload: two accounts with a kept browse, queued A then B,
/// stay A then B (#1270 review).
#[test]
fn a_same_file_reload_keeps_the_line_in_order() {
    let (mut a, first) = app_with_asked_browse(4);
    let mut twin = a.session.mailbox.accounts[0].clone();
    twin.id = 77;
    twin.email = "twin@example.org".into();
    twin.ews = Some(mailcraft_model::EwsServer { url: "https://exchange2.example.org/EWS/Exchange.asmx".into(), ..Default::default() });
    a.session.mailbox.accounts.push(twin);
    let second = 77;
    a.session.public_folders.insert(second, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 5, ..Default::default() });
    a.session.driver.round.queue.extend([(first, true), (second, true)]);
    let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
    a.session.replace_mailbox(mailbox, path);
    a.drop_secrets_if_replaced();
    assert_eq!(a.session.driver.round.round(), vec![first, second], "the line is A, then B");
}

#[test]
fn stop_leaves_an_active_browse_beside_its_queued_duplicate() {
    let (mut a, account) = app_with_asked_browse(4);
    let (_tx, rx) = std::sync::mpsc::channel();
    a.sync_rx =
        Some(crate::MailRun::Ews { account, opening: a.session.openings(), browse: Some(4), picks: Vec::new(), caches: Vec::new(), pieces: rx });
    a.sync_run = Some((account, None, false, false));
    a.session.driver.round.queue.push_back((account, false));
    assert!(a.public_listing_reading(account));
    a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
    let listing = &a.session.public_folders[&account];
    assert!(listing.asked && !listing.failed, "Stop failed the active browse because of its queued duplicate: {listing:?}");
    assert!(a.session.driver.round.queue.is_empty(), "the queued duplicate is still dropped");
}

/// What the dialog's "reading" means: the browse the listing waits for now. A run that still
/// carries the number of an older browse (asked before a removal and a new ask) reads nothing for
/// it (#1270 review).
#[test]
fn only_a_run_carrying_the_current_browse_counts_as_reading_it() {
    let (mut a, account) = app_with_asked_browse(7);
    let (_tx, rx) = std::sync::mpsc::channel();
    a.sync_rx =
        Some(crate::MailRun::Ews { account, opening: a.session.openings(), browse: Some(3), picks: Vec::new(), caches: Vec::new(), pieces: rx });
    assert!(!a.public_listing_reading(account), "an older browse's run is no reading of this one");
    let (_tx2, rx2) = std::sync::mpsc::channel();
    a.sync_rx =
        Some(crate::MailRun::Ews { account, opening: a.session.openings(), browse: Some(7), picks: Vec::new(), caches: Vec::new(), pieces: rx2 });
    assert!(a.public_listing_reading(account), "the run of the current browse is");
    let (_tx3, rx3) = std::sync::mpsc::channel();
    a.sync_rx = None;
    a.ews_extra.push(crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(3), rx3));
    assert!(!a.public_listing_reading(account), "nor is a run beside the first that carries the older number");
}

/// A listing's piece that the engine refuses is not a listing taken in: the run still carries the
/// browse, so its end settles it and the dialog goes on reading until then; one that was taken in
/// is no longer being read (#1270 review).
#[test]
fn a_browse_is_no_longer_carried_only_once_its_piece_is_taken_in() {
    for (identity_stands, carried_after) in [(true, None), (false, Some(4))] {
        let (mut a, account) = app_with_asked_browse(4);
        let (tx, rx) = std::sync::mpsc::channel();
        a.sync_rx =
            Some(crate::MailRun::Ews { account, opening: a.session.openings(), browse: Some(4), picks: Vec::new(), caches: Vec::new(), pieces: rx });
        let email = if identity_stands { a.session.mailbox.accounts[0].email.clone() } else { "someone-else@example.org".into() };
        let url = a.session.mailbox.accounts[0].ews.as_ref().map(|e| e.url.clone()).unwrap_or_default();
        let directory = mailcraft_model::sync::EwsDirectoryResult {
            account,
            email: email.clone(),
            url: url.clone(),
            public_browsed: true,
            public_browse_token: 4,
            public_listing: Some(Vec::new()),
            ..Default::default()
        };
        tx.send(mailcraft_model::sync::EwsMailResult {
            account,
            email,
            url,
            partial: true,
            directory: Some(Box::new(directory)),
            ..Default::default()
        })
        .unwrap();
        a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
        let carried = match &a.sync_rx {
            Some(crate::MailRun::Ews { browse, .. }) => *browse,
            _ => panic!("the run goes on: its piece was a partial one"),
        };
        assert_eq!(carried, carried_after, "identity stands: {identity_stands}");
    }
}

/// The runs under way were taken from the line before the queued turns: after a reload they go
/// back first, queued turns behind them (#1270 review).
#[test]
fn a_reload_puts_the_running_browse_ahead_of_the_queued_ones() {
    let (mut a, first) = app_with_asked_browse(4);
    let mut twin = a.session.mailbox.accounts[0].clone();
    twin.id = 77;
    twin.email = "twin@example.org".into();
    twin.ews = Some(mailcraft_model::EwsServer { url: "https://exchange2.example.org/EWS/Exchange.asmx".into(), ..Default::default() });
    a.session.mailbox.accounts.push(twin);
    a.session.public_folders.insert(77, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 5, ..Default::default() });
    let (_tx, rx) = std::sync::mpsc::channel();
    a.sync_rx =
        Some(crate::MailRun::Ews { account: 77, opening: a.session.openings(), browse: Some(5), picks: Vec::new(), caches: Vec::new(), pieces: rx });
    a.session.driver.round.queue.push_back((first, true));
    let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
    a.session.replace_mailbox(mailbox, path);
    a.drop_secrets_if_replaced();
    assert_eq!(a.session.driver.round.round(), vec![77, first], "the running browse is first, the queued one behind it");
}

/// A run's end settles the browse it still carries — one whose listing piece the engine never took
/// in — as a failed one, for the first run and for a run beside it; a browse the listing no longer
/// waits for is left alone (#1270 review).
#[test]
fn a_run_that_ends_still_carrying_its_browse_fails_it() {
    for beside in [false, true] {
        for waiting in [true, false] {
            let (mut a, account) = app_with_asked_browse(4);
            if !waiting {
                a.session.public_folders.get_mut(&account).unwrap().asked = false;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            if beside {
                a.ews_extra.push(crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx));
            } else {
                a.sync_rx = Some(crate::MailRun::Ews {
                    account,
                    opening: a.session.openings(),
                    browse: Some(4),
                    picks: Vec::new(),
                    caches: Vec::new(),
                    pieces: rx,
                });
            }
            let email = a.session.mailbox.accounts[0].email.clone();
            let url = a.session.mailbox.accounts[0].ews.as_ref().map(|e| e.url.clone()).unwrap_or_default();
            tx.send(mailcraft_model::sync::EwsMailResult { account, email, url, partial: false, ..Default::default() }).unwrap();
            if beside {
                a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            } else {
                a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            }
            let listing = a.session.public_folders.get(&account).expect("the listing stands");
            assert_eq!(listing.failed, waiting, "beside {beside}, waiting {waiting}: {listing:?}");
            assert!(!listing.asked, "beside {beside}, waiting {waiting}: nothing is left asked once the run is over");
        }
    }
}

/// The same account both running and queued (an older quiet turn): the run's entry stands after a
/// reload, so an owner-started retry is not made quiet (#1270 review).
#[test]
fn a_reload_keeps_the_runs_entry_over_a_queued_duplicate() {
    let (mut a, account) = app_with_asked_browse(4);
    let (_tx, rx) = std::sync::mpsc::channel();
    a.sync_rx =
        Some(crate::MailRun::Ews { account, opening: a.session.openings(), browse: Some(4), picks: Vec::new(), caches: Vec::new(), pieces: rx });
    a.sync_run = Some((account, None, false, false));
    a.session.driver.round.queue.push_back((account, true));
    let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
    a.session.replace_mailbox(mailbox, path);
    a.drop_secrets_if_replaced();
    assert_eq!(a.session.driver.round.queue.iter().copied().collect::<Vec<_>>(), vec![(account, false)], "one turn, as the owner asked for it");
}

/// A run an owner started goes back in line as the owner's — the password it asks for again opens
/// its dialog, and a refusal state resets — whether it was the first run or one beside it; a quiet
/// one goes back quiet (#1270 review).
#[test]
fn a_reload_displacing_a_run_puts_it_back_as_it_was_asked_for() {
    for quiet in [false, true] {
        let (mut a, tx) = running_browse(true, true);
        a.sync_run = Some((9, None, false, quiet));
        tx.send(mailcraft_model::sync::EwsMailResult::default()).unwrap();
        a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
        assert_eq!(a.session.driver.round.queue.front(), Some(&(9, quiet)), "first run, quiet {quiet}");

        let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
        a.autosave = false;
        a.session.path = Some("mailbox.mailcraft".into());
        a.session.public_folders.insert(9, mailcraft_engine::cmd::public_folders::Listing { asked: true, ..Default::default() });
        let (tx, rx) = std::sync::mpsc::channel();
        let mut run = crate::ews_push_lane::ExtraRun::for_test(9, a.session.openings(), Some(0), rx);
        run.quiet = quiet;
        a.ews_extra.push(run);
        let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
        a.session.replace_mailbox(mailbox, path);
        tx.send(mailcraft_model::sync::EwsMailResult::default()).unwrap();
        a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
        assert_eq!(a.session.driver.round.queue.front(), Some(&(9, quiet)), "beside run, quiet {quiet}");
    }
}

/// The directory piece of a run that was stopped before the folders were asked: it says the browse
/// failed and carries no verdict on the sign-in — that comes with the run's last piece.
fn stopped_listing_piece(a: &MailApp, account: mailcraft_model::Id, token: u64) -> mailcraft_model::sync::EwsMailResult {
    let email = a.session.mailbox.accounts[0].email.clone();
    let url = a.session.mailbox.accounts[0].ews.as_ref().map(|e| e.url.clone()).unwrap_or_default();
    let directory = mailcraft_model::sync::EwsDirectoryResult {
        account,
        email: email.clone(),
        url: url.clone(),
        public_browsed: true,
        public_browse_token: token,
        errors: vec!["Couldn't list the public folders: the run stopped before the folders were asked".into()],
        ..Default::default()
    };
    mailcraft_model::sync::EwsMailResult { account, email, url, partial: true, directory: Some(Box::new(directory)), ..Default::default() }
}

/// The last piece of a run: its sign-in verdict.
fn last_piece(a: &MailApp, account: mailcraft_model::Id, refused: bool) -> mailcraft_model::sync::EwsMailResult {
    let email = a.session.mailbox.accounts[0].email.clone();
    let url = a.session.mailbox.accounts[0].ews.as_ref().map(|e| e.url.clone()).unwrap_or_default();
    mailcraft_model::sync::EwsMailResult { account, email, url, partial: false, auth_refused: refused, ..Default::default() }
}

/// A run the program itself called off to start it again (a shared mailbox's first read, a change
/// to send) fails the browse it carried, but that was never the owner's to ask twice: the listing
/// asks again under a new number, and the restarted run carries it. The verdict on the sign-in is
/// the run's last piece, after the listing's, so the decision waits for the run's end: a refusal,
/// or a run that wasn't called off to restart, settles as it did (#1270 review).
#[test]
fn a_restart_of_the_run_keeps_the_browse_asked() {
    // (How the run came to its end: its listing piece said it failed — before the verdict — or its
    // thread ended with nothing. Whether the program called it off to restart it, and whether the
    // server said no.)
    for piece in [true, false] {
        for (restart, refused, again) in [(true, false, true), (false, false, false), (true, true, false)] {
            let (mut a, account) = app_with_asked_browse(4);
            let (tx, rx) = std::sync::mpsc::channel();
            a.sync_rx = Some(crate::MailRun::Ews {
                account,
                opening: a.session.openings(),
                browse: Some(4),
                picks: Vec::new(),
                caches: Vec::new(),
                pieces: rx,
            });
            a.sync_run = Some((account, None, restart, true));
            // (As at a real start: the run signs in as the account's signer, so its verdict counts.)
            a.sync_signer = a.signer(a.ews_credential_account(account));
            if piece {
                tx.send(stopped_listing_piece(&a, account, 4)).unwrap();
            }
            tx.send(last_piece(&a, account, refused)).unwrap();
            a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            let listing = a.session.public_folders.get(&account).expect("the listing stands");
            assert_eq!(listing.asked, again, "piece {piece}, restart {restart}, refused {refused}: {listing:?}");
            assert_eq!(listing.failed, !again, "piece {piece}, restart {restart}, refused {refused}: {listing:?}");
            if again {
                assert_ne!(listing.browse_token, 4, "the new ask has a number of its own: {listing:?}");
            }
        }
    }
}

/// The same for a run beside the first that was called off to let what was done meanwhile go up
/// first: it goes on after, and carries the browse it failed (#1270 review).
#[test]
fn a_called_off_run_beside_the_first_keeps_the_browse_asked() {
    for piece in [true, false] {
        for (called_off, refused, again) in [(true, false, true), (false, false, false), (true, true, false)] {
            let (mut a, account) = app_with_asked_browse(4);
            let (tx, rx) = std::sync::mpsc::channel();
            let mut run = crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx);
            run.called_off = called_off;
            // (As at a real start: the run signs in as the account's signer, so its verdict counts.)
            run.signer = a.signer(a.ews_credential_account(account));
            a.ews_extra.push(run);
            if piece {
                tx.send(stopped_listing_piece(&a, account, 4)).unwrap();
            }
            tx.send(last_piece(&a, account, refused)).unwrap();
            a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            let listing = a.session.public_folders.get(&account).expect("the listing stands");
            assert_eq!(listing.asked, again, "piece {piece}, called off {called_off}, refused {refused}: {listing:?}");
            assert_eq!(listing.failed, !again, "piece {piece}, called off {called_off}, refused {refused}: {listing:?}");
        }
    }
}

/// Stop on a run the program was about to call off: whatever waits to go, the owner's Stop stands —
/// the run isn't flagged to start again, and the browse its end finds failed stays failed (#1270
/// review).
#[test]
fn a_stop_stands_though_changes_are_waiting() {
    for stop in [false, true] {
        let (mut a, account) = app_with_asked_browse(4);
        // (One message waiting in the Outbox: more to go than when the run began.)
        let outbox = a.session.mailbox.folder_of_kind(account, mailcraft_model::FolderKind::Outbox).unwrap();
        let id = a.session.mailbox.messages.values().find(|m| m.account == account && !m.draft).map(|m| m.id).unwrap();
        if let Some(message) = a.session.mailbox.messages.get_mut(&id) {
            let message = std::sync::Arc::make_mut(message);
            message.folder = outbox;
            message.held.clear();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        a.sync_rx =
            Some(crate::MailRun::Ews { account, opening: a.session.openings(), browse: Some(4), picks: Vec::new(), caches: Vec::new(), pieces: rx });
        a.sync_run = Some((account, Some(0), false, true));
        if stop {
            a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
        }
        a.session.driver.round.queue.clear();
        a.auto_sync();
        let flagged = matches!(a.sync_run, Some((_, _, true, _)));
        assert_eq!(flagged, !stop, "stop {stop}: the run is called off to start again only if nobody stopped it");
        tx.send(stopped_listing_piece(&a, account, 4)).unwrap();
        tx.send(last_piece(&a, account, false)).unwrap();
        a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
        let listing = a.session.public_folders.get(&account).expect("the listing stands");
        assert_eq!(listing.asked, !stop, "stop {stop}: {listing:?}");
        assert_eq!(listing.failed, stop, "stop {stop}: {listing:?}");
    }
}

/// A same-file reload drops the runs, so the end that would ask a failed browse again never
/// comes: the browse a run the program had called off had already failed is asked again by the
/// reload, and its account goes back first in line — for the first run and for a run beside it
/// (#1270 review).
#[test]
fn a_reload_asks_the_failed_browse_of_a_called_off_run_again() {
    for (disconnect, beside) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut a, account) = app_with_asked_browse(4);
        let (tx, rx) = std::sync::mpsc::channel();
        if beside {
            let mut run = crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx);
            run.called_off = true;
            a.ews_extra.push(run);
        } else {
            a.sync_rx = Some(crate::MailRun::Ews {
                account,
                opening: a.session.openings(),
                browse: Some(4),
                picks: Vec::new(),
                caches: Vec::new(),
                pieces: rx,
            });
            a.sync_run = Some((account, None, true, false));
        }
        // (The listing's piece says the browse failed; the run's last piece, with the verdict, is still to come.)
        tx.send(stopped_listing_piece(&a, account, 4)).unwrap();
        if beside {
            a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
        } else {
            a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
        }
        let listing = a.session.public_folders.get(&account).expect("the listing stands");
        assert!(listing.failed && !listing.asked, "disconnect {disconnect}, beside {beside}: the piece failed it: {listing:?}");
        if disconnect {
            drop(tx);
            if beside {
                a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            } else {
                a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            }
        }
        let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
        a.session.replace_mailbox(mailbox, path);
        a.drop_secrets_if_replaced();
        let listing = a.session.public_folders.get(&account).expect("the listing is kept");
        assert!(listing.asked && !listing.failed, "disconnect {disconnect}, beside {beside}: asked again by the reload: {listing:?}");
        assert_ne!(listing.browse_token, 4, "disconnect {disconnect}, beside {beside}: under a number of its own");
        assert_eq!(a.session.driver.round.round(), vec![account], "disconnect {disconnect}, beside {beside}: the account is first in line");
    }
}

/// So with the first run, whose thread ends before its last piece: called off by the program, it goes
/// back in line as it was and asks the browse again, one it carried or one a piece had failed already;
/// after a refusal or the owner's Stop it doesn't, nor does one nobody called off (CodeRabbit on
/// #3184).
#[test]
fn a_called_off_first_run_that_ends_early_asks_its_browse_again() {
    for settled in [false, true] {
        for (called_off, refused, stopped) in [(true, false, false), (false, false, false), (true, true, false), (true, false, true)] {
            let case = format!("settled {settled}, called off {called_off}, refused {refused}, stopped {stopped}");
            let (mut a, account) = app_with_asked_browse(4);
            let (tx, rx) = std::sync::mpsc::channel();
            let (opening, browse) = (a.session.openings(), Some(4));
            a.sync_rx = Some(crate::MailRun::Ews { account, opening, browse, picks: Vec::new(), caches: Vec::new(), pieces: rx });
            (a.sync_run, a.sync_refused, a.sync_stopped) = (Some((account, None, called_off, true)), refused, stopped);
            a.session.driver.round.queue.clear();
            if settled {
                tx.send(stopped_listing_piece(&a, account, 4)).unwrap();
            }
            drop(tx);
            a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            let again = called_off && !refused && !stopped;
            let listing = a.session.public_folders.get(&account).expect("the listing stands");
            assert_eq!((listing.asked, listing.failed), (again, !again), "{case}: {listing:?}");
            assert_eq!(a.session.driver.round.queue.front(), again.then_some(&(account, true)), "{case}");
        }
    }
}

/// A called-off run goes back after a disconnect even when there is no browse left to recover;
/// a successful settled browse does not suppress that run recovery either.
#[test]
fn a_disconnected_called_off_run_goes_back_without_browse_recovery() {
    for settled in [None, Some(4)] {
        let (mut a, account) = app_with_asked_browse(4);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut run = crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), None, rx);
        run.called_off = true;
        run.settled_browse = settled;
        run.quiet = true;
        a.ews_extra.push(run);
        drop(tx);
        a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
        assert_eq!(a.session.driver.round.queue.front(), Some(&(account, true)), "settled {settled:?}");
    }
}

/// The owner's Stop stands against a reload too: the carried browse isn't put back in line (an
/// unasked Send/Receive would go to the server), and the browse fails as its run's end would have
/// settled it, so no round by itself carries it (#1270 review).
#[test]
fn a_reload_after_a_stop_puts_nothing_back_and_fails_the_browse() {
    for stop in [false, true] {
        let (mut a, account) = app_with_asked_browse(4);
        let (_tx, rx) = std::sync::mpsc::channel();
        a.sync_rx =
            Some(crate::MailRun::Ews { account, opening: a.session.openings(), browse: Some(4), picks: Vec::new(), caches: Vec::new(), pieces: rx });
        a.sync_run = Some((account, None, false, false));
        let (_tx2, rx2) = std::sync::mpsc::channel();
        let mut run = crate::ews_push_lane::ExtraRun::for_test(77, a.session.openings(), Some(5), rx2);
        a.session.public_folders.insert(77, mailcraft_engine::cmd::public_folders::Listing { asked: true, browse_token: 5, ..Default::default() });
        run.account = 77;
        a.ews_extra.push(run);
        if stop {
            a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
        }
        let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
        a.session.replace_mailbox(mailbox, path);
        a.drop_secrets_if_replaced();
        assert_eq!(a.session.driver.round.round().is_empty(), stop, "stop {stop}: {:?}", a.session.driver.round.round());
        let listing = a.session.public_folders.get(&account).expect("the listing is kept");
        assert_eq!((listing.asked, listing.failed), (!stop, stop), "stop {stop}: a stopped browse failed, one that wasn't stays asked: {listing:?}");
        let beside = a.session.public_folders.get(&77).expect("the other listing is kept");
        assert_eq!((beside.asked, beside.failed), (!stop, stop), "stop {stop}: the run beside the first: {beside:?}");
    }
}

/// A browse waiting for its turn in the line is stopped with the round: it fails, and the owner
/// can ask again, instead of a round by itself carrying it later (#1270 review).
#[test]
fn a_stop_fails_the_browse_waiting_in_line() {
    for stop in [false, true] {
        let (mut a, account) = app_with_asked_browse(4);
        let (_tx, rx) = std::sync::mpsc::channel();
        // (Another run is under way, so that there is something to stop.)
        a.sync_rx =
            Some(crate::MailRun::Ews { account: 77, opening: a.session.openings(), browse: None, picks: Vec::new(), caches: Vec::new(), pieces: rx });
        a.session.driver.round.queue.push_back((account, true));
        if stop {
            a.execute("ui.cancelSync", serde_json::json!({})).unwrap();
        }
        let listing = a.session.public_folders.get(&account).expect("the listing stands");
        assert_eq!((listing.asked, listing.failed), (!stop, stop), "stop {stop}: {listing:?}");
    }
}

/// A Send/Receive that starts clears the Stop of the one before: with it still standing, a change
/// made during the new download couldn't call that run off to go up first (#1270 review).
#[test]
fn a_mail_run_that_starts_clears_an_earlier_stop() {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    a.autosave = false;
    a.session.driver.set_auto_sync(false);
    let account = a.session.mailbox.accounts[0].id;
    a.session.mailbox.accounts[0].kind = mailcraft_model::AccountKind::Imap;
    a.passwords.insert(account, "not-a-real-password".into());
    a.services.sync = Some(Box::new(|_req: mailcraft_model::sync::SyncRequest| std::sync::mpsc::channel().1));
    a.sync_stopped = true;
    let started = a.start_sync(&serde_json::json!({"account": account}));
    assert!(started.is_ok(), "the run started: {started:?}");
    assert!(a.sync_run.is_some(), "a run is under way");
    assert!(!a.sync_stopped, "the new run isn't the stopped one");
}

/// A quiet turn put back in line by a reload waits while the credential store is being read, instead
/// of being left out because the password isn't in memory yet; once the answer is in, it goes on as
/// any turn does (#1270 review).
#[test]
fn a_quiet_turn_waits_for_the_credential_store() {
    for reading in [true, false] {
        let (mut a, account) = app_with_asked_browse(4);
        a.session.driver.set_auto_sync(false);
        a.services.sync = Some(Box::new(|_req: mailcraft_model::sync::SyncRequest| std::sync::mpsc::channel().1));
        let (_tx, rx) = std::sync::mpsc::channel();
        a.secret_read = reading.then_some((1, rx));
        a.session.driver.round.queue.push_back((account, true));
        a.auto_sync();
        assert_eq!(a.session.driver.round.queue.len(), usize::from(reading), "reading {reading}: {:?}", a.session.driver.round.queue);
    }
}

/// A run the program called off whose directory the server turned down: its listing piece settles
/// the browse failed and says the refusal. A reload before the run's last piece doesn't ask the
/// browse again — the run's end wouldn't either — so no quiet turn signs in again with the
/// password the server refused (CodeRabbit on #1270). Nor when the run's thread ended before that
/// piece, and the refusal with it.
#[test]
fn a_reload_after_a_refusal_doesnt_ask_the_browse_again() {
    for (beside, cut_short) in [(false, false), (true, false), (false, true), (true, true)] {
        let (mut a, account) = app_with_asked_browse(4);
        a.passwords.insert(account, "turned down".into());
        let (tx, rx) = std::sync::mpsc::channel();
        // (As at a real start: the run signs in as the account's signer, so the refusal counts.)
        let signer = a.signer(a.ews_credential_account(account));
        if beside {
            let mut run = crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx);
            run.called_off = true;
            run.signer = signer;
            a.ews_extra.push(run);
        } else {
            a.sync_rx = Some(crate::MailRun::Ews {
                account,
                opening: a.session.openings(),
                browse: Some(4),
                picks: Vec::new(),
                caches: Vec::new(),
                pieces: rx,
            });
            a.sync_run = Some((account, None, true, false));
            a.sync_signer = signer;
        }
        let mut piece = stopped_listing_piece(&a, account, 4);
        if let Some(directory) = piece.directory.as_mut() {
            directory.auth_refused = true;
        }
        tx.send(piece).unwrap();
        let mut tx = Some(tx);
        for _ in 0..2 {
            if beside {
                a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            } else {
                a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
            }
            if cut_short {
                tx = None;
            }
        }
        assert_eq!(a.sync_rx.is_none() && a.ews_extra.is_empty(), cut_short, "beside {beside}");
        // (A run that is over has the password forgotten; one under way does so at its end.)
        assert_eq!(a.passwords.contains_key(&account), !cut_short, "beside {beside}, cut short {cut_short}");
        assert_eq!(a.ews_refused.contains(&account), cut_short, "beside {beside}, cut short {cut_short}");
        let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
        a.session.replace_mailbox(mailbox, path);
        a.drop_secrets_if_replaced();
        let listing = a.session.public_folders.get(&account).expect("the listing is kept");
        assert!(listing.failed && !listing.asked, "beside {beside}, cut short {cut_short}: the refused browse stays failed: {listing:?}");
        assert!(
            a.session.driver.round.round().is_empty(),
            "beside {beside}, cut short {cut_short}: nothing goes back in line: {:?}",
            a.session.driver.round.round()
        );
        drop(tx);
    }
}

/// The owner gives another password, the same one for another server, or another server and no
/// password yet, while a run whose sign-in was turned down is still under way: at the run's end, or
/// when it is cut short, only the refused one is forgotten, by the system too. The new one stays
/// for the next run, and no server is said to have turned down what it never saw. What another
/// window had the system remember only stays when the sign-in itself was edited meanwhile
/// (CodeRabbit on #1270).
#[test]
fn a_password_given_during_a_refused_run_is_kept() {
    for (beside, cut_short) in [(false, false), (true, false), (false, true), (true, true)] {
        for (moved, given, elsewhere) in [
            (false, None, false),
            (false, None, true),
            (false, Some("new"), false),
            (false, Some("new"), true),
            (true, Some("old"), false),
            (true, None, false),
            (true, None, true),
        ] {
            let (mut a, account) = app_with_asked_browse(4);
            let store = std::sync::Arc::new(Kept::default());
            a.services.secrets = Some(store.clone());
            let key = MailApp::secret_key("password", a.session.mailbox.account(account).unwrap());
            store.0.lock().unwrap().insert(key.clone(), if elsewhere { "accepted elsewhere" } else { "old" }.into());
            a.secret_cache.insert(key.clone(), "old".into());
            a.passwords.insert(account, "old".into());
            let signer = a.signer(a.ews_credential_account(account));
            let (tx, rx) = std::sync::mpsc::channel();
            if beside {
                let mut run = crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx);
                run.sent = Some("old".into());
                run.signer = signer;
                a.ews_extra.push(run);
            } else {
                a.sync_rx = Some(crate::MailRun::Ews {
                    account,
                    opening: a.session.openings(),
                    browse: Some(4),
                    picks: Vec::new(),
                    caches: Vec::new(),
                    pieces: rx,
                });
                a.sync_run = Some((account, None, false, false));
                a.sync_password = Some("old".into());
                a.sync_signer = signer;
            }
            let mut piece = last_piece(&a, account, true);
            let last = piece.clone();
            piece.partial = true;
            tx.send(piece).unwrap();
            let poll = |a: &mut MailApp| {
                let mut frame = crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600));
                if beside { a.poll_ews_extras(&mut frame) } else { a.poll_ews(&mut frame) }
            };
            poll(&mut a);
            if moved {
                a.session.mailbox.accounts[0].ews.as_mut().unwrap().url = "https://mail.example.org/EWS/Exchange.asmx".into();
                a.passwords.remove(&account);
            }
            if let Some(given) = given {
                a.passwords.insert(account, given.into());
            }
            if !cut_short {
                tx.send(last).unwrap();
            }
            drop(tx);
            poll(&mut a);
            assert!(a.sync_rx.is_none() && a.ews_extra.is_empty(), "the run is over");
            let case = format!("beside {beside}, cut short {cut_short}, moved {moved}, given {given:?}, elsewhere {elsewhere}");
            let refused = !moved && given.is_none();
            assert_eq!(a.passwords.get(&account).map(|p| p.to_string()).as_deref(), given, "{case}");
            assert_eq!(a.ews_refused.contains(&account), refused, "{case}");
            assert_eq!(a.dialog.is_some(), refused && !beside && !cut_short, "{case}");
            // (The refusal reaches the system only while the account still signs in as the run did:
            // one edited since keeps its password everywhere, also in the system (#1556).)
            assert_eq!(a.secret_cache.contains_key(&key), moved, "{case}: the refused one isn't at hand");
            let remembered = store.0.lock().unwrap().get(&key).cloned();
            assert_eq!(
                remembered.as_deref(),
                if moved { Some(if elsewhere { "accepted elsewhere" } else { "old" }) } else { None },
                "{case}: only a run of the sign-in the account still has forgets the system's copy"
            );
        }
    }
}

/// The same for a run still carrying its browse when a piece says the server turned the sign-in
/// down: a reload drops it with the browse failed, as its end would have settled it, instead of
/// putting the account back in line to sign in again with the refused password (CodeRabbit on
/// #1270). A run that ends this way forgets nothing: only a run that reached its end says what
/// the server turned down (#1556).
#[test]
fn a_reload_drops_a_refused_run_still_carrying_its_browse() {
    for beside in [false, true] {
        let (mut a, account) = app_with_asked_browse(4);
        let store = std::sync::Arc::new(Kept::default());
        a.services.secrets = Some(store.clone());
        let key = MailApp::secret_key("password", a.session.mailbox.account(account).unwrap());
        store.0.lock().unwrap().insert(key.clone(), "old".into());
        let signer = a.signer(a.ews_credential_account(account));
        let (tx, rx) = std::sync::mpsc::channel();
        if beside {
            let mut run = crate::ews_push_lane::ExtraRun::for_test(account, a.session.openings(), Some(4), rx);
            run.sent = Some("old".into());
            run.signer = signer;
            a.ews_extra.push(run);
        } else {
            a.sync_password = Some("old".into());
            a.sync_signer = signer;
            a.sync_rx = Some(crate::MailRun::Ews {
                account,
                opening: a.session.openings(),
                browse: Some(4),
                picks: Vec::new(),
                caches: Vec::new(),
                pieces: rx,
            });
            a.sync_run = Some((account, None, false, false));
        }
        // (A piece of the mail, not the last: the server turned the sign-in down.)
        let mut piece = last_piece(&a, account, true);
        piece.partial = true;
        tx.send(piece).unwrap();
        if beside {
            a.poll_ews_extras(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
        } else {
            a.poll_ews(&mut crate::ews_mail::EwsFrame::new(std::time::Duration::from_secs(3_600)));
        }
        let (mailbox, path) = (a.session.mailbox.clone(), a.session.path.clone());
        a.session.replace_mailbox(mailbox, path);
        a.drop_secrets_if_replaced();
        let listing = a.session.public_folders.get(&account).expect("the listing is kept");
        assert!(listing.failed && !listing.asked, "beside {beside}: the refused run's browse failed: {listing:?}");
        assert!(a.session.driver.round.round().is_empty(), "beside {beside}: nothing goes back in line: {:?}", a.session.driver.round.round());
        assert_eq!(
            store.0.lock().unwrap().get(&key).map(|v| v.as_str()),
            Some("old"),
            "beside {beside}: a run that never ended says nothing of its password"
        );
        drop(tx);
    }
}

/// A run that can't be handed over to the host (here: a build that can't connect) carries no
/// browse: the one its request would have read fails, so the owner can ask again rather than wait
/// with no run and no turn in line — for the first run and for one beside it (CodeRabbit on #1270).
#[test]
fn a_run_that_cant_be_handed_over_fails_its_browse() {
    for beside in [false, true] {
        let (mut a, account) = app_with_asked_browse(4);
        a.passwords.insert(account, "secret".into());
        if beside {
            let directory = mailcraft_model::sync::EwsDirectoryRequest { browse_public: true, browse_token: 4, ..Default::default() };
            let request = mailcraft_model::sync::EwsMailRequest { directory: Some(Box::new(directory)), ..Default::default() };
            assert!(!a.hand_extra(account, request, "secret".into(), false, true, 0), "the host can't take it");
        } else {
            assert!(a.start_ews_mail(account, false, &serde_json::json!({})).is_err(), "the host can't take it");
        }
        let listing = a.session.public_folders.get(&account).expect("the listing stands");
        assert!(listing.failed && !listing.asked, "beside {beside}: the browse it would have carried failed: {listing:?}");
    }
}

/// A List whose Send/Receive can't start now: an ask that still waits keeps a turn in line (so the
/// round, or a reload that puts back the line's accounts, reaches it) and the dialog says the
/// list comes with the next Send/Receive; one the failed start settled as failed tells the owner
/// to press List again, since no Send/Receive asks it any more (CodeRabbit on #1270).
#[test]
fn a_list_that_cant_start_keeps_its_turn_or_says_to_ask_again() {
    for waits in [true, false] {
        let (mut a, account) = app_with_asked_browse(4);
        if !waits {
            a.session.public_folders.insert(
                account,
                mailcraft_engine::cmd::public_folders::Listing { asked: false, failed: true, browse_token: 4, ..Default::default() },
            );
        }
        a.dialog = Some(crate::dialogs::Dialog::PublicFolders { account, error: String::new() });
        a.public_folders_sync = Some(account);
        // (A round nobody asked for has it in line already: the press makes that turn the owner's,
        // which may ask for his password instead of being left out.)
        if waits {
            a.session.driver.round.queue.push_back((account, true));
        }
        crate::dialogs::after_show(&mut a);
        if waits {
            assert_eq!(a.session.driver.round.queue, [(account, false)]);
        }
        let Some(crate::dialogs::Dialog::PublicFolders { error, .. }) = &a.dialog else { panic!("the dialog stays") };
        assert!(!error.is_empty(), "waits {waits}: the dialog says why");
        assert_eq!(error.contains("List again"), !waits, "waits {waits}: {error}");
        let (error, waiting) = (error.clone(), "The list is read at the next Send/Receive.");
        let shown = said(&mut a, account, &error);
        assert!(shown.iter().any(|text| text.contains("also sends the mail")), "what a List does beside listing: {shown:?}");
        assert!(shown.contains(&error) && shown.iter().any(|text| text == waiting) == waits, "waits {waits}: {shown:?}");
        assert_eq!(a.session.driver.round.round() == vec![account], waits, "waits {waits}: {:?}", a.session.driver.round.round());
    }
}

/// What stopped a List names a file and not the folder it is in, as the status bar does.
#[test]
fn a_list_that_cant_start_shows_no_path() {
    for (waits, then) in [(true, ""), (false, " Press List again to ask for it.")] {
        let said = crate::dialogs::list_not_started("Nothing was sent (/home/ada/mail/a.mailcraft: no space left)", waits);
        assert_eq!(said, format!("Nothing was sent (a.mailcraft: no space left){then}"));
    }
}

/// A List pressed while the mailbox waits for Confirm Servers: the open dialog is in the way of
/// that question, so the dialog says why nothing starts rather than saying nothing (CodeRabbit on
/// #1270); with nothing open, the question still comes up and nothing is bypassed.
#[test]
fn a_list_in_a_mailbox_awaiting_confirmation_says_so_in_the_dialog() {
    let (mut a, account) = app_with_asked_browse(4);
    a.unconfirmed = true;
    a.dialog = Some(crate::dialogs::Dialog::PublicFolders { account, error: String::new() });
    a.public_folders_sync = Some(account);
    crate::dialogs::after_show(&mut a);
    let Some(crate::dialogs::Dialog::PublicFolders { error, .. }) = &a.dialog else { panic!("the dialog stays") };
    assert!(error.contains("Confirm servers"), "{error}");
    assert!(a.unconfirmed, "nothing confirmed the servers");
    // The question already up answers a second press as before.
    let (mut b, account) = app_with_asked_browse(4);
    b.unconfirmed = true;
    assert_eq!(b.execute("ui.sync", serde_json::json!({"account": account})).unwrap()["pending"], "confirmServers");
    assert!(matches!(&b.dialog, Some(crate::dialogs::Dialog::Confirm { command, .. }) if command == "ui.confirmServers"));
    assert_eq!(b.execute("ui.sync", serde_json::json!({"account": account})).unwrap()["pending"], "confirmServers");
    assert!(b.unconfirmed);
}

/// What the Public Folders window says for `account`, with `error` as what went wrong last.
fn said(a: &mut MailApp, mut account: mailcraft_model::Id, error: &str) -> Vec<String> {
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx);
    let tokens = crate::theme::Tokens::light();
    let mut error = error.to_string();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        crate::public_folders::show(a, ui, &mut account, &mut error, &tokens);
    });
    output.textures_delta.clear();
    let text = |shape: egui::epaint::ClippedShape| if let egui::Shape::Text(t) = shape.shape { Some(t.galley.text().to_string()) } else { None };
    output.shapes.into_iter().filter_map(text).collect()
}

/// Skip leaves the account out of the round and its listing asked for: the window says when it is
/// read, rather than nothing, beside an error too. Not beside the word that it is being read
/// (CodeRabbit on #3287 and #1270).
#[test]
fn a_listing_left_out_of_the_round_says_when_it_is_read() {
    let waits = "The list is read at the next Send/Receive.";
    let (mut a, account) = app_with_asked_browse(4);
    a.session.driver.round.queue.push_back((account, false));
    a.execute("ui.skipSync", serde_json::json!({"account": account})).unwrap();
    assert!(a.session.driver.round.queue.is_empty());
    assert!(said(&mut a, account, "").iter().any(|text| text == waits), "{:?}", said(&mut a, account, ""));
    assert!(said(&mut a, account, "Something went wrong.").iter().any(|text| text == waits));
    let (_tx, rx) = std::sync::mpsc::channel();
    a.sync_rx =
        Some(crate::MailRun::Ews { account, opening: a.session.openings(), browse: Some(4), picks: Vec::new(), caches: Vec::new(), pieces: rx });
    let reading = said(&mut a, account, "");
    assert!(reading.iter().any(|text| text.starts_with("Reading the list")) && !reading.iter().any(|text| text == waits), "{reading:?}");
    a.sync_rx = None;
    a.session.public_folders.clear();
    assert!(!said(&mut a, account, "").iter().any(|text| text == waits), "nothing was asked for");
}
