// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Numbers and Latin words that read from the left inside text written from the right (#2909).
//!
//! egui 0.37 shapes each run of text in one font in the direction of its first letter, so in an
//! Arabic or Hebrew run a number or a Latin word comes out mirrored: 2026 as 6202, `2,800` as
//! `008,2`, a name `كشف 2026.pdf` as `fdp.6202 كشف`. Until the toolkit orders the runs of a line
//! itself (emilk/egui#8822, `mailcraft_html::ltr_runs`), such a part is handed to it already
//! turned round (and its brackets swapped, which the shaper swaps back), so that the shaper's
//! turn puts it the right way again. Which parts come out mirrored depends on the fonts (one that
//! has both the Arabic letters and the digits shapes them in one run; with a font for each, the
//! digits are a run of their own and come out right), so each section is laid out alone to see
//! (egui shapes it on its own): only a part that the toolkit drew mirrored is turned. When the toolkit gets it right itself, none is.
//!
//! What is copied is the text as it was written: [`job`] gives it back beside the job it lays out,
//! with where each character handed to egui comes from ([`Written`]).

use std::ops::Range;
use std::sync::Arc;

use egui::epaint::text::FontsView;
use egui::text::{LayoutJob, LayoutSection, TextWrapping};

/// The text as it was written, beside the one handed to egui with some of its parts turned round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    text: Arc<str>,
    /// For each character handed to egui, the one of `text` it is (by their order in each).
    from: Arc<[u32]>,
}

impl Written {
    /// The text as it was written.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What characters `part` of the text handed to egui (by their order) are as written, in the
    /// order they were written: a copy of a selection gives this. A part of a number that was
    /// turned round is the same digits as are highlighted.
    pub fn part(&self, part: Range<usize>) -> String {
        let Some(from) = self.from.get(part.start.min(self.from.len())..part.end.min(self.from.len())) else { return String::new() };
        let mut at: Vec<u32> = from.to_vec();
        at.sort_unstable();
        let mut wanted = at.into_iter().peekable();
        let mut out = String::new();
        for (n, c) in self.text.chars().enumerate() {
            let Some(&next) = wanted.peek() else { break };
            if next as usize == n {
                out.push(c);
                wanted.next();
            }
        }
        out
    }
}

impl Written {
    /// Where `ranges` of the text as written (by characters, in order) are in the text handed to
    /// egui: the same, but for a part turned round, which is where it is drawn.
    pub fn shown(&self, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
        let mut at_shown = vec![0usize; self.from.len()];
        for (shown, &written) in self.from.iter().enumerate() {
            if let Some(slot) = at_shown.get_mut(written as usize) {
                *slot = shown;
            }
        }
        let mut out: Vec<Range<usize>> = Vec::new();
        for range in ranges {
            let mut shown: Vec<usize> = at_shown.get(range.start.min(at_shown.len())..range.end.min(at_shown.len())).unwrap_or_default().to_vec();
            shown.sort_unstable();
            for n in shown {
                match out.last_mut() {
                    Some(last) if last.end == n => last.end = n + 1,
                    _ => out.push(n..n + 1),
                }
            }
        }
        out.sort_by_key(|r| (r.start, r.end));
        out
    }

    /// The stretches of the text as written that `part` of the text handed to egui shows, in
    /// their written order: one, unless `part` cuts through a part that was turned round.
    pub fn stretches(&self, part: Range<usize>) -> Vec<Range<usize>> {
        let mut at: Vec<usize> =
            self.from.get(part.start.min(self.from.len())..part.end.min(self.from.len())).unwrap_or_default().iter().map(|&n| n as usize).collect();
        at.sort_unstable();
        let mut stretches: Vec<Range<usize>> = Vec::new();
        for n in at {
            match stretches.last_mut() {
                Some(last) if last.end == n => last.end = n + 1,
                _ => stretches.push(n..n + 1),
            }
        }
        stretches
    }
}

