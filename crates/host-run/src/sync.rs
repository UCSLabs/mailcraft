// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Send/Receive ([`mailcraft_host::sync`]) with the runs of this crate handed in.

use mailcraft_host::graph::{GraphRequest, GraphResult};
use mailcraft_host::sync::SendReceive;

/// A new, empty state whose runs go over the network.
pub fn send_receive() -> SendReceive {
    send_receive_with(crate::graph::graph)
}

/// A state whose Graph runs are done as `runner` says, which asks no server (the tests'); its IMAP
/// runs go over the network.
pub fn send_receive_with(runner: impl Fn(GraphRequest) -> GraphResult + Send + Sync + 'static) -> SendReceive {
    SendReceive::new(runner, crate::imap::run)
}
