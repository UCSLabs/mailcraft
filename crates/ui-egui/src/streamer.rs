// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Streamer mode: while a screen is shared, MailCraft on the monitor the owner named in
//! File › Options shows a plain grey canvas and a title with no address, so neither the stream
//! nor the taskbar's preview of the window shows any mail.

/// A move of the window by its title bar while a screen is shared: the window goes grey first and
/// moves after, so that it never comes onto the streamed monitor still showing mail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Drag {
    #[default]
    None,
    /// The title bar was dragged: the next frame is grey and then asks the system to move it.
    Asked,
    /// The system is moving the window; it ends when no button is held.
    Moving,
}

/// Whether MailCraft hides itself: the owner named a monitor (`screen`), a screen is being
/// shared (`casting`), and the window is on that monitor even partly (`on`, every monitor it is
/// on; one the host can't name, or none known, counts as that one) or is being moved (`drag`).
pub fn hides(screen: &str, casting: bool, on: &[Option<String>], drag: Drag) -> bool {
    !screen.is_empty() && casting && (drag != Drag::None || on.is_empty() || on.iter().any(|monitor| monitor.as_deref().is_none_or(|m| m == screen)))
}

/// The window's whole content while it hides, or all of it under what was laid out before (Undo
/// Send's bar): nothing of the mailbox.
pub fn show(ui: &mut egui::Ui) {
    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, 0.0, egui::Color32::from_gray(48));
    // A label, not painted text, so that a screen reader says it too.
    ui.centered_and_justified(|ui| {
        ui.label(egui::RichText::new(tl!("Streamer mode is on")).size(20.0).color(egui::Color32::from_gray(190)));
    });
}
