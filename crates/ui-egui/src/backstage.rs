// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Backstage (File): accounts and the mailbox, opening and exporting, options, About.

use std::sync::Arc;

use egui::{Align2, Rect, Sense, Stroke, Ui, pos2, vec2};
use mailcraft_engine::date_format::{DATE_FORMAT_MAX, DateFormat, DateFormatError};
use mailcraft_model::{AccountKind, Security};
use mailcraft_time::Weekday;
use serde_json::json;

use crate::theme::{Tokens, regular, semibold};
use crate::{MailApp, icons};

/// The pages: code, label, icon.
pub const PAGES: &[(&str, &str, &str)] = &[
    ("info", "Info", "info"),
    ("open", "Open & Export", "import"),
    ("options", "Options", "options"),
    ("signatures", "Signatures", "signature"),
    ("about", "About", "help"),
];

/// File's column in the card look: its width, a page's row, and the size of the names.
const CARD_COLUMN_W: f32 = 232.0;
const CARD_ROW_H: f32 = 34.0;
/// The height of the Exit footer at the foot of the column.
const EXIT_FOOT: f32 = 46.0;

pub fn show(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    if t.cards {
        card_show(app, ui, &t);
        return;
    }
    let top = if app.integrated_titlebar { crate::chrome::MAC_TITLE_BAR } else { 0.0 };
    // The column of pages: the accent with its ink on a light window; in the dark a neutral
    // column, where the accent only marks the page in view.
    let (column, ink) = (t.backstage_column, t.backstage_ink);
    let nav = if crate::rtl::is_rtl() { egui::Panel::right("backstage_nav") } else { egui::Panel::left("backstage_nav") };
    nav.exact_size(210.0).resizable(false).show_separator_line(false).frame(egui::Frame::NONE.fill(column)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        ui.add_space(top + 10.0);
        // Back to the mailbox.
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r.shrink2(vec2(8.0, 2.0)), 5.0, ink.linear_multiply(0.14));
        }
        icons::paint(
            ui.painter(),
            Rect::from_center_size(pos2(crate::rtl::x_at(r, 28.0), r.center().y), vec2(18.0, 18.0)),
            if crate::rtl::is_rtl() { "next" } else { "previous" },
            ink,
            ink,
        );
        ui.painter().text(pos2(crate::rtl::x_at(r, 48.0), r.center().y), crate::rtl::anchor(), tl!("Back"), semibold(13.5), ink);
        if resp.clicked() {
            let _ = app.run("ui.backstage", json!({"value": false}));
        }
        ui.add_space(10.0);
        // The pages stand above the Exit footer, 36 points a row; when the column is too short for
        // them (the smallest window at a large interface size) the rows come closer, and below
        // that the list scrolls, so the footer is never covered (#3375). Exit is added after them,
        // so Tab reaches Back and the pages before it.
        let foot = if cfg!(target_arch = "wasm32") { 0.0 } else { EXIT_FOOT + 2.0 };
        let pages_h = (ui.available_height() - foot).max(0.0);
        let n = PAGES.len() as f32;
        let row_h = ((pages_h - 2.0 * (n - 1.0)) / n).clamp(26.0, 36.0);
        egui::ScrollArea::vertical().max_height(pages_h).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            for (code, label, icon) in PAGES {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                if resp.gained_focus() {
                    resp.scroll_to_me(None);
                }
                // Where the item is, for the window's own clicking and the tests (#3375): only the
                // part the scroll viewport shows, so a row scrolled out of sight is not recorded
                // with a centre that lands on the Exit footer and quits the app when clicked by name.
                let visible = r.intersect(ui.clip_rect());
                if visible.is_positive() {
                    app.hit.add_key(format!("backstagePage_{code}"), visible);
                }
                let active = app.ui.backstage_page == *code;
                if active {
                    ui.painter().rect_filled(r.shrink2(vec2(8.0, 2.0)), 6.0, t.accent_soft);
                } else if resp.hovered() {
                    ui.painter().rect_filled(r.shrink2(vec2(8.0, 2.0)), 6.0, t.hover);
                }
                let ink = if active { t.accent_soft_text } else { ink };
                if active {
                    let mark = if crate::rtl::is_rtl() { r.max.x - 11.0 } else { r.min.x + 8.0 };
                    ui.painter().rect_filled(Rect::from_min_size(pos2(mark, r.center().y - 9.0), vec2(3.0, 18.0)), 1.5, t.backstage_mark);
                }
                icons::paint(ui.painter(), Rect::from_center_size(pos2(crate::rtl::x_at(r, 28.0), r.center().y), vec2(16.0, 16.0)), icon, ink, ink);
                ui.painter().text(
                    pos2(crate::rtl::x_at(r, 48.0), r.center().y),
                    crate::rtl::anchor(),
                    tl!(label),
                    if active { semibold(13.0) } else { regular(13.0) },
                    ink,
                );
                if resp.clicked() {
                    let _ = app.run("ui.backstage", json!({"value": true, "page": code}));
                }
            }
        });
        // Exit at the foot of the column, as Outlook's File has it (#3375): it quits MailCraft,
        // where the close button hides it to the system tray when that is on, so leaving no longer
        // means finding the tray icon. A browser page has no app to quit, so the browser build
        // has no Exit item.
        if !cfg!(target_arch = "wasm32") {
            egui::Panel::bottom("backstage_exit").exact_size(EXIT_FOOT).resizable(false).show_separator_line(false).frame(egui::Frame::NONE).show(
                ui,
                |ui| {
                    ui.add_space(8.0);
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(r.shrink2(vec2(8.0, 2.0)), 5.0, ink.linear_multiply(0.14));
                    }
                    if resp.has_focus() {
                        ui.painter().rect_stroke(r.shrink2(vec2(8.0, 2.0)), 5.0, Stroke::new(2.0, t.focus_ring), egui::StrokeKind::Inside);
                    }
                    icons::paint(
                        ui.painter(),
                        Rect::from_center_size(pos2(crate::rtl::x_at(r, 28.0), r.center().y), vec2(16.0, 16.0)),
                        "exit",
                        ink,
                        ink,
                    );
                    ui.painter().text(pos2(crate::rtl::x_at(r, 48.0), r.center().y), crate::rtl::anchor(), tl!("Exit"), semibold(13.0), ink);
                    // For tests and the window's own clicking: where the item stands (#3375).
                    app.hit.add("backstageExit", 0, r);
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Exit")));
                    if resp.clicked() {
                        // The app's own quit, as the tray icon's Quit and the control channel's
                        // `app.quit` ask it: through the questions about what is being written,
                        // and never a hide to the tray.
                        app.quit_requested = true;
                    }
                },
            );
        }
    });
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(t.surface).inner_margin(egui::Margin { left: 36, right: 36, top: 24, bottom: 24 }))
        .show(ui, |ui| {
            ui.add_space(top);
            page(app, ui, &t);
        });
}

/// The page in view, in a scrolling column no wider than 760.
fn page(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    // In the card look each page (and each page of Options) scrolls on its own: one opened for the
    // first time starts at its top.
    let section = if app.ui.backstage_page == "options" { options_page(app) } else { "" };
    let salt = if t.cards { ("backstage_page", app.ui.backstage_page.clone(), section) } else { ("backstage_page", String::new(), "") };
    egui::ScrollArea::vertical().id_salt(salt).auto_shrink([false, false]).show(ui, |ui| {
        // Never more than is on screen: egui would lay the page out wider and cut it off. (In the
        // card look the scroll bar stays in view: it has room of its own beside the page.)
        let bar = if t.cards { ui.spacing().scroll.bar_width + 8.0 } else { 0.0 };
        ui.set_max_width((ui.available_width() - bar).min(760.0));
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        // Hebrew: every line starts at the right edge.
        crate::rtl::body(ui, |ui| match app.ui.backstage_page.as_str() {
            "open" => open(app, ui, t),
            "options" if t.cards => card_options(app, ui, t),
            "options" => options(app, ui, t),
            "signatures" => crate::signatures::page(app, ui, t),
            "about" => about(app, ui, t),
            _ => info(app, ui, t),
        });
        // (So that a page's last buttons don't end on the card's edge.)
        if t.cards {
            ui.add_space(16.0);
        }
    });
}

/// File view in the card look ([`Tokens::cards`]): one card under the title bar, beside the
/// module bar, with the column of pages down its left (File and the arrow back to the mailbox at
/// its top, Report a Problem and Copy Diagnostics at its foot) and the page in view beside it.
fn card_show(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let gap = crate::theme::CARD_GAP as i8;
    // Two cards, as the folder pane and the list are: File's column, and the page beside it.
    egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.canvas).inner_margin(egui::Margin::same(gap))).show(ui, |ui| {
        {
            // Hebrew: the column at the right, its rows from the right, Back pointing right.
            let rtl = crate::rtl::is_rtl();
            let (nav, margin) = if rtl {
                (egui::Panel::right("backstage_nav"), egui::Margin { left: gap, ..Default::default() })
            } else {
                (egui::Panel::left("backstage_nav"), egui::Margin { right: gap, ..Default::default() })
            };
            nav.exact_size(CARD_COLUMN_W + f32::from(gap)).resizable(false).show_separator_line(false).frame(t.card(t.panel, margin)).show(
                ui,
                |ui| {
                    let whole = ui.max_rect();
                    ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                    // (Not on Options' column, where it would read as leaving the settings.)
                    let exit = !cfg!(target_arch = "wasm32") && app.ui.backstage_page != "options";
                    let foot = if exit { EXIT_FOOT } else { 0.0 };
                    let rows = Rect::from_min_max(whole.min, pos2(whole.max.x, (whole.max.y - foot).max(whole.min.y)));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rows), |ui| card_column(app, ui, t, rows));
                    // Exit at its foot, as the other themes' File has it (#3375), after the rows, so
                    // that Tab comes to it last. The browser has nothing to quit.
                    if exit {
                        let at = Rect::from_min_max(pos2(whole.min.x, rows.max.y), whole.max);
                        ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
                            ui.add_space((EXIT_FOOT - CARD_ROW_H) / 2.0);
                            let resp = card_row(ui, t, "exit", tl!("Exit"), false, false);
                            app.hit.add("backstageExit", 0, resp.rect);
                            if resp.clicked() {
                                app.quit_requested = true;
                            }
                        });
                    }
                },
            );
            egui::CentralPanel::default()
                .frame(t.card(t.surface, egui::Margin::ZERO).inner_margin(egui::Margin { left: 40, right: 32, top: 28, bottom: 16 }))
                .show(ui, |ui| page(app, ui, t));
        }
    });
}

/// The rows of File's column in the card look, within `full`: File and the arrow back to the
/// mailbox, the pages, Report a Problem and Copy Diagnostics; or Options' own.
fn card_column(app: &mut MailApp, ui: &mut Ui, t: &Tokens, full: Rect) {
    ui.add_space(16.0);
    // Options has a column of its own: its pages, under the arrow back to File's.
    if app.ui.backstage_page == "options" {
        options_column(app, ui, t, full);
        return;
    }
    // File, and the arrow back to the mailbox.
    let (r, resp) = ui.allocate_exact_size(vec2(full.width(), 30.0), Sense::click());
    let back = r.shrink2(vec2(10.0, 0.0));
    app.hit.add("backstageBack", 0, back);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Back")));
    if resp.hovered() {
        ui.painter().rect_filled(back, f32::from(t.control_radius), t.hover);
    }
    back_heading(ui, t, back, tl!("File"));
    if resp.on_hover_text(tl!("Back")).clicked() {
        let _ = app.run("ui.backstage", json!({"value": false}));
    }
    ui.add_space(12.0);
    // They scroll under Back when the window is too short for them all, so none is out of reach.
    egui::ScrollArea::vertical().id_salt("file_pages").auto_shrink([false, false]).show(ui, |ui| {
        for (code, label, icon) in PAGES {
            let active = app.ui.backstage_page == *code;
            // (Options opens a column of its own: its row says so.)
            let resp = card_row(ui, t, icon, tl!(label), active, *code == "options");
            // (Where it can be clicked: in view.)
            let seen = resp.rect.intersect(ui.clip_rect());
            if seen.is_positive() {
                app.hit.add_key(format!("backstagePage_{code}"), seen);
            }
            if resp.clicked() {
                let _ = app.run("ui.backstage", json!({"value": true, "page": code}));
            }
        }
        ui.add_space(10.0);
        ui.painter().hline(full.min.x + 16.0..=full.max.x - 16.0, ui.cursor().min.y, Stroke::new(1.0, t.border_faint));
        ui.add_space(10.0);
        // What a tester looks for (D1), on the column of File.
        if card_row(ui, t, "report", tl!("Report a Problem"), false, false).clicked() {
            let _ = app.run("ui.reportProblem", json!({}));
        }
        if card_row(ui, t, "copy", tl!("Copy Diagnostics"), false, false).clicked() {
            let _ = app.run("ui.copyDiagnostics", json!({}));
        }
    });
}

/// The pages of File › Options in the card look: code, label, icon.
pub const OPTION_PAGES: &[(&str, &str, &str)] = &[
    ("general", tl_later!("General"), "options"),
    ("mail", tl_later!("Mail"), "mail"),
    ("calendar", tl_later!("Calendar"), "calendar"),
    ("accounts", tl_later!("Accounts"), "account"),
    ("appearance", tl_later!("Appearance"), "theme"),
    ("language", tl_later!("Language"), "globe"),
    ("security", tl_later!("Security"), "digitalSign"),
    ("privacy", tl_later!("Privacy"), "private"),
    ("advanced", tl_later!("Advanced"), "server"),
];

/// The column of File › Options in the card look: Options and the arrow back to File's own
/// column at its top, then its pages, the one in view on the accent's wash.
fn options_column(app: &mut MailApp, ui: &mut Ui, t: &Tokens, full: Rect) {
    let (r, resp) = ui.allocate_exact_size(vec2(full.width(), 30.0), Sense::click());
    let back = r.shrink2(vec2(10.0, 0.0));
    app.hit.add("backstageBack", 0, back);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Back to File")));
    if resp.hovered() {
        ui.painter().rect_filled(back, f32::from(t.control_radius), t.hover);
    }
    back_heading(ui, t, back, tl!("Options"));
    if resp.on_hover_text(tl!("Back to File")).clicked() {
        let _ = app.run("ui.backstage", json!({"value": true, "page": "info"}));
    }
    ui.add_space(12.0);
    let now = options_page(app);
    // The pages scroll under Back when the window is too short for them all (a large interface
    // size), so that the last of them can still be reached.
    egui::ScrollArea::vertical().id_salt("options_pages").auto_shrink([false, false]).show(ui, |ui| {
        for (n, (code, label, icon)) in OPTION_PAGES.iter().enumerate() {
            let before = ui.cursor().min.y;
            if card_row(ui, t, icon, tl!(label), *code == now, false).clicked() {
                let _ = app.run("ui.backstage", json!({"value": true, "page": "options", "section": code}));
            }
            // (Where it can be clicked: in view.)
            let row = Rect::from_min_max(pos2(full.min.x + 10.0, before), pos2(full.max.x - 10.0, before + CARD_ROW_H));
            if ui.is_rect_visible(row) {
                app.hit.add("optionsPage", n as u64, row.intersect(ui.clip_rect()));
            }
        }
    });
}

/// The heading at the top of File's column in the card look (File, or Options): the arrow back,
/// then its name, from the reading edge (the arrow pointing right in Hebrew).
fn back_heading(ui: &Ui, t: &Tokens, back: Rect, name: &str) {
    let arrow = if crate::rtl::is_rtl() { "next" } else { "previous" };
    let y = back.center().y;
    icons::paint(ui.painter(), Rect::from_center_size(pos2(crate::rtl::x_at(back, 16.0), y), vec2(17.0, 17.0)), arrow, t.icon, t.icon);
    ui.painter().text(pos2(crate::rtl::x_at(back, 34.0), y), crate::rtl::anchor(), name, semibold(15.0), t.text);
}

/// The page of File › Options in view in the card look: the one last chosen, General at first.
pub(crate) fn options_page(app: &MailApp) -> &'static str {
    OPTION_PAGES.iter().map(|(code, ..)| *code).find(|code| *code == app.ui.options_page).unwrap_or("general")
}

/// A row of File's column in the card look, `active` for the page in view; `menu` for one that
/// opens a column of its own (Options), which a chevron at its right end says. Whether it was
/// clicked.
fn card_row(ui: &mut Ui, t: &Tokens, icon: &str, label: &str, active: bool, menu: bool) -> egui::Response {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), CARD_ROW_H), Sense::hover());
    let r = row.shrink2(vec2(10.0, 0.0));
    let resp = ui.interact(r, ui.scope_id().with(("backstage_row", label)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, label));
    let radius = f32::from(t.control_radius);
    if active {
        ui.painter().rect_filled(r, radius, t.accent_soft);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, radius, if resp.is_pointer_button_down_on() { t.pressed } else { t.hover });
    }
    let ink = if active { t.accent_soft_text } else { t.text };
    // (From the reading edge: from the right in Hebrew.)
    let rtl = crate::rtl::is_rtl();
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(crate::rtl::x_at(r, 20.0), r.center().y), vec2(16.0, 16.0)),
        icon,
        if active { ink } else { t.icon },
        ink,
    );
    let font = if active { semibold(13.5) } else { regular(13.5) };
    let room = if menu { 26.0 } else { 0.0 };
    let at = pos2(crate::rtl::x_at(r, 38.0), r.center().y);
    crate::theme::paint_clipped_from(ui.painter(), at, r.width() - 44.0 - room, label, font, ink, rtl);
    if menu {
        let (x, chevron) = if rtl { (r.min.x + 16.0, "previous") } else { (r.max.x - 16.0, "next") };
        icons::paint(ui.painter(), Rect::from_center_size(pos2(x, r.center().y), vec2(14.0, 14.0)), chevron, t.text_dim, t.text_dim);
        if resp.hovered() {
            resp.clone().on_hover_text(tl!("Opens the pages of Options"));
        }
    }
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(r, radius, Stroke::new(2.0, t.focus_ring), egui::StrokeKind::Inside);
    }
    resp
}

fn heading(ui: &mut Ui, text: &str, t: &Tokens) {
    ui.label(egui::RichText::new(text).font(semibold(22.0)).color(t.text));
    ui.add_space(4.0);
}

fn section(ui: &mut Ui, text: &str, t: &Tokens) {
    ui.add_space(10.0);
    // (In the card look in the text's colour, a little larger, as the design heads its parts.)
    let (size, ink) = if t.cards { (15.0, t.text) } else { (14.0, t.accent_text) };
    ui.label(egui::RichText::new(text).font(semibold(size)).color(ink));
}

