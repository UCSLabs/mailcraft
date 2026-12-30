// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tray events stay bounded and restore the window through the normal egui commands.

use super::*;

fn unread_session() -> (mailcraft_engine::Session, mailcraft_model::Id, mailcraft_model::Id) {
    use mailcraft_model::{Account, AccountKind, FolderKind, Message};
    let mut mailbox = mailcraft_model::Mailbox::default();
    let account = mailbox.add_account(Account { kind: AccountKind::Imap, email: "avery@example.org".into(), ..Default::default() });
    let inbox = mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let first = mailbox.add_message(Message { account, folder: inbox, subject: "First synthetic message".into(), ..Default::default() }).unwrap();
    let second = mailbox.add_message(Message { account, folder: inbox, subject: "Second synthetic message".into(), ..Default::default() }).unwrap();
    (mailcraft_engine::Session::new(mailbox), first, second)
}

#[test]
fn badge_stays_until_the_last_unread_message_is_read_and_follows_undo() {
    let (mut session, first, second) = unread_session();
    assert!(has_unread(&mut session));
    session.run("mail.markRead", &serde_json::json!({"id": first})).unwrap();
    assert!(has_unread(&mut session), "reading one message must not clear the other one's badge");
    session.run("mail.markRead", &serde_json::json!({"id": second})).unwrap();
    assert!(!has_unread(&mut session));
    session.run("edit.undo", &serde_json::json!({})).unwrap();
    assert!(has_unread(&mut session));
    session.run("mail.markAllRead", &serde_json::json!({})).unwrap();
    assert!(!has_unread(&mut session));
    session.run("mail.markUnread", &serde_json::json!({"id": first})).unwrap();
    assert!(has_unread(&mut session));
    session.run("mail.delete", &serde_json::json!({"id": first})).unwrap();
    assert!(!has_unread(&mut session), "unread deleted mail must not leave a stale badge");
    let read = session.mailbox.message(second).unwrap();
    let arriving = mailcraft_model::Message { account: read.account, folder: read.folder, subject: "New arrival".into(), ..Default::default() };
    let arriving = session.mailbox.add_message(arriving).unwrap();
    session.mailbox_changed();
    assert!(has_unread(&mut session), "new mail turns the badge on again after the Inbox was read");
    session.mailbox.message_mut(arriving).unwrap().read = true;
    session.mailbox_changed();
    assert!(!has_unread(&mut session), "a read mark received from another device clears it too");
}

#[test]
fn only_inboxes_of_the_owners_server_accounts_count() {
    use mailcraft_model::{Account, AccountKind, FolderKind, Mailbox, Message};
    for (account_kind, own_inbox_counts) in [
        (AccountKind::Imap, true),
        (AccountKind::Microsoft, true),
        (AccountKind::Jmap, true),
        (AccountKind::Exchange, true),
        (AccountKind::Local, false),
        (AccountKind::Unknown, false),
    ] {
        for shared in [false, true] {
            for kind in FolderKind::STANDARD.into_iter().chain([FolderKind::Custom]) {
                let mut mailbox = Mailbox::default();
                let owner = mailbox.add_account(Account { kind: AccountKind::Microsoft, email: "owner@example.org".into(), ..Default::default() });
                let account = mailbox.add_account(Account {
                    kind: account_kind,
                    email: "avery@example.org".into(),
                    shared_of: shared.then_some(owner),
                    ..Default::default()
                });
                let folder = if kind == FolderKind::Custom {
                    mailbox.add_folder(account, None, "Imported archive").unwrap()
                } else {
                    mailbox.folder_of_kind(account, kind).unwrap()
                };
                mailbox.add_message(Message { account, folder, ..Default::default() }).unwrap();
                assert_eq!(
                    has_unread(&mut mailcraft_engine::Session::new(mailbox)),
                    kind == FolderKind::Inbox && own_inbox_counts && !shared,
                    "{account_kind:?}, shared={shared}, {kind:?}"
                );
            }
        }
    }
    assert!(!has_unread(&mut mailcraft_engine::Session::empty()));
}

