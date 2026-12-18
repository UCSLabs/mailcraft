// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Main-window chrome. Pop-out windows keep their own tab strip.
use super::*;
use crate::chrome;

// Keep tabs and controls at a fixed height as navigation folds into the menu.
const BUTTON: f32 = 30.0;
const TAB_LABEL_SIZE: f32 = 13.0;
const SLOT: f32 = 32.0;
const SEARCH: f32 = 220.0;

impl Mode {
    pub(crate) fn adaptive(self) -> bool {
        matches!(self, Self::Compact | Self::UltraCompact | Self::Auto)
    }
}

fn control(ui: &mut Ui, x: f32, y: f32, key: &str, label: &str, icon: &str) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let rect = Rect::from_center_size(pos2(x + SLOT / 2.0, y), vec2(BUTTON, BUTTON));
    let response = ui.interact(rect, ui.scope_id().with(key), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    bg(ui, rect, &response, false, &t);
    let glyph = Rect::from_center_size(rect.center(), vec2(18.0, 18.0));
    if key == "menu"
        && let Some(mark) = chrome::title_icon(ui.ctx())
    {
        ui.painter().image(mark.id(), glyph, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
    } else if !icon.is_empty() {
        icons::paint(ui.painter(), glyph, icon, t.icon, t.accent);
    }
    response.on_hover_text(label)
}

fn support(ui: &mut Ui, app: &mut MailApp) {
    mi(ui, app, "Report a Problem", "ui.reportProblem", no());
    mi(ui, app, "Copy Diagnostics", "ui.copyDiagnostics", no());
}

fn menu(ui: &mut Ui, app: &mut MailApp, tabs: &[&str], folded: bool, utilities: bool) {
    if folded {
        for tab in tabs {
            mi_check(ui, app, tab, app.ui.tab == *tab, "ui.tab", json!({"tab":tab}));
        }
        ui.separator();
    }
    ui.menu_button(tl!("Ribbon Layout"), |ui| menu_contents(ui, app, Menu::RibbonLayout));
    mi_check(ui, app, "Collapse the Ribbon", app.ui.ribbon_collapsed, "ui.collapseRibbon", no());
    mi(ui, app, "Undo", "edit.undo", no());
    mi(ui, app, "Redo", "edit.redo", no());
    mi(ui, app, "Send/Receive All Folders", "ui.sync", no());
    if !utilities {
        mi(ui, app, "Reminders Window", "view.reminders", no());
        mi(ui, app, "Options", "ui.backstage", json!({"value":true,"page":"options"}));
        mi(ui, app, "Account Settings", "ui.backstage", json!({"value":true,"page":"info"}));
        ui.menu_button(tl!("Support"), |ui| support(ui, app));
    }
}

fn actions(ui: &mut Ui, app: &mut MailApp, t: &Tokens, rect: Rect) {
    let tab = describe(app);
    app.hit.add("ribbonBand", 0, rect);
    simplified(app, ui, t, &tab, rect, true);
}

pub(crate) fn header(app: &mut MailApp, ui: &mut Ui) {
    crate::attachment_preview::follow_message(app, 0, crate::attachment_preview::pane_message(app));
    let tabs = tabs(app);
    if !tabs.contains(&app.ui.tab.as_str()) {
        app.ui.tab = "Home".into();
    }
    let t = Tokens::get(ui.ctx());
    let inset = if app.integrated_titlebar { chrome::MAC_CONTENT_LEFT } else { 6.0 };
    let width = ui.available_width() - inset - 6.0;
    let names: Vec<_> = tabs
        .iter()
        .map(|name| {
            let label = tl!(name);
            let w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), semibold(TAB_LABEL_SIZE), t.text).size().x) + 16.0;
            (label, w)
        })
        .collect();
    let nav: f32 = names.iter().map(|(_, w)| w).sum();
    let single = app.ui.ribbon_mode == Mode::UltraCompact || (app.ui.ribbon_mode == Mode::Auto && width >= nav + SEARCH + 6.0 * SLOT + 18.0 * BUTTON);
    let collapsed = app.ui.ribbon_collapsed;
    let row = if single { 40.0 } else { 36.0 };
    let height = if single || collapsed { row } else { 2.0 * row };
    egui::Panel::top("adaptive_header").exact_size(height).show_separator_line(false).frame(egui::Frame::NONE.fill(t.title_bar)).show(ui, |ui| {
        let full = ui.max_rect();
        app.hit.add("ribbonHeader", 0, full);
        let drag = ui.interact(full, ui.scope_id().with("title_drag"), Sense::click_and_drag());
        if drag.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            let max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        let y = full.top() + row / 2.0;
        let mut x = full.left() + inset;
        let mut right = full.right() - 6.0;
        let inline = single && !collapsed;
        let reserve = if inline { MORE_W + 6.0 } else { 0.0 };
        let utilities = width >= SEARCH + 6.0 * SLOT + reserve + 80.0;
        let focused = ui.memory(|m| m.has_focus(chrome::search_box_id()));
        let folded =
            width < nav + 6.0 * SLOT + SEARCH + if inline { 12.0 * BUTTON } else { 0.0 } || (focused && width < nav + 6.0 * SLOT + 520.0 + reserve);
        let logo = control(ui, x, y, "menu", tl!("Menu"), "ribbon");
        app.hit.add("ribbonMode", 0, logo.rect);
        ribbon_popup(app, egui::Popup::menu(&logo), |ui, app| {
            let max_height = (ui.ctx().content_rect().height() - 64.0).max(160.0);
            egui::ScrollArea::vertical().max_height(max_height).show(ui, |ui| menu(ui, app, &tabs, folded, utilities));
        });
        x += SLOT;
        if !folded {
            for (tab, (label, w)) in tabs.iter().zip(names) {
                let r = Rect::from_min_size(pos2(x, y - BUTTON / 2.0), vec2(w, BUTTON));
                let active = app.ui.tab == *tab;
                let response = ui.interact(r, ui.scope_id().with(("tab", tab)), Sense::click());
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                app.hit.add("ribbonTab", hit_id(tab), r);
                bg(ui, r, &response, active, &t);
                ui.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    label,
                    if active { semibold(TAB_LABEL_SIZE) } else { regular(TAB_LABEL_SIZE) },
                    if active { t.accent_text } else { t.text },
                );
                if response.clicked() {
                    let _ = app.run("ui.tab", json!({"tab":tab}));
                }
                if response.double_clicked() && *tab != "File" {
                    let _ = app.run("ui.collapseRibbon", no());
                }
                x += w;
            }
        }
        if utilities {
            right -= SLOT;
            let profile = control(ui, right, y, "profile", tl!("Account Settings"), "");
            let address = app
                .session
                .mailbox
                .folder(app.session.view.folder)
                .and_then(|f| app.session.mailbox.account(f.account))
                .or(app.session.mailbox.default_account())
                .map(|a| a.address())
                .unwrap_or_default();
            widgets::avatar(ui, profile.rect.center(), 12.0, &address);
            if profile.clicked() {
                let _ = app.run("ui.backstage", json!({"value":true,"page":"info"}));
            }
            right -= SLOT;
            let help = control(ui, right, y, "support", tl!("Support"), "help");
            ribbon_popup(app, egui::Popup::menu(&help), support);
            right -= SLOT;
            if control(ui, right, y, "settings", tl!("Options"), "settings").clicked() {
                let _ = app.run("ui.backstage", json!({"value":true,"page":"options"}));
            }
            right -= SLOT;
            if control(ui, right, y, "reminders", tl!("Reminders Window"), "bell").clicked() {
                let _ = app.run("view.reminders", no());
            }
        }
        let room = right - x - SLOT - reserve;
        let desired = if focused && inline {
            520.0
        } else if inline {
            SEARCH + (room - SEARCH).max(0.0) * 0.12
        } else {
            room
        };
        let w = desired.min(room).min(640.0);
        app.search_box_shown = w >= SEARCH;
        if app.search_box_shown {
            if !inline {
                x += (room - w) / 2.0;
            }
            chrome::search_box(app, ui, Rect::from_min_size(pos2(x, y - 14.0), vec2(w, 28.0)));
            x += w;
        }
        let commands = control(ui, x, y, "commands", tl!("Search commands"), "search");
        app.hit.add("ribbonSearch", 0, commands.rect);
        if commands.clicked() {
            let _ = app.run("ui.dialog", json!({"name":"commands"}));
        }
        x += SLOT + 6.0;
        if app.syncing() {
            ui.painter().circle_filled(pos2(right - 3.0, y - 12.0), 3.0, t.accent);
        }
        if inline {
            actions(ui, app, &t, Rect::from_min_max(pos2(x, y - BUTTON / 2.0), pos2(right, y + BUTTON / 2.0)));
        } else if !collapsed {
            let band = Rect::from_min_max(pos2(full.left(), full.top() + row), full.max);
            ui.painter().rect_filled(band, 0.0, t.ribbon);
            actions(ui, app, &t, band.shrink2(vec2(6.0, 3.0)));
        }
    });
}
