// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The palette of a theme that is data (#1203): the few colours a
//! [`mailcraft_model::theme_file::ThemeFile`] sets, and everything else worked out from them.
//!
//! A theme's backgrounds are used as they are (the file is refused when text couldn't be read on
//! them). Everything drawn on them (text, icons, the accent, edges, the washes of rows) is fitted
//! until it has the contrast `theme_contrast_tests.rs` asks of the built-in themes, so no theme
//! can hide anything. With High Contrast on, the window has the built-in high-contrast greys, and
//! of the theme only its accent.

use egui::{Color32, Stroke};
use mailcraft_model::theme_file::{Colors, Part, ThemeFile};

use super::Tokens;
use super::accent::{Accent, bg_for, black_or_white_on, custom_ink, fg_for, luminance};

const TEXT: f32 = 4.5;
const GRAPHIC: f32 = 3.0;

fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    a.max(b) / a.min(b)
}

/// What the window needs of a theme file to be drawn in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Themed {
    dark: bool,
    colors: Colors,
}

impl From<&ThemeFile> for Themed {
    fn from(file: &ThemeFile) -> Themed {
        Themed { dark: file.dark(), colors: *file.colors() }
    }
}

impl Themed {
    pub fn dark(&self) -> bool {
        self.dark
    }

    /// The theme without its accent: the owner's is used then.
    pub fn without_accent(mut self) -> Themed {
        self.colors.clear(Part::Accent);
        self
    }

    /// The colour the theme gives `part`, if it does.
    pub fn color(&self, part: Part) -> Option<Color32> {
        self.colors.get(part).map(super::c32)
    }
}

impl Tokens {
    /// The palette of `theme`; `accent` (with `custom` as the colour of a custom one) is the
    /// owner's, for a theme that has none of its own.
    pub fn build_themed(theme: &Themed, accent: Accent, custom: Option<Color32>, high_contrast: bool) -> Tokens {
        let own = theme.color(Part::Accent);
        if high_contrast {
            return match own {
                Some(color) => Tokens::build_choice(theme.dark, Accent::Custom, Some(color), true),
                None => Tokens::build_choice(theme.dark, accent, custom, true),
            };
        }
        let accent = own.unwrap_or_else(|| match accent {
            Accent::Custom => custom.unwrap_or(super::DEFAULT_CUSTOM_COLOR),
            preset => preset.ink(theme.dark, false, None).accent,
        });
        let base = if theme.dark { Tokens::dark() } else { Tokens::light() };
        let pick = |part: Part, else_: Color32| theme.color(part).unwrap_or(else_);

        let window = pick(Part::Window, base.canvas);
        let surface = pick(Part::Surface, base.surface);
        // A theme that sets only these two still looks of a piece: the panes it doesn't mention
        // follow them, not the base's grey.
        let panel = pick(Part::Panel, theme.color(Part::Window).unwrap_or(base.panel));
        let ribbon = pick(Part::Ribbon, theme.color(Part::Surface).unwrap_or(base.ribbon));
        // Text is fitted with room to spare, so that the washes below can differ from the sheets.
        let text = fg_for(pick(Part::Ink, base.text), &[window, panel, surface, ribbon], 7.0);
        let tint = |k: f32| surface.lerp_to_gamma(text, k);
        let dim = fg_for(pick(Part::DimInk, base.text_dim), &[window, panel, surface, ribbon, tint(0.04)], 5.5);
        let wash = |bg: Color32, inks: &[Color32]| bg_for(bg, inks, TEXT, surface);

        // The shade under the pointer shows on every sheet: a step on from the one nearest the text.
        let nearest = [window, panel, surface, ribbon].into_iter().fold(surface, |a, b| {
            let further = luminance(b) > luminance(a);
            if further == theme.dark { b } else { a }
        });
        let step = |k: f32| bg_for(nearest.lerp_to_gamma(text, k), &[text, dim], TEXT, nearest);
        let (hover, pressed) = (step(0.07), step(0.14));
        let flagged = wash(pick(Part::Flagged, surface.lerp_to_gamma(base.red, 0.13)), &[text, dim]);
        let under = [window, panel, surface, ribbon, hover, flagged, tint(0.04)];
        let ink = |c: Color32, min: f32| fg_for(c, &under, min);

        let border = pick(Part::Border, tint(0.16));
        let edge = ink(tint(0.5), GRAPHIC);
        let title_bar = theme.color(Part::TitleBar);
        let t = Tokens {
            title_bar: title_bar.unwrap_or(window),
            tab_strip: title_bar.unwrap_or(window),
            title_band: title_bar.is_some(),
            nav: window,
            canvas: window,
            status_bar: window,
            lane: window,
            panel,
            backstage_column: panel,
            surface,
            input: surface,
            ribbon,
            menu: ribbon,
            text,
            backstage_ink: text,
            text_dim: dim,
            group_label: dim,
            text_disabled: ink(tint(0.45), GRAPHIC),
            icon: ink(tint(0.88), TEXT),
            border,
            border_strong: tint(0.32),
            border_faint: tint(0.07),
            rule: tint(0.18),
            track: tint(0.15),
            ribbon_edge: Stroke::new(1.0, border),
            input_border: edge,
            field_edge: edge,
            hover,
            pressed,
            hover_subtle: hover.linear_multiply(0.6),
            hover_nav: panel.lerp_to_gamma(hover, 0.7),
            surface_sunken: surface.linear_multiply(0.55),
            pill_quiet: wash(tint(0.06), &[text, dim]),
            off_hours: wash(tint(0.025), &[text, dim]),
            selection_unfocused: wash(tint(0.06), &[text, dim]),
            selection_edge_unfocused: tint(0.35),
            flagged_row: flagged,
            find_highlight: wash(surface.lerp_to_gamma(Color32::from_rgb(0xE8, 0xC4, 0x20), 0.5), &[text]),
            overdue: ink(base.overdue, TEXT),
            red: ink(base.red, TEXT),
            green: ink(base.green, TEXT),
            blue: ink(base.blue, TEXT),
            orange: ink(base.orange, GRAPHIC),
            icon_red: ink(base.icon_red, GRAPHIC),
            icon_yellow: ink(base.icon_yellow, GRAPHIC),
            icon_green: ink(base.icon_green, GRAPHIC),
            icon_purple: ink(base.icon_purple, GRAPHIC),
            ink_on_dark: if theme.dark { text } else { Color32::WHITE },
            ink_on_light: if theme.dark { Color32::from_rgb(0x16, 0x16, 0x1A) } else { text },
            ..base
        };
        let mut t = t.with_accent(custom_ink(ink(accent, TEXT), &t));
        if let Some(selection) = theme.color(Part::Selection) {
            t.selection = wash(selection, &[text, dim, t.accent_text]);
        }
        t.settle_rows();
        t.text_selection = wash(surface.lerp_to_gamma(t.accent, 0.4), &[text]);
        t
    }