#[test]
fn reading_or_filing_the_last_inbox_mail_clears_the_badge_despite_other_unread_mail() {
    use mailcraft_model::{Account, AccountKind, FolderKind, Message};
    let (mut session, first, second) = unread_session();
    let owner = session.mailbox.message(first).unwrap().account;
    let shared = session.mailbox.add_account(Account { kind: AccountKind::Microsoft, shared_of: Some(owner), ..Default::default() });
    let local = session.mailbox.add_account(Account::default());
    let imported = session.mailbox.add_folder(local, None, "Imported .pst Inbox").unwrap();
    let custom = session.mailbox.add_folder(owner, None, "Filed by a rule").unwrap();
    let archive = session.mailbox.folder_of_kind(owner, FolderKind::Archive).unwrap();
    for (account, folder) in [
        (shared, session.mailbox.folder_of_kind(shared, FolderKind::Inbox).unwrap()),
        (local, session.mailbox.folder_of_kind(local, FolderKind::Inbox).unwrap()),
        (local, imported),
        (owner, custom),
        (owner, archive),
    ] {
        session.mailbox.add_message(Message { account, folder, ..Default::default() }).unwrap();
    }
    let other = session.mailbox.add_account(Account { kind: AccountKind::Imap, email: "other@example.org".into(), ..Default::default() });
    let inbox = session.mailbox.folder_of_kind(other, FolderKind::Inbox).unwrap();
    let third = session.mailbox.add_message(Message { account: other, folder: inbox, ..Default::default() }).unwrap();
    session.mailbox_changed();
    session.run("mail.markRead", &serde_json::json!({"ids": [first, second]})).unwrap();
    assert!(has_unread(&mut session), "the other own account's Inbox still has unread mail");
    session.run("mail.markRead", &serde_json::json!({"id": third})).unwrap();
    assert!(!has_unread(&mut session), "shared, local, imported and filed unread mail must not hold the badge");
    session.run("mail.markUnread", &serde_json::json!({"id": first})).unwrap();
    assert!(has_unread(&mut session));
    session.run("mail.archive", &serde_json::json!({"id": first})).unwrap();
    assert!(!has_unread(&mut session), "filing the last unread Inbox message clears the badge");
    session.run("edit.undo", &serde_json::json!({})).unwrap();
    assert!(has_unread(&mut session), "undoing the move restores the unread Inbox message");
}

