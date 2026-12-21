// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Start MailCraft when the owner signs in (#1373): one entry in the owner's own list of programs
//! the system starts then (no administrator needed), naming this copy, with `--background`.
//!
//! On Windows it is one value, `MailCraft`, in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
//! Task Manager's Startup apps keeps its own on/off mark for that value in
//! `…\Explorer\StartupApproved\Run`: read, never written, so what the owner turned off there stays
//! off. Linux, the BSDs and macOS keep a file for each entry ([`crate::sign_in_files`]). Nothing
//! else is written, and nothing leaves the computer. A Flatpak has the desktop keep that file
//! ([`crate::sign_in_portal`]).
//!
//! The list is reached through [`RunKeys`], so that the tests never touch the real one.
// The registry's own words are Windows's; elsewhere only the tests read them.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::path::{Path, PathBuf};

use mailcraft_ui_egui::sign_in_start::{Host, SignInStart};

#[cfg(not(target_os = "windows"))]
use crate::sign_in_files::{self, EntryFile, Form};

/// The value's name in both keys.
pub const VALUE: &str = "MailCraft";
/// The argument a start at sign-in is given: into the tray, without the window.
pub const BACKGROUND: &str = "--background";
/// The `.msi`'s uninstall runs the program with this, as the owner, before it removes it: the
/// entry goes when it names the copy being removed (`packaging/windows/mailcraft.wxs`).
pub const FORGET: &str = "--forget-sign-in-start";

/// The system's list, as far as MailCraft has to do with it: its own entry, and the system's word
/// on it. `Ok(None)`: not there. What isn't said otherwise is as Windows has it.
pub trait RunKeys {
    /// Held while the value is read and changed, across processes: two MailCraft windows (on two
    /// mailboxes) and the uninstall take turns, so none writes over what another just did.
    type Held;
    fn hold(&self) -> std::io::Result<Self::Held>;
    /// The entry: `Run\MailCraft`, or the whole file.
    fn command(&self) -> std::io::Result<Option<String>>;
    fn set_command(&self, command: &str) -> std::io::Result<()>;
    /// Removing a value that isn't there is not an error.
    fn remove_command(&self) -> std::io::Result<()>;
    /// `StartupApproved\Run\MailCraft`, Task Manager's mark.
    fn approval(&self) -> std::io::Result<Option<Vec<u8>>> {
        Ok(None)
    }
    /// The entry that starts `exe`; `None` when it can't be put as one.
    fn wanted(&self, exe: &Path) -> Option<String> {
        command_line(exe)
    }
    /// The program an entry names.
    fn named(&self, entry: &str) -> Option<PathBuf> {
        program(entry)
    }
    fn same(&self, a: &Path, b: &Path) -> bool {
        a.as_os_str().to_string_lossy().eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    }
    /// The owner turned the entry off with the system's own tools.
    fn marked_off(&self, _entry: &str) -> std::io::Result<bool> {
        Ok(self.approval()?.is_some_and(|mark| turned_off(&mark)))
    }
    /// The same for a window that shows it, again and again, and must never wait: where asking the
    /// system takes a while, what it said a moment ago, or `None` while it hasn't said yet.
    fn shown_off(&self, entry: &str) -> std::io::Result<Option<bool>> {
        self.marked_off(entry).map(Some)
    }
    /// The hold does keep others out (a folder may not let itself be locked).
    fn alone(_held: &Self::Held) -> bool {
        true
    }
}

/// How long another process's hold is waited for.
const HOLD_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// `take` until it has the hold (`Some`). Waited for a little, never for ever: a change takes a
/// moment, and one held longer than this is given up with an error rather than keep the window
/// waiting.
pub fn wait_for<T>(mut take: impl FnMut() -> std::io::Result<Option<T>>) -> std::io::Result<T> {
    let waited = std::time::Instant::now();
    loop {
        match take()? {
            Some(held) => return Ok(held),
            None if waited.elapsed() < HOLD_WAIT => std::thread::sleep(std::time::Duration::from_millis(20)),
            None => return Err(std::io::Error::other("another MailCraft is changing the programs started at sign-in")),
        }
    }
}

