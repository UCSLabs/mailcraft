// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Mac interface style (`ui.interfaceStyle`): in Mail, one toolbar over the reading pane
//! instead of the title row and the ribbon, a title and a count over the message list, and the
//! way to the other modules at the foot of the sidebar. Everything here runs the same commands
//! as the classic window; only what is drawn differs. Calendar, People and Tasks keep the
//! classic chrome. Icons are the project's own ([`icons`]).

use egui::{Color32, Rect, Sense, Stroke, Ui, pos2, vec2};
use mailcraft_engine::{Filter, Module, Pane, SortBy};
use serde_json::json;

use crate::theme::{Tokens, paint_clipped, regular, semibold};
use crate::{MailApp, icons, ribbon};

/// The toolbar's and the list header's height, one line across the window.
pub(crate) const BAR_H: f32 = 52.0;
/// The least room the search box keeps at the toolbar's right.
const SEARCH_MIN: f32 = 220.0;
const SEARCH_MAX: f32 = 340.0;

/// Whether the window is drawn the Mac way now: the owner chose it and Mail is in front.
pub(crate) fn in_use(app: &MailApp) -> bool {
    app.ui.mac_interface && app.session.view.module == Module::Mail
}

/// Whether the status bar has something that must be seen: a message just said, work under way,
/// or a state the owner has to know of.
pub(crate) fn has_news(app: &MailApp, ctx: &egui::Context) -> bool {
    app.status_msg.as_ref().is_some_and(|(_, at)| crate::now_ms() - at < 6000.0)
        || app.offline()
        || app.has_sync_problems()
        || app.syncing()
        || app.signing_in()
        || app.approving()
        || !app.fetching.progress.is_empty()
        || app.saving_text().is_some()
        || app.update_ready().is_some()
        || !app.auto_replies_on().is_empty()
        || app.ews_to_sign_in().is_some()
        || crate::opening::ahead_label(app).is_some()
        || crate::send_later::status_text(app, ctx).is_some()
}

/// Whether the window's own title bar is put away and its three buttons are drawn here: the Mac
/// style, where the system doesn't already draw them into the content (macOS) or there is no
/// window to speak of (the browser).
pub(crate) fn own_chrome(app: &MailApp) -> bool {
    app.ui.mac_interface && !app.integrated_titlebar && cfg!(not(target_arch = "wasm32"))
}