#[test]
fn badge_is_a_red_circle_in_the_top_left_and_does_not_change_the_rest_of_the_icon() {
    let [plain, badged] = icons().unwrap();
    assert_eq!((plain.width, plain.height, plain.rgba.len()), (badged.width, badged.height, badged.rgba.len()));
    let mut changed = 0;
    for (i, (before, after)) in plain.rgba.as_chunks::<4>().0.iter().zip(badged.rgba.as_chunks::<4>().0).enumerate() {
        if before != after {
            changed += 1;
            assert!(i % (plain.width as usize) < plain.width as usize / 2);
            assert!(i / (plain.width as usize) < plain.height as usize / 2);
        }
    }
    assert!(changed > 0);
    let center = (plain.width.min(plain.height) as f32 * 0.20) as usize;
    let pixel = (center * plain.width as usize + center) * 4;
    assert_eq!(badged.rgba.get(pixel..pixel + 4), Some([230, 40, 55, 255].as_slice()));
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
#[test]
fn hidden_tray_updates_without_notifications_and_reopening_does_not_acknowledge_unread_mail() {
    let ctx = Context::default();
    let mut tray = Tray::new(&ctx, true);
    tray.configure(true, |signals| {
        signals.online(true);
        backend::Backend::stand_in()
    });
    tray.hidden = true;
    let (session, first, second) = unread_session();
    let mut app = MailApp::new(session, mailcraft_ui_egui::Services::default());
    app.ui.close_to_tray = true;
    app.ui.alert_new_mail = false;
    tray.pump(&ctx, &mut app);
    assert!(tray.backend.as_ref().unwrap().badged());
    tray.signals.send(SHOW);
    tray.pump(&ctx, &mut app);
    assert!(!tray.hidden);
    assert!(tray.backend.as_ref().unwrap().badged(), "showing the window does not read the mail");
    app.session.run("mail.markRead", &serde_json::json!({"ids": [first, second]})).unwrap();
    tray.pump(&ctx, &mut app);
    assert!(!tray.backend.as_ref().unwrap().badged());
    app.session.run("mail.markUnread", &serde_json::json!({"id": first})).unwrap();
    tray.pump(&ctx, &mut app);
    assert!(tray.backend.as_ref().unwrap().badged());
    app.session = mailcraft_engine::Session::empty();
    tray.pump(&ctx, &mut app);
    assert!(!tray.backend.as_ref().unwrap().badged(), "opening an empty mailbox leaves no badge");
}

#[test]
fn tray_events_coalesce_without_an_unbounded_queue() {
    let signals = Signals { pending: AtomicU8::new(0), online: AtomicBool::new(false), ctx: Context::default() };
    for _ in 0..100_000 {
        signals.send(SHOW);
        signals.send(QUIT);
    }
    assert_eq!(signals.pending.swap(0, Ordering::Relaxed), SHOW | QUIT);
    assert_eq!(signals.pending.load(Ordering::Relaxed), 0);
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
#[test]
fn hidden_windows_remain_reachable_and_quit_keeps_using_the_apps_save_path() {
    // No desktop service or mail account is touched: only the tray's I/O is a stand-in.
    for action in ["click", "quit", "trayLost", "optionOff", "notification", "idle"] {
        let ctx = Context::default();
        let signals = Arc::new(Signals { pending: AtomicU8::new(0), online: AtomicBool::new(true), ctx: ctx.clone() });
        let mut tray = Tray {
            backend: Some(backend::Backend::stand_in()),
            signals,
            hidden: true,
            can_hide: true,
            waiting: None,
            owner_waited: false,
            background: false,
            settling: None,
            minimizing: 0,
            put_away: false,
            maximize: false,
        };
        let mut app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), mailcraft_ui_egui::Services::default());
        app.ui.close_to_tray = true;
        match action {
            "click" => tray.signals.send(SHOW),
            "quit" => tray.signals.send(QUIT),
            "trayLost" => tray.signals.online(false),
            "optionOff" => app.ui.close_to_tray = false,
            _ => (),
        }
        let out = ctx.run_logic(&egui::RawInput::default(), |ctx| {
            if action == "notification" {
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
            tray.pump(ctx, &mut app);
            tray.after_frame(ctx);
        });
        let commands = out.viewport_commands.get(&egui::ViewportId::ROOT).cloned().unwrap_or_default();
        assert_eq!(commands.contains(&ViewportCommand::Visible(true)), action != "idle", "{action}");
        assert_eq!(tray.hidden, action == "idle", "{action}");
        assert_eq!(app.quit_requested, action == "quit", "{action}");
        assert!(!commands.contains(&ViewportCommand::Close), "Quit must pass through the app's save and unsaved-work checks");
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[test]
fn x11_is_only_probed_and_selected_when_the_option_is_on() {
    assert!(!prefer_x11(false, || panic!("default startup must not probe X11")));
    assert!(!prefer_x11(true, || false), "unreachable X11 leaves default backend selection alone");
    assert!(prefer_x11(true, || true));
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
#[test]
fn tray_lifetime_follows_the_option_and_discards_old_callbacks() {
    let ctx = Context::default();
    let mut tray = Tray::new(&ctx, true);
    assert!(tray.backend.is_none());
    tray.configure(false, |_| panic!("disabled must not start a tray"));
    tray.configure(true, |signals| {
        signals.online(true);
        backend::Backend::stand_in()
    });
    assert!(tray.available());
    let old = tray.signals.clone();
    tray.configure(true, |_| panic!("enabled must not restart each frame"));
    tray.configure(false, |_| panic!("turning off must not start a tray"));
    assert!(tray.backend.is_none());
    assert!(!tray.available());
    tray.configure(true, |_| backend::Backend::stand_in());
    old.online(true);
    old.send(QUIT);
    assert!(!tray.available());
    assert_eq!(tray.signals.pending.load(Ordering::Relaxed), 0);
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
#[test]
fn appkit_hide_tracks_only_tray_closes_and_dock_unhide_ends_them() {
    let ctx = Context::default();
    let mut tray = Tray::new(&ctx, true);
    // The app hidden through Cmd+H isn't a tray hide, even with the option off.
    tray.after_frame_with_visibility(&ctx, Some(true));
    assert!(!tray.hidden);
    let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| {
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("mailcraft.tray.hidden"), true));
        tray.after_frame_with_visibility(ctx, Some(true));
    });
    assert!(tray.hidden, "the native hide wins over a viewport command queued before it");
    tray.after_frame_with_visibility(&ctx, Some(false));
    assert!(!tray.hidden, "the Dock's unhide ends the tray hide");
}

/// A start at sign-in (#1373): the window is hidden in its first pass and stays hidden once the
/// tray has the icon; without a tray it is shown when the wait is over, never left out of reach.
#[test]
fn a_start_at_sign_in_hides_at_once_and_is_shown_if_the_tray_never_comes() {
    let ctx = Context::default();
    let now = std::time::Instant::now();
    let mut tray = Tray::new(&ctx, true);
    let out = ctx.run_logic(&egui::RawInput::default(), |ctx| tray.start_in_background(ctx, now));
    let commands = out.viewport_commands.get(&egui::ViewportId::ROOT).cloned().unwrap_or_default();
    assert!(commands.contains(&ViewportCommand::Visible(false)));
    assert!(!commands.iter().any(|c| matches!(c, ViewportCommand::Focus | ViewportCommand::Visible(true))), "nothing takes the keyboard");
    assert!(tray.hidden && tray.waiting.is_some());

    // The tray takes the icon: done, still hidden.
    let mut placed = Tray::new(&ctx, true);
    placed.start_in_background(&ctx, now);
    placed.wait_for_tray(&ctx, true, now + Duration::from_secs(3));
    assert!(placed.hidden && placed.waiting.is_none());

    // No tray yet: still hidden while it is waited for…
    let out = ctx.run_logic(&egui::RawInput::default(), |ctx| tray.wait_for_tray(ctx, false, now + Duration::from_secs(29)));
    let commands = out.viewport_commands.get(&egui::ViewportId::ROOT).cloned().unwrap_or_default();
    assert!(!commands.contains(&ViewportCommand::Visible(true)));
    assert!(tray.hidden && tray.waiting.is_some());
    // …and shown when the wait is over.
    let out = ctx.run_logic(&egui::RawInput::default(), |ctx| tray.wait_for_tray(ctx, false, now + TRAY_WAIT));
    let commands = out.viewport_commands.get(&egui::ViewportId::ROOT).cloned().unwrap_or_default();
    assert!(commands.contains(&ViewportCommand::Visible(true)));
    assert!(!tray.hidden && tray.waiting.is_none());
    // A desktop without a tray keeps it minimized, so every sign-in doesn't open a window.
    assert_eq!(commands.contains(&ViewportCommand::Minimized(true)), MINIMIZES);
    assert_eq!(commands.contains(&ViewportCommand::Focus), !MINIMIZES);
    // From then on, closing the window doesn't hide it while the icon isn't placed: there would
    // be no way back to it.
    assert!(tray.background && !tray.reachable());

    // The owner brought the window up meanwhile: the wait ends without anything more.
    let mut shown = Tray::new(&ctx, true);
    shown.start_in_background(&ctx, now);
    shown.hidden = false;
    shown.wait_for_tray(&ctx, false, now + Duration::from_secs(1));
    assert!(shown.waiting.is_none());
    // The icon wasn't placed yet: closing the window doesn't hide it either.
    assert!(shown.background && !shown.reachable());
}

/// Wayland on its own can't hide a window (#1373): it is minimized, asked again while the desktop
/// puts the window up, and left alone from then on.
#[test]
fn a_start_at_sign_in_that_cant_hide_is_minimized() {
    let ctx = Context::default();
    let mut tray = Tray::new(&ctx, false);
    let mut asked = 0;
    for frame in 0..6 {
        let out = ctx.run_logic(&egui::RawInput::default(), |ctx| {
            if frame == 0 {
                tray.start_in_background(ctx, std::time::Instant::now());
            } else {
                tray.keep_minimizing(ctx);
            }
        });
        let commands = out.viewport_commands.get(&egui::ViewportId::ROOT).cloned().unwrap_or_default();
        assert!(!commands.iter().any(|c| matches!(c, ViewportCommand::Focus | ViewportCommand::Visible(_))), "{commands:?}");
        asked += usize::from(commands.contains(&ViewportCommand::Minimized(true)));
    }
    assert_eq!(asked, 3);
    assert!(!tray.hidden && tray.waiting.is_none() && !tray.reachable());
    // The owner brought it up meanwhile: not minimized again.
    tray.start_in_background(&ctx, std::time::Instant::now());
    tray.show(&ctx);
    assert_eq!(tray.minimizing, 0);
}

/// macOS may show the window of an app hidden as it started (#1373): hidden again for a moment,
/// and from then on the Dock's unhide stands.
#[test]
fn an_app_started_at_sign_in_is_hidden_again_while_it_settles() {
    let ctx = Context::default();
    let mut tray = Tray::new(&ctx, true);
    tray.start_in_background(&ctx, std::time::Instant::now());
    tray.after_frame_with_visibility(&ctx, Some(false));
    assert!(tray.hidden, "came up by itself");
    tray.settling = Some(std::time::Instant::now());
    tray.after_frame_with_visibility(&ctx, Some(false));
    assert!(!tray.hidden, "the owner's doing by then");
}

/// An icon that was placed and loses its place later (#1373): waited for again, then the window
/// is shown.
#[test]
fn a_start_at_sign_in_whose_icon_is_lost_later_shows_the_window() {
    let ctx = Context::default();
    let now = std::time::Instant::now();
    let mut tray = Tray::new(&ctx, true);
    tray.start_in_background(&ctx, now);
    tray.wait_for_tray(&ctx, true, now);
    tray.watch_icon(true, true, now);
    assert!(tray.hidden && tray.waiting.is_none(), "placed: nothing to wait for");
    // Lost, and back within the wait (the taskbar started again): still hidden.
    let lost = now + Duration::from_secs(3600);
    tray.watch_icon(true, false, lost);
    tray.wait_for_tray(&ctx, false, lost);
    assert!(tray.hidden && tray.waiting.is_some());
    tray.wait_for_tray(&ctx, true, lost + Duration::from_secs(5));
    assert!(tray.hidden && tray.waiting.is_none());
    // Lost for good: shown when the wait is over.
    tray.watch_icon(true, false, lost);
    tray.wait_for_tray(&ctx, false, lost + TRAY_WAIT);
    assert!(!tray.hidden && tray.waiting.is_none());
    // With the window up, or in a run the owner started, nothing is waited for.
    tray.watch_icon(true, false, lost);
    assert!(tray.waiting.is_none());
    let mut ordinary = Tray::new(&ctx, true);
    ordinary.hidden = true;
    ordinary.watch_icon(true, false, lost);
    assert!(ordinary.waiting.is_none());
}

/// tray-icon keeps the first click handler for the whole run: the icon made last answers its
/// clicks all the same (#1373).
#[cfg(any(target_os = "windows", target_os = "macos"))]
#[test]
fn an_icon_made_again_answers_its_clicks() {
    let signals = || Arc::new(Signals { pending: AtomicU8::new(0), online: AtomicBool::new(true), ctx: Context::default() });
    let (first, second) = (signals(), signals());
    backend::take_clicks(first.clone());
    backend::clicked();
    assert_eq!(first.pending.swap(0, Ordering::Relaxed), SHOW);
    backend::take_clicks(second.clone());
    backend::clicked();
    assert_eq!(second.pending.load(Ordering::Relaxed), SHOW);
    assert_eq!(first.pending.load(Ordering::Relaxed), 0, "the icon that is gone gets nothing");
}

#[test]
fn the_tray_knows_the_main_window_is_hidden_until_it_is_shown() {
    let ctx = Context::default();
    let mut tray = Tray::new(&ctx, true);
    assert!(!tray.hidden());
    let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| {
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        tray.after_frame_with_visibility(ctx, None);
    });
    assert!(tray.hidden());
    let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| tray.show(ctx));
    assert!(!tray.hidden());
}

