// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Print › Print using the system dialog (#32), on Linux and the BSDs: the XDG desktop
//! portal's print dialog (`org.freedesktop.portal.Print`, GTK's on most desktops), over the
//! session's D-Bus.
//!
//! `Print` is asked with no token, so the portal shows its own dialog (printer, copies, pages,
//! sides) and prints the PDF the window laid out as the owner sets it up there; nothing is
//! printed unless the owner presses that dialog's Print button. The PDF is written as `lp`'s is,
//! into MailCraft's own folder of opened files (`opened_files`: this user's only, marked as from
//! the Internet, emptied when MailCraft quits), opened, and handed over as an open file. The call
//! waits for the owner, on the window's print thread.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use mailcraft_ui_egui::printing::PrintError;
use zbus::zvariant::{OwnedValue, Value};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PORTAL: &str = "/org/freedesktop/portal/desktop";
const PRINT: &str = "org.freedesktop.portal.Print";
const REQUEST: &str = "org.freedesktop.portal.Request";
/// The most bytes of a title handed to the dialog (IPP's `job-name` holds 255).
const MAX_TITLE: usize = 255;

/// Requests numbered for their portal handles.
static NEXT: AtomicU32 = AtomicU32::new(1);

/// Shows the system's print dialog for `pdf`, and prints it as the owner sets it up there.
pub fn print(opened: &crate::opened_files::Opened, title: &str, pdf: &[u8]) -> Result<(), PrintError> {
    let name = format!("{}.pdf", if title.trim().is_empty() { "message" } else { title });
    let path = opened.write(&name, pdf).map_err(PrintError::File)?;
    let file = std::fs::File::open(&path).map_err(|e| PrintError::File(e.to_string()))?;
    let handle = format!("mailcraft_print_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    options.insert("handle_token", Value::from(handle.as_str()));
    options.insert("modal", Value::from(true));
    let fd = zbus::zvariant::Fd::from(&file);
    match ask(&("", clean(title), fd, &options), &handle)? {
        0 => Ok(()),
        1 => Err(PrintError::Cancelled),
        _ => Err(PrintError::Refused),
    }
}

/// The title with no control or format characters, at most [`MAX_TITLE`] bytes.
fn clean(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars().filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
        if out.len() + c.len_utf8() > MAX_TITLE {
            break;
        }
        out.push(c);
    }
    out
}

/// Calls the portal's `Print` with `body` and waits for its Response: 0 printed, 1 cancelled,
/// 2 failed. Listened for before asking, so the answer can't come first.
fn ask<B>(body: &B, handle: &str) -> Result<u32, PrintError>
where
    B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
{
    let failed = |e: zbus::Error| PrintError::File(e.to_string());
    let bus = zbus::blocking::Connection::session().map_err(failed)?;
    let sender = bus.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")).ok_or(PrintError::Refused)?;
    let path = format!("{PORTAL}/request/{sender}/{handle}");
    let request: zbus::blocking::Proxy<'_> = zbus::blocking::proxy::Builder::new(&bus)
        .destination(DESTINATION)
        .and_then(|b| b.path(path.as_str()))
        .and_then(|b| b.interface(REQUEST))
        .map(|b| b.cache_properties(zbus::proxy::CacheProperties::No))
        .and_then(|b| b.build())
        .map_err(failed)?;
    let mut responses = request.receive_signal("Response").map_err(failed)?;
    let portal: zbus::blocking::Proxy<'_> = zbus::blocking::proxy::Builder::new(&bus)
        .destination(DESTINATION)
        .and_then(|b| b.path(PORTAL))
        .and_then(|b| b.interface(PRINT))
        .map(|b| b.cache_properties(zbus::proxy::CacheProperties::No))
        .and_then(|b| b.build())
        .map_err(failed)?;
    let _: zbus::zvariant::OwnedObjectPath = portal.call("Print", body).map_err(failed)?;
    let message = responses.next().ok_or(PrintError::NoAnswer)?;
    message.body().deserialize::<(u32, HashMap<String, OwnedValue>)>().map(|(code, _)| code).map_err(|e| PrintError::File(e.to_string()))
}

#[cfg(test)]
#[path = "print_portal_tests.rs"]
mod tests;