/// Takes the system's title bar away (or gives it back), draws close, minimise and maximise at
/// the top left, and lets the bare window be resized by its edges.
pub(crate) fn window_chrome(app: &mut MailApp, ctx: &egui::Context) {
    let own = own_chrome(app);
    let key = egui::Id::NULL.with("mac_undecorated");
    if ctx.data(|d| d.get_temp::<bool>(key)).unwrap_or(false) != own {
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!own));
        ctx.data_mut(|d| d.insert_temp(key, own));
    }
    if !own {
        return;
    }
    let screen = ctx.content_rect();
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    egui::Area::new(egui::Id::unique("mac_lights")).order(egui::Order::Foreground).fixed_pos(screen.min + vec2(12.0, 12.0)).show(ctx, |ui| {
        let (row, _) = ui.allocate_exact_size(vec2(56.0, 16.0), Sense::hover());
        let hovered = ui.rect_contains_pointer(row);
        let ink = Color32::from_black_alpha(150);
        for (i, (fill, tip)) in [
            (Color32::from_rgb(255, 95, 87), tl!("Close")),
            (Color32::from_rgb(254, 188, 46), tl!("Minimize")),
            (Color32::from_rgb(40, 200, 64), tl!("Maximize")),
        ]
        .into_iter()
        .enumerate()
        {
            let c = pos2(row.min.x + 8.0 + 20.0 * i as f32, row.center().y);
            let resp = ui.interact(Rect::from_center_size(c, vec2(16.0, 16.0)), ui.scope_id().with(("light", i)), Sense::click());
            ui.painter().circle_filled(c, 6.0, fill);
            if hovered {
                let line = |a: egui::Vec2, b: egui::Vec2| ui.painter().line_segment([c + a, c + b], Stroke::new(1.2, ink));
                match i {
                    0 => {
                        line(vec2(-2.5, -2.5), vec2(2.5, 2.5));
                        line(vec2(-2.5, 2.5), vec2(2.5, -2.5));
                    }
                    1 => {
                        line(vec2(-3.0, 0.0), vec2(3.0, 0.0));
                    }
                    _ => {
                        line(vec2(-3.0, 0.0), vec2(3.0, 0.0));
                        line(vec2(0.0, -3.0), vec2(0.0, 3.0));
                    }
                }
            }
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            if resp.on_hover_text(tip).clicked() {
                ui.ctx().send_viewport_cmd(match i {
                    0 => egui::ViewportCommand::Close,
                    1 => egui::ViewportCommand::Minimized(true),
                    _ => egui::ViewportCommand::Maximized(!maximized),
                });
            }
        }
    });
    if maximized {
        return;
    }
    if app.translucent {
        let line = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("mac_outline")));
        let edge = Stroke::new(1.0, Color32::from_black_alpha(45));
        line.rect_stroke(screen, f32::from(CORNER), edge, egui::StrokeKind::Inside);
    }
    let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    use egui::viewport::ResizeDirection as Edge;
    const GRIP: f32 = 5.0;
    let (left, right) = (p.x < screen.min.x + GRIP, p.x > screen.max.x - GRIP);
    let (top, bottom) = (p.y < screen.min.y + GRIP, p.y > screen.max.y - GRIP);
    let (edge, cursor) = match (left, right, top, bottom) {
        (true, _, true, _) => (Edge::NorthWest, egui::CursorIcon::ResizeNorthWest),
        (_, true, true, _) => (Edge::NorthEast, egui::CursorIcon::ResizeNorthEast),
        (true, _, _, true) => (Edge::SouthWest, egui::CursorIcon::ResizeSouthWest),
        (_, true, _, true) => (Edge::SouthEast, egui::CursorIcon::ResizeSouthEast),
        (true, ..) => (Edge::West, egui::CursorIcon::ResizeWest),
        (_, true, ..) => (Edge::East, egui::CursorIcon::ResizeEast),
        (_, _, true, _) => (Edge::North, egui::CursorIcon::ResizeNorth),
        (_, _, _, true) => (Edge::South, egui::CursorIcon::ResizeSouth),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(edge));
    }
}

/// Dragging an empty part of a bar moves the window where the title bar is part of it (macOS).
fn drags_window(app: &MailApp, ui: &Ui, rect: Rect, salt: &str) {
    if (app.integrated_titlebar || own_chrome(app)) && ui.interact(rect, ui.scope_id().with(salt), Sense::click_and_drag()).drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
}

/// The Mac style's own words for the standard folders, in a language other than English. A folder
/// the owner named keeps its name.
pub(crate) fn folder_name(f: &mailcraft_model::Folder, shown: String) -> String {
    use mailcraft_model::FolderKind as Kind;
    if crate::i18n::current() == crate::i18n::Lang::English || shown == f.name {
        return shown;
    }
    match f.kind {
        Kind::Inbox => tl!("Incoming").to_string(),
        Kind::Sent => tl!("Sent Mail").to_string(),
        Kind::Deleted => tl!("Wastebasket").to_string(),
        _ => shown,
    }
}

/// The height of a capsule in the toolbar, and of the buttons in it.
const PILL_H: f32 = 30.0;
const PILL_BUTTON: f32 = 28.0;

