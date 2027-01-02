// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Microsoft Graph run for one account. What it is told and what it brings back are
//! [`mailcraft_host::graph`]'s.

mod run;
/// The seams the flow tests run the whole way through with a renewal of their own (a test's
/// build only: `test-support`).
#[cfg(any(test, feature = "test-support"))]
pub use run::{
    Renew, RenewContacts, RenewGroups, RenewSend, RenewSmtp, graph_in, graph_in_contacts, graph_in_with, graph_sending_smtp_with, graph_sending_with,
    graph_with,
};
pub use run::{graph, local_zone, open_by_address};

use mailcraft_host::graph::{ContactsAsk, GraphRequest, GraphResult};