#[test]
fn windows_wait_until_the_main_window_is_back_with_the_keyboard() {
    assert!(held_in_tray(true, false, Some(true)), "hidden");
    assert!(held_in_tray(false, true, Some(false)), "shown, not yet focused");
    assert!(held_in_tray(false, true, None), "shown, focus not reported");
    assert!(!held_in_tray(false, true, Some(true)), "focused");
    assert!(!held_in_tray(false, false, Some(false)), "never hidden");
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
#[test]
fn a_window_the_owner_waits_for_brings_the_main_window_back_from_the_tray() {
    let ctx = Context::default();
    let signals = Arc::new(Signals { pending: AtomicU8::new(0), online: AtomicBool::new(true), ctx: ctx.clone() });
    let mut tray = Tray {
        backend: Some(backend::Backend::stand_in()),
        signals,
        hidden: true,
        can_hide: true,
        waiting: None,
        owner_waited: false,
        background: false,
        settling: None,
        minimizing: 0,
        put_away: false,
        maximize: false,
    };
    let mut app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), mailcraft_ui_egui::Services::default());
    app.ui.close_to_tray = true;
    let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| tray.pump(ctx, &mut app));
    assert!(tray.hidden(), "nothing asked for it");
    app.wants_main = true;
    let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| tray.pump(ctx, &mut app));
    assert!(!tray.hidden());
    assert!(!app.wants_main);
}

