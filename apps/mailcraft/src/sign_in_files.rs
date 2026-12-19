// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The entry of [`crate::sign_in_start`] where the system's list of programs started at sign-in is
//! a folder of files (#1373), one file of our own in it and nothing else:
//!
//! - Linux and the BSDs: `$XDG_CONFIG_HOME/autostart/io.github.billsecond.mailcraft.desktop`, as
//!   the Desktop Application Autostart Specification has it. A desktop's own tools turn an entry
//!   off with a line in that file (`Hidden=true`, or GNOME's `X-GNOME-Autostart-enabled=false`):
//!   read, and never taken out again by MailCraft. `TryExec` has the desktop pass the entry over
//!   once the program is uninstalled.
//! - macOS: a launch agent, `~/Library/LaunchAgents/io.github.billsecond.mailcraft.plist`, listed
//!   in System Settings › General › Login Items. (The newer `SMAppService` starts an app without
//!   arguments and needs a framework this program has no safe bindings to.) The switch there is
//!   kept by the system, out of the file: the system is asked how it stands ([`login_items`]), and
//!   MailCraft never changes it.
//!
//! Both are written and read on every system by the tests, in a temporary folder.
#![cfg_attr(any(target_os = "windows", target_arch = "wasm32"), allow(dead_code))]

use std::io::{Error, ErrorKind, Read as _, Result};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::sign_in_start::{BACKGROUND, RunKeys};

/// The longest entry read: ours is a few hundred bytes, and the file may be anybody's.
const LONGEST_FILE: u64 = 64 * 1024;

/// How the system writes an entry down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// An XDG autostart entry (Linux and the BSDs).
    Desktop,
    /// A launch agent (macOS).
    LaunchAgent,
}

/// One entry, a file of its own.
pub struct EntryFile {
    path: PathBuf,
    form: Form,
    switch: Option<Switch>,
}

/// Whether the system's own switch for the entry at this path is off; `None` when the system can't
/// say.
type AskSwitch = fn(&Path) -> Option<bool>;

/// A switch the system keeps out of the entry, and what it last said of it: asking takes a program
/// of the system's a moment.
struct Switch {
    ask: AskSwitch,
    said: Arc<Mutex<Said>>,
}

#[derive(Default)]
struct Said {
    off: Option<(bool, Instant)>,
    asking: bool,
}

/// How long what the system said may be shown while it is asked again.
const SAID_LASTS: Duration = Duration::from_secs(10);

impl Switch {
    /// Asked now. A system that can't say counts as on: the entry is there, and writing it
    /// doesn't move the switch.
    fn now(&self, path: &Path) -> bool {
        let off = (self.ask)(path).unwrap_or(false);
        self.said.lock().unwrap_or_else(PoisonError::into_inner).off = Some((off, Instant::now()));
        off
    }

    /// What was said a moment ago, asked again meanwhile on a thread of its own, so that a window
    /// that shows it never stutters; asked now when that was too long ago, or never.
    fn lately(&self, path: &Path) -> bool {
        let mut said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        let Some((off, _)) = said.off.filter(|(_, at)| at.elapsed() < SAID_LASTS) else {
            drop(said);
            return self.now(path);
        };
        if !said.asking {
            let (ask, shared, path) = (self.ask, self.said.clone(), path.to_path_buf());
            said.asking = std::thread::Builder::new()
                .name("login-items".into())
                .spawn(move || {
                    let off = ask(&path).unwrap_or(false);
                    let mut said = shared.lock().unwrap_or_else(PoisonError::into_inner);
                    said.off = Some((off, Instant::now()));
                    said.asking = false;
                })
                .is_ok();
        }
        off
    }
}

impl EntryFile {
    /// The entry in `folder`, the system's list.
    pub fn new(folder: &Path, form: Form) -> Self {
        let ext = match form {
            Form::Desktop => "desktop",
            Form::LaunchAgent => "plist",
        };
        Self { path: folder.join(format!("{}.{ext}", crate::APP_ID)), form, switch: None }
    }

    /// A launch agent in `folder`, with the system's switch for it.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn with_switch(folder: &Path, ask: AskSwitch) -> Self {
        Self { switch: Some(Switch { ask, said: Arc::default() }), ..Self::new(folder, Form::LaunchAgent) }
    }

    fn folder(&self) -> Result<&Path> {
        self.path.parent().ok_or_else(|| Error::from(ErrorKind::InvalidInput))
    }
}

