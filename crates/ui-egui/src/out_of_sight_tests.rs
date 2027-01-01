// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A window out of sight a while lets go of what it keeps to show things again quickly, and
//! shows them again when it is back.

use mailcraft_engine::Session;
use mailcraft_model::{Address, Attachment, Body, Mailbox, Message};
use serde_json::json;

use crate::out_of_sight::{AFTER, UNSEARCHED, put_mail_away, tick_at, unsearched, wait_from, window_out_of_sight};
use crate::reading::images::Pictures;
use crate::{MailApp, Services};

const NOW: i64 = 1_791_993_600;

/// The main window as the system says it is, seen from the logic that runs while it is hidden.
fn out_of_sight_with(info: egui::ViewportInfo, hidden: bool) -> bool {
    let ctx = egui::Context::default();
    let mut raw = egui::RawInput::default();
    raw.viewports.insert(egui::ViewportId::ROOT, info);
    let mut seen = None;
    let _ = ctx.run_logic(&raw, |ctx| seen = Some(window_out_of_sight(ctx, hidden)));
    seen.unwrap_or(false)
}

#[test]
fn out_of_sight_is_minimised_covered_or_hidden_and_never_only_unfocused() {
    let shown = egui::ViewportInfo { minimized: Some(false), occluded: Some(false), focused: Some(true), ..Default::default() };
    assert!(!out_of_sight_with(shown.clone(), false));
    assert!(!out_of_sight_with(egui::ViewportInfo { focused: Some(false), ..shown.clone() }, false));
    assert!(!out_of_sight_with(egui::ViewportInfo::default(), false), "nothing known: in sight");
    assert!(out_of_sight_with(egui::ViewportInfo { minimized: Some(true), ..shown.clone() }, false));
    assert!(out_of_sight_with(egui::ViewportInfo { occluded: Some(true), ..shown.clone() }, false));
    assert!(out_of_sight_with(shown, true), "hidden by the program");
}

#[test]
fn the_wait_is_three_minutes_unless_set() {
    assert_eq!(wait_from(None), AFTER);
    assert_eq!(AFTER, 180.0);
    assert_eq!(wait_from(Some(" 5 ")), 5.0);
    assert_eq!(wait_from(Some("0")), 0.0);
    for junk in ["", "soon", "-1", "NaN", "inf"] {
        assert_eq!(wait_from(Some(junk)), AFTER, "{junk}");
    }
    assert_eq!(wait_from(Some("1e12")), 86_400.0);
}