/// The widest File's pages and their tiles grow, as the design's column: up to it they take the
/// page's width, and a wider window leaves the rest empty at the right.
pub(crate) const PAGE_MAX_W: f32 = 760.0;

/// Where a tile's parts go: the room around its text, where the text starts (after the icon),
/// between its title and its explanation, and the least it is high.
struct TileMetrics {
    pad_x: f32,
    pad_y: f32,
    text_left: f32,
    gap: f32,
    min_h: f32,
}

/// The card look's tiles, as the design has them: its icon in a square of 40 on the accent's wash.
const TILE_CARDS: TileMetrics = TileMetrics { pad_x: 18.0, pad_y: 16.0, text_left: 74.0, gap: 3.0, min_h: 72.0 };

/// A tile's detail: wraps (two lines at most) rather than eliding; in Hebrew every row is aligned
/// to the right, so the shorter one reaches the right edge too.
pub(crate) fn detail_job(detail: &str, width: f32, t: &Tokens, rtl: bool) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::single_section(
        detail.to_string(),
        egui::text::TextFormat { font_id: regular(11.5), color: t.text_dim, ..Default::default() },
    );
    job.wrap = egui::text::TextWrapping { max_width: (width - 64.0).max(8.0), max_rows: 2, break_anywhere: true, overflow_character: Some('…') };
    if rtl {
        job.halign = egui::Align::RIGHT;
    }
    job
}

/// A card tile's explanation laid out to `width`, on as many lines as it needs, aligned as
/// [`detail_job`]'s.
fn card_detail_job(detail: &str, width: f32, t: &Tokens, rtl: bool) -> egui::text::LayoutJob {
    const SIZE: f32 = 13.0;
    let format = egui::text::TextFormat { font_id: regular(SIZE), color: t.text_dim, line_height: Some(SIZE * 1.45), ..Default::default() };
    let mut job = egui::text::LayoutJob::single_section(detail.to_string(), format);
    job.wrap = egui::text::TextWrapping { max_width: width.max(8.0), max_rows: usize::MAX, break_anywhere: false, overflow_character: Some('…') };
    if rtl {
        job.halign = egui::Align::RIGHT;
    }
    job
}

/// A card tile's title and its explanation laid out to `width`: the title on one line (cut with an
/// ellipsis), the explanation on as many as it needs. In Hebrew both end at the right.
fn tile_text(ui: &Ui, t: &Tokens, title: &str, detail: &str, width: f32) -> (Arc<egui::Galley>, Arc<egui::Galley>) {
    let rtl = crate::rtl::is_rtl();
    let mut job = egui::text::LayoutJob::single_section(
        title.to_string(),
        egui::text::TextFormat { font_id: semibold(14.5), color: t.text, ..Default::default() },
    );
    job.wrap = egui::text::TextWrapping { max_width: width.max(8.0), max_rows: 1, break_anywhere: false, overflow_character: Some('…') };
    if rtl {
        job.halign = egui::Align::RIGHT;
    }
    (ui.painter().layout_job(job), ui.painter().layout_job(card_detail_job(detail, width, t, rtl)))
}

/// The card look's tile background and its icon on the accent's wash, centred down its left.
fn paint_card_tile(ui: &Ui, t: &Tokens, r: Rect, (fill, edge): (egui::Color32, egui::Color32), icon: &str) {
    ui.painter().rect(r, f32::from(crate::theme::CARD_RADIUS), fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    let square = Rect::from_center_size(pos2(crate::rtl::x_at(r, TILE_CARDS.pad_x + 20.0), r.center().y), vec2(40.0, 40.0));
    ui.painter().rect_filled(square, f32::from(t.control_radius) + 2.0, t.accent_soft);
    icons::paint(ui.painter(), Rect::from_center_size(square.center(), vec2(20.0, 20.0)), icon, t.accent_soft_text, t.accent_soft_text);
}

/// A wide button with an icon, a title and an explanation; `true` when clicked. In the card look it
/// is as wide as the page up to [`PAGE_MAX_W`], and as high as its explanation needs, wrapped to
/// that width.
fn tile(ui: &mut Ui, icon: &str, title: &str, detail: &str, t: &Tokens) -> bool {
    if !t.cards {
        return classic_tile(ui, icon, title, detail, t);
    }
    card_tile(ui, icon, title, detail, t, false).clicked()
}

/// The card look's [`tile`]; `flagged`: on the ground of what wants the owner's eye, with an orange
/// edge (automatic replies going out).
pub(crate) fn card_tile(ui: &mut Ui, icon: &str, title: &str, detail: &str, t: &Tokens, flagged: bool) -> egui::Response {
    let width = ui.available_width().min(PAGE_MAX_W);
    let m = &TILE_CARDS;
    let (title_g, detail_g) = tile_text(ui, t, title, detail, width - m.text_left - m.pad_x);
    let text_h = title_g.size().y + m.gap + detail_g.size().y;
    let (r, resp) = ui.allocate_exact_size(vec2(width, (text_h + 2.0 * m.pad_y).max(m.min_h)), Sense::click());
    let colours = match (flagged, resp.hovered()) {
        (true, _) => (t.flagged_row, t.orange),
        (false, true) => (t.hover_subtle, t.border),
        (false, false) => (t.surface, t.border),
    };
    paint_card_tile(ui, t, r, colours, icon);
    // The text is centred down the tile, as its icon is. (A right-aligned galley's rows end at
    // its origin: in Hebrew every row meets the text's right edge.)
    let top = r.center().y - text_h / 2.0;
    let below = top + title_g.size().y + m.gap;
    let text_x = crate::rtl::x_at(r, m.text_left);
    ui.painter().galley(pos2(text_x, top), title_g, t.text);
    ui.painter().galley(pos2(text_x, below), detail_g, t.text_dim);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    resp
}

/// [`tile`] outside the card look: with a line of explanation, two at most.
fn classic_tile(ui: &mut Ui, icon: &str, title: &str, detail: &str, t: &Tokens) -> bool {
    let width = ui.available_width().min(560.0);
    let job = detail_job(detail, width, t, crate::rtl::is_rtl());
    let galley = ui.painter().layout_job(job);
    let (r, resp) = ui.allocate_exact_size(vec2(width, 52.0f32.max(30.0 + galley.size().y)), Sense::click());
    ui.painter().rect(r, 6.0, if resp.hovered() { t.hover } else { t.panel }, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    icons::paint(ui.painter(), Rect::from_center_size(pos2(crate::rtl::x_at(r, 26.0), r.center().y), vec2(24.0, 24.0)), icon, t.icon, t.accent);
    ui.painter().text(pos2(crate::rtl::x_at(r, 52.0), r.min.y + 18.0), crate::rtl::anchor(), title, semibold(13.0), t.text);
    // A right-aligned galley's rows end at its origin, so every row meets the right edge.
    let detail_x = crate::rtl::x_at(r, 52.0);
    ui.painter().galley(pos2(detail_x, r.min.y + 29.0), galley, t.text_dim);
    resp.clicked()
}

/// The height of a card tile's buttons ([`action_tile`]), and the room between two of them.
const TILE_BUTTON_H: f32 = 32.0;
const TILE_BUTTON_GAP: f32 = 8.0;

/// The least room a card tile's text keeps beside its buttons: in a narrower page they go under it.
const TILE_TEXT_MIN: f32 = 220.0;

/// The least a card tile's button may take beside its text before its label is cut.
const TILE_BUTTON_CAP: f32 = 140.0;

/// How wide a card tile's button is with `label`: as its label needs, up to `cap`, past which the
/// label is cut with an ellipsis (and named whole in its tip).
fn tile_button_w(ui: &Ui, label: &str, cap: f32) -> f32 {
    let text = ui.painter().layout_no_wrap(label.to_string(), crate::theme::medium(13.0), egui::Color32::WHITE).size().x;
    (text + 24.0).min(cap.max(48.0))
}

/// A card tile's outlined button at `r`, its label cut to fit and then named whole in its tip.
fn tile_button(ui: &mut Ui, t: &Tokens, r: Rect, id: egui::Id, label: &str, tip: &str) -> egui::Response {
    let resp = ui.interact(r, id, Sense::click());
    crate::widgets::paint_outline(ui, t, r, &resp, true);
    let mut job = egui::text::LayoutJob::single_section(
        label.to_string(),
        egui::text::TextFormat { font_id: crate::theme::medium(13.0), color: t.text, ..Default::default() },
    );
    job.wrap =
        egui::text::TextWrapping { max_width: (r.width() - 24.0).max(8.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let galley = ui.painter().layout_job(job);
    let cut = galley.elided;
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, t.text);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp.on_hover_text(if cut { format!("{label}: {tip}") } else { tip.to_owned() })
}

/// A tile of File › Info in the card look, as the design has them: its icon on the accent's wash,
/// a title, what it is about, whatever `extra` adds under them (a control of its own), and its
/// `actions` (a label and a tip each) as outlined buttons at its right, or under the text when the
/// page is too narrow for them beside it. It is as wide as the page up to [`PAGE_MAX_W`] and as
/// high as what is in it. Which of the actions was clicked.
fn action_tile(
    ui: &mut Ui,
    t: &Tokens,
    icon: &str,
    title: &str,
    detail: &str,
    actions: &[(&str, &str)],
    extra: impl FnOnce(&mut Ui),
) -> Option<usize> {
    let m = &TILE_CARDS;
    let width = ui.available_width().min(PAGE_MAX_W);
    let origin = ui.cursor().min;
    // Hebrew: the icon at the right end, the text beside it, the buttons at the left.
    let rtl = crate::rtl::is_rtl();
    // Beside the text a button takes a fifth of the tile at most (140 pt at least); under it, the
    // text's width.
    let measure = |cap: f32| -> Vec<f32> { actions.iter().map(|(label, _)| tile_button_w(ui, label, cap)).collect() };
    let mut widths = measure((width * CARD_BUTTON_SHARE).max(TILE_BUTTON_CAP));
    let buttons_w = widths.iter().sum::<f32>() + TILE_BUTTON_GAP * widths.len().saturating_sub(1) as f32;
    // (Some room for the text even in a window too small for the tile.)
    let room = (width - m.text_left - m.pad_x).max(1.0);
    let beside = !actions.is_empty() && room - buttons_w - 16.0 >= TILE_TEXT_MIN;
    let text_w = if beside { room - buttons_w - 16.0 } else { room };
    if !beside {
        widths = measure(room);
    }
    // The tile goes under what is laid out on it, whose height is known only afterwards.
    let background = ui.painter().add(egui::Shape::Noop);
    let (title_g, detail_g) = tile_text(ui, t, title, detail, text_w);
    let text_x = if rtl { origin.x + width - m.text_left - text_w } else { origin.x + m.text_left };
    let text = Rect::from_min_size(pos2(text_x, origin.y + m.pad_y), vec2(text_w, f32::INFINITY));
    let mut column = ui.new_child(egui::UiBuilder::new().max_rect(text).layout(crate::rtl::column_layout()));
    let (words, _) = column.allocate_exact_size(vec2(text_w, title_g.size().y + m.gap + detail_g.size().y), Sense::hover());
    let below = words.min.y + title_g.size().y + m.gap;
    // (A right-aligned galley's rows end at its origin.)
    let words_x = if rtl { words.max.x } else { words.min.x };
    column.painter().galley(pos2(words_x, words.min.y), title_g, t.text);
    column.painter().galley(pos2(words_x, below), detail_g, t.text_dim);
    extra(&mut column);
    let mut clicked = None;
    let mut place = |ui: &mut Ui, r: Rect, n: usize| {
        let (label, tip) = actions[n];
        if tile_button(ui, t, r, ui.scope_id().with(("tileAction", title, n)), label, tip).clicked() {
            clicked = Some(n);
        }
    };
    if !beside && !actions.is_empty() {
        column.add_space(6.0);
        crate::rtl::line_wrapped(&mut column, |ui| {
            for (n, w) in widths.iter().enumerate() {
                let (r, _) = ui.allocate_exact_size(vec2(*w, TILE_BUTTON_H), Sense::hover());
                place(ui, r, n);
            }
        });
    }
    let used = column.min_rect().height();
    let r = Rect::from_min_size(origin, vec2(width, (used + 2.0 * m.pad_y).max(m.min_h)));
    ui.allocate_rect(r, Sense::hover());
    let shape =
        egui::epaint::RectShape::new(r, f32::from(crate::theme::CARD_RADIUS), t.surface, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    ui.painter().set(background, shape);
    let square = Rect::from_center_size(pos2(crate::rtl::x_at(r, m.pad_x + 20.0), r.center().y), vec2(40.0, 40.0));
    ui.painter().rect_filled(square, f32::from(t.control_radius) + 2.0, t.accent_soft);
    icons::paint(ui.painter(), Rect::from_center_size(square.center(), vec2(20.0, 20.0)), icon, t.accent_soft_text, t.accent_soft_text);
    if beside {
        // At the tile's far end from its icon, centred down the tile.
        let mut x = if rtl { r.min.x + m.pad_x } else { r.max.x - m.pad_x - buttons_w };
        for (n, w) in widths.iter().enumerate() {
            place(ui, Rect::from_min_size(pos2(x, r.center().y - TILE_BUTTON_H / 2.0), vec2(*w, TILE_BUTTON_H)), n);
            x += w + TILE_BUTTON_GAP;
        }
    }
    clicked
}

/// The line under an account's name on its card in File › Info: what kind of account it is, and
/// for one on a mail server, its servers.
pub(crate) fn account_detail(app: &MailApp, a: &mailcraft_model::Account) -> String {
    if a.goa.is_some() {
        return tl!("Managed by GNOME Online Accounts · IMAP and SMTP").to_string();
    }
    let server = |s: &Option<mailcraft_model::Server>| {
        s.as_ref().map(|s| {
            if s.security == Security::None { crate::i18n::fmt(tl!("{host} (not encrypted)"), &[("host", &s.host)]) } else { s.host.clone() }
        })
    };
    match a.kind {
        AccountKind::Microsoft if a.is_shared() && app.shared_refused.contains_key(&a.id) => {
            tl!("Shared mailbox · No access: Microsoft won't open it for you. Send/Receive tries again").to_string()
        }
        AccountKind::Microsoft if a.is_shared() => match app.session.mailbox.owner_of(a.id) {
            Some(owner) => crate::i18n::fmt(tl!("Shared mailbox · opened with {owner}'s sign-in"), &[("owner", &owner.email)]),
            None => tl!("Shared mailbox · the account it was opened through is gone: remove it").to_string(),
        },
        AccountKind::Local => tl!("On this device only: no mail server").to_string(),
        AccountKind::Microsoft => tl!("Signs in with Microsoft · folders kept in step through Microsoft Graph (testing)").to_string(),
        // A JMAP account names its server.
        AccountKind::Jmap => jmap_line(a),
        // An Exchange server account names its server, and says why it isn't kept in step.
        AccountKind::Exchange => ews_line(app, a),
        // A Zimbra account names its server, and says why it isn't kept in step.
        AccountKind::Zimbra => zimbra_line(app, a),
        // Kept as its file has it: this version neither sends nor receives with it.
        AccountKind::Unknown => tl!("Added by a newer version of MailCraft: send and receive with it there").to_string(),
        AccountKind::Imap => {
            let servers = format!(
                "{} · {}",
                server(&a.incoming).map_or(tl!("no incoming server").to_string(), |h| format!("IMAP {h}")),
                server(&a.outgoing).map_or(tl!("no outgoing server").to_string(), |h| format!("SMTP {h}"))
            );
            // How the owner signs in, when it isn't with a password.
            match &a.oauth {
                // (An own identity provider is said in the reader's language, #1844 review.)
                Some(o) if o.provider == mailcraft_model::OAuthProvider::Custom => {
                    format!("{} · {servers}", tl!("Signs in with your identity provider"))
                }
                Some(o) => format!("{} · {servers}", crate::i18n::fmt(tl!("Signs in with {provider}"), &[("provider", o.provider.label())])),
                None => servers,
            }
        }
    }
}

/// A JMAP account's line about its server (also on its settings page): the name of the host alone,
/// as the whole address may carry the account's own.
pub(crate) fn jmap_line(a: &mailcraft_model::Account) -> String {
    match a.jmap.as_ref().and_then(mailcraft_model::JmapServer::host) {
        Some(host) => crate::i18n::fmt(tl!("JMAP {host}"), &[("host", host)]),
        None => tl!("JMAP · no usable server address").to_string(),
    }
}

/// A Zimbra account's line: the name of its server alone, and why it isn't kept in step, which is
/// the switch while Zimbra accounts are being tested, and then that the part that does it is not
/// built.
pub(crate) fn zimbra_line(app: &MailApp, a: &mailcraft_model::Account) -> String {
    let host = a.zimbra.as_ref().and_then(mailcraft_model::ZimbraServer::host);
    let Some(host) = host else { return tl!("Zimbra · no usable server address").to_string() };
    if app.session.zimbra {
        crate::i18n::fmt(tl!("Zimbra {host} · not kept in step yet: this part is not built"), &[("host", host)])
    } else {
        crate::i18n::fmt(
            tl!("Zimbra {host} · not kept in step: Zimbra accounts are switched off (start MailCraft with MAILCRAFT_ZIMBRA=1 to try them)"),
            &[("host", host)],
        )
    }
}

/// An Exchange server account's line (#252): the name of its server alone. Where it connects, as
/// whom and the certificate it trusts are under its card ([`crate::ews_setup::info_rows`]).
pub(crate) fn ews_line(app: &MailApp, a: &mailcraft_model::Account) -> String {
    let host = a.ews.as_ref().and_then(mailcraft_model::EwsServer::host);
    let Some(host) = host else { return tl!("Exchange server · no usable server address").to_string() };
    let mut line = crate::i18n::fmt(tl!("Exchange server {host}"), &[("host", host)]);
    // A certificate the system doesn't trust, which only the owner can decide about.
    if app.ews_certificate.contains_key(&a.id) {
        line = crate::i18n::fmt(tl!("{line} · the server's certificate needs your say"), &[("line", &line)]);
    }
    // The folders the last run couldn't read, as the owner knows them.
    match app.ews_unreadable.get(&a.id).filter(|folders| !folders.is_empty()) {
        Some(folders) => {
            crate::i18n::fmt(tl!("{line} · couldn't be read in the last run: {folders}"), &[("line", &line), ("folders", &folders.join(", "))])
        }
        None => line,
    }
}

/// A button on an account's card: 74 wide at least, wider when its label (in any language) needs
/// it, and at most `cap`, past which the label is cut with an ellipsis (whole on hover). The cap
/// wins over the 74 when a card is too narrow for both buttons at 74.
pub(crate) fn card_button_w(ui: &Ui, label: &str, cap: f32) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text = ui.painter().layout_no_wrap(label.to_string(), font, egui::Color32::WHITE).size().x;
    let cap = cap.max(0.0);
    (text + 2.0 * ui.spacing().button_padding.x + 4.0).clamp(74.0_f32.min(cap), cap)
}

/// Each card button's cap: a fifth of the card, so the two keep at most two fifths, as the search
/// box's scope button does.
const CARD_BUTTON_SHARE: f32 = 0.2;

/// The account File › Info shows in the card look, which shows one at a time: the one chosen
/// ([`crate::UiState::info_account`]) while it is there, else the first.
pub(crate) fn info_account(app: &MailApp) -> Option<mailcraft_model::Id> {
    let accounts = app.session.mailbox.accounts_in_order();
    app.ui
        .info_account
        .filter(|id| app.ui.info_opening == app.session.openings() && accounts.iter().any(|a| a.id == *id))
        .or_else(|| accounts.first().map(|a| a.id))
}

/// The name an account goes by on File › Info: its address, or what a mailbox without one is.
fn account_title(a: &mailcraft_model::Account) -> String {
    if a.email.is_empty() { tl!("Local mailbox").to_string() } else { a.address().full() }
}

/// The height of the card look's choice of account on File › Info.
const CHOICE_H: f32 = 52.0;

/// The card look's choice of the account File › Info is about (a menu of them all when there is
/// more than one, each shared mailbox a little in under the account it is opened through).
fn account_choice(app: &mut MailApp, ui: &mut Ui, t: &Tokens, current: &mailcraft_model::Account, accounts: &[mailcraft_model::Account]) {
    let width = ui.available_width().min(PAGE_MAX_W);
    let (choice, _) = ui.allocate_exact_size(vec2(width, CHOICE_H), Sense::hover());
    let more = accounts.len() > 1;
    let title = account_title(current);
    let resp = ui.interact(choice, ui.scope_id().with("infoAccount"), if more { Sense::click() } else { Sense::hover() });
    app.hit.add("infoAccount", current.id, choice);
    let fill = if more && resp.hovered() { t.hover_subtle } else { t.surface };
    ui.painter().rect(choice, f32::from(crate::theme::CARD_RADIUS), fill, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    let mid = choice.center().y;
    // (From the reading edge: from the right in Hebrew.)
    let (rtl, x_at) = (crate::rtl::is_rtl(), |inset: f32| crate::rtl::x_at(choice, inset));
    crate::widgets::avatar(ui, pos2(x_at(30.0), mid), 16.0, &current.address());
    let text_w = (choice.width() - if more { 40.0 } else { 14.0 } - 58.0).max(0.0);
    crate::theme::paint_clipped_from(ui.painter(), pos2(x_at(58.0), mid - 9.0), text_w, &title, semibold(14.0), t.text, rtl);
    let detail = account_detail(app, current);
    crate::theme::paint_clipped_from(ui.painter(), pos2(x_at(58.0), mid + 10.0), text_w, &detail, regular(12.0), t.text_dim, rtl);
    if more {
        crate::nav::chevron(ui.painter(), pos2(x_at(choice.width() - 22.0), mid), 4.5, true, t.text_dim);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &title));
        let resp = resp.on_hover_text(tl!("Choose the account this page is about"));
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_min_width(choice.width().min(420.0));
            for a in accounts {
                ui.horizontal(|ui| {
                    if a.is_shared() {
                        ui.add_space(16.0);
                    }
                    if ui.selectable_label(a.id == current.id, account_title(a)).clicked() {
                        let _ = app.run("ui.backstage", json!({"value": true, "page": "info", "account": a.id}));
                    }
                });
            }
        });
    }
}