    /// Ease the washes of the message list's rows toward the list until text reads on every way they
    /// lie over each other: two that text reads on alone can mix to one it doesn't (a green
    /// selection over a violet flag). On the list itself it always reads, so this ends.
    fn settle_rows(&mut self) {
        for _ in 0..24 {
            let short = [false, true].into_iter().any(|shaded| {
                [(None, false), (None, true), (Some(false), false), (Some(true), false)].into_iter().any(|(selected, hovered)| {
                    let under = self.list_row_layers(shaded, true, selected, hovered).under();
                    [self.text, self.text_dim].into_iter().any(|ink| contrast(ink, under) < TEXT)
                })
            });
            if !short {
                return;
            }
            for wash in [&mut self.flagged_row, &mut self.selection, &mut self.selection_unfocused] {
                *wash = wash.lerp_to_gamma(self.surface, 0.2);
            }
        }
    }

    /// This palette with the title bar and the tabs in the accent (#1203), in place of any colour
    /// a theme gave them. The accent of a dark window is a light colour, made to be read on it: a
    /// bar of it would glare, so there it is deepened until white reads on it.
    pub fn with_accent_bar(self) -> Tokens {
        let bar = if self.dark { fg_for(self.accent, &[Color32::WHITE], 6.0) } else { self.accent };
        Tokens { title_bar: bar, tab_strip: bar, title_band: true, ..self }
    }

    /// The tokens for the title bar and the row of tabs: these, but on a theme that colours them
    /// ([`Tokens::title_band`]) with everything on them in black or white, whichever reads.
    pub fn on_title(&self) -> Tokens {
        if !self.title_band {
            return *self;
        }
        let fill = self.title_bar;
        let ink = black_or_white_on(fill);
        let on = Tokens { text: ink, on_accent: ink, ..*self }.on_band(fill);
        // What warns on the bar was fitted to the window's sheets, not to this colour: it goes toward
        // the bar's ink, which reads on all three, only as far as it has to.
        let reads = |c: &Color32| [fill, on.hover, on.pressed].into_iter().all(|bg| contrast(*c, bg) >= GRAPHIC);
        let orange = (0..=10u8).map(|k| self.orange.lerp_to_gamma(ink, f32::from(k) / 10.0)).find(reads).unwrap_or(ink);
        // On a bar in the accent File needs no accent of its own to stand out: it is a tab as the
        // others are (as a button it would be the ink on the ink).
        Tokens { text_disabled: fg_for(fill.lerp_to_gamma(ink, 0.6), &[fill], GRAPHIC), orange, file_tab_fill: false, ..on }
    }
}