/// A capsule holding a group of toolbar buttons: the shape the reference window gives them.
fn capsule(ui: &Ui, rect: Rect) {
    let t = Tokens::get(ui.ctx());
    ui.painter().rect(rect, rect.height() / 2.0, t.pill_quiet, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
}

/// A button inside a capsule: round, with a wash under the pointer. `on` fills it with the
/// accent (a flag set).
fn pill_button(app: &mut MailApp, ui: &mut Ui, rect: Rect, icon: &str, tip: &str, enabled: bool, on: bool, key: &str) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let resp = ui.interact(rect, ui.scope_id().with(("mac_button", key)), if enabled { Sense::click() } else { Sense::hover() });
    app.hit.add("macToolbar", ribbon::hit_id(key), rect);
    if on {
        ui.painter().circle_filled(rect.center(), rect.height() / 2.0, t.accent);
    } else if enabled && resp.hovered() {
        ui.painter().rect_filled(rect.shrink2(vec2(0.0, 2.0)), 12.0, if resp.is_pointer_button_down_on() { t.pressed } else { t.hover });
    }
    let ink = if on {
        Color32::WHITE
    } else if enabled {
        t.icon
    } else {
        t.text_disabled
    };
    if !icon.is_empty() {
        icons::paint(ui.painter(), Rect::from_center_size(rect.center(), vec2(16.0, 16.0)), icon, ink, ink);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    resp.on_hover_text(tip)
}

/// At the top right of the folder pane, level with the window's buttons: the round button that
/// puts the pane away.
pub(crate) fn sidebar_toggle(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let pane = ui.max_rect();
    let at = Rect::from_min_size(pos2(pane.max.x - 14.0 - PILL_H, pane.min.y + (BAR_H - PILL_H) / 2.0), vec2(PILL_H, PILL_H));
    ui.painter().circle(at.center(), PILL_H / 2.0, t.pill_quiet, Stroke::new(1.0, t.border));
    if pill_button(app, ui, at, "folderPane", tl!("Hide the folder pane"), true, false, "mac.sidebar").clicked() {
        let _ = app.run("view.folderPane", json!({"value": false}));
    }
}

/// The toolbar: what is done with a message, where to move it, and the search box.
pub(crate) fn toolbar(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let radius = corners(app, ui.ctx(), [false, true, false, false]);
    egui::Panel::top("mac_toolbar").exact_size(BAR_H).show_separator_line(false).frame(egui::Frame::NONE.fill(t.lane).corner_radius(radius)).show(
        ui,
        |ui| {
            let r = ui.max_rect();
            drags_window(app, ui, r, "mac_toolbar_drag");
            let search_w = (r.width() * 0.34).clamp(SEARCH_MIN, SEARCH_MAX).min((r.width() - 16.0).max(0.0));
            let search = Rect::from_min_size(pos2(r.max.x - 18.0 - search_w, r.center().y - PILL_H / 2.0), vec2(search_w, PILL_H));
            let limit = search.min.x - 12.0;
            // The groups: (icon, tip, command) for each button of a capsule, with the capsule's
            // extra room at its right for a menu arrow.
            let groups: [&[(&str, &str, &str)]; 3] = [
                &[("mail", tl!("Unread/Read"), "mail.toggleRead")],
                &[
                    ("reply", tl!("Reply"), "mail.reply"),
                    ("replyAll", tl!("Reply All"), "mail.replyAll"),
                    ("forward", tl!("Forward"), "mail.forward"),
                ],
                &[("archive", tl!("Archive"), "mail.archive"), ("delete", tl!("Delete"), "mail.delete"), ("junk", tl!("Junk"), "mail.junk")],
            ];
            const GAP: f32 = 6.0;
            let widths: Vec<f32> = groups.iter().map(|g| g.len() as f32 * PILL_BUTTON + 6.0).collect();
            let (move_w, flag_w) = (54.0, 64.0);
            let total: f32 = widths.iter().sum::<f32>() + move_w + flag_w + GAP * 4.0;
            let mut x = (r.min.x + (limit - r.min.x - total) / 2.0).max(r.min.x + 8.0);
            let top = r.center().y - PILL_H / 2.0;
            if x + total <= limit + 1.0 {
                for (group, w) in groups.iter().zip(&widths) {
                    capsule(ui, Rect::from_min_size(pos2(x, top), vec2(*w, PILL_H)));
                    let mut bx = x + 3.0;
                    for (icon, tip, command) in group.iter() {
                        let at = Rect::from_min_size(pos2(bx, top + 1.0), vec2(PILL_BUTTON, PILL_BUTTON));
                        let enabled = app.enabled(command);
                        if pill_button(app, ui, at, icon, tip, enabled, false, command).clicked() {
                            let _ = app.run(command, json!({}));
                        }
                        bx += PILL_BUTTON;
                    }
                    x += w + GAP;
                }
                // Move to: the folder and a menu arrow, in a capsule of its own.
                {
                    let at = Rect::from_min_size(pos2(x, top), vec2(move_w, PILL_H));
                    capsule(ui, at);
                    let enabled = app.enabled("mail.move");
                    let resp = pill_button(app, ui, at.shrink2(vec2(2.0, 1.0)), "folder", tl!("Move to…"), enabled, false, "mac.move");
                    let ink = if enabled { t.icon } else { t.text_disabled };
                    icons::paint(ui.painter(), Rect::from_center_size(pos2(at.max.x - 13.0, at.center().y), vec2(12.0, 12.0)), "dropdown", ink, ink);
                    if enabled {
                        egui::Popup::menu(&resp).show(|ui| ribbon::menu_contents(ui, app, ribbon::Menu::MoveMessages));
                    }
                    x += move_w + GAP;
                }
                // The flag, filled when it is set, with the follow-up menu at its side.
                {
                    let at = Rect::from_min_size(pos2(x, top), vec2(flag_w, PILL_H));
                    capsule(ui, at);
                    let enabled = app.enabled("mail.toggleFlag");
                    let flagged = enabled
                        && app
                            .session
                            .selected_alone_now()
                            .first()
                            .and_then(|id| app.session.mailbox.message(*id))
                            .is_some_and(|m| m.flag == mailcraft_model::FlagStatus::Flagged);
                    let button = Rect::from_min_size(pos2(at.min.x + 3.0, top + 1.0), vec2(PILL_BUTTON, PILL_BUTTON));
                    if pill_button(app, ui, button, "flag", tl!("Flag for follow-up"), enabled, flagged, "mail.toggleFlag").clicked() {
                        let _ = app.run("mail.toggleFlag", json!({}));
                    }
                    let more = Rect::from_min_size(pos2(at.min.x + 33.0, top + 1.0), vec2(PILL_BUTTON - 2.0, PILL_BUTTON));
                    let resp = pill_button(app, ui, more, "dropdown", tl!("Follow Up"), enabled, false, "mac.followUp");
                    if enabled {
                        egui::Popup::menu(&resp).show(|ui| ribbon::menu_contents(ui, app, ribbon::Menu::FollowUp));
                    }
                }
            }
            crate::chrome::search_box(app, ui, search);
        },
    );
}

/// Over the message list: the folder in view and its account, how much is in it, and the button
/// that filters and arranges the list.
pub(crate) fn list_header(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), BAR_H), Sense::hover());
    drags_window(app, ui, r, "mac_header_drag");

    let folder = app.session.view.folder;
    let title = {
        let mb = &app.session.mailbox;
        match (mailcraft_engine::unified::of(&app.session), mb.folder(folder)) {
            (Some(kind), _) => crate::nav::unified_name(kind).to_string(),
            (None, Some(f)) => match mb.account(f.account) {
                Some(a) => format!("{} — {}", crate::nav::folder_name(f), crate::nav::account_label(a)),
                None => crate::nav::folder_name(f).to_string(),
            },
            (None, None) => tl!("Mailbox").to_string(),
        }
    };
    let counts = app.session.folder_counts();
    let held = counts.folder(folder);
    let (total, unread) = (held.total, held.unread);
    let messages = crate::i18n::fmt(&tln!(total, "{n} message", "{n} messages"), &[("n", &total.to_string())]);
    let said = if unread == 0 {
        messages
    } else {
        format!("{messages}, {}", crate::i18n::fmt(&tln!(unread, "{n} unread", "{n} unread"), &[("n", &unread.to_string())]))
    };

    // At the right: a capsule with the filter and the other list settings, then New Email in a
    // circle of its own.
    let compose_at = Rect::from_center_size(pos2(r.max.x - 22.0, r.center().y), vec2(PILL_H, PILL_H));
    let capsule_at = Rect::from_min_size(pos2(compose_at.min.x - 4.0 - 64.0, r.center().y - PILL_H / 2.0), vec2(64.0, PILL_H));
    let width = (capsule_at.min.x - r.min.x - 22.0).max(0.0);
    paint_clipped(ui.painter(), pos2(r.min.x + 14.0, r.min.y + 20.0), width, &title, semibold(13.0), t.text);
    paint_clipped(ui.painter(), pos2(r.min.x + 14.0, r.min.y + 35.0), width, &said, regular(11.0), t.text_dim);

    let filter = app.session.view.filter;
    capsule(ui, capsule_at);
    let filter_at = Rect::from_min_size(pos2(capsule_at.min.x + 3.0, capsule_at.min.y + 1.0), vec2(PILL_BUTTON, PILL_BUTTON));
    let resp = pill_button(app, ui, filter_at, "filter", tl!("Filter and Sort"), true, filter != Filter::All, "mac.filter");
    app.hit.add("listSort", 0, filter_at);
    let sort = app.session.view.sort;
    egui::Popup::menu(&resp).show(|ui| {
        ui.set_min_width(180.0);
        for f in Filter::ALL {
            crate::widgets::mi_check(ui, app, f.label(), f == filter, "view.filter", json!({"value": f}));
        }
        ui.separator();
        for s in SortBy::ALL {
            crate::widgets::mi_check(ui, app, s.label(), s == sort, "view.sort", json!({"by": s}));
        }
        ui.separator();
        crate::widgets::mi(ui, app, "Reverse Sort", "view.reverseSort", json!({}));
    });
    let more_at = Rect::from_min_size(pos2(filter_at.max.x, filter_at.min.y), vec2(PILL_BUTTON, PILL_BUTTON));
    let more = pill_button(app, ui, more_at, "more", tl!("More"), true, false, "mac.more");
    egui::Popup::menu(&more).show(|ui| {
        ui.set_min_width(180.0);
        let conv = app.session.view.conversations;
        crate::widgets::mi_check(ui, app, "Show as Conversations", conv, "view.conversations", json!({}));
        ui.separator();
        let pane = app.session.view.reading_pane;
        for (label, value, on) in [
            ("Reading pane on the right", "right", pane == Pane::Right),
            ("Reading pane at the bottom", "bottom", pane == Pane::Bottom),
            ("Reading pane off", "off", pane == Pane::Off),
        ] {
            crate::widgets::mi_check(ui, app, label, on, "view.readingPane", json!({"value": value}));
        }
        ui.separator();
        crate::widgets::mi(ui, app, "Send/Receive All Folders", "ui.sync", json!({}));
        crate::widgets::mi(ui, app, "Calendar", "view.calendar", json!({}));
        crate::widgets::mi(ui, app, "People", "view.people", json!({}));
        crate::widgets::mi(ui, app, "Tasks", "view.tasks", json!({}));
        crate::widgets::mi(ui, app, "Options", "ui.backstage", json!({"value": true, "page": "options"}));
    });
    ui.painter().circle(compose_at.center(), PILL_H / 2.0, t.pill_quiet, Stroke::new(1.0, t.border));
    let enabled = app.enabled("mail.new");
    if pill_button(app, ui, compose_at, "compose", tl!("New Email"), enabled, false, "mail.new").clicked() {
        let _ = app.run("mail.new", json!({}));
    }
}

