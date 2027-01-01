// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The host's jobs run over the network (#2688): what `mailcraft-host` describes as plain data (a
//! Send/Receive over Microsoft Graph or over IMAP and SMTP, a message fetched whole, the to-dos, the
//! calendar's jobs, signing in) done with `mailcraft-net`. The window needs only the plain data, so
//! it doesn't depend on this crate; the desktop app and the phones' binding, which start the jobs, do.
//!
//! The browser can't open sockets: this crate is empty there.
#![cfg(not(target_arch = "wasm32"))]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod calendar;
pub mod fetch;
#[cfg(test)]
mod fetch_tests;
pub mod graph;
pub mod imap;
#[cfg(test)]
mod imap_tests;
#[cfg(test)]
mod job_sign_in_run_tests;
#[cfg(test)]
mod said_tests;
pub mod signin;
#[cfg(test)]
mod signin_tests;
pub mod sync;
pub mod tasks;
#[cfg(test)]
mod tasks_tests;
