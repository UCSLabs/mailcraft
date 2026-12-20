// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The entry in the programs Linux, the BSDs and macOS start at sign-in (#1373), in a temporary
//! folder: the owner's own is never touched. The two forms are written and read on every system.

use std::path::{Path, PathBuf};

use mailcraft_ui_egui::sign_in_start::{Host, SignInStart};

use super::{EntryFile, Form, Said, beside_image, folder, gone, image, switched_off};
use crate::sign_in_start::{RunKeys, SignInStartList};

/// A full path on the system the test runs on.
fn full(path: &str) -> PathBuf {
    if cfg!(windows) { PathBuf::from(format!("C:{path}")) } else { PathBuf::from(path) }
}

struct Place {
    dir: tempfile::TempDir,
    form: Form,
}

impl Place {
    fn new(form: Form) -> Self {
        Self { dir: tempfile::tempdir().unwrap(), form }
    }
    /// Not there yet, as on a new account.
    fn folder(&self) -> PathBuf {
        self.dir.path().join("config").join("autostart")
    }
    fn keys(&self) -> EntryFile {
        EntryFile::new(&self.folder(), self.form)
    }
    fn list(&self, exe: &str) -> SignInStartList<EntryFile> {
        SignInStartList::new(self.keys(), full(exe))
    }
    fn entry(&self) -> Option<String> {
        self.keys().command().unwrap()
    }
    fn write(&self, entry: &str) {
        self.keys().set_command(entry).unwrap();
    }
    fn files(&self) -> Vec<String> {
        std::fs::read_dir(self.folder())
            .map(|files| files.map(|f| f.unwrap().file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default()
    }
}

#[test]
fn turning_it_on_writes_one_file_and_off_leaves_nothing() {
    for (form, name) in [(Form::Desktop, "io.github.billsecond.mailcraft.desktop"), (Form::LaunchAgent, "io.github.billsecond.mailcraft.plist")] {
        let place = Place::new(form);
        let list = place.list("/opt/Mail Craft/mailcraft");
        assert_eq!(list.read(), Ok(SignInStart::Off));
        assert!(!place.folder().exists(), "reading makes no folder");
        assert_eq!(list.set(true), Ok(SignInStart::On));
        assert_eq!(place.files(), [name], "one file, and no lock beside it");
        assert_eq!(list.read(), Ok(SignInStart::On));
        assert_eq!(list.set(false), Ok(SignInStart::Off));
        assert!(place.files().is_empty());
        // Off when it is off already is no error.
        assert_eq!(list.set(false), Ok(SignInStart::Off));
    }
}

#[cfg(not(windows))]
#[test]
fn the_entries_are_what_the_systems_read() {
    let desktop = Place::new(Form::Desktop);
    desktop.list("/opt/100% Mail/mailcraft").set(true).unwrap();
    assert_eq!(
        desktop.entry().unwrap(),
        "[Desktop Entry]\nType=Application\nName=MailCraft\nExec=\"/opt/100%% Mail/mailcraft\" --background\nTryExec=/opt/100% Mail/mailcraft\n\
         Icon=io.github.billsecond.mailcraft\nTerminal=false\nStartupNotify=false\n"
    );
    let agent = Place::new(Form::LaunchAgent);
    agent.list("/Applications/Mail & <Craft>.app/Contents/MacOS/MailCraft").set(true).unwrap();
    let entry = agent.entry().unwrap();
    assert!(
        entry.contains("<string>/Applications/Mail &amp; &lt;Craft&gt;.app/Contents/MacOS/MailCraft</string>\n    <string>--background</string>"),
        "{entry}"
    );
    assert!(entry.contains("<key>RunAtLoad</key>\n  <true/>"), "{entry}");
    // Quit is quit: the system doesn't start it again.
    assert!(!entry.contains("KeepAlive"), "{entry}");
}

#[test]
fn a_program_reads_back_from_the_entry_that_names_it() {
    for form in [Form::Desktop, Form::LaunchAgent] {
        let keys = Place::new(form).keys();
        for path in ["/usr/bin/mailcraft", "/home/ä b/100%/mailcraft", "/opt/a&b<c>/&amp;/mailcraft", "/opt/it's/mailcraft"] {
            // (A Windows path has backslashes of its own only where the test builds one.)
            let exe = full(path);
            let entry = keys.wanted(&exe).unwrap();
            assert_eq!(keys.named(&entry), Some(exe), "{form:?}");
        }
        for junk in ["", "Exec=\"", "Exec=\"\" x", "Exec=\"unterminated", "<key>ProgramArguments</key><string>", "\u{0}\n[", "Exec=mailcraft"] {
            assert_eq!(keys.named(junk), None, "{junk:?}");
        }
    }
}

#[test]
fn a_path_that_cant_be_put_safely_is_refused_and_nothing_written() {
    let refused = [
        (Form::Desktop, "/opt/a\"b/mailcraft"),
        (Form::Desktop, "/opt/a`id`/mailcraft"),
        (Form::Desktop, "/opt/$HOME/mailcraft"),
        (Form::Desktop, "/opt/a\\b/mailcraft"),
        (Form::Desktop, "/opt/a\nHidden=false/mailcraft"),
        (Form::LaunchAgent, "/opt/a\nb/mailcraft"),
        // Gone by the next sign-in.
        (Form::LaunchAgent, "/private/var/folders/x/T/AppTranslocation/1/d/MailCraft.app/Contents/MacOS/MailCraft"),
    ];
    for (form, path) in refused {
        let place = Place::new(form);
        assert!(place.list(path).set(true).is_err(), "{path:?}");
        assert_eq!(place.entry(), None, "{path:?}");
    }
    assert_eq!(
        EntryFile::new(Path::new("x"), Form::LaunchAgent).wanted(Path::new("/Volumes/MailCraft/MailCraft.app/Contents/MacOS/MailCraft")),
        None
    );
    for form in [Form::Desktop, Form::LaunchAgent] {
        assert!(SignInStartList::new(Place::new(form).keys(), PathBuf::from("mailcraft")).set(true).is_err(), "not a full path");
    }
}

#[test]
fn an_entry_the_desktop_turned_off_is_shown_so_and_never_written_over() {
    let place = Place::new(Form::Desktop);
    let list = place.list("/usr/bin/mailcraft");
    list.set(true).unwrap();
    let on = place.entry().unwrap();
    for (line, off) in [
        ("Hidden=true", true),
        ("Hidden = True ", true),
        ("X-GNOME-Autostart-enabled=false", true),
        ("Hidden=false", false),
        ("X-GNOME-Autostart-enabled=true", false),
        ("#Hidden=true", false),
        // Another group's line says nothing about the entry.
        ("[Desktop Action x]\nHidden=true", false),
    ] {
        let entry = format!("{on}{line}\n");
        place.write(&entry);
        let state = if off { SignInStart::TurnedOffBySystem } else { SignInStart::On };
        assert_eq!(list.read(), Ok(state), "{line}");
        if off {
            // Turned off since the window looked: the line that says so stays.
            assert_eq!(list.set(true), Ok(SignInStart::TurnedOffBySystem), "{line}");
            assert_eq!(place.entry().as_deref(), Some(entry.as_str()));
            // Nor does a moved copy's start take it out.
            assert!(!place.list("/new/mailcraft").follow_moved_copy(|_| true).unwrap());
            assert_eq!(place.entry().as_deref(), Some(entry.as_str()));
        }
    }
    // Taking it out altogether is the owner's to do.
    place.write(&format!("{on}Hidden=true\n"));
    assert_eq!(list.set(false), Ok(SignInStart::Off));
    assert_eq!(place.entry(), None);
}

/// (Windows locks no folder, and without the lock nothing is repaired.)
#[cfg(not(windows))]
#[test]
fn a_moved_copy_puts_its_own_entry_right_and_leaves_the_owners_words() {
    for form in [Form::Desktop, Form::LaunchAgent] {
        let place = Place::new(form);
        place.list("/old/mailcraft").set(true).unwrap();
        let new = place.list("/new/mailcraft");
        assert!(!new.follow_moved_copy(|_| false).unwrap(), "the other copy is still there");
        assert!(new.follow_moved_copy(|_| true).unwrap());
        assert_eq!(place.keys().named(&place.entry().unwrap()), Some(full("/new/mailcraft")));
        assert!(!new.follow_moved_copy(|_| true).unwrap(), "right already");
        // Worded by the owner: theirs.
        let owners = place.entry().unwrap().replace("--background", "--background --mailbox work.mailcraft");
        place.write(&owners);
        assert!(!place.list("/newer/mailcraft").follow_moved_copy(|_| true).unwrap());
        assert_eq!(place.entry().as_deref(), Some(owners.as_str()));
    }
}

#[test]
fn an_entry_that_isnt_text_or_is_huge_is_an_error_and_can_still_be_removed() {
    for junk in [vec![0xff, 0xfe, 0x00], vec![b'a'; 70 * 1024]] {
        let place = Place::new(Form::Desktop);
        let list = place.list("/usr/bin/mailcraft");
        list.set(true).unwrap();
        std::fs::write(place.folder().join("io.github.billsecond.mailcraft.desktop"), &junk).unwrap();
        assert!(list.read().is_err());
        assert!(list.set(true).is_err(), "nothing is written over what can't be read");
        assert_eq!(list.set(false), Ok(SignInStart::Off));
        assert!(place.files().is_empty());
    }
}

#[cfg(unix)]
#[test]
fn an_entry_that_is_a_link_is_not_written_through_or_replaced() {
    let place = Place::new(Form::Desktop);
    let list = place.list("/usr/bin/mailcraft");
    list.set(true).unwrap();
    let (file, kept) = (place.folder().join("io.github.billsecond.mailcraft.desktop"), place.dir.path().join("dotfiles"));
    std::fs::rename(&file, &kept).unwrap();
    std::os::unix::fs::symlink(&kept, &file).unwrap();
    let before = std::fs::read_to_string(&kept).unwrap();
    assert_eq!(list.read(), Ok(SignInStart::On));
    assert!(place.list("/new/mailcraft").set(true).is_err());
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), before);
    assert!(std::fs::symlink_metadata(&file).unwrap().file_type().is_symlink());
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn another_windows_hold_is_waited_for_and_then_given_up() {
    let place = Place::new(Form::Desktop);
    let held = place.keys().hold().unwrap();
    assert!(held.is_some());
    assert!(place.keys().hold().is_err(), "held by the other window");
    drop(held);
    assert!(place.keys().hold().unwrap().is_some());
    assert!(place.files().is_empty(), "nothing is left behind");
}

#[test]
fn the_list_is_in_the_owners_own_folders() {
    let home = || Some(full("/home/avery"));
    let under = |parts: &[&str]| Some(parts.iter().fold(full("/home/avery"), |p, part| p.join(part)));
    assert_eq!(folder(Form::Desktop, None, home()), under(&[".config", "autostart"]));
    assert_eq!(folder(Form::Desktop, Some(full("/cfg")), home()), Some(full("/cfg").join("autostart")));
    // A path that isn't a full one doesn't count.
    assert_eq!(folder(Form::Desktop, Some("cfg".into()), home()), under(&[".config", "autostart"]));
    assert_eq!(folder(Form::LaunchAgent, None, home()), under(&["Library", "LaunchAgents"]));
    for form in [Form::Desktop, Form::LaunchAgent] {
        assert_eq!(folder(form, None, None), None);
        assert_eq!(folder(form, None, Some("".into())), None);
    }
}

#[test]
fn a_program_on_a_drive_taken_out_is_not_gone() {
    for away in ["/media/avery/stick/mailcraft", "/run/media/avery/stick/mailcraft", "/mnt/x/mailcraft", "/Volumes/Stick/MailCraft.app"] {
        assert!(!gone(Path::new(away)), "{away}");
    }
    let dir = tempfile::tempdir().unwrap();
    assert!(gone(&dir.path().join("mailcraft")));
    assert!(!gone(dir.path()));
}

/// Stands in for Login Items: off while there is a file `off` beside the entry, and `None` while
/// there is one `mute`.
fn beside(entry: &Path) -> Option<bool> {
    let there = |name: &str| entry.with_file_name(name).exists();
    (!there("mute")).then(|| there("off"))
}

#[test]
fn a_launch_agent_switched_off_in_login_items_is_shown_so_and_left_alone() {
    let place = Place::new(Form::LaunchAgent);
    let list = || SignInStartList::new(EntryFile::with_switch(&place.folder(), beside), full("/Applications/MailCraft.app/Contents/MacOS/mailcraft"));
    let off = place.folder().join("off");
    assert_eq!(list().read(), Ok(SignInStart::Off), "no entry: the switch isn't asked about");
    assert_eq!(list().set(true), Ok(SignInStart::On));
    let written = place.entry();
    std::fs::write(&off, "").unwrap();
    assert_eq!(list().read(), Ok(SignInStart::TurnedOffBySystem));
    assert_eq!(list().set(true), Ok(SignInStart::TurnedOffBySystem));
    assert_eq!(place.entry(), written);
    // Taken out and added again, macOS still holds the switch off: said so, not taken for on.
    assert_eq!(list().set(false), Ok(SignInStart::Off));
    assert_eq!(list().set(true), Ok(SignInStart::TurnedOffBySystem));
    std::fs::remove_file(&off).unwrap();
    assert_eq!(list().read(), Ok(SignInStart::On));
    // A system that doesn't say: neither on nor off, and nothing is written. Taking the entry out
    // needs no answer.
    std::fs::write(&off, "").unwrap();
    std::fs::write(place.folder().join("mute"), "").unwrap();
    assert!(list().read().is_err());
    assert!(list().set(true).is_err());
    assert_eq!(list().set(false), Ok(SignInStart::Off));
}

#[test]
fn a_window_left_open_sees_the_switch_move_and_a_change_asks_at_once() {
    let place = Place::new(Form::LaunchAgent);
    let list = SignInStartList::new(EntryFile::with_switch(&place.folder(), beside), full("/Applications/MailCraft.app/Contents/MacOS/mailcraft"));
    assert_eq!(list.set(true), Ok(SignInStart::On));
    std::fs::write(place.folder().join("off"), "").unwrap();
    assert_eq!(list.read(), Ok(SignInStart::On), "what was said a moment ago, asked again meanwhile");
    let since = std::time::Instant::now();
    while list.read() != Ok(SignInStart::TurnedOffBySystem) {
        assert!(since.elapsed() < std::time::Duration::from_secs(20), "the window never saw it");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::fs::remove_file(place.folder().join("off")).unwrap();
    assert_eq!(list.set(true), Ok(SignInStart::On), "a change doesn't go by what was said before");
}

#[test]
fn only_the_systems_own_numbers_say_how_the_switch_stands() {
    assert_eq!(switched_off("2\n"), Some(true));
    for on in ["0\n", "1\n", "3\n", "no switch\n"] {
        assert_eq!(switched_off(on), Some(false));
    }
    for odd in ["", "undefined", "22", "-2", "2 2"] {
        assert_eq!(switched_off(odd), None);
    }
}

#[test]
fn an_older_answer_never_takes_a_newer_ones_place() {
    let mut said = Said::default();
    let (older, newer) = (said.begin(), said.begin());
    said.answer(newer, Some(true));
    said.answer(older, Some(false));
    assert_eq!(said.off.map(|(off, _)| off), Some(Some(true)));
    let newest = said.begin();
    said.answer(newest, None);
    assert_eq!(said.off.map(|(off, _)| off), Some(None));
}

/// Login Items that take their time.
fn slow(_: &Path) -> Option<bool> {
    std::thread::sleep(std::time::Duration::from_millis(1_500));
    Some(true)
}

#[test]
fn the_first_question_never_holds_the_window() {
    let place = Place::new(Form::LaunchAgent);
    let exe = "/Applications/MailCraft.app/Contents/MacOS/mailcraft";
    place.list(exe).set(true).unwrap();
    let list = SignInStartList::new(EntryFile::with_switch(&place.folder(), slow), full(exe));
    let since = std::time::Instant::now();
    assert_eq!(list.read(), Ok(SignInStart::Asking));
    while list.read() == Ok(SignInStart::Asking) {
        assert!(since.elapsed() < std::time::Duration::from_secs(20), "never answered");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(list.read(), Ok(SignInStart::TurnedOffBySystem));
}

#[test]
fn a_renamed_appimage_is_still_the_one_to_start() {
    let (file, mounted) = (full("/home/avery/Apps/My Mail.run"), full("/tmp/.mount_MyMailx"));
    let exe = mounted.join("usr").join("bin").join("mailcraft");
    assert_eq!(image(Some(file.clone()), Some(mounted.clone()), &exe), Some(file.clone()));
    // Named by another AppImage this one was started from: not ours.
    assert_eq!(image(Some(file.clone()), Some(mounted.clone()), &full("/usr/bin/mailcraft")), None);
    assert_eq!(image(Some(file.clone()), None, &exe), None);
    assert_eq!(image(None, Some(mounted), &exe), None);
    assert_eq!(image(Some("My Mail.run".into()), Some(full("/tmp")), &full("/tmp/mailcraft")), None);

    // Its own folder of settings beside it: not where the desktop looks at sign-in.
    let beside = |ext: &str| PathBuf::from(format!("{}{ext}", file.display())).join("autostart");
    assert!(beside_image(&file, &beside(".config")) && beside_image(&file, &beside(".home").join("x")));
    assert!(!beside_image(&file, &full("/home/avery/.config").join("autostart")));
    assert!(!beside_image(&file, &beside(".configs")));
}