/// The bottom corners of a bar along the window's foot.
pub(crate) fn foot_corners(app: &MailApp, ctx: &egui::Context) -> egui::CornerRadius {
    let r = corners(app, ctx, [true, true, false, false]).nw;
    egui::CornerRadius { nw: 0, ne: 0, sw: r, se: r }
}

/// How round the see-through window's corners are: what Blur my Shell rounds its blur by as shipped.
const CORNER: u8 = 14;

/// The corners a pane at the window's edge rounds off, `[nw, ne, sw, se]` saying which of the
/// window's it holds. Square in a window that isn't see-through or fills the screen.
pub(crate) fn corners(app: &MailApp, ctx: &egui::Context, [nw, ne, sw, se]: [bool; 4]) -> egui::CornerRadius {
    let (maximized, full) = ctx.input(|i| (i.viewport().maximized.unwrap_or(false), i.viewport().fullscreen.unwrap_or(false)));
    if !app.translucent || !in_use(app) || maximized || full {
        return egui::CornerRadius::ZERO;
    }
    let at = |held: bool| if held { CORNER } else { 0 };
    // (A bar along the window's foot holds the bottom corners itself.)
    let foot = !has_news(app, ctx);
    egui::CornerRadius { nw: at(nw), ne: at(ne), sw: at(sw && foot), se: at(se && foot) }
}

