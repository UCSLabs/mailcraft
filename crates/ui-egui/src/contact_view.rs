// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Contact-based conversation view (#1907): simplified list of correspondents (one row per person,
//! sorted by latest communication time, with unread count badges) paired with the shared chat-like
//! reading pane and a modal dialog for merging/splitting correspondent email addresses.

use egui::{Align2, Color32, Rect, Sense, Stroke, Ui, pos2, vec2};
use mailcraft_engine::Filter;
use mailcraft_engine::correspondents::{
    CorrespondentSummary, IdentityMap, default_all_accounts, messages_for, own_addresses, search_all_accounts, summaries,
};
use mailcraft_model::Address;
use mailcraft_model::correspondents::normalize_address;
use serde_json::json;

use crate::chat_view::{ChatHeader, show_timeline};
use crate::dialogs::button_row;
use crate::theme::{Tokens, paint_clipped, regular, semibold};
use crate::widgets::{mi, mi_check, overlay_scroll_style, plain_button, primary_button};
use crate::{MailApp, icons};

const HEADER_H: f32 = 48.0;
const ROW_H: f32 = 68.0;
const AVATAR_R: f32 = 18.0;
pub const MERGE_DIALOG_WIDTH: f32 = 480.0;

/// Dialog state for merging multiple email addresses into one correspondent conversation.
pub struct MergeDialog {
    pub primary_key: String,
    pub existing_addresses: Vec<String>,
    pub manual_addresses: std::collections::HashSet<String>,
    pub candidates: Vec<(String, String)>,
    pub selected_candidate: Option<String>,
    pub custom_address: String,
    pub custom_name: String,
    pub error: String,
}

impl MergeDialog {
    pub fn open(app: &MailApp, key: &str, name: &str, addresses: &[String]) -> Self {
        let all = summaries(app_session(app), app.session.view.contact_all_accounts, Filter::All, "");
        let existing_set: std::collections::HashSet<&str> = addresses.iter().map(String::as_str).collect();
        let candidates: Vec<(String, String)> = all.into_iter().filter(|c| !existing_set.contains(c.key.as_str())).map(|c| (c.key, c.name)).collect();
        MergeDialog {
            primary_key: key.to_string(),
            existing_addresses: addresses.to_vec(),
            manual_addresses: manual_address_set(&app.session.mailbox),
            candidates,
            selected_candidate: None,
            custom_address: String::new(),
            custom_name: name.to_string(),
            error: String::new(),
        }
    }