/// The heading of the card look's File › Info, with Add account at the end of its line: it is about
/// none of the accounts, so it isn't beside the choice of one.
fn info_heading(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    const ADD_H: f32 = 30.0;
    let label = tl!("Add account");
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width().min(PAGE_MAX_W), ADD_H), Sense::hover());
    let add_w = crate::widgets::primary_icon_button_width(ui, label).min(row.width());
    let (text, add) = if crate::rtl::is_rtl() {
        let (add, rest) = row.split_left_right_at_x(row.min.x + add_w);
        (rest.with_min_x((rest.min.x + 10.0).min(rest.max.x)), add)
    } else {
        let (rest, add) = row.split_left_right_at_x(row.max.x - add_w);
        (rest.with_max_x((rest.max.x - 10.0).max(rest.min.x)), add)
    };
    let title = egui::RichText::new(tl!("Account information")).font(semibold(22.0)).color(t.text);
    let layout =
        if crate::rtl::is_rtl() { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
    ui.new_child(egui::UiBuilder::new().max_rect(text).layout(layout)).add(egui::Label::new(title).truncate());
    let button = crate::widgets::primary_icon_button(&mut ui.new_child(egui::UiBuilder::new().max_rect(add)), "plus", label, ADD_H);
    let tip = tl!(
        "Type your e-mail address and MailCraft finds the rest: Microsoft 365, Outlook.com, Google and other providers, or a mailbox on this device only"
    );
    if button.on_hover_text(tip).clicked() {
        let _ = app.run("ui.dialog", json!({"name": "account"}));
    }
    ui.add_space(4.0);
}

/// The card look's File › Info, as the design has it: one account at a time, chosen above, what it says about itself under that, then its tiles (its settings, the
/// mail kept on this device, shared mailboxes, rules, signatures and categories).
fn info_cards(app: &mut MailApp, ui: &mut Ui, t: &Tokens, accounts: &[mailcraft_model::Account]) {
    info_heading(app, ui, t);
    let Some(a) = info_account(app).and_then(|id| accounts.iter().find(|a| a.id == id)).cloned() else { return };
    account_choice(app, ui, t, &a, accounts);
    ui.add_space(4.0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        consent_link(app, ui, &a);
        account_lines(app, ui, t, &a, 4.0);
    });
    ui.add_space(8.0);
    // (With the page's own spacing, the design's 14 between tiles.)
    let gap = 14.0 - ui.spacing().item_spacing.y;
    // Its settings, Set as default where another account is, and Remove. The only account can be removed too, leaving an empty mailbox
    // (#313); the empty mailbox's own placeholder can't. (A shared mailbox has both: its settings
    // are its name and colour, #1385.)
    let removable = a.is_shared() || app.session.mailbox.placeholder() != Some(a.id);
    let default = default_choice(app, &a) == Some(false);
    // (Each with the command it runs.)
    let offered = [
        (!a.email.is_empty(), "ui.dialog", tl!("Settings"), settings_tip(&a)),
        (default, "account.setDefault", tl!("Set as default"), default_tip()),
        (removable, if a.is_shared() { "account.removeSharedMailbox" } else { "account.remove" }, tl!("Remove"), remove_tip(&a)),
    ];
    let (commands, actions): (Vec<&str>, Vec<(&str, &str)>) =
        offered.into_iter().filter(|(shown, ..)| *shown).map(|(_, command, label, tip)| (command, (label, tip))).unzip();
    if !actions.is_empty() {
        let detail = if a.is_shared() {
            tl!("The name the folder pane shows for this shared mailbox, and its colour. Removing it closes it and the mail kept for it here.")
        } else if a.kind == AccountKind::Local {
            tl!("Its name and address. Removing it takes its mail off this computer.")
        } else if a.kind == AccountKind::Microsoft {
            tl!("Its name, its sign-in and the mail it keeps offline. Removing it takes its mail off this computer; nothing on the server changes.")
        } else {
            tl!("Its name, its servers and its sign-in. Removing it takes its mail off this computer; nothing on the server changes.")
        };
        let clicked = action_tile(ui, t, "settings", tl!("Account Settings"), detail, &actions, |_| {});
        if let Some(command) = clicked.and_then(|n| commands.get(n)) {
            // (`name` is the dialog's, which only Settings opens.)
            let params = if *command == "ui.dialog" { json!({"name": "account", "id": a.id}) } else { json!({"id": a.id}) };
            let _ = app.run(command, params);
        }
        ui.add_space(gap);
    }
    // Which messages are kept whole on this computer (R3.2) and how far back (#143); a shared
    // mailbox keeps as much as its owner's account (#70). An IMAP account keeps a window too
    // (#653): its messages come whole from its server when they are opened.
    if a.kind.keeps_offline_window() && !a.is_shared() {
        let detail = tl!("Older mail keeps its headers and a preview, and downloads when you open it. It stays on the server.");
        action_tile(ui, t, "archive", tl!("Mail on This Computer"), detail, &[], |ui| keep_offline_rows(app, ui, &a, 0.0));
        ui.add_space(gap);
    }
    // A mailbox of the organisation that the owner was given Full Access to (#70).
    if crate::shared_mailboxes::can_open_shared(&a) {
        let detail = tl!("Open a mailbox of your organisation that you were given Full Access to, such as a team's, under this account");
        let open = [(tl!("Add Shared Mailbox…"), tl!("Open a shared mailbox under this account"))];
        if action_tile(ui, t, "people", tl!("Shared Mailboxes"), detail, &open, |_| {}).is_some() {
            let _ = app.run("ui.dialog", json!({"name": "sharedMailbox", "account": a.id}));
        }
        ui.add_space(gap);
    }
    let rules = [(tl!("Manage Rules"), tl!("What happens to mail as it arrives"))];
    if action_tile(ui, t, "rules", tl!("Rules"), tl!("Sort, flag or move mail as it arrives, or answer it"), &rules, |_| {}).is_some() {
        let _ = app.run("ui.dialog", json!({"name": "rules"}));
    }
    ui.add_space(gap);
    let signatures = [(tl!("Signatures"), tl!("Make and change your signatures"))];
    let detail = tl!("Your name and details under the mail you write: one for new mail and one for replies and forwards");
    if action_tile(ui, t, "signature", tl!("Signatures"), detail, &signatures, |_| {}).is_some() {
        let _ = app.run("ui.backstage", json!({"value": true, "page": "signatures"}));
    }
    ui.add_space(gap);
    let categories = [(tl!("Categories"), tl!("Names and colours for sorting mail, events, people and tasks"))];
    if action_tile(ui, t, "categorize", tl!("Categories"), tl!("Names and colours for sorting mail, events, people and tasks"), &categories, |_| {})
        .is_some()
    {
        let _ = app.run("ui.dialog", json!({"name": "categories"}));
    }
    crate::auto_replies::info_tiles(app, ui, t, Some(a.id));
}

/// The tip of an account's Settings: what can be changed for this kind of account.
fn settings_tip(a: &mailcraft_model::Account) -> &'static str {
    if a.is_shared() {
        // (Its sign-in is its owner's, #70: only its name and colour are its own, #1385.)
        tl!("Change the name the folder pane shows for this shared mailbox, and its colour")
    } else if a.kind == AccountKind::Microsoft {
        // (An account kept in step through Graph has no servers to change, #312.)
        tl!("Change this account's name, sign-in and mail to keep offline")
    } else {
        tl!("Change this account's name, servers and sign-in")
    }
}

/// The tip of an account's Remove.
fn remove_tip(a: &mailcraft_model::Account) -> &'static str {
    if a.is_shared() {
        tl!("Close this shared mailbox and remove the mail kept for it here. Nothing on the server changes.")
    } else {
        tl!("Remove this account and the mail kept for it here")
    }
}

/// Sending, calendar and contacts through Microsoft wait for the owner's say-so: the link that
/// asks for it.
fn consent_link(app: &mut MailApp, ui: &mut Ui, a: &mailcraft_model::Account) {
    if !app.graph_consent_needed(a.id) {
        return;
    }
    // An account kept in step through Graph gets its mail that way too: without it, none.
    let link = if a.kind == AccountKind::Microsoft {
        crate::widgets::action_link(ui, tl!("Connect to Microsoft (mail, calendar and contacts)")).on_hover_text(tl!(
            "Sign in once more to let MailCraft read and change your mail, send, and show your calendar and contacts through Microsoft."
        ))
    } else {
        crate::widgets::action_link(ui, tl!("Connect calendar and contacts")).on_hover_text(tl!(
            "Sign in once more to let MailCraft send through Microsoft and show your calendar and contacts. Mail works without it."
        ))
    };
    if link.clicked() {
        let _ = app.run("ui.connectMicrosoft", json!({"account": a.id}));
    }
}

/// How much of an account's mail is downloaded whole and how far back it is kept (R3.2, #143),
/// `indent` in. (Only how far back for an IMAP account, #653: its mail isn't fetched whole in the
/// background.)
fn keep_offline_rows(app: &mut MailApp, ui: &mut Ui, a: &mailcraft_model::Account, indent: f32) {
    if a.kind.has_offline_window() {
        download_in_full(app, ui, a, indent);
    }
    crate::rtl::line(ui, |ui| {
        ui.add_space(indent);
        ui.label(tl!("Mail to keep offline:"));
        crate::keep_offline::slider(app, ui, a.id, a.keep_offline);
    });
}

fn info(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    // (Each shared mailbox right under the account it is opened through, a little in: #70.)
    let accounts: Vec<mailcraft_model::Account> = app.session.mailbox.accounts_in_order().into_iter().cloned().collect();
    if t.cards {
        info_cards(app, ui, t, &accounts);
    } else {
        info_accounts(app, ui, t, &accounts);
    }
    if app.services.gnome_discovery().is_some()
        && tile(ui, "account", tl!("Import accounts from GNOME…"), tl!("Link an existing GNOME mail account or set it up separately"), t)
    {
        let _ = app.run("ui.dialog", json!({"name": "gnomeAccounts"}));
    }
    if !t.cards {
        crate::auto_replies::info_tiles(app, ui, t, None);
    }
    info_rest(app, ui, t, &accounts);
}

/// File › Info outside the card look: every account on a card of its own, with what it says about itself
/// and its controls under it, then Add Account.
fn info_accounts(app: &mut MailApp, ui: &mut Ui, t: &Tokens, accounts: &[mailcraft_model::Account]) {
    heading(ui, tl!("Info"), t);
    section(ui, tl!("Accounts"), t);
    for a in accounts {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width().min(560.0), 58.0), Sense::hover());
        let r = if a.is_shared() { Rect::from_min_max(pos2(row.min.x + 24.0, row.min.y), row.max) } else { row };
        ui.painter().rect(r, 6.0, t.panel, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
        crate::widgets::avatar(ui, pos2(r.min.x + 30.0, r.center().y), 17.0, &a.address());
        let title = account_title(a);
        // The text runs up to the buttons at the right: Settings, and Remove. The only account can
        // be removed too, leaving an empty mailbox (#313); the empty mailbox's own placeholder
        // can't. (A shared mailbox has both: its settings are its name and colour, #1385.)
        let removable = a.is_shared() || app.session.mailbox.placeholder() != Some(a.id);
        let cap = r.width() * CARD_BUTTON_SHARE;
        let settings_w = card_button_w(ui, tl!("Settings"), cap);
        let remove_w = card_button_w(ui, tl!("Remove"), cap);
        // A label cut at the cap is named whole in the button's tooltip.
        let settings_cut = card_button_w(ui, tl!("Settings"), f32::INFINITY) > settings_w;
        let remove_cut = card_button_w(ui, tl!("Remove"), f32::INFINITY) > remove_w;
        let tip = |label: &str, cut: bool, tip: &str| if cut { format!("{label}: {tip}") } else { tip.to_owned() };
        let button_room = if a.email.is_empty() { 0.0 } else { settings_w + 8.0 } + if removable { remove_w + 8.0 } else { 0.0 };
        let text_w = (r.width() - 70.0 - button_room).max(0.0);
        crate::theme::paint_clipped(ui.painter(), pos2(r.min.x + 58.0, r.min.y + 20.0), text_w, &title, semibold(13.0), t.text);
        let detail = account_detail(app, a);
        crate::theme::paint_clipped(ui.painter(), pos2(r.min.x + 58.0, r.min.y + 39.0), text_w, &detail, regular(11.5), t.text_dim);
        consent_link(app, ui, a);
        // The buttons sit on the card: placed without moving the page's layout on (`ui.put` would
        // take it back up into the card, and what follows was drawn over it).
        let on_card = |ui: &mut Ui, right: f32, w: f32, button: egui::Button<'_>| {
            let br = Rect::from_min_size(pos2(r.max.x - right, r.center().y - 13.0), vec2(w, 26.0));
            ui.new_child(egui::UiBuilder::new().max_rect(br)).add_sized(br.size(), button)
        };
        // Right-aligned, 12 from the card's edge, 8 between them.
        let remove_at = remove_w + 12.0;
        let settings_at = settings_w + 12.0 + if removable { remove_w + 8.0 } else { 0.0 };
        let settings_tip = tip(tl!("Settings"), settings_cut, settings_tip(a));
        if !a.email.is_empty()
            && on_card(ui, settings_at, settings_w, egui::Button::new(tl!("Settings")).truncate()).on_hover_text(settings_tip).clicked()
        {
            let _ = app.run("ui.dialog", json!({"name": "account", "id": a.id}));
        }
        if a.is_shared() {
            if on_card(ui, remove_at, remove_w, egui::Button::new(tl!("Remove")).truncate())
                .on_hover_text(tip(tl!("Remove"), remove_cut, remove_tip(a)))
                .clicked()
            {
                let _ = app.run("account.removeSharedMailbox", json!({"id": a.id}));
            }
        } else if removable
            && on_card(ui, remove_at, remove_w, egui::Button::new(tl!("Remove")).truncate())
                .on_hover_text(tip(tl!("Remove"), remove_cut, remove_tip(a)))
                .clicked()
        {
            let _ = app.run("account.remove", json!({"id": a.id}));
        }
        account_lines(app, ui, t, a, 36.0);
        // Which messages are kept whole on this computer (R3.2); a shared mailbox keeps as much
        // as its owner's account (#70).
        if a.kind.has_offline_window() && !a.is_shared() {
            ui.add_space(4.0);
            keep_offline_rows(app, ui, a, 12.0);
            ui.add_space(8.0);
        }
        // An IMAP account keeps a window of its mail too (#653): its messages come whole from
        // its server when they are opened.
        if a.kind == AccountKind::Imap {
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.label(tl!("Mail to keep offline:"));
                crate::keep_offline::slider(app, ui, a.id, a.keep_offline);
            });
            ui.add_space(8.0);
        }
        // A mailbox of the organisation that the owner was given Full Access to (#70).
        // (Not for a personal Microsoft account, which has none.)
        if crate::shared_mailboxes::can_open_shared(a) {
            crate::rtl::line(ui, |ui| {
                ui.add_space(12.0);
                let link = ui.link(tl!("Add Shared Mailbox…")).on_hover_text(tl!(
                    "Open a mailbox of your organisation that you were given Full Access to, such as a team's, under this account"
                ));
                if link.clicked() {
                    let _ = app.run("ui.dialog", json!({"name": "sharedMailbox", "account": a.id}));
                }
            });
            ui.add_space(4.0);
        }
    }
    if tile(
        ui,
        "account",
        tl!("Add Account"),
        tl!(
            "Type your e-mail address and MailCraft finds the rest: Microsoft 365, Outlook.com, Google and other providers, or a mailbox on this device only"
        ),
        t,
    ) {
        let _ = app.run("ui.dialog", json!({"name": "account"}));
    }
}

