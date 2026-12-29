// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Ctrl+X, Ctrl+C and Ctrl+V under Wayland, where the window layer can't see a picture (#1217).
//!
//! `egui-winit` turns the clipboard shortcuts into `Event::Cut`, `Copy` and `Paste` itself, and
//! for a paste it reads the text on the clipboard; only when there is no text and its own
//! clipboard (`arboard`) opened does it look for a picture. In the Flatpak under Wayland that
//! clipboard can't open (no data-control protocol, no X11), so a picture copied alone (a
//! screenshot, "Copy Image") produced no event at all and nothing was pasted.
//!
//! So under Wayland the window layer's shortcuts are off (`NativeOptions::clipboard_shortcuts`)
//! and the keys come through as ordinary key events, which [`translate`] turns into the same three
//! events (`Services::clipboard_keys`; the main window does it in `raw_input_hook`, which eframe
//! doesn't call for a window of its own that is shown immediately, so those do it in
//! `windows`): a paste reads the text from the system clipboard (winit's data device) and, when there
//! is none but there is a picture, sends an empty paste, which a message being written answers by
//! asking the clipboard for the picture (`RichClipboard::image`). Shift+Insert, Ctrl+Insert and
//! Shift+Delete are paste, copy and cut here too (#2320): the window layer knows them on Windows
//! only, so on Linux and the BSDs the keys are turned into events whatever the display server is
//! (under X11 the window layer's own shortcuts stay on and these three are all that comes through).
//! Shift+Delete is a cut only while a text field has the keyboard. Elsewhere it stays the key, so
//! the list runs it as the permanent delete: the cut's check of Shift in `keys.rs` is made when the
//! frame runs, and a Shift let go before then would have lost the delete (review of #2597).

use egui::{Event, Key, OutputCommand};

use crate::{MailApp, RichClipboard};

/// Whether this session is Wayland, as winit decides it (`WAYLAND_SOCKET` or `WAYLAND_DISPLAY`
/// set and not empty).
pub fn wayland_session(wayland_socket: Option<&str>, wayland_display: Option<&str>) -> bool {
    [wayland_socket, wayland_display].iter().any(|v| v.is_some_and(|v| !v.is_empty()))
}

enum Shortcut {
    Cut,
    Copy,
    Paste,
}

/// Whether `held` is the one modifier down: Shift+Insert is a paste, Ctrl+Shift+Insert is not.
fn alone(modifiers: egui::Modifiers, held: bool) -> bool {
    held && [modifiers.shift, modifiers.ctrl, modifiers.alt, modifiers.mac_cmd].iter().filter(|down| **down).count() == 1
}

fn shortcut(key: Key, modifiers: egui::Modifiers, typing: bool) -> Option<Shortcut> {
    match key {
        Key::Cut => Some(Shortcut::Cut),
        Key::Copy => Some(Shortcut::Copy),
        Key::Paste => Some(Shortcut::Paste),
        Key::X if modifiers.command_only() => Some(Shortcut::Cut),
        Key::C if modifiers.command_only() => Some(Shortcut::Copy),
        Key::V if modifiers.command_only() => Some(Shortcut::Paste),
        // The older chords of the same three, as other Linux programs have them (#2320): the
        // window layer knows them on Windows only.
        Key::Insert if alone(modifiers, modifiers.shift) => Some(Shortcut::Paste),
        Key::Insert if alone(modifiers, modifiers.ctrl) => Some(Shortcut::Copy),
        Key::Delete if typing && alone(modifiers, modifiers.shift) => Some(Shortcut::Cut),
        _ => None,
    }
}

/// Handle clipboard shortcuts when the window backend has left them to MailCraft.
pub fn handle_input(app: &mut MailApp, events: &mut Vec<Event>, typing: bool) {
    if app.services.clipboard_keys && translate(events, app.services.clipboard.as_deref(), typing) {
        report_read_failure(app);
    }
}

pub(crate) fn report_read_failure(app: &mut MailApp) {
    app.status(app.language().t(tl_later!("Could not read the clipboard.")));
}

/// Replace clipboard shortcuts with their events. Read through the bounded host reader and
/// return whether a transfer failed so the caller can say what happened.
pub fn translate(events: &mut Vec<Event>, board: Option<&dyn RichClipboard>, typing: bool) -> bool {
    if !events.iter().any(|e| matches!(e, Event::Key { pressed: true, key, modifiers, .. } if shortcut(*key, *modifiers, typing).is_some())) {
        return false;
    }
    let mut out = Vec::with_capacity(events.len());
    let mut paste_failed = false;
    for event in events.drain(..) {
        let Event::Key { pressed: true, key, modifiers, .. } = &event else {
            out.push(event);
            continue;
        };
        match shortcut(*key, *modifiers, typing) {
            Some(Shortcut::Cut) => out.push(Event::Cut),
            Some(Shortcut::Copy) => out.push(Event::Copy),
            Some(Shortcut::Paste) => {
                let Ok(text) = board.map_or(Ok(None), |b| b.paste_text()) else {
                    paste_failed = true;
                    continue;
                };
                let text = text.unwrap_or_default().replace("\r\n", "\n");
                if !text.is_empty() {
                    out.push(Event::Paste(text));
                } else if board.is_some_and(|b| b.has_image()) {
                    out.push(Event::Paste(String::new()));
                }
            }
            None => out.push(event),
        }
    }
    *events = out;
    paste_failed
}

/// Route the frame's latest text copy through the Wayland host clipboard. Leave a failed
/// text copy or an image copy for the window's clipboard to try.
pub(crate) fn copy_output(ctx: &egui::Context, board: Option<&dyn RichClipboard>) {
    let Some(board) = board else { return };
    ctx.output_mut(|output| {
        let is_copy = |command: &OutputCommand| matches!(command, OutputCommand::CopyText(_) | OutputCommand::CopyImage(_));
        let Some(latest) = output.commands.iter().rposition(is_copy) else { return };
        if let Some(OutputCommand::CopyText(text)) = output.commands.get(latest) {
            match board.put_text(text) {
                Ok(()) => {
                    output.commands.remove(latest);
                }
                Err(e) => log::debug!("passing the failed copy to the window's clipboard: {e}"),
            }
        }
        // The platform processes this queue after the host write. An older copy would
        // overwrite the latest one. PRIMARY selection and other commands keep their order.
        output.commands.extract_if(..latest, |command| is_copy(command)).for_each(drop);
    });
}

#[cfg(test)]
#[path = "paste_keys_tests.rs"]
mod paste_keys_tests;