    pub fn show(&mut self, app: &mut MailApp, ui: &mut Ui, enter: bool) -> bool {
        let t = Tokens::get(ui.ctx());
        let mut done = false;
        ui.spacing_mut().item_spacing = vec2(8.0, 10.0);

        ui.label(
            egui::RichText::new(tl!("Combine multiple email addresses belonging to the same person into one conversation."))
                .font(regular(12.5))
                .color(t.text_dim),
        );

        // Display name field.
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tl!("Display name:")).font(regular(12.5)).color(t.text));
            ui.add(egui::TextEdit::singleline(&mut self.custom_name).desired_width(280.0));
        });

        // Existing addresses in this correspondent group.
        ui.label(egui::RichText::new(tl!("Current addresses in this conversation:")).font(semibold(12.5)).color(t.text));
        let can_unmerge = self.existing_addresses.len() > 1;
        let mut to_unmerge: Option<String> = None;
        egui::Frame::NONE.fill(t.panel).stroke(Stroke::new(1.0, t.border)).corner_radius(6.0).inner_margin(egui::Margin::symmetric(10, 8)).show(
            ui,
            |ui| {
                ui.set_width(ui.available_width());
                for addr in &self.existing_addresses {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(addr).font(regular(12.0)).color(t.text));
                        if can_unmerge && self.manual_addresses.contains(addr) {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button(tl!("Remove")).clicked() {
                                    to_unmerge = Some(addr.clone());
                                }
                            });
                        }
                    });
                }
            },
        );
        if let Some(addr) = to_unmerge {
            match app.execute("mail.unmergeCorrespondent", json!({"address": addr})) {
                Err(err) => self.error = app.refusal_said(&err),
                Ok(val) => {
                    if val.get("changed").and_then(|v| v.as_bool()).unwrap_or(false) {
                        let own = own_addresses(&app.session.mailbox);
                        let id_map = IdentityMap::build(&app.session.mailbox, &own);
                        let anchor = self.existing_addresses.iter().find(|a| *a != &addr).cloned().unwrap_or_else(|| self.primary_key.clone());
                        let resolved = normalize_address(&anchor).map(|n| id_map.resolve(&n)).unwrap_or(anchor);
                        self.primary_key = resolved;
                        self.existing_addresses = id_map.addresses_of(&self.primary_key);
                        self.manual_addresses = manual_address_set(&app.session.mailbox);
                        if self.existing_addresses.contains(&addr) {
                            self.error = tl!("Manual merge removed, but this address is still linked by a Contact card.").to_string();
                        } else {
                            self.error.clear();
                        }
                    } else {
                        self.error = tl!("This address is linked by a Contact card rather than a manual merge.").to_string();
                    }
                }
            }
        }

        // Pick an existing correspondent to merge with.
        if !self.candidates.is_empty() {
            ui.label(egui::RichText::new(tl!("Merge with another correspondent:")).font(semibold(12.5)).color(t.text));
            let current_label = self
                .selected_candidate
                .as_deref()
                .and_then(|k| self.candidates.iter().find(|(ck, _)| ck == k))
                .map(|(k, n)| if n == k { k.clone() } else { format!("{n} <{k}>") })
                .unwrap_or_else(|| tl!("Select correspondent…").to_string());
            egui::ComboBox::from_id_salt("merge_correspondent_picker").selected_text(current_label).width(ui.available_width()).show_ui(ui, |ui| {
                if ui.selectable_label(self.selected_candidate.is_none(), tl!("(Enter address manually below)")).clicked() {
                    self.selected_candidate = None;
                }
                for (k, n) in &self.candidates {
                    let text = if n == k { k.clone() } else { format!("{n} <{k}>") };
                    if ui.selectable_label(self.selected_candidate.as_deref() == Some(k.as_str()), text).clicked() {
                        self.selected_candidate = Some(k.clone());
                    }
                }
            });
        }

        ui.horizontal(|ui| {
            let addr_lbl = ui.label(egui::RichText::new(tl!("Or add email address:")).font(regular(12.5)).color(t.text));
            ui.add(egui::TextEdit::singleline(&mut self.custom_address).hint_text("name@example.com").desired_width(240.0)).labelled_by(addr_lbl.id);
        });

        if !self.error.is_empty() {
            ui.label(egui::RichText::new(&self.error).font(regular(12.0)).color(t.red));
        }

        let extra = if !self.custom_address.trim().is_empty() { normalize_address(&self.custom_address) } else { self.selected_candidate.clone() };
        let can_merge = extra.as_ref().is_some_and(|e| !self.existing_addresses.contains(e));

        button_row(ui, |ui| {
            if plain_button(ui, tl!("Cancel")).clicked() {
                done = true;
            }
            if (primary_button(ui, tl!("Merge"), can_merge).clicked() || (enter && can_merge))
                && let Some(other) = extra
            {
                let mut addresses = self.existing_addresses.clone();
                addresses.push(other);
                let name = self.custom_name.trim();
                let params = if name.is_empty() { json!({"addresses": addresses}) } else { json!({"addresses": addresses, "name": name}) };
                match app.execute("mail.mergeCorrespondents", params) {
                    Ok(_) => done = true,
                    Err(err) => self.error = app.refusal_said(&err),
                }
            }
        });
        done
    }
}

fn manual_address_set(mb: &mailcraft_model::Mailbox) -> std::collections::HashSet<String> {
    mb.correspondent_aliases.iter().flat_map(|g| g.addresses.iter().filter_map(|a| normalize_address(a))).collect()
}

fn app_session(app: &MailApp) -> &mailcraft_engine::Session {
    &app.session
}