/// Whether new mail is written from the account (#775): yes, no but it can be, or `None` where there
/// is nothing to choose (one account of the owner's alone, or one that can't be the default).
fn default_choice(app: &MailApp, a: &mailcraft_model::Account) -> Option<bool> {
    let mb = &app.session.mailbox;
    if mb.accounts_in_order().iter().filter(|o| !o.is_shared()).count() < 2 {
        return None;
    }
    if mb.default_account().is_some_and(|d| d.id == a.id) { Some(true) } else { mb.default_refusal(a).is_none().then_some(false) }
}

/// The tip of Set as default.
fn default_tip() -> &'static str {
    tl!("Write new mail from this account when no other account is in view")
}

/// What an account says about itself on File › Info, under its card (or the card look's choice of
/// it), `indent` in: a shared mailbox's calendars, an Exchange account's server and certificate,
/// calendar and contact servers, keeping things in step with Outlook, to-dos kept only here,
/// automatic replies, and messages left out, each with what the owner can do about it.
fn account_lines(app: &mut MailApp, ui: &mut Ui, t: &Tokens, a: &mailcraft_model::Account, indent: f32) {
    // Which account new mail is written from, and the way to choose another (#775): with two
    // accounts of the owner's at least, on each that can be the default.
    // (The card look has that way among the account's buttons, on its Account Settings tile.)
    if let Some(is_default) = default_choice(app, a).filter(|is_default| *is_default || !t.cards) {
        crate::rtl::line(ui, |ui| {
            ui.add_space(indent);
            if is_default {
                ui.label(egui::RichText::new(tl!("Default account")).font(regular(11.5)).color(t.text_dim))
                    .on_hover_text(tl!("New mail is written from this account when no other account is in view"));
            } else if ui.link(tl!("Set as default")).on_hover_text(default_tip()).clicked() {
                let _ = app.run("account.setDefault", json!({"id": a.id}));
            }
        });
        ui.add_space(4.0);
    }
    // How much of its room on the server is left, where the server says it (#2089).
    if let Some(quota) = a.quota.filter(|quota| quota.limit > 0) {
        let size = |bytes| mailcraft_model::size_label_in(crate::i18n::current(), bytes);
        let left = crate::i18n::fmt(
            tl!("{free} free of {limit} on the server"),
            &[("free", &size(quota.limit.saturating_sub(quota.used))), ("limit", &size(quota.limit))],
        );
        let share = (quota.used as f64 / quota.limit as f64).clamp(0.0, 1.0) as f32;
        let full = quota.nearly_full();
        let row = crate::rtl::line(ui, |ui| {
            ui.add_space(indent);
            // (Drawn here: a `ProgressBar`'s empty part can't be told from the page.)
            let (bar, _) = ui.allocate_exact_size(vec2(140.0, 6.0), Sense::hover());
            let mut taken = bar;
            if crate::rtl::is_rtl() {
                taken.min.x = bar.max.x - bar.width() * share;
            } else {
                taken.max.x = bar.min.x + bar.width() * share;
            }
            ui.painter().rect_filled(bar, 3.0, t.border);
            ui.painter().rect_filled(taken, 3.0, if full { t.orange } else { t.accent });
            ui.label(egui::RichText::new(left).font(regular(11.5)).color(if full { t.orange } else { t.text_dim }));
        });
        app.hit.add("accountQuota", a.id, row.response.rect);
        ui.add_space(4.0);
    }
    // Whether the owner's permission for a shared mailbox's calendars was given (#70); Ask
    // again is on the line of the account it is opened through.
    if a.is_shared()
        && let Some(line) = app.shared_calendar_line(a.id)
    {
        crate::rtl::line(ui, |ui| {
            ui.add_space(indent);
            ui.label(egui::RichText::new(line).font(regular(11.5)).color(t.text_dim));
        });
        ui.add_space(4.0);
    }
    // An Exchange server account: its server, user name, sign-in and certificate (#252).
    if a.kind == AccountKind::Exchange {
        crate::ews_setup::info_rows(app, ui, t, a);
    }
    // Its calendar servers want a password of their own that nothing here has (#209).
    crate::dav_password_ask::info_row(app, ui, t, a.id, indent);
    crate::dav_settings::info_row(app, ui, t, a, indent);
    // Where keeping the to-dos, the rules, the automatic replies and the categories in step
    // with Outlook stands, in one line, with a way to turn it on (#661); what each stands at
    // is its tip.
    if let Some((line, details, again)) = app.sync_line(a.id) {
        crate::rtl::line(ui, |ui| {
            ui.add_space(indent);
            ui.label(egui::RichText::new(line).font(regular(11.5)).color(t.text_dim)).on_hover_text(&details);
            let tip = app.sync_tip(a.id);
            if again && crate::widgets::action_link(ui, tl!("Ask again")).on_hover_text(tip).clicked() {
                app.ask_sync_again(a.id);
            }
        });
        ui.add_space(4.0);
    }
    // To-dos that exist only here, with the way to send them to To Do (#248).
    if app.tasks_line(a.id).is_some()
        && let Some((line, _)) = app.local_tasks_line().filter(|_| app.tasks_working_first() == Some(a.id))
    {
        crate::rtl::line(ui, |ui| {
            ui.add_space(indent);
            ui.label(egui::RichText::new(line).font(regular(11.5)).color(t.text_dim));
            let tip = tl!("Choose whether these tasks are sent to a Microsoft account's To Do. Nothing is sent unless you say so.");
            if ui.link(tl!("Send to To Do…")).on_hover_text(tip).clicked() {
                app.ui.backstage = false;
                app.offer_local_tasks();
            }
        });
        ui.add_space(4.0);
    }
    // Where the automatic replies stand, and whether MailCraft may change them, with a way
    // to sign in again or to ask for that permission again.
    if let Some((line, again)) = app.auto_replies_line(a.id) {
        crate::rtl::line(ui, |ui| {
            ui.add_space(indent);
            ui.label(egui::RichText::new(line).font(regular(11.5)).color(t.text_dim));
            match again {
                Some(crate::auto_replies::Again::SignIn) => {
                    let tip = tl!("Sign in again: Microsoft's page opens in your browser. Mail and your calendar work as they are meanwhile.");
                    if crate::widgets::action_link(ui, tl!("Sign In Again")).on_hover_text(tip).clicked() {
                        let _ = app.run("ui.automaticRepliesSignIn", json!({"account": a.id}));
                    }
                }
                None => {}
            }
        });
        ui.add_space(4.0);
    }
    // Messages that failed to download in several runs and were left out, with a way to try
    // them again (#1581).
    if let Some(line) = app.left_out_line(a.id) {
        crate::rtl::line(ui, |ui| {
            ui.add_space(indent);
            ui.label(egui::RichText::new(line).font(regular(11.5)).color(t.text_dim));
            let tip = tl!(
                "Ask for these messages again at the next Send / Receive. The mail on the server is untouched, and nothing is lost if they fail again."
            );
            if crate::widgets::action_link(ui, tl!("Try again")).on_hover_text(tip).clicked() {
                app.retry_left_out(a.id);
            }
        });
        ui.add_space(4.0);
    }
}

/// What follows the accounts on File › Info in either look: checking the calendar's connection,
/// the calendars subscribed to, the mailbox, the rules and categories (the other themes'; the card
/// look has them as tiles of the account) and the data kept here.
fn info_rest(app: &mut MailApp, ui: &mut Ui, t: &Tokens, accounts: &[mailcraft_model::Account]) {
    // The calendar of an account that signs in with Microsoft is kept on its server: the owner
    // can see for himself that what is changed here arrives there.
    let microsoft = |a: &&mailcraft_model::Account| a.oauth.as_ref().is_some_and(|o| o.provider == mailcraft_model::OAuthProvider::Microsoft);
    if app.services.check_calendar.is_some() && accounts.iter().any(|a| microsoft(&a)) {
        section(ui, tl!("Calendar"), t);
        let detail = if app.checking_calendar() {
            tl!("Checking: the report comes in a moment…")
        } else {
            tl!(
                "Makes one test appointment a year from today in your account's calendar, changes it and deletes it again, and shows what the server answered"
            )
        };
        if tile(ui, "calendar", tl!("Check Calendar Connection"), detail, t)
            && let Err(e) = app.run("ui.checkCalendar", json!({}))
        {
            app.status(e);
        }
    }
    subscribed_calendars(app, ui, t);
    section(ui, tl!("Mailbox"), t);
    if let Ok(v) = app.session.run("file.info", &json!({})) {
        let n = |k: &str| v.get(k).and_then(serde_json::Value::as_u64).unwrap_or(0);
        let line = format!(
            "{} · {} · {} · {} · {}",
            tln!(n("messages"), "{n} message", "{n} messages"),
            tln!(n("unread"), "{n} unread", "{n} unread"),
            tln!(n("contacts"), "{n} contact", "{n} contacts"),
            tln!(n("events"), "{n} event", "{n} events"),
            tln!(n("tasks"), "{n} task", "{n} tasks"),
        );
        ui.label(egui::RichText::new(line).color(t.text));
        // The browser's storage that won't take it says why, with what the owner can do.
        let unkept = crate::opening::stored_state(app).and_then(crate::opening::unkept_text);
        // (A look around, `?sample` or `?empty`, saves nothing: autosave is off.)
        let place = match (&app.session.path, app.services.persist.is_some() && app.autosave, unkept) {
            (Some(p), ..) => crate::i18n::fmt(tl!("Kept in {path}, saved as you go."), &[("path", &p.to_string_lossy())]),
            (None, true, Some(why)) => why,
            (None, true, None) => tl!("Kept in this browser's storage, saved as you go. Use Open & Export to keep a copy as a file.").to_string(),
            (None, false, _) => tl!("Not kept anywhere yet: use Open & Export › Save Mailbox As.").to_string(),
        };
        ui.label(egui::RichText::new(place).color(t.text_dim));
    }
    crate::mailbox_encryption::section(app, ui, t);
    if app.enabled("ui.downloadStoredMailbox")
        && tile(ui, "export", tl!("Download the Stored Mailbox"), tl!("What is kept in this browser now, as it is"), t)
        && let Err(e) = app.run("ui.downloadStoredMailbox", json!({}))
    {
        app.status(e);
    }
    if app.enabled("ui.replaceStoredMailbox")
        && tile(ui, "replace", tl!("Replace the Stored Mailbox"), tl!("Keep this window's mailbox in this browser in its place, from now on"), t)
        && let Err(e) = app.run("ui.replaceStoredMailbox", json!({}))
    {
        app.status(e);
    }
    if !t.cards {
        section(ui, tl!("Rules and Categories"), t);
        if tile(ui, "rules", tl!("Manage Rules"), tl!("What happens to mail as it arrives"), t) {
            let _ = app.run("ui.dialog", json!({"name": "rules"}));
        }
        if tile(ui, "categorize", tl!("Categories"), tl!("Names and colours for sorting mail, events, people and tasks"), t) {
            let _ = app.run("ui.dialog", json!({"name": "categories"}));
        }
    }
    // Everything MailCraft keeps here, gone (#177).
    crate::data_removal::section(app, ui, t);
}

/// The calendars subscribed to (#209): where each is read from, how it is doing, and what the
/// owner may do about it. The address itself is never shown: it may hold a secret.
fn subscribed_calendars(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let rows: Vec<(mailcraft_model::Id, String, mailcraft_model::subscription::Subscription)> = app
        .session
        .mailbox
        .calendars
        .iter()
        .filter_map(|c| c.subscription.clone().map(|sub| (c.id, c.name.clone(), sub)))
        .take(mailcraft_model::subscription::MAX_SUBSCRIBED)
        .collect();
    section(ui, tl!("Subscribed calendars"), t);
    if rows.is_empty() {
        ui.label(
            egui::RichText::new(tl!(
                "Calendars on the web (an .ics address) kept up to date here, read-only. Calendar › Open Calendar › From Internet… subscribes to one."
            ))
            .font(regular(11.5))
            .color(t.text_dim),
        );
    }
    let can_update = app.services.subscription.is_some();
    for (id, name, sub) in rows {
        crate::rtl::line(ui, |ui| {
            ui.label(egui::RichText::new(&name).font(semibold(13.0)).color(t.text));
            ui.label(egui::RichText::new(&sub.host).font(regular(11.5)).color(t.text_dim));
        });
        let needs_address = app.subscription_needs_address(id);
        let (line, bad) = if needs_address {
            (
                tl!("Its address wasn't kept (it may hold a secret): enter it again to update this calendar. What it held is shown meanwhile.")
                    .to_string(),
                true,
            )
        } else if let Some(failure) = sub.failed() {
            (crate::i18n::fmt(tl!("Couldn't update: {why}. What it held stays."), &[("why", &failure.message())]), true)
        } else if sub.checked <= 0 {
            (tl!("Not read yet.").to_string(), false)
        } else {
            let when = crate::dates::list_label(sub.checked, app.session.now(), app.session.offset_at(sub.checked), app.session.prefs.twelve_hour);
            let held = tln!(sub.events, "{n} event", "{n} events");
            (crate::i18n::fmt(tl!("Updated {when} · {held}"), &[("when", &when), ("held", &held)]), false)
        };
        ui.label(egui::RichText::new(line).font(regular(11.5)).color(if bad { t.red } else { t.text_dim }));
        if sub.capped {
            // (Said, not dropped silently: the limits are in the engine.)
            ui.label(
                egui::RichText::new(crate::i18n::fmt(
                    tl!("The file has more events than are kept ({one} a calendar, {all} in all): the rest are left out."),
                    &[
                        ("one", &mailcraft_model::subscription::MAX_EVENTS.to_string()),
                        ("all", &mailcraft_model::subscription::MAX_EVENTS_TOTAL.to_string()),
                    ],
                ))
                .font(regular(11.5))
                .color(t.red),
            );
        }
        crate::rtl::line(ui, |ui| {
            let mut chosen = sub.interval();
            egui::ComboBox::from_id_salt(("subscription-interval", id)).selected_text(crate::subscribed::interval_words(chosen)).show_ui(ui, |ui| {
                for minutes in crate::subscribed::INTERVALS {
                    ui.selectable_value(&mut chosen, minutes, crate::subscribed::interval_words(minutes));
                }
            });
            if chosen != sub.interval() {
                let _ = app.run("calendar.subscriptionSettings", json!({"id": id, "intervalMinutes": chosen}));
            }
            if can_update && !needs_address && crate::widgets::action_link(ui, tl!("Update Now")).clicked() {
                let _ = app.run("calendar.refreshSubscribed", json!({"id": id}));
            }
            if crate::widgets::action_link(ui, tl!("Unsubscribe")).clicked() {
                let _ = app.run("calendar.unsubscribe", json!({"id": id}));
            }
        });
        if needs_address {
            let mut again = app.subscribed.again.take().filter(|(calendar, ..)| *calendar == id).unwrap_or((id, String::new(), String::new()));
            let mut submit = false;
            crate::rtl::line(ui, |ui| {
                let field =
                    egui::TextEdit::singleline(&mut again.1).password(true).hint_text(tl!("The address of the calendar")).desired_width(280.0);
                crate::text_menu::field(ui.add(crate::widgets::beside_button(ui, field)));
                submit = crate::widgets::quiet_button(ui, tl!("Use This Address"), true).clicked();
            });
            if submit {
                match app.execute("calendar.subscriptionSettings", json!({"id": id, "address": again.1.trim()})) {
                    Ok(_) => again = (id, String::new(), String::new()),
                    Err(e) => again.2 = e,
                }
            }
            if !again.2.is_empty() {
                ui.label(egui::RichText::new(&again.2).font(regular(11.5)).color(t.red));
            }
            app.subscribed.again = Some(again);
        }
        ui.add_space(6.0);
    }
    if tile(
        ui,
        "calendar",
        tl!("Subscribe to Internet Calendar"),
        tl!("Keep a calendar from the web up to date here: its address ends in .ics or starts with webcal://"),
        t,
    ) {
        let _ = app.run("ui.dialog", json!({"name": "subscribe"}));
    }
}

/// "Download messages in full" for a Microsoft account: everything, or up to a size (larger ones
/// download when opened).
fn download_in_full(app: &mut MailApp, ui: &mut Ui, a: &mailcraft_model::Account, indent: f32) {
    use mailcraft_model::DownloadInFull;
    let choices = [
        (DownloadInFull::UpTo10Mb, "upTo10Mb", tl!("Up to 10 MB")),
        (DownloadInFull::UpTo25Mb, "upTo25Mb", tl!("Up to 25 MB")),
        (DownloadInFull::UpTo50Mb, "upTo50Mb", tl!("Up to 50 MB")),
        (DownloadInFull::Everything, "everything", tl!("Everything")),
    ];
    let now = choices.iter().find(|(c, _, _)| *c == a.download_in_full).map_or("", |(_, _, label)| *label);
    crate::rtl::line(ui, |ui| {
        ui.add_space(indent);
        ui.label(tl!("Download messages in full:"));
        egui::ComboBox::from_id_salt(("download-in-full", a.id))
            .selected_text(now)
            .show_ui(ui, |ui| {
                for (choice, code, label) in choices {
                    if ui.selectable_label(a.download_in_full == choice, label).clicked() && a.download_in_full != choice {
                        let _ = app.run("account.edit", json!({"id": a.id, "downloadInFull": code}));
                        app.resume_fetch();
                    }
                }
            })
            .response
            .on_hover_text(tl!("Larger messages download when you open them. Choosing less removes nothing already downloaded."));
    });
}

