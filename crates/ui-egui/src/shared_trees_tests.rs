// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #1496: a mailbox shared with an IMAP account has a line of its own under the account's folders,
//! shut until it is opened, and a colour of its own. Every name and address is invented.

use egui::{Color32, Pos2};
use egui_kittest::kittest::Queryable;
use mailcraft_engine::Session;
use mailcraft_model::{Account, AccountKind, FolderKind, Message, SharedPlace};

use super::*;
use crate::UiState;
use crate::people_view::testing;

type Window = egui_kittest::Harness<'static, MailApp>;

const SUPPORT: &str = "support@example.org";
const OTHER: &str = "support@studio.example";

/// A folder of the path `path` on the server, in the mailbox of `owner` (empty: nobody's).
fn add(s: &mut Session, account: Id, parent: Option<Id>, path: &str, owner: &str, job: FolderKind) -> Id {
    let level = path.rsplit('/').next() == Some(owner) || path == "Shared Folders";
    let id = s.mailbox.add_folder_free(account, parent, path.rsplit('/').next().unwrap()).unwrap();
    let f = s.mailbox.folder_mut(id).unwrap();
    (f.remote, f.theirs, f.holds_only) = (path.into(), Some(true), level);
    f.shared_place = Some(SharedPlace { owner: owner.into(), job });
    id
}

fn mail(s: &mut Session, folder: Id, unread: usize) -> Vec<Id> {
    (0..unread)
        .map(|n| {
            let m = Message { folder, subject: format!("Synthetic {n}"), date: testing::now() - 60 - n as i64, ..Default::default() };
            s.mailbox.add_message(m).unwrap()
        })
        .collect()
}

/// The mailbox of `owner`: its level, INBOX, Sent Items, Projects and North under that, and one
/// more under nothing standard, with 2 unread in INBOX and 3 in North.
fn share(s: &mut Session, account: Id, top: Id, owner: &str) -> [Id; 5] {
    let path = format!("Shared Folders/{owner}");
    let level = add(s, account, Some(top), &path, owner, FolderKind::Custom);
    let projects = add(s, account, Some(level), &format!("{path}/Projects"), owner, FolderKind::Custom);
    let north = add(s, account, Some(projects), &format!("{path}/Projects/North"), owner, FolderKind::Custom);
    let inbox = add(s, account, Some(level), &format!("{path}/INBOX"), owner, FolderKind::Custom);
    let sent = add(s, account, Some(level), &format!("{path}/Sent Items"), owner, FolderKind::Sent);
    mail(s, inbox, 2);
    mail(s, north, 3);
    [level, inbox, sent, projects, north]
}

struct Shared {
    account: Id,
    own_inbox: Id,
    top: Id,
    /// Two of one name before the `@`: each its level, INBOX, Sent Items, Projects and North.
    first: [Id; 5],
    second: [Id; 5],
}

fn window() -> (Window, Shared) {
    let mut s = Session::empty();
    s.mailbox = Default::default();
    let account =
        s.mailbox.add_account(Account { name: "Grace".into(), email: "grace@example.org".into(), kind: AccountKind::Imap, ..Default::default() });
    let own_inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    mail(&mut s, own_inbox, 1);
    let top = add(&mut s, account, None, "Shared Folders", "", FolderKind::Custom);
    let first = share(&mut s, account, top, SUPPORT);
    let second = share(&mut s, account, top, OTHER);
    let mut harness = testing::window_on(s.mailbox, "view.mail");
    harness.state_mut().session.driver.set_auto_sync(false);
    harness.state_mut().execute("folder.select", json!({"id": own_inbox})).unwrap();
    harness.run_steps(3);
    (harness, Shared { account, own_inbox, top, first, second })
}

fn at(h: &Window, kind: &str, id: Id) -> Option<Rect> {
    h.state().hit.rect(kind, id)
}

fn click(h: &mut Window, pos: Pos2) {
    h.event(egui::Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.step();
    }
    h.run_steps(2);
}

