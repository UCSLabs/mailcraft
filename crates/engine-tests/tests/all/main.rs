// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The engine's tests that go by what it offers other crates, as one program: each file here is a
//! module of it, so the engine is linked once, not once a file.
//!
//! They run beside each other in one process under `cargo test`: a folder and the like are each
//! test's own. One that changes something of the whole process, as `before_relative.rs` does its
//! working folder, is a program of its own beside this folder.

mod calendar_batch_agent;
mod calendar_batch_binding_tests;
mod calendar_batch_edge_tests;
mod calendar_batch_files_tests;
mod calendar_batch_followup_tests;
mod calendar_batch_review_tests;
mod calendar_batch_tests;
mod calendar_list_calendars_tests;
mod calendar_paste_placement_tests;
mod calendar_selected_paste;
mod calendar_selection_contract;
mod calendar_selection_lifecycle;
mod cid_listing;
mod cleartext_signature_block;
mod draft_elsewhere;
mod files_mark;
mod forwarded_logo_mime;
mod large_save_as;
mod mailbox_element_budget;
mod stale_fetch;
mod uidvalidity_rebind;

/// A file nobody names above would never be run, and nothing would say so.
#[test]
fn every_file_here_is_part_of_the_program() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/all");
    let named = std::fs::read_to_string(folder.join("main.rs")).unwrap();
    for entry in std::fs::read_dir(folder).unwrap() {
        let file = entry.unwrap().file_name().into_string().unwrap();
        let Some(name) = file.strip_suffix(".rs").filter(|name| *name != "main") else { continue };
        assert!(named.lines().any(|line| line == format!("mod {name};")), "{file} is not named in main.rs");
    }
}
