// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Print › "Print using the system dialog" (#32), on Linux and the BSDs: the PDF MailCraft
//! laid out is handed to the desktop's own print dialog through the XDG desktop portal
//! (`org.freedesktop.portal.Print`, its `Print` method, from the portal's public specification),
//! which the GNOME, KDE Plasma and other desktops' portals answer over the session's D-Bus.
//!
//! The PDF is written into MailCraft's own folder of opened files first, as for `lp`
//! (`opened_files`: only this user can read it, and it is emptied when MailCraft quits), and the
//! portal is given the file open for reading, never its path, with a title cleaned of control
//! and invisible characters and cut to [`MAX_TITLE`]. The portal shows its dialog; nothing is
//! printed unless the owner presses its Print. Its answer comes as a `Response` signal on a
//! request object whose path is known before the call (from the connection's name and a token
//! of ours), so that it is listened for before it can come.
//!
//! macOS and Windows have no portal: there the Print dialog shows no link.

// The cleaning and the reading of answers are the portal's: elsewhere only their tests use them.
#![cfg_attr(
    not(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly")),
    allow(dead_code)
)]

use mailcraft_ui_egui::printing::PrintError;

/// The longest title the portal is given, in characters.
pub const MAX_TITLE: usize = 100;

/// The title the system dialog shows for a print of `title`: one line, without control or
/// invisible characters, at most [`MAX_TITLE`] characters; `MailCraft` when nothing is left.
pub fn title(title: &str) -> String {
    let title = mailcraft_names::shown(title, MAX_TITLE);
    if title.is_empty() { "MailCraft".to_string() } else { title }
}

/// The path of the request object the portal answers a call on, for the connection named
/// `unique` (`:1.42`) and the call's `token`: `/org/freedesktop/portal/desktop/request/1_42/<token>`.
/// `None` when either can't be part of an object path.
pub fn request_path(unique: &str, token: &str) -> Option<String> {
    let sender = unique.strip_prefix(':').unwrap_or(unique).replace('.', "_");
    let element = |s: &str| !s.is_empty() && s.len() <= 255 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    (element(&sender) && element(token)).then(|| format!("/org/freedesktop/portal/desktop/request/{sender}/{token}"))
}

/// A token for one call: letters, digits and `_`, different for each call of this run.
pub fn token(n: u32) -> String {
    format!("mailcraft_print_{}_{n}", std::process::id())
}

