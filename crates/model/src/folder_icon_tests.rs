// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The icon a folder gets by its kind and name, and what a mailbox file keeps of a chosen one.

use mailcraft_i18n::Lang;

use super::{FolderIcon, FolderIconColor, NAMED, OTHER_NAMES};
use crate::{Folder, FolderKind, Rgb};

fn folder(name: &str, kind: FolderKind) -> Folder {
    Folder { name: name.into(), kind, ..Folder::default() }
}

#[test]
fn an_icon_goes_with_the_kind_and_then_with_the_whole_name() {
    assert_eq!(folder("Whatever", FolderKind::Sent).automatic_icon(), FolderIcon::Sent, "its kind, whatever its name");
    for (name, icon) in [
        ("Templates", FolderIcon::Templates),
        ("  SPAM ", FolderIcon::Junk),
        ("Trash", FolderIcon::Deleted),
        ("archives", FolderIcon::Archive),
        ("Corbeille", FolderIcon::Deleted),
        ("Sent to the printer", FolderIcon::Folder),
        ("Projects", FolderIcon::Folder),
        ("", FolderIcon::Folder),
    ] {
        assert_eq!(folder(name, FolderKind::Custom).automatic_icon(), icon, "{name}");
    }
}

/// MailCraft's own names for these folders are known in every language it has a catalogue for,
/// with nothing to add here when a language comes.
#[test]
fn mailcrafts_own_names_are_known_in_every_language() {
    for lang in Lang::ALL.into_iter().filter(|lang| *lang != Lang::Pseudo) {
        for icon in NAMED {
            let name = lang.folder(icon.default_name());
            assert_eq!(FolderIcon::of_name(name), Some(icon), "{lang:?}: {name}");
        }
    }
}

/// No name stands for two folders, in two languages or in the list of other programs' names. (A
/// name that list shares with a catalogue does no harm: a language may come to have it.)
#[test]
fn no_name_means_two_folders() {
    let own: Vec<(FolderIcon, String)> = mailcraft_i18n::folder_names()
        .iter()
        .filter_map(|(english, name)| Some((NAMED.into_iter().find(|icon| icon.default_name() == *english)?, name.to_lowercase())))
        .collect();
    assert!(own.len() > NAMED.len(), "the catalogues' names are built in");
    for (icon, name) in &own {
        assert_eq!(FolderIcon::of_name(name), Some(*icon), "{name}");
    }
    for (icon, names) in OTHER_NAMES {
        for name in names {
            assert_eq!((FolderIcon::of_name(name), name.to_lowercase().as_str()), (Some(icon), *name));
        }
    }
}

#[test]
fn codes_read_back() {
    for icon in FolderIcon::ALL {
        assert_eq!(FolderIcon::parse(icon.code()), Some(icon));
        assert_eq!(serde_json::to_value(icon).unwrap(), serde_json::json!(icon.code()), "the file says it as a command does");
    }
    for color in [FolderIconColor::Account, FolderIconColor::Text, FolderIconColor::Custom(Rgb(1, 0xAB, 255))] {
        assert_eq!(FolderIconColor::parse(&color.code()), Some(color));
    }
    assert_eq!(FolderIconColor::parse("#12345"), None);
}

/// Nothing is written while nothing is chosen; what is chosen comes back; and what this version
/// doesn't know (a newer one's icon, junk) is read as nothing chosen, the folder kept.
#[test]
fn a_file_keeps_the_choice_and_survives_an_unknown_one() {
    let plain = serde_json::to_value(folder("A", FolderKind::Custom)).unwrap();
    assert!(plain.get("icon").is_none() && plain.get("iconColor").is_none(), "{plain}");
    let chosen = Folder { icon: Some(FolderIcon::Star), icon_color: FolderIconColor::Custom(Rgb(1, 2, 3)), ..folder("A", FolderKind::Custom) };
    let mut json = serde_json::to_value(&chosen).unwrap();
    assert_eq!(serde_json::from_value::<Folder>(json.clone()).unwrap(), chosen);
    for junk in [serde_json::json!("hologram"), serde_json::json!(5), serde_json::json!({"custom": [1, 2, 900]}), serde_json::json!(null)] {
        json["icon"] = junk.clone();
        json["iconColor"] = junk;
        let read: Folder = serde_json::from_value(json.clone()).unwrap();
        assert_eq!((read.name.as_str(), read.icon, read.icon_color), ("A", None, FolderIconColor::Account));
    }
}