/// A flat PNG of `w`×`h` pixels.
fn flat(w: u32, h: u32) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(w, h, image::Rgba([0x1f, 0x5f, 0x8b, 0xff]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A window showing a message of four pictures written into it; the message's id.
fn window() -> (egui_kittest::Harness<'static, MailApp>, u64) {
    let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example");
    let inbox = mailbox.inbox().unwrap();
    let html: String = (0..4).map(|i| format!("<p>Picture {i}</p><img src=\"cid:p{i}@example.org\" width=40 height=40>")).collect();
    let m = Message {
        folder: inbox,
        from: Address::new("A", "a@example.org"),
        to: vec![Address::new("Avery Quinn", "avery@lumen-works.example")],
        subject: "Pictures".into(),
        date: NOW - 3_600,
        received: NOW - 3_600,
        read: true,
        body: Body { text: String::new(), html: Some(html) },
        attachments: (0..4)
            .map(|i| Attachment {
                content_id: format!("p{i}@example.org"),
                inline: true,
                ..Attachment::new(format!("p{i}.png"), "image/png", flat(40, 40 + i))
            })
            .collect(),
        ..Message::default()
    };
    let id = mailbox.add_message(m).unwrap();
    let mut app = MailApp::new(Session::at(mailbox, NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let harness =
        egui_kittest::Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
            |ui, app: &mut MailApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    (harness, id)
}

fn pictures(harness: &egui_kittest::Harness<'static, MailApp>) -> (usize, usize) {
    Pictures::of(&harness.ctx).lock().unwrap().counts()
}

#[test]
fn out_of_sight_a_while_the_pictures_go_and_come_back_when_shown() {
    let (mut harness, id) = window();
    harness.state_mut().execute("mail.select", json!({"id": id})).unwrap();
    harness.run_steps(20);
    let (kept, decoded) = pictures(&harness);
    assert!(kept > 0 && decoded > 0, "{kept} kept, {decoded} decoded");

    // Out of sight, not long enough yet: nothing goes.
    let ctx = harness.ctx.clone();
    tick_at(harness.state_mut(), &ctx, 1_000.0, 60.0);
    tick_at(harness.state_mut(), &ctx, 30_000.0, 60.0);
    assert_eq!(pictures(&harness), (kept, decoded));
    assert!(!harness.state().out_of_sight.done());
    // A minute later: everything goes, once.
    tick_at(harness.state_mut(), &ctx, 61_500.0, 60.0);
    assert!(harness.state().out_of_sight.done());
    assert_eq!(pictures(&harness), (0, 0));

    // Back in sight: the message is shown with its pictures again.
    harness.run_steps(20);
    assert!(!harness.state().out_of_sight.done(), "the wait starts again");
    let (kept, decoded) = pictures(&harness);
    assert!(kept > 0 && decoded > 0, "{kept} kept, {decoded} decoded");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn out_of_sight_releases_the_word_index_and_search_reloads_it() {
    let dir = std::env::temp_dir().join(format!("mailcraft-out-of-sight-words-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mailbox.mailcraft");
    let words_file = mailcraft_engine::store::words_file(&path);

    let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example");
    let inbox = mailbox.inbox().unwrap();
    let id = mailbox
        .add_message(Message {
            folder: inbox,
            from: Address::new("Ada", "ada@example.org"),
            to: vec![Address::new("Avery Quinn", "avery@lumen-works.example")],
            subject: "Budget".into(),
            date: NOW - 3_600,
            received: NOW - 3_600,
            body: Body { text: "The zymurgy notes are ready.".into(), html: None },
            ..Message::default()
        })
        .unwrap();
    mailcraft_engine::store::save(&path, &mailbox).unwrap();

    let mut session = Session::at(mailbox, NOW, 0);
    session.path = Some(path);
    session.index_words = true;
    session.wait_for_word_index();
    assert_eq!(session.word_index(), mailcraft_engine::WordIndex::Complete);
    assert!(words_file.is_file());

    let mut app = MailApp::new(session, Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let ctx = egui::Context::default();

    tick_at(&mut app, &ctx, 1_000.0, 60.0);
    assert!(!app.out_of_sight.done());
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Complete);

    tick_at(&mut app, &ctx, 61_500.0, 60.0);
    assert!(app.out_of_sight.done());
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Off);
    assert!(words_file.is_file(), "the index stays on disk");

    // Empty-search refreshes while out of sight do not reload it.
    app.session.view.search.clear();
    let _ = app.session.rows();
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Off);

    // Searching reloads it from disk and finds the message.
    app.session.view.search = "zymurgy".into();
    let rows = app.session.rows();
    assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![id]);
    assert_ne!(app.session.word_index(), mailcraft_engine::WordIndex::Off);
    app.session.wait_for_word_index();
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Complete);

    // Coming back into sight resets out_of_sight and wakes the word index for a search in the box.
    assert!(app.session.let_go_of_words());
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Off);
    let mut raw = egui::RawInput::default();
    raw.viewports.insert(
        egui::ViewportId::ROOT,
        egui::ViewportInfo { minimized: Some(false), occluded: Some(false), focused: Some(true), ..Default::default() },
    );
    let _ = ctx.run_logic(&raw, |ctx| crate::out_of_sight::tick(&mut app, ctx));
    assert!(!app.out_of_sight.done());
    let _ = app.session.rows();
    assert_ne!(app.session.word_index(), mailcraft_engine::WordIndex::Off, "opened again before it is waited for");
    app.session.wait_for_word_index();
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Complete);

    // In sight, it goes once nothing was searched for a while, and not while something is in the box.
    let quiet = UNSEARCHED * 1000.0;
    unsearched(&mut app, &ctx, 100_000.0);
    unsearched(&mut app, &ctx, 100_000.0 + 2.0 * quiet);
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Complete);
    app.session.view.search.clear();
    unsearched(&mut app, &ctx, 100_000.0 + 2.5 * quiet);
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Complete);
    unsearched(&mut app, &ctx, 100_000.0 + 3.1 * quiet);
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Off);
    let _ = app.session.rows();
    unsearched(&mut app, &ctx, 100_000.0 + 9.0 * quiet);
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Off, "it stays away");
    // The next search is answered from it, whole, at once.
    app.session.view.search = "zymurgy".into();
    assert_eq!(app.session.rows().iter().map(|r| r.id).collect::<Vec<_>>(), vec![id]);
    assert_ne!(app.session.word_index(), mailcraft_engine::WordIndex::Off, "opened again before it is waited for");
    app.session.wait_for_word_index();
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Complete);

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn out_of_sight_clears_content_cache_after_word_index_maintenance() {
    let dir = std::env::temp_dir().join(format!("mailcraft-out-of-sight-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mailbox.mailcraft");

    let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example");
    let work = mailbox.add_account(mailcraft_model::Account { name: "Work".into(), email: "avery@work.example".into(), ..Default::default() });
    let inbox = mailbox.inbox().unwrap();
    let body = "Nothing else of note this week, all is well with the project. ".repeat(40);
    let id = mailbox
        .add_message(Message {
            folder: inbox,
            from: Address::new("Ada", "ada@example.org"),
            to: vec![Address::new("Avery Quinn", "avery@lumen-works.example")],
            subject: "Quarterly report".into(),
            date: NOW - 3_600,
            received: NOW - 3_600,
            body: Body { text: body, html: None },
            ..Message::default()
        })
        .unwrap();
    mailcraft_engine::store::save(&path, &mailbox).unwrap();

    let mailbox = mailcraft_engine::store::open(&path).unwrap().mailbox;
    let mut session = Session::at(mailbox, NOW, 0);
    session.path = Some(path.clone());
    session.index_words = true;
    session.wait_for_word_index();
    assert_eq!(session.word_index(), mailcraft_engine::WordIndex::Complete);

    // Deterministically force `in_step()` inside `let_go_of_words()` by removing the second
    // account (`account_gone == true`), and change the remaining message's subject so `in_step()`
    // re-reads its evicted on-disk body through `store::fetch` after the first cache clear.
    session.mailbox.message_mut(id).unwrap().subject = "Quarterly report revised".into();
    session.run("account.remove", &json!({"id": work})).unwrap();

    let mut app = MailApp::new(session, Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let ctx = egui::Context::default();

    tick_at(&mut app, &ctx, 1_000.0, 60.0);
    tick_at(&mut app, &ctx, 61_500.0, 60.0);
    assert!(app.out_of_sight.done());
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Off);
    // Of this mailbox only: tests running beside it fill the cache too.
    assert_eq!(mailcraft_engine::store::cached_bytes_of(&path), 0);

    let _ = std::fs::remove_dir_all(&dir);
}

/// An account removed while the window stays out of sight has its words taken off the disk then,
/// not once the window is back (#3547 review).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn out_of_sight_an_account_removed_has_its_words_taken_off_the_disk() {
    let dir = std::env::temp_dir().join(format!("mailcraft-out-of-sight-gone-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mailbox.mailcraft");
    let words_file = mailcraft_engine::store::words_file(&path);
    let holds = || std::fs::read(&words_file).unwrap().windows(11).any(|w| w == b"nightingale");

    let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example");
    let work = mailbox.add_account(mailcraft_model::Account { name: "Work".into(), email: "avery@work.example".into(), ..Default::default() });
    let folder = mailbox.folders.iter().find(|f| f.account == work && f.kind == mailcraft_model::FolderKind::Inbox).unwrap().id;
    mailbox
        .add_message(Message {
            folder,
            account: work,
            from: Address::new("Kit", "kit@example.org"),
            subject: "Rota".into(),
            date: NOW - 3_600,
            received: NOW - 3_600,
            body: Body { text: "The nightingale rota.".into(), html: None },
            ..Message::default()
        })
        .unwrap();
    mailcraft_engine::store::save(&path, &mailbox).unwrap();

    let mut session = Session::at(mailbox, NOW, 0);
    session.path = Some(path);
    session.index_words = true;
    session.wait_for_word_index();
    assert!(holds());

    let mut app = MailApp::new(session, Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let ctx = egui::Context::default();
    tick_at(&mut app, &ctx, 1_000.0, 60.0);
    tick_at(&mut app, &ctx, 61_500.0, 60.0);
    assert!(app.out_of_sight.done());
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Off);

    app.session.run("account.remove", &json!({"id": work})).unwrap();
    for n in 0..500 {
        tick_at(&mut app, &ctx, 62_000.0 + f64::from(n), 60.0);
        if app.out_of_sight.done() && !holds() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!holds(), "the removed account's words are still on the disk");
    assert!(app.out_of_sight.done());
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Off, "let go of again");

    let _ = std::fs::remove_dir_all(&dir);
}