/// Messages of `key` the reading pane actually shows: the in-conversation search's matches when it
/// is on, else the global search's matches under `full == false`, else the whole conversation. A
/// global search that matched only the name or address falls back to the whole conversation too
/// (#1907). Clicking a row must select one of these, never a message the pane hides.
fn pane_message_ids(app: &MailApp, key: &str, all_accounts: bool, filter: Filter, full: bool) -> Vec<mailcraft_model::Id> {
    let in_query = app.chat_pane.search_query.trim();
    if !in_query.is_empty() {
        return app.session.correspondent_timeline(key, all_accounts, filter, in_query).1.clone();
    }
    let search = app.session.view.search.trim();
    if !search.is_empty() && !full {
        // The cached timeline is the same one the reading pane asks for: a redraw reuses it
        // instead of rebuilding the conversation's identity map and walking every message (#1907).
        let timeline = app.session.correspondent_timeline_counted(key, all_accounts, filter, search);
        if timeline.1 > 0 || !timeline.0.1.is_empty() {
            return timeline.0.1.clone();
        }
    }
    app.session.correspondent_timeline(key, all_accounts, filter, "").1.clone()
}

/// Keep only the part of the selection the conversation shows. A command without explicit ids
/// acts on every selected message, so one hidden by a search, a filter, or a conversation switch
/// must go; an empty intersection empties the selection rather than choosing mail nobody clicked.
/// Called wherever the timeline is shown or not: closing the reading pane must not leave a hidden
/// selection behind (#1907).
fn keep_only_shown_selection(app: &mut MailApp, shown_ids: &[mailcraft_model::Id]) {
    if app.session.sel.focus().is_none() {
        return;
    }
    let shown: Vec<_> = app.session.sel.messages.iter().copied().filter(|id| shown_ids.contains(id)).collect();
    if shown.is_empty() {
        app.session.sel.clear_messages();
    } else if shown != app.session.sel.messages {
        app.session.sel.messages = shown;
        app.session.sel.whole.clear();
        app.session.sel.focus_row = None;
    }
}

fn show_unsearched(app: &mut MailApp, ui: &mut Ui, count: usize) {
    if count > 0 {
        ui.horizontal_wrapped(|ui| {
            ui.label(tln!(
                count,
                "{n} older message wasn't searched: there wasn't time to read it",
                "{n} older messages weren't searched: there wasn't time to read them"
            ));
            if ui.link(tl!("Search again")).clicked() {
                app.session.retry_correspondent_search();
            }
        });
    }
}