/// Where the owner's own list is: `None` when the system doesn't say where their folders are.
/// `config` and `home` are `$XDG_CONFIG_HOME` and `$HOME`; only full paths count, as the XDG Base
/// Directory Specification has it.
pub fn folder(form: Form, config: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    let full = |p: Option<PathBuf>| p.filter(|p| p.is_absolute());
    match form {
        Form::Desktop => full(config).or_else(|| full(home).map(|h| h.join(".config"))).map(|c| c.join("autostart")),
        Form::LaunchAgent => full(home).map(|h| h.join("Library").join("LaunchAgents")),
    }
}

/// The path as an entry can carry it: a full one, Unicode, without control characters, nor what a
/// desktop entry's quoting would need escaped twice over (a quote, a backtick, a dollar sign, a
/// backslash). Refused rather than written as something that could start something else.
fn plain(exe: &Path, form: Form) -> Option<&str> {
    let path = exe.to_str()?;
    let odd = |c: char| c.is_control() || form == Form::Desktop && matches!(c, '"' | '`' | '$' | '\\');
    (!path.is_empty() && !path.chars().any(odd)).then_some(path)
}

/// A program path that won't be there at the next sign-in: macOS runs an app that wasn't moved out
/// of its download from a copy made for that one run (App Translocation), and a disk image goes
/// away when it is ejected.
fn passing(exe: &Path) -> bool {
    exe.starts_with("/Volumes") || exe.components().any(|part| part.as_os_str() == "AppTranslocation")
}

fn desktop_entry(path: &str) -> String {
    // In `Exec` a percent sign starts a field code, and two stand for one; `TryExec` has none.
    let quoted = path.replace('%', "%%");
    format!(
        "[Desktop Entry]\nType=Application\nName=MailCraft\nExec=\"{quoted}\" {BACKGROUND}\nTryExec={path}\nIcon={}\nTerminal=false\nStartupNotify=false\n",
        crate::APP_ID
    )
}

fn launch_agent(path: &str) -> String {
    let id = crate::APP_ID;
    let path = path.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{id}</string>
  <key>AssociatedBundleIdentifiers</key>
  <string>{id}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{path}</string>
    <string>{BACKGROUND}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
  <key>ProcessType</key>
  <string>Interactive</string>
</dict>
</plist>
"#
    )
}

/// A desktop entry the desktop's own tools turned off.
pub fn desktop_entry_off(entry: &str) -> bool {
    let mut ours = false;
    for line in entry.lines().map(str::trim) {
        if line.starts_with('[') {
            ours = line == "[Desktop Entry]";
        } else if ours && let Some((key, value)) = line.split_once('=') {
            let is = |wanted: &str| value.trim().eq_ignore_ascii_case(wanted);
            match key.trim() {
                "Hidden" if is("true") => return true,
                "X-GNOME-Autostart-enabled" if is("false") => return true,
                _ => {}
            }
        }
    }
    false
}

impl RunKeys for EntryFile {
    /// The folder itself, locked while held (unlocked when closed): no file is left behind.
    /// `None` where it can't be: an entry is replaced whole all the same.
    type Held = Option<std::fs::File>;

