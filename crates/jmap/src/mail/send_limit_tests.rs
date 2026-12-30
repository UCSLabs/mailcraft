// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a JMAP server's session states of how large a message it takes comes back with a run, for
//! the account it was said to; what it leaves unsaid is never made up. Over the stand-in.

use std::sync::atomic::AtomicBool;

use mailcraft_model::send_limit::SendLimit;
use serde_json::json;

use super::*;
use crate::standin::{Data, SESSION, StandIn, TOKEN};
use crate::{Credentials, block_on};

const ME: &str = "ada@example.org";

fn said(world: impl FnOnce(&mut Data)) -> SendLimit {
    let stand_in = StandIn::new();
    stand_in.with(|d| {
        d.identity(ME);
        d.mailbox("Inbox", None, Some("inbox"));
        world(d);
    });
    let request =
        JmapMailRequest { account: 3, email: ME.into(), session: SESSION.into(), bearer: true, window: 50, list_folders: true, ..Default::default() };
    let client = block_on(Connection::connect(stand_in, SESSION, Credentials::bearer(TOKEN).unwrap())).unwrap();
    let mut all = JmapMailResult::default();
    block_on(sync_mail(&client, &request, &AtomicBool::new(false), &mut |piece| all.absorb(piece)));
    let said = all.send_limit.unwrap();
    assert_eq!((said.server.as_str(), said.user.as_str()), (SESSION, ME));
    assert!(said.said_at > 0);
    said
}

#[test]
fn the_smallest_size_the_session_states_is_the_messages() {
    let limits = |said: SendLimit| (said.message, said.attachments);
    assert_eq!(limits(said(|d| d.max_upload = 40_000_000)), (Some(40_000_000), None));
    let submission = |args: Value| {
        move |d: &mut Data| {
            d.submission = true;
            d.max_upload = 40_000_000;
            d.submission_size = Some(args);
        }
    };
    assert_eq!(limits(said(submission(json!(["35882577"])))), (Some(35_882_577), None));
    assert_eq!(limits(said(submission(json!(["90000000"])))), (Some(40_000_000), None));
    // What can't be read, or names no limit, is none; and so is a size nothing can mean.
    for args in [json!([]), json!(["0"]), json!(["3"]), json!([7]), json!("35882577"), json!(["-1"]), json!({"0": "70000"})] {
        assert_eq!(limits(said(submission(args.clone()))), (Some(40_000_000), None), "{args}");
    }
    assert_eq!(limits(said(|d| d.max_upload = 3)), (None, None));
    // Nor does it hide the one that means something.
    let both = |d: &mut Data| (d.submission, d.max_upload, d.submission_size) = (true, 3, Some(json!(["35882577"])));
    assert_eq!(limits(said(both)), (Some(35_882_577), None));
    assert_eq!(limits(said(|d| d.max_attachments = Some(50_000_000))).1, Some(50_000_000));
}

/// A session that doesn't say how much may be uploaded: the client takes a size to go by for its
/// uploads, and it is never passed on as the server's word.
#[test]
fn a_size_the_session_leaves_unsaid_is_never_made_up() {
    let said = said(|d| d.no_max_upload = true);
    assert_eq!((said.message, said.attachments), (None, None));
}