/// The longest command Windows starts from the `Run` key, in UTF-16 units.
pub const LONGEST: usize = 260;

/// The command line for `exe`: the path in quotes (it may have spaces), then `--background`.
/// `None` for a path a command line can't carry as it is (a quote, a control character, not
/// Unicode) and for a command longer than Windows starts ([`LONGEST`]): nothing is written rather
/// than something that would start something else, or nothing.
pub fn command_line(exe: &Path) -> Option<String> {
    let path = exe.to_str()?;
    if path.is_empty() || path.chars().any(|c| c == '"' || c.is_control()) {
        return None;
    }
    let command = format!("\"{path}\" {BACKGROUND}");
    (command.encode_utf16().count() <= LONGEST).then_some(command)
}

/// The program a command line names: the quoted path, or the first word of an unquoted one.
pub fn program(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let path = match command.strip_prefix('"') {
        Some(rest) => rest.split_once('"').map(|(path, _)| path)?,
        None => command.split_whitespace().next()?,
    };
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// Task Manager's mark: the first byte's lowest bit set means turned off (`03…`, `07…`), clear
/// means on (`02…`, `06…`). A mark too short to say is taken as on: the entry is there.
pub fn turned_off(approval: &[u8]) -> bool {
    approval.first().is_some_and(|b| b & 1 == 1)
}

/// This copy's entry.
pub struct SignInStartList<K> {
    keys: K,
    exe: PathBuf,
}

impl<K: RunKeys> SignInStartList<K> {
    pub fn new(keys: K, exe: PathBuf) -> Self {
        Self { keys, exe }
    }

    fn state(&self) -> std::io::Result<SignInStart> {
        let Some(entry) = self.keys.command()? else { return Ok(SignInStart::Off) };
        Ok(match self.keys.shown_off(&entry)? {
            None => SignInStart::Asking,
            Some(true) => SignInStart::TurnedOffBySystem,
            Some(false) => SignInStart::On,
        })
    }

    /// At start: an entry that names a copy which is gone (`gone`: a portable copy that was moved,
    /// its drive still there) is made to name this one. One that names another copy still there,
    /// or on a drive that isn't (a USB stick taken out), is left alone, so two copies never take
    /// it from each other; Task Manager's mark is kept either way. So is one that isn't word for
    /// word what MailCraft writes: the owner wrote it, and may have named a mailbox in it.
    /// `Ok(true)`: it was rewritten.
    ///
    /// `gone` looks at the disk (a network drive can be slow to answer), so it is first asked
    /// before the list is held: most starts end there. When the entry is to be rewritten it is
    /// asked once more while held, with the entry read again, so that one the owner made again
    /// meanwhile (the same copy brought back and turned on again, the same words) stands. Anyone
    /// else waits for the hold a moment at most ([`RunKeys::hold`]).
    pub fn follow_moved_copy(&self, gone: impl Fn(&Path) -> bool) -> std::io::Result<bool> {
        let Some(command) = self.keys.command()? else { return Ok(false) };
        let wanted = self.keys.wanted(&self.exe).ok_or_else(|| std::io::Error::other("this copy's path can't be written as a command"))?;
        let Some(named) = self.keys.named(&command).filter(|named| self.keys.wanted(named).as_deref() == Some(command.as_str())) else {
            return Ok(false);
        };
        if self.keys.same(&named, &self.exe) || !gone(&named) {
            return Ok(false);
        }
        let held = self.keys.hold()?;
        // Nothing keeps another window from taking the entry out between the look below and the
        // write, which would put it back: not repaired then.
        if !K::alone(&held) {
            return Ok(false);
        }
        // Changed or removed meanwhile (the owner turned it off in another window), or naming a
        // copy that is back: left as it is.
        if self.keys.command()?.as_deref() != Some(command.as_str()) || !gone(&named) {
            return Ok(false);
        }
        self.keys.set_command(&wanted)?;
        self.kept(&wanted)?;
        Ok(true)
    }

    /// The command just written is the one the list holds.
    fn kept(&self, wanted: &str) -> std::io::Result<()> {
        match self.keys.command()? {
            Some(command) if command == wanted => Ok(()),
            _ => Err(std::io::Error::other("the entry wasn't kept")),
        }
    }

    /// What the list says of the command just written; `None` when it doesn't hold that one.
    fn written(&self, wanted: &str) -> std::io::Result<Option<SignInStart>> {
        let there = || Ok::<_, std::io::Error>(self.keys.command()?.as_deref() == Some(wanted));
        if !there()? {
            return Ok(None);
        }
        let off = self.keys.marked_off(wanted)?;
        // The mark is of the entry looked at: one another program put there meanwhile isn't.
        Ok(there()?.then_some(if off { SignInStart::TurnedOffBySystem } else { SignInStart::On }))
    }

    /// The entry as it was before a change that couldn't be confirmed. One that can be read now and
    /// isn't the command just `written` is left alone: a program that knows nothing of the hold put
    /// it there, or took it out.
    fn put_back(&self, written: &str, before: Option<&str>) -> std::io::Result<()> {
        if self.keys.command().is_ok_and(|now| now.as_deref() != Some(written)) {
            return Ok(());
        }
        match before {
            Some(command) => self.keys.set_command(command),
            None => self.keys.remove_command(),
        }
    }

    /// The `.msi`'s uninstall: the entry goes when it names this copy. `Ok(true)`: removed.
    pub fn forget_if_ours(&self) -> std::io::Result<bool> {
        let _held = self.keys.hold()?;
        match self.keys.command()?.and_then(|entry| self.keys.named(&entry)) {
            Some(named) if self.keys.same(&named, &self.exe) => self.keys.remove_command().map(|()| true),
            _ => Ok(false),
        }
    }
}

impl<K: RunKeys> Host for SignInStartList<K> {
    fn read(&self) -> Result<SignInStart, String> {
        self.state().map_err(|e| e.to_string())
    }

    fn set(&self, on: bool) -> Result<SignInStart, String> {
        let _held = self.keys.hold().map_err(|e| e.to_string())?;
        if on {
            let command = self.keys.wanted(&self.exe).ok_or_else(|| {
                "this copy of MailCraft is in a folder whose name can't be used, or is too long, or that won't be there at the next sign-in"
                    .to_string()
            })?;
            // The entry and the system's word on it are read first: while either can't be, nothing
            // is written. Nor is one the owner turned off with the system's own tools since the
            // window looked (where that is said in the entry itself, writing it would undo it).
            let before = self.keys.command().map_err(|e| e.to_string())?;
            let off = self.keys.marked_off(before.as_deref().unwrap_or_default()).map_err(|e| e.to_string())?;
            if off && before.is_some() {
                return Ok(SignInStart::TurnedOffBySystem);
            }
            self.keys.set_command(&command).map_err(|e| e.to_string())?;
            // Read back: what the list says is what the window shows.
            match self.written(&command) {
                Ok(Some(state)) => Ok(state),
                // Something else is there, or nothing: not MailCraft's to change.
                Ok(None) => Err("the entry wasn't kept".into()),
                // Written, but there is no telling what came of it: put back as it was, so that
                // an error never leaves MailCraft starting at sign-in.
                Err(e) => Err(match self.put_back(&command, before.as_deref()) {
                    Ok(()) => e.to_string(),
                    Err(undo) => {
                        format!("it was written, but couldn't be checked ({e}) or taken back ({undo}), so MailCraft may start when you sign in")
                    }
                }),
            }
        } else {
            self.keys.remove_command().map_err(|e| e.to_string())?;
            // The system said it is gone (or was never there): a list that can't be read back
            // just now doesn't make that a failure. One look decides: no later one can fail.
            match self.keys.command() {
                Ok(Some(_)) => Err("the entry is still there".into()),
                Ok(None) | Err(_) => Ok(SignInStart::Off),
            }
        }
    }
}

/// The owner's own registry.
#[cfg(target_os = "windows")]
pub struct Registry;

#[cfg(target_os = "windows")]
mod registry {
    use std::os::windows::fs::OpenOptionsExt as _;

    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE};

    use super::{Registry, RunKeys, VALUE};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    /// `GENERIC_WRITE | DELETE`, `FILE_FLAG_DELETE_ON_CLOSE`.
    const WRITE_AND_DELETE: u32 = 0x4000_0000 | 0x0001_0000;
    const DELETE_ON_CLOSE: u32 = 0x0400_0000;
    /// `ERROR_ACCESS_DENIED` (also said of a file just being deleted), `ERROR_SHARING_VIOLATION`.
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    /// Where Windows keeps the owner's folders, already expanded.
    const FOLDERS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders";

    fn absent<T>(e: std::io::Error) -> std::io::Result<Option<T>> {
        if e.kind() == std::io::ErrorKind::NotFound { Ok(None) } else { Err(e) }
    }

    /// The file at `path`, opened so that nobody else can open it and it goes when it is closed.
    pub fn exclusive(path: &std::path::Path) -> std::io::Result<std::fs::File> {
        let mut open = std::fs::OpenOptions::new();
        open.write(true).create(true).truncate(false).access_mode(WRITE_AND_DELETE).share_mode(0).custom_flags(DELETE_ON_CLOSE);
        let mut denied = None;
        super::wait_for(|| match open.open(path) {
            Ok(file) => Ok(Some(file)),
            Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) => {
                denied = None;
                Ok(None)
            }
            Err(e) if e.raw_os_error() == Some(ACCESS_DENIED) => {
                denied = Some(e);
                Ok(None)
            }
            Err(e) => Err(e),
        })
        // Denied to the end: not another window's hold, but a folder that can't be written to.
        .map_err(|e| denied.take().unwrap_or(e))
    }

    impl RunKeys for Registry {
        /// A file in the owner's local application data folder, which nobody else can open while
        /// it is held and which Windows deletes when it is closed, however the program ends:
        /// nothing stays behind (Remove MailCraft's data, the uninstall). The folder is read from
        /// the same hive as the list, not from the environment, so every process that changes
        /// this owner's entry holds the same file.
        type Held = std::fs::File;

        fn hold(&self) -> std::io::Result<std::fs::File> {
            let folders = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(FOLDERS, KEY_QUERY_VALUE)?;
            let local: String = folders.get_value("Local AppData")?;
            let local = std::path::PathBuf::from(local);
            if !local.is_absolute() {
                return Err(std::io::Error::other("the local application data folder isn't a full path"));
            }
            exclusive(&local.join("MailCraft-sign-in-start.lock"))
        }

        fn command(&self) -> std::io::Result<Option<String>> {
            let key = match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN, KEY_QUERY_VALUE) {
                Ok(key) => key,
                Err(e) => return absent(e),
            };
            key.get_value::<String, _>(VALUE).map(Some).or_else(absent)
        }

        fn set_command(&self, command: &str) -> std::io::Result<()> {
            // (The key is there on every Windows; made if an odd profile lacks it.)
            let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey_with_flags(RUN, KEY_SET_VALUE)?;
            key.set_value(VALUE, &command)
        }

        fn remove_command(&self) -> std::io::Result<()> {
            let key = match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN, KEY_SET_VALUE) {
                Ok(key) => key,
                Err(e) => return absent::<()>(e).map(|_| ()),
            };
            key.delete_value(VALUE).or_else(|e| absent::<()>(e).map(|_| ()))
        }

        fn approval(&self) -> std::io::Result<Option<Vec<u8>>> {
            let key = match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(APPROVED, KEY_QUERY_VALUE) {
                Ok(key) => key,
                Err(e) => return absent(e),
            };
            key.get_raw_value(VALUE).map(|v| Some(v.bytes.into_owned())).or_else(absent)
        }
    }
}

