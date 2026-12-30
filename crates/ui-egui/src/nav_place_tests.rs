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

/// Each of the card look's navigation buttons (a module, Move navigation to bottom, Options; at the
/// foot, Move navigation to side) shows when it has the keyboard: an outline in the accent.
#[test]
fn the_navigation_buttons_show_where_the_keyboard_is() {
    let mut w = testing::modern_window("view.mail");
    let accent = crate::theme::Tokens::get(&w.ctx).accent;
    let ringed = |w: &testing::Window, r: egui::Rect| {
        w.output().shapes.iter().any(|c| {
            matches!(&c.shape, egui::Shape::Rect(s) if s.stroke.color == accent && s.stroke.width > 1.0 && (s.rect.center() - r.center()).length() < 1.0)
        })
    };
    let focus = |w: &mut testing::Window, label: &str, r: egui::Rect| {
        w.query_all_by_label(label).find(|n| (n.rect().center() - r.center()).length() < 2.0).unwrap_or_else(|| panic!("{label}")).focus();
        w.run_steps(2);
    };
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
