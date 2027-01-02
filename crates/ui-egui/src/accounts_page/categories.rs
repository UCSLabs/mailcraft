// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Accounts › Categories (#798): the account's list of categories in a card, as the page's
//! other tabs have their settings. A row each: its colour (which opens the colours it can take),
//! its name (double-clicked, a field to rename it) and its menu (Rename, Change Colour, Delete…);
//! New Category under them. A Microsoft account's own list, kept the same as in Microsoft 365, marks
//! those kept on this computer only, with Add to Microsoft 365; one MailCraft may not change there
//! is read-only here and says until when. Each change runs the command the Categories window runs
//! for it ([`CategoriesForm`]) at once; Delete asks first.

use egui::text::{CCursor, CCursorRange};
use egui::{Align, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use mailcraft_model::{Category, Id, Mailbox, Rgb};
use serde_json::Value;

use super::general::{banner, card};
use super::{Form, HOST};
use crate::MailApp;
use crate::control::HitMap;
use crate::dialogs::{Dialog, Question};
use crate::forms::categories::{CategoriesForm, palette_of};
use crate::forms::kit;
use crate::task_sync::Permission;
use crate::theme::{Tokens, c32, medium, regular};

/// The height of a category's row.
const ROW_H: f32 = 40.0;
/// Below this width, a category's mark and Add to Microsoft 365 go on a line under its name.
const WIDE: f32 = 460.0;
/// The most characters of a name shown in a question's title.
const TITLE_NAME: usize = 40;

/// What the owner asked for in the tab, done once it is laid out, in the order asked.
enum Act {
    /// A command, run at once.
    Run((&'static str, Value)),
    /// The category's name becomes a field, to rename it.
    Rename(String),
    /// A field for a new category's name, under the list.
    New,
    /// The field open is done with: what is typed in it is kept (Enter, or the field was left),
    /// or let go of (Escape, `false`).
    Typed(bool),
    /// Delete the category, once the owner says so.
    Delete(String),
    /// Ask for Sync with Outlook again, for this account.
    Allow(Id),
}

/// The account's list of categories: a Microsoft account's own, else the one the others share.
pub(super) fn show(app: &mut MailApp, ui: &mut Ui, t: &Tokens, id: Id) {
    let list = app.session.mailbox.category_list_owner(id).unwrap_or(0);
    let form = match app.accounts_page.form.take() {
        Some(Form::Categories(form)) if form.account() == list => Some(form),
        _ => CategoriesForm::on_page(&app.session, list).map(Box::new),
    };
    let Some(mut form) = form else { return };
    kit::hosted(kit::Host { id: HOST, fill: false, bar: false }, || page(&mut form, app, ui, t));
    app.accounts_page.form = Some(Form::Categories(form));
}

/// Lay out `form`'s list, and do what was asked in it.
fn page(form: &mut CategoriesForm, app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let mb = &app.session.mailbox;
    let list = form.account();
    let categories = mb.categories_of(list).to_vec();
    // An own list kept the same as in Microsoft 365: its account. One MailCraft may not change
    // there is read-only here.
    let synced = mb.synced_list_owner(list);
    let locked = mb.categories_read_only(list);
    let only_here: Vec<bool> = categories.iter().map(|c| synced.is_some_and(|owner| mb.category_is_local(owner, &c.name))).collect();
    let palette = palette_of(mb, list);
    // The list may have come to be kept in step with Microsoft 365, or stopped, since the colour
    // for a new category was chosen: it takes one of the colours the list now offers.
    if !palette.contains(&form.new_color) {
        let typed = std::mem::take(&mut form.new_name);
        form.ready_for_new(mb);
        form.new_name = typed;
    }
    let intro = intro(mb, list, synced.is_some() && locked.is_none());
    ui.add(egui::Label::new(RichText::new(intro).font(regular(13.0)).color(t.text_dim)).wrap());
    ui.add_space(2.0);
    let mut acts: Vec<Act> = Vec::new();
    if let Some(owner) = locked {
        read_only(app, ui, t, owner, &mut acts);
    }
    let editable = locked.is_none();
    card(ui, t, tl!("Categories"), "", |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let narrow = ui.available_width() < WIDE;
        for (i, c) in categories.iter().enumerate() {
            if i > 0 {
                line(ui, t);
            }
            let local = only_here.get(i).copied().unwrap_or(false);
            category_row(form, &mut app.hit, ui, t, (i, c), (editable, local, narrow), palette, &mut acts);
            if local && narrow {
                crate::rtl::line(ui, |ui| {
                    ui.add_space(30.0);
                    // Add to Microsoft 365 goes under the mark when the two don't fit side by side.
                    crate::rtl::line_wrapped(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        outlook(&mut app.hit, ui, t, (i, c), synced.filter(|_| editable), &mut acts);
                    });
                });
                ui.add_space(8.0);
            }
        }
        if form.adding {
            if !categories.is_empty() {
                line(ui, t);
            }
            row(ui, |ui| {
                ui.add_space(4.0);
                paint_dot(ui, form.new_color);
                ui.add_space(4.0);
                let typed = name_field(ui, "new", &mut form.new_name, tl!("New category"), tl!("New category name"), &mut form.focus);
                acts.extend(typed.map(Act::Typed));
            });
        } else if categories.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new(tl!("No categories yet")).font(regular(13.0)).color(t.text_dim));
            ui.add_space(6.0);
        }
        if editable {
            line(ui, t);
            ui.add_space(10.0);
            let new = new_button(ui, t);
            app.hit.add("categoriesNew", 0, new.rect);
            if new.clicked() {
                acts.push(Act::New);
            }
        }
    });
    kit::error(ui, &form.error);
    for act in acts {
        act_on(form, app, act);
    }
}

