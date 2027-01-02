// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Copies and reports MailCraft leaves beside a mailbox file, known again by their names: the copy
//! kept before an account switches to Microsoft Graph, and what an import of a .pst file says.

/// The copies `backup_path` named beside the mailbox file at `path`; one a cloud drive put away, by
/// its stand-in.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn backups_of(path: &std::path::Path) -> Vec<std::path::PathBuf> {
    called_as_backups(path, |name| Some(crate::store::stood_in(name).unwrap_or(name)))
}

/// What is beside such copies, there or gone, whose name goes on from theirs with one of `ends` (the
/// content folder of one that was opened).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn parts_of_backups(path: &std::path::Path, ends: &[&str]) -> Vec<std::path::PathBuf> {
    called_as_backups(path, |name| ends.iter().find_map(|end| name.strip_suffix(end)))
}

/// What was written of such copies and never finished (MailCraft was closed, or stopped, meanwhile):
/// the temporary files that go by their names.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn unfinished_backups(path: &std::path::Path) -> Vec<std::path::PathBuf> {
    called_as_backups(path, |name| {
        let (backup, _) = name.strip_suffix(".tmp")?.rsplit_once('.')?;
        crate::store::is_temp_of(name, backup).then_some(backup)
    })
}

/// The entries beside the mailbox file at `path` whose names, by what `of` makes of them, are those
/// of its backups.
#[cfg(not(target_arch = "wasm32"))]
fn called_as_backups(path: &std::path::Path, of: impl for<'a> Fn(&'a str) -> Option<&'a str>) -> Vec<std::path::PathBuf> {
    let (Some(stem), Some(dir)) = (path.file_stem().and_then(|s| s.to_str()), path.parent()) else { return Vec::new() };
    let listed = if dir.as_os_str().is_empty() { std::path::Path::new(".") } else { dir };
    let start = format!("{stem} (backup ");
    let end = format!(").{}", path.extension().and_then(|e| e.to_str()).unwrap_or(crate::io::MAILBOX_EXT));
    // `2026-10-16`, or `2026-10-16, 2`.
    let dated = |middle: &str| {
        let (date, n) = middle.split_once(", ").unwrap_or((middle, "2"));
        date.len() == 10 && date.bytes().all(|b| b.is_ascii_digit() || b == b'-') && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
    };
    let ours = |name: &str| of(name).and_then(|name| name.strip_prefix(&start)?.strip_suffix(&end)).is_some_and(dated);
    std::fs::read_dir(listed)
        .into_iter()
        .flatten()
        .flatten()
        .take(100_000)
        .filter(|e| e.file_name().to_str().is_some_and(ours))
        .map(|e| dir.join(e.file_name()))
        .collect()
}

/// How every report begins, by which one is known again ([`reports_beside`]).
pub const BEGINS: &str = "MailCraft: import of the .pst file ";

/// How the last line of a report begins, which says whose it is: the mailbox file's name follows.
#[cfg(not(target_arch = "wasm32"))]
pub const MAILBOX: &str = "Mailbox file: ";

/// What [`reports_beside`] found.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub(crate) struct Reports {
    /// This mailbox's; and any that a cloud drive put away, by its stand-in: whose it is can't be seen.
    pub(crate) ours: Vec<std::path::PathBuf>,
    /// Those that may be another mailbox's, or this one's by a name it had before.
    pub(crate) unsure: Vec<std::path::PathBuf>,
}

/// The reports `write_report` left beside the mailbox file `file`: called as it calls them, and
/// beginning as it begins them. With another mailbox in the folder, one that doesn't say whose it is
/// (those of released versions don't) may be the other's. One that names another mailbox is that
/// one's while it is there; with none of that name, either may have been renamed since.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn reports_beside(file: &std::path::Path) -> Reports {
    use std::io::{Read as _, Seek as _};
    let parent = file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    let begins = |path: &std::path::Path| {
        let mut head = [0u8; BEGINS.len()];
        crate::io::regular_file(path).is_ok_and(|mut f| f.read_exact(&mut head).is_ok()) && head == *BEGINS.as_bytes()
    };
    let named = |name: &str| name.contains(" import report ") && name.ends_with(".txt");
    // (Whether it is this mailbox's; `None` where it doesn't say, or names one that isn't there.)
    let its_own = |path: &std::path::Path| -> Option<bool> {
        let mut end = Vec::new();
        let read = crate::io::regular_file(path).ok().and_then(|mut f| {
            let len = f.metadata().ok()?.len();
            f.seek(std::io::SeekFrom::Start(len.saturating_sub(4096))).ok()?;
            f.take(4096).read_to_end(&mut end).ok()
        });
        let end = String::from_utf8_lossy(&end);
        read?;
        let name = end.lines().last().and_then(|l| l.strip_prefix(MAILBOX))?;
        if file.file_name().is_some_and(|f| f == name) {
            return Some(true);
        }
        // (A name alone: the report may say anything.)
        let there = std::path::Path::new(name).file_name().is_some_and(|f| f == name)
            && [name.to_string(), format!(".{name}.icloud")].iter().any(|n| std::fs::symlink_metadata(parent.join(n)).is_ok());
        there.then_some(false)
    };
    let backups = backups_of(file);
    let is_other = |name: &std::ffi::OsStr| {
        std::path::Path::new(name).extension().is_some_and(|x| x == crate::io::MAILBOX_EXT)
            && file.file_name() != Some(name)
            && !backups.iter().any(|b| b.file_name() == Some(name))
    };
    let mut others = false;
    let mut found = Vec::new();
    let mut out = Reports::default();
    for entry in std::fs::read_dir(parent).into_iter().flatten().flatten().take(100_000) {
        let name = entry.file_name();
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        others |= is_other(&name);
        if name.to_str().and_then(crate::store::stood_in).is_some_and(named) {
            out.ours.push(entry.path());
        } else if name.to_str().is_some_and(named) && begins(&entry.path()) {
            found.push(entry.path());
        }
    }
    for path in found {
        match its_own(&path) {
            _ if !others => out.ours.push(path),
            Some(true) => out.ours.push(path),
            Some(false) => {}
            None => out.unsure.push(path),
        }
    }
    out
}