fn open(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    heading(ui, tl!("Open & Export"), t);
    section(ui, tl!("Bring in"), t);
    if tile(ui, "import", tl!("Import"), tl!("Messages (.eml, .mbox), calendars (.ics) and contacts (.vcf)"), t) {
        let _ = app.run("ui.import", json!({}));
    }
    if tile(ui, "import", tl!("Import a Folder of Mailboxes"), tl!("Every mbox file under a folder, keeping its subfolders, into one new folder"), t)
    {
        let _ = app.run("file.importFolderTree", json!({}));
    }
    if tile(ui, "import", tl!("Import a .pst File"), tl!("The mail, contacts, calendar, tasks and notes of a .pst file, onto this computer"), t) {
        let _ = app.run("file.importPst", json!({}));
    }
    if tile(ui, "open", tl!("Open Mailbox File"), tl!("Replace what is open with a .mailcraft file"), t) {
        let _ = app.run("ui.open", json!({}));
    }
    // A colleague's calendar, by address (#70); kept on this computer only.
    if app.session.mailbox.accounts.iter().any(crate::open_shared::can_open)
        && tile(
            ui,
            "calendar",
            tl!("Open Shared Calendar"),
            tl!("A colleague's calendar, by their address, with your work or school account. Kept on this computer only"),
            t,
        )
    {
        let _ = app.run("ui.dialog", json!({"name": "openCalendar"}));
    }
    section(ui, tl!("Save out"), t);
    let save_out = [
        ("save", tl!("Save Mailbox As"), tl!("Everything here in one .mailcraft file"), "file.saveAs"),
        ("save", tl!("Save Message As"), tl!("The selected message, as .eml"), "file.exportMessage"),
        ("print", tl!("Print"), tl!("The selected messages, on a printer"), "file.print"),
        ("save", tl!("Save as PDF"), tl!("The selected messages as they print, as .pdf"), "file.saveAsPdf"),
        ("export", tl!("Export Folder"), tl!("The messages of the folder in view, as .mbox"), "file.exportFolder"),
        ("calendar", tl!("Save Calendar"), tl!("Every event and task, as .ics"), "file.exportCalendar"),
        ("people", tl!("Export Contacts"), tl!("Every contact, as .vcf"), "file.exportContacts"),
    ];
    for (icon, title, text, command) in save_out {
        if tile(ui, icon, title, text, t) {
            let _ = app.run(command, json!({}));
        }
    }
    section(ui, tl!("Start over"), t);
    if tile(ui, "mail", tl!("Sample Mailbox"), tl!("Invented mail, meetings, people and tasks to try things on"), t) {
        let _ = app.run("file.new", json!({"sample": true}));
        app.ui.backstage = false;
    }
    if tile(ui, "newMail", tl!("Empty Mailbox"), tl!("Nothing in it: replaces what is open here"), t) {
        let _ = app.run("file.new", json!({}));
        app.ui.backstage = false;
    }
    if !app.ui.recent.is_empty() {
        section(ui, tl!("Recent"), t);
        for path in app.ui.recent.clone() {
            if ui.link(path.as_str()).clicked() {
                // (File closes once it is open.)
                let _ = app.run("file.open", json!({"path": path}));
            }
        }
    }
}

/// A row of File › Options whose value is picked from a list, set by a `ui.*` command that takes
/// `{"value": code}`.
struct Choice<'a, T> {
    /// The picker's egui id.
    id: &'static str,
    /// Its name in the hit map.
    hit: &'static str,
    command: &'static str,
    all: &'a [T],
    cur: T,
}

/// Draws `pick` after `label`; `names` gives each value's English name and its code.
fn choice_row<T: Copy + PartialEq>(
    app: &mut MailApp,
    ui: &mut Ui,
    label: &str,
    hover: &str,
    pick: Choice<'_, T>,
    names: fn(T) -> (&'static str, &'static str),
) {
    let mut rect = egui::Rect::NOTHING;
    row(ui, label, |ui| {
        let shown = tl!(names(pick.cur).0).to_string();
        let combo = egui::ComboBox::from_id_salt(pick.id).selected_text(shown.clone()).show_ui(ui, |ui| {
            for &v in pick.all {
                let (name, code) = names(v);
                if ui.selectable_label(v == pick.cur, tl!(name)).clicked() {
                    let _ = app.run(pick.command, json!({"value": code}));
                }
            }
        });
        // (Its name for a screen reader: the row's label is painted.)
        combo.response.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label);
            info.current_text_value = Some(shown.clone());
            info
        });
        rect = combo.response.rect;
        combo.response.on_hover_text(hover);
    });
    app.hit.add(pick.hit, 0, rect);
}

/// The card look's rows of Options: the width of a row's name, the most a row of a switch runs,
/// and the air above and under a row.
const LINE_LABEL_W: f32 = 260.0;
const LINE_MAX_W: f32 = 680.0;
const LINE_AIR: f32 = 9.0;

/// A labelled row: the label on the left, the control after it. In the card look a row of its
/// own over a faint line, the label wrapping in a column of its own.
fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let t = Tokens::get(ui.ctx());
    if t.cards {
        let left = ui.max_rect().min.x;
        let width = ui.available_width().min(LINE_MAX_W);
        ui.add_space(LINE_AIR);
        crate::rtl::line(ui, |ui| {
            let label_w = LINE_LABEL_W.min(width * 0.45);
            let galley = line_label(ui, &t, label, label_w);
            let (r, _) = ui.allocate_exact_size(vec2(label_w, galley.size().y.max(24.0)), Sense::hover());
            ui.painter().galley(pos2(r.min.x, r.center().y - galley.size().y / 2.0), galley, t.text);
            ui.add_space(12.0);
            add(ui);
        });
        ui.add_space(LINE_AIR);
        ui.painter().hline(left..=left + width, ui.cursor().min.y - 0.5, Stroke::new(1.0, t.border_faint));
        return;
    }
    crate::rtl::line(ui, |ui| {
        // A label longer than the column, as a translation can be, pushes its control along.
        let wide = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), regular(12.5), t.text).size().x + 12.0).max(210.0);
        let (r, _) = ui.allocate_exact_size(vec2(wide, 24.0), Sense::hover());
        ui.painter().text(pos2(crate::rtl::x_at(r, 0.0), r.center().y), crate::rtl::anchor(), label, regular(12.5), t.text);
        add(ui);
    });
}

/// The field for the format of one's own dates in the message list (#2868), with how a sample
/// message's date looks, what is wrong with a format that can't be used (the last one that can
/// stays), and the letters.
fn date_format_field(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let stored = app.session.prefs.list_date_format.clone();
    // What is typed and not yet taken; one typed over a format since changed from elsewhere
    // shows anew.
    let mut draft = app.date_format_draft.take().filter(|(_, over)| *over == stored).map_or_else(|| stored.clone(), |(draft, _)| draft);
    row(ui, tl!("Date format"), |ui| {
        let width = ui.available_width().clamp(120.0, 280.0);
        let edit = ui.add(egui::TextEdit::singleline(&mut draft).desired_width(width).char_limit(200));
        edit.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, true, tl!("Date format"));
            info.current_text_value = Some(draft.clone());
            info
        });
        // Escape in a field with something typed brings the kept format back, and File stays
        // open; with nothing typed it closes File, as anywhere.
        let typed = draft != stored;
        ui.memory_mut(|m| {
            let keys = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: false, escape: typed };
            m.set_focus_lock_filter(edit.id, keys);
        });
        if typed && edit.has_focus() && crate::keys::take_escape_in(ui.ctx(), ui.layer_id(), edit.id) {
            draft.clone_from(&stored);
        }
        // Taken when the field is left (Enter leaves it too), so that a half-typed format is never
        // the one kept. File going from under the field takes it too (`keep_date_format`).
        if edit.lost_focus() && draft != stored && DateFormat::parse(&draft).is_ok() {
            let _ = app.run("file.options", json!({"listDateFormat": draft}));
        }
    });
    let now = app.session.prefs.list_date_format.clone();
    app.date_format_draft = Some((draft.clone(), now));
    match DateFormat::parse(&draft) {
        Ok(format) => {
            // A day and a month of one digit and an afternoon, so the letters differ.
            if let Some(sample) = mailcraft_time::Date::new(2026, 9, 5).and_then(|day| mailcraft_time::DateTime::new(day, 15, 7, 0)) {
                let said = format.write(&crate::i18n::dated(), sample);
                ui.add(egui::Label::new(crate::i18n::fmt(tl!("Looks like: {example}"), &[("example", &said)])).wrap());
            }
        }
        Err(e) => {
            let said = match e {
                DateFormatError::Empty => tl!("Type a format.").to_string(),
                DateFormatError::TooLong => {
                    crate::i18n::fmt(tl!("The format is longer than {n} characters."), &[("n", &DATE_FORMAT_MAX.to_string())])
                }
                DateFormatError::Character => tl!("The format can't have control or direction characters.").to_string(),
                DateFormatError::Letters(run) => {
                    crate::i18n::fmt(tl!("“{letters}” isn't one of the letters below. Put other text in quotes."), &[("letters", &run)])
                }
                DateFormatError::Quote => tl!("A quote is opened and not closed.").to_string(),
                DateFormatError::NoDayMonth => tl!("The format needs the day (d) and the month (M).").to_string(),
            };
            let shown = ui.add(egui::Label::new(egui::RichText::new(said).color(t.red)).wrap());
            ui.ctx().accesskit_node_builder(shown.id, |node| node.set_live(egui::accesskit::Live::Polite));
        }
    }
    let letters = tl!(
        "d, dd: day · ddd, dddd: the day's name · M, MM: month · MMM, MMMM: the month's name · yy, yyyy: year · h, hh: hour (1–12) · H, HH: hour (0–23) · mm: minutes · tt: AM or PM"
    );
    ui.add(egui::Label::new(egui::RichText::new(letters).font(regular(11.5)).color(t.text_dim)).wrap());
}

/// A row's name in the card look, wrapped to `width`.
fn line_label(ui: &Ui, t: &Tokens, text: &str, width: f32) -> std::sync::Arc<egui::Galley> {
    ui.painter().layout(text.to_string(), regular(13.5), t.text, width)
}

/// A setting that is on or off: in the card look a row with its name and a switch at its right
/// end over a faint line (a click on the name works the switch too), elsewhere a check box.
/// `tip` is said under the pointer. The control, and whether it was changed (to `!on`).
fn toggle(ui: &mut Ui, label: &str, on: bool, tip: &str) -> (egui::Response, bool) {
    let t = Tokens::get(ui.ctx());
    if !t.cards {
        let mut value = on;
        let resp = ui.checkbox(&mut value, label);
        let resp = if tip.is_empty() { resp } else { resp.on_hover_text(tip) };
        let changed = resp.changed();
        return (resp, changed);
    }
    let left = ui.max_rect().min.x;
    let width = ui.available_width().min(LINE_MAX_W);
    ui.add_space(LINE_AIR);
    let galley = line_label(ui, &t, label, (width - 64.0).max(60.0));
    let h = galley.size().y.max(24.0);
    let (r, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    ui.painter().galley(pos2(r.min.x, r.center().y - galley.size().y / 2.0), galley, t.text);
    let knob = Rect::from_min_max(pos2(r.max.x - 40.0, r.min.y), r.max);
    let name = Rect::from_min_max(r.min, pos2(knob.min.x - 8.0, r.max.y));
    let switch = ui
        .scope_builder(egui::UiBuilder::new().max_rect(Rect::from_center_size(knob.center(), vec2(36.0, 20.0))), |ui| {
            crate::widgets::switch(ui, on, label)
        })
        .inner;
    let by_name = ui.interact(name, ui.scope_id().with(("toggle_name", label)), Sense::click());
    let switch = if tip.is_empty() { switch } else { switch.on_hover_text(tip) };
    let by_name = if tip.is_empty() { by_name } else { by_name.on_hover_text(tip) };
    ui.add_space(LINE_AIR);
    ui.painter().hline(left..=left + width, ui.cursor().min.y - 0.5, Stroke::new(1.0, t.border_faint));
    let changed = switch.clicked() || by_name.clicked();
    (switch, changed)
}

/// The picker of the owner's own accent colour, under its swatch `resp`: a colour wheel and a hex
/// field, which apply at once.
fn custom_accent_picker(app: &mut MailApp, ui: &mut Ui, resp: &egui::Response) {
    let popup_id = egui::Popup::default_response_id(resp);
    // A command can set another accent while the picker is open (the control channel, MCP),
    // which no click closes it with: close it when Custom is no longer the accent.
    if app.ui.accent != crate::theme::Accent::Custom && egui::Popup::is_id_open(ui.ctx(), popup_id) {
        egui::Popup::close_id(ui.ctx(), popup_id);
    }
    let pid = ui.scope_id().with("accent-custom-picker");
    let hex_id = pid.with("hex");
    let sync_id = pid.with("sync");
    let current = app.ui.custom_accent_color();
    let shown = egui::Popup::from_toggle_button_response(resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .accessible_name(tl!("Custom color"))
        .show(|ui| {
            ui.set_min_width(240.0);
            // The working copy starts from the saved colour, and follows it when it changes
            // from outside while the picker is open (`sync` is the saved colour it reflects).
            let stale = ui.ctx().data_mut(|d| d.get_temp::<egui::Color32>(sync_id)).is_none_or(|s| s != current);
            let mut color = if stale { current } else { ui.ctx().data_mut(|d| d.get_temp::<egui::Color32>(pid)).unwrap_or(current) };
            let mut changed = egui::widgets::color_picker::color_picker_color32(ui, &mut color, egui::widgets::color_picker::Alpha::Opaque);
            // A hex field of our own, for a colour pasted in: applied once it parses. An
            // incomplete edit is kept while the saved colour has not changed.
            let mut text = if stale {
                crate::theme::hex_string(current)
            } else {
                ui.ctx().data_mut(|d| d.get_temp::<String>(hex_id)).unwrap_or_else(|| crate::theme::hex_string(color))
            };
            if changed {
                text = crate::theme::hex_string(color);
            }
            let hex = ui.add(egui::TextEdit::singleline(&mut text).desired_width(90.0).hint_text("#RRGGBB"));
            hex.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tl!("Accent colour as hex")));
            if hex.changed()
                && let Some(c) = crate::theme::parse_hex_color(&text)
            {
                color = c;
                changed = true;
            }
            ui.ctx().data_mut(|d| {
                d.insert_temp(pid, color);
                d.insert_temp(hex_id, text);
                d.insert_temp(sync_id, if changed { color } else { current });
            });
            if changed {
                let _ = app.run("ui.accent", json!({"accent": "custom", "color": crate::theme::hex_string(color)}));
            }
        });
    if shown.is_none() {
        // Closed: drop the working copy, so the next open starts from the saved colour.
        ui.ctx().data_mut(|d| {
            d.remove::<egui::Color32>(pid);
            d.remove::<String>(hex_id);
            d.remove::<egui::Color32>(sync_id);
        });
    }
}

/// File › Options › Spelling: as-you-type, the default language, the two ignore switches, and the
/// custom dictionary. Every change is a command.
fn spelling_options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let show_spelling = egui::Id::unique("backstage-show-spelling");
    if ui.ctx().data(|d| d.get_temp::<bool>(show_spelling).unwrap_or(false)) {
        ui.scroll_to_rect(egui::Rect::from_min_size(ui.cursor().min, egui::vec2(1.0, 1.0)), Some(egui::Align::TOP));
        ui.ctx().data_mut(|d| d.remove::<bool>(show_spelling));
    }
    let languages = {
        let Some(host) = app.services.spelling.as_deref() else {
            ui.label(tl!("Spelling is unavailable on this platform"));
            return;
        };
        let mut languages = host.locales();
        languages.sort_unstable();
        languages.dedup();
        languages
    };
    let mut as_you_type = app.ui.check_spelling_as_you_type;
    let (switch, changed) = toggle(ui, tl!("Check spelling as you type"), as_you_type, "");
    app.hit.add("optionSpellingAsYouType", 0, switch.rect);
    as_you_type = if changed { !as_you_type } else { as_you_type };
    if changed {
        let _ = app.run("ui.spelling", json!({"asYouType": as_you_type}));
    }
    let saved = app.ui.spelling_language.clone();
    let offered = languages.iter().any(|tag| tag == &saved);
    row(ui, tl!("Default spelling language"), |ui| {
        let shown = if saved.is_empty() || !offered { tl!("Automatic").to_string() } else { crate::spelling::locale_name(&saved) };
        let combo = egui::ComboBox::from_id_salt("opt_spelling_language").selected_text(shown.clone()).show_ui(ui, |ui| {
            if ui.selectable_label(saved.is_empty() || !offered, tl!("Automatic")).clicked() {
                let _ = app.run("ui.spelling", json!({"language": ""}));
            }
            for tag in &languages {
                if ui.selectable_label(offered && tag == &saved, crate::spelling::locale_name(tag)).clicked() {
                    let _ = app.run("ui.spelling", json!({"language": tag}));
                }
            }
        });
        combo.response.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tl!("Default spelling language"));
            info.current_text_value = Some(shown.clone());
            info
        });
    });
    let mut upper = app.ui.spelling_ignore_uppercase;
    if toggle(ui, tl!("Ignore words in UPPERCASE"), upper, "").1 {
        upper = !upper;
        let _ = app.run("ui.spelling", json!({"ignoreUppercase": upper}));
    }
    let mut numbers = app.ui.spelling_ignore_numbers;
    if toggle(ui, tl!("Ignore words that contain numbers"), numbers, "").1 {
        numbers = !numbers;
        let _ = app.run("ui.spelling", json!({"ignoreNumbers": numbers}));
    }
    ui.label(egui::RichText::new(tl!("Custom dictionary")).color(t.text));
    let count = app.ui.custom_dictionary.len();
    ui.label(tln!(count, "{n} word", "{n} words"));
    if count > 0 {
        egui::ScrollArea::vertical().id_salt("opt_spelling_dictionary").max_height(132.0).auto_shrink([false, true]).show_rows(
            ui,
            24.0,
            count,
            |ui, range| {
                let shown: Vec<String> = range.filter_map(|index| app.ui.custom_dictionary.get(index).cloned()).collect();
                for word in shown {
                    crate::rtl::line(ui, |ui| {
                        ui.add(egui::Label::new(word.clone()).truncate());
                        if crate::widgets::quiet_small_button(ui, tl!("Remove"), true).clicked() {
                            let _ = app.run("ui.dictionary.remove", json!({"word": word}));
                        }
                    });
                }
            },
        );
    }
    let draft_id = ui.scope_id().with("spelling_dict_draft");
    let mut draft = ui.ctx().data(|data| data.get_temp::<String>(draft_id)).unwrap_or_default();
    crate::rtl::line(ui, |ui| {
        let field = egui::TextEdit::singleline(&mut draft).hint_text(tl!("Words, separated by commas or spaces")).desired_width(280.0);
        let edit = ui.add(crate::widgets::beside_button(ui, field));
        let add = crate::widgets::quiet_button(ui, tl!("Add"), true);
        if add.clicked() || (edit.lost_focus() && crate::keys::enter(ui.ctx(), ui.layer_id())) {
            let pending: Vec<String> = crate::spelling::split_words(&draft).iter().map(|word| (*word).to_string()).collect();
            draft = crate::spelling::words_not_added(app, pending).join(" ");
        }
    });
    ui.ctx().data_mut(|data| data.insert_temp(draft_id, draft));
}

