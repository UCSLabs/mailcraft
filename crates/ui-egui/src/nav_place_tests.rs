// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The card look's navigation at the side or at the foot of the pane, as the design has it: a
//! button over Options moves the modules to the foot of the pane; there they are icons, a button at
//! the row's end moves them back, and Options is in the title bar beside MailCraft's name.

use egui_kittest::kittest::Queryable as _;

use crate::people_view::testing;

#[test]
fn the_navigation_moves_to_the_foot_of_the_pane_and_back() {
    let mut w = testing::modern_window("view.mail");
    // At the side: the module bar, and over Options the button that moves it.
    assert!(w.state().hit.rect("module", 0).is_some(), "the module bar");
    let options = w.state().hit.rect("moduleOptions", 0).unwrap();
    let mover = w.state().hit.rect("moduleNavFoot", 0).unwrap();
    assert!(mover.max.y <= options.min.y, "{mover:?} over Options at {options:?}");
    w.get_by_label("Move navigation to bottom").click();
    w.run_steps(4);
    assert!(w.state().session.view.nav_foot);
    // At the foot: the four modules, Folders and the button back; no module bar; Options in the title bar.
    assert!(w.state().hit.rect("module", 0).is_none(), "no module bar");
    for n in 0..5 {
        assert!(w.state().hit.rect("moduleFoot", n).is_some(), "module {n} at the foot");
    }
    let options = w.state().hit.rect("moduleOptions", 0).unwrap();
    assert!(options.min.y < 60.0, "Options in the title bar: {options:?}");
    w.get_by_label("Calendar").click();
    w.run_steps(3);
    assert_eq!(w.state().session.view.module, mailcraft_engine::Module::Calendar);
    w.get_by_label("Move navigation to side").click();
    w.run_steps(4);
    assert!(!w.state().session.view.nav_foot && w.state().hit.rect("module", 0).is_some());
}

/// At the foot of a narrow pane (Tasks' filters) the modules, Folders and the button back are smaller,
/// and none of them is over another or past the pane's edge.
#[test]
fn the_row_at_the_foot_of_a_narrow_pane_keeps_its_buttons_apart() {
    let mut w = testing::modern_window("view.tasks");
    w.state_mut().execute("view.navigationBar", serde_json::json!({"value": "foot"})).unwrap();
    w.run_steps(4);
    let mut rects: Vec<egui::Rect> = (0..5).map(|n| w.state().hit.rect("moduleFoot", n).expect("a module")).collect();
    rects.push(w.state().hit.rect("moduleNavSide", 0).expect("the button back"));
    for (i, a) in rects.iter().enumerate() {
        for b in rects.iter().skip(i + 1) {
            assert!(!a.intersects(*b), "{a:?} over {b:?}");
        }
    }
    let footer = w.state().hit.rect("moduleFootBar", 0).expect("the Tasks navigation footer");
    assert!(rects.iter().all(|r| footer.contains_rect(*r)), "{rects:?} in {footer:?}");
}

/// The outlines in the accent the window draws: where the keyboard is.
fn rings(w: &testing::Window) -> Vec<egui::Rect> {
    let accent = crate::theme::Tokens::get(&w.ctx).accent;
    let ring = |c: &egui::epaint::ClippedShape| match &c.shape {
        egui::Shape::Rect(s) if s.stroke.color == accent && s.stroke.width > 1.0 => Some(s.rect),
        _ => None,
    };
    w.output().shapes.iter().filter_map(ring).collect()
}

/// Whether one of them is round `r`.
fn ringed(w: &testing::Window, r: egui::Rect) -> bool {
    rings(w).iter().any(|ring| (ring.center() - r.center()).length() < 1.0)
}

/// Gives the keyboard to the button named `label` at `r`.
fn focus(w: &mut testing::Window, label: &str, r: egui::Rect) {
    w.query_all_by_label(label).find(|n| (n.rect().center() - r.center()).length() < 2.0).unwrap_or_else(|| panic!("{label}")).focus();
    w.run_steps(2);
}

/// Each of the card look's navigation buttons (a module, Move navigation to bottom, Options; at the
/// foot, Move navigation to side) shows when it has the keyboard: an outline in the accent.
#[test]
fn the_navigation_buttons_show_where_the_keyboard_is() {
    let mut w = testing::modern_window("view.mail");
    for (label, kind, id) in [("Calendar", "module", 1), ("Move navigation to bottom", "moduleNavFoot", 0), ("Options", "moduleOptions", 0)] {
        let r = w.state().hit.rect(kind, id).unwrap();
        assert!(!ringed(&w, r), "{label}: no outline without the keyboard");
        focus(&mut w, label, r);
        assert!(ringed(&w, r), "{label}: outlined with the keyboard");
    }
    w.get_by_label("Move navigation to bottom").click();
    w.run_steps(4);
    let back = w.state().hit.rect("moduleNavSide", 0).unwrap();
    assert!(!ringed(&w, back));
    focus(&mut w, "Move navigation to side", back);
    assert!(ringed(&w, back), "Move navigation to side: outlined with the keyboard");
}

