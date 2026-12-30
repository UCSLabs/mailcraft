// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The command line's tests against its fake servers and of the program itself, as one program:
//! each file here is a module of it, so the engine and the servers are linked once, not once a file.
//!
//! They run beside each other in one process under `cargo test`: a folder, a mailbox's address (what
//! a mailbox may ask of Microsoft at once is counted for the process) and the like are each test's own.
#![cfg(not(target_arch = "wasm32"))]

mod account_remove;
#[cfg(unix)]
mod closed_stdout;
mod content_folder_gone;
mod convert_repeats;
mod copy_with_missing;
mod dav_calendars;
mod dav_contacts;
mod draft_elsewhere;
mod encrypted_mailbox;
mod folders_a_lost_run_made;
mod folders_gone_on_server;
mod graph_changes;
mod graph_charsets;
mod graph_drafts;
mod graph_folders;
mod graph_keep_offline;
mod graph_listing_short;
mod graph_rig;
mod graph_sending;
mod graph_shared;
mod graph_shared_moves;
mod graph_switch;
mod graph_undo;
mod grouping_folder_for_a_view_stays_a_holder;
mod imap_categories;
mod imap_charsets;
mod imap_duplicates;
mod imap_sent_copy;
mod imap_unmarked_drafts;
mod imap_unsendable;
mod import_folder_tree_incomplete;
mod import_pst;
mod jmap_calendars;
mod jmap_contacts;
mod jmap_loopback;
mod jmap_mail;
mod mcp_lock;
mod moves_between_accounts;
mod refused_delete;
mod saves_take_the_lock;
mod scripted_draft;
mod stale_fetch;
mod two_way;
mod uidvalidity_rebind;
mod view_mark_on_followed_folder;

/// A file nobody names above would never be run, and nothing would say so.
#[test]
fn every_file_here_is_part_of_the_program() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/all");
    let named = std::fs::read_to_string(here.join("main.rs")).unwrap();
    for entry in std::fs::read_dir(here).unwrap().flatten() {
        let file = entry.file_name().into_string().unwrap();
        let name = file.trim_end_matches(".rs");
        assert!(name == "main" || named.lines().any(|line| line == format!("mod {name};")), "{file} is not named in main.rs");
    }
}