/// What the tab says first: whose list it is, and, for an own list, whether it is kept the same
/// as in Microsoft 365 (`kept`) or only read from there.
fn intro(mb: &Mailbox, list: Id, kept: bool) -> String {
    match (list, kept) {
        (0, _) => crate::i18n::fmt(tl!("One list for {accounts}."), &[("accounts", &sharers(mb).join(", "))]),
        (_, true) => tl!("This account's own list, kept the same as in Microsoft 365.").to_string(),
        (_, false) => tl!("This account's own list, read from Microsoft 365.").to_string(),
    }
}

/// The accounts whose items go by the list they share, as the page names them, down its list.
fn sharers(mb: &Mailbox) -> Vec<String> {
    mb.account_rows()
        .into_iter()
        .filter(|row| !row.is_shared() && mb.placeholder() != Some(row.id) && mb.category_list_owner(row.id).is_none())
        .map(|row| kit::shown(&super::title(&row), 60))
        .collect()
}

/// The band over a list MailCraft may not change in Microsoft 365: until when, with the way to
/// the permission where there is one (never in the browser, which has no host to sign in with).
fn read_only(app: &mut MailApp, ui: &mut Ui, t: &Tokens, owner: Id, acts: &mut Vec<Act>) {
    let host = app.services.graph_categories.is_some();
    let (text, again) = match app.category_sync.perm.get(&owner) {
        Some(Permission::Asking) => (tl!("The categories are read-only here until Microsoft answers."), None),
        Some(Permission::Refused(_) | Permission::SignInOver(_) | Permission::Denied) => {
            (tl!("The categories are read-only here until Microsoft gives permission."), Some(tl!("Ask Again…")))
        }
        Some(Permission::Needed | Permission::Declined) => {
            (tl!("The categories are read-only here until you allow Sync with Outlook."), Some(tl!("Allow…")))
        }
        // No job has said yet in this session (just started, or offline).
        None | Some(Permission::Given) if host => {
            (tl!("The categories are read-only here until MailCraft has checked whether it may change them."), None)
        }
        None | Some(Permission::Given) => (tl!("The categories are read-only here until you allow Sync with Outlook."), None),
    };
    let tip = app.sync_tip(owner);
    let hit = &mut app.hit;
    banner(ui, t, false, "", text, |ui| {
        if let Some(label) = again.filter(|_| host) {
            let button = ui.button(label).on_hover_text(tip);
            hit.add("categoriesAllow", owner, button.rect);
            if button.clicked() {
                acts.push(Act::Allow(owner));
            }
        }
    });
}

