// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The line that the disk of the mailbox is nearly full (#2571).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use egui_kittest::kittest::Queryable as _;
use mailcraft_engine::io::{BackgroundSave, SaveReport};

use crate::people_view::testing::{self, Window};

/// A saver whose disk has as many bytes free as the test says; 0 is enough of them.
struct Disk(Arc<AtomicU64>, PathBuf);

impl BackgroundSave for Disk {
    fn follow(&self, _: &Path) {}
    fn submit(&self, _: &Path, _: &mailcraft_model::Mailbox, _: u64) {}
    fn reports(&self) -> Vec<SaveReport> {
        Vec::new()
    }
    fn low_space(&self, path: &Path) -> Option<u64> {
        Some(self.0.load(Ordering::Relaxed)).filter(|free| *free > 0 && path == self.1)
    }
    fn flush(&self) {}
}

fn said(w: &Window, what: &str) -> bool {
    w.query_by_label_contains(what).is_some()
}

#[test]
fn a_nearly_full_disk_is_told_until_it_has_room_and_can_be_put_away() {
    let mut w = testing::window("view.mail");
    // (The reminders have a Dismiss of their own.)
    w.state_mut().execute("ui.dismissReminder", serde_json::json!({"all": true})).unwrap();
    let free = Arc::new(AtomicU64::new(0));
    let path = PathBuf::from("mailbox.mailcraft");
    w.state_mut().services.saver = Some(Box::new(Disk(free.clone(), path.clone())));
    w.state_mut().session.path = Some(path);
    w.run_steps(2);
    assert!(!said(&w, "nearly full"));

    free.store(90 << 20, Ordering::Relaxed);
    w.run_steps(2);
    assert!(said(&w, "nearly full: 90.0 MB free"));
    // In every part of the program, not beside the mail alone.
    w.state_mut().execute("view.calendar", serde_json::json!({})).unwrap();
    w.run_steps(2);
    assert!(said(&w, "nearly full"));

    // Put away, it stays away while the disk is short of room, and is told anew the next time.
    w.get_by_label("Dismiss").click();
    w.run_steps(2);
    free.store(80 << 20, Ordering::Relaxed);
    w.run_steps(2);
    assert!(!said(&w, "nearly full"));
    free.store(0, Ordering::Relaxed);
    w.run_steps(2);
    free.store(70 << 20, Ordering::Relaxed);
    w.run_steps(2);
    assert!(said(&w, "nearly full"));

    // Also when it had room for a while behind File.
    w.get_by_label("Dismiss").click();
    w.run_steps(2);
    for (file, bytes) in [(true, 0), (true, 60 << 20), (false, 60 << 20)] {
        w.state_mut().execute("ui.backstage", serde_json::json!({"value": file})).unwrap();
        free.store(bytes, Ordering::Relaxed);
        w.run_steps(2);
    }
    assert!(said(&w, "nearly full: 60.0 MB free"));
}