fn formatting_id() -> egui::Id {
    egui::Id::unique("mailcraft-mac-formatting")
}

/// Whether the owner asked for the formatting tools of a message window ("Aa").
pub(crate) fn formatting_shown(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(formatting_id())).unwrap_or(false)
}

/// The height of the title bar of a message being written.
pub(crate) const COMPOSE_BAR_H: f32 = 46.0;
/// The size the message window opens at, over the window.
const COMPOSE_SIZE: egui::Vec2 = vec2(836.0, 700.0);

/// The fill of the title bar of a message being written, and of the window's own toolbar.
fn bar_fill(t: &Tokens) -> Color32 {
    if t.dark { Color32::from_rgb(0x2B, 0x2B, 0x2B) } else { Color32::from_rgb(0xF6, 0xF6, 0xF6) }
}

/// The message being written, as a window floating over the main one (836 × 700, as far as the
/// room goes), not shown in the reading pane. Nothing here is modal: the window behind keeps
/// working.
pub(crate) fn compose_overlay(app: &mut MailApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let t = Tokens::get(&ctx);
    let screen = ctx.content_rect();
    let size = vec2((COMPOSE_SIZE.x).min(screen.width() * 0.92), (COMPOSE_SIZE.y).min(screen.height() * 0.90))
        .max(vec2(480.0_f32.min(screen.width()), 360.0_f32.min(screen.height())));
    let at = pos2(screen.center().x - size.x / 2.0, (screen.center().y - size.y / 2.0).max(screen.min.y));
    let compose = app.session.compose_id();
    egui::Area::new(egui::Id::unique("mac_compose_window")).order(egui::Order::Foreground).fixed_pos(at).show(&ctx, |ui| {
        let frame = egui::Frame::NONE
            .fill(t.lane)
            .stroke(Stroke::new(1.0, if t.dark { Color32::from_black_alpha(190) } else { Color32::from_black_alpha(46) }))
            .corner_radius(10.0)
            .shadow(egui::Shadow { offset: [0, 24], blur: 64, spread: 0, color: Color32::from_black_alpha(if t.dark { 165 } else { 56 }) });
        frame.show(ui, |ui| {
            ui.set_min_size(size);
            ui.set_max_size(size);
            ui.push_id(("compose", compose), |ui| crate::compose::show(app, ui));
        });
    });
}

