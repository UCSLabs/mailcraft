// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A stand-in for the desktop's portal and a temporary folder for its list: no test asks the real
//! one for anything.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use mailcraft_ui_egui::sign_in_start::{Host, SignInStart};

use super::{Portal, PortalStart, folder, lock_file, waiting};

/// Writes the entry as the portal does, unless the owner doesn't allow it.
#[derive(Clone)]
struct Fake {
    list: PathBuf,
    allowed: bool,
    asked: Arc<Mutex<Vec<bool>>>,
    /// The desktop asks the owner first: nothing is answered while this is held.
    owner: Arc<Mutex<()>>,
}

impl Portal for Fake {
    fn autostart(&self, on: bool) -> Result<bool, String> {
        self.asked.lock().unwrap().push(on);
        let _answered = self.owner.lock().unwrap();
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
fn start(list: &Path, seen: &Path, allowed: bool) -> (PortalStart<Fake>, Fake) {
    let fake = Fake { list: list.to_path_buf(), allowed, asked: Arc::default(), owner: Arc::default() };
    (PortalStart::new(fake.clone(), seen.to_path_buf()), fake)
}

impl Fake {
    fn asked(&self) -> Vec<bool> {
        self.asked.lock().unwrap().clone()
    }
    /// The owner is being asked until this is let go.
    fn owner_thinks(&self) -> MutexGuard<'_, ()> {
        self.owner.lock().unwrap()
    }
}

/// How things stand once the desktop has answered.
fn settled(host: &PortalStart<Fake>) -> Result<SignInStart, String> {
    let since = Instant::now();
    loop {
        match host.read() {
            Ok(SignInStart::Asking) => {}
            state => return state,
        }
        assert!(since.elapsed() < Duration::from_secs(20), "never answered");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A change and what came of it, however busy the computer is.
fn set<P: Portal + Send + Sync + 'static>(host: &PortalStart<P>, on: bool) -> Result<SignInStart, String> {
    match host.set(on) {
        Ok(SignInStart::Asking) => host.answer(Duration::from_secs(20)),
        done => done,
    }
}

#[test]
fn the_portal_adds_and_removes_the_entry() {
    let dir = tempfile::tempdir().unwrap();
    let (host, fake) = start(dir.path(), dir.path(), true);
    assert_eq!(host.read(), Ok(SignInStart::Off));
    assert!(fake.asked().is_empty(), "reading asks the desktop for nothing");
    assert_eq!(set(&host, true), Ok(SignInStart::On));
    assert_eq!(host.read(), Ok(SignInStart::On));
    assert_eq!(set(&host, false), Ok(SignInStart::Off));
    assert_eq!(host.read(), Ok(SignInStart::Off));
    assert_eq!(fake.asked(), [true, false]);
}

#[test]
fn an_entry_turned_off_in_the_desktop_is_never_asked_for_again() {
    for off in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
        let dir = tempfile::tempdir().unwrap();
        let (host, fake) = start(dir.path(), dir.path(), true);
        let written = format!("[Desktop Entry]\nType=Application\n{off}\n");
        std::fs::write(entry(dir.path()), &written).unwrap();
        assert_eq!(host.read(), Ok(SignInStart::TurnedOffBySystem));
        assert_eq!(set(&host, true), Ok(SignInStart::TurnedOffBySystem));
        assert!(fake.asked().is_empty());
        assert_eq!(std::fs::read_to_string(entry(dir.path())).unwrap(), written);
        assert_eq!(set(&host, false), Ok(SignInStart::Off), "taking it out is always possible");
        assert_eq!(host.read(), Ok(SignInStart::Off));
    }
}

#[test]
fn a_desktop_that_refuses_is_an_error_and_leaves_the_option_off() {
    let dir = tempfile::tempdir().unwrap();
    let (host, _) = start(dir.path(), dir.path(), false);
    assert!(set(&host, true).is_err());
    assert_eq!(host.read(), Ok(SignInStart::Off));
}

#[test]
fn until_the_next_start_the_answer_counts_when_the_list_is_out_of_sight() {
    let dir = tempfile::tempdir().unwrap();
    let (host, _) = start(&dir.path().join("host"), &dir.path().join("sandbox"), true);
    assert_eq!(host.read(), Ok(SignInStart::Off));
    assert_eq!(set(&host, true), Ok(SignInStart::On));
    assert_eq!(host.read(), Ok(SignInStart::On));
    assert_eq!(set(&host, false), Ok(SignInStart::Off));
    assert_eq!(host.read(), Ok(SignInStart::Off));
}

#[test]
fn an_entry_that_cant_be_read_is_not_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let (host, fake) = start(dir.path(), dir.path(), true);
    std::fs::write(entry(dir.path()), [0xff, 0xfe]).unwrap();
    assert!(host.read().is_err());
    assert!(set(&host, true).is_err());
    assert!(fake.asked().is_empty());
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

#[test]
fn a_desktop_that_asks_the_owner_first_never_holds_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let (host, fake) = start(dir.path(), dir.path(), true);
    let thinking = fake.owner_thinks();
    let since = Instant::now();
    assert_eq!(host.set(true), Ok(SignInStart::Asking));
    // (It used to wait a moment for the answer.)
    assert!(since.elapsed() < Duration::from_millis(250), "{:?}", since.elapsed());
    assert_eq!(host.read(), Ok(SignInStart::Asking), "neither on nor off until the answer is in");
    drop(thinking);
    assert_eq!(settled(&host), Ok(SignInStart::On), "the late answer counts");
}