/// A category's row: its colour, its name or the field that renames it, whether it is kept on
/// this computer only (in a wide card), and its menu. Nothing of a read-only list can be changed.
#[allow(clippy::too_many_arguments)]
fn category_row(
    form: &mut CategoriesForm,
    hit: &mut HitMap,
    ui: &mut Ui,
    t: &Tokens,
    (i, c): (usize, &Category),
    (editable, local, narrow): (bool, bool, bool),
    palette: &[Rgb],
    acts: &mut Vec<Act>,
) {
    let name = kit::shown(&c.name, mailcraft_model::MAX_NAME);
    let renaming = editable && form.editing.as_ref().is_some_and(|(was, _)| *was == c.name);
    row(ui, |ui| {
        let dot = if editable {
            let label = crate::i18n::fmt(tl!("Colour of {name}"), &[("name", &name)]);
            let dot = dot_button(ui, t, c.color, &label);
            hit.add("categoriesColour", i as u64, dot.rect);
            if let Some(color) = colours(hit, &dot, t, palette, c.color) {
                acts.push(Act::Run(form.recolour_command(&c.name, color)));
            }
            Some(dot)
        } else {
            ui.add_space(4.0);
            paint_dot(ui, c.color);
            ui.add_space(4.0);
            None
        };
        ui.with_layout(crate::rtl::trailing_layout(Align::Center), |ui| {
            if let Some(dot) = &dot {
                more(hit, ui, t, (i, c), &name, dot, acts);
            }
            if local && !narrow {
                outlook(hit, ui, t, (i, c), editable.then_some(form.account()), acts);
            }
            ui.with_layout(crate::rtl::leading_layout(Align::Center), |ui| {
                if renaming && let Some((_, text)) = form.editing.as_mut() {
                    let typed = name_field(ui, "rename", text, "", tl!("Category name"), &mut form.focus);
                    acts.extend(typed.map(Act::Typed));
                    return;
                }
                // A double-click renames (a third click hard on its heels is a triple one to egui); the
                // keyboard's way is the menu's Rename, so the name takes no focus of its own.
                let sense = if editable { Sense::CLICK } else { Sense::hover() };
                let label =
                    ui.add(egui::Label::new(RichText::new(&name).font(regular(13.0)).color(t.text)).truncate().selectable(false).sense(sense));
                hit.add("categoriesName", i as u64, label.rect);
                if editable && (label.double_clicked() || label.triple_clicked()) {
                    acts.push(Act::Rename(c.name.clone()));
                }
            });
        });
    });
}

/// A row of the card, as high as each of them.
fn row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let w = ui.available_width();
    ui.allocate_ui_with_layout(vec2(w, ROW_H), crate::rtl::leading_layout(Align::Center), |ui| {
        ui.set_min_size(vec2(w, ROW_H));
        ui.spacing_mut().item_spacing.x = 10.0;
        add(ui);
    });
}

/// A thin line between the rows of the card.
fn line(ui: &mut Ui, t: &Tokens) {
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, t.border));
}

/// The category's mark when it is kept on this computer only, and, where it may be changed (the
/// list's account, `owner`), Add to Microsoft 365. Laid out from the row's end in a row, from its
/// start on a line of its own (the right in Hebrew).
fn outlook(hit: &mut HitMap, ui: &mut Ui, t: &Tokens, (i, c): (usize, &Category), owner: Option<Id>, acts: &mut Vec<Act>) {
    let from_end = ui.layout().prefer_right_to_left() != crate::rtl::is_rtl();
    let mut add = |ui: &mut Ui| {
        if let Some(owner) = owner {
            let label = RichText::new(tl!("Add to Microsoft 365")).font(regular(13.0)).color(t.accent_text);
            let tip = tl!("Add this category to Outlook's list, in the nearest of Outlook's colours");
            let button = ui.add(egui::Button::new(label).frame(false)).on_hover_text(tip);
            hit.add("categoriesToOutlook", i as u64, button.rect);
            if button.clicked() {
                acts.push(Act::Run(CategoriesForm::add_to_outlook_command(&c.name, owner)));
            }
        }
    };
    let kept = tl!("Not on Outlook's list: mail, events and to-dos you give it still carry its name to the account's server, where it has no colour");
    if from_end {
        add(ui);
        tag(ui, t, tl!("Only on this computer")).on_hover_text(kept);
    } else {
        tag(ui, t, tl!("Only on this computer")).on_hover_text(kept);
        add(ui);
    }
}

/// The category's ⋯, and its menu: Rename, Change Colour (the colours `dot` opens), Delete….
fn more(hit: &mut HitMap, ui: &mut Ui, t: &Tokens, (i, c): (usize, &Category), name: &str, dot: &egui::Response, acts: &mut Vec<Act>) {
    let label = crate::i18n::fmt(tl!("More for {name}"), &[("name", name)]);
    let button = crate::widgets::icon_button(ui, "more", &label, 16.0, true);
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    hit.add("categoriesMore", i as u64, button.rect);
    let mut recolour = false;
    egui::Popup::menu(&button).show(|ui| {
        ui.set_min_width(180.0);
        let item = |ui: &mut Ui, text: RichText| ui.add(egui::Button::new(text).min_size(vec2(170.0, 0.0)));
        let rename = item(ui, RichText::new(tl!("Rename")));
        hit.add("categoriesMenu", 0, rename.rect);
        if rename.clicked() {
            acts.push(Act::Rename(c.name.clone()));
            ui.close();
        }
        let colour = item(ui, RichText::new(tl!("Change Colour")));
        hit.add("categoriesMenu", 1, colour.rect);
        if colour.clicked() {
            recolour = true;
            ui.close();
        }
        ui.separator();
        let delete = item(ui, RichText::new(tl!("Delete…")).color(t.red));
        hit.add("categoriesMenu", 2, delete.rect);
        if delete.clicked() {
            acts.push(Act::Delete(c.name.clone()));
            ui.close();
        }
    });
    // The colours open from the category's colour, as a click on it opens them.
    if recolour {
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(dot));
        ui.ctx().request_repaint();
    }
}