/// File › Options outside the card look: one page, each part under its name.
fn options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    heading(ui, tl!("Options"), t);
    section(ui, tl!("General"), t);
    tray_and_dock_options(app, ui);
    start_view_option(app, ui);
    clock_option(app, ui);
    list_dates_option(app, ui, t);
    classic_theme_options(app, ui);
    animations_option(app, ui);
    classic_color_options(app, ui, t);
    language_option(app, ui);
    interface_size_option(app, ui);
    section(ui, tl!("Mail"), t);
    message_options(app, ui);
    list_and_sending_options(app, ui);
    // (Whose Favorites the folder pane shows, for an account that signs in with Microsoft.)
    crate::favorites_sync::options(app, ui, t);
    crate::organisation::options(app, ui, t);
    section(ui, tl!("Spelling"), t);
    spelling_options(app, ui, t);
    // Where the system can show them (not in the browser).
    if app.services.alert.is_some() {
        section(ui, tl!("Desktop alerts"), t);
        crate::alerts::options(app, ui, t);
    }
    section(ui, tl!("Pictures in mail"), t);
    picture_options(app, ui, t);
    section(ui, tl!("Accounts"), t);
    remember_options(app, ui, t);
    application_id_options(app, ui);
    sync_minutes_option(app, ui);
    section(ui, tl!("Security"), t);
    crate::security::options(app, ui, t);
    section(ui, tl!("Calendar"), t);
    calendar_options(app, ui);
}

/// File › Options in the card look ([`Tokens::cards`]): the page chosen in its column, under its
/// name, and that what is changed applies at once.
fn card_options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let page = options_page(app);
    let label = OPTION_PAGES.iter().find(|(code, ..)| *code == page).map_or("General", |(_, label, _)| *label);
    ui.label(egui::RichText::new(tl!(label)).font(semibold(22.0)).color(t.text));
    ui.label(egui::RichText::new(tl!("Changes apply right away.")).font(regular(13.5)).color(t.text_dim));
    ui.add_space(6.0);
    options_section(app, ui, t, page);
}

/// What one page of the card look's File › Options holds.
fn options_section(app: &mut MailApp, ui: &mut Ui, t: &Tokens, page: &str) {
    match page {
        "mail" => mail_options(app, ui, t),
        "calendar" => calendar_options(app, ui),
        "accounts" => {
            remember_options(app, ui, t);
            sync_minutes_option(app, ui);
        }
        "appearance" => appearance_options(app, ui, t),
        "language" => language_options(app, ui, t),
        "security" => crate::security::options(app, ui, t),
        "privacy" => {
            sub_heading(ui, tl!("Pictures in mail"), t);
            picture_options(app, ui, t);
        }
        "advanced" => application_id_options(app, ui),
        _ => general_options(app, ui, t),
    }
}

/// A smaller heading inside a page of Options.
fn sub_heading(ui: &mut Ui, text: &str, t: &Tokens) {
    ui.add_space(8.0);
    ui.label(egui::RichText::new(text).font(semibold(14.0)).color(t.text));
}

/// Options › General: closing to the tray, animations, what is shown first, desktop alerts.
fn general_options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    tray_and_dock_options(app, ui);
    animations_option(app, ui);
    start_view_option(app, ui);
    // Where the system can show them (not in the browser).
    if app.services.alert.is_some() {
        sub_heading(ui, tl!("Desktop alerts"), t);
        crate::alerts::options(app, ui, t);
    }
}

/// Closing to the tray, and the number on the Dock icon, where there is one.
#[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
fn tray_and_dock_options(app: &mut MailApp, ui: &mut Ui) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut on = app.ui.close_to_tray;
        let (switch, changed) = toggle(
            ui,
            tl!("Close to system tray"),
            on,
            tl!(
                "Keep MailCraft running for mail and reminders when you close its window. Click its icon beside the clock to show it again, or choose Quit from the icon's menu. If no system tray is available, closing exits MailCraft."
            ),
        );
        app.hit.add("optionCloseToTray", 0, switch.rect);
        on = if changed { !on } else { on };
        if changed {
            let _ = app.run("ui.closeToTray", json!({"value": on}));
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        ui.label(tl!("On Wayland, restart MailCraft after enabling this option. A reachable X11/XWayland server and a system tray are required."));
    }
    // The number on the Dock icon (#2859): the unread mail in the Inboxes of the owner's accounts.
    #[cfg(target_os = "macos")]
    {
        let on = app.ui.dock_badge;
        let (switch, changed) = toggle(
            ui,
            tl!("Show the unread count on the Dock icon"),
            on,
            tl!(
                "The number of unread messages in the Inboxes of your own accounts, on MailCraft's icon in the Dock. Shared mailboxes, mail on this computer, Junk and other folders aren't counted. macOS's notification settings for MailCraft can hide it too."
            ),
        );
        app.hit.add("optionDockBadge", 0, switch.rect);
        if changed {
            let _ = app.run("ui.dockBadge", json!({"value": !on}));
        }
    }
}

/// Whether animations play.
fn animations_option(app: &mut MailApp, ui: &mut Ui) {
    let pick =
        Choice { id: "opt_animations", hit: "optionAnimations", command: "ui.animations", all: &crate::motion::Motion::ALL, cur: app.ui.animations };
    let hover = tl!(
        "Use system setting follows Animation effects in Windows' settings. Where MailCraft can't read the system's setting yet, animations play until you choose Never play."
    );
    choice_row(app, ui, tl!("Animations"), hover, pick, |m| (m.label(), m.code()));
}

/// What is shown when MailCraft starts.
fn start_view_option(app: &mut MailApp, ui: &mut Ui) {
    // Mail, or what was open when MailCraft was closed (#1400).
    let pick = Choice {
        id: "opt_start_view",
        hit: "optionStartView",
        command: "ui.startView",
        all: &crate::start_view::StartView::ALL,
        cur: app.ui.start_view,
    };
    let hover = tl!("Mail, or the module that was open when MailCraft was closed: Mail, Calendar, People or Tasks.");
    choice_row(app, ui, tl!("When MailCraft starts, show"), hover, pick, |s| (s.label(), s.code()));
}

/// Options › Appearance: the theme, the accent, the dark theme's greys, high contrast, the
/// interface's size, where the reading pane is, and messages on a light page in the dark.
fn appearance_options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    setting_over(ui, t, tl!("Theme"), tl!("System follows your computer's light or dark setting."), |ui| theme_tiles(app, ui, t));
    let circles = accent_circle_widths(ui);
    let size = vec2(circles.iter().sum::<f32>() + SETTING_GAP * circles.len().saturating_sub(1) as f32, ACCENT_CIRCLE_H);
    setting(ui, t, tl!("Accent Colour"), "", size, |ui| accent_circles(app, ui, t));
    // The greys of the dark theme (#1384): neutral, or tinted blue as before #1242.
    let styles = crate::theme::DarkStyle::ALL;
    let labels: Vec<&str> = styles.iter().map(|s| tl!(s.label())).collect();
    let size = vec2(crate::widgets::segmented_width(ui, &labels, 13.0), 32.0);
    setting(ui, t, tl!("Dark theme greys"), tl!("How the dark theme is drawn."), size, |ui| {
        let chosen = styles.iter().position(|s| *s == app.ui.dark_style).unwrap_or(0);
        let (r, picked) = crate::widgets::segmented(ui, ui.scope_id().with("opt_dark_style"), &labels, chosen, 32.0, 13.0);
        app.hit.add("optionDarkStyle", 0, r);
        for (s, resp) in styles.iter().zip(&picked) {
            if resp.clicked() && *s != app.ui.dark_style {
                let _ = app.run("ui.darkStyle", json!({"value": s.code()}));
            }
        }
    });
    setting(ui, t, tl!("High contrast"), tl!("Stronger text and edges, in the light or the dark theme."), crate::widgets::SWITCH, |ui| {
        if crate::widgets::switch(ui, app.ui.high_contrast, tl!("High contrast")).clicked() {
            let _ = app.run("ui.highContrast", json!({"on": !app.ui.high_contrast}));
        }
    });
    let size = vec2(ui.spacing().combo_width, ui.spacing().interact_size.y);
    setting(ui, t, tl!("Interface size"), tl!("Scales the ribbon, panes and dialogs."), size, |ui| {
        let cur = app.ui.interface_size.percent();
        egui::ComboBox::from_id_salt("opt_size").selected_text(format!("{cur}%")).show_ui(ui, |ui| {
            for p in crate::theme::InterfaceSize::PRESETS {
                if ui.selectable_label(p == cur, format!("{p}%")).clicked() {
                    let _ = app.run("ui.interfaceSize", json!({"value": p}));
                }
            }
        });
    });
    let panes = [
        (mailcraft_engine::Pane::Right, "right", tl!("Right")),
        (mailcraft_engine::Pane::Bottom, "bottom", tl!("Bottom")),
        (mailcraft_engine::Pane::Off, "off", tl!("Off")),
    ];
    let labels: Vec<&str> = panes.iter().map(|(.., label)| *label).collect();
    let size = vec2(crate::widgets::segmented_width(ui, &labels, 13.0), 32.0);
    setting(ui, t, tl!("Reading pane"), "", size, |ui| {
        let now = app.session.view.reading_pane;
        let chosen = panes.iter().position(|(p, ..)| *p == now).unwrap_or(0);
        let (_, picked) = crate::widgets::segmented(ui, ui.scope_id().with("opt_reading_pane"), &labels, chosen, 32.0, 13.0);
        for ((pane, code, _), resp) in panes.iter().zip(&picked) {
            if resp.clicked() && *pane != now {
                let _ = app.run("view.readingPane", json!({"value": code}));
            }
        }
    });
    setting(
        ui,
        t,
        tl!("Messages in the dark theme"),
        tl!("Messages keep the colours their senders chose, on a white page, while the rest of the window stays dark."),
        crate::widgets::SWITCH,
        |ui| {
            if crate::widgets::switch(ui, app.ui.light_messages, tl!("Show messages on a light background in the dark theme")).clicked() {
                let _ = app.run("ui.lightMessages", json!({"value": !app.ui.light_messages}));
            }
        },
    );
    // The message being written, as the one being read (#2172).
    setting(
        ui,
        t,
        tl!("Writing in the dark theme"),
        tl!(
            "The message you write, its signature and the original under a reply are shown on a white page, while the rest of the window stays dark. What is sent doesn't change."
        ),
        crate::widgets::SWITCH,
        |ui| {
            if crate::widgets::switch(ui, app.ui.light_compose, tl!("Write messages on a light background in the dark theme")).clicked() {
                let _ = app.run("ui.lightCompose", json!({"value": !app.ui.light_compose}));
            }
        },
    );
}

/// The theme and the greys of the dark one, outside the card look.
fn classic_theme_options(app: &mut MailApp, ui: &mut Ui) {
    row(ui, tl!("Interface theme"), |ui| {
        let cur = app.ui.theme;
        egui::ComboBox::from_id_salt("opt_theme").selected_text(tl!(cur.label())).show_ui(ui, |ui| {
            for a in crate::theme::Appearance::ALL {
                if ui.selectable_label(a == cur, tl!(a.label())).clicked() {
                    let _ = app.run("ui.theme", json!({"value": a.code()}));
                }
            }
        });
    });
    // The greys of the dark theme (#1384): neutral, or tinted blue as before #1242.
    let pick =
        Choice { id: "opt_dark_style", hit: "optionDarkStyle", command: "ui.darkStyle", all: &crate::theme::DarkStyle::ALL, cur: app.ui.dark_style };
    let hover = tl!("The greys the dark theme is drawn in: neutral, or tinted blue. The light theme stays as it is.");
    choice_row(app, ui, tl!("Dark theme"), hover, pick, |s| (s.label(), s.code()));
}

/// High contrast, the accent, and messages on a light page in the dark, outside the card look.
fn classic_color_options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let mut strong = app.ui.high_contrast;
    if ui.checkbox(&mut strong, tl!("High contrast")).on_hover_text(tl!("Stronger text and edges, in the light or the dark theme.")).changed() {
        let _ = app.run("ui.highContrast", json!({"on": strong}));
    }
    // The swatches wrap under the label in a narrow window rather than widening the page.
    crate::rtl::line_wrapped(ui, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(210.0, 24.0), Sense::hover());
        ui.painter().text(pos2(crate::rtl::x_at(r, 0.0), r.center().y), crate::rtl::anchor(), tl!("Accent"), regular(12.5), t.text);
        accent_swatches(app, ui, t);
    });
    let mut light = app.ui.light_messages;
    if ui
        .checkbox(&mut light, tl!("Show messages on a light background in the dark theme"))
        .on_hover_text(tl!("Messages keep the colours their senders chose, on a white page, while the rest of the window stays dark."))
        .changed()
    {
        let _ = app.run("ui.lightMessages", json!({"value": light}));
    }
    let mut light = app.ui.light_compose;
    if ui
        .checkbox(&mut light, tl!("Write messages on a light background in the dark theme"))
        .on_hover_text(tl!("The message you write, its signature and the original under a reply are shown on a white page, while the rest of the window stays dark. What is sent doesn't change."))
        .changed()
    {
        let _ = app.run("ui.lightCompose", json!({"value": light}));
    }
}

/// How large the window's own text and controls are, outside the card look.
fn interface_size_option(app: &mut MailApp, ui: &mut Ui) {
    row(ui, tl!("Interface size"), |ui| {
        let cur = app.ui.interface_size.percent();
        egui::ComboBox::from_id_salt("opt_size").selected_text(format!("{cur}%")).show_ui(ui, |ui| {
            for p in crate::theme::InterfaceSize::PRESETS {
                if ui.selectable_label(p == cur, format!("{p}%")).clicked() {
                    let _ = app.run("ui.interfaceSize", json!({"value": p}));
                }
            }
        });
    });
}

/// A setting of the card look's Appearance page over a faint line: its name and what it does over
/// the width its control leaves, and the control, `size` large, at the row's end. Where that would
/// leave the text too little room, the control is under it.
fn setting(ui: &mut Ui, t: &Tokens, label: &str, detail: &str, size: egui::Vec2, add: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    let text_w = width - size.x - SETTING_AIR;
    if text_w < SETTING_TEXT_MIN {
        setting_over(ui, t, label, detail, add);
        return;
    }
    ui.add_space(SETTING_AIR);
    let (name, said) = setting_texts(ui, t, label, detail, text_w);
    let text_h = name.size().y + said.as_ref().map_or(0.0, |g| g.size().y + SETTING_LINE_GAP);
    let (r, _) = ui.allocate_exact_size(vec2(width, text_h.max(size.y)), Sense::hover());
    let (start, end) = if crate::rtl::is_rtl() { (r.max.x - text_w, r.min.x) } else { (r.min.x, r.max.x - size.x) };
    let place = Rect::from_min_size(pos2(start, r.center().y - text_h / 2.0), vec2(text_w, text_h));
    let mut text = ui.new_child(egui::UiBuilder::new().max_rect(place).layout(crate::rtl::column_layout()));
    show_setting_texts(&mut text, name, said);
    let place = Rect::from_min_size(pos2(end, r.center().y - size.y / 2.0), size);
    let mut control = ui.new_child(egui::UiBuilder::new().max_rect(place).layout(crate::rtl::leading_layout(egui::Align::Center)));
    control.spacing_mut().item_spacing.x = SETTING_GAP;
    add(&mut control);
    setting_end(ui, t, width);
}

/// As [`setting`], with what it is chosen from under its name and what it does, in lines that wrap.
fn setting_over(ui: &mut Ui, t: &Tokens, label: &str, detail: &str, add: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    ui.add_space(SETTING_AIR);
    let (name, said) = setting_texts(ui, t, label, detail, width);
    ui.scope(|ui| show_setting_texts(ui, name, said));
    ui.add_space(2.0);
    crate::rtl::line_wrapped(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(SETTING_GAP, SETTING_GAP);
        add(ui);
    });
    setting_end(ui, t, width);
}

/// A setting's name and, when there is anything to say, what it does, wrapped to `width`.
fn setting_texts(ui: &Ui, t: &Tokens, label: &str, detail: &str, width: f32) -> (Arc<egui::Galley>, Option<Arc<egui::Galley>>) {
    let lay = |text: &str, font, color| ui.painter().layout(text.to_string(), font, color, width);
    (lay(label, semibold(14.0), t.text), (!detail.is_empty()).then(|| lay(detail, regular(12.5), t.text_dim)))
}

fn show_setting_texts(ui: &mut Ui, name: Arc<egui::Galley>, said: Option<Arc<egui::Galley>>) {
    ui.spacing_mut().item_spacing.y = SETTING_LINE_GAP;
    ui.label(name);
    if let Some(said) = said {
        ui.label(said);
    }
}

/// The air under a setting and its faint line.
fn setting_end(ui: &mut Ui, t: &Tokens, width: f32) {
    let left = ui.max_rect().min.x;
    ui.add_space(SETTING_AIR);
    ui.painter().hline(left..=left + width, ui.cursor().min.y - 0.5, Stroke::new(1.0, t.border_faint));
}

/// The air around a setting, between its name and what it does and between what it is chosen from,
/// and the least width its text has beside its control.
const SETTING_AIR: f32 = 14.0;
const SETTING_LINE_GAP: f32 = 3.0;
const SETTING_GAP: f32 = 8.0;
const SETTING_TEXT_MIN: f32 = 180.0;

/// A theme's tile: the most and the least it is wide (but for a longer word in its name), the height of its picture, and the room its name leaves for the mark and the edges.
const THEME_TILE_W: f32 = 128.0;
const THEME_TILE_MIN: f32 = 112.0;
const THEME_PICTURE_H: f32 = 64.0;
const THEME_NAME_INSET: f32 = 44.0;