/// Render the Contact-based Conversation List panel.
pub fn show_list(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

    let all_accounts = default_all_accounts(&app.session);
    let result = app.session.correspondent_rows_counted(all_accounts, app.session.view.filter, &app.session.view.search);
    let list = &result.0;

    // Preserve the selected conversation while it still exists in the current folder/search scope
    // (for example, opening its last unread message in the Unread tab). Clear or switch only
    // when it disappears from the active scope.
    let keep_selected = app.session.view.filter != Filter::All
        && app
            .session
            .view
            .selected_correspondent
            .as_deref()
            .is_some_and(|k| app.session.correspondent_rows(all_accounts, Filter::All, &app.session.view.search).iter().any(|c| c.key == k));
    if list.is_empty() && !keep_selected {
        app.session.view.selected_correspondent = None;
        app.session.view.selected_correspondent_all_accounts = None;
        app.session.sel.clear_messages();
    } else if !keep_selected {
        let valid = app.session.view.selected_correspondent.as_deref().is_some_and(|k| list.iter().any(|c| c.key == k));
        if !valid {
            let next_key = list[0].key.clone();
            let effective_all = search_all_accounts(&app.session, all_accounts, &app.session.view.search);
            app.session.view.selected_correspondent = Some(next_key.clone());
            app.session.view.selected_correspondent_all_accounts = Some(effective_all);
            // A search can take the selected conversation away and leave another row to show. That is
            // not the owner choosing its mail: showing the first match is enough, and the old
            // selection must not be replaced with a message no click asked for (#1907). With no
            // selection there is nothing to check, so the conversation is not built either.
            if let Some(focus) = app.session.sel.focus() {
                let ids = pane_message_ids(app, &next_key, effective_all, Filter::All, false);
                if !ids.contains(&focus) {
                    app.session.sel.clear_messages();
                }
            }
        }
    }

    // The list is drawn even when the reading pane is closed, so the selection is narrowed here,
    // against the same messages the pane would show. Otherwise a search can hide the selected mail
    // with the pane off and leave an ids-less command acting on it (#1907).
    let narrowing =
        !app.chat_pane.search_query.trim().is_empty() || !app.session.view.search.trim().is_empty() || app.chat_pane.filter != Filter::All;
    if !app.session.sel.messages.is_empty()
        && narrowing
        && let Some(key) = app.session.view.selected_correspondent.clone()
    {
        let scope = app
            .session
            .view
            .selected_correspondent_all_accounts
            .unwrap_or_else(|| search_all_accounts(&app.session, all_accounts, &app.session.view.search));
        let query = app.session.view.search.trim();
        let full = app.chat_pane.show_full_history_for.as_ref().is_some_and(|(k, q)| k == &key && q == query);
        let ids = pane_message_ids(app, &key, scope, app.chat_pane.filter, full);
        keep_only_shown_selection(app, &ids);
    }

    list_header(app, ui, list.len());
    show_unsearched(app, ui, result.1);

    if !app.session.view.search.trim().is_empty() {
        let count_text = tln!(list.len(), "{n} conversation matching search", "{n} conversations matching search");
        let (sr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        ui.painter().rect_filled(sr.shrink2(vec2(6.0, 2.0)), 4.0, t.selection);
        let close = Rect::from_center_size(pos2(sr.max.x - 20.0, sr.center().y), vec2(20.0, 20.0));
        paint_clipped(ui.painter(), pos2(sr.min.x + 14.0, sr.center().y), close.min.x - sr.min.x - 20.0, &count_text, semibold(11.5), t.text);
        let x = ui.interact(close, ui.scope_id().with("contact_search_close"), Sense::click()).on_hover_text(tl!("Clear search"));
        if x.hovered() {
            ui.painter().rect_filled(close, 4.0, t.hover);
        }
        let c = close.center();
        for (a, b) in [(vec2(-4.0, -4.0), vec2(4.0, 4.0)), (vec2(-4.0, 4.0), vec2(4.0, -4.0))] {
            ui.painter().line_segment([c + a, c + b], Stroke::new(1.3, t.text_dim));
        }
        if x.clicked() {
            app.search_text.clear();
            let _ = app.run("view.clearSearch", json!({}));
        }
    }

    if list.is_empty() {
        let r = ui.available_rect_before_wrap();
        ui.expand_to_include_rect(r);
        let msg = if !app.session.view.search.trim().is_empty() {
            tl!("Nothing matches the search.")
        } else if app.session.view.filter != Filter::All {
            tl!("Nothing matches this filter.")
        } else {
            tl!("No conversations yet.")
        };
        ui.painter().text(pos2(r.center().x, r.min.y + 60.0), Align2::CENTER_CENTER, msg, regular(12.5), t.text_dim);
        return;
    }

    let selected_key = app.session.view.selected_correspondent.clone();
    let plain = ui.style().clone();
    if app.overlay_scroll_bars {
        overlay_scroll_style(ui, &t);
    }
    egui::ScrollArea::vertical().id_salt("contact_conversation_list").auto_shrink([false, false]).show_viewport(ui, |ui, viewport| {
        ui.set_style(plain);
        let total_h = ROW_H * list.len() as f32;
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), total_h), Sense::hover());
        let first = ((viewport.min.y / ROW_H).floor().max(0.0) as usize).min(list.len());
        let last = (((viewport.max.y / ROW_H).ceil().max(0.0) as usize) + 1).min(list.len());

        for (idx, item) in list.iter().enumerate().take(last).skip(first) {
            let rect = Rect::from_min_size(pos2(area.min.x, area.min.y + idx as f32 * ROW_H), vec2(area.width(), ROW_H));
            let is_selected = selected_key.as_deref() == Some(item.key.as_str());
            correspondent_row(app, ui, item, rect, is_selected, &t);
        }
    });
}

