// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Host services below the window: what a platform (desktop, phone) gives the program, as traits
//! the front ends and the sync driver share, and the background jobs as plain data. No window, no
//! toolkit and no network: the layer is L5, over the engine, and builds for the browser. The jobs
//! are run by `mailcraft-host-run`.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(any(test, feature = "test-support"))]
pub mod answers;
pub mod calendar;
pub mod calendar_job;
#[cfg(test)]
mod calendar_job_tests;
pub mod fetch;
pub mod graph;
pub mod imap;
pub mod init;
#[cfg(test)]
mod init_tests;
pub mod job_sign_in;
#[cfg(test)]
mod job_sign_in_tests;
pub mod jobs;
// (The browser has no mailbox file, and no credential store.)
#[cfg(test)]
mod mail_scope_tests;
#[cfg(not(target_arch = "wasm32"))]
pub mod mailbox_keys;
pub mod platform;
pub mod secrets;
#[cfg(test)]
mod secrets_tests;
pub mod signin;
pub mod sync;
#[cfg(test)]
mod sync_tests;
pub mod tasks;
pub mod tasks_job;
#[cfg(test)]
mod tasks_job_tests;

pub use init::{Host, InitError, init, memory_budget};
pub use platform::{NetworkState, Notification, NotificationKind, Platform, PlatformError, Redirect, Stream};
pub use secrets::{
    DAV_PASSWORD, SecretError, SecretStore, StoreState, StoreTrouble, dav_secret_key, dav_secret_keys, legacy_secret_key, microsoft_secret_key,
    secret_key,
};