/// The window's three buttons, drawn small at the top left of a message window.
fn lights(app: &mut MailApp, ui: &mut Ui, bar: Rect) {
    let hovered = ui.rect_contains_pointer(Rect::from_min_size(bar.min + vec2(10.0, 0.0), vec2(70.0, bar.height())));
    let ink = Color32::from_black_alpha(150);
    for (i, (fill, tip, command)) in [
        (Color32::from_rgb(255, 95, 87), tl!("Close"), Some("compose.close")),
        (Color32::from_rgb(254, 188, 46), tl!("Minimize"), None),
        (Color32::from_rgb(40, 200, 64), tl!("Maximize"), None),
    ]
    .into_iter()
    .enumerate()
    {
        let c = pos2(bar.min.x + 20.0 + 20.0 * i as f32, bar.center().y);
        let resp = ui.interact(
            Rect::from_center_size(c, vec2(16.0, 16.0)),
            ui.scope_id().with(("compose_light", i)),
            if command.is_some() { Sense::click() } else { Sense::hover() },
        );
        ui.painter().circle(c, 6.0, fill, Stroke::new(0.5, Color32::from_black_alpha(50)));
        if hovered && i == 0 {
            let line = |a: egui::Vec2, b: egui::Vec2| ui.painter().line_segment([c + a, c + b], Stroke::new(1.2, ink));
            line(vec2(-2.5, -2.5), vec2(2.5, 2.5));
            line(vec2(-2.5, 2.5), vec2(2.5, -2.5));
        }
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, command.is_some(), tip));
        if let Some(command) = command
            && resp.on_hover_text(tip).clicked()
        {
            let _ = app.run(command, json!({}));
        }
    }
}

