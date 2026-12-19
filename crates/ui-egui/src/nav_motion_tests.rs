// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The window's own animations in the panes on the left and in File: the marks that glide to what
//! is chosen, the pages that come in, and the chevrons that turn.

use egui::epaint::ClippedShape;
use mailcraft_engine::Session;
use serde_json::json;

use super::*;
use crate::Services;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

/// A context drawn into a frame at a time, `size` across, with animations playing or not.
struct Screen {
    ctx: egui::Context,
    size: egui::Vec2,
}

impl Screen {
    fn new(size: egui::Vec2) -> Screen {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        Screen { ctx, size }
    }

    /// One frame of `f` at `time` seconds, with `events`: what `f` gave back, and what was painted.
    fn frame<R>(&self, time: f64, plays: bool, events: Vec<egui::Event>, f: impl FnOnce(&mut Ui) -> R) -> (R, Vec<ClippedShape>) {
        self.ctx.all_styles_mut(|s| s.animation_time = if plays { 1.0 / 12.0 } else { 0.0 });
        let input = egui::RawInput {
            time: Some(time),
            predicted_dt: 1.0 / 60.0,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            events,
            ..Default::default()
        };
        let mut f = Some(f);
        let mut got = None;
        let mut out = self.ctx.run_ui(input, |ui| {
            if let Some(f) = f.take() {
                got = Some(f(ui));
            }
        });
        out.textures_delta.clear();
        (got.unwrap(), out.shapes)
    }

    fn tokens(&self) -> Tokens {
        Tokens::get(&self.ctx)
    }
}

fn app() -> MailApp {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app
}

/// The rectangles painted in `fill`, `size` across (to a hundredth).
fn rects(shapes: &[ClippedShape], fill: Color32, size: Option<egui::Vec2>) -> Vec<Rect> {
    shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(r) if r.fill == fill && size.is_none_or(|s| (r.rect.size() - s).length() < 0.01) => Some(r.rect),
            _ => None,
        })
        .collect()
}

/// The opacity of each text painted (of its colour: a faded one is painted fainter), with where
/// it is.
fn texts(shapes: &[ClippedShape]) -> Vec<(Pos2, u8)> {
    shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some((t.pos, t.fallback_color.a())),
            _ => None,
        })
        .collect()
}

fn between(x: f32, a: f32, b: f32) -> bool {
    x > a.min(b) + 0.01 && x < a.max(b) - 0.01
}

/// A mark glides when what it marks changes, from where it was, eased, and is there within its
/// time, then asks for no more frames. While what it marks stays, it is where its row is at once:
/// rows that move, a list that scrolls (its origin moves) never make it lag. Out of sight for a
/// frame, it comes back where it ends; with animations off it is there at once.
#[test]
fn a_mark_glides_only_when_what_it_marks_changes() {
    let screen = Screen::new(egui::vec2(400.0, 400.0));
    let id = egui::Id::unique("mark");
    let row = |y: f32| Rect::from_min_size(pos2(6.0, y), vec2(200.0, 22.0));
    let mark = |time: f64, plays: bool, key: u32, origin: Pos2, target: Rect| {
        screen.frame(time, plays, Vec::new(), |ui| marks::follow(ui, id, key, origin, target)).0
    };
    assert_eq!(mark(0.0, true, 1, Pos2::ZERO, row(0.0)), row(0.0), "in place the first time");
    assert_eq!(mark(0.1, true, 1, Pos2::ZERO, row(0.0)), row(0.0));
    // Another row chosen: on its way from the first frame, and there within the glide's time.
    let first = mark(0.2, true, 2, Pos2::ZERO, row(100.0));
    assert!(between(first.min.y, 0.0, 100.0), "{first:?}");
    assert!((first.height() - 22.0).abs() < 0.01);
    assert!(screen.ctx.has_requested_repaint());
    let later = mark(0.25, true, 2, Pos2::ZERO, row(100.0));
    assert!(later.min.y > first.min.y && later.min.y < 100.0, "{later:?}");
    assert_eq!(mark(0.2 + f64::from(motion::GLIDE) + 0.01, true, 2, Pos2::ZERO, row(100.0)), row(100.0));
    assert_eq!(mark(0.6, true, 2, Pos2::ZERO, row(100.0)), row(100.0));
    assert!(!screen.ctx.has_requested_repaint(), "settled, it asks for no frames");
    // The same row, moved (a folder folded above it): there at once.
    assert_eq!(mark(0.7, true, 2, Pos2::ZERO, row(150.0)), row(150.0));
    // Scrolled: the list's content moved under it, and the mark with it.
    let scrolled = row(150.0).translate(vec2(0.0, -120.0));
    assert_eq!(mark(0.8, true, 2, pos2(0.0, -120.0), scrolled), scrolled);
    assert!(!screen.ctx.has_requested_repaint());
    // Turned back halfway, it sets out from where it is.
    mark(1.0, true, 3, pos2(0.0, -120.0), row(300.0).translate(vec2(0.0, -120.0)));
    let mid = mark(1.05, true, 3, pos2(0.0, -120.0), row(300.0).translate(vec2(0.0, -120.0)));
    let back = mark(1.06, true, 2, pos2(0.0, -120.0), scrolled);
    assert!(between(back.min.y, scrolled.min.y, mid.min.y + 0.02), "{mid:?} {back:?}");
    // Off: where it ends, at once.
    assert_eq!(mark(2.0, false, 4, Pos2::ZERO, row(40.0)), row(40.0));
    // A frame without it, and back on another row: in place, as the first time.
    screen.frame(3.0, true, Vec::new(), |_| ());
    assert_eq!(mark(3.1, true, 5, Pos2::ZERO, row(220.0)), row(220.0));
    assert_eq!(mark(3.12, true, 5, Pos2::ZERO, row(220.0)), row(220.0));
    // And it glides again after that.
    assert!(between(mark(3.5, true, 6, Pos2::ZERO, row(0.0)).min.y, 0.0, 220.0));
}

