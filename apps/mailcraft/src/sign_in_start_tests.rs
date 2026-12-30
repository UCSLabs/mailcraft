// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The entry in the programs Windows starts at sign-in (#1373), on keys kept in memory: the real
//! registry is never touched.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use mailcraft_ui_egui::sign_in_start::{Host, SignInStart};

use super::{LONGEST, RunKeys, SignInStartList, command_line, program, turned_off};

#[derive(Default)]
struct Keys {
    command: RefCell<Option<String>>,
    approval: Option<Vec<u8>>,
    refuse: bool,
    /// Writes are said to be done and then not kept (a policy putting the key back, say).
    forget: bool,
    /// The value is removed elsewhere (another MailCraft window) after this many reads: at once
    /// when nothing holds the keys, else once they are let go, as the other window waits its turn.
    gone_after: Cell<Option<u32>>,
    held: Cell<bool>,
    removal_waits: Cell<bool>,
    /// The list can't be read (the system refuses the query), though a removal goes through.
    unreadable: bool,
    /// The list can be read this many times more, and then no longer.
    readable_for: Cell<Option<u32>>,
    /// The same for Task Manager's mark.
    mark_readable_for: Cell<Option<u32>>,
    /// A removal is refused, though a write goes through.
    stuck: bool,
    /// What another program, which knows nothing of the hold, leaves there (`None`: nothing) the
    /// moment Task Manager's mark stops being readable.
    replaced_by: Option<Option<String>>,
    /// What another program puts in the entry's place right after it is written, while Task
    /// Manager's mark is looked at.
    swapped_for: Option<String>,
    /// The hold keeps nobody out (a folder that can't be locked).
    open_to_all: bool,
}

/// The keys held ([`RunKeys::hold`]): a removal that waited goes through when they are let go.
struct Held<'a>(&'a Keys);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.held.set(false);
        if self.0.removal_waits.replace(false) {
            *self.0.command.borrow_mut() = None;
        }
    }
}

fn denied() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::PermissionDenied, "access is denied")
}

impl<'a> RunKeys for &'a Keys {
    type Held = Held<'a>;
    fn hold(&self) -> std::io::Result<Held<'a>> {
        assert!(!self.held.replace(true), "held twice");
        Ok(Held(self))
    }
    fn alone(held: &Held<'a>) -> bool {
        !held.0.open_to_all
    }
    fn command(&self) -> std::io::Result<Option<String>> {
        if self.unreadable {
            return Err(denied());
        }
        match self.readable_for.get() {
            Some(0) => return Err(denied()),
            Some(n) => self.readable_for.set(Some(n - 1)),
            None => {}
        }
        let read = self.command.borrow().clone();
        match self.gone_after.get() {
            Some(0) => {
                if self.held.get() {
                    self.removal_waits.set(true);
                } else {
                    *self.command.borrow_mut() = None;
                }
                self.gone_after.set(None);
            }
            Some(n) => self.gone_after.set(Some(n - 1)),
            None => {}
        }
        Ok(read)
    }
    fn set_command(&self, command: &str) -> std::io::Result<()> {
        if self.refuse {
            return Err(denied());
        }
        if !self.forget {
            *self.command.borrow_mut() = Some(command.to_string());
        }
        Ok(())
    }
    fn remove_command(&self) -> std::io::Result<()> {
        if self.refuse || self.stuck {
            return Err(denied());
        }
        *self.command.borrow_mut() = None;
        Ok(())
    }
    fn approval(&self) -> std::io::Result<Option<Vec<u8>>> {
        match self.mark_readable_for.get() {
            Some(0) => {
                if let Some(other) = &self.replaced_by {
                    self.command.borrow_mut().clone_from(other);
                }
                return Err(denied());
            }
            Some(n) => self.mark_readable_for.set(Some(n - 1)),
            None => {}
        }
        if let Some(other) = &self.swapped_for
            && self.command.borrow().is_some()
        {
            *self.command.borrow_mut() = Some(other.clone());
        }
        Ok(self.approval.clone())
    }
}

const EXE: &str = r"C:\Program Files\MailCraft\mailcraft.exe";

fn list(keys: &Keys) -> SignInStartList<&Keys> {
    SignInStartList::new(keys, PathBuf::from(EXE))
}