/// A search left in the box, answered while out of sight without the index (bodies read for it),
/// holds nothing back: an account removed then still has its words taken off the disk (#3547
/// review).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn out_of_sight_a_search_left_in_the_box_holds_back_no_removed_account() {
    let dir = std::env::temp_dir().join(format!("mailcraft-out-of-sight-search-gone-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mailbox.mailcraft");
    let words_file = mailcraft_engine::store::words_file(&path);
    let holds = || std::fs::read(&words_file).unwrap().windows(11).any(|w| w == b"nightingale");

    let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example");
    let work = mailbox.add_account(mailcraft_model::Account { name: "Work".into(), email: "avery@work.example".into(), ..Default::default() });
    let folder = mailbox.folders.iter().find(|f| f.account == work && f.kind == mailcraft_model::FolderKind::Inbox).unwrap().id;
    let body = format!("The nightingale rota.{}", " Nothing else of note this week, all is well.".repeat(40));
    let id = mailbox
        .add_message(Message {
            folder,
            account: work,
            from: Address::new("Kit", "kit@example.org"),
            subject: "Rota".into(),
            date: NOW - 3_600,
            received: NOW - 3_600,
            body: Body { text: body, html: None },
            ..Message::default()
        })
        .unwrap();
    mailcraft_engine::store::save(&path, &mailbox).unwrap();

    let mailbox = mailcraft_engine::store::open(&path).unwrap().mailbox;
    let mut session = Session::at(mailbox, NOW, 0);
    session.path = Some(path);
    session.index_words = true;
    session.view.scope = mailcraft_engine::Scope::Everywhere;
    session.view.search = "nightingale".into();
    session.wait_for_word_index();
    let _ = session.rows();
    assert!(holds());

    let mut app = MailApp::new(session, Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let ctx = egui::Context::default();
    tick_at(&mut app, &ctx, 1_000.0, 60.0);
    tick_at(&mut app, &ctx, 61_500.0, 60.0);
    assert!(app.out_of_sight.done());
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Off);

    // The list worked out again (a rule, new mail): the search is answered from the bodies.
    app.session.run("mail.flag", &json!({"id": id})).unwrap();
    let rows = app.session.rows();
    assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![id]);
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Off);

    app.session.run("account.remove", &json!({"id": work})).unwrap();
    for n in 0..500 {
        tick_at(&mut app, &ctx, 62_000.0 + f64::from(n), 60.0);
        if app.out_of_sight.done() && !holds() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!holds(), "the removed account's words are still on the disk");
    assert!(app.out_of_sight.done());
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Off, "let go of again");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Waits for what is being packed on a thread of its own, and takes it in.
fn packed(app: &mut MailApp, ctx: &egui::Context, now: f64) {
    for _ in 0..3_000 {
        if app.out_of_sight.packing.is_none() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        put_mail_away(app, ctx, now);
    }
    panic!("not packed in time");
}

