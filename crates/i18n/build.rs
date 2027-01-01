// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Compiles in every catalogue in `po/` (`fr.po`, …): a language is offered once its file is
//! there. `messages.pot` (the template) is not a catalogue. And beside them, on its own, what each
//! catalogue calls the standard folders, so that a folder is known by its name in any language
//! without reading every catalogue while the program runs.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;

// (The crate's own reader; only a part of it is used here.)
#[allow(dead_code)]
#[path = "src/po.rs"]
mod po;

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("po");
    println!("cargo:rerun-if-changed={}", dir.display());
    println!("cargo:rerun-if-changed=src/po.rs");
    let mut files: Vec<(String, String)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("po") {
                continue;
            }
            let Some(code) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            // A language code: letters, digits, `_` and `-` only.
            if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                println!("cargo:warning={} is not named by a language code; left out", path.display());
                continue;
            }
            println!("cargo:rerun-if-changed={}", path.display());
            files.push((code.to_string(), path.display().to_string()));
        }
    }
    files.sort();
    let mut out =
        String::from("/// The catalogues compiled in: language code, text of its `.po` file.\npub(crate) static FILES: &[(&str, &str)] = &[\n");
    for (code, path) in &files {
        let _ = writeln!(out, "    ({code:?}, include_str!({path:?})),");
    }
    out.push_str("];\n");
    let mut folders: BTreeSet<(String, String)> = BTreeSet::new();
    for (_, path) in &files {
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        for entry in po::parse(&text).entries {
            if entry.context.as_deref() == Some("folder") && !entry.obsolete && entry.translated() {
                folders.extend(entry.strs.into_iter().map(|name| (entry.id.clone(), name)));
            }
        }
    }
    out.push_str("/// Each standard folder's English name with what a catalogue calls it.\npub(crate) static FOLDERS: &[(&str, &str)] = &[\n");
    for (english, name) in &folders {
        let _ = writeln!(out, "    ({english:?}, {name:?}),");
    }
    out.push_str("];\n");
    let Some(target) = std::env::var_os("OUT_DIR") else {
        println!("cargo:warning=OUT_DIR is not set");
        return;
    };
    if let Err(e) = std::fs::write(Path::new(&target).join("catalogues.rs"), out) {
        println!("cargo:warning=could not write the list of catalogues: {e}");
    }
}