/// The reference's `--border-subtle` over the window: 9 % of white on the dark one, of black on the light one.
pub(crate) fn subtle_rule(t: &Tokens) -> Color32 {
    if t.dark { Color32::from_rgb(0x32, 0x32, 0x32) } else { Color32::from_rgb(0xE8, 0xE8, 0xE8) }
}

/// The width of a pill (the reference's `mac-select`): 10 px before the label, 8 after it, the
/// 17 px blue box and 4 px after that; at least `least`.
pub(crate) fn select_width(ui: &Ui, text: &str, font: f32, least: f32) -> f32 {
    let t = Tokens::get(ui.ctx());
    (ui.painter().layout_no_wrap(text.to_owned(), regular(font), t.text).size().x + 10.0 + 8.0 + 17.0 + 4.0).max(least)
}

/// A pill with a label and the blue selection arrows at its end, as the reference draws its
/// selects: `at` is as wide as [`select_width`] says and `height` high (24, or 22 in the
/// formatting strip); the clicks are the caller's.
pub(crate) fn select_pill(ui: &mut Ui, at: Rect, text: &str, key: &str, font: f32) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let resp = ui.interact(at, ui.scope_id().with(("mac_select", key)), Sense::click());
    ui.painter().rect(at, 6.0, if resp.hovered() { t.hover } else { t.pill_quiet }, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    paint_clipped(ui.painter(), pos2(at.min.x + 10.0, at.center().y), at.width() - 10.0 - 8.0 - 17.0 - 4.0, text, regular(font), t.text);
    let knob = Rect::from_center_size(pos2(at.max.x - 4.0 - 8.5, at.center().y), vec2(17.0, 17.0));
    ui.painter().rect_filled(knob, 4.0, t.accent);
    let (cx, cy) = (knob.center().x, knob.center().y);
    for dir in [-1.0_f32, 1.0] {
        ui.painter().add(egui::Shape::line(
            vec![pos2(cx - 2.5, cy + dir * 1.5), pos2(cx, cy + dir * 4.0), pos2(cx + 2.5, cy + dir * 1.5)],
            Stroke::new(1.2, Color32::WHITE),
        ));
    }
    resp
}

