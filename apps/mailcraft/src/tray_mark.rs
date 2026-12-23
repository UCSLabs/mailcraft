// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tray icon's mark for accounts that wait for the owner to sign in: an exclamation mark on a
//! disc in the bottom right corner, drawn in code, clear of the dot for unread mail (top left, or
//! top right in the macOS menu bar). While the window is hidden nothing else says that an account's
//! mail has stopped coming.

/// What the icon says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    /// Unread mail: the dot.
    pub unread: bool,
    /// How many accounts wait for the owner to sign in: the mark, and the tooltip's words.
    pub sign_in: usize,
}

impl Look {
    /// Which of [`all`]'s icons this is.
    #[cfg_attr(test, allow(dead_code))]
    pub fn of<T>(self, [plain, unread, sign_in, both]: &[T; 4]) -> &T {
        match (self.unread, self.sign_in > 0) {
            (false, false) => plain,
            (true, false) => unread,
            (false, true) => sign_in,
            (true, true) => both,
        }
    }
}

/// The icon without and with the dot, and both again with the mark. `template`: one colour, for the
/// macOS menu bar, which reads the alpha alone.
#[cfg_attr(test, allow(dead_code))]
pub fn all([plain, unread]: [egui::IconData; 2], template: bool) -> [egui::IconData; 4] {
    let (sign_in, both) = (marked(&plain, template), marked(&unread, template));
    [plain, unread, sign_in, both]
}

/// All in shares of the icon's side.
const CENTER: f32 = 0.73;
const RADIUS: f32 = 0.21;
const RIM: f32 = 0.045;
const AMBER: [f32; 3] = [245.0, 165.0, 20.0];
const DARK: [f32; 3] = [45.0, 28.0, 0.0];

/// How much of a pixel a shape covers whose edge is `distance` pixels away (negative: inside).
fn coverage(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

/// `color` laid over `pixel`.
fn over(pixel: &mut [f32; 4], color: [f32; 3], cover: f32) {
    let below = pixel[3] * (1.0 - cover);
    let alpha = cover + below;
    if alpha > 0.0 {
        for (channel, color) in pixel.iter_mut().zip(color) {
            *channel = (color * cover + *channel * below) / alpha;
        }
    }
    pixel[3] = alpha;
}

pub fn marked(icon: &egui::IconData, template: bool) -> egui::IconData {
    let mut icon = icon.clone();
    let side = icon.width.min(icon.height) as f32;
    let Some(width) = usize::try_from(icon.width).ok().filter(|w| *w > 0) else { return icon };
    for (i, bytes) in icon.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (i % width) as f32 + 0.5 - side * CENTER;
        let y = (i / width) as f32 + 0.5 - side * CENTER;
        let distance = x.hypot(y);
        let ring = coverage(distance - side * (RADIUS + RIM));
        if ring == 0.0 {
            continue;
        }
        let disc = coverage(distance - side * RADIUS);
        // The exclamation mark: a stroke with round ends, and a dot under it.
        let stroke = x.hypot(y - y.clamp(side * -0.115, side * 0.02)) - side * 0.034;
        let dot = x.hypot(y - side * 0.11) - side * 0.04;
        let sign = coverage(stroke.min(dot));
        if template {
            let alpha = f32::from(bytes[3]) / 255.0;
            bytes[3] = ((alpha * (1.0 - ring)).max(disc * (1.0 - sign)) * 255.0).round() as u8;
            continue;
        }
        let mut pixel = [f32::from(bytes[0]), f32::from(bytes[1]), f32::from(bytes[2]), f32::from(bytes[3]) / 255.0];
        over(&mut pixel, [255.0; 3], ring);
        over(&mut pixel, AMBER, disc);
        over(&mut pixel, DARK, disc.min(sign));
        for (byte, value) in bytes.iter_mut().zip([pixel[0], pixel[1], pixel[2], pixel[3] * 255.0]) {
            *byte = value.round() as u8;
        }
    }
    icon
}

#[cfg(test)]
#[path = "tray_mark_tests.rs"]
mod tests;
