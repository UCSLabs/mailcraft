// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The command registry: every command there is, gathered from the files that define them.

use super::*;
use crate::{CommandSpec, Registry};

/// The full registry.
pub fn registry() -> Registry {
    let mut v = Vec::new();
    v.extend(file::specs());
    after(&mut v, "file.saveAs", import::specs());
    after(&mut v, "file.exportMessage", print::specs());
    v.extend(help::specs());
    v.extend(edit::specs());
    v.extend(mail::specs());
    v.extend(snooze::specs());
    v.extend(followup::specs());
    v.extend(gmail_move::specs());
    v.extend(compose::specs());
    v.extend(format::specs());
    v.extend(picture::specs());
    v.extend(quote_edit::specs());
    v.extend(writing_tools::specs());
    v.extend(folder::specs());
    v.extend(view::specs());
    v.extend(calendar::specs());
    v.extend(calendar_extra::specs());
    v.extend(calendar_opened::specs());
    v.extend(calendar_reminders::specs());
    v.extend(calendar_subscribed::specs());
    v.extend(calendar_settings::specs());
    v.extend(zones::specs());
    v.extend(people::specs());
    v.extend(people_merge::specs());
    v.extend(imported_dupes::specs());
    v.extend(tasks::specs());
    v.extend(todo::specs());
    v.extend(item_from_message::specs());
    v.extend(notes::specs());
    v.extend(rules::specs());
    v.extend(rules_remote::specs());
    v.extend(junk::specs());
    v.extend(unsubscribe::specs());
    v.extend(keys::specs());
    v.extend(category::specs());
    v.extend(categories_remote::specs());
    v.extend(account::specs());
    v.extend(auto_replies::specs());
    v.extend(offline::specs());
    v.extend(device_limits::specs());
    v.extend(send_receive::specs());
    v.extend(send_later::specs());
    v.extend(react::specs());
    v.extend(signature::specs());
    v.extend(signing::specs());
    v.extend(encrypting::specs());
    v.extend(senders::specs());
    v.extend(organisation::specs());
    v.extend(graph_mail::specs());
    v.extend(imap_fetch::specs());
    v.extend(jmap_mail::specs());
    v.extend(ews_mail::specs());
    v.extend(dav_account::specs());
    v.extend(dav_sync::specs());
    v.extend(ews_directory::specs());
    v.extend(zimbra_mail::specs());
    v.extend(shared::specs());
    v.extend(graph_switch::specs());
    v.extend(graph_send::specs());
    v.extend(remote::specs());
    v.extend(from_file::specs());
    v.extend(tasks_remote::specs());
    v.extend(contacts_remote::specs());
    v.extend(contacts_move::specs());
    v.extend(sync_progress::specs());
    v.extend(search_server::specs());
    Registry::new(v)
}

/// Put `specs` right after the command `id`: commands of the File menu that a file of their own
/// defines, in their place in the list.
fn after(v: &mut Vec<CommandSpec>, id: &str, specs: Vec<CommandSpec>) {
    let at = v.iter().position(|s| s.id == id).map_or(v.len(), |i| i + 1);
    v.splice(at..at, specs);
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