/// Over a message being written: the window's buttons at the left, in the middle capsules for
/// the formatting, saving and attaching, and Send in a blue circle at the right.
/// `window`: it is in a window of its own (the system draws its buttons). `can_save`: there is
/// something to save.
pub(crate) fn compose_bar(app: &mut MailApp, ui: &mut Ui, window: Option<u64>, can_save: bool, state: &str) {
    let t = Tokens::get(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), COMPOSE_BAR_H), Sense::hover());
    let top = if window.is_none() { 10 } else { 0 };
    ui.painter().rect_filled(r, egui::CornerRadius { nw: top, ne: top, sw: 0, se: 0 }, bar_fill(&t));
    ui.painter().line_segment(
        [pos2(r.min.x, r.max.y - 0.5), pos2(r.max.x, r.max.y - 0.5)],
        Stroke::new(1.0, if t.dark { Color32::from_black_alpha(120) } else { t.border }),
    );
    if window.is_none() {
        lights(app, ui, r);
    }
    let y = r.center().y - PILL_H / 2.0;
    let cell = |x: f32| Rect::from_min_size(pos2(x, y + 1.0), vec2(PILL_BUTTON, PILL_BUTTON));

    // The capsules, centred a little left of the middle as the reference has them.
    let a_buttons: [(&str, &str, &str, bool); 4] = [
        ("saveDraft", tl!("Save draft"), "compose.saveDraft", can_save),
        ("discard", tl!("Discard"), "compose.discard", true),
        ("popOut", tl!("Pop Out"), "compose.popOut", window.is_none()),
        ("attach", tl!("Attach"), "ui.attach", true),
    ];
    let a_w = 6.0 + PILL_BUTTON * (a_buttons.len() as f32 + 1.0);
    let b_w = 52.0;
    let total = a_w + 8.0 + b_w;
    let mut x = (r.center().x - 19.0 - total / 2.0).max(r.min.x + 90.0);
    capsule(ui, Rect::from_min_size(pos2(x, y), vec2(a_w, PILL_H)));
    let mut bx = x + 3.0;
    // "Aa": the formatting tools, shown on demand.
    {
        let shown = formatting_shown(ui.ctx());
        let resp = pill_button(app, ui, cell(bx), "", tl!("Format Text"), true, shown, "compose.formatting");
        let ink = if shown { Color32::WHITE } else { t.icon };
        ui.painter().text(cell(bx).center(), egui::Align2::CENTER_CENTER, "Aa", semibold(13.0), ink);
        if resp.clicked() {
            ui.data_mut(|d| d.insert_temp(formatting_id(), !shown));
        }
        bx += PILL_BUTTON;
    }
    for (icon, tip, command, enabled) in a_buttons {
        if !enabled && command == "compose.popOut" {
            continue;
        }
        if pill_button(app, ui, cell(bx), icon, tip, enabled, false, command).clicked() && enabled {
            let _ = app.run(command, json!({}));
        }
        bx += PILL_BUTTON;
    }
    x += a_w + 8.0;
    // Send Later: a clock and the arrow that has its menu.
    let at = Rect::from_min_size(pos2(x, y), vec2(b_w, PILL_H));
    capsule(ui, at);
    let enabled = app.enabled("compose.sendLater");
    let ink = if enabled { t.icon } else { t.text_disabled };
    icons::paint(ui.painter(), Rect::from_center_size(pos2(at.min.x + 17.0, at.center().y), vec2(16.0, 16.0)), "clock", ink, ink);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_size(pos2(at.min.x + 28.0, at.min.y), vec2(20.0, PILL_H)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    crate::send_later::arrow(&mut child, app);

    // Send, at the right.
    let send = Rect::from_center_size(pos2(r.max.x - 14.0 - PILL_H / 2.0, r.center().y), vec2(PILL_H, PILL_H));
    let can_send = app.enabled("compose.send");
    ui.painter().circle_filled(send.center(), PILL_H / 2.0, if can_send { t.accent } else { t.accent.gamma_multiply(0.45) });
    app.hit.add("composeSend", 0, send);
    // An arrow up, in white.
    {
        let c = send.center();
        let white = Stroke::new(1.6, Color32::WHITE);
        ui.painter().line_segment([pos2(c.x, c.y + 5.0), pos2(c.x, c.y - 5.0)], white);
        ui.painter().add(egui::Shape::line(vec![pos2(c.x - 4.5, c.y - 0.5), pos2(c.x, c.y - 5.0), pos2(c.x + 4.5, c.y - 0.5)], white));
    }
    if pill_button(app, ui, send, "", tl!("Send"), can_send, false, "compose.send").clicked() && can_send {
        let _ = app.run("compose.send", json!({}));
    }
    // Whether it is saved, after the buttons.
    let from = r.min.x + 90.0;
    paint_clipped(ui.painter(), pos2(from, r.center().y), (x - from - 16.0).max(0.0), state, regular(11.0), t.text_dim);
}

#[cfg(test)]
#[path = "mac_tests.rs"]
mod tests;