/// The system's own list for this account, and the program that is running as the next sign-in
/// finds it. `None` where MailCraft has no such list to keep an entry in.
#[cfg(target_os = "windows")]
fn system_list() -> Option<(Registry, PathBuf)> {
    Some((Registry, std::env::current_exe().ok()?))
}

#[cfg(target_os = "macos")]
fn system_list() -> Option<(EntryFile, PathBuf)> {
    let folder = sign_in_files::folder(Form::LaunchAgent, None, std::env::var_os("HOME").map(PathBuf::from))?;
    Some((EntryFile::with_switch(&folder, sign_in_files::login_items), std::env::current_exe().ok()?))
}

/// Not for a Flatpak, which asks the desktop instead ([`crate::sign_in_portal`]). An AppImage is
/// started by its image: the program inside runs from a place that is gone once it ends.
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
fn system_list() -> Option<(EntryFile, PathBuf)> {
    let named = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let folder = sign_in_files::folder(Form::Desktop, named("XDG_CONFIG_HOME"), named("HOME"))?;
    let exe = std::env::current_exe().ok()?;
    let exe = match sign_in_files::image(named("APPIMAGE"), named("APPDIR"), &exe) {
        // An AppImage with a folder of settings beside it is given that one for its own: the
        // desktop doesn't look there at sign-in, and what it does look at isn't said.
        Some(image) if sign_in_files::beside_image(&image, &folder) => return None,
        Some(image) => image,
        None => exe,
    };
    Some((EntryFile::new(&folder, Form::Desktop), exe))
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
)))]
fn system_list() -> Option<(EntryFile, PathBuf)> {
    None
}

