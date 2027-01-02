// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The mailbox on disk: how it is read and written ([`store`]: the mailbox file, its content
//! folder, encryption, the saver), the documents of calendar servers beside it ([`dav_raw`]), the
//! lock that says who has it open ([`mailbox_lock`]) and what a newer version keeps of an older
//! file ([`store_before`]). It knows the mailbox (`mailcraft-model`) and nothing of a session, a
//! command or a window: `mailcraft-engine`, which has those, passes on what others use of it.
//!
//! The browser keeps its mailbox as one file: of this crate it has [`io`] and what the engine
//! shares with the store ([`asked_again`], [`meeting`]).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod asked_again;
pub mod beside;
#[cfg(not(target_arch = "wasm32"))]
pub mod dav_raw;
pub mod io;
#[cfg(test)]
#[cfg(unix)]
mod io_itself_tests;
#[cfg(not(target_arch = "wasm32"))]
pub mod mailbox_lock;
#[cfg(test)]
mod mailbox_lock_tests;
pub mod meeting;
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../engine/src/sample.rs"]
mod sample;
#[cfg(not(target_arch = "wasm32"))]
pub mod store;
#[cfg(not(target_arch = "wasm32"))]
pub mod store_before;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

/// What a message says instead of text that couldn't be read back from where the mailbox keeps
/// it (`store::UNAVAILABLE`; the same words in every build).
pub fn store_placeholder() -> &'static str {
    "[This message's text is unavailable: the file that keeps it is missing from the mailbox's content folder, or damaged.]"
}
