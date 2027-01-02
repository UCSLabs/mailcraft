// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The folders a mailbox's documents are in are its own: what leads to one, and what is made. (What is
//! removed, written and read there, its contacts too: `crates/engine/src/dav_raw_tests.rs`.)

use super::*;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("mc-davraw-own-{name}-{}", std::process::id()));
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

#[cfg(unix)]
fn link(target: &Path, at: &Path) {
    std::os::unix::fs::symlink(target, at).unwrap();
}

/// A junction, which needs no privilege to make: one that can't be made fails the test, so that a
/// test of links never passes without one.
#[cfg(windows)]
fn link(target: &Path, at: &Path) {
    let out = std::process::Command::new("cmd").arg("/C").arg("mklink").arg("/J").arg(at).arg(target).output().unwrap();
    assert!(out.status.success(), "mklink /J {}: {}", at.display(), String::from_utf8_lossy(&out.stderr));
}

#[test]
fn only_folders_of_its_own_lead_to_a_document() {
    let scratch = Scratch::new("own-folders");
    let root = scratch.0.join("m.dav");
    let account = root.join("2");
    std::fs::create_dir_all(&account).unwrap();
    std::fs::write(account.join("doc"), "x").unwrap();
    std::fs::write(scratch.0.join("doc"), "x").unwrap();
    std::fs::write(root.join("doc"), "x").unwrap();
    let in_own_folders = |root: &Path, file: &Path| matches!(crate::store::kind_within(root, file), Ok(Some(kind)) if kind.is_file());
    assert!(in_own_folders(&root, &account.join("doc")));
    assert!(!in_own_folders(&root, &scratch.0.join("doc")), "not below it");
    assert!(!in_own_folders(&root, &root), "nothing below it");
    assert!(!in_own_folders(&root, &account.join("..").join("doc")), "a step back up");
    assert!(!in_own_folders(&root, &account.join("..")), "a step back up at the end");
    assert!(!in_own_folders(&root, &root.join("3").join("doc")), "a folder that isn't there");
    let elsewhere = scratch.0.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("doc"), "x").unwrap();
    link(&elsewhere, &root.join("4"));
    assert!(!in_own_folders(&root, &root.join("4").join("doc")));
    let linked = scratch.0.join("linked.dav");
    link(&root, &linked);
    assert!(!in_own_folders(&linked, &linked.join("2").join("doc")));
}

/// A folder made meanwhile by another is as good as one made here; a file or a link by that name
/// is not.
#[test]
fn a_folder_is_made_or_found_but_never_taken_for_a_link() {
    let scratch = Scratch::new("make");
    let made = scratch.0.join("made");
    let make_dir = |dir: &Path| make_within(dir, dir).is_ok();
    assert!(make_dir(&made) && made.is_dir());
    assert!(make_dir(&made), "already there, a real folder");
    std::fs::write(scratch.0.join("file"), "x").unwrap();
    assert!(!make_dir(&scratch.0.join("file")));
    link(&made, &scratch.0.join("linked"));
    assert!(!make_dir(&scratch.0.join("linked")));
}