/// `job` as it is to be handed to egui, the numbers and Latin words egui would draw mirrored turned
/// round, and the text as it was written when that differs (for a copy).
pub fn job(fonts: &mut FontsView<'_>, job: LayoutJob) -> (LayoutJob, Option<Written>) {
    if !mailcraft_html::has_right_to_left(&job.text) {
        return (job, None);
    }
    let runs = mailcraft_html::ltr_runs(&job.text);
    if runs.is_empty() {
        return (job, None);
    }
    let mut turned: Vec<Range<usize>> = Vec::new();
    // egui shapes each section on its own, so a section is laid out alone to see how it is drawn,
    // and a number in one section is never taken for the same number in another.
    let mut section_rows: Option<(usize, Vec<String>)> = None;
    for run in runs {
        // A run is shaped in pieces where it crosses from one section to the next.
        let first_section = job.sections.partition_point(|s| s.byte_range.end.0 <= run.start);
        for (n, section) in job.sections.iter().enumerate().skip(first_section).take_while(|(_, s)| s.byte_range.start.0 < run.end) {
            let range = section.byte_range.start.0..section.byte_range.end.0;
            let (from, to) = (run.start.max(range.start), run.end.min(range.end));
            let (Some(piece), Some(before)) = (job.text.get(from..to), job.text.get(range.start..from)) else { continue };
            if section_rows.as_ref().is_none_or(|(at, _)| *at != n) {
                section_rows = Some((n, drawn_rows(fonts, &job, section)));
            }
            let Some((_, rows)) = &section_rows else { continue };
            // The row the piece is drawn on: one for each line break before it in its section.
            let line = if job.break_on_newline { before.matches('\n').count() } else { 0 };
            let Some(row) = rows.get(line) else { continue };
            // Mirrored: the row has it the other way round and nowhere as written. When it has
            // both (`12` and `21` in one line, each drawn as the other), the shaper went by the
            // line's first letter, as it does in a line in one font: from the right, all of it.
            let written: String = piece.chars().filter(|&c| !is_mark(c)).collect();
            let backwards: String = written.chars().rev().collect();
            if backwards == written || !stands_in(row, &backwards) {
                continue;
            }
            if stands_in(row, &written) {
                let line_start = before.rfind('\n').map_or(range.start, |at| range.start + at + 1);
                let line_text = job.text.get(line_start..range.end).unwrap_or_default();
                let line_text = line_text.split('\n').next().unwrap_or_default();
                let mut utf8 = [0u8; 4];
                let from_the_right =
                    line_text.chars().find(|c| c.is_alphabetic()).is_some_and(|c| mailcraft_html::has_right_to_left(c.encode_utf8(&mut utf8)));
                if !from_the_right {
                    continue;
                }
            }
            turned.push(from..to);
        }
    }
    if turned.is_empty() {
        return (job, None);
    }
    // The text handed over, and where each of its characters comes from in the text as written.
    let mut shown = String::with_capacity(job.text.len());
    let mut from: Vec<u32> = Vec::with_capacity(job.text.len());
    let mut chars = 0u32;
    let mut done = 0usize;
    for piece in &turned {
        for c in job.text.get(done..piece.start).unwrap_or_default().chars() {
            shown.push(c);
            from.push(chars);
            chars += 1;
        }
        let mut clusters: Vec<Vec<(u32, char)>> = Vec::new();
        for c in job.text.get(piece.clone()).unwrap_or_default().chars() {
            match clusters.last_mut() {
                Some(last) if is_mark(c) => last.push((chars, c)),
                _ => clusters.push(vec![(chars, mirrored(c))]),
            }
            chars += 1;
        }
        for (at, c) in clusters.into_iter().rev().flatten() {
            shown.push(c);
            from.push(at);
        }
        done = piece.end;
    }
    for c in job.text.get(done..).unwrap_or_default().chars() {
        shown.push(c);
        from.push(chars);
        chars += 1;
    }
    let written = Written { text: Arc::from(job.text.as_str()), from: Arc::from(from) };
    (LayoutJob { text: shown, ..job }, Some(written))
}

/// The rows `section` of `job` is drawn in when it is laid out alone with no wrapping (one for
/// each line), in the order the toolkit draws its glyphs. Glyphs that take no room are left out:
/// the marks over a letter (egui names each after its letter) and the empty glyphs egui adds
/// after a run shaped from the right (one for each character after the run's first, in written
/// order, which would read as the run the right way round).
fn drawn_rows(fonts: &mut FontsView<'_>, job: &LayoutJob, section: &LayoutSection) -> Vec<String> {
    let text = job.text.get(section.byte_range.start.0..section.byte_range.end.0).unwrap_or_default();
    let mut probe = LayoutJob::single_section(text.to_string(), section.format.clone());
    probe.wrap = TextWrapping::no_max_width();
    probe.break_on_newline = job.break_on_newline;
    let galley = fonts.layout_job(probe);
    let rows = galley.rows.iter().map(|row| row.row.glyphs.iter().filter(|g| g.advance_width > 0.0).map(|g| g.chr).collect());
    rows.collect()
}

/// [`job`] for a text in one font and colour: the text to hand to egui, and the text as written
/// when that differs.
pub fn text(fonts: &mut FontsView<'_>, text: &str, font: egui::FontId) -> (String, Option<Written>) {
    let format = egui::text::TextFormat { font_id: font, ..Default::default() };
    let (job, written) = job(fonts, LayoutJob::single_section(text.to_string(), format));
    (job.text, written)
}

/// Whether `piece` is drawn in `row` as a whole, not as the end of a longer number or word.
fn stands_in(row: &str, piece: &str) -> bool {
    row.match_indices(piece).any(|(at, _)| {
        let before = row.get(..at).and_then(|t| t.chars().next_back());
        let after = row.get(at + piece.len()..).and_then(|t| t.chars().next());
        !before.is_some_and(joins) && !after.is_some_and(joins)
    })
}

/// A digit or a letter that reads from the left: next to a number or a Latin word, it is part of it.
fn joins(c: char) -> bool {
    let mut utf8 = [0u8; 4];
    c.is_alphanumeric() && !mailcraft_html::has_right_to_left(c.encode_utf8(&mut utf8))
}

/// A combining mark: it goes with the letter before it.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE00}'..='\u{FE0F}' | '\u{FE20}'..='\u{FE2F}')
}

/// The other half of a bracket (Bidi_Mirroring_Glyph, for the pairs a Latin run has).
fn mirrored(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '\u{00AB}' => '\u{00BB}',
        '\u{00BB}' => '\u{00AB}',
        '\u{2039}' => '\u{203A}',
        '\u{203A}' => '\u{2039}',
        _ => c,
    }
}
