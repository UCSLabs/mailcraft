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

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use mailcraft_ui_egui::sign_in_start::{Host, SignInStart};

use crate::sign_in_files::{EntryFile, Form, desktop_entry_off};
use crate::sign_in_start::RunKeys as _;

/// Asks the desktop for the entry (`true`) or for its removal, waits for the answer, and says
/// whether MailCraft is started at sign-in afterwards.
pub trait Portal {
    fn autostart(&self, on: bool) -> Result<bool, String>;
}

/// What the desktop is asked, one request after the other on a thread of its own.
#[derive(Default)]
struct Asked {
    /// The change wanted last, until the thread takes it up: an earlier one it hasn't come to yet
    /// is dropped, one the desktop is being asked for is settled first.
    wish: Option<bool>,
    running: bool,
    /// What came of the last one: an error stays until a change goes through, and while the list
    /// is out of sight it is what a reading says.
    done: Option<Result<SignInStart, String>>,
    /// What the portal last answered in this run.
    starts: Option<bool>,
}

#[derive(Default)]
struct Shared {
    asked: Mutex<Asked>,
    settled: Condvar,
}

impl Shared {
    fn asked(&self) -> MutexGuard<'_, Asked> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct PortalStart<P> {
    portal: Arc<P>,
    /// The desktop's list, as the sandbox sees it.
    folder: PathBuf,
    shared: Arc<Shared>,
    /// A file in the settings folder, locked while the portal is asked: every run of MailCraft
    /// (the sample with preferences, which removes the entry with the owner's data, included)
    /// waits for another's request, and a reading there says it is still being asked.
    lock: Option<PathBuf>,
}

impl<P: Portal + Send + Sync + 'static> PortalStart<P> {
    /// A host of its own, with requests no other shares.
    #[cfg(test)]
    pub fn new(portal: P, folder: PathBuf) -> Self {
        Self { portal: Arc::new(portal), folder, shared: Arc::default(), lock: None }
    }

    /// The host of every window in this run: they ask through the same requests, so a removal in
    /// one waits for an enable another is still asking the owner about, and is never told it is
    /// done before the owner's Allow writes the entry.
    pub fn in_this_run(portal: P, folder: PathBuf, lock: Option<PathBuf>) -> Self {
        static RUN: OnceLock<Arc<Shared>> = OnceLock::new();
        Self { portal: Arc::new(portal), folder, shared: RUN.get_or_init(Arc::default).clone(), lock }
    }
}

/// Where the lock of [`PortalStart::lock`] is kept: the folder Flatpak shares between every run
/// of the app (`$XDG_RUNTIME_DIR/app/$FLATPAK_ID`), out of the folders a removal of MailCraft's
/// data wipes, so a request still being asked about stays seen through the wipe. Only where
/// that folder isn't known, the settings folder.
pub fn lock_file(runtime: Option<PathBuf>, app: Option<std::ffi::OsString>, settings: Option<PathBuf>) -> Option<PathBuf> {
    let shared = runtime.zip(app).map(|(runtime, app)| runtime.join("app").join(app)).filter(|shared| shared.is_dir());
    Some(shared.or(settings)?.join("sign-in-start.lock"))
}

/// The lock of [`PortalStart::lock`], taken when a change is asked for, before the window goes
/// on: a run that reads after that is told it is being asked. `held` says it is already had;
/// otherwise another run holds it, and the request's own thread waits for it. Until the request
/// is settled, waiting included, it is also marked in a second file every run with a request
/// shares (`waiting`), so no reading elsewhere takes it for done while the lock passes from one
/// run to the next. A lock that can't be had at all is an error, and nothing is asked.
struct Lock {
    file: std::fs::File,
    held: bool,
    _waiting: std::fs::File,
}

fn open(path: &Path, create: bool) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().read(true).write(true).create(create).truncate(false).open(path)
}

fn waiting(lock: &Path) -> PathBuf {
    lock.with_extension("waiting")
}

fn take(lock: Option<&Path>) -> Result<Option<Lock>, String> {
    let Some(lock) = lock else {
        return Ok(None);
    };
    // Marked first, so there is no moment when the request is in neither file.
    let marked = open(&waiting(lock), true).map_err(|e| e.to_string())?;
    marked.lock_shared().map_err(|e| e.to_string())?;
    let file = open(lock, true).map_err(|e| e.to_string())?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lock { file, held: true, _waiting: marked })),
        Err(std::fs::TryLockError::WouldBlock) => Ok(Some(Lock { file, held: false, _waiting: marked })),
        Err(std::fs::TryLockError::Error(why)) => Err(why.to_string()),
    }
}