#[test]
fn each_is_a_line_of_its_own_and_starts_shut() {
    let (mut h, w) = window();
    let (a, b) = (at(&h, "sharedMailbox", w.first[0]).unwrap(), at(&h, "sharedMailbox", w.second[0]).unwrap());
    // After the account's own folders, and nothing of theirs is listed; nor is Shared Folders.
    let own: Vec<Rect> = h.state().session.mailbox.folders.iter().filter(|f| f.theirs != Some(true)).filter_map(|f| at(&h, "folder", f.id)).collect();
    assert!(own.len() >= 6 && own.iter().all(|r| r.max.y <= a.min.y + 0.5) && a.max.y <= b.min.y + 0.5, "{own:?} {a:?} {b:?}");
    assert!(w.first.iter().chain(&w.second).chain([&w.top]).all(|f| at(&h, "folder", *f).is_none()));
    // Each says whose it is, and all that is unread in it.
    for owner in [SUPPORT, OTHER] {
        h.get_by_label(&format!("{owner}, 5 unread"));
    }
    // The account's own heading, folded, counts its own alone; the shared ones stay.
    h.state_mut().execute("ui.toggleFolder", json!({"id": w.account})).unwrap();
    h.run_steps(3);
    h.get_by_label("Grace, 1 unread");
    // (Not its Inbox, which is under Favorites too.)
    let own_sent = h.state().session.mailbox.folder_of_kind(w.account, FolderKind::Sent).unwrap();
    assert!(at(&h, "folder", own_sent).is_none() && at(&h, "sharedMailbox", w.first[0]).is_some());
}

#[test]
fn a_click_opens_it_and_it_stays_so() {
    let (mut h, w) = window();
    let [level, inbox, sent, projects, north] = w.first;
    let line = at(&h, "sharedMailbox", level).unwrap();
    click(&mut h, line.center());
    // Inbox first, then Sent Items, then the rest, one under the other; what is under one is shut.
    let rows: Vec<Rect> = [inbox, sent, projects].iter().map(|f| at(&h, "folder", *f).unwrap()).collect();
    assert!(rows[0].min.y >= line.max.y - 0.5 && rows.windows(2).all(|r| r[1].min.y >= r[0].max.y - 0.5), "{rows:?}");
    assert!(at(&h, "folder", north).is_none() && at(&h, "sharedMailboxCount", level).is_none());
    assert!(at(&h, "folder", w.second[1]).is_none(), "the other of that name is another mailbox");
    h.get_by_label(SUPPORT);
    // The arrow of a folder opens that one, and leaves the folder in view.
    click(&mut h, pos2(rows[2].min.x + nav::INDENT + nav::CHEVRON_X, rows[2].center().y));
    assert!(at(&h, "folder", north).is_some());
    assert_eq!(h.state().session.view.folder, w.own_inbox);
    // Saved with the settings, and as it was in another window.
    let saved = serde_json::to_string(&h.state().prefs()).unwrap();
    let restored: UiState = serde_json::from_str(&saved).unwrap();
    assert_eq!(restored.open_folders, [level, projects]);
    assert_eq!(restored.shared_colors, h.state().ui.shared_colors);
    let mut again = testing::window_on(h.state().session.mailbox.clone(), "view.mail");
    again.state_mut().apply_prefs(restored);
    again.run_steps(3);
    assert!(at(&again, "folder", north).is_some() && at(&again, "folder", w.second[1]).is_none());
    // And shut again.
    let line = at(&h, "sharedMailbox", level).unwrap();
    click(&mut h, line.center());
    assert!(at(&h, "folder", inbox).is_none() && at(&h, "sharedMailboxCount", level).is_some());
}