fn list_header(app: &mut MailApp, ui: &mut Ui, count: usize) {
    let t = Tokens::get(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER_H), Sense::hover());
    ui.painter().line_segment([pos2(r.min.x, r.max.y), pos2(r.max.x, r.max.y)], Stroke::new(1.0, t.border_faint));

    // Menu button on the right.
    let menu_rect = Rect::from_center_size(pos2(r.max.x - 20.0, r.center().y), vec2(26.0, 26.0));
    let menu_resp = ui.interact(menu_rect, ui.scope_id().with("contact_list_menu"), Sense::click()).on_hover_text(tl!("Conversation options"));
    if menu_resp.hovered() {
        ui.painter().rect_filled(menu_rect, 4.0, t.hover);
    }
    icons::paint(ui.painter(), Rect::from_center_size(menu_rect.center(), vec2(16.0, 16.0)), "more", t.icon, t.accent);

    let all_accounts = app.session.view.contact_all_accounts;
    let desc = app.session.view.sort_descending;
    let filter = app.session.view.filter;
    egui::Popup::menu(&menu_resp).show(|ui| {
        ui.set_min_width(185.0);
        if app.session.mailbox.accounts.len() > 1 {
            mi_check(ui, app, "All Accounts", all_accounts, "view.contactConversations", json!({"allAccounts": !all_accounts}));
            ui.separator();
        }
        mi(ui, app, "Reverse Sort", "view.reverseSort", json!({}));
        let sort_note = if desc { tl!("Newest on top") } else { tl!("Oldest on top") };
        ui.label(egui::RichText::new(format!("   {sort_note}")).font(regular(11.0)).color(t.text_dim));
        ui.separator();
        mi_check(ui, app, "Group by Address", true, "view.contactConversations", json!({"value": false}));
        mi_check(ui, app, "Show as Conversations", false, "view.conversations", json!({"value": true}));
        ui.separator();
        for f in Filter::ALL {
            mi_check(ui, app, f.label(), f == filter, "view.filter", json!({"value": f}));
        }
    });

    // Left: All / Unread tabs + count.
    let mut x = r.min.x + 16.0;
    for f in [Filter::All, Filter::Unread] {
        let on = filter == f;
        let label = tl!(f.label());
        let w = crate::widgets::text_w(ui, label, 14.5) + 4.0;
        let tab = Rect::from_min_max(pos2(x, r.min.y + 12.0), pos2(x + w, r.max.y));
        let resp = ui.interact(tab, ui.scope_id().with(("contact_tab", f)), Sense::click());
        paint_clipped(ui.painter(), pos2(x + 2.0, r.center().y + 2.0), w, label, regular(14.5), if on { t.accent_text } else { t.text });
        let under = Rect::from_min_max(pos2(tab.min.x, r.max.y - 2.0), tab.max);
        if on {
            ui.painter().rect_filled(under, 0.0, t.accent_text);
        } else if resp.hovered() {
            ui.painter().rect_filled(under, 0.0, t.border_strong);
        }
        if resp.clicked() && !on {
            let _ = app.run("view.filter", json!({"value": f}));
        }
        x = tab.max.x + 14.0;
    }

    let badge = tln!(count, "{n} contact", "{n} contacts");
    let badge_w = crate::widgets::text_w(ui, &badge, 11.5);
    let max_badge_room = (menu_rect.min.x - x - 14.0).max(0.0);
    if max_badge_room >= 24.0 {
        let shown_w = badge_w.min(max_badge_room);
        paint_clipped(ui.painter(), pos2(menu_rect.min.x - 8.0 - shown_w, r.center().y + 2.0), shown_w, &badge, regular(11.5), t.text_dim);
    }
}

