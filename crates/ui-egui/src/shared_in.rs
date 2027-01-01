// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What another program shared (#3374), handed to MailCraft as a file ([`mailcraft_engine::shared`]):
//! a new message starts with the text and the files. A message being written is saved to Drafts
//! first, as for a `mailto:` link; to whom the new one goes, and whether it is sent, the owner says.

#[cfg(target_os = "macos")]
use std::path::Path;

use mailcraft_engine::cmd::base64_encode;
use mailcraft_engine::shared::{self, Shared};
use serde_json::{Value, json};

use crate::MailApp;

/// Whether `path` names a file with what was shared, by its extension.
pub fn is_share(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case(shared::EXTENSION))
}

/// The folder in `home` that the extension in macOS's Share menu (`packaging/macos/share`) writes
/// in: its own, named after it by the system (the name in its `Info.plist.in`, which a test holds
/// this to).
#[cfg(target_os = "macos")]
pub(crate) fn extensions_folder(home: &Path) -> std::path::PathBuf {
    home.join("Library/Containers/io.github.billsecond.mailcraft.share/Data/tmp")
}

/// The share at `path` was read: when it is the copy the extension made for MailCraft, straight in
/// its folder in `home`, it is no longer needed. Any other file is somebody's, and stays.
#[cfg(target_os = "macos")]
pub(crate) fn let_go(path: &str, home: &Path) {
    let path = Path::new(path);
    if path.parent() == Some(extensions_folder(home).as_path())
        && let Err(e) = std::fs::remove_file(path)
    {
        // (The extension removes it a day later.)
        log::warn!("what was shared couldn't be removed after it was read: {}", e.kind());
    }
}

/// Start a message with what was shared in the file at `path`.
///
/// The extension's copy goes once it was read, whatever comes of it: also when it can't be read,
/// and when no message starts (the one being written couldn't be saved first). It is a copy made
/// to hand over, what was shared is still where it was shared from, and nothing would come back
/// for one that is kept: it would lie in a folder its owner never opens, all the files that were
/// shared in it, until the extension clears it a day later.
pub(crate) fn open(app: &mut MailApp, path: &str) {
    let shared = read(path);
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::home_dir() {
        let_go(path, &home);
    }
    match shared {
        Ok(shared) => start(app, shared),
        Err(e) => app.status(crate::i18n::fmt(tl!("What was shared couldn't be opened: {why}"), &[("why", &e)])),
    }
}

/// Opened once and checked through that handle, as every file named from outside is.
#[cfg(not(target_arch = "wasm32"))]
fn read(path: &str) -> Result<Shared, String> {
    let file = mailcraft_engine::io::regular_file(std::path::Path::new(path)).map_err(|e| e.to_string())?;
    shared::read(file).map_err(|e| e.in_lang(crate::i18n::current()))
}

#[cfg(target_arch = "wasm32")]
fn read(_: &str) -> Result<Shared, String> {
    Err(tl!("The browser opens no files from the system").to_string())
}

fn start(app: &mut MailApp, shared: Shared) {
    let saved = app.session.compose.as_ref().is_some_and(|c| c.dirty);
    if saved && let Err(e) = app.run("compose.saveDraft", json!({})) {
        app.status(crate::i18n::fmt(tl!("Something was shared, but the message you are writing couldn't be saved first: {why}"), &[("why", &e)]));
        return;
    }
    let compose = match app.run("mail.new", json!({"subject": shared.subject, "body": shared.text})) {
        Ok(answer) => answer.get("compose").and_then(Value::as_u64),
        Err(e) => return app.status(e),
    };
    let Some(compose) = compose.or_else(|| app.session.compose_id()) else { return };
    app.ui.backstage = false;
    shared::link_addresses(&mut app.session, compose, &shared.text, &shared.links);
    let mut why = None;
    for file in shared.files {
        let params = json!({"compose": compose, "name": file.name, "data": base64_encode(&file.bytes)});
        if let Err(e) = app.run("compose.attach", params) {
            why.get_or_insert_with(|| crate::i18n::fmt(tl!("{name} isn't attached: {why}"), &[("name", &file.name), ("why", &e)]));
        }
    }
    // The first that matters most: a file that isn't there, then what became of the other message.
    if let Some(why) = why {
        app.status(why);
    } else if shared.left_out > 0 {
        app.status(tln!(shared.left_out, "{n} thing you shared can't be attached", "{n} things you shared can't be attached"));
    } else if saved {
        app.status(tl!("The message you were writing was saved to Drafts; what was shared is in a new one"));
    }
}
