// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A search saved in Favorites counts its unread mail, as a folder's row does (#2626).

use mailcraft_model::SearchFavorite;
use serde_json::json;

use crate::list::{SavedSearchUnread, UnreadCount, saved_search_unread, saved_search_unread_on};
use crate::{Session, sample};

fn session() -> Session {
    let now = mailcraft_time::DateTime::new(mailcraft_time::Date::new(2026, 10, 14).unwrap(), 16, 0, 0).unwrap().to_timestamp(0);
    Session::at(sample::mailbox(now, 0), now, 0)
}

fn saved(query: &str, scope: &str, folder: u64) -> SearchFavorite {
    SearchFavorite { id: 1, name: "Saved".into(), query: query.into(), scope: scope.into(), folder }
}

/// What the list shows of the search's unread mail, built the way a click on its row builds it.
fn listed_unread(s: &mut Session, fav: &SearchFavorite) -> u64 {
    s.run("folder.select", &json!({"id": fav.folder})).unwrap();
    s.run("view.filter", &json!({"value": "unread"})).unwrap();
    let found = s.run("view.search", &json!({"query": fav.query, "scope": fav.scope})).unwrap()["found"].as_u64().unwrap();
    s.run("view.search", &json!({"query": ""})).unwrap();
    s.run("view.filter", &json!({"value": "all"})).unwrap();
    found
}

#[test]
fn the_count_is_what_the_search_lists_unread() {
    let mut s = session();
    let inbox = s.view.folder;
    for (query, scope) in [("the", "everywhere"), ("the", "folder"), ("has:attachment", "mailbox"), ("from:ada", "subfolders")] {
        let fav = saved(query, scope, inbox);
        let counted = saved_search_unread(&s, &fav).unwrap().found().expect("every body is in memory") as u64;
        assert_eq!(counted, listed_unread(&mut s, &fav), "{query} in {scope}");
    }
    assert!(saved_search_unread(&s, &saved("the", "everywhere", inbox)).unwrap().found() > Some(0), "the sample has unread mail the search finds");
}

#[test]
fn reading_a_message_it_finds_takes_it_off_the_count() {
    let mut s = session();
    let fav = saved("the", "everywhere", s.view.folder);
    let before = saved_search_unread(&s, &fav).unwrap().found().unwrap();
    let query = mailcraft_model::search::Query::parse("the").on(s.today(), s.prefs.week_start);
    let offset = s.offset_at(0);
    let one = s.mailbox.messages.values().find(|m| !m.read && query.matches(m, offset)).map(|m| m.id).unwrap();
    s.run("mail.markRead", &json!({"ids": [one]})).unwrap();
    assert_eq!(saved_search_unread(&s, &fav), Some(SavedSearchUnread::Found(before - 1)));
}

#[test]
fn a_search_with_nothing_to_look_in_counts_nothing() {
    let s = session();
    // Its folder was removed: a click searches whatever folder is open, so no count is right.
    assert_eq!(saved_search_unread(&s, &saved("the", "folder", 0)), None);
    // Every mailbox needs no folder.
    assert!(saved_search_unread(&s, &saved("the", "everywhere", 0)).is_some());
    assert_eq!(saved_search_unread(&s, &saved("   ", "everywhere", s.view.folder)), None);
    // A scope the file got wrong is the folder's, as `search.favorite` would have refused it.
    assert_eq!(saved_search_unread(&s, &saved("the", "inbox", s.view.folder)), saved_search_unread(&s, &saved("the", "folder", s.view.folder)));
}

/// Adds an unread message to the inbox whose body alone holds `word`, and returns its id.
fn body_only(s: &mut Session, word: &str) -> mailcraft_model::Id {
    let folder = s.view.folder;
    let mut m = mailcraft_model::Message { folder, subject: "Plain subject".into(), ..Default::default() };
    m.body.text = format!("Only the body says {word}.");
    s.mailbox.add_message(m).unwrap()
}

/// Moves the body of `id` to disk, as `Session::let_go_of_content` does when the window has been
/// out of sight for a while.
fn keep_on_disk(s: &mut Session, id: mailcraft_model::Id) {
    let m = mailcraft_model::Mail::make_mut(s.mailbox.messages.get_mut(&id).unwrap());
    let r = mailcraft_model::ContentRef { sha256: [7; 32], len: m.body.text.len() as u64 };
    m.body.text.clear();
    m.kept = Some(Box::new(mailcraft_model::KeptBody { text: Some(r), ..Default::default() }));
    assert!(m.body_is_kept());
}