#[test]
fn a_window_waiting_for_a_main_window_that_is_shown_gives_it_the_keyboard() {
    let ctx = Context::default();
    let mut tray = Tray::new(&ctx, true);
    let mut app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), mailcraft_ui_egui::Services::default());
    app.wants_main = true;
    let out = ctx.run_logic(&egui::RawInput::default(), |ctx| tray.pump(ctx, &mut app));
    let commands = out.viewport_commands.get(&egui::ViewportId::ROOT).cloned().unwrap_or_default();
    assert!(commands.contains(&ViewportCommand::Focus));
    assert!(!app.wants_main);
}

/// The commands the window is sent in one frame of `pump`, after what else the frame asks.
fn pumped(ctx: &Context, tray: &mut Tray, app: &mut MailApp, before: impl Fn(&Context)) -> Vec<ViewportCommand> {
    let out = ctx.run_logic(&egui::RawInput::default(), |ctx| {
        before(ctx);
        tray.pump(ctx, app);
    });
    out.viewport_commands.get(&egui::ViewportId::ROOT).cloned().unwrap_or_default()
}

/// MailCraft started again while a start at sign-in is still being minimized (#1373): the owner's
/// wish stands.
#[test]
fn a_window_called_forward_is_not_minimized_again() {
    let ctx = Context::default();
    let mut tray = Tray::new(&ctx, false);
    let mut app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), mailcraft_ui_egui::Services::default());
    let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| tray.start_in_background(ctx, std::time::Instant::now()));
    assert!(pumped(&ctx, &mut tray, &mut app, |_| {}).contains(&ViewportCommand::Minimized(true)));
    for _ in 0..3 {
        let commands = pumped(&ctx, &mut tray, &mut app, |ctx| ctx.send_viewport_cmd(ViewportCommand::Minimized(false)));
        assert!(!commands.contains(&ViewportCommand::Minimized(true)), "{commands:?}");
    }
    assert!(!tray.put_away);
}

