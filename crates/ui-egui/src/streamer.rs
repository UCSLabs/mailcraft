// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Streamer mode: while a screen is shared, MailCraft on the monitor the owner named in
//! File › Options shows a plain grey canvas and a title with no address, so neither the stream
//! nor the taskbar's preview of the window shows any mail.

/// A move of the window by its title bar while a screen is shared: the window goes grey first and
/// moves after. (A move the system starts itself, Super+drag or snapping, can show a frame or so
/// of mail first: the window learns of it only once it is on the other monitor.)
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
/// A named monitor that isn't among those `connected` (a dock that brings DP-1 back as DP-5) hides
/// on every monitor: it can't be told which one is streamed.
pub fn hides(screen: &str, casting: bool, on: &[Option<String>], connected: &[String], drag: Drag) -> bool {
    !screen.is_empty()
        && casting
        && (drag != Drag::None
            || !connected.iter().any(|c| c == screen)
            || on.is_empty()
            || on.iter().any(|monitor| monitor.as_deref().is_none_or(|m| m == screen)))
}

/// The button under the grey canvas's words, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    None,
    /// One that turns streamer mode off: on one monitor, Options is out of reach while it hides.
    TurnOff,
}

/// The window's whole content while it hides, or all of it under what was laid out before (Undo
/// Send's bar): nothing of the mailbox, and the `button` under the words (`true` when pressed).
pub fn show(ui: &mut egui::Ui, button: Button) -> bool {
    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, 0.0, egui::Color32::from_gray(48));
    let mut pressed = false;
    // A label, not painted text, so that a screen reader says it too.
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Center)), |ui| {
        ui.add_space((rect.height() / 2.0 - 30.0).max(0.0));
        ui.label(egui::RichText::new(tl!("Streamer mode is on")).size(20.0).color(egui::Color32::from_gray(190)));
        if button == Button::TurnOff {
            ui.add_space(12.0);
            pressed = ui.button(tl!("Turn off streamer mode")).clicked();
        }
    });
    pressed
}
