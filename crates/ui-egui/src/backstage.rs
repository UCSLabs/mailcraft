// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Backstage (File): its pages (accounts and the mailbox, opening and exporting, signatures, About;
//! the settings are `options`) and the column they are chosen in.

use egui::{Rect, Sense, Stroke, Ui, pos2, vec2};
use mailcraft_model::{AccountKind, Security};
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

/// The column of pages, and what is left of it in a window too narrow for their names: their
/// icons, each with its name in its tooltip.
const COLUMN_W: f32 = 248.0;
const ICONS_W: f32 = 48.0;
/// The column with the row of modules at its foot is never narrower than that row needs.
const FOOT_W: f32 = 164.0;
/// Under this much room for the column and the page together, the column is the narrow one.
const NARROW: f32 = 720.0;
const ROW_H: f32 = 32.0;
/// Exit at the foot of the column, with the line over it (#3375).
const EXIT_FOOT: f32 = ROW_H + 9.0;
/// The widest the other pages than Options get.
const PAGE_W: f32 = 760.0;

/// File: its pages in a column where the folder pane is, and the one in view beside it. It is a
/// place in the window as Mail and Calendar are (#3167): the title bar, the modules and the
/// ribbon's tabs stay, with File the marked one, and another tab, a module or Escape leaves it.
pub fn show(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let narrow = ui.available_width() < NARROW;
    let width = match (narrow, crate::nav::foot_in_use(&app.session)) {
        (false, _) => COLUMN_W,
        (true, true) => FOOT_W,
        (true, false) => ICONS_W,
    };
    let column = egui::Panel::left("file_pages").exact_size(width).resizable(false).show_separator_line(t.pane_rule);
    column.frame(egui::Frame::NONE.fill(t.canvas)).show(ui, |ui| {
        crate::nav::left_sheet(app, ui, &t, t.backstage_column);
        pages(app, ui, &t, narrow);
    });
    let shown = egui::CentralPanel::default().frame(crate::nav::right_frame(&t, true)).show(ui, |ui| page(app, ui, &t, narrow));
    crate::nav::sheet_right(ui.painter(), shown.response.rect, &t, true);
}

/// Leave File for what is behind it, as a module or a tab of the ribbon does.
pub(crate) fn leave(app: &mut MailApp) {
    app.ui.backstage = false;
}

/// `ui.backstage`: open File, or leave it, on a page of it; `section` is a page of Options.
pub(crate) fn command(app: &mut MailApp, p: &serde_json::Value) -> Result<serde_json::Value, String> {
    let text = |key: &str| p.get(key).and_then(serde_json::Value::as_str);
    let section = match text("section") {
        Some(code) => {
            let known = crate::options::Section::from_code(code).ok_or_else(|| format!("no page of Options \"{code}\""))?;
            if !crate::options::sections(app).contains(&known) {
                return Err(format!("Options has no \"{code}\" here"));
            }
            Some(known)
        }
        None => None,
    };
    let page = text("page").or(section.map(|_| "options"));
    if let Some(page) = page {
        if !PAGES.iter().any(|(code, _, _)| *code == page) {
            return Err(format!("no File page \"{page}\""));
        }
        if section.is_some() && page != "options" {
            return Err(format!("`section` is a page of Options, not of \"{page}\""));
        }
    }
    let was_open = app.ui.backstage;
    app.ui.backstage = p.get("value").and_then(serde_json::Value::as_bool).unwrap_or(section.is_some() || !app.ui.backstage);
    // As in Outlook, File opens on Info, and Options on its first page; where one was is kept only
    // while File stays open.
    if app.ui.backstage && !was_open {
        app.ui.backstage_page = "info".into();
        app.options = crate::options::State::default();
    }
    if let Some(page) = page {
        app.ui.backstage_page = page.to_string();
        // Going to a page shows it, not what was looked for before.
        crate::options::clear_find(app);
    }
    if let Some(section) = section {
        app.options.section = section;
    }
    let mut said = json!({"value": app.ui.backstage, "page": app.ui.backstage_page});
    if app.ui.backstage_page == "options"
        && let Some(said) = said.as_object_mut()
    {
        said.insert("section".into(), app.options.section.code().into());
    }
    Ok(said)
}