/// A window minimized at sign-in comes up for a question, as a hidden one does (#1373); one the
/// owner minimized themselves stays where it is.
#[test]
fn a_question_brings_up_a_window_minimized_at_sign_in() {
    let ctx = Context::default();
    let mut app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), mailcraft_ui_egui::Services::default());
    let mut tray = Tray::new(&ctx, false);
    let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| tray.start_in_background(ctx, std::time::Instant::now()));
    for _ in 0..5 {
        assert!(!pumped(&ctx, &mut tray, &mut app, |_| {}).contains(&ViewportCommand::Focus));
    }
    app.execute("ui.dialog", serde_json::json!({"name": "about"})).unwrap();
    let commands = pumped(&ctx, &mut tray, &mut app, |_| {});
    assert!(commands.contains(&ViewportCommand::Minimized(false)) && commands.contains(&ViewportCommand::Focus), "{commands:?}");
    assert!(!pumped(&ctx, &mut tray, &mut app, |_| {}).contains(&ViewportCommand::Focus), "once for each question");

    let mut own = Tray::new(&ctx, false);
    assert!(!pumped(&ctx, &mut own, &mut app, |_| {}).contains(&ViewportCommand::Focus));
}

/// A request for the keyboard alone brings up a window minimized at sign-in too (#1373): not
/// every system restores a minimized window for it.
#[test]
fn a_window_minimized_at_sign_in_called_forward_is_brought_up() {
    let ctx = Context::default();
    let mut tray = Tray::new(&ctx, false);
    let mut app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), mailcraft_ui_egui::Services::default());
    let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| tray.start_in_background(ctx, std::time::Instant::now()));
    for _ in 0..4 {
        let _ = pumped(&ctx, &mut tray, &mut app, |_| {});
    }
    let commands = pumped(&ctx, &mut tray, &mut app, |ctx| ctx.send_viewport_cmd(ViewportCommand::Focus));
    assert!(commands.contains(&ViewportCommand::Minimized(false)), "{commands:?}");
    assert!(!tray.put_away);
    // Once brought up it is the owner's: a later request for the keyboard leaves it be.
    let commands = pumped(&ctx, &mut tray, &mut app, |ctx| ctx.send_viewport_cmd(ViewportCommand::Focus));
    assert!(!commands.contains(&ViewportCommand::Minimized(false)), "{commands:?}");
}

