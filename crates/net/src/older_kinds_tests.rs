// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #1881, the second condition of #2990: one Exchange account's yes to older encryption weakens no
//! other connection. Every file that opens one is listed here with the kinds it opens and whether
//! they may ever carry such a yes, so that a new kind of connection fails this until somebody has
//! decided. That the listed ones go without it on the wire: `https_older_tests` (Windows).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Whether the connections a file opens may carry an owner's yes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Yes {
    /// Of the Exchange account the connection is for, and no other.
    TheAccounts,
    /// Never.
    Never,
    /// It opens connections for its callers: with what they hand it, or with nothing.
    Passed,
    /// Only to programs on this computer.
    ThisComputer,
}
use Yes::{Never, Passed, TheAccounts, ThisComputer};

/// Every file that opens a connection, what for, and whether it may carry an owner's yes.
const OPENED: &[(&str, &str, Yes)] = &[
    ("apps/mailcraft/src/ews_runner.rs", "an Exchange server account: its runs, its notifications, automatic replies, address list", TheAccounts),
    ("apps/mailcraft/src/ews_setup.rs", "an Exchange server account: the test of its settings; the Autodiscover search goes without", TheAccounts),
    ("apps/mailcraft/src/gpg_agent.rs", "the OpenPGP agent", ThisComputer),
    ("apps/mailcraft/src/jmap_push.rs", "JMAP's event stream", Never),
    ("apps/mailcraft/src/jmap_runner.rs", "JMAP", Never),
    ("apps/mailcraft/src/single_instance.rs", "the MailCraft already running", ThisComputer),
    ("crates/host/src/platform.rs", "a program on this computer", ThisComputer),
    ("crates/mcp/src/backend.rs", "the control port", ThisComputer),
    ("crates/net/src/autoconfig.rs", "a domain's mail settings", Never),
    ("crates/net/src/dav.rs", "CalDAV and CardDAV", Never),
    ("crates/net/src/dns.rs", "name servers over HTTPS", Never),
    ("crates/net/src/dns_srv.rs", "name servers over HTTPS", Never),
    ("crates/net/src/gmail.rs", "Gmail", Never),
    ("crates/net/src/graph.rs", "Microsoft 365 (Graph)", Never),
    ("crates/net/src/http.rs", "whoever asks for a web request", Passed),
    ("crates/net/src/https.rs", "whoever asks for a request with a certificate of its own", Passed),
    ("crates/net/src/kept.rs", "Microsoft 365 (Graph), a connection kept", Never),
    ("crates/net/src/oauth.rs", "a sign-in's tokens", Never),
    ("crates/net/src/oauth/custom.rs", "an own identity provider's tokens", Never),
    ("crates/net/src/oauth/discovery.rs", "an identity provider's addresses", Never),
    ("crates/net/src/oauth/google.rs", "Google's tokens", Never),
    ("crates/net/src/pictures.rs", "pictures on the web", Never),
    ("crates/net/src/report.rs", "the report relay", Never),
    ("crates/net/src/send.rs", "SMTP", Never),
    ("crates/net/src/sync.rs", "IMAP", Never),
    ("crates/net/src/transport.rs", "every connection, once its host is known", Passed),
    ("crates/net/src/transport_system_tls.rs", "the look at what a server offers, which sends nothing", Passed),
    ("crates/net/src/update.rs", "whether there is an update", Never),
    ("crates/net/src/update_download.rs", "an update", Never),
];

/// How a connection is opened, in the code.
const WAYS: &[&str] = &[
    "https::Request {",
    "https::send",
    "Connection::open(",
    "transport::open",
    "http::request(",
    "http::request_with(",
    "http::connect",
    "http::get(",
    "http::get_public(",
    "http::post_form",
    "http::stream(",
    "ClientConnection::new(",
    "TcpStream::connect",
];

/// The code of every file of the workspace that is no test's or stand-in server's, without its
/// comments and its tests, by its path.
fn code() -> BTreeMap<String, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut folders: Vec<PathBuf> = vec![root.join("crates"), root.join("apps")];
    let mut found = BTreeMap::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if !matches!(name.as_str(), "tests" | "target" | "standin" | "examples" | "benches") {
                    folders.push(path);
                }
                continue;
            }
            let test = ["tests.rs", "test.rs", "_flow.rs", "test_ports.rs", "fake.rs", "e2e.rs"].iter().any(|end| name.ends_with(end));
            if !name.ends_with(".rs") || test || name.contains("standin") {
                continue;
            }
            // (A checkout on Windows may have CRLF line ends.)
            let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
            // (The tests at a file's end.)
            let text = text.split("#[cfg(test)]\nmod tests {").next().unwrap_or_default();
            let kept: Vec<&str> = text.lines().filter(|line| !line.trim_start().starts_with("//")).collect();
            let path = path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
            found.insert(path, kept.join("\n"));
        }
    }
    found
}

#[test]
fn every_kind_of_connection_is_listed_with_whether_it_may_use_older_encryption() {
    let code = code();
    let opening: Vec<&str> = code.iter().filter(|(_, text)| WAYS.iter().any(|way| text.contains(way))).map(|(path, _)| path.as_str()).collect();
    let listed: Vec<&str> = OPENED.iter().map(|(path, _, _)| *path).collect();
    assert_eq!(opening, listed, "a kind of connection was added or removed: decide whether it may use older encryption, and list it");
    for (path, kind, yes) in OPENED {
        let text = &code[*path];
        // The words that hand an owner's yes on.
        let hands_on = text.contains("OlderEncryption::of(") || text.contains("OlderEncryption::Agreed");
        match yes {
            TheAccounts => {
                assert!(hands_on, "{path}: {kind}");
                // Each connection in it carries the account's answer, save the Autodiscover search.
                let never = text.matches("OlderEncryption::Never").count() + text.matches("OlderEncryption::default").count();
                assert_eq!(never, usize::from(*path == "apps/mailcraft/src/ews_setup.rs"), "{path}: a connection without the account's answer");
                for opened in text.split("Connection::open(").skip(1) {
                    let handed = opened.split(".map_err").next().unwrap_or_default();
                    assert!(handed.contains("older_encryption"), "{path}: Connection::open({handed}");
                }
            }
            Never => {
                assert!(!hands_on, "{path}: {kind} may not use older encryption");
                // One that must say something says no.
                assert_eq!(text.contains("https::Request {"), text.contains("OlderEncryption::Never"), "{path}: {kind}");
            }
            ThisComputer => assert!(!text.contains("OlderEncryption"), "{path}: {kind}"),
            Passed => {}
        }
    }
    // And nobody else speaks of an owner's yes to a connection.
    for (path, text) in &code {
        if text.contains("OlderEncryption::of(") || text.contains("OlderEncryption::Agreed") {
            assert!(
                OPENED.iter().any(|(listed, _, yes)| listed == path && matches!(yes, TheAccounts | Passed)),
                "{path} hands an owner's yes to a connection"
            );
        }
    }
}