/// The column: Find a setting, the pages of Options, then File's others.
fn pages(app: &mut MailApp, ui: &mut Ui, t: &Tokens, narrow: bool) {
    let icons_only = ui.available_width() < 100.0;
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    // The pages scroll above Exit, which is always in sight (#3375). A browser page has no program
    // to quit, and so no Exit.
    let foot = if cfg!(target_arch = "wasm32") { 0.0 } else { EXIT_FOOT };
    let pages_h = (ui.available_height() - foot).max(0.0);
    let mut rows = Rows { ids: Vec::new(), icons_only };
    egui::ScrollArea::vertical().id_salt("file_pages").max_height(pages_h).auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
        ui.add_space(10.0);
        if !narrow {
            egui::Frame::NONE.inner_margin(egui::Margin::symmetric(10, 0)).show(ui, |ui| crate::options::find_field(app, ui, t));
        }
        caption(ui, tl!("Options"), icons_only, t);
        let on_options = app.ui.backstage_page == "options";
        let searching = on_options && crate::options::searching(app);
        for section in crate::options::sections(app) {
            let hits = crate::options::hits(app, section).filter(|_| searching);
            let look = Look {
                key: section.code(),
                icon: section.icon(),
                name: tl!(section.label()),
                on: on_options && !searching && app.options.section == section,
                hits,
            };
            if rows.show(app, ui, &look, t) {
                let _ = app.run("ui.backstage", json!({"value": true, "page": "options", "section": section.code()}));
            }
        }
        caption(ui, tl!("File"), icons_only, t);
        for (code, label, icon) in PAGES.iter().filter(|(code, ..)| *code != "options") {
            let look = Look { key: code, icon, name: tl!(label), on: app.ui.backstage_page == *code, hits: None };
            if rows.show(app, ui, &look, t) {
                let _ = app.run("ui.backstage", json!({"value": true, "page": code}));
            }
        }
        ui.add_space(8.0);
    });
    // Exit quits MailCraft, where the close button hides it when Close to system tray is on. After
    // the pages, so that Tab comes to them first.
    if foot > 0.0 {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
        ui.painter().hline(line.shrink2(vec2(10.0, 0.0)).x_range(), line.min.y, Stroke::new(1.0, t.border));
        let look = Look { key: "exit", icon: "exit", name: tl!("Exit"), on: false, hits: None };
        if rows.show(app, ui, &look, t) {
            // The app's own quit, as the tray icon's Quit and the control channel's `app.quit` ask
            // it: through the questions about what is being written, and never a hide to the tray.
            app.quit_requested = true;
        }
    }
    rows.arrows(ui);
}

/// The name over a part of the column; a line in its place where only icons fit.
fn caption(ui: &mut Ui, text: &str, icons_only: bool, t: &Tokens) {
    if icons_only {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
        ui.painter().hline(r.shrink2(vec2(10.0, 0.0)).x_range(), r.center().y, Stroke::new(1.0, t.border));
        return;
    }
    ui.add_space(10.0);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    crate::theme::paint_clipped_from(
        ui.painter(),
        pos2(crate::rtl::x_at(r, 20.0), r.center().y),
        r.width() - 28.0,
        text,
        semibold(12.0),
        t.text_dim,
        crate::rtl::is_rtl(),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Heading, true, text));
}

/// How a page's row in the column looks.
struct Look<'a> {
    /// What it is called in the hit map, after `filePage_`.
    key: &'a str,
    icon: &'a str,
    name: &'a str,
    /// It is the page in view.
    on: bool,
    /// How many of its settings the search finds, while something is looked for.
    hits: Option<usize>,
}

/// The rows of the column drawn so far, for the arrow keys.
struct Rows {
    ids: Vec<egui::Id>,
    icons_only: bool,
}