/// A window left maximized (#1373): a start at sign-in on Windows makes it at its normal size, as
/// maximizing it there would show it and take the keyboard. It is maximized once it is shown, and
/// saved as maximized whether or not it ever is.
#[test]
fn a_maximized_window_started_at_sign_in_is_maximized_only_once_it_is_shown() {
    let saved = WindowGeometry { width: 1200.0, height: 800.0, maximized: true, ..Default::default() };
    assert_eq!(window_at_start(saved, false), (saved, false), "an ordinary start opens it maximized");
    let normal = WindowGeometry { maximized: false, ..saved };
    assert_eq!(window_at_start(normal, true), (normal, false));
    let (made, later) = window_at_start(saved, true);
    assert_eq!((made.maximized, later), if cfg!(target_os = "windows") { (false, true) } else { (true, false) });
    assert_eq!((made.width, made.height, made.position), (saved.width, saved.height, saved.position));

    let ctx = Context::default();
    let mut tray = Tray::new(&ctx, true);
    let frame = |tray: &mut Tray, act: fn(&mut Tray, &Context)| {
        let out = ctx.run_logic(&egui::RawInput::default(), |ctx| {
            act(tray, ctx);
            tray.after_frame_with_visibility(ctx, None);
        });
        out.viewport_commands.get(&egui::ViewportId::ROOT).cloned().unwrap_or_default()
    };
    let commands = frame(&mut tray, |tray, ctx| {
        tray.start_in_background(ctx, std::time::Instant::now());
        tray.maximize_when_shown();
    });
    let quiet = |commands: &[ViewportCommand]| !commands.iter().any(|c| matches!(c, ViewportCommand::Maximized(_) | ViewportCommand::Focus));
    assert!(quiet(&commands), "{commands:?}");
    assert!(quiet(&frame(&mut tray, |_, _| {})), "not while it is hidden");
    assert_eq!(tray.saved_window(Some(normal)), Some(saved), "the hidden window's size isn't taken for the owner's wish");
    assert_eq!(tray.saved_window(None), None);

    let commands = frame(&mut tray, |tray, ctx| tray.show(ctx));
    let at = |wanted: ViewportCommand| commands.iter().position(|c| *c == wanted);
    assert!(
        at(ViewportCommand::Visible(true)).is_some() && at(ViewportCommand::Visible(true)) < at(ViewportCommand::Maximized(true)),
        "{commands:?}"
    );
    // From then on it is the owner's: made smaller, hidden and shown again, it stays so.
    assert_eq!(tray.saved_window(Some(normal)), Some(normal));
    assert!(!frame(&mut tray, |_, _| {}).contains(&ViewportCommand::Maximized(true)));
}

/// The icon of a window hidden at sign-in says that an account waits for its password (#1373).
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
#[test]
fn a_hidden_windows_icon_says_that_an_account_waits_for_a_sign_in() {
    let ctx = Context::default();
    let mut tray = Tray::new(&ctx, true);
    tray.configure(true, |signals| {
        signals.online(true);
        backend::Backend::stand_in()
    });
    tray.hidden = true;
    let (session, ..) = unread_session();
    let services = mailcraft_ui_egui::Services { sync: Some(Box::new(|_| std::sync::mpsc::channel().1)), ..Default::default() };
    let mut app = MailApp::new(session, services);
    app.background_start = true;
    let _ = pumped(&ctx, &mut tray, &mut app, |_| {});
    assert!(tray.hidden, "nothing comes up for it");
    assert_eq!(tray.backend.as_ref().unwrap().sign_in(), 1);
    app.session.driver.set_auto_sync(false);
    let _ = pumped(&ctx, &mut tray, &mut app, |_| {});
    assert_eq!(tray.backend.as_ref().unwrap().sign_in(), 0);
}
