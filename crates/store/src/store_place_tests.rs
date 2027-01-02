// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A mailbox file in a folder somebody else can write, replaced while it is open by a link to a
//! file of the owner's: nothing at the end of that link is written, made or
//! removed, and an owner's own link, there from the start, goes on working.

use super::*;

#[test]
fn a_save_never_follows_a_link_put_in_the_place_of_an_open_mailbox() {
    let mut t = two("place-file");
    let notes = t.own.with_file_name("notes.txt");
    fs::write(&notes, "the owner's own words").unwrap();
    let nothing = t.own.with_file_name("nothing");
    let before = everything(t.own.parent().unwrap());
    // Another mailbox, a file that isn't one, and nothing at all at the end of it.
    for to in [t.own.clone(), notes, nothing] {
        if !swap(&t.path, &to) {
            eprintln!("links to files can't be made here");
            return;
        }
        let why = save(&t.path, &t.open).unwrap_err();
        assert!(why.contains(ELSEWHERE), "{why}");
        assert!(everything(t.own.parent().unwrap()) == before, "{}", to.display());
        back(&t.path);
    }
    // With the file back, it is saved there as before, and nothing was lost.
    save(&t.path, &t.open).unwrap();
    assert_eq!(whole(&t.path).messages.len(), 9);
    // And with the link only removed, the whole of it is written where it was.
    assert!(swap(&t.path, &t.own));
    change(&mut t.open);
    assert!(save(&t.path, &t.open).is_err());
    fs::remove_file(&t.path).unwrap();
    save(&t.path, &t.open).unwrap();
    assert_eq!(whole(&t.path).messages.len(), 10);
    assert!(everything(t.own.parent().unwrap()) == before);
}

#[test]
fn nor_one_put_in_the_place_of_its_folder() {
    let t = two("place-folder");
    let before = everything(t.own.parent().unwrap());
    // (The owner's own mailbox has the same name there.)
    let shared = t.path.parent().unwrap().to_path_buf();
    if !swap(&shared, t.own.parent().unwrap()) {
        eprintln!("links to folders can't be made here");
        return;
    }
    assert!(save(&t.path, &t.open).unwrap_err().contains(ELSEWHERE));
    assert!(everything(t.own.parent().unwrap()) == before);
    back(&shared);
    save(&t.path, &t.open).unwrap();
}

/// Opened through a linked folder and a link of the owner's, the mailbox goes by another name for its
/// documents: they stay where they are too when its folder is replaced.
#[test]
fn documents_are_left_alone_by_every_name_of_the_mailbox() {
    let t = two("place-names");
    let own = t.own.parent().unwrap().to_path_buf();
    let (folder, name) = (t.tmp.0.join("way"), t.path.with_file_name("name.mailcraft"));
    if !link(t.path.parent().unwrap(), &folder) || !link(&t.path, &name) {
        eprintln!("links can't be made here");
        return;
    }
    let path = folder.join("name.mailcraft");
    super::super::open(&path).unwrap();
    let place = crate::dav_raw::place(&path);
    for mailbox in ["mailbox.mailcraft", "name.mailcraft"] {
        let card = own.join(format!("{mailbox}.dav")).join("1").join("card");
        fs::create_dir_all(card.parent().unwrap()).unwrap();
        fs::write(&card, b"card").unwrap();
    }
    let before = everything(&own);
    assert!(swap(t.path.parent().unwrap(), &own));
    for mailbox in [&path, &place] {
        crate::dav_raw::drop_all(mailbox, 1);
        crate::dav_raw::retry_removals(mailbox);
        crate::dav_raw::settle();
        assert!(everything(&own) == before, "{}", mailbox.display());
    }
}

/// Reading the name ahead (File › Open, before it is chosen) isn't opening it: the mailbox that is
/// open still isn't saved over what it leads to now.
#[test]
fn reading_ahead_where_the_link_leads_opens_nothing() {
    let t = two("place-ahead");
    let before = everything(t.own.parent().unwrap());
    if !swap(&t.path, &t.own) {
        eprintln!("links to files can't be made here");
        return;
    }
    open_ahead(&t.path, &OpenProgress::default()).unwrap();
    assert!(save(&t.path, &t.open).unwrap_err().contains(ELSEWHERE));
    assert!(everything(t.own.parent().unwrap()) == before);
    // Opened (from what was read ahead or not), it is the mailbox there.
    open_ahead(&t.path, &OpenProgress::default()).unwrap();
    let mut mb = super::super::open(&t.path).unwrap().mailbox;
    assert_eq!(mb.messages.len(), 3);
    change(&mut mb);
    save(&t.path, &mb).unwrap();
    assert_eq!(whole(&t.own).messages.len(), 4);
}

/// An owner's own link, there when the mailbox is opened, is followed; one put in the place of the
/// file it leads to, or of itself, is not.
#[test]
fn an_owners_link_is_followed_and_no_other() {
    let mut t = two("place-owners");
    let before = everything(t.own.parent().unwrap());
    let name = t.tmp.0.join("link.mailcraft");
    if !link(&t.path, &name) {
        eprintln!("links to files can't be made here");
        return;
    }
    t.open = super::super::open(&name).unwrap().mailbox;
    change(&mut t.open);
    save(&name, &t.open).unwrap();
    assert!(fs::symlink_metadata(&name).unwrap().file_type().is_symlink(), "still a link");
    change(&mut t.open);
    for at in [&t.path, &name] {
        assert!(swap(at, &t.own));
        assert!(save(&name, &t.open).unwrap_err().contains(ELSEWHERE), "{}", at.display());
        assert!(everything(t.own.parent().unwrap()) == before);
        back(at);
    }
    save(&name, &t.open).unwrap();
    assert_eq!(whole(&t.path).messages.len(), 10);
}

/// Between the look at where the file is and the writing: what is added to it goes through no link.
#[test]
fn what_is_added_to_the_file_goes_through_no_link() {
    let t = two("place-append");
    let len = fs::metadata(&t.own).unwrap().len();
    let before = fs::read(&t.own).unwrap();
    assert!(super::super::append(&t.own, len, b"").is_ok());
    if !swap(&t.path, &t.own) {
        eprintln!("links to files can't be made here");
        return;
    }
    assert!(super::super::append(&t.path, len, b"more").is_err());
    assert!(fs::read(&t.own).unwrap() == before);
}