impl Rows {
    /// One row; whether it was chosen.
    fn show(&mut self, app: &mut MailApp, ui: &mut Ui, look: &Look<'_>, t: &Tokens) -> bool {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
        // Only the part in sight: one scrolled away must not be clicked where Exit is (#3375).
        let seen = r.intersect(ui.clip_rect());
        if seen.is_positive() {
            app.hit.add_key(format!("filePage_{}", look.key), seen);
        }
        if resp.gained_focus() {
            resp.scroll_to_me(None);
        }
        self.ids.push(resp.id);
        let row = r.shrink2(vec2(6.0, 0.0));
        if look.on {
            ui.painter().rect_filled(row, 6.0, t.accent_soft);
            let mark = pos2(crate::rtl::x_at(row, 3.5), row.center().y);
            ui.painter().rect_filled(Rect::from_center_size(mark, vec2(3.0, 16.0)), 1.5, t.backstage_mark);
        } else if resp.hovered() {
            ui.painter().rect_filled(row, 6.0, t.hover);
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(row, 6.0, Stroke::new(2.0, t.focus_ring), egui::StrokeKind::Inside);
            // The arrows go from page to page here ([`Rows::arrows`]), not to what is beside them.
            let filter = egui::EventFilter { vertical_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, filter));
        }
        // A page with nothing of what is looked for steps back.
        let none = look.hits == Some(0);
        let (ink, dim) = match (look.on, none) {
            (true, _) => (t.accent_soft_text, t.accent_soft_text),
            (false, true) => (t.text_dim, t.text_dim),
            (false, false) => (t.backstage_ink, t.text_dim),
        };
        let icon_x = if self.icons_only { r.center().x } else { crate::rtl::x_at(r, 29.0) };
        icons::paint(ui.painter(), Rect::from_center_size(pos2(icon_x, r.center().y), vec2(18.0, 18.0)), look.icon, dim, dim);
        let count = look.hits.filter(|n| *n > 0).map(|n| n.to_string());
        let mut cut = self.icons_only;
        if !self.icons_only {
            let mut room = r.width() - 48.0 - 14.0;
            if let Some(count) = &count {
                let at = pos2(crate::rtl::x_at(r, r.width() - 18.0), r.center().y);
                let end = if crate::rtl::is_rtl() { egui::Align2::LEFT_CENTER } else { egui::Align2::RIGHT_CENTER };
                room -= ui.painter().text(at, end, count, regular(12.0), t.text_dim).width() + 12.0;
            }
            let font = if look.on { semibold(13.0) } else { regular(13.0) };
            cut = crate::theme::text_width(ui.painter(), look.name, &font, 0.0, ink) > room;
            let at = pos2(crate::rtl::x_at(r, 48.0), r.center().y);
            crate::theme::paint_clipped_from(ui.painter(), at, room, look.name, font, ink, crate::rtl::is_rtl());
        }
        let said = count.map_or_else(|| look.name.to_string(), |n| format!("{}: {n}", look.name));
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, look.name));
        ui.ctx().accesskit_node_builder(resp.id, |node| {
            node.set_selected(look.on);
            if look.hits.is_some_and(|n| n > 0) {
                node.set_description(said.as_str());
            }
        });
        let resp = if cut { resp.on_hover_text(said) } else { resp };
        resp.clicked()
    }

    /// Up and Down go from row to row, and Down goes from the search to the first.
    fn arrows(&self, ui: &Ui) {
        let focus = ui.memory(|m| m.focused());
        let from_find = focus == Some(crate::options::find_id());
        let at = self.ids.iter().position(|id| Some(*id) == focus);
        if at.is_none() && !from_find {
            return;
        }
        let pressed = |key| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
        let to = if pressed(egui::Key::ArrowDown) {
            at.map_or(Some(0), |at| at.checked_add(1))
        } else if at.is_some() && pressed(egui::Key::ArrowUp) {
            at.and_then(|at| at.checked_sub(1))
        } else {
            None
        };
        if let Some(id) = to.and_then(|to| self.ids.get(to)) {
            ui.memory_mut(|m| m.request_focus(*id));
        }
    }
}

/// The page in view.
fn page(app: &mut MailApp, ui: &mut Ui, t: &Tokens, narrow: bool) {
    let options = app.ui.backstage_page == "options";
    let (pad, widest) = (if narrow { 16.0 } else { 28.0 }, if options { crate::options::PAGE_W } else { PAGE_W });
    // Each page is scrolled by itself, and what the search finds too.
    let place = match (options, options && crate::options::searching(app)) {
        (false, _) => app.ui.backstage_page.clone(),
        (true, false) => app.options.section.code().to_string(),
        (true, true) => "found".to_string(),
    };
    egui::ScrollArea::vertical().id_salt(("file_page", place)).auto_shrink([false, false]).show(ui, |ui| {
        // Never more than is on screen: egui would lay the page out wider and cut it off. In
        // Hebrew the page is at the right, and every line starts at its right edge.
        let room = ui.available_rect_before_wrap();
        let width = (room.width() - 2.0 * pad).clamp(40.0, widest);
        let left = if crate::rtl::is_rtl() { room.max.x - pad - width } else { room.min.x + pad };
        let area = Rect::from_min_size(pos2(left, room.min.y + 18.0), vec2(width, room.height().max(40.0)));
        ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            ui.set_max_width(width);
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            // (A narrow column has no room for the search: it is over the settings.)
            if narrow && options {
                crate::options::find_field(app, ui, t);
                ui.add_space(10.0);
            }
            crate::rtl::body(ui, |ui| match app.ui.backstage_page.as_str() {
                "open" => open(app, ui, t),
                "options" => crate::options::page(app, ui, t),
                "signatures" => crate::signatures::page(app, ui, t),
                "about" => about(app, ui, t),
                _ => info(app, ui, t),
            });
            ui.add_space(24.0);
            follow_the_keyboard(ui);
        });
    });
}

