// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The To Do job's run (#248): a token of its own for the lists, what waits to go up told to the
//! server, then the lists and tasks read whole. What it is told and what it brings back are
//! [`mailcraft_host::tasks`]'s. Nothing of a task is logged.

use mailcraft_host::tasks::{TasksJob, TasksResult};
use mailcraft_model::{Account, AccountKind, OAuth};
use mailcraft_net::oauth::{GraphTokens, Resource};
use mailcraft_net::{NetError, graph};

/// How a to-do job's account has its mail: what a no for the to-dos is checked against (#520).
pub fn mail_resource(account: &Account) -> Resource {
    if account.kind == AccountKind::Microsoft { Resource::GraphMail } else { Resource::Mail }
}

/// Run the job: a token of its own for the lists, what waits to go told to the server, then the
/// lists and tasks read whole.
pub fn run(job: TasksJob) -> TasksResult {
    let mail = mail_resource(&job.account);
    run_with(job, &move |oauth, refresh| mailcraft_net::oauth::refresh_graph_tasks(oauth, refresh, mail))
}

/// [`run`], with how the token is had as `renew` (the tests' own, which asks nobody).
pub fn run_with(job: TasksJob, renew: &dyn Fn(&OAuth, &str) -> Result<GraphTokens, NetError>) -> TasksResult {
    use mailcraft_model::remote_tasks::TaskResult;
    let mut out = TasksResult { account: job.account.id, ..Default::default() };
    let access = match renew(&job.oauth, &job.refresh) {
        Ok(got) => {
            // Somebody else's sign-in: nothing goes up and nothing is read with it. The tokens go
            // back only so that [`mailcraft_host::tasks_job::TasksJobs::poll`] can say whose they were; it
            // refuses the answer whole and they are never kept. (Logged without naming anybody.)
            if mailcraft_host::job_sign_in::foreign_sign_in(&job.account, Some(&got.tokens)).is_some() {
                log::warn!("tasks: the renewed sign-in is another account's; nothing sent or read");
                out.tokens = Some(got.tokens);
                return out;
            }
            let access = got.tokens.access.clone();
            out.tokens = Some(got.tokens);
            access
        }
        Err(e) => {
            out.consent_needed = e.is_consent_needed();
            out.sign_in_refused = !out.consent_needed && e.is_refused_sign_in();
            if !out.consent_needed && !out.sign_in_refused {
                out.errors.push(format!("Couldn't sign in to Microsoft for the tasks: {e}"));
            }
            return out;
        }
    };
    if !job.upload.ops.is_empty() {
        let uploaded = graph::push_tasks(&access, &job.upload, job.zone).for_account(&job.account);
        out.denied = uploaded.outcomes.iter().any(|o| o.result == TaskResult::Denied);
        let refused = uploaded.token_refused;
        out.uploaded = Some(uploaded);
        if refused {
            out.sign_in_refused = true;
            return out;
        }
    }
    if out.denied {
        return out;
    }
    match graph::tasks(&access, job.zone) {
        Ok(download) => out.download = Some(download.for_account(&job.account)),
        // The token covers the permission and Graph still says no: the organisation keeps it.
        Err(NetError::Forbidden(_)) => out.denied = true,
        Err(e) if e.is_refused_sign_in() => out.sign_in_refused = true,
        Err(e) => out.errors.push(format!("Couldn't bring the tasks down: {e}")),
    }
    out
}
