// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Printing (#32): messages laid out on pages and written as a PDF, which the host prints or
//! saves. A message's display blocks (`mailcraft-html`) are laid out as the reading pane shows
//! them, in the light colours they were written in, under a header with its subject, sender,
//! recipients and date. Text is drawn in the faces given ([`Fonts`]), each embedded as the subset
//! of glyphs the document uses; a character none of them has prints as the face's missing glyph.
//! Pictures attached to the message (`cid:`) and written into it (`data:`) are printed; nothing is
//! fetched. Nothing here does I/O, so it builds for the browser too.
//!
//! Everything is capped: pages, pictures and their pixels, nesting.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod font;
mod layout;
mod pdf;
mod picture;

use std::collections::HashMap;
use std::sync::Arc;

pub use font::{Face, Fonts, MAX_FACE_BYTES, MAX_FACES};
pub use mailcraft_html::Block;
pub use picture::MAX_PICTURE_BYTES;

/// The faces MailCraft bundles (`assets/fonts`, ATTRIBUTION.md): Inter, regular and semibold,
/// and JetBrains Mono. The window draws its own text in the same bytes.
pub static INTER_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
pub static INTER_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/Inter-Medium.ttf");
pub static INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");
pub static JETBRAINS_MONO: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf");

/// The bundled faces to print in, with `fallbacks` behind them.
pub fn bundled(fallbacks: Vec<Face>) -> Option<Fonts> {
    Some(Fonts { regular: Face::new(INTER_REGULAR, 0)?, bold: Face::new(INTER_SEMIBOLD, 0), mono: Face::new(JETBRAINS_MONO, 0), fallbacks })
}

/// The most pages a document may have; what is past them is left out.
pub const MAX_PAGES: usize = 2000;

/// A sheet of paper, in points (1/72 inch).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    pub width: f32,
    pub height: f32,
}

impl Paper {
    /// ISO A4, 210 × 297 mm.
    pub const A4: Paper = Paper { width: 595.28, height: 841.89 };
    /// US Letter, 8.5 × 11 in.
    pub const LETTER: Paper = Paper { width: 612.0, height: 792.0 };
    /// US Legal, 8.5 × 14 in.
    pub const LEGAL: Paper = Paper { width: 612.0, height: 1008.0 };
    /// ISO A5, 148 × 210 mm.
    pub const A5: Paper = Paper { width: 419.53, height: 595.28 };

    /// The paper the way `orientation` has it: on its side (landscape) its width and height
    /// change places.
    pub fn turned(self, orientation: Orientation) -> Paper {
        match orientation {
            Orientation::Portrait => self,
            Orientation::Landscape => Paper { width: self.height, height: self.width },
        }
    }

    /// The paper of a region (an ISO 3166 code, any case): Letter in the United States, Canada,
    /// Mexico and the other countries that use it, A4 everywhere else.
    pub fn for_region(region: &str) -> Paper {
        const LETTER_REGIONS: &[&str] = &["US", "CA", "MX", "PH", "CL", "CO", "VE", "GT", "PR", "CR", "PA", "DO", "SV", "NI", "BZ"];
        if LETTER_REGIONS.iter().any(|r| r.eq_ignore_ascii_case(region.trim())) { Paper::LETTER } else { Paper::A4 }
    }
}

/// The papers a print is laid out for, by the names a printer knows them by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PaperName {
    #[default]
    A4,
    Letter,
    Legal,
    A5,
}

impl PaperName {
    /// Every paper, in the order the Print dialog offers them.
    pub const ALL: [PaperName; 4] = [PaperName::A4, PaperName::Letter, PaperName::Legal, PaperName::A5];

    /// Its size, upright.
    pub fn paper(self) -> Paper {
        match self {
            PaperName::A4 => Paper::A4,
            PaperName::Letter => Paper::LETTER,
            PaperName::Legal => Paper::LEGAL,
            PaperName::A5 => Paper::A5,
        }
    }

    /// The name the printer is told (an IPP/CUPS `media` name), which is also how it is shown.
    pub fn media(self) -> &'static str {
        match self {
            PaperName::A4 => "A4",
            PaperName::Letter => "Letter",
            PaperName::Legal => "Legal",
            PaperName::A5 => "A5",
        }
    }

    /// The name commands give it by: `a4`, `letter`, `legal`, `a5`.
    pub fn key(self) -> &'static str {
        match self {
            PaperName::A4 => "a4",
            PaperName::Letter => "letter",
            PaperName::Legal => "legal",
            PaperName::A5 => "a5",
        }
    }

    /// The paper `text` names ([`PaperName::key`], any case, white space round it ignored).
    pub fn parse(text: &str) -> Option<PaperName> {
        let text = text.trim();
        PaperName::ALL.into_iter().find(|p| p.key().eq_ignore_ascii_case(text))
    }

    /// The paper of a region ([`Paper::for_region`]).
    pub fn for_region(region: &str) -> PaperName {
        if Paper::for_region(region) == Paper::LETTER { PaperName::Letter } else { PaperName::A4 }
    }

    /// Its size the way `orientation` has it.
    pub fn sized(self, orientation: Orientation) -> Paper {
        self.paper().turned(orientation)
    }
}

/// Which way up the pages are printed: upright, or on their side. The printer is told the
/// paper's name either way; the pages are as wide as the paper is turned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Orientation {
    #[default]
    Portrait,
    Landscape,
}