/// How wide the themes' tiles are: all in one row where there is room, else as many in a line as
/// fit, one with a longer word in its name as wide as that word needs.
fn theme_tile_widths(ui: &Ui) -> Vec<f32> {
    let needs: Vec<f32> = crate::theme::Appearance::ALL
        .iter()
        .map(|a| {
            // With the space after it: one that doesn't fit would get a line of its own.
            let words = tl!(a.label()).split_inclusive(' ');
            words.map(|w| crate::widgets::text_w_font(ui, w, &semibold(12.5))).fold(0.0, f32::max).ceil() + THEME_NAME_INSET
        })
        .collect();
    let room = ui.available_width() + SETTING_GAP;
    let share = |room: f32, tiles: usize| (room / tiles.max(1) as f32 - SETTING_GAP).floor();
    let even = share(room, needs.len());
    let wide: Vec<f32> = needs.iter().copied().filter(|w| *w > even).collect();
    let rest = share(room - wide.iter().map(|w| w + SETTING_GAP).sum::<f32>(), needs.len() - wide.len());
    let row: Vec<f32> = needs.iter().map(|w| w.max(rest.min(THEME_TILE_W))).collect();
    if rest >= THEME_TILE_MIN && row.iter().map(|w| w + SETTING_GAP).sum::<f32>() <= room {
        return row;
    }
    let in_a_line = (room / (THEME_TILE_MIN + SETTING_GAP)) as usize;
    let each = share(room, in_a_line).min(THEME_TILE_W);
    needs.iter().map(|w| w.max(each)).collect()
}

/// The themes as tiles, each with a small picture of the window in it and its name under a round
/// mark, the one in use framed in the accent.
fn theme_tiles(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    use crate::theme::Appearance;
    let accent = t.accent;
    let (light, classic, dark) = (Tokens::light(), Tokens::classic_light(), Tokens::dark());
    let blue = crate::theme::Accent::Blue;
    let modern_light = Tokens::build_modern_light(blue, None, false);
    let modern_dark = Tokens::build_modern_dark(crate::theme::DarkStyle::Neutral, blue, None, false);
    let widths = theme_tile_widths(ui);
    // As high as the longest name needs, in the weight of the one in use.
    let lay = |ui: &Ui, a: Appearance, on: bool, width: f32| {
        let font = if on { semibold(12.5) } else { regular(12.5) };
        ui.painter().layout(tl!(a.label()).to_string(), font, t.text, width - THEME_NAME_INSET)
    };
    let names_h = Appearance::ALL.iter().zip(&widths).map(|(a, w)| lay(ui, *a, true, *w).size().y).fold(0.0, f32::max);
    let height = (THEME_PICTURE_H + 15.0 + names_h + 3.0).max(112.0);
    for (n, (a, width)) in Appearance::ALL.into_iter().zip(widths).enumerate() {
        let on = a == app.ui.theme;
        let (r, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
        app.hit.add("optionTheme", n as u64, r);
        let name = tl!(a.label());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
        let radius = f32::from(t.control_radius) + 2.0;
        let fill = if resp.hovered() { t.hover_subtle } else { egui::Color32::TRANSPARENT };
        let edge = if on { Stroke::new(2.0, t.accent) } else { Stroke::new(1.0, t.border) };
        ui.painter().rect(r, radius, fill, edge, egui::StrokeKind::Inside);
        // The picture: the window's grey, the module bar, a pane with a line in the accent.
        let pic = Rect::from_min_size(r.min + vec2(7.0, 7.0), vec2(r.width() - 14.0, THEME_PICTURE_H));
        let p = ui.painter();
        let mini = |p: &egui::Painter, pic: Rect, window: egui::Color32, side: egui::Color32, pane: egui::Color32, line: egui::Color32| {
            p.rect(pic, 6.0, window, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
            let inner = pic.shrink(6.0);
            let bar = Rect::from_min_size(inner.min, vec2(14.0, inner.height()));
            p.rect_filled(bar, 3.0, side);
            let sheet = Rect::from_min_max(pos2(bar.max.x + 3.0, inner.min.y), inner.max);
            p.rect_filled(sheet, 3.0, pane);
            let at = |y: f32, w: f32, c: egui::Color32| {
                p.rect_filled(Rect::from_min_size(pos2(sheet.min.x + 5.0, sheet.min.y + y), vec2(sheet.width() * w, 4.0)), 2.0, c);
            };
            at(5.0, 0.6, accent);
            at(13.0, 0.8, line);
            at(20.0, 0.7, line);
        };
        match a {
            Appearance::System => {
                let (left, right) =
                    (Rect::from_min_max(pic.min, pos2(pic.center().x, pic.max.y)), Rect::from_min_max(pos2(pic.center().x, pic.min.y), pic.max));
                p.rect_filled(left, egui::CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }, light.canvas);
                p.rect_filled(right, egui::CornerRadius { nw: 0, sw: 0, ne: 6, se: 6 }, dark.surface);
                p.rect_stroke(pic, 6.0, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
            }
            Appearance::Light => mini(p, pic, light.canvas, light.border, light.surface, light.border),
            Appearance::ClassicLight => mini(p, pic, classic.canvas, classic.border, classic.surface, classic.border),
            Appearance::Dark => mini(p, pic, dark.canvas, dark.ribbon, dark.surface, dark.border),
            Appearance::ModernLight => mini(p, pic, modern_light.canvas, modern_light.nav, modern_light.surface, modern_light.border),
            Appearance::ModernDark => mini(p, pic, modern_dark.canvas, modern_dark.nav, modern_dark.surface, modern_dark.border),
        }
        // The round mark and the name, whole, on as many lines as it needs.
        let said = lay(ui, a, on, width);
        let first_line = said.rows.first().map_or(16.0, |row| row.height());
        let mark = pos2(pic.min.x + 9.0, pic.max.y + 8.0 + first_line / 2.0);
        if on {
            p.circle_filled(mark, 8.0, t.accent);
            let tick = [mark + vec2(-3.5, 0.0), mark + vec2(-1.0, 2.5), mark + vec2(3.5, -2.5)];
            p.add(egui::Shape::line(tick.to_vec(), Stroke::new(1.6, t.on_accent)));
        } else {
            p.circle_stroke(mark, 7.5, Stroke::new(1.5, t.input_border));
        }
        p.galley(pos2(mark.x + 14.0, pic.max.y + 8.0), said, t.text);
        if resp.has_focus() {
            ui.painter().rect_stroke(r.expand(2.0), radius + 2.0, Stroke::new(2.0, t.focus_ring), egui::StrokeKind::Outside);
        }
        if resp.clicked() && !on {
            let _ = app.run("ui.theme", json!({"value": a.code()}));
        }
    }
}

fn accent_swatches(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let cur = app.ui.accent;
    let custom = app.ui.custom_accent;
    for (i, a) in crate::theme::Accent::ALL.into_iter().enumerate() {
        let name = accent_name(a);
        let ink = a.ink(t.dark, app.ui.high_contrast, custom);
        // The swatch of a custom colour shows the colour itself, not the shade the theme fits it to.
        let disc_color = if a == crate::theme::Accent::Custom { app.ui.custom_accent_color() } else { ink.accent };
        // The tick reads on the disc: the ink of a preset is made for its accent, while a custom
        // colour as chosen gets black or white, whichever stands out more on it.
        let tick_color = if a == crate::theme::Accent::Custom { crate::theme::black_or_white_on(disc_color) } else { ink.on_accent };
        let w = ui.fonts_mut(|f| f.layout_no_wrap(name.to_string(), regular(12.5), t.text).size().x) + 40.0;
        let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
        app.hit.add("optionAccent", i as u64, r);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, a == cur, name));
        let on = a == cur;
        if on || resp.hovered() {
            ui.painter().rect_filled(r, 4.0, if on { t.checked } else { t.hover });
        }
        let disc = pos2(crate::rtl::x_at(r, 14.0), r.center().y);
        ui.painter().circle_filled(disc, 7.0, disc_color);
        if on {
            ui.painter().circle_stroke(disc, 9.5, Stroke::new(1.5, t.text));
            let tick = [disc + vec2(-3.5, 0.0), disc + vec2(-1.0, 3.0), disc + vec2(3.5, -3.0)];
            ui.painter().add(egui::Shape::line(tick.to_vec(), Stroke::new(1.8, tick_color)));
        }
        ui.painter().text(pos2(crate::rtl::x_at(r, 28.0), r.center().y), crate::rtl::anchor(), name, regular(12.5), t.text);
        if resp.has_focus() {
            ui.painter().rect_stroke(r, 4.0, Stroke::new(2.0, t.focus_ring), egui::StrokeKind::Inside);
        }
        if resp.clicked() {
            let _ = app.run("ui.accent", json!({"accent": a.code()}));
        }
        if a == crate::theme::Accent::Custom {
            custom_accent_picker(app, ui, &resp);
        }
    }
}

const ACCENT_CIRCLE_H: f32 = 62.0;

/// How wide an accent's circle with its name under it is.
fn accent_circle_w(ui: &Ui, name: &str) -> f32 {
    crate::widgets::text_w_font(ui, name, &semibold(12.0)).max(48.0) + 8.0
}

fn accent_circle_widths(ui: &Ui) -> Vec<f32> {
    crate::theme::Accent::ALL.into_iter().map(|a| accent_circle_w(ui, accent_name(a))).collect()
}

/// The accents as round swatches with their names under them, the one in use ringed with a tick
/// on it; the last, the owner's own colour, opens a picker under it ([`custom_accent_picker`]).
fn accent_circles(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let cur = app.ui.accent;
    let custom = app.ui.custom_accent;
    for (i, a) in crate::theme::Accent::ALL.into_iter().enumerate() {
        let name = accent_name(a);
        let ink = a.ink(t.dark, app.ui.high_contrast, custom);
        let is_custom = a == crate::theme::Accent::Custom;
        let disc_color = if is_custom { app.ui.custom_accent_color() } else { ink.accent };
        let tick_color = if is_custom { crate::theme::black_or_white_on(disc_color) } else { ink.on_accent };
        let (r, resp) = ui.allocate_exact_size(vec2(accent_circle_w(ui, name), ACCENT_CIRCLE_H), Sense::click());
        app.hit.add("optionAccent", i as u64, r);
        let on = a == cur;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
        let disc = pos2(r.center().x, r.min.y + 20.0);
        if is_custom && custom.is_none() && !on {
            // No colour of the owner's yet: a dashed ring with a plus.
            let n = 20;
            for k in 0..n {
                if k % 2 == 0 {
                    let a0 = std::f32::consts::TAU * k as f32 / n as f32;
                    let a1 = std::f32::consts::TAU * (k + 1) as f32 / n as f32;
                    ui.painter().line_segment(
                        [disc + 15.0 * vec2(a0.cos(), a0.sin()), disc + 15.0 * vec2(a1.cos(), a1.sin())],
                        Stroke::new(1.5, t.input_border),
                    );
                }
            }
            icons::paint(ui.painter(), Rect::from_center_size(disc, vec2(15.0, 15.0)), "plus", t.text_dim, t.text_dim);
        } else {
            ui.painter().circle_filled(disc, 16.0, disc_color);
        }
        if on {
            ui.painter().circle_stroke(disc, 19.0, Stroke::new(2.0, disc_color));
            let tick = [disc + vec2(-5.0, 0.0), disc + vec2(-1.5, 4.0), disc + vec2(5.0, -4.0)];
            ui.painter().add(egui::Shape::line(tick.to_vec(), Stroke::new(2.2, tick_color)));
        } else if resp.hovered() {
            ui.painter().circle_stroke(disc, 19.0, Stroke::new(1.5, t.border_strong));
        }
        ui.painter().text(pos2(r.center().x, r.max.y - 9.0), Align2::CENTER_CENTER, name, if on { semibold(12.0) } else { regular(12.0) }, t.text);
        if resp.has_focus() {
            ui.painter().rect_stroke(r, 6.0, Stroke::new(2.0, t.focus_ring), egui::StrokeKind::Inside);
        }
        if resp.clicked() {
            let _ = app.run("ui.accent", json!({"accent": a.code()}));
        }
        if is_custom {
            custom_accent_picker(app, ui, &resp);
        }
    }
}

/// What an accent is called, in the interface language.
fn accent_name(a: crate::theme::Accent) -> &'static str {
    match a {
        crate::theme::Accent::Blue => tl!("Blue"),
        crate::theme::Accent::Teal => tl!("Teal"),
        crate::theme::Accent::Violet => tl!("Violet"),
        crate::theme::Accent::Graphite => tl!("Graphite"),
        crate::theme::Accent::Custom => tl!("Custom color"),
    }
}

/// Options › Language: the interface's language, the clock, and spelling.
fn language_options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    language_option(app, ui);
    clock_option(app, ui);
    sub_heading(ui, tl!("Spelling"), t);
    spelling_options(app, ui, t);
}

/// The interface's language.
fn language_option(app: &mut MailApp, ui: &mut Ui) {
    row(ui, tl!("Language"), |ui| {
        // Each language by its own name, so the owner finds theirs whatever the window speaks.
        let name = |l: crate::i18n::Lang| l.picker_name();
        let auto = app.ui.language == crate::i18n::AUTO;
        let cur = app.language();
        let shown = if auto { tl!("Automatic").to_string() } else { name(cur) };
        egui::ComboBox::from_id_salt("opt_language").selected_text(shown).show_ui(ui, |ui| {
            if ui.selectable_label(auto, tl!("Automatic")).clicked() {
                let _ = app.run("ui.language", json!({"language": crate::i18n::AUTO}));
            }
            for l in crate::i18n::Lang::available() {
                if ui.selectable_label(!auto && l == cur, name(l)).clicked() {
                    let _ = app.run("ui.language", json!({"language": l.code()}));
                }
            }
        });
    });
}

/// How times are written.
fn clock_option(app: &mut MailApp, ui: &mut Ui) {
    row(ui, tl!("Clock"), |ui| {
        let (chosen, twelve) = (app.session.prefs.clock_chosen, app.session.prefs.twelve_hour);
        let now = (chosen == Some(true)).then_some(twelve);
        let name = |c: Option<bool>| match c {
            None => tl!("Automatic (the language's)"),
            Some(true) => tl!("12-hour (3:05 PM)"),
            Some(false) => tl!("24-hour (15:05)"),
        };
        egui::ComboBox::from_id_salt("opt_clock").selected_text(name(now)).show_ui(ui, |ui| {
            for (c, code) in [(None, "auto"), (Some(true), "12"), (Some(false), "24")] {
                if ui.selectable_label(c == now, name(c)).clicked() {
                    let _ = app.run("file.options", json!({"clock": code}));
                }
            }
        });
    });
}

/// Options › Mail: swiping, reading, replying, the list, downloading, sending, and Favorites.
fn mail_options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    message_options(app, ui);
    list_dates_option(app, ui, t);
    list_and_sending_options(app, ui);
    // (Whose Favorites the folder pane shows, for an account that signs in with Microsoft.)
    crate::favorites_sync::options(app, ui, t);
    crate::organisation::options(app, ui, t);
}

/// Swiping, reading, moving, replying and writing.
fn message_options(app: &mut MailApp, ui: &mut Ui) {
    let prefs = app.session.prefs.clone();
    let set = |app: &mut MailApp, params: serde_json::Value| {
        let _ = app.run("file.options", params);
    };
    ui.label(tl!("Swipe horizontally over a message to run its chosen action. On Windows, a horizontal mouse wheel can also trigger it."));
    for (direction, label, current) in
        [("left", tl!("Swipe to the left"), app.ui.swipe_left), ("right", tl!("Swipe to the right"), app.ui.swipe_right)]
    {
        row(ui, label, |ui| {
            let combo = egui::ComboBox::from_id_salt(("opt_swipe", direction)).selected_text(current.label()).show_ui(ui, |ui| {
                for action in crate::swipe::Action::ALL {
                    if ui.selectable_label(action == current, action.label()).clicked() {
                        let _ = app.run("ui.swipeAction", json!({"direction": direction, "action": action.code()}));
                    }
                }
            });
            combo.response.widget_info(|| {
                let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label);
                info.current_text_value = Some(current.label().to_string());
                info
            });
        });
    }
    let mut mark = prefs.mark_read_on_open;
    if toggle(ui, tl!("Mark a message as read when it is opened in the reading pane"), mark, "").1 {
        mark = !mark;
        set(app, json!({"markReadOnOpen": mark}));
    }
    row(ui, tl!("After moving or deleting"), |ui| {
        use mailcraft_engine::AfterRemoval;
        let label = |w: AfterRemoval| match w {
            AfterRemoval::Below => tl!("Go to the message below"),
            AfterRemoval::Above => tl!("Go to the message above"),
            AfterRemoval::Heading => tl!("Go on the way I was going"),
        };
        let current = prefs.after_removal;
        let combo = egui::ComboBox::from_id_salt("opt_after_removal").selected_text(label(current)).show_ui(ui, |ui| {
            for (w, code) in [(AfterRemoval::Heading, "heading"), (AfterRemoval::Below, "below"), (AfterRemoval::Above, "above")] {
                let mut choice = ui.selectable_label(w == current, label(w));
                if w == AfterRemoval::Heading {
                    choice = choice.on_hover_text(tl!("The message above after Up, below after Down; below after a click"));
                }
                if choice.clicked() {
                    set(app, json!({"afterRemoval": code}));
                }
            }
        });
        combo.response.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tl!("After moving or deleting"));
            info.current_text_value = Some(label(current).to_string());
            info
        });
    });
    // How long it stays in the pane first (#1757): greyed while nothing is marked.
    ui.add_enabled_ui(mark, |ui| {
        let label = tl!("Mark it as read");
        let when = |n: u32| if n == 0 { tl!("At once").to_string() } else { tln!(n, "After {n} second", "After {n} seconds") };
        row(ui, label, |ui| {
            let mut choices = vec![0u32, 2, 5, 10, 30, 60];
            if !choices.contains(&prefs.read_delay) {
                choices.push(prefs.read_delay);
                choices.sort_unstable();
            }
            let combo = egui::ComboBox::from_id_salt("opt_read_delay").selected_text(when(prefs.read_delay)).show_ui(ui, |ui| {
                for n in choices {
                    if ui.selectable_label(n == prefs.read_delay, when(n)).clicked() {
                        set(app, json!({"readDelay": n}));
                    }
                }
            });
            combo.response.widget_info(|| {
                let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, mark, label);
                info.current_text_value = Some(when(prefs.read_delay));
                info
            });
        });
    });
    let mut quote = prefs.quote_on_reply;
    if toggle(ui, tl!("Include the original message when replying"), quote, "").1 {
        quote = !quote;
        set(app, json!({"quoteOnReply": quote}));
    }
    let edit_original = prefs.edit_original;
    if toggle(ui, tl!("Edit the original message in replies and forwards as part of my text"), edit_original, "").1 {
        set(app, json!({"editOriginal": !edit_original}));
    }
    let lists = prefs.auto_lists;
    let tip = tl!("Typing * or - and a space at the start of a line starts a bulleted list, 1. or 1) a numbered one. Undo puts what you typed back.");
    if toggle(ui, tl!("Automatic bulleted and numbered lists"), lists, tip).1 {
        set(app, json!({"autoLists": !lists}));
    }
    let capitalize = prefs.auto_capitalize;
    let tip = tl!("Capitalizes after you finish typing a word. Undo restores what you typed.");
    if toggle(ui, tl!("Capitalize the first word of sentences"), capitalize, tip).1 {
        set(app, json!({"autoCapitalize": !capitalize}));
    }
    let in_window = app.ui.replies_in_window;
    let (switch, changed) = toggle(
        ui,
        tl!("Open new messages, replies and forwards in a new window"),
        in_window,
        tl!("Otherwise they start in the reading pane, where Pop Out moves them into a window of their own."),
    );
    app.hit.add("optionRepliesInWindow", 0, switch.rect);
    if changed {
        let _ = app.run("ui.repliesInWindow", json!({"value": !in_window}));
    }
    let tidy = app.ui.remove_tracking_codes;
    let tip = tl!(
        "Takes the known codes, such as utm_source, fbclid and gclid, off a link. A tracking link that goes through the sender's own server, or a security service's, still tells them of your click."
    );
    let (switch, changed) = toggle(ui, tl!("Remove tracking codes from links I open or copy"), tidy, tip);
    app.hit.add("optionRemoveTrackingCodes", 0, switch.rect);
    if changed {
        let _ = app.run("ui.removeTrackingCodes", json!({"value": !tidy}));
    }
}

