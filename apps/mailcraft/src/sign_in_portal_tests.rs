// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A stand-in for the desktop's portal and a temporary folder for its list: no test asks the real
//! one for anything.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use mailcraft_ui_egui::sign_in_start::{Host, SignInStart};

use super::{Portal, PortalStart, folder};

/// Writes the entry as the portal does, unless the owner doesn't allow it.
#[derive(Clone)]
struct Fake {
    list: PathBuf,
    allowed: bool,
    asked: Rc<RefCell<Vec<bool>>>,
}

impl Portal for Fake {
    fn autostart(&self, on: bool) -> Result<bool, String> {
        self.asked.borrow_mut().push(on);
        let entry = entry(&self.list);
        if on && self.allowed {
            std::fs::create_dir_all(&self.list).unwrap();
            let exec = format!("flatpak run --command=mailcraft {} --background", crate::APP_ID);
            std::fs::write(entry, format!("[Desktop Entry]\nType=Application\nName=MailCraft\nExec={exec}\n")).unwrap();
            return Ok(true);
        }
        let _ = std::fs::remove_file(entry);
        Ok(false)
    }
}

fn entry(list: &Path) -> PathBuf {
    list.join(format!("{}.desktop", crate::APP_ID))
}

/// The host over the list `seen` from the sandbox, with the portal writing to `list`.
fn start(list: &Path, seen: &Path, allowed: bool) -> (PortalStart<Fake>, Rc<RefCell<Vec<bool>>>) {
    let fake = Fake { list: list.to_path_buf(), allowed, asked: Rc::default() };
    let asked = fake.asked.clone();
    (PortalStart::new(fake, seen.to_path_buf()), asked)
}

#[test]
fn the_portal_adds_and_removes_the_entry() {
    let dir = tempfile::tempdir().unwrap();
    let (host, asked) = start(dir.path(), dir.path(), true);
    assert_eq!(host.read(), Ok(SignInStart::Off));
    assert!(asked.borrow().is_empty(), "reading asks the desktop for nothing");
    assert_eq!(host.set(true), Ok(SignInStart::On));
    assert_eq!(host.read(), Ok(SignInStart::On));
    assert_eq!(host.set(false), Ok(SignInStart::Off));
    assert_eq!(host.read(), Ok(SignInStart::Off));
    assert_eq!(*asked.borrow(), [true, false]);
}

#[test]
fn an_entry_turned_off_in_the_desktop_is_never_asked_for_again() {
    for off in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
        let dir = tempfile::tempdir().unwrap();
        let (host, asked) = start(dir.path(), dir.path(), true);
        let written = format!("[Desktop Entry]\nType=Application\n{off}\n");
        std::fs::write(entry(dir.path()), &written).unwrap();
        assert_eq!(host.read(), Ok(SignInStart::TurnedOffBySystem));
        assert_eq!(host.set(true), Ok(SignInStart::TurnedOffBySystem));
        assert!(asked.borrow().is_empty());
        assert_eq!(std::fs::read_to_string(entry(dir.path())).unwrap(), written);
        assert_eq!(host.set(false), Ok(SignInStart::Off), "taking it out is always possible");
        assert_eq!(host.read(), Ok(SignInStart::Off));
    }
}

#[test]
fn a_desktop_that_refuses_is_an_error_and_leaves_the_option_off() {
    let dir = tempfile::tempdir().unwrap();
    let (host, _) = start(dir.path(), dir.path(), false);
    assert!(host.set(true).is_err());
    assert_eq!(host.read(), Ok(SignInStart::Off));
}

#[test]
fn until_the_next_start_the_answer_counts_when_the_list_is_out_of_sight() {
    let dir = tempfile::tempdir().unwrap();
    let (host, _) = start(&dir.path().join("host"), &dir.path().join("sandbox"), true);
    assert_eq!(host.read(), Ok(SignInStart::Off));
    assert_eq!(host.set(true), Ok(SignInStart::On));
    assert_eq!(host.read(), Ok(SignInStart::On));
    assert_eq!(host.set(false), Ok(SignInStart::Off));
    assert_eq!(host.read(), Ok(SignInStart::Off));
}

#[test]
fn an_entry_that_cant_be_read_is_not_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let (host, asked) = start(dir.path(), dir.path(), true);
    std::fs::write(entry(dir.path()), [0xff, 0xfe]).unwrap();
    assert!(host.read().is_err());
    assert!(host.set(true).is_err());
    assert!(asked.borrow().is_empty());
}

#[test]
fn the_list_is_the_owners_and_not_the_sandboxs() {
    let root = std::env::temp_dir();
    let (host, home) = (root.join("settings"), root.join("home"));
    assert_eq!(folder(Some(host.clone()), Some(home.clone())), Some(host.join("autostart")));
    assert_eq!(folder(None, Some(home.clone())), Some(home.join(".config").join("autostart")));
    assert_eq!(folder(None, None), None);
}

#[cfg(target_os = "linux")]
#[test]
fn the_answer_is_listened_for_where_the_portal_gives_it() {
    assert_eq!(super::bus::request_path(":1.42", "mailcraft_7_0"), "/org/freedesktop/portal/desktop/request/1_42/mailcraft_7_0");
}
