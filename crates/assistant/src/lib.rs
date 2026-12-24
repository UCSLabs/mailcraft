// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The assistant: the owner asks in plain words, typed or spoken, and a language model the owner
//! chose carries it out with the same tools an MCP agent has.
//!
//! No I/O here. The host gives a [`Transport`] (HTTPS) and a [`Backend`] (the window), and this
//! crate does what lies between: the requests of the "OpenAI-compatible" chat interface that
//! nearly every provider and local server speaks ([`wire`]), the loop of model and tools
//! ([`turn`]), and the recording as a WAV file ([`audio`]).
//!
//! The assistant is an agent like any other: what it runs goes through the window's gate
//! (`mailcraft_engine::agent`), allowed nothing in advance, so that sending, deleting for good
//! and changing accounts or settings wait for the owner's own click. Text of messages reaches the
//! model framed as untrusted data, as every MCP client gets it.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod audio;
pub mod config;
pub mod organize;
pub mod turn;
pub mod wire;

pub use config::{Config, Endpoint, PRESETS, Preset};
pub use mailcraft_mcp::Backend;
pub use mailcraft_model::secret::Secret;
pub use organize::{Action, PlanLine};
pub use turn::{Event, take_turn};

/// The owner, while a request is carried out.
pub trait Listener {
    fn tell(&self, event: Event);
    /// Show the owner a plan and wait for the answer; no answer is a no.
    fn agree(&self, plan: Vec<PlanLine>) -> bool;
}

/// One HTTP exchange the host makes for the assistant.
pub struct Call {
    pub method: &'static str,
    pub url: String,
    /// The key, sent as a bearer token; empty: none is sent (a local server).
    pub key: Secret,
    pub content_type: String,
    pub body: Vec<u8>,
}

impl std::fmt::Debug for Call {
    /// Never the key, the address or what is sent.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Call").field("method", &self.method).field("body_len", &self.body.len()).finish()
    }
}

/// What came back.
#[derive(Clone, Default)]
pub struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
    /// `Retry-After`, when it was a number of seconds.
    pub retry_after: Option<u64>,
}

/// The host's way to the provider. It blocks; an error is why no answer came (never the key).
pub trait Transport {
    fn send(&self, call: &Call) -> Result<Answer, String>;
    /// Wait this long before asking a busy provider again. (The host's: a page can't sleep.)
    fn pause(&self, time: std::time::Duration);
}

/// Why a request came to nothing. The window says each in the owner's language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The provider turned the key down.
    KeyRefused,
    /// Too many requests or tokens for the owner's plan, still so after waiting.
    TooMany,
    /// No connection, in the transport's words.
    Unreachable(String),
    /// Another status, with what the provider said of it.
    Refused(u16, String),
    /// The answer wasn't one this interface gives.
    Unreadable,
    /// Nothing was said in the recording.
    NothingHeard,
    /// The model went on calling tools without coming to an end.
    TooManySteps,
    /// The owner pressed Stop.
    Stopped,
}

#[cfg(test)]
mod tests;