fn correspondent_row(app: &mut MailApp, ui: &mut Ui, item: &CorrespondentSummary, rect: Rect, selected: bool, t: &Tokens) {
    let resp = ui.interact(rect, ui.make_persistent_id(("correspondent_row", &item.key)), Sense::click());
    app.hit.add("correspondentRow", crate::ribbon::hit_id(&item.key), rect);

    let bg = if selected {
        t.selection
    } else if resp.hovered() {
        t.hover_subtle
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect.shrink2(vec2(2.0, 1.0)), 4.0, bg);
    }
    if selected {
        ui.painter().rect_filled(
            Rect::from_min_size(pos2(rect.min.x + 2.0, rect.min.y + 8.0), vec2(3.0, rect.height() - 16.0)),
            1.5,
            t.selection_edge,
        );
    }
    ui.painter().line_segment([pos2(rect.min.x + 62.0, rect.max.y), pos2(rect.max.x - 10.0, rect.max.y)], Stroke::new(1.0, t.border_faint));

    // Avatar.
    let av_center = pos2(rect.min.x + 32.0, rect.center().y);
    let av_addr = Address::new(&item.name, &item.primary_email);
    crate::sender_images::contact_avatar(app, ui, av_center, AVATAR_R, &av_addr);

    // Top row: Name (+ merged pill) on left, timestamp on right.
    let text_x = rect.min.x + 60.0;
    let time_text =
        crate::dates::list_label(item.latest_when, app.session.now(), app.session.offset_at(item.latest_when), app.session.prefs.twelve_hour);
    let time_w = crate::widgets::text_w(ui, &time_text, 11.0);
    let time_color = if item.unread_count > 0 { t.accent_text } else { t.text_dim };
    ui.painter().text(pos2(rect.max.x - 12.0, rect.min.y + 22.0), Align2::RIGHT_CENTER, &time_text, regular(11.0), time_color);

    let name_font = if item.unread_count > 0 { semibold(14.0) } else { regular(14.0) };
    let merged_w = if item.addresses.len() > 1 { 26.0 } else { 0.0 };
    let name_room = (rect.max.x - 18.0 - time_w - text_x - merged_w).max(40.0);
    paint_clipped(ui.painter(), pos2(text_x, rect.min.y + 22.0), name_room, &item.name, name_font, t.text);

    if item.addresses.len() > 1 {
        let name_actual = crate::widgets::text_w(ui, &item.name, 14.0).min(name_room);
        let pill = Rect::from_min_size(pos2(text_x + name_actual + 6.0, rect.min.y + 14.0), vec2(20.0, 16.0));
        ui.painter().rect_filled(pill, 8.0, t.pill_quiet);
        ui.painter().text(pill.center(), Align2::CENTER_CENTER, item.addresses.len().to_string(), regular(10.0), t.text_dim);
    }

    // Bottom row: latest snippet (subject + preview, "You: " if outgoing) + unread badge pill on right.
    let badge_w = if item.unread_count > 0 {
        let badge = if item.unread_count > 99 { "99+".to_string() } else { item.unread_count.to_string() };
        let bw = (crate::widgets::text_w(ui, &badge, 10.5) + 12.0).max(20.0);
        let br = Rect::from_min_size(pos2(rect.max.x - 12.0 - bw, rect.min.y + 37.0), vec2(bw, 18.0));
        ui.painter().rect_filled(br, 9.0, t.accent);
        ui.painter().text(br.center(), Align2::CENTER_CENTER, &badge, semibold(10.5), t.on_accent);
        // The badge counts unread in the list's scope (folder, search and All Accounts), not in the
        // whole conversation the reading pane shows (#1958). Say so on hover and to screen readers.
        let unread = ui.interact(br, ui.make_persistent_id(("correspondent_unread", &item.key)), Sense::hover());
        let label = tln!(item.unread_count, "{n} unread in this list", "{n} unread in this list");
        let tip = tln!(
            item.unread_count,
            "{n} unread in this list — the current folder, search and All Accounts scope. The reading pane counts the whole conversation.",
            "{n} unread in this list — the current folder, search and All Accounts scope. The reading pane counts the whole conversation."
        );
        unread.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
        unread.on_hover_text(tip);
        bw + 8.0
    } else {
        0.0
    };

    let subj = if item.latest_subject.trim().is_empty() { tl!("(no subject)") } else { item.latest_subject.trim() };
    let snippet = if item.latest_outgoing {
        if item.latest_preview.is_empty() { format!("{}: {subj}", tl!("You")) } else { format!("{}: {subj} — {}", tl!("You"), item.latest_preview) }
    } else if item.latest_preview.is_empty() {
        subj.to_string()
    } else {
        format!("{subj} — {}", item.latest_preview)
    };
    let snippet_room = (rect.max.x - 14.0 - badge_w - text_x).max(40.0);
    paint_clipped(ui.painter(), pos2(text_x, rect.min.y + 46.0), snippet_room, &snippet, regular(12.0), t.text_dim);

    if resp.clicked() {
        let effective_all = search_all_accounts(&app.session, default_all_accounts(&app.session), &app.session.view.search);
        let search = app.session.view.search.trim().to_string();
        let full_shown = app.chat_pane.show_full_history_for.as_ref().is_some_and(|(k, q)| k == &item.key && q == &search);
        let in_query = app.chat_pane.search_query.trim();
        let narrowed = app.chat_pane.filter != Filter::All || !in_query.is_empty() || (!search.is_empty() && !full_shown);
        let shown = pane_message_ids(app, &item.key, effective_all, app.chat_pane.filter, full_shown);
        let mut params = json!({"key": item.key, "allAccounts": effective_all});
        // A search-narrowed reading pane shows specific messages: select the last of those, not a
        // message the pane hides (#1907).
        if narrowed && let Some(&last) = shown.last() {
            params["messageId"] = json!(last);
        }
        if shown.is_empty() {
            // Nothing is shown under the current filter/search: opening the conversation must not
            // mark an invisible message read (#1907).
            params["markRead"] = json!(false);
        }
        let _ = app.run("mail.selectCorrespondent", params);
        app.chat_pane.scroll_to_bottom = true;
    }

    let key = item.key.clone();
    let name = item.name.clone();
    let primary_email = item.primary_email.clone();
    let addresses = item.addresses.clone();
    let manually_merged = item.manually_merged;
    resp.context_menu(|ui| {
        ui.set_min_width(190.0);
        if ui.button(tl!("New Email to Contact")).clicked() {
            let to = Address::new(&name, &primary_email).full();
            let _ = app.run("mail.new", json!({"to": to}));
            ui.close();
        }
        if ui.button(tl!("Merge with Another Address…")).clicked() {
            app.dialog = Some(crate::dialogs::Dialog::MergeCorrespondents(Box::new(MergeDialog::open(app, &key, &name, &addresses))));
            ui.close();
        }
        if manually_merged && addresses.len() > 1 {
            ui.menu_button(tl!("Split Merged Address"), |ui| {
                for addr in &addresses {
                    if ui.button(addr).clicked() {
                        let _ = app.run("mail.unmergeCorrespondent", json!({"address": addr}));
                        ui.close();
                    }
                }
            });
        }
        // The selected conversation's own scope is what the reading pane and its header act on: an
        // explicit choice made when it was opened wins over the list's default, or this menu would
        // mark read across accounts while the pane shows one account (#1907).
        let listed = search_all_accounts(&app.session, default_all_accounts(&app.session), &app.session.view.search);
        let scope = if app.session.view.selected_correspondent.as_deref() == Some(key.as_str()) {
            app.session.view.selected_correspondent_all_accounts.unwrap_or(listed)
        } else {
            listed
        };
        let (_, all_ids) = messages_for(&app.session, &key, scope, Filter::Unread, "");
        if !all_ids.is_empty() && ui.button(tl!("Mark All as Read")).clicked() {
            let _ = app.run("mail.markRead", json!({"ids": all_ids}));
            ui.close();
        }
    });
}