/// How the message list writes a message's date.
fn list_dates_option(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    row(ui, tl!("Dates in the message list"), |ui| {
        use mailcraft_engine::ListDates;
        let (cur, today) = (app.session.prefs.list_dates, app.session.local_now());
        let example = |what: &str, shown: String| crate::i18n::fmt(what, &[("example", &shown)]);
        let day = crate::dates::numeric(today.date);
        let time = crate::dates::clock(today, app.session.prefs.twelve_hour);
        let name = |d: ListDates| match d {
            ListDates::Auto => tl!("Automatic (as short as possible)").to_string(),
            ListDates::Date => example(tl!("Whole date ({example})"), day.clone()),
            ListDates::DateTime => example(tl!("Whole date and time ({example})"), format!("{day} {time}")),
            // (Its sample is under the field.)
            ListDates::Custom => tl!("Custom").to_string(),
        };
        let combo = egui::ComboBox::from_id_salt("opt_list_dates").selected_text(name(cur)).show_ui(ui, |ui| {
            for (d, code) in [(ListDates::Auto, "auto"), (ListDates::Date, "date"), (ListDates::DateTime, "dateTime"), (ListDates::Custom, "custom")]
            {
                if ui.selectable_label(d == cur, name(d)).clicked() {
                    let _ = app.run("file.options", json!({"listDates": code}));
                }
            }
        });
        // (Its name for a screen reader, as in `choice_row`.)
        combo.response.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tl!("Dates in the message list"));
            info.current_text_value = Some(name(cur));
            info
        });
    });
    if app.session.prefs.list_dates == mailcraft_engine::ListDates::Custom {
        date_format_field(app, ui, t);
    }
}

/// The list's preview, how much is downloaded, and Undo Send's wait.
fn list_and_sending_options(app: &mut MailApp, ui: &mut Ui) {
    let prefs = app.session.prefs.clone();
    let set = |app: &mut MailApp, params: serde_json::Value| {
        let _ = app.run("file.options", params);
    };
    row(ui, tl!("Preview lines in the message list"), |ui| {
        egui::ComboBox::from_id_salt("opt_preview").selected_text(prefs.preview_lines.to_string()).show_ui(ui, |ui| {
            for n in 0u8..=3 {
                if ui.selectable_label(n == prefs.preview_lines, n.to_string()).clicked() {
                    set(app, json!({"previewLines": n}));
                }
            }
        });
    });
    row(ui, tl!("Messages to download per folder"), |ui| {
        egui::ComboBox::from_id_salt("opt_sync")
            .selected_text(if prefs.sync_limit == 0 { tl!("All").to_string() } else { prefs.sync_limit.to_string() })
            .show_ui(ui, |ui| {
                for n in [100u32, 500, 2000, 10_000, 0] {
                    if ui.selectable_label(n == prefs.sync_limit, if n == 0 { tl!("All").to_string() } else { n.to_string() }).clicked() {
                        set(app, json!({"syncLimit": n}));
                    }
                }
            })
            .response
            .on_hover_text(tl!("For IMAP accounts. Microsoft and Exchange server accounts keep mail by Mail to keep offline, in File › Info."));
    });
    // Undo Send (#950): how long a message waits in the Outbox after Send, so that it can still be taken back.
    row(ui, tl!("Wait before sending"), |ui| {
        let wait = |n: u8| match n {
            0 => tl!("Off").to_string(),
            // (A whole number of minutes from a minute on, #1799.)
            n if n >= 60 && n % 60 == 0 => tln!(u64::from(n / 60), "{n} minute", "{n} minutes"),
            n => tln!(u64::from(n), "{n} second", "{n} seconds"),
        };
        egui::ComboBox::from_id_salt("opt_wait_before_sending")
            .selected_text(wait(prefs.undo_send()))
            .show_ui(ui, |ui| {
                for n in mailcraft_engine::Prefs::UNDO_SEND_CHOICES {
                    if ui.selectable_label(n == prefs.undo_send(), wait(n)).clicked() {
                        let _ = app.run("sync.waitBeforeSending", json!({"seconds": n}));
                    }
                }
            })
            .response
            .on_hover_text(tl!("After Send, a message waits in the Outbox for this long and shows Undo. Off sends it with the next Send/Receive."));
    });
}

/// Pictures in mail, sender images, and what attachments show.
fn picture_options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    crate::reading::remote::options(app, ui, t);
    crate::sender_images::options(app, ui, t);
    crate::reading::attachment_pictures::options(app, ui);
    crate::attachment_preview::options(app, ui);
}

/// Remembering sign-ins.
fn remember_options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let mut remember = app.ui.remember_sign_in;
    let tip =
        tl!("Kept in the system's credential store, never in the mailbox or its settings. Without it you sign in again each time MailCraft starts.");
    if toggle(ui, tl!("Remember passwords and sign-ins on this computer"), remember, tip).1 {
        remember = !remember;
        let _ = app.run("ui.rememberSignIn", json!({"value": remember}));
    }
    // Said in the status bar once; kept in sight here for as long as the session lasts.
    if remember && let Some(trouble) = app.secrets_trouble {
        ui.label(egui::RichText::new(crate::store_trouble_notice(trouble)).color(t.text_dim));
    } else if let Some(said) = app.kept_notice() {
        ui.label(egui::RichText::new(said).color(t.text_dim));
        ui.horizontal(|ui| {
            if crate::widgets::quiet_button(ui, tl!("Remove Sign-ins"), true).clicked() {
                let _ = app.run("ui.rememberSignIn", json!({"value": false}));
            }
            // (For entries that aren't there any more, or in a store that is gone.)
            if crate::widgets::quiet_button(ui, tl!("Stop Tracking"), true).on_hover_text(crate::names_forgotten()).clicked() {
                let _ = app.run("ui.rememberSignIn", json!({"forgetNames": true}));
            }
        });
    }
}

/// How often MailCraft sends and receives by itself.
fn sync_minutes_option(app: &mut MailApp, ui: &mut Ui) {
    let minutes = app.session.prefs.sync_minutes;
    row(ui, tl!("Send and receive automatically"), |ui| {
        let label = |n: u32| match n {
            0 => tl!("Only when I ask").to_string(),
            1 => tl!("Every minute").to_string(),
            n => crate::i18n::fmt(tl!("Every {n} minutes"), &[("n", &n.to_string())]),
        };
        egui::ComboBox::from_id_salt("opt_sync_minutes").selected_text(label(minutes)).show_ui(ui, |ui| {
            for n in [1u32, 5, 15, 30, 60, 0] {
                if ui.selectable_label(n == minutes, label(n)).clicked() {
                    let _ = app.run("file.options", json!({"syncMinutes": n}));
                }
            }
        });
    });
}

/// The application IDs Microsoft and Google know this installation by.
fn application_id_options(app: &mut MailApp, ui: &mut Ui) {
    row(ui, tl!("Microsoft application ID"), |ui| {
        // What Microsoft knows this installation by when an account signs in on its page; an
        // identifier from an app registration, not a secret.
        let built_in = !app.services.microsoft_client_id.is_empty();
        let mut id = app.ui.microsoft_client_id.clone();
        let hint = if built_in { tl!("The one this build came with") } else { tl!("Needed for Outlook.com and Microsoft 365 accounts") };
        let edit = egui::TextEdit::singleline(&mut id).hint_text(hint).desired_width(340.0);
        if crate::text_menu::field(ui.add(edit)).changed() {
            let _ = app.execute("ui.microsoftClientId", json!({"value": id.trim()}));
        }
    });
    row(ui, tl!("Google Desktop application ID"), |ui| {
        let mut id = app.ui.google_client_id.clone();
        let hint = if app.services.google_client_id.is_empty() {
            tl!("Waiting for MailCraft's Google registration")
        } else {
            tl!("The one this build came with")
        };
        if ui.add(egui::TextEdit::singleline(&mut id).hint_text(hint).desired_width(300.0)).changed() {
            let _ = app.execute("ui.googleClientId", json!({"value": id.trim()}));
        }
    });
}

/// Options › Calendar: the week, working hours, reminders, the time scale, week numbers,
/// invitations, and time zones.
fn calendar_options(app: &mut MailApp, ui: &mut Ui) {
    let prefs = app.session.prefs.clone();
    let set = |app: &mut MailApp, params: serde_json::Value| {
        let _ = app.run("file.options", params);
    };
    row(ui, tl!("Week starts on"), |ui| {
        egui::ComboBox::from_id_salt("opt_week").selected_text(tl!(prefs.week_start.name())).show_ui(ui, |ui| {
            for d in Weekday::ALL {
                if ui.selectable_label(d == prefs.week_start, tl!(d.name())).clicked() {
                    set(app, json!({"weekStart": d.name()}));
                }
            }
        });
    });
    row(ui, tl!("Working hours"), |ui| {
        let hour = |h: u8| crate::dates::time(h % 24, 0, prefs.twelve_hour);
        egui::ComboBox::from_id_salt("opt_work_start").selected_text(hour(prefs.work_start)).show_ui(ui, |ui| {
            for h in 0u8..prefs.work_end.min(23) {
                if ui.selectable_label(h == prefs.work_start, hour(h)).clicked() {
                    set(app, json!({"workStart": h}));
                }
            }
        });
        ui.label("–");
        egui::ComboBox::from_id_salt("opt_work_end").selected_text(hour(prefs.work_end)).show_ui(ui, |ui| {
            for h in (prefs.work_start + 1)..=24 {
                if ui.selectable_label(h == prefs.work_end, hour(h)).clicked() {
                    set(app, json!({"workEnd": h}));
                }
            }
        });
    });
    // (The mailbox's own working hours are the ones in effect unless this says otherwise.)
    crate::calendar_view::work_hours_option(app, ui);
    row(ui, tl!("Reminder for new appointments"), |ui| {
        let label = |m: Option<u32>| match m {
            None => tl!("None").to_string(),
            Some(0) => tl!("At start time").to_string(),
            Some(m) => crate::dates::duration(i64::from(m)),
        };
        egui::ComboBox::from_id_salt("opt_reminder").selected_text(label(prefs.default_reminder)).show_ui(ui, |ui| {
            for m in [None, Some(0u32), Some(5), Some(10), Some(15), Some(30), Some(60)] {
                if ui.selectable_label(m == prefs.default_reminder, label(m)).clicked() {
                    set(app, json!({"defaultReminder": m}));
                }
            }
        });
    });
    row(ui, tl!("Time scale"), |ui| {
        // What one row of the calendar's hours stands for.
        let current = mailcraft_engine::cmd::calendar_extra::time_scale(&app.session);
        let label = |minutes: u8| tln!(minutes, "{n} minute", "{n} minutes");
        egui::ComboBox::from_id_salt("opt_time_scale").selected_text(label(current)).show_ui(ui, |ui| {
            for minutes in mailcraft_engine::cmd::calendar_extra::TIME_SCALES {
                if ui.selectable_label(minutes == current, label(minutes)).clicked() {
                    let _ = app.run("view.timeScale", json!({"minutes": minutes}));
                }
            }
        });
    });
    let mut numbers = prefs.week_numbers;
    if toggle(ui, tl!("Show week numbers in the Month view and the date navigator"), numbers, "").1 {
        numbers = !numbers;
        let _ = app.run("view.weekNumbers", json!({"value": numbers}));
    }
    crate::reading::invitation_options(app, ui);
    time_zones(app, ui, &prefs);
}

/// The time zone the calendar is shown in, and a second one for its time bar, each with a label
/// for the bar: this computer's own zone unless another is chosen, as in Outlook's options.
fn time_zones(app: &mut MailApp, ui: &mut Ui, prefs: &mailcraft_engine::Prefs) {
    use mailcraft_time::Zone;
    // What is typed into a zone's list, kept from frame to frame.
    let typed = |ui: &Ui, key: &str| ui.data(|data| data.get_temp::<String>(egui::Id::unique(key))).unwrap_or_default();
    let keep = |ui: &Ui, key: &str, text: String| ui.data_mut(|data| data.insert_temp(egui::Id::unique(key), text));
    let label = |ui: &mut Ui, text: &str| {
        let mut text = text.to_string();
        let field = egui::TextEdit::singleline(&mut text).hint_text(tl!("Label")).desired_width(80.0).char_limit(24);
        crate::text_menu::field(ui.add(field)).changed().then_some(text)
    };
    let follows = Zone::named(&prefs.time_zone).is_none();
    row(ui, tl!("Time zone"), |ui| {
        if let Some(text) = label(ui, &prefs.zone_label) {
            let _ = app.run("view.timeZone", json!({"label": text}));
        }
        let mut query = typed(ui, "opt_zone_query");
        if let Some(zone) = crate::zones::picker(ui, egui::Id::unique("opt_zone"), &app.session, app.session.zone(), &mut query, 250.0) {
            let _ = app.run("view.timeZone", json!({"zone": zone.id()}));
        }
        keep(ui, "opt_zone_query", query);
        let mut own = follows;
        if ui.checkbox(&mut own, tl!("This computer's, wherever it goes")).changed() {
            // (Unticked, the calendar stays in the zone it is in now, wherever the computer goes.)
            let zone = if own { serde_json::Value::Null } else { json!(app.session.zone().id()) };
            let _ = app.run("view.timeZone", json!({"zone": zone}));
        }
    });
    let second = mailcraft_engine::cmd::zones::second_zone(&app.session);
    row(ui, tl!("Second time zone"), |ui| {
        let mut shown = second.is_some();
        if ui.checkbox(&mut shown, tl!("Show in the time bar")).changed() {
            let zone = if shown { json!("UTC") } else { serde_json::Value::Null };
            let _ = app.run("view.timeZone", json!({"second": zone}));
        }
        let Some(second) = second else { return };
        if let Some(text) = label(ui, &prefs.second_zone_label) {
            let _ = app.run("view.timeZone", json!({"secondLabel": text}));
        }
        let mut query = typed(ui, "opt_second_zone_query");
        if let Some(zone) = crate::zones::picker(ui, egui::Id::unique("opt_second_zone"), &app.session, second, &mut query, 250.0) {
            let _ = app.run("view.timeZone", json!({"second": zone.id()}));
        }
        keep(ui, "opt_second_zone_query", query);
    });
}

/// Everyone who has worked on MailCraft, on GitHub.
pub(crate) const CONTRIBUTORS_LINK: &str = "https://github.com/UCSLabs/mailcraft/graphs/contributors";

/// The line of About that credits the people who made the program: a link to the project's
/// contributors, shown as where it leads, in one piece.
pub(crate) fn contributors(ui: &mut Ui) {
    crate::rtl::line_wrapped(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(tl!("Made by its contributors:"));
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        let shown = CONTRIBUTORS_LINK.trim_start_matches("https://");
        if ui.link(shown).on_hover_text(CONTRIBUTORS_LINK).clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(CONTRIBUTORS_LINK));
        }
    });
}

fn about(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    heading(ui, tl!("About MailCraft"), t);
    ui.label(egui::RichText::new(crate::i18n::fmt(tl!("Version {version}"), &[("version", env!("CARGO_PKG_VERSION"))])).color(t.text_dim));
    ui.label(tl!(
        "Mail, calendar, people and tasks, written from scratch in Rust. It runs natively on macOS, Windows, Linux and BSD, and in the browser."
    ));
    ui.label(tl!("Open source under the MIT License or the Apache License 2.0, at your option."));
    if app.services.update_check.is_some() {
        section(ui, tl!("Updates"), t);
        crate::updates::about(app, ui, t);
    }
    section(ui, tl!("Contributors"), t);
    contributors(ui);
    if crate::widgets::quiet_button(ui, tl!("Show Contributors"), true).clicked() {
        app.ui.backstage = false;
        let _ = app.run("ui.dialog", json!({"name": "contributors"}));
    }
    section(ui, tl!("What it is made of"), t);
    ui.label(tl!("The interface fonts are Figtree, Inter, Source Sans 3 and JetBrains Mono (SIL Open Font License 1.1). Every icon is drawn in code and is original work. No artwork, fonts or text from other mail programs are included."));
    section(ui, tl!("Your mail stays yours"), t);
    ui.label(tl!("Messages are shown without running anything in them, and the pictures a message keeps on the web are downloaded only when you ask. Passwords are kept in memory only while the app is open."));
    section(ui, tl!("Scripts and agents"), t);
    let parity = mailcraft_engine::catalog::parity(&app.session.registry);
    ui.label(crate::i18n::fmt(
        tl!("Everything the interface does is a command: {commands} of them, covering {percent}% of the feature catalog. The command line, the control channel and the MCP server run the same commands."),
        &[("commands", &parity["commands"].to_string()), ("percent", &parity["percent"].to_string())],
    ));
    if crate::widgets::quiet_button(ui, tl!("Search Commands"), true).clicked() {
        app.ui.backstage = false;
        let _ = app.run("ui.dialog", json!({"name": "commands"}));
    }
}

#[cfg(test)]
#[path = "options_pages_tests.rs"]
mod options_pages_tests;

#[cfg(test)]
#[path = "info_cards_tests.rs"]
mod info_cards_tests;