/// What the portal's `Response` code means: 0, printed; 1, the owner cancelled; anything else,
/// it ended without printing.
pub fn outcome(code: u32) -> Result<(), PrintError> {
    match code {
        0 => Ok(()),
        1 => Err(PrintError::Cancelled),
        _ => Err(PrintError::SystemDialog),
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
mod portal {
    use std::collections::HashMap;
    use std::os::fd::AsFd;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use mailcraft_ui_egui::printing::{PrintError, SystemJob};
    use zbus::zvariant::{Fd, OwnedObjectPath, OwnedValue, Value};

    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
    const PRINT: &str = "org.freedesktop.portal.Print";
    const REQUEST: &str = "org.freedesktop.portal.Request";
    /// How long a call to the portal may take to be taken (the dialog itself is answered later).
    const CALL_TIMEOUT: Duration = Duration::from_secs(10);
    /// How long the system dialog may stay open before the window stops waiting for it: the
    /// Print dialog is then free again, and says the print may still come.
    const DIALOG_WAIT: Duration = Duration::from_secs(30 * 60);

    /// The calls made in this run, for their tokens.
    static CALLS: AtomicU32 = AtomicU32::new(0);

    /// Handing prints to the system's print dialog, with the files written to `opened`.
    pub fn system_dialog(opened: &'static crate::opened_files::Opened) -> Option<Arc<dyn Fn(SystemJob) -> Result<(), PrintError> + Send + Sync>> {
        Some(Arc::new(move |job| print(opened, job)))
    }

    /// Hand `job` to the system's print dialog and wait (on this thread, never the window's)
    /// until the owner is done with it.
    fn print(opened: &crate::opened_files::Opened, job: SystemJob) -> Result<(), PrintError> {
        let title = super::title(&job.title);
        let path = opened.write(&format!("{title}.pdf"), &job.pdf).map_err(|e| {
            log::warn!("couldn't write a print to its file: {e}");
            PrintError::File(String::new())
        })?;
        let file = std::fs::File::open(&path).map_err(|e| {
            log::warn!("couldn't open a print's file again ({:?})", e.kind());
            PrintError::File(String::new())
        })?;
        let (tx, rx) = std::sync::mpsc::channel();
        // The answer is waited for on a thread of its own, so that a portal that never answers
        // keeps nothing waiting longer than [`DIALOG_WAIT`].
        let spawned = std::thread::Builder::new().name("print-portal".into()).spawn(move || {
            let answer = ask(file, &title).unwrap_or_else(|e| {
                log::warn!("the system's print dialog couldn't be used: {e}");
                Err(PrintError::SystemDialog)
            });
            let _ = tx.send(answer);
        });
        if spawned.is_err() {
            return Err(PrintError::SystemDialog);
        }
        match rx.recv_timeout(DIALOG_WAIT) {
            Ok(answer) => answer,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(PrintError::NoAnswer),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(PrintError::SystemDialog),
        }
    }

    /// The call to the portal and its answer: `Err` when the portal can't be spoken to.
    fn ask(file: std::fs::File, title: &str) -> zbus::Result<Result<(), PrintError>> {
        let bus = zbus::blocking::connection::Builder::session()?.method_timeout(CALL_TIMEOUT).build()?;
        let unique = bus.unique_name().map(|n| n.to_string()).unwrap_or_default();
        let token = super::token(CALLS.fetch_add(1, Ordering::Relaxed));
        let Some(expected) = super::request_path(&unique, &token) else { return Ok(Err(PrintError::SystemDialog)) };
        let request = |path: String| -> zbus::Result<zbus::blocking::Proxy<'static>> {
            zbus::blocking::proxy::Builder::new(&bus)
                .destination(PORTAL)?
                .path(path)?
                .interface(REQUEST)?
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
        };
        // Listened for before the call, so that an answer that comes at once isn't missed.
        let mut responses = request(expected.clone())?.receive_signal("Response")?;
        let portal: zbus::blocking::Proxy<'_> = zbus::blocking::proxy::Builder::new(&bus)
            .destination(PORTAL)?
            .path(PORTAL_PATH)?
            .interface(PRINT)?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()?;
        let mut options: HashMap<&str, Value<'_>> = HashMap::new();
        options.insert("handle_token", Value::from(token.as_str()));
        options.insert("modal", Value::from(true));
        // No parent window: the portal places its dialog itself.
        let handle: OwnedObjectPath = portal.call("Print", &("", title, Fd::from(file.as_fd()), options))?;
        // A portal older than request tokens answers on an object of its own choosing.
        if handle.as_str() != expected {
            responses = request(handle.as_str().to_string())?.receive_signal("Response")?;
        }
        for message in responses {
            let Ok((code, _results)) = message.body().deserialize::<(u32, HashMap<String, OwnedValue>)>() else { continue };
            return Ok(super::outcome(code));
        }
        Ok(Err(PrintError::SystemDialog))
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
pub use portal::system_dialog;

/// No system print dialog to hand a print to on macOS and Windows: the Print dialog shows no link.
#[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly")))]
pub fn system_dialog(
    _opened: &'static crate::opened_files::Opened,
) -> Option<std::sync::Arc<dyn Fn(mailcraft_ui_egui::printing::SystemJob) -> Result<(), PrintError> + Send + Sync>> {
    None
}

#[cfg(test)]
#[path = "print_portal_tests.rs"]
mod tests;