/// A mark still on its way when its row moves (a folder folded above it) moves with it, all of the
/// way at once: what is left of the glide is the same as if the row had been there all along.
#[test]
fn a_mark_on_its_way_moves_with_its_row() {
    let row = |y: f32| Rect::from_min_size(pos2(6.0, y), vec2(200.0, 22.0));
    let halfway = |target: Rect| {
        let screen = Screen::new(egui::vec2(400.0, 400.0));
        let mark = |time: f64, key: u32, target: Rect| {
            screen.frame(time, true, Vec::new(), |ui| marks::follow(ui, egui::Id::unique("moved mark"), key, Pos2::ZERO, target)).0
        };
        mark(0.0, 1, row(0.0));
        mark(0.5, 2, row(100.0));
        let on_its_way = mark(0.53, 2, target);
        assert_eq!(mark(0.9, 2, target), target, "and it gets there");
        on_its_way
    };
    let (still, moved) = (halfway(row(100.0)), halfway(row(124.0)));
    assert!(between(still.min.y, 0.0, 100.0), "{still:?}");
    assert!((moved.min.y - still.min.y - 24.0).abs() < 0.01, "{still:?} {moved:?}");
    assert!((moved.height() - 22.0).abs() < 0.01, "{moved:?}");
}

/// A page fades in, where it is, when what it shows changes; it is in at once the first time,
/// when it comes back after a frame out of sight (on another page or not), and when animations
/// are off.
#[test]
fn a_page_comes_in_when_it_changes_but_not_when_it_comes_back() {
    let screen = Screen::new(egui::vec2(400.0, 400.0));
    let id = egui::Id::unique("page");
    let opacity = |time: f64, plays: bool, key: &str| {
        screen
            .frame(time, plays, Vec::new(), |ui| {
                marks::fade_in(ui, id, key);
                ui.opacity()
            })
            .0
    };
    assert_eq!(opacity(0.0, true, "info"), 1.0);
    assert_eq!(opacity(0.1, true, "info"), 1.0);
    let first = opacity(0.2, true, "options");
    assert!((0.25..1.0).contains(&first), "{first}");
    assert!(opacity(0.25, true, "options") > first);
    assert_eq!(opacity(0.2 + f64::from(motion::APPEAR) + 0.01, true, "options"), 1.0);
    assert_eq!(opacity(0.6, true, "options"), 1.0);
    assert!(!screen.ctx.has_requested_repaint());
    // Out of sight for a frame (File closed), then shown on another page: in at once, and stays.
    screen.frame(1.0, true, Vec::new(), |_| ());
    assert_eq!(opacity(1.1, true, "about"), 1.0);
    assert_eq!(opacity(1.12, true, "about"), 1.0);
    // A change after that comes in again.
    assert!(opacity(1.5, true, "info") < 1.0);
    // Off: in at once.
    assert_eq!(opacity(2.0, false, "open"), 1.0);
}

