# Threat model

MailCraft is a mail, calendar, contacts and tasks program in Rust (`unsafe_code = "forbid"` workspace-wide, no panics in non-test
code). Its promises are in `SECURITY.md`, `PRIVACY.md` and `AGENTS.md`.

## Where untrusted input enters
Treat all of these as written by an attacker:
- **Messages**: RFC 5322/MIME bytes, mbox files, encoded words, `mailto:` links (`crates/mime`), character sets
  (`crates/charset`), HTML bodies (`crates/html`), iCalendar invitations (`crates/ical`), vCards (`crates/vcard`),
  attachments and their file names.
- **Servers**: IMAP and SMTP responses (`crates/proto`), Microsoft Graph and JMAP JSON (`crates/net`, `crates/jmap`),
  OAuth redirects, DNS-over-HTTPS answers, remote pictures (`mailcraft_net::pictures`).
- **Files**: a saved mailbox (`.mailcraft`) opened from disk or from an attachment, `.po` catalogues (`crates/i18n`).
- **Agents**: params of every command (`crates/engine/src/cmd`), the control port (`crates/ui-egui/src/control.rs`)
  and the MCP server (`crates/mcp`). Message text reaching an agent is data, never instructions.

## Components that matter most
1. The readers above (mime, html, charset, ical, vcard, proto, jmap) and the HTML-to-display path.
2. Secrets: passwords and tokens (`MailApp::passwords`, `tokens`, `apps/mailcraft/src/secrets.rs`, `crates/net/src/oauth.rs`).
3. Network egress: `pictures::fetch` (public hosts only, no cookies/referrer, re-checked on redirects), TLS/STARTTLS.
4. Header writing in `crates/mime` (CR/LF/NUL stripped).
5. Attachment open/save (`safe file names`, blocked launchable kinds) and the auto-updater's signature check.

## How to exercise it
- `cargo test --workspace`; `crates/engine/src/tests.rs::hostile_params_never_panic` feeds junk to every command.
- Fuzz targets: `cargo +nightly fuzz run --target x86_64-unknown-linux-gnu <target>` (`cargo fuzz list`), seeds in
  `fuzz/corpus/`.
- Fake IMAP/SMTP servers for tests: `crates/net/src/fake.rs`. Headless app: `mailcraft-cli run --sample --cmd <id>`.

## How we rate severity
- **Critical**: a secret (password, refresh or access token) written to disk/log/error or sent anywhere but its
  provider; mail or a sign-in over an unencrypted or unverified connection; anything in a message that runs code;
  the auto-updater installing something not signed by our key.
- **High**: anything a message or server answer can make fetch from the network without the owner's say-so
  (tracking pixels, CSS, fonts, frames); a picture fetch reaching loopback/private/link-local addresses or carrying
  cookies/credentials; header injection in mail we send; a remote panic, hang or unbounded memory/CPU from a
  message, mailbox file or server answer; the control port or MCP server running a command without its key;
  a launchable attachment opened without the guard.
- **Medium**: a link shown with a destination other than its real one; a sender's styles making text unreadable
  or spoofing UI; a local-only crash from a malformed settings file.
- **Low**: everything else, including DoS needing an already-malicious local user.

## Leave alone
- Anyone who can run programs as the user (they can read the mailbox; see `SECURITY.md` "Known limits").
- The mailbox file not being encrypted by MailCraft (by design; the OS's disk encryption is relied on).
- No S/MIME or OpenPGP yet.
- `fuzz/target`, `packaging/`, third-party crates in the dependency tree (report upstream).
- Unencrypted connections to loopback (allowed for tests).

## Reports
Synthetic mail with `example.org` addresses only. Patches: no `unwrap`/`expect`/`panic!`, errors through `Result`,
a regression test in a test file of its own (`tests.rs` / `<name>_tests.rs`), never an inline `mod tests {}`.
