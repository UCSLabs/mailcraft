// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The calendar jobs' runs besides the Graph run ([`crate::graph`]): the check of the calendar
//! connection and the free and busy times. What each is told and what it brings back are
//! [`mailcraft_host::calendar`]'s.

mod run;
/// The seam the flow tests run through with an offset of their own (`test-support`).
#[cfg(any(test, feature = "test-support"))]
pub use run::check_calendar_in;
pub use run::{check_calendar, free_busy};

use mailcraft_host::calendar::{CalendarCheckRequest, CalendarCheckResult, CalendarCheckStep, FreeBusyRequest, FreeBusyResult};