#[test]
fn turned_off_while_the_desktop_still_asks_ends_up_off() {
    let dir = tempfile::tempdir().unwrap();
    // (Seen by the sandbox or not: the portal's last answer says the same.)
    for seen in [dir.path().to_path_buf(), dir.path().join("sandbox")] {
        let (host, fake) = start(dir.path(), &seen, true);
        let thinking = fake.owner_thinks();
        assert_eq!(host.set(true), Ok(SignInStart::Asking));
        assert_eq!(host.set(false), Ok(SignInStart::Asking));
        drop(thinking);
        assert_eq!(settled(&host), Ok(SignInStart::Off));
        assert!(!entry(dir.path()).exists());
        assert_eq!(fake.asked().last(), Some(&false));
    }
}

#[test]
fn an_entry_turned_off_while_another_request_is_open_stays_so() {
    let dir = tempfile::tempdir().unwrap();
    let (host, fake) = start(dir.path(), dir.path(), false);
    let thinking = fake.owner_thinks();
    assert_eq!(host.set(true), Ok(SignInStart::Asking));
    drop(thinking);
    assert_eq!(settled(&host), Ok(SignInStart::Off));
    let written = "[Desktop Entry]\nHidden=true\n";
    std::fs::write(entry(dir.path()), written).unwrap();
    assert_eq!(set(&host, true), Ok(SignInStart::TurnedOffBySystem));
    assert_eq!(std::fs::read_to_string(entry(dir.path())).unwrap(), written);
    assert_eq!(fake.asked(), [true]);
}

/// Another window added the entry, in a folder that wasn't there when this one started.
#[test]
fn a_list_out_of_sight_is_not_known_to_be_empty() {
    let dir = tempfile::tempdir().unwrap();
    let (host, fake) = start(dir.path(), &dir.path().join("sandbox"), true);
    std::fs::write(entry(dir.path()), "[Desktop Entry]\n").unwrap();
    assert_eq!(host.read(), Ok(SignInStart::Off));
    assert!(host.unseen(), "asked to take it out all the same");
    assert_eq!(set(&host, false), Ok(SignInStart::Off));
    assert!(!entry(dir.path()).exists());
    assert!(!host.unseen());
    assert_eq!(fake.asked(), [false]);
    // Seen, an empty list is an empty list.
    assert!(!start(dir.path(), dir.path(), true).0.unseen());
}

/// Says no more than that it got no answer.
struct Mute;

impl Portal for Mute {
    fn autostart(&self, _: bool) -> Result<bool, String> {
        Err("the desktop didn't answer in time".into())
    }
}

#[test]
fn no_answer_leaves_a_list_out_of_sight_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let host = PortalStart::new(Mute, dir.path().join("sandbox"));
    host.shared.asked().starts = Some(false);
    assert!(!host.unseen());
    let _ = host.set(true);
    let since = Instant::now();
    while host.read() == Ok(SignInStart::Asking) {
        assert!(since.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(host.unseen());
    // Neither on nor off: what went wrong is said.
    assert_eq!(host.read(), Err("the desktop didn't answer in time".into()));
}

/// Answers "not started" and leaves the entry where it is, as the desktop does when it fails to
/// remove it.
struct Stays;

impl Portal for Stays {
    fn autostart(&self, on: bool) -> Result<bool, String> {
        Ok(on)
    }
}

#[test]
fn a_removal_the_list_belies_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(entry(dir.path()), "[Desktop Entry]\nType=Application\n").unwrap();
    let host = PortalStart::new(Stays, dir.path().to_path_buf());
    assert_eq!(set(&host, false), Err("the entry is still there".into()));
    assert_eq!(host.read(), Ok(SignInStart::On));
}

#[test]
fn a_removal_that_leaves_an_entry_turned_off_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(entry(dir.path()), "[Desktop Entry]\nType=Application\nHidden=true\n").unwrap();
    let host = PortalStart::new(Stays, dir.path().to_path_buf());
    assert_eq!(set(&host, false), Err("the entry is still there".into()));
    assert_eq!(host.read(), Ok(SignInStart::TurnedOffBySystem));
}