/// A chevron turns a quarter, from pointing right to pointing down, about its centre.
#[test]
fn a_chevron_turns_a_quarter_about_its_centre() {
    let c = pos2(10.0, 10.0);
    let p = pos2(14.0, 10.0);
    assert_eq!(marks::turned(p, c, 0.0), p);
    assert!((marks::turned(p, c, 1.0) - pos2(10.0, 14.0)).length() < 1e-4);
    let half = marks::turned(p, c, 0.5);
    assert!(half.x > 10.0 && half.y > 10.0 && ((half - c).length() - 4.0).abs() < 1e-4, "{half:?}");
    assert_eq!(marks::turned(p, c, f32::NAN), marks::turned(p, c, 1.0));
    assert_eq!(marks::turned(p, c, -3.0), p);
}

/// The highlights of the folder in view, as painted, from the top: its row in the account's list,
/// after its copy under Favorites when it was picked there.
fn highlights(shapes: &[ClippedShape], t: &Tokens) -> Vec<Rect> {
    let mut found: Vec<Rect> = shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(r) if r.fill == t.accent_soft && r.corner_radius == CornerRadius::same(6) => Some(r.rect),
            _ => None,
        })
        .collect();
    found.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
    found
}

/// The highlight of the folder in view in the account's list, as painted.
fn selection(shapes: &[ClippedShape], t: &Tokens) -> Rect {
    let found = highlights(shapes, t);
    assert!(matches!(found.len(), 1 | 2), "one highlight, and its copy's under Favorites: {found:?}");
    *found.last().unwrap()
}

/// A folder of the first account's own that isn't among the Favorites, the last the pane lists.
fn plain_folder(app: &MailApp) -> Id {
    let account = app.session.mailbox.accounts.first().unwrap().id;
    let rows = visible(&app.session.mailbox, &[], account);
    rows.iter().rev().find(|(f, _, _)| !f.favorite && f.id != app.session.view.folder).unwrap().0.id
}

/// Another folder chosen: the highlight glides from the row it was on to the new one, which it
/// reaches within the glide's time; after that nothing asks for frames. Off, it is there at once.
#[test]
fn the_folder_highlight_glides_to_the_folder_chosen() {
    let screen = Screen::new(egui::vec2(1280.0, 800.0));
    let t = screen.tokens();
    let mut app = app();
    let pane = |app: &mut MailApp, time: f64, plays: bool| {
        selection(
            &screen
                .frame(time, plays, Vec::new(), |ui| {
                    app.hit.clear();
                    folder_pane(app, ui)
                })
                .1,
            &t,
        )
    };
    let before = pane(&mut app, 0.0, true);
    assert_eq!(pane(&mut app, 0.1, true), before);
    // (The Inbox, among the Favorites, is highlighted there too; the folder chosen next isn't.)
    let drawn = |app: &mut MailApp, time: f64| highlights(&screen.frame(time, true, Vec::new(), |ui| folder_pane(app, ui)).1, &t).len();
    assert_eq!(drawn(&mut app, 0.15), 2);
    let folder = plain_folder(&app);
    app.execute("folder.select", json!({"id": folder})).unwrap();
    let first = pane(&mut app, 0.2, true);
    let end = pane(&mut app, 0.2 + f64::from(motion::GLIDE) + 0.01, true);
    assert!(between(first.min.y, before.min.y, end.min.y), "{before:?} {first:?} {end:?}");
    // It ends on the row of the folder chosen, as it was drawn before it glided.
    let row = highlight(app.hit.rect("folder", folder).unwrap()).shrink2(vec2(0.0, ROW_HIGHLIGHT_INSET));
    assert!((end.min - row.min).length() < 0.01 && (end.max - row.max).length() < 0.01, "{end:?} {row:?}");
    assert_eq!(pane(&mut app, 0.8, true), end);
    assert!(!screen.ctx.has_requested_repaint(), "settled, the pane asks for no frames");
    assert_eq!(drawn(&mut app, 0.85), 1, "the Favorites' copy has gone with the Inbox");
    // Off: on the folder chosen at once.
    let inbox = app.session.mailbox.inbox().unwrap();
    app.execute("folder.select", json!({"id": inbox})).unwrap();
    let off = pane(&mut app, 1.0, false);
    assert_eq!(pane(&mut app, 1.01, true), off, "where it ends");
    assert_ne!(off, end);
}

