// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A copy of a mailbox that is without a file of it says so on the error stream, whichever way the
//! command line writes it; a whole one says nothing of the kind. Every address is invented.
#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::process::Command;

use mailcraft_engine::Session;
use mailcraft_model::{Attachment, Mailbox, Message};
use serde_json::json;

/// A folder of this test's own in the system's temporary folder, removed afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        let dir = std::env::temp_dir().join(format!("mailcraft-cli-copy-with-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What `mailcraft-cli args` says on its error stream; it must succeed.
fn says(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mailcraft-cli")).args(args).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{args:?}: {said}");
    said
}

fn remove_files(dir: &Path) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.file_type().unwrap().is_dir() {
            remove_files(&e.path());
        } else {
            std::fs::remove_file(e.path()).unwrap();
        }
    }
}

#[test]
fn a_copy_without_a_file_says_so_on_the_error_stream() {
    let dir = Scratch::new();
    let name = |n: &str| dir.0.join(n).to_string_lossy().into_owned();
    let (home, copy) = (name("home.mailcraft"), name("copy.mailcraft"));
    let mut mb = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    let mut m = Message { folder: mb.inbox().unwrap(), subject: "Plans".into(), ..Default::default() };
    m.attachments.push(Attachment::new("plans.bin", "application/octet-stream", vec![7; 100_000]));
    mb.add_message(m).unwrap();
    Session::new(mb).run("file.save", &json!({"path": home})).unwrap();

    let not_whole = "the copy is not complete: 1 file of the mailbox couldn't be read";
    assert!(!says(&["export", &home, &copy]).contains("not complete"));
    remove_files(&dir.0.join("home.mailcraft.blobs"));
    assert!(says(&["export", &home, &copy]).contains(not_whole));
    assert!(says(&["convert", &home, &copy]).contains(not_whole));
    assert!(says(&["run", "--file", &home, "--save", &copy]).contains(not_whole));
    let cmd = format!("file.saveAs={}", json!({"path": copy}));
    assert!(says(&["run", "--file", &home, "--cmd", &cmd]).contains(not_whole));
}
