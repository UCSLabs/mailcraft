// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! PDF attachment text for the word index (#2166, stage 2): `pdfcraft-cli text` in a process
//! of its own, on the attachment's bytes in a private directory, under a deadline that ends
//! the child. Nothing of the mailbox's path or the owner's environment is handed to it.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mailcraft_engine::attext::{MAX_INPUT, PdfText};
use mailcraft_ui_egui::attachment_preview::Error;

use crate::attachment_render::{executable, read_bounded, run_helper};

/// Longest one PDF's helper may run before it is killed (a huge or hostile PDF ends here).
const DEADLINE: Duration = Duration::from_secs(15);
/// Most bytes of text one helper may write (`attext` keeps at most 200,000 characters of it).
const MAX_OUT_BYTES: u64 = 2 * 1024 * 1024;

/// The PDF reader of the index, when a `pdfcraft-cli` is installed or named in
/// `MAILCRAFT_PDFCRAFT_CLI`; `None` leaves PDFs indexed by their names alone.
pub(crate) fn service() -> Option<Arc<dyn PdfText>> {
    let program = executable("MAILCRAFT_PDFCRAFT_CLI", "PdfCraft", "pdfcraft-cli");
    if let Some(program) = &program {
        log::info!("search: PDF attachment text through {}", program.display());
    }
    Some(Arc::new(CliPdf { program: program? }))
}

struct CliPdf {
    program: PathBuf,
}

impl PdfText for CliPdf {
    fn extract(&self, data: &[u8], stop: &dyn Fn() -> bool) -> Option<String> {
        match extract(&self.program, data, DEADLINE, stop) {
            Ok(text) => text,
            Err(why) => {
                log::debug!("search: no text read from a PDF attachment: {why:?}");
                None
            }
        }
    }
}

/// The text `pdfcraft-cli text` prints for `data`, written to a file in the private directory
/// rather than a pipe so a chatty child never blocks on a full pipe buffer.
fn extract(program: &Path, data: &[u8], within: Duration, stop: &dyn Fn() -> bool) -> Result<Option<String>, Error> {
    if data.is_empty() || data.len() > MAX_INPUT || stop() {
        return Ok(None);
    }
    let deadline = Instant::now() + within;
    let dir = tempfile::Builder::new().prefix("mailcraft-pdftext-").tempdir().map_err(|_| Error::Failed)?;
    let input = dir.path().join("attachment.pdf");
    mailcraft_engine::mark::write_new_from_mail(&input, data).map_err(|_| Error::Failed)?;
    let (file, output) = tempfile::NamedTempFile::new_in(dir.path()).map_err(|_| Error::Failed)?.into_parts();
    run_helper(program, dir.path(), &["text".into(), "attachment.pdf".into()], &output, MAX_OUT_BYTES, Stdio::from(file), deadline, stop)?;
    let bytes = read_bounded(&output, MAX_OUT_BYTES)?;
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

#[cfg(test)]
#[path = "pdf_text_tests.rs"]
mod tests;
