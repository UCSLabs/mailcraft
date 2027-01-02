// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The bottom of MailCraft's network side, under `mailcraft-net`: a connection to a server and
//! what is asked over HTTP alone.
//!
//! - `transport`: sockets with timeouts and TLS over them; `tls`, `pinned`, `cert` and `anchors`:
//!   the system's check of a server's certificate, and the one certificate an owner chose.
//! - `http` and `kept`: a request and its answer; [`https`]: the same for the protocol crates.
//! - `dns`, `dns_srv`, `autoconfig` and `discover`: where the servers of a domain are.
//! - [`pictures`] and [`subscription`]: what a message or a calendar names, from the public
//!   internet only.
//! - [`update`], [`update_download`] and [`report`]: the project's own services.
//!
//! It knows no mail protocol session, no sign-in and no service of a provider's: those are
//! `mailcraft-net`'s, which passes on what other crates use of this one. **Only `mailcraft-net`
//! may depend on it** (`cargo xtask layers` holds that): `transport` and `http` connect where they
//! are told, and it is `mailcraft-net` that says where a password or a token may go. What would
//! let a caller choose how a certificate is checked stays inside this crate.
//!
//! On the web this crate is empty: a browser can't open sockets.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

// What a test may loosen never reaches a program that ships: no optimised build has it.
#[cfg(all(feature = "test-support", not(debug_assertions)))]
compile_error!("the `test-support` feature of mailcraft-net-base is for tests: a release build can't have it");

#[cfg(not(target_arch = "wasm32"))]
mod anchors;
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod anchors_nss;
#[cfg(not(target_arch = "wasm32"))]
mod autoconfig;
#[cfg(not(target_arch = "wasm32"))]
mod cert;
#[cfg(not(target_arch = "wasm32"))]
mod discover;
#[cfg(not(target_arch = "wasm32"))]
mod dns;
#[cfg(not(target_arch = "wasm32"))]
mod dns_srv;
#[cfg(not(target_arch = "wasm32"))]
mod error;
#[cfg(not(target_arch = "wasm32"))]
pub mod http;
#[cfg(not(target_arch = "wasm32"))]
pub mod https;
#[cfg(not(target_arch = "wasm32"))]
pub mod kept;
#[cfg(not(target_arch = "wasm32"))]
mod nat64;
#[cfg(test)]
mod nat64_tests;
#[cfg(not(target_arch = "wasm32"))]
pub mod pictures;
#[cfg(not(target_arch = "wasm32"))]
mod pinned;
#[cfg(not(target_arch = "wasm32"))]
pub mod port_hint;
#[cfg(not(target_arch = "wasm32"))]
pub mod report;
#[cfg(not(target_arch = "wasm32"))]
pub mod subscription;
#[cfg(not(target_arch = "wasm32"))]
mod tls;
#[cfg(not(target_arch = "wasm32"))]
pub mod transport;
#[cfg(not(target_arch = "wasm32"))]
pub mod update;
#[cfg(not(target_arch = "wasm32"))]
pub mod update_download;
#[cfg(not(target_arch = "wasm32"))]
pub mod xml_text;

/// The fake IMAP, SMTP and HTTP servers of the tests, on this machine alone; never in a build that isn't a test's.
#[cfg(any(test, feature = "stand-in"))]
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]
pub mod fake;
/// A certificate authority made for one test and trusted on its thread; never in a build that isn't a test's.
#[cfg(any(test, feature = "test-support"))]
#[cfg(not(target_arch = "wasm32"))]
#[path = "tls_test_support_tests.rs"]
pub mod tls_test_support;

#[cfg(not(target_arch = "wasm32"))]
pub use native::*;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    pub use crate::anchors::system_trust_anchors;
    #[doc(hidden)]
    pub use crate::autoconfig::read_for_fuzzing as read_autoconfig_for_fuzzing;
    pub use crate::cert::{CertificateFault, CertificateInfo, CertificateProblem, describe as describe_certificate};
    pub use crate::discover::{PLACES, Places, discover, discover_at};
    pub use crate::dns::{lookup_mx, lookup_mx_at};
    pub use crate::dns_srv::{
        AutodiscoverTargets, DavRecords, DavService, SrvTarget, autodiscover_hosts, autodiscover_hosts_at, autodiscover_targets,
        autodiscover_targets_at, lookup_autodiscover, lookup_autodiscover_at, lookup_dav, lookup_dav_at,
    };
    pub use crate::error::{GOOGLE_REFRESH_REVOKED, NetError, blank_all, scrub};
    pub use crate::pinned::pin_check_under_way;
}

#[cfg(test)]
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod anchors_nss_tests;
#[cfg(test)]
#[cfg(all(unix, not(target_os = "macos")))]
mod anchors_tests;
// (`cfg(test)` on its own line: that is how clippy knows test code, which may unwrap.)
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod report_tests;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tls_tests;
