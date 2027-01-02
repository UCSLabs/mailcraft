// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The engine's tests that go by what it offers other crates, as one program: each file here is a
//! module of it, so the engine is linked once, not once a file.
//!
//! They run beside each other in one process under `cargo test`: a folder and the like are each
//! test's own. One that changes something of the whole process, as `before_relative.rs` does its
//! working folder, is a program of its own beside this folder.

#![recursion_limit = "256"]

mod agent_known_correspondents;
mod agent_question_recipients;
#[cfg(unix)]
mod before_part_link;
mod calendar_batch_agent;
mod calendar_batch_binding_tests;
mod calendar_batch_edge_tests;
mod calendar_batch_files_tests;
mod calendar_batch_followup_tests;
mod calendar_batch_review_tests;
mod calendar_batch_tests;
mod calendar_copy_edit_onto_server_tests;
mod calendar_list_calendars_tests;
mod calendar_paste_placement_tests;
mod calendar_selected_paste;
mod calendar_selection_contract;
mod calendar_selection_lifecycle;
mod cid_listing;
mod cleartext_signature_block;
mod deleting_sites;
mod draft_elsewhere;
mod files_mark;
mod forwarded_logo_mime;
mod large_save_as;
mod mailbox_element_budget;
mod others_read_gate;
mod signature_shown_binding;
mod stale_fetch;
mod uidvalidity_rebind;
mod where_it_ends_up;

/// A file nobody names above, or in the file that its folder is called after, would never be run, and
/// nothing would say so.
#[test]
fn every_file_here_is_part_of_the_program() {
    let all = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/all");
    let mut folders = vec![(all.clone(), all.join("main.rs"))];
    while let Some((folder, naming)) = folders.pop() {
        let named = std::fs::read_to_string(&naming).unwrap_or_else(|e| panic!("{}: {e}", naming.display()));
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push((path.clone(), path.with_extension("rs")));
            } else if path != naming && path.extension().is_some_and(|x| x == "rs") {
                let line = format!("mod {};", path.file_stem().unwrap().to_string_lossy());
                assert!(named.lines().any(|l| l == line), "{} is not named in {}", path.display(), naming.display());
            }
        }
    }
}