/// A category's colour as a button, named `label` for screen readers.
fn dot_button(ui: &mut Ui, t: &Tokens, color: Rgb, label: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 6.0, t.hover);
    }
    ui.painter().rect_filled(Rect::from_center_size(r.center(), vec2(14.0, 14.0)), 4.0, c32(color));
    if resp.has_focus() {
        ui.painter().rect_stroke(r, 6.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp.on_hover_text(tl!("Change the colour"))
}

/// A category's colour, as a mark only.
fn paint_dot(ui: &mut Ui, color: Rgb) {
    let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
    ui.painter().rect_filled(r, 4.0, c32(color));
}

/// The colours a category of the list can take, opened from its colour (`dot`): the one picked,
/// if one was. Outlook's 25 in five rows of five, the theme's twelve in two rows of six.
fn colours(hit: &mut HitMap, dot: &egui::Response, t: &Tokens, palette: &[Rgb], now: Rgb) -> Option<Rgb> {
    let mut picked = None;
    egui::Popup::menu(dot).show(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        let across = if palette.len() > mailcraft_model::PALETTE.len() { 5 } else { 6 };
        for (n, line) in palette.chunks(across).enumerate() {
            crate::rtl::line(ui, |ui| {
                for (m, choice) in line.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                    let on = *choice == now;
                    if on {
                        ui.painter().circle_stroke(r.center(), 11.5, Stroke::new(2.0, t.text));
                    } else if resp.hovered() {
                        ui.painter().circle_stroke(r.center(), 10.5, Stroke::new(1.0, t.text_dim));
                    }
                    ui.painter().circle_filled(r.center(), 8.5, c32(*choice));
                    let name = crate::i18n::fmt(tl!("Colour {hex}"), &[("hex", &choice.hex())]);
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &name));
                    hit.add("categoriesSwatch", (n * across + m) as u64, r);
                    if resp.on_hover_text(&name).clicked() && !on {
                        picked = Some(*choice);
                        ui.close();
                    }
                }
            });
        }
    });
    picked
}

/// A small grey mark beside a category's name.
fn tag(ui: &mut Ui, t: &Tokens, text: &str) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), regular(11.5), t.text_dim);
    let (r, resp) = ui.allocate_exact_size(galley.size() + vec2(14.0, 4.0), Sense::hover());
    ui.painter().rect_filled(r, 8.0, t.hover);
    ui.painter().galley(r.min + vec2(7.0, 2.0), galley, t.text_dim);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    resp
}

/// New Category, as a button with an outline and a plus.
fn new_button(ui: &mut Ui, t: &Tokens) -> egui::Response {
    let label = tl!("New Category");
    let galley = ui.painter().layout_no_wrap(label.to_string(), medium(12.5), t.text);
    let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 42.0, 28.0), Sense::click());
    let fill = if resp.is_pointer_button_down_on() {
        t.pressed
    } else if resp.hovered() {
        t.hover
    } else {
        t.input
    };
    let edge = if resp.has_focus() { Stroke::new(1.5, t.accent) } else { Stroke::new(1.0, t.input_border) };
    ui.painter().rect(r, 6.0, fill, edge, egui::StrokeKind::Inside);
    // (In Hebrew from the right.)
    let x = if crate::rtl::is_rtl() { r.max.x - 30.0 - galley.size().x } else { r.min.x + 30.0 };
    crate::icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(crate::rtl::x_at(r, 17.0), r.center().y), vec2(14.0, 14.0)),
        "plus",
        t.text,
        t.accent,
    );
    ui.painter().galley(pos2(x, r.center().y - galley.size().y / 2.0), galley, t.text);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp
}

