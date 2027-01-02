// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The To Do job (#248): keep an account's tasks in step with Microsoft To Do. A token of its own
//! for the lists (a sign-in from before they were asked for gets none: the answer says the owner
//! is to be asked), what waits to go up told to the server, then the lists and tasks read whole.
//! Nothing of a task is logged. The job's plain data is here; the run is `mailcraft_host_run::tasks`.
//!
//! What to run and when is the engine's ([`mailcraft_engine::sync_driver`]); what the answer
//! means for the mailbox is [`mailcraft_engine::cmd::tasks_remote`], applied by the front end.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use mailcraft_model::remote_tasks::{TasksDownload, TasksUpload, TasksUploaded};
use mailcraft_model::sync::Tokens;
use mailcraft_model::{Account, Id, OAuth};

/// What the host is asked to do for one account's to-dos.
pub struct TasksJob {
    pub account: Account,
    /// The account's sign-in settings, with the application id filled in.
    pub oauth: OAuth,
    /// The account's refresh token: the job gets its own token for the to-dos with it.
    pub refresh: String,
    /// What the server is to be told first.
    pub upload: TasksUpload,
    /// The zone the calendar is shown in ([`mailcraft_engine::Session::zone`]): a to-do's start
    /// and due dates are days there, read from and sent to the server as its midnights (#809).
    pub zone: mailcraft_time::Zone,
    pub cancel: Arc<AtomicBool>,
}

/// What a [`TasksJob`] came to. Never an error as a whole: every trouble is a line in the answer.
#[derive(Default)]
pub struct TasksResult {
    pub account: Id,
    /// The refresh token is the account's newest.
    pub tokens: Option<Tokens>,
    /// The sign-in doesn't cover `Tasks.ReadWrite`: the owner is to be asked.
    pub consent_needed: bool,
    /// The sign-in itself is no longer taken.
    pub sign_in_refused: bool,
    /// The server said this account may not use its to-dos.
    pub denied: bool,
    pub uploaded: Option<TasksUploaded>,
    pub download: Option<TasksDownload>,
    pub errors: Vec<String>,
}
