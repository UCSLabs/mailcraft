// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The icon before a folder's name in the folder pane: the one that goes with the folder's kind
//! or its name, or one the owner chose, and the colour it is drawn in. Both choices are kept on
//! this computer alone and never sent to a server.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::{Folder, FolderKind, Rgb};

/// An icon a folder can have. What each looks like is the front end's; a file holding one this
/// version doesn't know is read as having none chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderIcon {
    Folder,
    Inbox,
    Drafts,
    Templates,
    Sent,
    Outbox,
    Archive,
    Junk,
    Deleted,
    Snoozed,
    Mail,
    Star,
    Flag,
    Bell,
    People,
    Calendar,
    Tasks,
    Notes,
    Work,
    Attachment,
    Picture,
    Web,
    Lock,
}

impl FolderIcon {
    /// Every icon, in the order they are offered.
    pub const ALL: [FolderIcon; 23] = [
        FolderIcon::Folder,
        FolderIcon::Inbox,
        FolderIcon::Drafts,
        FolderIcon::Templates,
        FolderIcon::Sent,
        FolderIcon::Outbox,
        FolderIcon::Archive,
        FolderIcon::Junk,
        FolderIcon::Deleted,
        FolderIcon::Snoozed,
        FolderIcon::Mail,
        FolderIcon::Star,
        FolderIcon::Flag,
        FolderIcon::Bell,
        FolderIcon::People,
        FolderIcon::Calendar,
        FolderIcon::Tasks,
        FolderIcon::Notes,
        FolderIcon::Work,
        FolderIcon::Attachment,
        FolderIcon::Picture,
        FolderIcon::Web,
        FolderIcon::Lock,
    ];

    /// What a command and the mailbox file call it.
    pub fn code(self) -> &'static str {
        match self {
            FolderIcon::Folder => "folder",
            FolderIcon::Inbox => "inbox",
            FolderIcon::Drafts => "drafts",
            FolderIcon::Templates => "templates",
            FolderIcon::Sent => "sent",
            FolderIcon::Outbox => "outbox",
            FolderIcon::Archive => "archive",
            FolderIcon::Junk => "junk",
            FolderIcon::Deleted => "deleted",
            FolderIcon::Snoozed => "snoozed",
            FolderIcon::Mail => "mail",
            FolderIcon::Star => "star",
            FolderIcon::Flag => "flag",
            FolderIcon::Bell => "bell",
            FolderIcon::People => "people",
            FolderIcon::Calendar => "calendar",
            FolderIcon::Tasks => "tasks",
            FolderIcon::Notes => "notes",
            FolderIcon::Work => "work",
            FolderIcon::Attachment => "attachment",
            FolderIcon::Picture => "picture",
            FolderIcon::Web => "web",
            FolderIcon::Lock => "lock",
        }
    }

    pub fn parse(code: &str) -> Option<FolderIcon> {
        Self::ALL.into_iter().find(|icon| icon.code() == code)
    }

    /// The icon of a folder of `kind`, whatever it is called.
    pub fn of_kind(kind: FolderKind) -> FolderIcon {
        match kind {
            FolderKind::Inbox => FolderIcon::Inbox,
            FolderKind::Drafts => FolderIcon::Drafts,
            FolderKind::Sent => FolderIcon::Sent,
            FolderKind::Deleted => FolderIcon::Deleted,
            FolderKind::Junk => FolderIcon::Junk,
            FolderKind::Archive => FolderIcon::Archive,
            FolderKind::Outbox => FolderIcon::Outbox,
            FolderKind::Custom => FolderIcon::Folder,
        }
    }

    /// What a folder with this icon is called by default, in English: for an icon that goes with
    /// no name of its own, as an ordinary folder is.
    pub fn default_name(self) -> &'static str {
        match self {
            FolderIcon::Inbox => FolderKind::Inbox.default_name(),
            FolderIcon::Drafts => FolderKind::Drafts.default_name(),
            FolderIcon::Sent => FolderKind::Sent.default_name(),
            FolderIcon::Outbox => FolderKind::Outbox.default_name(),
            FolderIcon::Archive => FolderKind::Archive.default_name(),
            FolderIcon::Junk => FolderKind::Junk.default_name(),
            FolderIcon::Deleted => FolderKind::Deleted.default_name(),
            // (No kind of its own; written here, `cargo xtask i18n` puts it among the folders'
            // names to translate.)
            FolderIcon::Templates => "Templates",
            _ => FolderKind::Custom.default_name(),
        }
    }

    /// The icon that goes with a folder's name, when the whole name is one a folder of that sort
    /// has: what MailCraft calls it in any of its languages, or another program's or server's name
    /// for it ([`OTHER_NAMES`]). Only the whole name counts: "Sent to the printer" is a folder like
    /// any other.
    pub fn of_name(name: &str) -> Option<FolderIcon> {
        BY_NAME.get(name.trim().to_lowercase().as_str()).copied()
    }
}