/// Scrolling the pane takes the highlight along with its row at every frame of the scroll: it
/// never lags behind, and nothing glides.
#[test]
fn scrolling_the_pane_never_makes_the_highlight_lag() {
    let screen = Screen::new(egui::vec2(800.0, 260.0));
    let t = screen.tokens();
    let mut app = app();
    let folder = plain_folder(&app);
    app.execute("folder.select", json!({"id": folder})).unwrap();
    let mut time = 0.0;
    let mut pane = |app: &mut MailApp, events: Vec<egui::Event>| {
        time += 1.0 / 60.0;
        selection(
            &screen
                .frame(time, true, events, |ui| {
                    app.hit.clear();
                    folder_pane(app, ui)
                })
                .1,
            &t,
        )
    };
    let row = |app: &MailApp| highlight(app.hit.rect("folder", folder).unwrap()).shrink2(vec2(0.0, ROW_HIGHLIGHT_INSET));
    for _ in 0..3 {
        pane(&mut app, Vec::new());
    }
    let at_rest = pane(&mut app, Vec::new());
    let start = row(&app);
    assert!((at_rest.min - start.min).length() < 0.01);
    let over = pos2(100.0, 150.0);
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -160.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    };
    pane(&mut app, vec![egui::Event::PointerMoved(over)]);
    pane(&mut app, vec![wheel]);
    let mut moved = false;
    for _ in 0..40 {
        let painted = pane(&mut app, Vec::new());
        let now = row(&app);
        assert!((painted.min - now.min).length() < 0.01 && (painted.max - now.max).length() < 0.01, "{painted:?} {now:?}");
        moved |= (now.min.y - start.min.y).abs() > 1.0;
    }
    assert!(moved, "the pane scrolled");
}

/// The bar beside the module in view glides to the module that comes in front, and its icon
/// lights; then nothing asks for frames.
#[test]
fn the_module_mark_glides_to_the_module_in_front() {
    let screen = Screen::new(egui::vec2(1280.0, 800.0));
    let t = screen.tokens();
    let mut app = app();
    let bar = |app: &mut MailApp, time: f64, plays: bool| {
        let shapes = screen.frame(time, plays, Vec::new(), |ui| module_bar(app, ui)).1;
        let found = rects(&shapes, t.accent, Some(vec2(2.0, 32.0)));
        assert_eq!(found.len(), 1, "{found:?}");
        found[0]
    };
    let mail = bar(&mut app, 0.0, true);
    assert_eq!(bar(&mut app, 0.1, true), mail);
    app.execute("view.calendar", json!({})).unwrap();
    let first = bar(&mut app, 0.2, true);
    let end = bar(&mut app, 0.2 + f64::from(motion::GLIDE) + 0.01, true);
    assert!((end.min.y - mail.min.y - RAIL_PITCH).abs() < 0.01, "{mail:?} {end:?}");
    assert!(between(first.min.y, mail.min.y, end.min.y), "{first:?}");
    assert_eq!(bar(&mut app, 0.8, true), end);
    assert!(!screen.ctx.has_requested_repaint());
    app.execute("view.mail", json!({})).unwrap();
    assert_eq!(bar(&mut app, 1.0, false), mail, "off: at once");
}

/// File: the mark of the page in view glides to the page chosen, and the page comes in where it
/// is; File opened again on another page shows it whole at once, its mark in place.
#[test]
fn files_pages_come_in_and_their_mark_glides() {
    let screen = Screen::new(egui::vec2(1280.0, 800.0));
    let t = screen.tokens();
    let mut app = app();
    app.run("ui.backstage", json!({"value": true, "page": "info"})).unwrap();
    let file = |app: &mut MailApp, time: f64| {
        let shapes = screen.frame(time, true, Vec::new(), |ui| crate::backstage::show(app, ui, 1.0)).1;
        let found = rects(&shapes, t.backstage_mark, Some(vec2(3.0, 18.0)));
        assert_eq!(found.len(), 1, "{found:?}");
        // (The pages' words, right of the column.)
        // (Whole, the page has words in an opaque colour; coming in, none.)
        let strongest = texts(&shapes).into_iter().filter(|(p, _)| p.x > 230.0).map(|(_, a)| a).max().unwrap_or(0);
        (found[0], strongest)
    };
    let (info, whole) = file(&mut app, 0.0);
    assert_eq!(whole, 255, "in at once the first time");
    file(&mut app, 0.1);
    app.run("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
    let (first, faint) = file(&mut app, 0.2);
    assert!(faint < 255, "the page chosen comes in");
    let (options, whole) = file(&mut app, 0.2 + f64::from(motion::GLIDE.max(motion::APPEAR)) + 0.01);
    assert_eq!(whole, 255);
    assert!(between(first.min.y, info.min.y, options.min.y), "{info:?} {first:?} {options:?}");
    // Closed, then opened again on another page: whole, its mark in place.
    screen.frame(1.0, true, Vec::new(), |_| ());
    app.run("ui.backstage", json!({"value": true, "page": "about"})).unwrap();
    let (about, whole) = file(&mut app, 1.1);
    assert_eq!(whole, 255);
    assert_eq!(file(&mut app, 1.12).0, about);
    assert!(about.min.y > options.min.y);
}