/// Mail put away stays so while the window goes on drawing: nothing it does by itself, frame
/// after frame, reads all of the mail.
#[test]
fn mail_nobody_reads_is_put_away_and_the_window_leaves_it_so() {
    let (mut harness, id) = window();
    {
        let app = harness.state_mut();
        let (inbox, account) = (app.session.mailbox.inbox().unwrap(), app.session.mailbox.accounts[0].id);
        let other = app.session.mailbox.add_folder(account, None, "Kept").unwrap();
        for i in 0..5_000i64 {
            let folder = if i < 20 { inbox } else { other };
            let m = Message {
                folder,
                subject: format!("Message {i}"),
                date: NOW - 7_200 - i,
                received: NOW - 7_200 - i,
                read: true,
                ..Message::default()
            };
            app.session.mailbox.add_message(m).unwrap();
        }
        app.session.mailbox_changed();
        app.execute("mail.select", json!({"id": id})).unwrap();
    }
    harness.run_steps(20);
    let ctx = harness.ctx.clone();
    let mut now = crate::now_ms();
    for _ in 0..40 {
        now += 5_000.0;
        put_mail_away(harness.state_mut(), &ctx, now);
        packed(harness.state_mut(), &ctx, now);
        harness.run_steps(2);
    }
    let open = |harness: &egui_kittest::Harness<'static, MailApp>| {
        let chunks = harness.state().session.mailbox.messages.chunks();
        (chunks.values().filter(|c| !c.is_away()).count(), chunks.len())
    };
    let (opened, all) = open(&harness);
    assert!(all >= 5 && opened <= 1, "{opened} of {all} in memory whole");
    harness.run_steps(50);
    assert_eq!(open(&harness).0, opened, "drawing reads no more");
    // Minimised, the bodies let go of leave it put away too.
    let mut from = None;
    loop {
        from = harness.state_mut().session.let_go_of_content(from, &Default::default(), 500);
        if from.is_none() {
            break;
        }
    }
    assert!(open(&harness).0 <= opened + 1, "{:?}", open(&harness));
}