#[test]
fn a_change_that_failed_out_of_sight_is_neither_on_nor_off_until_one_goes_through() {
    let dir = tempfile::tempdir().unwrap();
    let host = PortalStart::new(Mute, dir.path().join("sandbox"));
    assert_eq!(host.read(), Ok(SignInStart::Off), "nothing asked yet: what is likely");
    assert!(set(&host, false).is_err());
    assert!(host.read().is_err());
}

#[test]
fn a_removal_in_one_window_waits_for_an_enable_another_is_still_asking_about() {
    let dir = tempfile::tempdir().unwrap();
    let (first, fake) = start(dir.path(), dir.path(), true);
    // Another window of the same run: the same requests.
    let second = PortalStart { portal: Arc::new(fake.clone()), folder: dir.path().to_path_buf(), shared: first.shared.clone(), lock: None };
    let thinking = fake.owner_thinks();
    assert_eq!(first.set(true), Ok(SignInStart::Asking));
    // The owner is being asked about it.
    let since = Instant::now();
    while fake.asked().is_empty() {
        assert!(since.elapsed() < Duration::from_secs(20), "never asked");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(second.set(false), Ok(SignInStart::Asking));
    assert_eq!(second.answer(Duration::from_millis(100)), Ok(SignInStart::Asking), "not done while the owner is asked");
    drop(thinking);
    assert_eq!(second.answer(Duration::from_secs(20)), Ok(SignInStart::Off));
    assert!(!entry(dir.path()).exists(), "the owner's Allow didn't outlast the removal");
    assert_eq!(fake.asked(), [true, false]);
    assert_eq!(first.read(), Ok(SignInStart::Off));
}

#[test]
fn every_window_of_a_run_shares_the_requests() {
    let dir = tempfile::tempdir().unwrap();
    let a = PortalStart::in_this_run(Stays, dir.path().to_path_buf(), None);
    let b = PortalStart::in_this_run(Stays, dir.path().to_path_buf(), None);
    assert!(Arc::ptr_eq(&a.shared, &b.shared));
}

#[test]
fn a_removal_in_another_run_waits_for_an_enable_still_being_asked_about() {
    let (dir, settings) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let lock = Some(settings.path().join("sign-in-start.lock"));
    // Two runs: requests of their own, the settings folder in common.
    let (mut first, fake) = start(dir.path(), dir.path(), true);
    first.lock = lock.clone();
    let mut other = PortalStart::new(fake.clone(), dir.path().to_path_buf());
    other.lock = lock;
    let thinking = fake.owner_thinks();
    assert_eq!(first.set(true), Ok(SignInStart::Asking));
    let since = Instant::now();
    while fake.asked().is_empty() {
        assert!(since.elapsed() < Duration::from_secs(20), "never asked");
        std::thread::sleep(Duration::from_millis(5));
    }
    // The entry isn't there yet, but the other run doesn't take that for off.
    assert!(!entry(dir.path()).exists());
    assert_eq!(other.read(), Ok(SignInStart::Asking));
    assert_eq!(other.set(false), Ok(SignInStart::Asking));
    assert_eq!(other.answer(Duration::from_millis(100)), Ok(SignInStart::Asking), "not done while the owner is asked");
    drop(thinking);
    assert_eq!(other.answer(Duration::from_secs(20)), Ok(SignInStart::Off));
    assert!(!entry(dir.path()).exists(), "the owner's Allow didn't outlast the removal");
    assert_eq!(fake.asked(), [true, false]);
}

#[test]
fn a_removal_in_another_run_right_after_an_enable_is_asked_for_waits_for_it() {
    let (dir, settings) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let lock = Some(settings.path().join("sign-in-start.lock"));
    let (mut first, fake) = start(dir.path(), dir.path(), true);
    first.lock = lock.clone();
    let mut other = PortalStart::new(fake.clone(), dir.path().to_path_buf());
    other.lock = lock;
    let thinking = fake.owner_thinks();
    // Not waited for: the request's own thread may not have begun, and the lock is already had.
    assert_eq!(first.set(true), Ok(SignInStart::Asking));
    assert_eq!(other.read(), Ok(SignInStart::Asking));
    assert_eq!(other.set(false), Ok(SignInStart::Asking));
    assert_eq!(other.answer(Duration::from_millis(100)), Ok(SignInStart::Asking), "not done before the enable is settled");
    drop(thinking);
    assert_eq!(other.answer(Duration::from_secs(20)), Ok(SignInStart::Off));
    assert_eq!(first.answer(Duration::from_secs(20)), Ok(SignInStart::Off), "the first run reads the list as it now is");
    assert!(!entry(dir.path()).exists(), "the owner's Allow didn't outlast the removal");
    assert_eq!(fake.asked(), [true, false]);
}

#[test]
fn a_lock_that_cannot_be_had_is_an_error_and_nothing_is_asked() {
    let (dir, settings) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut host, fake) = start(dir.path(), dir.path(), true);
    // A folder where the lock file would be: it can't be opened.
    let folder = settings.path().join("sign-in-start.lock");
    std::fs::create_dir(&folder).unwrap();
    host.lock = Some(folder);
    assert!(host.set(true).is_err());
    assert_eq!(host.answer(Duration::from_secs(1)), Ok(SignInStart::Off));
    assert!(fake.asked().is_empty());
}