/// What is drawn in the row `r`: its arrow, its name, and its count.
fn drawn(h: &Window, r: Rect) -> (Option<Rect>, Rect, Option<Rect>) {
    fn each(shape: &egui::Shape, out: &mut dyn FnMut(&egui::Shape)) {
        match shape {
            egui::Shape::Vec(all) => all.iter().for_each(|s| each(s, out)),
            one => out(one),
        }
    }
    let (mut arrow, mut texts) = (None, Vec::new());
    for clipped in &h.output().shapes {
        each(&clipped.shape, &mut |shape| {
            let at = shape.visual_bounding_rect();
            if !at.is_positive() || !r.contains(at.center()) {
                return;
            }
            match shape {
                egui::Shape::Path(p) if p.points.len() == 3 => arrow = Some(at),
                egui::Shape::Text(_) => texts.push(at),
                _ => {}
            }
        });
    }
    texts.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
    let count = (texts.len() > 1).then(|| texts[texts.len() - 1]);
    (arrow, texts[0], count)
}

/// The folders in a shared mailbox are a step further in than its own line, at every depth: the
/// arrow of one, and its name, are to the right of the mailbox's. An account's own stay as they are.
#[test]
fn its_folders_are_further_in_than_its_name() {
    let (mut h, w) = window();
    let [level, inbox, sent, projects, north] = w.first;
    let path = format!("Shared Folders/{SUPPORT}");
    let s = &mut h.state_mut().session;
    let far =
        add(s, w.account, Some(north), &format!("{path}/Projects/North/A name longer than there is room for in a pane"), SUPPORT, FolderKind::Custom);
    let quotes = add(s, w.account, Some(level), &format!("{path}/Quotes"), SUPPORT, FolderKind::Custom);
    mail(s, far, 4);
    for f in [level, projects, north] {
        h.state_mut().execute("ui.toggleFolder", json!({"id": f})).unwrap();
    }
    let own_drafts = h.state().session.mailbox.folder_of_kind(w.account, FolderKind::Drafts).unwrap();
    // In the narrowest pane too, where a name is cut before the count.
    for width in [230.0, 160.0] {
        let mut prefs = h.state().prefs();
        prefs.folder_pane_width = width;
        let mut h = testing::window_on(h.state().session.mailbox.clone(), "view.mail");
        h.state_mut().apply_prefs(prefs);
        h.run_steps(3);
        let row = |f: Id| drawn(&h, at(&h, "folder", f).unwrap());
        let line = at(&h, "sharedMailbox", level).unwrap();
        assert!(line.width() <= width + 1.0, "{line:?}");
        let (arrow, name, _) = drawn(&h, line);
        let arrow = arrow.unwrap().center().x;
        for (f, steps, has_arrow) in
            [(inbox, 1.0, false), (sent, 1.0, false), (projects, 1.0, true), (north, 2.0, true), (far, 3.0, false), (quotes, 1.0, false)]
        {
            let (its, called, count) = row(f);
            assert!(called.min.x >= name.min.x + steps * nav::INDENT - 1.0, "{width} {f}: {called:?} {name:?}");
            assert_eq!(its.is_some(), has_arrow, "{f}");
            assert!(its.is_none_or(|a| a.center().x >= arrow + steps * nav::INDENT - 0.5), "{width} {f}: {its:?} {arrow}");
            assert!(count.is_none_or(|c| called.max.x <= c.min.x), "{width} {f}: {called:?} {count:?}");
        }
        assert!(row(far).2.is_some() && (row(own_drafts).1.min.x - name.min.x).abs() < 1.5);
        // The arrow is clicked where it is drawn; where the mailbox's is, the row is.
        let r = at(&h, "folder", projects).unwrap();
        let its = row(projects).0.unwrap().center();
        click(&mut h, its);
        assert!(at(&h, "folder", north).is_none() && h.state().session.view.folder != projects);
        click(&mut h, pos2(r.min.x + nav::CHEVRON_X - 3.0, r.center().y));
        assert_eq!(h.state().session.view.folder, projects);
        // And the mark of a drop starts where they do.
        let to = pos2(r.center().x, r.min.y + 4.0);
        h.event(egui::Event::PointerMoved(at(&h, "folder", quotes).unwrap().center()));
        h.step();
        h.event(egui::Event::PointerButton {
            pos: at(&h, "folder", quotes).unwrap().center(),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
        for part in [0.5, 1.0] {
            let from = at(&h, "folder", quotes).unwrap().center();
            h.event(egui::Event::PointerMoved(from + (to - from) * part));
            h.step();
        }
        h.step();
        let mark = at(&h, "folderGap", projects).unwrap();
        assert!(mark.min.x >= r.min.x + nav::INDENT, "{mark:?} {r:?}");
    }
}

/// #1496: a shared mailbox's folder is named with it where it stands alone, by its whole address
/// when another has its name; in the pane by its own name, and the mailbox is as it was.
#[test]
fn its_inbox_is_told_from_the_owners() {
    let (mut h, w) = window();
    let app = h.state_mut();
    app.execute("folder.select", json!({"id": w.first[1]})).unwrap();
    assert_eq!(app.title_stem(), "Inbox - support@example.org");
    let mb = &app.session.mailbox;
    let inbox = mb.folder(w.first[1]).unwrap();
    assert_eq!((inbox.name.as_str(), nav::row_name(inbox)), ("INBOX", "Inbox"));
    assert_eq!(nav::folder_label(mb, inbox), "Inbox - support@example.org");
    assert_eq!(nav::result_folder_label(mb, mb.folder(w.own_inbox).unwrap()), "Inbox");
    // Alone of its name, by that.
    for f in w.second {
        app.session.mailbox.folder_mut(f).unwrap().shared_place = None;
    }
    let mb = &app.session.mailbox;
    assert_eq!(nav::folder_label(mb, mb.folder(w.first[2]).unwrap()), "Sent Items - Support");
}

#[test]
fn each_has_a_colour_of_its_own_and_keeps_it() {
    let (mut h, w) = window();
    let ctx = h.ctx.clone();
    let accent = |h: &Window, folder: Id| h.state().folder_tokens(&ctx, folder).accent;
    let window_accent = Tokens::get(&ctx).accent;
    let (a, b) = (accent(&h, w.first[1]), accent(&h, w.second[1]));
    assert!(a != b && a != window_accent && b != window_accent, "{a:?} {b:?}");
    assert_eq!((accent(&h, w.first[4]), accent(&h, w.own_inbox)), (a, window_accent));
    // The first of the colours is what an account without one is drawn in: the next two.
    let given: Vec<String> = h.state().ui.shared_colors.iter().map(|c| c.color.clone()).collect();
    assert_eq!(given, [ACCOUNT_COLORS[1].hex(), ACCOUNT_COLORS[2].hex()]);
    // One more takes the next, those here keep theirs; so does one that was gone and is back.
    let s = &mut h.state_mut().session;
    let third = share(s, w.account, w.top, "aardvark@example.org");
    let was = s.mailbox.folder(w.first[0]).unwrap().clone();
    s.mailbox.folders.retain(|f| f.id != w.first[0]);
    h.run_steps(3);
    h.state_mut().session.mailbox.folders.push(was);
    h.run_steps(3);
    h.state_mut().shared_trees();
    assert_eq!((accent(&h, w.first[1]), accent(&h, w.second[1])), (a, b));
    assert!(![a, b, window_accent].contains(&accent(&h, third[1])));
}

/// While one of its folders is open, the list is in its colour; another folder's list isn't.
#[test]
fn its_mail_is_listed_in_its_colour() {
    let (mut h, w) = window();
    let theirs = h.state().folder_tokens(&h.ctx.clone(), w.first[1]);
    let painted = |h: &Window, color: Color32| {
        h.output().shapes.iter().filter(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.fill == color) || text_in(&c.shape, color)).count()
    };
    // (Its line in the pane has its name in that colour already.)
    let shut = painted(&h, theirs.accent_text);
    assert!(shut > 0);
    h.state_mut().execute("folder.select", json!({"id": w.first[1]})).unwrap();
    h.run_steps(3);
    assert!(painted(&h, theirs.accent_text) > shut, "its unread mail and the filter in use");
    let first = h.state_mut().session.rows()[0].id;
    h.state_mut().execute("mail.select", json!({"id": first})).unwrap();
    h.run_steps(3);
    assert!(painted(&h, theirs.selection) > 0, "the row that is selected");
    h.state_mut().execute("folder.select", json!({"id": w.own_inbox})).unwrap();
    h.run_steps(3);
    assert_eq!(painted(&h, theirs.accent_text), shut);
}

fn text_in(shape: &egui::Shape, color: Color32) -> bool {
    match shape {
        egui::Shape::Text(t) => t.galley.job.sections.iter().any(|s| s.format.color == color) || t.fallback_color == color,
        egui::Shape::Vec(all) => all.iter().any(|s| text_in(s, color)),
        _ => false,
    }
}

/// Text in each of the colours can be read on every sheet it stands on, light and dark, in High
/// Contrast too.
#[test]
fn a_colour_can_be_read() {
    let ctx = egui::Context::default();
    for t in [Tokens::light(), Tokens::dark(), Tokens::light().high_contrast(), Tokens::dark().high_contrast()] {
        let need = if t.high_contrast { 7.0 } else { 4.5 };
        for color in ACCOUNT_COLORS {
            let own = t.of_color(&ctx, color);
            for (ink, sheet) in [
                (own.accent_text, own.panel),
                (own.accent_text, own.surface),
                (own.accent_text, own.selection),
                (own.accent_soft_text, own.accent_soft),
                (own.text, own.selection),
            ] {
                assert!(contrast(ink, sheet) >= need - 0.01, "{color:?}, dark {}: {ink:?} on {sheet:?}", t.dark);
            }
        }
    }
}

/// The ratio of the luminances of two colours (WCAG 2).
fn contrast(a: Color32, b: Color32) -> f32 {
    let channel = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let light = |c: Color32| 0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b());
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The folders that lead stay first: they aren't moved, nor is another moved among them.
#[test]
fn the_folders_that_lead_stay_there() {
    let (mut h, w) = window();
    let [_, inbox, sent, projects, north] = w.first;
    let app = h.state_mut();
    app.shared_trees();
    assert!(nav::reorder_peers(app, inbox, false).is_empty() && nav::reorder_peers(app, sent, false).is_empty());
    assert_eq!(nav::reorder_peers(app, projects, false), [projects]);
    assert_eq!(nav::reorder_peers(app, north, false), [north]);
    // The mailboxes themselves change places as their folders did.
    assert_eq!(nav::reorder_peers(app, w.first[0], false), [w.first[0], w.second[0]]);
    app.execute("folder.reorder", json!({"id": w.first[0], "before": null})).unwrap();
    h.run_steps(3);
    assert!(at(&h, "sharedMailbox", w.second[0]).unwrap().max.y <= at(&h, "sharedMailbox", w.first[0]).unwrap().min.y + 0.5);
}

#[test]
fn a_settings_file_may_say_anything_of_them() {
    let read = |v: serde_json::Value| serde_json::from_value::<UiState>(json!({"folderPaneWidth": 300.0, "sharedColors": v})).unwrap();
    for odd in [json!(null), json!("x"), json!({"a": 1}), json!([1, null, {"folder": -4, "color": "#112233"}, {"folder": 3, "color": "red"}])] {
        let ui = read(odd);
        assert!(ui.shared_colors.is_empty() && ui.folder_pane_width == 300.0);
    }
    assert_eq!(read(json!([{"folder": 3, "color": "#112233"}, 7])).shared_colors, [SharedColor { folder: 3, color: "#112233".into() }]);
    assert!(serde_json::from_value::<UiState>(json!({})).unwrap().open_folders.is_empty());
}

/// With names from anywhere and thousands of folders the window still draws.
#[test]
fn hostile_names_and_many_folders_are_drawn() {
    let (mut h, w) = window();
    let s = &mut h.state_mut().session;
    let long = format!("{}@{}", "w".repeat(3_000), "x".repeat(3_000));
    for owner in ["\u{202e}evil@example.org", "@", "a", &long] {
        share(s, w.account, w.top, owner);
    }
    let mut parent = w.first[3];
    for n in 0..60 {
        let Ok(id) = s.mailbox.add_folder(w.account, Some(parent), &format!("deep {n}")) else { break };
        parent = id;
    }
    for n in 0..3_000 {
        s.mailbox.add_folder_free(w.account, Some(w.first[0]), &format!("many {n}")).unwrap();
    }
    h.run_steps(2);
    let all: Vec<Id> = h.state().session.mailbox.folders.iter().filter(|f| f.theirs == Some(true)).map(|f| f.id).collect();
    for id in all {
        h.state_mut().execute("ui.toggleFolder", json!({"id": id})).unwrap();
    }
    h.run_steps(3);
    assert_eq!(h.state_mut().shared_trees().mailboxes.len(), 6);
    assert!(at(&h, "folder", w.first[1]).is_some());
}

/// The Move menu and Move Items list each as the pane does, not by its address under a level that
/// is no row there.
#[test]
fn the_move_list_has_each_as_a_mailbox_of_its_own() {
    use crate::ribbon::{FolderScope, folder_rows};
    let (mut h, w) = window();
    let everyones = {
        let s = &mut h.state_mut().session;
        let id = add(s, w.account, None, "Everyone", "", FolderKind::Custom);
        s.mailbox.folder_mut(id).unwrap().holds_only = false;
        id
    };
    for scope in [FolderScope::EveryAccount, FolderScope::ThisAccount, FolderScope::CopyTargets] {
        let (rows, many) = folder_rows(h.state(), scope);
        assert!(many);
        let headings: Vec<&str> = rows.iter().filter_map(|r| r.heading.as_deref()).collect();
        assert_eq!(headings, ["Grace (grace@example.org)", "Support (support@example.org)", "Support (support@studio.example)"]);
        assert!([w.top, w.first[0], w.second[0]].iter().all(|f| rows.iter().all(|r| r.id != *f)));
        let of = |folders: [Id; 5]| {
            let start = rows.iter().position(|r| r.id == folders[1]).unwrap();
            rows[start..start + 4].iter().map(|r| (r.id, r.depth, r.path.clone())).collect::<Vec<_>>()
        };
        for [_, inbox, sent, projects, north] in [w.first, w.second] {
            let wanted = [(inbox, 0, "Inbox"), (sent, 0, "Sent Items"), (projects, 0, "Projects"), (north, 1, "Projects/North")];
            assert_eq!(of([0, inbox, sent, projects, north]), wanted.map(|(id, depth, path)| (id, depth, path.to_string())));
        }
        // One that everyone shares is nobody's: it stays among the account's.
        let at = |id: Id| rows.iter().position(|r| r.id == id).unwrap();
        assert!(at(everyones) < at(w.first[1]));
        assert_eq!(rows.len(), h.state().session.mailbox.folders.len() - 3, "every folder once, but the three levels");
        // Found by the name or the address of the mailbox.
        let found = |typed: &str| rows.iter().filter(|r| r.matches(&mailcraft_model::words::fold(typed), &[])).map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(found("Inbox - Support (support@studio.example"), [w.second[1]]);
        assert_eq!(found(SUPPORT).len(), 4);
    }
}

/// A rule's list of folders, and what a rule is said to do, name one by its place in its mailbox.
#[test]
fn a_rules_folders_say_which_mailbox_they_are_in() {
    let (h, w) = window();
    let mb = &h.state().session.mailbox;
    let all = crate::forms::rules::folder_choices(mb, w.account);
    let theirs: Vec<(Id, &str)> = all.iter().filter(|(id, _)| w.first.contains(id)).map(|(id, path)| (*id, path.as_str())).collect();
    let [_, inbox, sent, projects, north] = w.first;
    assert_eq!(
        theirs,
        [
            (inbox, "Inbox - Support (support@example.org)"),
            (sent, "Sent Items - Support (support@example.org)"),
            (projects, "Projects - Support (support@example.org)"),
            (north, "Projects/North - Support (support@example.org)"),
        ]
    );
    assert!(all.iter().all(|(id, _)| *id != w.top) && all.len() == mb.folders.len() - 3);
    assert_eq!(nav::folder_path(mb, w.own_inbox), "Inbox");
    assert_eq!(nav::folder_path(mb, w.first[0]), "Support (support@example.org)");
}
