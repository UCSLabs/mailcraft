// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The card look's navigation at the side or at the foot of the pane, as the design has it: a
//! button over Options moves the modules to the foot of the pane; there they are icons, a button at
//! the row's end moves them back, and Options is in the title bar beside MailCraft's name.

use egui_kittest::kittest::Queryable as _;

use crate::people_view::testing;

#[test]
fn the_navigation_moves_to_the_foot_of_the_pane_and_back() {
    let mut w = testing::window("view.mail");
    // At the side: the module bar, and over Options the button that moves it.
    assert!(w.state().hit.rect("module", 0).is_some(), "the module bar");
    let options = w.state().hit.rect("moduleOptions", 0).unwrap();
    let mover = w.state().hit.rect("moduleNavFoot", 0).unwrap();
    assert!(mover.max.y <= options.min.y, "{mover:?} over Options at {options:?}");
    w.get_by_label("Move navigation to bottom").click();
    w.run_steps(4);
    assert!(w.state().session.view.nav_foot);
    // At the foot: the four modules and the button back; no module bar; Options in the title bar.
    assert!(w.state().hit.rect("module", 0).is_none(), "no module bar");
    for n in 0..4 {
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