/// A field for a category's name (`key`: which), named `label` for screen readers, with the
/// keyboard asked for once when `focus` is set, its text selected. Enter, or leaving it any other
/// way, keeps what is typed (`Some(true)`); Escape is the field's, never File's, and lets go of it
/// (`Some(false)`); `None` while it is being typed in.
fn name_field(ui: &mut Ui, key: &str, text: &mut String, hint: &str, label: &str, focus: &mut bool) -> Option<bool> {
    let id = kit::field_id(("accounts_category", key));
    let keys = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: false, escape: true };
    let edit = egui::TextEdit::singleline(text)
        .id(id)
        .desired_width(ui.available_width().min(360.0))
        .char_limit(mailcraft_model::MAX_NAME)
        .hint_text(hint)
        .event_filter(keys);
    let out = edit.show(ui);
    let mut state = out.state;
    let resp = crate::text_menu::field(out.response.response);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
    if std::mem::take(focus) {
        resp.request_focus();
        state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()))));
        state.store(ui.ctx(), id);
    }
    if crate::keys::take_escape_in(ui.ctx(), ui.layer_id(), id) {
        ui.memory_mut(|m| m.surrender_focus(id));
        return Some(false);
    }
    if (resp.has_focus() || resp.lost_focus()) && crate::keys::enter(ui.ctx(), ui.layer_id()) {
        ui.memory_mut(|m| m.surrender_focus(id));
        return Some(true);
    }
    crate::text_menu::left(&resp).then_some(true)
}

/// Do what was asked: a command, a field opened or done with, the question before a delete, or
/// the one about Sync with Outlook.
fn act_on(form: &mut CategoriesForm, app: &mut MailApp, act: Act) {
    match act {
        Act::Run(run) => {
            form.carry_out(app, run);
        }
        Act::Rename(name) => {
            form.adding = false;
            form.editing = Some((name.clone(), name));
            form.focus = true;
        }
        Act::New => {
            form.editing = None;
            form.ready_for_new(&app.session.mailbox);
            form.adding = true;
            form.focus = true;
        }
        Act::Typed(keep) => {
            if let Some((from, to)) = form.editing.take() {
                let to = to.trim();
                if keep && !to.is_empty() && to != from {
                    let run = form.rename_command(&from, to);
                    form.carry_out(app, run);
                }
            } else if form.adding {
                // A name refused stays in its field, with what was wrong under the list.
                let named = keep && !form.new_name.trim().is_empty();
                let run = form.add_command();
                if !named || form.carry_out(app, run) {
                    form.adding = false;
                    form.new_name.clear();
                }
            }
        }
        Act::Delete(name) => ask_delete(app, form, &name),
        Act::Allow(owner) => {
            app.ask_sync_again(owner);
        }
    }
}

/// The question before the category `name` of `form`'s list is deleted: where it goes from, what
/// carries it, and the rules that put mail in it. A yes runs `category.remove`.
fn ask_delete(app: &mut MailApp, form: &CategoriesForm, name: &str) {
    use mailcraft_model::sync::same_category;
    let mb = &app.session.mailbox;
    let list = form.account();
    let mut text: Vec<String> = Vec::new();
    // On the list in Microsoft 365 too: it goes from there with the next look.
    if mb.synced_list_owner(list).is_some_and(|owner| !mb.category_is_local(owner, name)) {
        text.push(tl!("It leaves the list in Microsoft 365 too.").to_string());
    }
    if list == 0 {
        text.push(crate::i18n::fmt(tl!("It leaves the list of {accounts}."), &[("accounts", &sharers(mb).join(", "))]));
    }
    text.push(tl!("Mail and events that have it lose only this category.").to_string());
    // The rules for the mail of an account that goes by this list (or of every account).
    let puts = |r: &&mailcraft_model::Rule| {
        (r.account == 0 || mb.category_list_owner(r.account).unwrap_or(0) == list)
            && r.actions.iter().any(|a| matches!(a, mailcraft_model::Action::Categorize(c) if same_category(c, name)))
    };
    let rules: Vec<String> = mb.rules.iter().filter(puts).map(|r| kit::shown(&r.name, 60)).collect();
    if !rules.is_empty() {
        let said = tln!(
            rules.len(),
            "The rule {rules} puts mail in it; check that rule afterwards.",
            "The rules {rules} put mail in it; check them afterwards."
        );
        text.push(crate::i18n::fmt(&said, &[("rules", &rules.join(", "))]));
    }
    let title = crate::i18n::fmt(tl!("Delete the category {name}?"), &[("name", &kit::shown(name, TITLE_NAME))]);
    let ask = Question::new(&title, text.join(" "), tl!("Delete Category"), Value::Null);
    let (command, params) = form.remove_command(name);
    app.set_dialog(Some(Dialog::Confirm { command: command.to_string(), params, ask: Box::new(ask) }));
}