/// Another run is asking the portal just now, or has a request waiting to.
fn asked_elsewhere(lock: Option<&Path>) -> bool {
    let Some(lock) = lock else {
        return false;
    };
    let busy = |path: &Path| open(path, false).is_ok_and(|file| matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
    busy(&waiting(lock)) || busy(lock)
}

/// How things stand in the list, or `None` when the sandbox doesn't see it.
fn listed(folder: &Path) -> Result<Option<SignInStart>, String> {
    if !folder.is_dir() {
        return Ok(None);
    }
    let entry = EntryFile::new(folder, Form::Desktop).command().map_err(|e| e.to_string())?;
    Ok(Some(match entry {
        None => SignInStart::Off,
        Some(entry) if desktop_entry_off(&entry) => SignInStart::TurnedOffBySystem,
        Some(_) => SignInStart::On,
    }))
}

/// One change, start to end.
fn carry_out(portal: &impl Portal, folder: &Path, shared: &Shared, on: bool) -> Result<SignInStart, String> {
    // The portal writes the entry anew, which would undo what the owner turned off: looked at
    // once more just before, and nothing is asked for while it can't be read.
    if on && listed(folder)? == Some(SignInStart::TurnedOffBySystem) {
        return Ok(SignInStart::TurnedOffBySystem);
    }
    let starts = portal.autostart(on);
    {
        let mut asked = shared.asked();
        match &starts {
            Ok(starts) => asked.starts = Some(*starts),
            // It may have been done without our hearing of it (or yet be, once the owner answers
            // a question left open): no longer known to be off.
            Err(_) => asked.starts = asked.starts.filter(|starts| *starts),
        }
    }
    let starts = starts?;
    match (on, starts) {
        (true, true) => Ok(SignInStart::On),
        // The desktop answers "not started" when the removal failed too: where the list is in
        // sight, the entry itself says, on or turned off.
        (false, false) if matches!(listed(folder)?, Some(SignInStart::On | SignInStart::TurnedOffBySystem)) => Err("the entry is still there".into()),
        (false, false) => Ok(SignInStart::Off),
        (true, false) => Err("the desktop doesn't let MailCraft run in the background".into()),
        (false, true) => Err("the entry is still there".into()),
    }
}

impl<P: Portal + Send + Sync + 'static> Host for PortalStart<P> {
    fn read(&self) -> Result<SignInStart, String> {
        let (starts, failed) = {
            let asked = self.shared.asked();
            if asked.running || asked_elsewhere(self.lock.as_deref()) {
                return Ok(SignInStart::Asking);
            }
            (asked.starts, asked.done.as_ref().and_then(|done| done.as_ref().err().cloned()))
        };
        if let Some(listed) = listed(&self.folder)? {
            return Ok(listed);
        }
        match (starts, failed) {
            (Some(true), _) => Ok(SignInStart::On),
            (Some(false), _) | (None, None) => Ok(SignInStart::Off),
            // The last change failed and nothing says how things stand: neither on nor off.
            (None, Some(why)) => Err(why),
        }
    }

    fn set(&self, on: bool) -> Result<SignInStart, String> {
        let mut asked = self.shared.asked();
        asked.wish = Some(on);
        if !asked.running {
            let held = match take(self.lock.as_deref()) {
                Ok(held) => held,
                Err(why) => {
                    asked.wish = None;
                    return Err(why);
                }
            };
            let (portal, folder, shared) = (self.portal.clone(), self.folder.clone(), self.shared.clone());
            let started = std::thread::Builder::new().name("sign-in-start".into()).spawn(move || {
                // Held until every change asked for meanwhile is carried out.
                let waited = match &held {
                    Some(Lock { file, held: false, .. }) => file.lock().map_err(|e| e.to_string()),
                    _ => Ok(()),
                };
                let mut asked = shared.asked();
                while let Some(on) = asked.wish.take() {
                    drop(asked);
                    let done = match &waited {
                        Ok(()) => carry_out(&*portal, &folder, &shared, on),
                        Err(why) => Err(why.clone()),
                    };
                    asked = shared.asked();
                    asked.done = Some(done);
                }
                drop(held);
                asked.running = false;
                shared.settled.notify_all();
            });
            if let Err(why) = started {
                asked.wish = None;
                return Err(why.to_string());
            }
            asked.running = true;
        }
        // Never waited for here: the window goes on, and a reading says what came of it.
        Ok(SignInStart::Asking)
    }

    fn answer(&self, within: Duration) -> Result<SignInStart, String> {
        let asked = self.shared.asked();
        let (asked, _) = self.shared.settled.wait_timeout_while(asked, within, |asked| asked.running).unwrap_or_else(PoisonError::into_inner);
        if asked.running {
            return Ok(SignInStart::Asking);
        }
        let failed = asked.done.as_ref().and_then(|done| done.as_ref().err().cloned());
        drop(asked);
        match failed {
            Some(why) => Err(why),
            None => self.read(),
        }
    }

    fn unseen(&self) -> bool {
        !self.folder.is_dir() && self.shared.asked().starts.is_none()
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

    use futures_util::StreamExt as _;
    use zbus::{Connection, OwnedObjectPath, OwnedVariant, Proxy, Variant, block_on, connection};

    use super::Portal;
    use crate::sign_in_start::BACKGROUND;

    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
    const ASKING: &str = "org.freedesktop.portal.Background";
    const REQUEST: &str = "org.freedesktop.portal.Request";
    /// The program in the Flatpak, as its manifest's `command`.
    const COMMAND: &str = "mailcraft";
    /// How long one call may take, and how long the owner has to answer the desktop's question.
    /// The request is taken back then; a desktop that goes by a later answer all the same is seen
    /// in its list, or counts as [`Host::unseen`](super::Host::unseen).
    const CALL_TIMEOUT: Duration = Duration::from_secs(2);
    const ANSWER_WAIT: Duration = Duration::from_secs(120);

    /// The desktop this session runs on.
    pub struct Desktop;

    impl Portal for Desktop {
        fn autostart(&self, on: bool) -> Result<bool, String> {
            let bus = block_on(connection::Builder::session().method_timeout(CALL_TIMEOUT).build()).map_err(|e| e.to_string())?;
            let answer = ask(&bus, on).map_err(|e| e.to_string());
            // Whatever came of it: a thread still listening ends with the connection.
            let _ = block_on(bus.close());
            answer
        }
    }

    /// The path the portal answers a request at: made of the connection's name and our token, so it
    /// can be listened to before the request is made.
    pub fn request_path(sender: &str, token: &str) -> String {
        format!("{PORTAL_PATH}/request/{}/{token}", sender.trim_start_matches(':').replace('.', "_"))
    }

    fn portal_proxy<'a>(bus: &Connection, path: String, interface: &'static str) -> zbus::Result<Proxy<'a>> {
        block_on(
            zbus::proxy::Builder::new(bus)
                .destination(PORTAL)
                .path(path)
                .interface(interface)
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build(),
        )
    }

    fn ask(bus: &Connection, on: bool) -> zbus::Result<bool> {
        static ASKED: AtomicU32 = AtomicU32::new(0);
        let token = format!("mailcraft_{}_{}", std::process::id(), ASKED.fetch_add(1, Ordering::Relaxed));
        let sender = bus.unique_name().map(|name| name.to_string()).unwrap_or_default();
        let request = portal_proxy(bus, request_path(&sender, &token), REQUEST)?;
        let mut answers = block_on(request.receive_signal("Response"))?;
        let options: HashMap<&str, Variant<'_>> = HashMap::from([
            ("handle_token", Variant::from(token.as_str())),
            ("autostart", Variant::from(on)),
            ("commandline", Variant::from(vec![COMMAND, BACKGROUND])),
        ]);
        let portal = portal_proxy(bus, PORTAL_PATH.to_string(), ASKING)?;
        let _handle: OwnedObjectPath = block_on(portal.call("RequestBackground", &("", options)))?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("sign-in-answer".into())
            .spawn(move || {
                let _ = tx.send(block_on(answers.next()));
            })
            .map_err(|e| zbus::Error::Failure(e.to_string()))?;
        let Ok(Some(answer)) = rx.recv_timeout(ANSWER_WAIT) else {
            let _ = block_on(request.call_method("Close", &()));
            return Err(zbus::Error::Failure("the desktop didn't answer in time".into()));
        };
        // (The first number only says whether running in the background is allowed, which the
        // second part tells apart from what became of the entry.)
        let (_, results): (u32, HashMap<String, OwnedVariant>) = answer.body().deserialize()?;
        match results.get("autostart").map(|value| &**value) {
            Some(Variant::Bool(starts)) => Ok(*starts),
            _ => Err(zbus::Error::Failure("the desktop's answer doesn't say".into())),
        }
    }
}

#[cfg(test)]
#[path = "sign_in_portal_tests.rs"]
mod tests;