/// A window left alone, whose list reads its mail at each frame, looks for mail to pack less and
/// less often (#3548 review), and soon again once more mail was read.
#[test]
fn looks_with_nothing_to_pack_come_further_apart() {
    let (mut harness, _) = window();
    let ctx = harness.ctx.clone();
    let mut now = crate::now_ms();
    let mut waits = Vec::new();
    for _ in 0..80 {
        let app = harness.state_mut();
        // (As a frame does.)
        assert!(app.session.mailbox.messages.values().count() > 0);
        now = app.out_of_sight.mail_look.max(now) + 1.0;
        put_mail_away(app, &ctx, now);
        waits.push((app.out_of_sight.mail_look - now) / 1000.0);
        packed(app, &ctx, now);
    }
    // (Mail in memory for long is packed though it is read, less and less often: the looks are soon
    // again then.)
    let far = waits.iter().rev().take(40).filter(|w| **w >= 59.0).count();
    assert!(waits[0] <= 5.1 && far >= 25, "{waits:?}");
    let app = harness.state_mut();
    app.out_of_sight.mail_open = 0;
    if app.session.mail_left_open() > 0 {
        now = app.out_of_sight.mail_look + 1.0;
        put_mail_away(app, &ctx, now);
        assert!(app.out_of_sight.mail_look - now <= 5_100.0);
    }
}

/// Whether the index can come back, for which the mailbox file is opened, is asked once the time is over:
/// one that couldn't stays, and is asked about after as long again, not at the next frame (#3600 review).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn in_sight_an_index_that_couldnt_come_back_stays_for_as_long_again() {
    let dir = std::env::temp_dir().join(format!("mailcraft-in-sight-asked-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mailbox.mailcraft");
    let mailbox = Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example");
    mailcraft_engine::store::save(&path, &mailbox).unwrap();
    let mut session = Session::at(mailbox, NOW, 0);
    session.path = Some(path.clone());
    session.index_words = true;
    session.wait_for_word_index();
    // No index may be written beside what can't be read as a plain mailbox.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(!session.words_come_back());

    let mut app = MailApp::new(session, Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let ctx = egui::Context::default();
    let quiet = UNSEARCHED * 1000.0;
    unsearched(&mut app, &ctx, 1_000.0);
    unsearched(&mut app, &ctx, 2_000.0);
    assert_eq!(app.out_of_sight.waits_from(), Some(1_000.0), "the time runs");
    unsearched(&mut app, &ctx, 2_000.0 + quiet);
    assert_eq!(app.session.word_index(), mailcraft_engine::WordIndex::Complete, "it stays");
    assert_eq!(app.out_of_sight.waits_from(), Some(2_000.0 + quiet), "and is asked about after as long again");
    let _ = std::fs::remove_dir_all(&dir);
}
