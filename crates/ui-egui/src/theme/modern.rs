// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Modern Light and Modern Dark, the card look (#2220): every pane a card with round corners on
//! the window's grey, the module bar a strip of the panes' colour down the window's whole left
//! edge, the ribbon's tabs in the title bar, set in Figtree. Only the few greys that make the
//! cards, the corners and [`Tokens::cards`] are their own: the rest, the accent and high contrast
//! are the light and the dark theme's (the dark one's in either of its greys, [`DarkStyle`]).
//! Checked by `theme_modern_tests.rs`.

use egui::{Color32, CornerRadius, Stroke};

use super::Tokens;
use super::accent::{Accent, DEFAULT_CUSTOM_COLOR, custom_ink};
use super::blue::DarkStyle;

/// The gap between two cards, and between a card and the window's edge ([`Tokens::cards`]).
pub const CARD_GAP: f32 = 10.0;
/// How round a card's corners are ([`Tokens::cards`]).
pub const CARD_RADIUS: u8 = 12;

impl Tokens {
    /// The tokens of Modern Light in `accent` (with `custom` as the colour when it is a custom
    /// one), with high contrast on or off.
    pub fn build_modern_light(accent: Accent, custom: Option<Color32>, high_contrast: bool) -> Tokens {
        let base = Tokens::light();
        let base = if high_contrast { base.high_contrast() } else { base }.into_cards();
        match accent {
            Accent::Custom => base.with_accent(custom_ink(custom.unwrap_or(DEFAULT_CUSTOM_COLOR), &base)),
            a => base.with_accent(a.ink(false, high_contrast, custom)),
        }
    }

    /// The tokens of Modern Dark in the greys of `style`, as [`Tokens::build_dark_choice`] makes
    /// the dark theme's.
    pub fn build_modern_dark(style: DarkStyle, accent: Accent, custom: Option<Color32>, high_contrast: bool) -> Tokens {
        let base = match (style, high_contrast) {
            // (The ribbon is a card like the panes; menus keep their own step up.)
            (DarkStyle::Neutral, false) => Tokens { ribbon: Tokens::dark().surface, ..Tokens::dark() },
            (DarkStyle::Neutral, true) => Tokens::dark().high_contrast(),
            (DarkStyle::Blue, false) => Tokens::dark_blue(),
            (DarkStyle::Blue, true) => Tokens::dark_blue().high_contrast().high_contrast_blue(),
        };
        let base = base.into_cards();
        match accent {
            Accent::Custom => base.with_accent(custom_ink(custom.unwrap_or(DEFAULT_CUSTOM_COLOR), &base)),
            a if style == DarkStyle::Blue => base.with_accent(a.ink_on_blue(high_contrast, custom)),
            a => base.with_accent(a.ink(true, high_contrast, custom)),
        }
    }

    /// A light or dark palette, before its accent, as the card look has it.
    fn into_cards(mut self) -> Tokens {
        if !self.dark {
            // The panes are white cards, on a slightly deeper grey than the light theme's.
            self.panel = self.surface;
            if !self.high_contrast {
                let window = Color32::from_rgb(0xEE, 0xF0, 0xF3);
                (self.title_bar, self.tab_strip, self.canvas, self.status_bar, self.lane) = (window, window, window, window, window);
                self.border = Color32::from_rgb(0xE1, 0xE4, 0xE9);
                self.hover_nav = self.panel.lerp_to_gamma(self.hover, 0.7);
                self.backstage_column = self.panel;
            }
            self.shadow_card = Color32::from_black_alpha(14);
        } else if self.high_contrast {
            // (Opaque: the words found read at 7:1 on it whatever the row under them.)
            self.find_highlight = Color32::from_rgb(0xE0, 0xBC, 0x00);
        }
        self.nav = self.panel;
        self.sheet_radius = CARD_RADIUS;
        self.control_radius = 8;
        self.cards = true;
        self
    }

    /// A pane as a card ([`Tokens::cards`]): `fill` with a line round it and round corners, and
    /// `after` kept clear outside it (the gap before the next card).
    pub fn card(&self, fill: Color32, after: egui::Margin) -> egui::Frame {
        egui::Frame::NONE.fill(fill).stroke(Stroke::new(1.0, self.border)).corner_radius(CornerRadius::same(CARD_RADIUS)).outer_margin(after)
    }
}