#[test]
fn a_request_another_run_has_waiting_for_the_lock_is_not_taken_for_done() {
    let (dir, settings) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let lock = settings.path().join("sign-in-start.lock");
    let (mut other, _fake) = start(dir.path(), dir.path(), true);
    other.lock = Some(lock.clone());
    // A run that has queued an enable but not yet had the lock, which is free: only its mark.
    let marked = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(waiting(&lock)).unwrap();
    marked.lock_shared().unwrap();
    assert_eq!(other.read(), Ok(SignInStart::Asking), "a removal here doesn't see off and stop");
    drop(marked);
    assert_eq!(other.read(), Ok(SignInStart::Off));
}

#[test]
fn a_request_queued_behind_another_runs_lock_stays_seen_until_it_is_settled() {
    let (dir, settings) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let lock = Some(settings.path().join("sign-in-start.lock"));
    let (mut queued, fake) = start(dir.path(), dir.path(), true);
    queued.lock = lock.clone();
    let mut third = PortalStart::new(fake.clone(), dir.path().to_path_buf());
    third.lock = lock.clone();
    // A first run holds the lock: the enable waits behind it.
    let first = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(lock.as_deref().unwrap()).unwrap();
    first.lock().unwrap();
    let thinking = fake.owner_thinks();
    assert_eq!(queued.set(true), Ok(SignInStart::Asking));
    assert_eq!(third.read(), Ok(SignInStart::Asking));
    // The lock passes on: however soon the third run reads, the enable is seen.
    drop(first);
    assert_eq!(third.read(), Ok(SignInStart::Asking));
    drop(thinking);
    assert_eq!(queued.answer(Duration::from_secs(20)), Ok(SignInStart::On));
    assert_eq!(third.read(), Ok(SignInStart::On));
    assert_eq!(fake.asked(), [true]);
}

#[test]
fn the_lock_is_kept_out_of_the_folders_a_removal_wipes() {
    let (runtime, settings) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let app = runtime.path().join("app").join("org.example.MailCraft");
    std::fs::create_dir_all(&app).unwrap();
    let lock = lock_file(Some(runtime.path().to_path_buf()), Some("org.example.MailCraft".into()), Some(settings.path().to_path_buf()));
    assert_eq!(lock, Some(app.join("sign-in-start.lock")));
    // Out of a sandbox's shared folder, the settings folder.
    let lock = lock_file(None, Some("org.example.MailCraft".into()), Some(settings.path().to_path_buf()));
    assert_eq!(lock, Some(settings.path().join("sign-in-start.lock")));
    assert_eq!(lock_file(Some(runtime.path().to_path_buf()), Some("org.example.Missing".into()), None), None);
}

#[test]
fn an_enable_begun_while_the_data_is_wiped_is_still_seen_afterwards() {
    let (dir, runtime, settings) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let app = runtime.path().join("app").join("org.example.MailCraft");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(settings.path().join("settings.json"), "{}").unwrap();
    let lock = lock_file(Some(runtime.path().to_path_buf()), Some("org.example.MailCraft".into()), Some(settings.path().to_path_buf()));
    let (mut enabling, fake) = start(dir.path(), dir.path(), true);
    enabling.lock = lock.clone();
    let mut removing = PortalStart::new(fake.clone(), dir.path().to_path_buf());
    removing.lock = lock;
    // The removal's first look: off.
    assert_eq!(removing.read(), Ok(SignInStart::Off));
    // Another run asks for the entry, and the owner hasn't answered when the data is wiped.
    let thinking = fake.owner_thinks();
    assert_eq!(enabling.set(true), Ok(SignInStart::Asking));
    std::fs::remove_dir_all(settings.path()).unwrap();
    // The removal's last look still sees the request, and doesn't report it done.
    assert_eq!(removing.read(), Ok(SignInStart::Asking));
    drop(thinking);
    assert_eq!(enabling.answer(Duration::from_secs(20)), Ok(SignInStart::On));
    assert_eq!(removing.read(), Ok(SignInStart::On), "what the owner allowed is said, never taken for removed");
}
