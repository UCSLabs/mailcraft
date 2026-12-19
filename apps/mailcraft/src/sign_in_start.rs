// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Start MailCraft when the owner signs in to Windows (#1373): one value, `MailCraft`, in the
//! owner's own `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (no administrator needed),
//! naming this copy, quoted, with `--background`. Task Manager's Startup apps keeps its own on/off
//! mark for that value in `…\Explorer\StartupApproved\Run`: read, never written, so what the owner
//! turned off there stays off. Nothing else is written, and nothing leaves the computer.
//!
//! The keys are reached through [`RunKeys`], so that the tests never touch the real registry.
// Elsewhere only the tests and `--forget-sign-in-start` reach the list: it is Windows's alone.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::path::{Path, PathBuf};

use mailcraft_ui_egui::sign_in_start::{Host, SignInStart};

/// The value's name in both keys.
pub const VALUE: &str = "MailCraft";
/// The argument a start at sign-in is given: into the tray, without the window.
pub const BACKGROUND: &str = "--background";
/// The `.msi`'s uninstall runs the program with this, as the owner, before it removes it: the
/// entry goes when it names the copy being removed (`packaging/windows/mailcraft.wxs`).
pub const FORGET: &str = "--forget-sign-in-start";

/// The two values MailCraft has to do with. `Ok(None)`: not there.
pub trait RunKeys {
    /// Held while the value is read and changed, across processes: two MailCraft windows (on two
    /// mailboxes) and the uninstall take turns, so none writes over what another just did.
    type Held;
    fn hold(&self) -> std::io::Result<Self::Held>;
    /// `Run\MailCraft`.
    fn command(&self) -> std::io::Result<Option<String>>;
    fn set_command(&self, command: &str) -> std::io::Result<()>;
    /// Removing a value that isn't there is not an error.
    fn remove_command(&self) -> std::io::Result<()>;
    /// `StartupApproved\Run\MailCraft`, Task Manager's mark.
    fn approval(&self) -> std::io::Result<Option<Vec<u8>>>;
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

fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().to_string_lossy().eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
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
        if self.keys.command()?.is_none() {
            return Ok(SignInStart::Off);
        }
        Ok(match self.keys.approval()? {
            Some(mark) if turned_off(&mark) => SignInStart::TurnedOffBySystem,
            _ => SignInStart::On,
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
        let wanted = command_line(&self.exe).ok_or_else(|| std::io::Error::other("this copy's path can't be written as a command"))?;
        let Some(named) = program(&command).filter(|named| command_line(named).as_deref() == Some(command.as_str())) else { return Ok(false) };
        if same(&named, &self.exe) || !gone(&named) {
            return Ok(false);
        }
        let _held = self.keys.hold()?;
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
        if self.keys.command()?.as_deref() != Some(wanted) {
            return Ok(None);
        }
        Ok(Some(self.state()?).filter(|state| *state != SignInStart::Off))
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
        match self.keys.command()?.as_deref().and_then(program) {
            Some(named) if same(&named, &self.exe) => self.keys.remove_command().map(|()| true),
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
            let command = command_line(&self.exe)
                .ok_or_else(|| "this copy of MailCraft is in a folder whose name can't be used, or is too long".to_string())?;
            // Both keys are read first: while either can't be, nothing is written.
            let before = self.keys.command().map_err(|e| e.to_string())?;
            self.keys.approval().map_err(|e| e.to_string())?;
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
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE};

    use super::{Registry, RunKeys, VALUE};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    /// How long another process's hold is waited for.
    const HOLD_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
    /// Where Windows keeps the owner's folders, already expanded.
    const FOLDERS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders";

    fn absent<T>(e: std::io::Error) -> std::io::Result<Option<T>> {
        if e.kind() == std::io::ErrorKind::NotFound { Ok(None) } else { Err(e) }
    }

    impl RunKeys for Registry {
        /// A file in the owner's local application data folder, locked while held (unlocked
        /// when closed). The folder is read from the same hive as the list, not from the
        /// environment, so every process that changes this owner's entry locks the same file.
        type Held = std::fs::File;

        fn hold(&self) -> std::io::Result<std::fs::File> {
            let folders = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(FOLDERS, KEY_QUERY_VALUE)?;
            let local: String = folders.get_value("Local AppData")?;
            let local = std::path::PathBuf::from(local);
            if !local.is_absolute() {
                return Err(std::io::Error::other("the local application data folder isn't a full path"));
            }
            let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(local.join("MailCraft-sign-in-start.lock"))?;
            // Waited for a little, never for ever: a change takes a moment, and one held longer
            // than this is given up with an error rather than keep the window waiting.
            let waited = std::time::Instant::now();
            loop {
                match file.try_lock() {
                    Ok(()) => return Ok(file),
                    Err(std::fs::TryLockError::WouldBlock) if waited.elapsed() < HOLD_WAIT => {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    Err(std::fs::TryLockError::WouldBlock) => {
                        return Err(std::io::Error::other("another MailCraft is changing the programs started at sign-in"));
                    }
                    Err(std::fs::TryLockError::Error(e)) => return Err(e),
                }
            }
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

/// The host for the window: on Windows, in a run that keeps its settings (never the sample nor
/// a run without preferences), for the program that is running.
pub fn host(keeps_settings: bool) -> Option<Box<dyn Host>> {
    #[cfg(target_os = "windows")]
    if keeps_settings {
        let exe = std::env::current_exe().ok()?;
        // A portable copy that was moved: its entry follows it. On a thread of its own, so the
        // mailbox never waits for it (it looks at the disk, and may wait for another window).
        // Gone: known not to be there (one that can't be looked at says nothing), on a drive that
        // is (one taken out says nothing either).
        let moved = SignInStartList::new(Registry, exe.clone());
        let followed = std::thread::Builder::new().name("sign-in-start".into()).spawn(move || {
            let gone = |p: &Path| matches!(p.try_exists(), Ok(false)) && p.ancestors().last().is_some_and(Path::exists);
            match moved.follow_moved_copy(gone) {
                Ok(true) => log::info!("the entry in the programs started at sign-in now names this copy"),
                Ok(false) => {}
                Err(e) => log::warn!("the programs started at sign-in couldn't be checked: {e}"),
            }
        });
        if let Err(e) = followed {
            log::warn!("the programs started at sign-in couldn't be checked: {e}");
        }
        return Some(Box::new(SignInStartList::new(Registry, exe)));
    }
    let _ = keeps_settings;
    None
}

/// The list for Remove MailCraft's data alone, in a run that doesn't offer the option (the
/// sample with preferences): no repair at start, and the window only ever asks it to remove.
pub fn removal() -> Option<Box<dyn Host>> {
    #[cfg(target_os = "windows")]
    {
        let exe = std::env::current_exe().ok()?;
        Some(Box::new(SignInStartList::new(Registry, exe)))
    }
    #[cfg(not(target_os = "windows"))]
    None
}

/// `mailcraft --forget-sign-in-start`, from the `.msi`'s uninstall. The exit code says nothing
/// went wrong (0) or what did (1); the uninstall goes on either way.
#[cfg(target_os = "windows")]
pub fn forget_at_uninstall() -> i32 {
    let Ok(exe) = std::env::current_exe() else { return 1 };
    match SignInStartList::new(Registry, exe).forget_if_ours() {
        Ok(_) => 0,
        Err(_) => 1,
    }
}

#[cfg(not(target_os = "windows"))]
pub fn forget_at_uninstall() -> i32 {
    0
}

#[cfg(test)]
#[path = "sign_in_start_tests.rs"]
mod tests;
