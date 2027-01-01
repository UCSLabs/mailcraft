// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The title bar of a window that has just opened, in MailCraft's theme rather than the system's
//! (Windows, #3665).
//!
//! A window is made with the system's theme, and is told MailCraft's own by egui once its first
//! frame has been drawn. The window layer then has the title bar painted as inactive and as active
//! again, to refresh it. In a window that has only just come up that does the opposite: the
//! system keeps the old colours, until the window loses the focus. Told the same once more, when
//! the system has taken the theme in, it paints the bar right.

use egui::{SystemTheme, Theme, ThemePreference, ViewportCommand};

/// How long after a window's first frame it is told its theme again, in seconds. From about 20 ms
/// on the second time worked in every trial; the rest is for a busy computer.
const AGAIN_AFTER: f64 = 0.1;

/// In each frame of a window of the system, the main one or another, with its own `ctx`: soon
/// after its first, it is told its theme once more. Nothing where the system's theme is the same,
/// as the window was made with it: that is asked again when the time has come, as a new window may
/// hear the system's theme only after its first frames.
pub(crate) fn tell_again(ctx: &egui::Context) {
    // (In tests everywhere, so that every system tells when a window is left out.)
    if !cfg!(any(target_os = "windows", test)) {
        return;
    }
    let wanted = match ctx.options(|o| o.theme_preference) {
        ThemePreference::Light => Some((Theme::Light, SystemTheme::Light)),
        ThemePreference::Dark => Some((Theme::Dark, SystemTheme::Dark)),
        ThemePreference::System => None,
    };
    let system = ctx.system_theme();
    let slot = egui::Id::unique(("window-theme-told", ctx.viewport_id()));
    let now = ctx.input(|i| i.time);
    let told = match ctx.cumulative_frame_nr() {
        // egui tells the window at the end of this frame.
        0 => {
            // (One opened again may have closed while this was still to come.)
            ctx.data_mut(|d| d.remove::<f64>(slot));
            if !same(wanted, system) {
                ctx.request_repaint();
            }
            return;
        }
        1 if same(wanted, system) => return,
        1 => ctx.data_mut(|d| *d.get_temp_mut_or(slot, now)),
        _ => match ctx.data(|d| d.get_temp::<f64>(slot)) {
            Some(told) => told,
            None => return,
        },
    };
    let left = AGAIN_AFTER - (now - told);
    if left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
    } else {
        ctx.data_mut(|d| d.remove::<f64>(slot));
        if let (Some((own, wanted)), Some(system)) = (wanted, system)
            && own != system
        {
            ctx.send_viewport_cmd(ViewportCommand::SetTheme(wanted));
        }
    }
}

/// Whether the window is known to have been made with the theme it should have.
fn same(wanted: Option<(Theme, SystemTheme)>, system: Option<Theme>) -> bool {
    wanted.zip(system).is_some_and(|((own, _), system)| own == system)
}
