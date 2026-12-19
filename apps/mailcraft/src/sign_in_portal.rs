// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Start MailCraft at sign-in from a Flatpak (#1373). The sandbox can't write to the desktop's list
//! of startup programs, so the desktop is asked to keep the entry, through the XDG desktop portal's
//! `org.freedesktop.portal.Background`: it writes `autostart/io.github.billsecond.mailcraft.desktop`
//! in the owner's own settings folder, which starts this Flatpak with `--background`, or removes it.
//!
//! The portal has no way to ask how things stand, so the entry itself is read: the Flatpak may read
//! that one folder and nothing beside it, and never writes there. An entry the desktop's own tools
//! turned off is seen that way, and is never asked for again from here. The folder is only in the
//! sandbox when it was there as MailCraft started; until the next start, what the portal answered
//! counts instead.
//!
//! The entry names the Flatpak, not a file, so there is no moved copy to follow.

use std::cell::Cell;
use std::path::PathBuf;

use mailcraft_ui_egui::sign_in_start::{Host, SignInStart};

use crate::sign_in_files::{EntryFile, Form, desktop_entry_off};
use crate::sign_in_start::RunKeys as _;

/// Asks the desktop for the entry (`true`) or for its removal, and says whether MailCraft is
/// started at sign-in afterwards.
pub trait Portal {
    fn autostart(&self, on: bool) -> Result<bool, String>;
}

pub struct PortalStart<P> {
    portal: P,
    /// The desktop's list, as the sandbox sees it.
    folder: PathBuf,
    /// What the portal last answered in this run.
    answered: Cell<Option<bool>>,
}

impl<P: Portal> PortalStart<P> {
    pub fn new(portal: P, folder: PathBuf) -> Self {
        Self { portal, folder, answered: Cell::new(None) }
    }
}

impl<P: Portal> Host for PortalStart<P> {
    fn read(&self) -> Result<SignInStart, String> {
        if !self.folder.is_dir() {
            return Ok(if self.answered.get() == Some(true) { SignInStart::On } else { SignInStart::Off });
        }
        let entry = EntryFile::new(&self.folder, Form::Desktop).command().map_err(|e| e.to_string())?;
        Ok(match entry {
            None => SignInStart::Off,
            Some(entry) if desktop_entry_off(&entry) => SignInStart::TurnedOffBySystem,
            Some(_) => SignInStart::On,
        })
    }

    fn set(&self, on: bool) -> Result<SignInStart, String> {
        // The portal writes the entry anew, which would undo what the owner turned off: looked at
        // once more just before, and nothing is asked for while it can't be read.
        if on && self.read()? == SignInStart::TurnedOffBySystem {
            return Ok(SignInStart::TurnedOffBySystem);
        }
        let starts = self.portal.autostart(on)?;
        self.answered.set(Some(starts));
        match (on, starts) {
            (true, true) => Ok(SignInStart::On),
            (false, false) => Ok(SignInStart::Off),
            (true, false) => Err("the desktop doesn't let MailCraft run in the background".into()),
            (false, true) => Err("the entry is still there".into()),
        }
    }
}

/// Where the desktop keeps its list, seen from the sandbox, whose own `XDG_CONFIG_HOME` is a folder
/// of the Flatpak's: `host` and `home` are `$HOST_XDG_CONFIG_HOME` and `$HOME`.
pub fn folder(host: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    crate::sign_in_files::folder(Form::Desktop, host, home)
}

#[cfg(target_os = "linux")]
pub use bus::Desktop;

#[cfg(target_os = "linux")]
mod bus {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use zbus::blocking::{Connection, Proxy, connection};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    use super::Portal;
    use crate::sign_in_start::BACKGROUND;

    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
    const ASKING: &str = "org.freedesktop.portal.Background";
    const REQUEST: &str = "org.freedesktop.portal.Request";
    /// The program in the Flatpak, as its manifest's `command`.
    const COMMAND: &str = "mailcraft";
    /// How long one call may take, and how long the window waits for the answer in all. (The
    /// desktop answers at once, unless the owner has told it to ask them every time.)
    const CALL_TIMEOUT: Duration = Duration::from_secs(2);
    const ANSWER_WAIT: Duration = Duration::from_secs(5);

    /// The desktop this session runs on.
    pub struct Desktop;

    impl Portal for Desktop {
        /// On a thread of its own: a desktop that doesn't answer never holds the window for long.
        fn autostart(&self, on: bool) -> Result<bool, String> {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::Builder::new()
                .name("sign-in-start".into())
                .spawn(move || {
                    let _ = tx.send(ask(on).map_err(|e| e.to_string()));
                })
                .map_err(|e| e.to_string())?;
            rx.recv_timeout(ANSWER_WAIT).map_err(|_| "the desktop didn't answer in time".to_string())?
        }
    }

    /// The path the portal answers a request at: made of the connection's name and our token, so it
    /// can be listened to before the request is made.
    pub fn request_path(sender: &str, token: &str) -> String {
        format!("{PORTAL_PATH}/request/{}/{token}", sender.trim_start_matches(':').replace('.', "_"))
    }

    fn portal_proxy<'a>(bus: &Connection, path: String, interface: &'static str) -> zbus::Result<Proxy<'a>> {
        zbus::blocking::proxy::Builder::new(bus)
            .destination(PORTAL)?
            .path(path)?
            .interface(interface)?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
    }

    fn ask(on: bool) -> zbus::Result<bool> {
        static ASKED: AtomicU32 = AtomicU32::new(0);
        let bus = connection::Builder::session()?.method_timeout(CALL_TIMEOUT).build()?;
        let token = format!("mailcraft_{}_{}", std::process::id(), ASKED.fetch_add(1, Ordering::Relaxed));
        let sender = bus.unique_name().map(|name| name.to_string()).unwrap_or_default();
        let request = portal_proxy(&bus, request_path(&sender, &token), REQUEST)?;
        let mut answers = request.receive_signal("Response")?;
        let options: HashMap<&str, Value<'_>> = HashMap::from([
            ("handle_token", Value::from(token.as_str())),
            ("autostart", Value::from(on)),
            ("commandline", Value::from(vec![COMMAND, BACKGROUND])),
        ]);
        let portal = portal_proxy(&bus, PORTAL_PATH.to_string(), ASKING)?;
        let _handle: OwnedObjectPath = portal.call("RequestBackground", &("", options))?;
        let answer = answers.next().ok_or_else(|| zbus::Error::Failure("the desktop didn't answer".into()))?;
        // (The first number only says whether running in the background is allowed, which the
        // second part tells apart from what became of the entry.)
        let (_, results): (u32, HashMap<String, OwnedValue>) = answer.body().deserialize()?;
        match results.get("autostart").map(|value| &**value) {
            Some(Value::Bool(starts)) => Ok(*starts),
            _ => Err(zbus::Error::Failure("the desktop's answer doesn't say".into())),
        }
    }
}

#[cfg(test)]
#[path = "sign_in_portal_tests.rs"]
mod tests;