#[test]
fn turning_it_on_writes_the_quoted_program_with_background_and_off_removes_it() {
    let keys = Keys::default();
    assert_eq!(list(&keys).read(), Ok(SignInStart::Off));
    assert_eq!(list(&keys).set(true), Ok(SignInStart::On));
    assert_eq!(keys.command.borrow().as_deref(), Some(r#""C:\Program Files\MailCraft\mailcraft.exe" --background"#));
    assert_eq!(list(&keys).set(false), Ok(SignInStart::Off));
    assert_eq!(*keys.command.borrow(), None);
    // Off when it is off already is no error.
    assert_eq!(list(&keys).set(false), Ok(SignInStart::Off));
}

#[test]
fn a_refused_or_lost_write_is_an_error() {
    let refused = Keys { refuse: true, ..Keys::default() };
    assert_eq!(list(&refused).set(true), Err("access is denied".to_string()));
    assert_eq!(list(&refused).read(), Ok(SignInStart::Off));
    let lost = Keys { forget: true, ..Keys::default() };
    assert!(list(&lost).set(true).is_err());
    assert_eq!(list(&lost).read(), Ok(SignInStart::Off));
}

#[test]
fn what_task_manager_turned_off_is_read_as_such_and_its_mark_never_written() {
    for (mark, off) in
        [(vec![3u8, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8], true), (vec![7], true), (vec![2, 0, 0, 0], false), (vec![6], false), (vec![], false)]
    {
        assert_eq!(turned_off(&mark), off, "{mark:?}");
        let keys = Keys { command: RefCell::new(Some(format!("\"{EXE}\" --background"))), approval: Some(mark), ..Keys::default() };
        assert_eq!(list(&keys).read(), Ok(if off { SignInStart::TurnedOffBySystem } else { SignInStart::On }));
    }
}

#[test]
fn paths_are_quoted_and_those_a_command_line_cant_carry_are_refused() {
    assert_eq!(
        command_line(Path::new(r"D:\My Apps\Mail Craft\mailcraft.exe")).as_deref(),
        Some(r#""D:\My Apps\Mail Craft\mailcraft.exe" --background"#)
    );
    for bad in ["", "C:\\a\"b\\mailcraft.exe", "C:\\a\nb\\mailcraft.exe", "C:\\a\u{0}b.exe"] {
        assert_eq!(command_line(Path::new(bad)), None, "{bad:?}");
    }
    assert_eq!(program(r#""D:\My Apps\mailcraft.exe" --background"#), Some(PathBuf::from(r"D:\My Apps\mailcraft.exe")));
    assert_eq!(program(r"C:\mailcraft.exe --background"), Some(PathBuf::from(r"C:\mailcraft.exe")));
    for junk in ["", "   ", "\"", "\"unterminated", "\"\" x"] {
        assert_eq!(program(junk), None, "{junk:?}");
    }
}

#[test]
fn an_entry_naming_a_moved_copy_follows_it_and_keeps_task_managers_mark() {
    let moved =
        Keys { command: RefCell::new(Some(r#""E:\Old place\mailcraft.exe" --background"#.into())), approval: Some(vec![3]), ..Keys::default() };
    assert!(list(&moved).follow_moved_copy(|_| true).unwrap());
    assert_eq!(moved.command.borrow().as_deref(), Some(format!("\"{EXE}\" --background").as_str()));
    // Still turned off: following the copy never turns it back on.
    assert_eq!(list(&moved).read(), Ok(SignInStart::TurnedOffBySystem));
    // Another copy that is still there keeps its entry.
    let other = Keys { command: RefCell::new(Some(r#""E:\Other\mailcraft.exe" --background"#.into())), ..Keys::default() };
    assert!(!list(&other).follow_moved_copy(|_| false).unwrap());
    assert_eq!(other.command.borrow().as_deref(), Some(r#""E:\Other\mailcraft.exe" --background"#));
    // A right entry and no entry are left alone.
    let right = Keys { command: RefCell::new(Some(format!("\"{EXE}\" --background"))), ..Keys::default() };
    assert!(!list(&right).follow_moved_copy(|_| true).unwrap());
    let none = Keys::default();
    assert!(!list(&none).follow_moved_copy(|_| true).unwrap());
    assert_eq!(*none.command.borrow(), None);
}

#[test]
fn an_entry_the_owner_wrote_is_never_rewritten() {
    // It may name a mailbox: rewriting it would open another one at the next sign-in.
    for command in [
        format!("\"{EXE}\""),
        format!("\"{EXE}\" --mailbox \"D:\\work.mailcraft\""),
        format!("\"{EXE}\" --background --mailbox \"D:\\work.mailcraft\""),
        "\"D:\\Old\\mailcraft.exe\" --background --mailbox work.mailcraft".to_string(),
        "D:\\Old\\mailcraft.exe --background".to_string(),
        String::new(),
    ] {
        let keys = Keys { command: RefCell::new(Some(command.clone())), ..Keys::default() };
        assert_eq!(list(&keys).follow_moved_copy(|_| true).ok(), Some(false), "{command}");
        assert_eq!(keys.command.borrow().as_deref(), Some(command.as_str()));
    }
}

#[test]
fn the_uninstall_removes_only_this_copys_entry() {
    let ours = Keys { command: RefCell::new(Some(format!("\"{}\" --background", EXE.to_uppercase()))), ..Keys::default() };
    assert!(list(&ours).forget_if_ours().unwrap());
    assert_eq!(*ours.command.borrow(), None);
    let portable = Keys { command: RefCell::new(Some(r#""D:\Portable\mailcraft.exe" --background"#.into())), ..Keys::default() };
    assert!(!list(&portable).forget_if_ours().unwrap());
    assert!(portable.command.borrow().is_some());
    assert!(!list(&Keys::default()).forget_if_ours().unwrap());
}

#[test]
fn a_run_without_settings_has_no_host() {
    assert!(super::host(false).is_none());
}

#[test]
fn a_write_counts_only_if_the_list_holds_what_was_written() {
    // Something else (a policy) leaves its own value where MailCraft's was written: not On.
    let other = Keys { command: RefCell::new(Some(String::new())), forget: true, ..Keys::default() };
    assert_eq!(list(&other).set(true), Err("the entry wasn't kept".to_string()));
    // The same for a moved copy's entry being made to name this one.
    let moved = Keys { command: RefCell::new(Some(r#""D:\Old\mailcraft.exe" --background"#.into())), forget: true, ..Keys::default() };
    assert!(list(&moved).follow_moved_copy(|_| true).is_err());
}

#[test]
fn a_command_longer_than_windows_starts_is_never_written() {
    let folder = "a".repeat(LONGEST);
    let long = PathBuf::from(format!(r"C:\{folder}\mailcraft.exe"));
    assert_eq!(command_line(&long), None);
    let keys = Keys::default();
    assert!(SignInStartList::new(&keys, long).set(true).is_err());
    assert_eq!(*keys.command.borrow(), None);
    // Right at the limit is fine.
    let fits = format!(r"C:\{}.exe", "b".repeat(LONGEST - r#""C:\.exe" --background"#.len()));
    assert_eq!(command_line(Path::new(&fits)).map(|c| c.encode_utf16().count()), Some(LONGEST));
}

#[test]
fn an_entry_removed_while_a_moved_copy_starts_stays_removed() {
    // The owner turns the option off in another window while this one reads and rewrites the
    // entry, at any of its three reads: before the hold it is seen gone and left alone; during it,
    // that window waits its turn, so its removal comes last and stands.
    for reads in 0..3 {
        let keys = Keys {
            command: RefCell::new(Some(r#""D:\Old\mailcraft.exe" --background"#.into())),
            gone_after: Cell::new(Some(reads)),
            ..Keys::default()
        };
        assert!(list(&keys).follow_moved_copy(|_| true).is_ok(), "{reads}");
        assert_eq!(*keys.command.borrow(), None, "{reads}");
        assert!(!keys.held.get());
    }
}

#[test]
fn a_copy_on_a_drive_taken_out_keeps_its_entry() {
    // `gone` is false for a program whose drive isn't there: the entry isn't taken over.
    let keys = Keys { command: RefCell::new(Some(r#""E:\Stick\mailcraft.exe" --background"#.into())), ..Keys::default() };
    assert!(!list(&keys).follow_moved_copy(|_| false).unwrap());
    assert_eq!(keys.command.borrow().as_deref(), Some(r#""E:\Stick\mailcraft.exe" --background"#));
}

#[test]
fn the_disk_is_looked_at_first_without_the_list_held() {
    // A slow drive keeps nobody waiting for the list on an ordinary start: the first look is
    // made before the hold, and only a rewrite looks again while holding it.
    let keys = Keys { command: RefCell::new(Some(r#""D:\Old\mailcraft.exe" --background"#.into())), ..Keys::default() };
    let looks = RefCell::new(Vec::new());
    let gone = |_: &Path| {
        looks.borrow_mut().push(keys.held.get());
        true
    };
    assert_eq!(list(&keys).follow_moved_copy(gone).ok(), Some(true));
    assert_eq!(*looks.borrow(), [false, true]);
    assert!(!keys.held.get());
}

#[test]
fn a_copy_brought_back_and_turned_on_again_meanwhile_keeps_its_entry() {
    // The old copy is gone at the first look, then the owner puts it back and turns the option
    // on from it again: the same words as before. The look made while holding sees it back.
    let old = r#""D:\Old\mailcraft.exe" --background"#;
    let keys = Keys { command: RefCell::new(Some(old.into())), ..Keys::default() };
    let looked = Cell::new(0);
    let gone = |_: &Path| {
        looked.set(looked.get() + 1);
        looked.get() == 1
    };
    assert_eq!(list(&keys).follow_moved_copy(gone).ok(), Some(false));
    assert_eq!(keys.command.borrow().as_deref(), Some(old));
}

#[test]
fn a_removal_the_system_confirmed_stands_when_the_list_cant_be_read_back() {
    let keys = Keys { command: RefCell::new(Some(r#""C:\MailCraft\mailcraft.exe" --background"#.into())), unreadable: true, ..Keys::default() };
    assert_eq!(list(&keys).set(false), Ok(SignInStart::Off));
    assert_eq!(*keys.command.borrow(), None);
    // Nor does a list that can be read once, to see it gone, and then no longer.
    let once = Keys { command: RefCell::new(Some("x".into())), readable_for: Cell::new(Some(1)), ..Keys::default() };
    assert_eq!(list(&once).set(false), Ok(SignInStart::Off));
    // Turning it on needs the list read first: nothing is written while it can't be.
    assert!(list(&keys).set(true).is_err());
    assert_eq!(*keys.command.borrow(), None);
}

#[test]
fn an_entry_that_cant_be_confirmed_is_put_back_as_it_was() {
    let old = r#""D:\Old\mailcraft.exe" --background"#;
    for before in [None, Some(old.to_string())] {
        // The list, or Task Manager's mark, stops being readable at any of the looks.
        for (command, mark) in [(Some(0), None), (Some(1), None), (Some(2), None), (None, Some(0)), (None, Some(1))] {
            let keys = Keys {
                command: RefCell::new(before.clone()),
                readable_for: Cell::new(command),
                mark_readable_for: Cell::new(mark),
                ..Keys::default()
            };
            assert_eq!(list(&keys).set(true), Err("access is denied".to_string()), "{command:?} {mark:?}");
            assert_eq!(*keys.command.borrow(), before, "{command:?} {mark:?}");
        }
    }
    // What another program put there meanwhile, or took out, stays so.
    for other in [None, Some(r#""D:\Other\other.exe""#.to_string())] {
        let keys = Keys {
            command: RefCell::new(Some(old.to_string())),
            mark_readable_for: Cell::new(Some(1)),
            replaced_by: Some(other.clone()),
            ..Keys::default()
        };
        assert_eq!(list(&keys).set(true), Err("access is denied".to_string()));
        assert_eq!(*keys.command.borrow(), other);
    }
    // One that can't be taken back either is said to be there.
    let stuck = Keys { readable_for: Cell::new(Some(1)), stuck: true, ..Keys::default() };
    let said = list(&stuck).set(true).unwrap_err();
    assert!(said.contains("may start when you sign in"), "{said}");
    assert!(stuck.command.borrow().is_some());
}

#[test]
fn an_entry_turned_off_since_the_window_looked_is_not_written() {
    let old = r#""D:\Old\mailcraft.exe" --background"#;
    let keys = Keys { command: RefCell::new(Some(old.to_string())), approval: Some(vec![3]), ..Keys::default() };
    assert_eq!(list(&keys).set(true), Ok(SignInStart::TurnedOffBySystem));
    assert_eq!(keys.command.borrow().as_deref(), Some(old));
}

/// The hold on the list is a file only while it is held: nothing stays after Remove MailCraft's
/// data or the uninstall.
#[cfg(target_os = "windows")]
#[test]
fn the_hold_keeps_others_out_and_leaves_no_file() {
    use super::registry::exclusive;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hold.lock");
    // (One an earlier run left goes too.)
    std::fs::write(&path, b"").unwrap();
    let held = exclusive(&path).unwrap();
    assert!(path.exists());
    let said = exclusive(&path).unwrap_err().to_string();
    assert!(said.contains("another MailCraft"), "{said}");
    drop(held);
    assert!(!path.exists());
    // Let go while another waits: the other has it.
    let held = exclusive(&path).unwrap();
    let waits = std::thread::spawn({
        let path = path.clone();
        move || exclusive(&path).is_ok()
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    drop(held);
    assert!(waits.join().unwrap());
    assert!(!path.exists());
}

#[test]
fn an_entry_swapped_right_after_the_write_is_not_taken_for_ours() {
    let other = r#""C:\Other\other.exe""#;
    let keys = Keys { swapped_for: Some(other.into()), ..Keys::default() };
    assert!(list(&keys).set(true).is_err());
    assert_eq!(keys.command.borrow().as_deref(), Some(other), "what the other program put there is its own");
}

#[test]
fn nothing_is_repaired_where_the_hold_keeps_nobody_out() {
    let old = r#""C:\Old\mailcraft.exe" --background"#;
    for open_to_all in [true, false] {
        let keys = Keys { command: RefCell::new(Some(old.into())), open_to_all, ..Keys::default() };
        assert_eq!(list(&keys).follow_moved_copy(|_| true).unwrap(), !open_to_all);
        assert_eq!(keys.command.borrow().as_deref() == Some(old), open_to_all);
    }
}