/// Bring the control that has just got the keyboard into view: Tab goes down a page further than the
/// window shows of it. What the mouse is on is in view, and stays where it is under it.
fn follow_the_keyboard(ui: &Ui) {
    let key = egui::Id::unique("file_page_keyboard");
    let now = ui.memory(|m| m.focused());
    if ui.data(|d| d.get_temp::<Option<egui::Id>>(key)).flatten() == now {
        return;
    }
    ui.data_mut(|d| d.insert_temp(key, now));
    if ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
        return;
    }
    let of_the_page = |r: &egui::Response| r.layer_id == ui.layer_id() && ui.max_rect().x_range().contains(r.rect.center().x);
    if let Some(control) = now.and_then(|id| ui.ctx().read_response(id)).filter(of_the_page) {
        ui.scroll_to_rect(control.rect.expand(8.0), None);
    }
}

fn heading(ui: &mut Ui, text: &str, t: &Tokens) {
    ui.label(egui::RichText::new(text).font(semibold(22.0)).color(t.text));
    ui.add_space(4.0);
}

fn section(ui: &mut Ui, text: &str, t: &Tokens) {
    ui.add_space(10.0);
    ui.label(egui::RichText::new(text).font(semibold(14.0)).color(t.accent_text));
}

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

/// A wide button with an icon, a title and a line of explanation; `true` when clicked.
fn tile(ui: &mut Ui, icon: &str, title: &str, detail: &str, t: &Tokens) -> bool {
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

fn info(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    heading(ui, tl!("Info"), t);
    section(ui, tl!("Accounts"), t);
    // (Each shared mailbox right under the account it is opened through, a little in: #70.)
    let accounts: Vec<mailcraft_model::Account> = app.session.mailbox.accounts_in_order().into_iter().cloned().collect();
    let own_accounts = accounts.iter().filter(|a| !a.is_shared()).count();
    for a in &accounts {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width().min(560.0), 58.0), Sense::hover());
        let r = if a.is_shared() { Rect::from_min_max(pos2(row.min.x + 24.0, row.min.y), row.max) } else { row };
        ui.painter().rect(r, 6.0, t.panel, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
        crate::widgets::avatar(ui, pos2(r.min.x + 30.0, r.center().y), 17.0, &a.address());
        let title = if a.email.is_empty() { tl!("Local mailbox").to_string() } else { a.address().full() };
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
        // Sending, calendar and contacts through Microsoft wait for the owner's say-so.
        if app.graph_consent_needed(a.id) {
            // An account kept in step through Graph gets its mail that way too: without it, none.
            let link = if a.kind == AccountKind::Microsoft {
                ui.link(tl!("Connect to Microsoft (mail, calendar and contacts)")).on_hover_text(tl!(
                    "Sign in once more to let MailCraft read and change your mail, send, and show your calendar and contacts through Microsoft."
                ))
            } else {
                ui.link(tl!("Connect calendar and contacts")).on_hover_text(tl!(
                    "Sign in once more to let MailCraft send through Microsoft and show your calendar and contacts. Mail works without it."
                ))
            };
            if link.clicked() {
                let _ = app.run("ui.connectMicrosoft", json!({"account": a.id}));
            }
        }
        // The buttons sit on the card: placed without moving the page's layout on (`ui.put` would
        // take it back up into the card, and what follows was drawn over it).
        let on_card = |ui: &mut Ui, right: f32, w: f32, button: egui::Button<'_>| {
            let br = Rect::from_min_size(pos2(r.max.x - right, r.center().y - 13.0), vec2(w, 26.0));
            ui.new_child(egui::UiBuilder::new().max_rect(br)).add_sized(br.size(), button)
        };
        // Right-aligned, 12 from the card's edge, 8 between them.
        let remove_at = remove_w + 12.0;
        let settings_at = settings_w + 12.0 + if removable { remove_w + 8.0 } else { 0.0 };
        // (An account kept in step through Graph has no servers to change, #312.)
        let settings_tip = if a.is_shared() {
            // (Its sign-in is its owner's, #70: only its name and colour are its own, #1385.)
            tl!("Change the name the folder pane shows for this shared mailbox, and its colour")
        } else if a.kind == AccountKind::Microsoft {
            tl!("Change this account's name, sign-in and mail to keep offline")
        } else {
            tl!("Change this account's name, servers and sign-in")
        };
        let settings_tip = tip(tl!("Settings"), settings_cut, settings_tip);
        if !a.email.is_empty()
            && on_card(ui, settings_at, settings_w, egui::Button::new(tl!("Settings")).truncate()).on_hover_text(settings_tip).clicked()
        {
            let _ = app.run("ui.dialog", json!({"name": "account", "id": a.id}));
        }
        if a.is_shared() {
            if on_card(ui, remove_at, remove_w, egui::Button::new(tl!("Remove")).truncate())
                .on_hover_text(tip(
                    tl!("Remove"),
                    remove_cut,
                    tl!("Close this shared mailbox and remove the mail kept for it here. Nothing on the server changes."),
                ))
                .clicked()
            {
                let _ = app.run("account.removeSharedMailbox", json!({"id": a.id}));
            }
        } else if removable
            && on_card(ui, remove_at, remove_w, egui::Button::new(tl!("Remove")).truncate())
                .on_hover_text(tip(tl!("Remove"), remove_cut, tl!("Remove this account and the mail kept for it here")))
                .clicked()
        {
            let _ = app.run("account.remove", json!({"id": a.id}));
        }
        // Which account new mail is written from, and the way to choose another (#775): with two
        // accounts of the owner's at least, on each that can be the default.
        if own_accounts > 1 {
            let mb = &app.session.mailbox;
            let line = if mb.default_account().is_some_and(|d| d.id == a.id) {
                Some(true)
            } else if mb.default_refusal(a).is_none() {
                Some(false)
            } else {
                None
            };
            if let Some(is_default) = line {
                crate::rtl::line(ui, |ui| {
                    ui.add_space(36.0);
                    if is_default {
                        ui.label(egui::RichText::new(tl!("Default account")).font(regular(11.5)).color(t.text_dim))
                            .on_hover_text(tl!("New mail is written from this account when no other account is in view"));
                    } else if ui
                        .link(tl!("Set as default"))
                        .on_hover_text(tl!("Write new mail from this account when no other account is in view"))
                        .clicked()
                    {
                        let _ = app.run("account.setDefault", json!({"id": a.id}));
                    }
                });
                ui.add_space(4.0);
            }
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
                ui.add_space(36.0);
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
                ui.add_space(36.0);
                ui.label(egui::RichText::new(line).font(regular(11.5)).color(t.text_dim));
            });
            ui.add_space(4.0);
        }
        // An Exchange server account: its server, user name, sign-in and certificate (#252).
        if a.kind == AccountKind::Exchange {
            crate::ews_setup::info_rows(app, ui, t, a);
        }
        // Its calendar servers want a password of their own that nothing here has (#209).
        crate::dav_password_ask::info_row(app, ui, t, a.id);
        // Where its calendars and contacts are kept, on a calendar server (#209).
        crate::dav_settings::info_row(app, ui, t, a);
        // Where keeping the to-dos, the rules, the automatic replies and the categories in step
        // with Outlook stands, in one line, with a way to turn it on (#661); what each stands at
        // is its tip.
        if let Some((line, details, again)) = app.sync_line(a.id) {
            crate::rtl::line(ui, |ui| {
                ui.add_space(36.0);
                ui.label(egui::RichText::new(line).font(regular(11.5)).color(t.text_dim)).on_hover_text(&details);
                let tip = app.sync_tip(a.id);
                if again && ui.link(tl!("Ask again")).on_hover_text(tip).clicked() {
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
                ui.add_space(36.0);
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
                ui.add_space(36.0);
                ui.label(egui::RichText::new(line).font(regular(11.5)).color(t.text_dim));
                match again {
                    Some(crate::auto_replies::Again::SignIn) => {
                        let tip = tl!("Sign in again: Microsoft's page opens in your browser. Mail and your calendar work as they are meanwhile.");
                        if ui.link(tl!("Sign In Again")).on_hover_text(tip).clicked() {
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
                ui.add_space(36.0);
                ui.label(egui::RichText::new(line).font(regular(11.5)).color(t.text_dim));
                let tip = tl!(
                    "Ask for these messages again at the next Send / Receive. The mail on the server is untouched, and nothing is lost if they fail again."
                );
                if ui.link(tl!("Try again")).on_hover_text(tip).clicked() {
                    app.retry_left_out(a.id);
                }
            });
            ui.add_space(4.0);
        }
        // Which messages are kept whole on this computer (R3.2); a shared mailbox keeps as much
        // as its owner's account (#70).
        if a.kind.has_offline_window() && !a.is_shared() {
            download_in_full(app, ui, a);
            // How far back mail is kept in full (#143), beside it.
            crate::rtl::line(ui, |ui| {
                ui.add_space(12.0);
                ui.label(tl!("Mail to keep offline:"));
                crate::keep_offline::slider(app, ui, a.id, a.keep_offline);
            });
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
    if app.services.gnome_discovery().is_some()
        && tile(ui, "account", tl!("Import accounts from GNOME…"), tl!("Link an existing GNOME mail account or set it up separately"), t)
    {
        let _ = app.run("ui.dialog", json!({"name": "gnomeAccounts"}));
    }
    crate::auto_replies::info_tiles(app, ui, t);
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
    section(ui, tl!("Rules and Categories"), t);
    if tile(ui, "rules", tl!("Manage Rules"), tl!("What happens to mail as it arrives"), t) {
        let _ = app.run("ui.dialog", json!({"name": "rules"}));
    }
    if tile(ui, "categorize", tl!("Categories"), tl!("Names and colours for sorting mail, events, people and tasks"), t) {
        let _ = app.run("ui.dialog", json!({"name": "categories"}));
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
            if can_update && !needs_address && ui.link(tl!("Update Now")).clicked() {
                let _ = app.run("calendar.refreshSubscribed", json!({"id": id}));
            }
            if ui.link(tl!("Unsubscribe")).clicked() {
                let _ = app.run("calendar.unsubscribe", json!({"id": id}));
            }
        });
        if needs_address {
            let mut again = app.subscribed.again.take().filter(|(calendar, ..)| *calendar == id).unwrap_or((id, String::new(), String::new()));
            let mut submit = false;
            crate::rtl::line(ui, |ui| {
                let field =
                    egui::TextEdit::singleline(&mut again.1).password(true).hint_text(tl!("The address of the calendar")).desired_width(280.0);
                crate::text_menu::field(ui.add(field));
                submit = ui.button(tl!("Use This Address")).clicked();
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
fn download_in_full(app: &mut MailApp, ui: &mut Ui, a: &mailcraft_model::Account) {
    use mailcraft_model::DownloadInFull;
    let choices = [
        (DownloadInFull::UpTo10Mb, "upTo10Mb", tl!("Up to 10 MB")),
        (DownloadInFull::UpTo25Mb, "upTo25Mb", tl!("Up to 25 MB")),
        (DownloadInFull::UpTo50Mb, "upTo50Mb", tl!("Up to 50 MB")),
        (DownloadInFull::Everything, "everything", tl!("Everything")),
    ];
    let now = choices.iter().find(|(c, _, _)| *c == a.download_in_full).map_or("", |(_, _, label)| *label);
    ui.add_space(4.0);
    crate::rtl::line(ui, |ui| {
        ui.add_space(12.0);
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
    ui.add_space(8.0);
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
    if ui.button(tl!("Show Contributors")).clicked() {
        app.ui.backstage = false;
        let _ = app.run("ui.dialog", json!({"name": "contributors"}));
    }
    section(ui, tl!("What it is made of"), t);
    ui.label(tl!("The interface fonts are Inter, Source Sans 3 and JetBrains Mono (SIL Open Font License 1.1). Every icon is drawn in code and is original work. No artwork, fonts or text from other mail programs are included."));
    section(ui, tl!("Your mail stays yours"), t);
    ui.label(tl!("Messages are shown without running anything in them, and the pictures a message keeps on the web are downloaded only when you ask. Passwords are kept in memory, or in the system's credential store if you choose to remember them."));
    section(ui, tl!("Scripts and agents"), t);
    let parity = mailcraft_engine::catalog::parity(&app.session.registry);
    ui.label(crate::i18n::fmt(
        tl!("Everything the interface does is a command: {commands} of them, for {done} of the {all} Outlook features on our list. The command line, the control channel and the MCP server run the same commands."),
        &[("commands", &parity["commands"].to_string()), ("done", &parity["implemented"].to_string()), ("all", &parity["inScope"].to_string())],
    ));
    if ui.button(tl!("Search Commands")).clicked() {
        app.ui.backstage = false;
        let _ = app.run("ui.dialog", json!({"name": "commands"}));
    }
}