/// So do the tabs and the buttons of the card look's title row: Options, there while the modules
/// are at the foot of the pane, Search commands, a tab and, after the last tab, the account's picture.
#[test]
fn the_title_rows_buttons_show_where_the_keyboard_is() {
    let mut w = testing::modern_window("view.mail");
    w.state_mut().execute("view.navigationBar", serde_json::json!({"value": "foot"})).unwrap();
    w.set_size(egui::vec2(1400.0, 760.0));
    w.run_steps(4);
    let help = crate::ribbon::hit_id("Help");
    for (label, kind, id) in [("Options", "moduleOptions", 0), ("Search commands", "ribbonSearch", 0), ("Help", "ribbonTab", help)] {
        let r = w.state().hit.rect(kind, id).expect(label);
        assert!(!ringed(&w, r), "{label}: no outline without the keyboard");
        focus(&mut w, label, r);
        assert!(ringed(&w, r), "{label}: outlined with the keyboard");
    }
    // The account's picture is right of Options, at the row's end.
    let options = w.state().hit.rect("moduleOptions", 0).unwrap();
    let account = |w: &testing::Window| rings(w).iter().any(|r| r.min.x > options.max.x && (r.center().y - options.center().y).abs() < 1.0);
    assert!(!account(&w));
    w.key_press(egui::Key::Tab);
    w.run_steps(2);
    assert!(account(&w), "the account's picture: outlined with the keyboard");
}

/// A Mac's title bar, which the card look leaves as it is, has Options too while the modules are at
/// the foot of the pane, and only then; the other themes have no such button.
#[test]
fn a_macs_title_bar_has_options_while_the_modules_are_at_the_foot() {
    let mut w = testing::modern_window("view.mail");
    w.state_mut().integrated_titlebar = true;
    w.set_size(egui::vec2(1280.0, 760.0));
    w.run_steps(4);
    let search = w.state().hit.rect("searchBox", 0).expect("the search box");
    assert!(w.state().hit.rect("moduleOptions", 0).is_some_and(|r| r.min.y > search.max.y), "in the module bar");
    w.state_mut().execute("view.navigationBar", serde_json::json!({"value": "foot"})).unwrap();
    w.run_steps(4);
    let options = w.state().hit.rect("moduleOptions", 0).expect("Options in the title bar");
    let search = w.state().hit.rect("searchBox", 0).expect("the search box keeps its place");
    assert!((options.center().y - search.center().y).abs() < 1.0 && options.min.x > search.max.x, "{options:?}, the box at {search:?}");
    testing::click(&mut w, options.center(), egui::PointerButton::Primary, 1);
    w.run_steps(3);
    assert!(w.state().ui.backstage && w.state().ui.backstage_page == "options", "it opens Options");
    w.state_mut().execute("ui.backstage", serde_json::json!({"value": false})).unwrap();
    w.state_mut().execute("ui.theme", serde_json::json!({"value": "light"})).unwrap();
    w.run_steps(4);
    assert!(w.state().hit.rect("moduleOptions", 0).is_none(), "Light has none");
}

/// The button that hides the folder pane is there before the first account is added too, when the
/// pane has no heading to carry it.
#[test]
fn an_empty_folder_pane_can_be_hidden() {
    let mut w = testing::window_on(mailcraft_model::Mailbox::default(), "view.mail");
    w.state_mut().execute("ui.theme", serde_json::json!({"value": "modernLight"})).unwrap();
    w.run_steps(4);
    let hide = w.state().hit.rect("folderPaneHide", 0).expect("the button");
    testing::click(&mut w, hide.center(), egui::PointerButton::Primary, 1);
    w.run_steps(4);
    assert!(w.state().hit.rect("folderPaneHide", 0).is_none(), "hidden");
}

/// What the window draws of `text` in the folder pane, from the top: where it starts, and its font.
fn in_the_pane(w: &testing::Window, text: &str) -> Vec<(egui::Pos2, egui::FontId)> {
    let pane = w.state().hit.rect("folderPane", 0).map_or(300.0, |r| r.max.x);
    let of = |c: &egui::epaint::ClippedShape| match &c.shape {
        egui::Shape::Text(s) if s.galley.text() == text && s.pos.x < pane => Some((s.pos, s.galley.job.sections[0].format.font_id.clone())),
        _ => None,
    };
    let mut all: Vec<_> = w.output().shapes.iter().filter_map(of).collect();
    all.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
    all
}

/// A folder starts one step further in than the one it is in, whether it has folders of its own or not.
#[test]
fn a_folder_starts_further_in_than_the_one_it_is_in() {
    let mut w = testing::modern_window("view.mail");
    w.run_steps(4);
    let left = |w: &testing::Window, name: &str| in_the_pane(w, name).last().unwrap_or_else(|| panic!("{name}")).0.x;
    let (projects, atlas) = (left(&w, "Projects"), left(&w, "Atlas"));
    assert_eq!(atlas - projects, 16.0);
    let id = w.state().session.mailbox.folders.iter().find(|f| f.name == "Atlas").unwrap().id;
    w.state_mut().execute("folder.new", serde_json::json!({"name": "Sketches", "parent": id})).unwrap();
    w.run_steps(4);
    assert_eq!(left(&w, "Atlas"), atlas, "it has a chevron now, in the room kept for it");
    assert_eq!(left(&w, "Sketches") - atlas, 16.0);
}

/// A heading (Favorites, an account) is heavier than every folder under it, a selected one too.
#[test]
fn the_folder_panes_headings_are_bold() {
    let w = testing::modern_window("view.mail");
    let account = w.state().session.mailbox.accounts[0].shown_name(200);
    for heading in ["Favorites", account.as_str()] {
        assert_eq!(in_the_pane(&w, heading)[0].1, crate::theme::bold(14.0), "{heading}");
    }
    assert!(in_the_pane(&w, "Inbox").iter().all(|(_, font)| *font == crate::theme::semibold(13.5)));
}