    fn hold(&self) -> Result<Self::Held> {
        let folder = self.folder()?;
        mailcraft_engine::store::create_private_dir_all(folder)?;
        let Ok(file) = std::fs::File::open(folder) else { return Ok(None) };
        crate::sign_in_start::wait_for(|| match file.try_lock() {
            Ok(()) => Ok(Some(true)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            // A file system or a system that has no such locks.
            Err(std::fs::TryLockError::Error(e)) => {
                log::debug!("the programs started at sign-in couldn't be locked: {e}");
                Ok(Some(false))
            }
        })
        .map(|locked| locked.then_some(file))
    }

    /// The whole entry.
    fn command(&self) -> Result<Option<String>> {
        let file = match std::fs::File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut entry = String::new();
        file.take(LONGEST_FILE.saturating_add(1)).read_to_string(&mut entry)?;
        if u64::try_from(entry.len()).unwrap_or(u64::MAX) > LONGEST_FILE {
            return Err(Error::new(ErrorKind::InvalidData, "the entry is too long"));
        }
        Ok(Some(entry))
    }

    fn set_command(&self, entry: &str) -> Result<()> {
        // A link is the owner's own arrangement (a folder of settings kept elsewhere): replacing
        // it would undo that behind their back.
        if std::fs::symlink_metadata(&self.path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(Error::other("the entry is a link to another file"));
        }
        mailcraft_engine::store::create_private_dir_all(self.folder()?)?;
        mailcraft_engine::store::write_atomic(&self.path, entry.as_bytes())
    }

    fn remove_command(&self) -> Result<()> {
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    fn wanted(&self, exe: &Path) -> Option<String> {
        if !exe.is_absolute() || self.form == Form::LaunchAgent && passing(exe) {
            return None;
        }
        let path = plain(exe, self.form)?;
        Some(match self.form {
            Form::Desktop => desktop_entry(path),
            Form::LaunchAgent => launch_agent(path),
        })
    }

    fn named(&self, entry: &str) -> Option<PathBuf> {
        let path = match self.form {
            Form::Desktop => {
                let exec = entry.lines().find_map(|line| line.strip_prefix("Exec=\""))?;
                exec.split_once('"')?.0.replace("%%", "%")
            }
            Form::LaunchAgent => {
                let arguments = entry.split_once("<key>ProgramArguments</key>")?.1;
                let first = arguments.split_once("<string>")?.1.split_once("</string>")?.0;
                first.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
            }
        };
        (!path.is_empty()).then(|| PathBuf::from(path))
    }

    fn same(&self, a: &Path, b: &Path) -> bool {
        a == b
    }

    fn marked_off(&self, entry: &str) -> Result<bool> {
        Ok(match &self.switch {
            Some(switch) => !entry.is_empty() && switch.now(&self.path),
            None => self.form == Form::Desktop && desktop_entry_off(entry),
        })
    }

    fn shown_off(&self, entry: &str) -> Result<bool> {
        match &self.switch {
            Some(switch) => Ok(!entry.is_empty() && switch.lately(&self.path)),
            None => self.marked_off(entry),
        }
    }
}

/// The number the system answered with (`SMAppServiceStatus`): 2, "requires approval", is an entry
/// the owner turned off in Login Items. Anything that isn't one of its numbers says nothing.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn switched_off(answer: &str) -> Option<bool> {
    match answer.trim() {
        "2" => Some(true),
        "0" | "1" | "3" => Some(false),
        _ => None,
    }
}

/// The switch in System Settings › General › Login Items for the launch agent at `path`, asked of
/// `SMAppService.statusForLegacyURL` (macOS 13, where that switch came in). There are no safe
/// bindings to it, so the system's own script runner asks: a fixed script, the path handed over as
/// an argument, never as part of it.
#[cfg(target_os = "macos")]
pub fn login_items(path: &Path) -> Option<bool> {
    const SCRIPT: &str = "ObjC.import('ServiceManagement'); \
        function run(argv) { return $.SMAppService.statusForLegacyURL($.NSURL.fileURLWithPath($(argv[0]))); }";
    const WAIT: Duration = Duration::from_secs(3);
    let mut asked = std::process::Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", SCRIPT])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let since = Instant::now();
    // (A number is all it prints: the pipe never fills up.)
    while asked.try_wait().ok()?.is_none() {
        if since.elapsed() > WAIT {
            let _ = asked.kill();
            let _ = asked.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut answer = String::new();
    asked.stdout.take()?.take(64).read_to_string(&mut answer).ok()?;
    let off = switched_off(&answer);
    if off.is_none() {
        log::debug!("macOS didn't say how the switch in Login Items stands");
    }
    off
}

/// A program that isn't at `path` any more, as far as that can be told: one on a drive or a share
/// that isn't connected now says nothing (these are where Unix systems put them).
pub fn gone(path: &Path) -> bool {
    let elsewhere = ["/media", "/run/media", "/mnt", "/Volumes", "/net"].iter().any(|mounts| path.starts_with(mounts));
    !elsewhere && matches!(path.try_exists(), Ok(false))
}

#[cfg(test)]
#[path = "sign_in_files_tests.rs"]
mod tests;