/// A program that is known not to be at `path` any more (one that can't be looked at says
/// nothing), on a drive that is there (one taken out says nothing either).
#[cfg(target_os = "windows")]
fn gone(path: &Path) -> bool {
    matches!(path.try_exists(), Ok(false)) && path.ancestors().last().is_some_and(Path::exists)
}
#[cfg(not(target_os = "windows"))]
use sign_in_files::gone;

fn in_flatpak() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("FLATPAK_ID").is_some()
}

/// The host in a Flatpak: the desktop keeps the entry ([`crate::sign_in_portal`]).
#[cfg(target_os = "linux")]
fn flatpak() -> Option<Box<dyn Host>> {
    use crate::sign_in_portal::{Desktop, PortalStart, folder, lock_file};
    let named = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let lock = lock_file(named("XDG_RUNTIME_DIR"), std::env::var_os("FLATPAK_ID"), mailcraft_control_key::settings_dir());
    Some(Box::new(PortalStart::in_this_run(Desktop, folder(named("HOST_XDG_CONFIG_HOME"), named("HOME"))?, lock)))
}
#[cfg(not(target_os = "linux"))]
fn flatpak() -> Option<Box<dyn Host>> {
    None
}

/// The host for the window, in a run that keeps its settings (never the sample nor a run without
/// preferences), for the program that is running.
pub fn host(keeps_settings: bool) -> Option<Box<dyn Host>> {
    if !keeps_settings {
        return None;
    }
    if in_flatpak() {
        return flatpak();
    }
    let (keys, exe) = system_list()?;
    // A copy that was moved: its entry follows it. On a thread of its own, so the mailbox never
    // waits for it (it looks at the disk, and may wait for another window).
    if let Some((list, exe)) = system_list() {
        let moved = SignInStartList::new(list, exe);
        let followed = std::thread::Builder::new().name("sign-in-start".into()).spawn(move || match moved.follow_moved_copy(gone) {
            Ok(true) => log::info!("the entry in the programs started at sign-in now names this copy"),
            Ok(false) => {}
            Err(e) => log::warn!("the programs started at sign-in couldn't be checked: {e}"),
        });
        if let Err(e) = followed {
            log::warn!("the programs started at sign-in couldn't be checked: {e}");
        }
    }
    Some(Box::new(SignInStartList::new(keys, exe)))
}

/// The list for Remove MailCraft's data alone, in a run that doesn't offer the option (the
/// sample with preferences): no repair at start, and the window only ever asks it to remove.
pub fn removal() -> Option<Box<dyn Host>> {
    if in_flatpak() {
        return flatpak();
    }
    let (keys, exe) = system_list()?;
    Some(Box::new(SignInStartList::new(keys, exe)))
}

/// `mailcraft --forget-sign-in-start`, from the `.msi`'s uninstall. The exit code says nothing
/// went wrong (0) or what did (1); the uninstall goes on either way.
pub fn forget_at_uninstall() -> i32 {
    let Some((keys, exe)) = system_list() else { return 0 };
    match SignInStartList::new(keys, exe).forget_if_ours() {
        Ok(_) => 0,
        Err(_) => 1,
    }
}

#[cfg(test)]
#[path = "sign_in_start_tests.rs"]
mod tests;
