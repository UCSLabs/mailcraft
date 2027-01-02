// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The levels of an IMAP account's tree that only hold other folders ([`Folder::holds_only`]:
//! the server doesn't list them, or lists them as closed), and the folders they give way to
//! (#2268). A level follows no mailbox: when its path is, or becomes, the mailbox of another
//! folder here, that folder holds what was in the level, and the level goes.

use std::collections::{HashMap, HashSet};

use mailcraft_model::sync::{ListedFolder, ServerNamespaces};
use mailcraft_model::{Account, Action, Folder, FolderKind, Id, Mailbox};

use super::account::{made_level, move_under_leaf};

/// The standard folders whose mail goes to a mailbox of their own on the server, made there when
/// it has none (not the Inbox, which is there, nor the Outbox, which never goes up).
const MADE: [FolderKind; 5] = [FolderKind::Drafts, FolderKind::Sent, FolderKind::Deleted, FolderKind::Junk, FolderKind::Archive];

/// Each level of `account` that stands for a mailbox another folder here follows gives way to
/// that folder: the mailbox was made for it meanwhile. Whether any did.
pub(super) fn give_way(mb: &mut Mailbox, account: Id) -> bool {
    let levels: HashMap<&str, Id> = mb.folders.iter().filter(|f| is_level(f, account)).map(|f| (f.remote.as_str(), f.id)).collect();
    if levels.is_empty() {
        return false;
    }
    let followed = mb.folders.iter().filter(|f| f.account == account && !f.holds_only);
    let pairs: Vec<(Id, Id)> = followed.filter_map(|f| Some((*levels.get(f.remote.as_str())?, f.id))).collect();
    pairs.into_iter().fold(false, |any, (level, folder)| hand_over(mb, level, folder) || any)
}

/// The standard folders of `account` that follow no mailbox yet, and the levels of `listed` that
/// are theirs, noted in `by_remote` (the account's folders by the path each follows):
/// - a mailbox listed for a folder's job that had only a level here is that folder's;
/// - where the list has none for the job, the folder holds what lies in the level at the path its
///   own mailbox will be made as, so that no level takes that path from it. It follows nothing
///   until the mailbox is there.
///
/// Whether a level here gave way.
pub(super) fn standard_folders(
    mb: &mut Mailbox,
    account: Id,
    listed: &[ListedFolder],
    namespaces: Option<&ServerNamespaces>,
    by_remote: &mut HashMap<String, Id>,
) -> bool {
    let mut gave_way = false;
    // (Gmail's archive is its mailbox of all mail, and its labels have a rule of their own.)
    let gmail = mb.account(account).is_some_and(Account::is_gmail);
    for kind in MADE {
        let Some(folder) = mb.folder_of_kind(account, kind) else { continue };
        let Some(name) = mb.folder(folder).filter(|f| f.remote.is_empty()).map(|f| f.name.clone()) else { continue };
        let job = listed.iter().find(|f| f.kind == kind && !f.holds_only);
        let theirs = match job {
            Some(job) => Some(job),
            None if gmail => None,
            None => {
                let path = made_as(&name, namespaces);
                listed.iter().find(|f| f.holds_only && f.remote == path && namespaces.is_none_or(|ns| ns.own(&f.remote)))
            }
        };
        let Some(theirs) = theirs else { continue };
        match by_remote.get(&theirs.remote).copied() {
            Some(level) if mb.folder(level).is_some_and(|f| is_level(f, account)) => {
                if !hand_over(mb, level, folder) {
                    continue;
                }
                gave_way = true;
            }
            // Another folder's mailbox.
            Some(_) => continue,
            // (One the list gives the folder is tied with the rest of it.)
            None if job.is_some() => continue,
            None => {}
        }
        if job.is_some()
            && let Ok(f) = mb.folder_mut(folder)
        {
            f.remote.clone_from(&theirs.remote);
        }
        by_remote.insert(theirs.remote.clone(), folder);
    }
    gave_way
}

fn is_level(f: &Folder, account: Id) -> bool {
    f.account == account && f.holds_only && !f.remote.is_empty()
}

/// The path the mailbox of a folder at the top of the account, called `name`, is made as
/// (`mailcraft_net`'s `name_below`): in the account's own namespace, when the server names one.
fn made_as(name: &str, namespaces: Option<&ServerNamespaces>) -> String {
    let own = namespaces.and_then(|ns| ns.personal.first());
    let delimiter = own.and_then(|ns| ns.delimiter);
    let mut path = own.map(|ns| ns.prefix.clone()).unwrap_or_default();
    if let Some(d) = delimiter
        && !path.is_empty()
        && !path.ends_with(d)
    {
        path.push(d);
    }
    path.push_str(&made_level(name, delimiter));
    path
}

/// `folder` takes the place of `level`: it holds the folders that were in it, and has its
/// favorite mark and what else here names it. Not for a level with mail in it. Whether it did.
fn hand_over(mb: &mut Mailbox, level: Id, folder: Id) -> bool {
    if level == folder || mb.messages.values().any(|m| m.folder == level) {
        return false;
    }
    let Some(favorite) = mb.folder(level).map(|f| f.favorite) else { return false };
    let inside: Vec<(Id, String)> = mb.folders.iter().filter(|f| f.parent == Some(level)).map(|f| (f.id, f.name.clone())).collect();
    let mut taken: HashSet<String> = mb.folders.iter().filter(|f| f.parent == Some(folder)).map(|f| f.name.to_lowercase()).collect();
    for (id, name) in inside {
        // (One that can't go there is at the top of the account once the level has gone.)
        if mb.move_folder(id, Some(folder)).is_ok() {
            taken.insert(name.to_lowercase());
        } else if let Some(name) = move_under_leaf(mb, id, folder, &name, &taken) {
            taken.insert(name.to_lowercase());
        }
    }
    if let Ok(f) = mb.folder_mut(folder) {
        f.favorite |= favorite;
    }
    for action in mb.rules.iter_mut().flat_map(|rule| &mut rule.actions) {
        if let Action::MoveTo(to) | Action::CopyTo(to) = action
            && *to == level
        {
            *to = folder;
        }
    }
    for saved in mb.search_favorites.iter_mut().filter(|saved| saved.folder == level) {
        saved.folder = folder;
    }
    mb.remove_folders(&[level]);
    true
}