/// Render the Contact-based Chat Reading Pane in `CentralPanel`.
pub fn show_reading(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let default_all = default_all_accounts(&app.session);
    let key =
        app.session.view.selected_correspondent.clone().or_else(|| {
            app.session.correspondent_rows(default_all, app.session.view.filter, &app.session.view.search).first().map(|c| c.key.clone())
        });

    let Some(key) = key else {
        let r = ui.available_rect_before_wrap();
        icons::paint(
            ui.painter(),
            Rect::from_center_size(pos2(r.center().x, r.min.y + r.height() * 0.38), vec2(56.0, 56.0)),
            "people",
            t.border_strong,
            t.border_strong,
        );
        ui.painter().text(
            pos2(r.center().x, r.min.y + r.height() * 0.38 + 50.0),
            Align2::CENTER_CENTER,
            tl!("Select a correspondent to read"),
            regular(13.0),
            t.text_dim,
        );
        return;
    };

    let all_accounts = app
        .session
        .view
        .selected_correspondent_all_accounts
        .unwrap_or_else(|| search_all_accounts(&app.session, default_all, &app.session.view.search));
    let in_filter = app.chat_pane.filter;
    let in_query = app.chat_pane.search_query.clone();
    let timeline = app.session.correspondent_timeline_counted(&key, all_accounts, in_filter, &in_query);
    show_unsearched(app, ui, timeline.1);
    let (summary, message_ids) = timeline.0.as_ref();
    let Some(summary) = summary else {
        let r = ui.available_rect_before_wrap();
        ui.painter().text(
            pos2(r.center().x, r.min.y + r.height() * 0.4),
            Align2::CENTER_CENTER,
            tl!("No messages in this conversation"),
            regular(13.0),
            t.text_dim,
        );
        return;
    };

    // If an attachment preview was requested for a message in this conversation, render it here
    // using the shared attachment preview host instead of hiding the preview behind the timeline.
    if let Some(preview_id) = crate::attachment_preview::active_message(app) {
        let in_conv = message_ids.contains(&preview_id)
            || app.session.correspondent_timeline(&summary.key, all_accounts, Filter::All, "").1.contains(&preview_id);
        if in_conv && let Some(pm) = app.session.mailbox.messages.get(&preview_id).cloned() {
            crate::attachment_preview::show(app, ui, &pm);
            return;
        }
        crate::attachment_preview::close(app);
    }

    // When a global Mail search matched specific messages (such as an older subject outside the
    // default 50-message tail), surface those matching messages first with a one-click option to
    // view the full conversation; if the search matched only the correspondent name/email, show full history.
    let global_query = app.session.view.search.trim().to_string();
    let force_full = app.chat_pane.show_full_history_for.as_ref().is_some_and(|(k, q)| k == &summary.key && q == &global_query);
    let hits;
    let timeline_ids: &[mailcraft_model::Id] = if !global_query.is_empty() && in_query.trim().is_empty() && !force_full {
        hits = app.session.correspondent_timeline_counted(&summary.key, all_accounts, in_filter, &global_query);
        show_unsearched(app, ui, hits.1);
        let hit_ids = &hits.0.1;
        if hit_ids.is_empty() && hits.1 == 0 {
            message_ids
        } else {
            let shown_ids = hit_ids;
            let banner = egui::Frame::NONE.fill(t.selection).inner_margin(egui::Margin { left: 16, right: 12, top: 6, bottom: 6 }).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                    ui.label(
                        egui::RichText::new(tln!(shown_ids.len(), "Showing {n} message matching search", "Showing {n} messages matching search"))
                            .font(regular(12.0))
                            .color(t.text),
                    );
                    if ui.link(egui::RichText::new(tl!("Show full conversation")).font(semibold(12.0))).clicked() {
                        app.chat_pane.show_full_history_for = Some((summary.key.clone(), global_query.clone()));
                    }
                });
            });
            let br = banner.response.rect;
            ui.painter().line_segment([pos2(br.min.x, br.max.y), pos2(br.max.x, br.max.y)], Stroke::new(1.0, t.border_faint));
            shown_ids
        }
    } else {
        message_ids
    };

    keep_only_shown_selection(app, timeline_ids);

    let avatar_addr = Address::new(&summary.name, &summary.primary_email);
    let subtitle = if summary.addresses.len() > 1 { summary.addresses.join(", ") } else { summary.primary_email.clone() };
    let badge = (summary.addresses.len() > 1).then(|| tln!(summary.addresses.len(), "{n} address", "{n} addresses"));

    let header = ChatHeader {
        key: &summary.key,
        title: &summary.name,
        subtitle: &subtitle,
        avatar_address: Some(&avatar_addr),
        badge,
        total_messages: summary.message_count,
        unread_count: summary.unread_count,
        conversation_scope: true,
    };

    let has_unread = summary.unread_count > 0;
    let sum_key = summary.key.clone();
    let sum_name = summary.name.clone();
    let sum_email = summary.primary_email.clone();
    let sum_addrs = summary.addresses.clone();

    show_timeline(app, ui, header, timeline_ids, all_accounts, move |app, ui| {
        if has_unread {
            let mark_btn = crate::widgets::icon_text_button(ui, "markAllRead", tl!("Mark All Read"), true);
            app.hit.add("contactMarkAllRead", 0, mark_btn.rect);
            if mark_btn.clicked() {
                let (_, unread_ids) = messages_for(&app.session, &sum_key, all_accounts, Filter::Unread, "");
                let _ = app.run("mail.markRead", json!({"ids": unread_ids}));
            }
        }
        let merge_btn = crate::widgets::icon_button(ui, "mergeContacts", tl!("Merge addresses…"), 16.0, true);
        app.hit.add("contactMerge", 0, merge_btn.rect);
        if merge_btn.clicked() {
            app.dialog = Some(crate::dialogs::Dialog::MergeCorrespondents(Box::new(MergeDialog::open(app, &sum_key, &sum_name, &sum_addrs))));
        }
        let new_btn = crate::widgets::icon_button(ui, "newMail", tl!("New email to contact"), 16.0, true);
        app.hit.add("contactNewMail", 0, new_btn.rect);
        if new_btn.clicked() {
            let to = Address::new(&sum_name, &sum_email).full();
            let _ = app.run("mail.new", json!({"to": to}));
        }
    });
}