#[test]
fn a_body_kept_on_disk_leaves_the_count_undecided_not_lower() {
    let mut s = session();
    let id = body_only(&mut s, "quillwort");
    let fav = saved("quillwort", "everywhere", s.view.folder);
    assert_eq!(saved_search_unread(&s, &fav), Some(SavedSearchUnread::Found(1)));
    keep_on_disk(&mut s, id);
    // It can't be read: the message is neither found nor taken for no match.
    assert_eq!(saved_search_unread(&s, &fav), Some(SavedSearchUnread::Undecided));
}

/// Whether a message has attachments may turn on what its HTML shows in place (#2806), which is
/// worked out within the session's search budget: past it, the count is undecided, not lower.
#[test]
fn a_search_for_attachments_past_its_budget_leaves_the_count_undecided() {
    let mut s = session();
    let folder = s.view.folder;
    let mut m = mailcraft_model::Message { folder, subject: "Hidden logo".into(), ..Default::default() };
    m.body.html = Some("<p>Hello, saved search</p><p hidden><img src=\"cid:logo@a.example\"></p>".into());
    let logo = mailcraft_model::Attachment::new("logo.png", "image/png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec());
    m.attachments = vec![mailcraft_model::Attachment { content_id: "logo@a.example".into(), inline: true, ..logo }];
    let html = m.body.html.as_ref().unwrap().len() as u64;
    s.mailbox.add_message(m).unwrap();
    let fav = saved("has:attachment subject:\"hidden logo\"", "everywhere", folder);
    s.search_work = html - 1;
    assert_eq!(saved_search_unread(&s, &fav), Some(SavedSearchUnread::Undecided));
    s.search_work = html;
    assert_eq!(saved_search_unread(&s, &fav), Some(SavedSearchUnread::Found(1)));
}

/// A body the window keeps on disk is read there for the count (#3548 review): it isn't brought into
/// memory for it, and the count is what it was while the body was.
#[test]
fn a_body_that_can_be_read_from_disk_is_counted() {
    let dir = std::env::temp_dir().join(format!("mailcraft-saved-count-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("m.mailcraft");
    let mut s = session();
    let id = body_only(&mut s, "quillwort");
    let long = "Nothing to see here. ".repeat(200);
    mailcraft_model::Mail::make_mut(s.mailbox.messages.get_mut(&id).unwrap()).body.text.push_str(&long);
    crate::store::save(&path, &s.mailbox).unwrap();
    s.path = Some(path.clone());
    let lean = crate::store::evictable(&path, id, s.mailbox.messages.get(&id).unwrap()).unwrap();
    assert!(lean.body_is_kept() && lean.body.text.is_empty());
    s.mailbox.messages.insert(id, mailcraft_model::Mail::new(lean));
    assert_eq!(saved_search_unread(&s, &saved("quillwort", "everywhere", s.view.folder)), Some(SavedSearchUnread::Found(1)));
    assert!(s.mailbox.message(id).unwrap().body.text.is_empty(), "not brought into memory");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A count that has no time for all of the mail goes on from where it was, and comes to the number a
/// count in one go finds (#3548 review); after a change, only the mail changed is read again.
#[test]
fn a_count_out_of_time_goes_on_from_where_it_was() {
    let mut s = session();
    let ids: Vec<_> = (0..5).map(|_| body_only(&mut s, "quillwort")).collect();
    for id in &ids {
        let m = mailcraft_model::Mail::make_mut(s.mailbox.messages.get_mut(id).unwrap());
        m.body.text.clear();
        m.body.html = Some(format!("<p>{id} {}</p><p>quillwort</p>", "Nothing to see here. ".repeat(2_000)));
    }
    let fav = saved("quillwort", "everywhere", s.view.folder);
    // (No two alike: what a body shows is remembered by its HTML, and costs nothing the second time.)
    // Enough for one message in each go, or a few: none says less than all.
    let cost = |m: &mailcraft_model::Message| (m.body.text.len() + m.body.html.as_ref().map_or(0, String::len)) as u64;
    s.search_work = s.mailbox.messages.values().filter(|m| !m.read).map(|m| cost(m)).max().unwrap();
    let mut count = UnreadCount::default();
    let unread = s.mailbox.messages.values().filter(|m| !m.read).count();
    let mut goes = 0;
    while saved_search_unread_on(&s, &fav, &mut count) == Some(SavedSearchUnread::Undecided) {
        goes += 1;
        assert!(count.went_on() && goes <= unread, "go {goes} of {unread}");
    }
    assert!(goes > 0);
    assert_eq!(saved_search_unread_on(&s, &fav, &mut count), Some(SavedSearchUnread::Found(5)));
    assert!(!count.went_on(), "nothing was read again");
    mailcraft_model::Mail::make_mut(s.mailbox.messages.get_mut(&ids[0]).unwrap()).read = true;
    assert_eq!(saved_search_unread_on(&s, &fav, &mut count), Some(SavedSearchUnread::Found(4)));
    // Another search, or other folders, starts anew.
    assert_eq!(saved_search_unread_on(&s, &saved("no-such-word-at-all", "everywhere", s.view.folder), &mut count), Some(SavedSearchUnread::Found(0)));
}

/// The time is looked at between two messages (#3599 review): text in memory takes nothing of the
/// budget that looks at it, and a chunk holds a thousand.
#[test]
fn a_count_out_of_time_stops_within_a_chunk_of_plain_text() {
    let mut s = session();
    for _ in 0..5 {
        body_only(&mut s, "quillwort");
    }
    // (HTML can't be read in no time at all, unless another test had it read in this process.)
    let html: Vec<_> = s.mailbox.messages.values().filter(|m| m.body.html.is_some()).map(|m| m.id).collect();
    for id in html {
        s.mailbox.message_mut(id).unwrap().read = true;
    }
    let fav = saved("quillwort", "everywhere", s.view.folder);
    s.search_time = std::time::Duration::ZERO;
    let mut count = UnreadCount::default();
    let unread = s.mailbox.messages.values().filter(|m| !m.read).count();
    let mut goes = 1;
    while saved_search_unread_on(&s, &fav, &mut count) == Some(SavedSearchUnread::Undecided) {
        assert!(count.went_on() && goes <= unread, "go {goes} of {unread}");
        goes += 1;
    }
    // (Fewer goes than unread mail: Junk E-mail isn't looked in.)
    assert!(goes >= 5, "one message in each go with no time at all: {goes}");
    assert_eq!(saved_search_unread_on(&s, &fav, &mut count), Some(SavedSearchUnread::Found(5)));
}

/// So is it between two chunks with nothing to look at (#3599 review): walking a large mailbox read
/// long ago is time too.
#[test]
fn a_count_out_of_time_stops_between_chunks_of_read_mail() {
    let mut s = session();
    for _ in 0..4_000 {
        let id = body_only(&mut s, "quillwort");
        s.mailbox.message_mut(id).unwrap().read = true;
    }
    let ids: Vec<_> = s.mailbox.messages.values().map(|m| m.id).collect();
    for id in ids {
        s.mailbox.message_mut(id).unwrap().read = true;
    }
    let fav = saved("quillwort", "everywhere", s.view.folder);
    s.search_time = std::time::Duration::ZERO;
    let (mut count, mut goes) = (UnreadCount::default(), 1);
    while saved_search_unread_on(&s, &fav, &mut count) == Some(SavedSearchUnread::Undecided) {
        assert!(count.went_on() && goes < 20, "go {goes}");
        goes += 1;
    }
    assert!(goes >= 4, "one chunk in each go with no time at all: {goes}");
    assert_eq!(saved_search_unread_on(&s, &fav, &mut count), Some(SavedSearchUnread::Found(0)));
}

/// A body that alone takes longer to be read than a go may last is told of all the same: each go
/// tells of one message at least.
#[test]
fn a_body_slower_than_a_go_is_counted() {
    struct Slow(Vec<u8>);
    impl crate::io::ContentSource for Slow {
        fn fetch(&self, _: &std::path::Path, _: &mailcraft_model::ContentRef) -> Result<std::sync::Arc<Vec<u8>>, String> {
            std::thread::sleep(std::time::Duration::from_millis(40));
            Ok(std::sync::Arc::new(self.0.clone()))
        }
    }
    let mut s = session();
    let html = b"<p>Read slowly, once</p><p>quillwort</p>".to_vec();
    let r = mailcraft_model::ContentRef { sha256: [9; 32], len: html.len() as u64 };
    s.content_source = Some(std::sync::Arc::new(Slow(html)));
    s.path = Some("nowhere.mailcraft".into());
    let kept = Some(Box::new(mailcraft_model::KeptBody { html: Some(r), ..Default::default() }));
    let folder = s.view.folder;
    s.mailbox.add_message(mailcraft_model::Message { folder, subject: "Plain subject".into(), kept, ..Default::default() }).unwrap();
    let fav = saved("quillwort", "everywhere", folder);
    let mut count = UnreadCount::default();
    for _ in 0..200 {
        if saved_search_unread_on(&s, &fav, &mut count) == Some(SavedSearchUnread::Found(1)) {
            return;
        }
        assert!(count.went_on(), "stuck");
    }
    panic!("never told");
}