/// The icons that go with a name.
const NAMED: [FolderIcon; 8] = [
    FolderIcon::Inbox,
    FolderIcon::Drafts,
    FolderIcon::Templates,
    FolderIcon::Sent,
    FolderIcon::Outbox,
    FolderIcon::Archive,
    FolderIcon::Junk,
    FolderIcon::Deleted,
];

/// Names, in lower case, that other mail programs and servers give these folders and MailCraft
/// doesn't. Its own names for them, in every language, aren't here: they come from the catalogues.
const OTHER_NAMES: [(FolderIcon, &[&str]); 7] = [
    (FolderIcon::Drafts, &["draft"]),
    (FolderIcon::Templates, &["template"]),
    (
        FolderIcon::Sent,
        &["sent", "sent mail", "sent messages", "gesendet", "enviados", "envoyés", "messages envoyés", "inviati", "verzonden", "wysłane"],
    ),
    (FolderIcon::Outbox, &["unsent messages"]),
    (FolderIcon::Archive, &["archives"]),
    (FolderIcon::Junk, &["junk", "spam", "junk e-mail", "junk mail", "bulk mail", "indésirables", "pourriel"]),
    (
        FolderIcon::Deleted,
        &["trash", "bin", "deleted", "deleted messages", "koš", "papierkorb", "papelera", "corbeille", "cestino", "prullenbak", "kosz", "lixeira"],
    ),
];

/// The icon of each name, in lower case.
static BY_NAME: LazyLock<HashMap<String, FolderIcon>> = LazyLock::new(|| {
    let mut names: HashMap<String, FolderIcon> = HashMap::new();
    for icon in NAMED {
        names.insert(icon.default_name().to_lowercase(), icon);
    }
    for (english, name) in mailcraft_i18n::folder_names() {
        if let Some(icon) = NAMED.into_iter().find(|icon| icon.default_name() == *english) {
            names.entry(name.to_lowercase()).or_insert(icon);
        }
    }
    for (icon, others) in OTHER_NAMES {
        for name in others {
            names.entry((*name).to_string()).or_insert(icon);
        }
    }
    names
});

/// The colour a folder's icon is drawn in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderIconColor {
    /// Its account's colour ([`crate::Account::color`]); the pane's quiet text where it has none.
    #[default]
    Account,
    /// The colour of the folder's name: black in a light window, white in a dark one.
    Text,
    /// One the owner chose.
    Custom(Rgb),
}

impl FolderIconColor {
    pub(crate) fn is_default(&self) -> bool {
        *self == FolderIconColor::Account
    }

    /// What a command calls it: `account`, `text` or `#RRGGBB`.
    pub fn code(self) -> String {
        match self {
            FolderIconColor::Account => "account".into(),
            FolderIconColor::Text => "text".into(),
            FolderIconColor::Custom(color) => color.hex(),
        }
    }

    pub fn parse(code: &str) -> Option<FolderIconColor> {
        match code {
            "account" => Some(FolderIconColor::Account),
            "text" => Some(FolderIconColor::Text),
            hex => Rgb::parse(hex).map(FolderIconColor::Custom),
        }
    }
}

impl Folder {
    /// The icon the folder has while its owner hasn't chosen one: its kind's, or for an ordinary
    /// folder the one that goes with its name.
    pub fn automatic_icon(&self) -> FolderIcon {
        match self.kind {
            FolderKind::Custom => FolderIcon::of_name(&self.name).unwrap_or(FolderIcon::Folder),
            kind => FolderIcon::of_kind(kind),
        }
    }
}

#[cfg(test)]
#[path = "folder_icon_tests.rs"]
mod folder_icon_tests;