impl Orientation {
    /// Both, in the order the Print dialog offers them.
    pub const ALL: [Orientation; 2] = [Orientation::Portrait, Orientation::Landscape];

    /// The name commands give it by: `portrait`, `landscape`.
    pub fn key(self) -> &'static str {
        match self {
            Orientation::Portrait => "portrait",
            Orientation::Landscape => "landscape",
        }
    }

    /// The orientation `text` names ([`Orientation::key`], any case, white space round it
    /// ignored).
    pub fn parse(text: &str) -> Option<Orientation> {
        let text = text.trim();
        Orientation::ALL.into_iter().find(|o| o.key().eq_ignore_ascii_case(text))
    }
}

/// The room left round the text of a page. The page number is in the middle of the bottom one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Margins {
    /// ¾ inch.
    #[default]
    Normal,
    /// ½ inch.
    Narrow,
    /// ¼ inch.
    Minimum,
}

impl Margins {
    /// Every margin, widest first, in the order the Print dialog offers them.
    pub const ALL: [Margins; 3] = [Margins::Normal, Margins::Narrow, Margins::Minimum];

    /// Each margin, in points.
    pub fn points(self) -> f32 {
        match self {
            Margins::Normal => 54.0,
            Margins::Narrow => 36.0,
            Margins::Minimum => 18.0,
        }
    }

    /// The name commands give it by: `normal`, `narrow`, `minimum`.
    pub fn key(self) -> &'static str {
        match self {
            Margins::Normal => "normal",
            Margins::Narrow => "narrow",
            Margins::Minimum => "minimum",
        }
    }

    /// The margins `text` names ([`Margins::key`], any case, white space round it ignored).
    pub fn parse(text: &str) -> Option<Margins> {
        let text = text.trim();
        Margins::ALL.into_iter().find(|m| m.key().eq_ignore_ascii_case(text))
    }
}

/// One thing to print: a message, with its header lines.
#[derive(Clone, Debug, Default)]
pub struct Doc {
    /// The heading over it: a message's subject.
    pub title: String,
    /// Label and value lines under the heading (From, Sent, To, Cc, Attachments), in their order.
    pub fields: Vec<(String, String)>,
    /// The body.
    pub blocks: Vec<Block>,
    /// The pictures attached to the message, by the `src` of each picture block that shows one
    /// (`cid:…` as the body writes it, trimmed). Every spelling of one attachment's address
    /// holds the same bytes, which are decoded once.
    pub pictures: HashMap<String, Arc<Vec<u8>>>,
}

/// How the pages look.
#[derive(Clone, Debug)]
pub struct Options {
    pub paper: Paper,
    /// The room round each page's text.
    pub margins: Margins,
    /// The document's title in its properties.
    pub title: String,
    /// The line at the foot of each page, with `{n}` for its number and `{m}` for the count;
    /// empty for none.
    pub page_label: String,
}

impl Default for Options {
    fn default() -> Options {
        Options { paper: Paper::A4, margins: Margins::Normal, title: String::new(), page_label: "{n} / {m}".into() }
    }
}

/// Why no PDF came out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The regular face can't be read.
    Font,
    /// There is nothing to print.
    Empty,
    /// The paper is too small for its margins and a line of text (or not a size at all).
    Paper,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Font => f.write_str("the font to print in can't be read"),
            Error::Empty => f.write_str("there is nothing to print"),
            Error::Paper => f.write_str("the paper is too small to print on"),
        }
    }
}

impl std::error::Error for Error {}

/// `docs` laid out on pages, each starting on a page of its own, as a PDF, with how many pages
/// it has, and whether it stops at [`MAX_PAGES`] with something left out. They are laid out
/// once; what is past [`MAX_PAGES`] is never laid out, but a table that starts within them is
/// measured whole to size its columns (its cells, columns and nesting are capped, as are the
/// pictures, which are decoded once each).
pub fn pdf(docs: &[Doc], fonts: &Fonts, options: &Options) -> Result<(Vec<u8>, usize, bool), Error> {
    if docs.is_empty() {
        return Err(Error::Empty);
    }
    if !layout::fits(options.paper, options.margins.points()) {
        return Err(Error::Paper);
    }
    let mut faces = font::FaceSet::new(fonts).ok_or(Error::Font)?;
    let mut pictures = picture::Pictures::default();
    let (pages, cut) = layout::pages_cut(docs, &mut faces, &mut pictures, options);
    let count = pages.len();
    Ok((pdf::write(&pages, &mut faces, &pictures, options)?, count, cut))
}

/// The text of each page of `docs` as it is laid out, line by line: what [`pdf`] puts on paper,
/// without the paper. For tests and for agents that want to check a print.
pub fn page_text(docs: &[Doc], fonts: &Fonts, options: &Options) -> Result<Vec<String>, Error> {
    if docs.is_empty() {
        return Err(Error::Empty);
    }
    if !layout::fits(options.paper, options.margins.points()) {
        return Err(Error::Paper);
    }
    let mut faces = font::FaceSet::new(fonts).ok_or(Error::Font)?;
    let mut pictures = picture::Pictures::default();
    let pages = layout::pages(docs, &mut faces, &mut pictures, options);
    Ok(pages.iter().map(layout::Page::text).collect())
}

#[cfg(test)]
mod paper_tests;
#[cfg(test)]
mod tests;
