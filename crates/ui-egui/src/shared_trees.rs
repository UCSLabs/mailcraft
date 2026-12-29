// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The mailboxes shared with an IMAP account in the folder pane (#1496): each a line of its own
//! under the account's folders, shut until the owner opens it, in a colour of its own that its
//! folders and its mail are drawn in too.
//!
//! Which they are, and what is in each, is the mailbox's to say
//! ([`mailcraft_model::Mailbox::shared_trees`]). What is kept here is how they are shown: the
//! folders of theirs that are open ([`crate::UiState::open_folders`]) and the colour each was given
//! ([`crate::UiState::shared_colors`]).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use egui::{Rect, Sense, Ui, pos2, vec2};
use mailcraft_engine::counts::FolderCounts;
use mailcraft_model::{ACCOUNT_COLORS, Folder, Id, Mailbox, Rgb, SharedTree, SharedTrees};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::MailApp;
use crate::nav::{self, Count};
use crate::theme::{Tokens, paint_clipped, regular, semibold};

/// How tall the line of a shared mailbox is.
pub(crate) const LINE_H: f32 = 32.0;
/// The gap between its name and its domain.
const DOMAIN_GAP: f32 = 6.0;
/// How much higher the domain is centred than the name, to stand on the same line of writing.
const DOMAIN_UP: f32 = 1.0;
/// The most colours and open folders kept.
const MAX_KEPT: usize = 10_000;

/// The colour a shared mailbox was given.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedColor {
    /// The mailbox, by the id of its folder ([`SharedTree::id`]).
    pub folder: Id,
    /// `#RRGGBB`.
    pub color: String,
}

/// A shared mailbox as a list of folders away from the pane names it, as [`nav::account_name`]
/// names an account: its name, and whose it is on the server.
pub(crate) fn full_name(owner: &str) -> String {
    let (name, domain) = mailcraft_model::shared_name(owner);
    if domain.is_empty() { name } else { format!("{name} ({})", mailcraft_names::shown(owner, 254)) }
}

/// The colours a settings file holds: what isn't one is left out, never the rest of the file.
pub(crate) fn read_colors<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<SharedColor>, D::Error> {
    let read = serde_json::Value::deserialize(d)?;
    let list = read.as_array().map(Vec::as_slice).unwrap_or_default();
    Ok(list
        .iter()
        .take(MAX_KEPT)
        .filter_map(|v| serde_json::from_value::<SharedColor>(v.clone()).ok())
        .filter(|c| Rgb::parse(&c.color).is_some())
        .collect())
}

/// The shared mailboxes as the mailbox last had them, with the colour of each.
#[derive(Default)]
pub(crate) struct Kept {
    of: Option<(u64, u64, usize)>,
    found: Arc<SharedTrees>,
    colors: Vec<Rgb>,
}

impl MailApp {
    /// The mailboxes shared with the accounts here, worked out once per change to the mailbox. One
    /// seen for the first time is given its colour.
    pub(crate) fn shared_trees(&mut self) -> Arc<SharedTrees> {
        let now = (self.session.openings(), self.session.rev(), self.session.mailbox.folders.len());
        if self.shared.of != Some(now) {
            let found = self.session.mailbox.shared_trees();
            let colors = self.colors_for(&found);
            self.shared = Kept { of: Some(now), found: Arc::new(found), colors };
        }
        self.shared.found.clone()
    }

    /// The colour of each of `all`: the one it has, or the next that the fewest of the accounts and
    /// the others have; of those, one that no mailbox which isn't here now had, since it may be back.
    fn colors_for(&mut self, all: &SharedTrees) -> Vec<Rgb> {
        let kept: HashMap<Id, Rgb> = self.ui.shared_colors.iter().filter_map(|c| Some((c.folder, Rgb::parse(&c.color)?))).collect();
        // (The first of the colours, blue, is the window's own accent unless the owner chose
        // another, which the accounts' own folders are drawn in: it is taken too.)
        let window = ACCOUNT_COLORS.first().copied();
        let accounts = self.session.mailbox.account_rows().into_iter().filter_map(|a| a.color).chain(window);
        // How many have each, of those here and of all there were.
        let mut taken = [(0usize, 0usize); ACCOUNT_COLORS.len()];
        for color in accounts.chain(all.mailboxes.iter().filter_map(|m| kept.get(&m.id).copied())) {
            for (n, _) in taken.iter_mut().zip(ACCOUNT_COLORS).filter(|(_, c)| *c == color) {
                n.0 += 1;
            }
        }
        for color in kept.values() {
            for (n, _) in taken.iter_mut().zip(ACCOUNT_COLORS).filter(|(_, c)| c == color) {
                n.1 += 1;
            }
        }
        let mut colors = Vec::with_capacity(all.mailboxes.len());
        for m in &all.mailboxes {
            let color = kept.get(&m.id).copied().unwrap_or_else(|| {
                let Some((n, color)) = taken.iter_mut().zip(ACCOUNT_COLORS).min_by_key(|(n, _)| **n) else { return Rgb::default() };
                n.0 += 1;
                self.ui.shared_colors.push(SharedColor { folder: m.id, color: color.hex() });
                color
            });
            colors.push(color);
        }
        // The oldest go first.
        let past = self.ui.shared_colors.len().saturating_sub(MAX_KEPT);
        self.ui.shared_colors.drain(..past);
        colors
    }

    /// The colours what is in `folder` is drawn in: those of the shared mailbox it is in, or else
    /// the window's own.
    pub(crate) fn folder_tokens(&self, ctx: &egui::Context, folder: Id) -> Tokens {
        let t = Tokens::get(ctx);
        let color = self.shared.found.index_of(folder).and_then(|n| self.shared.colors.get(n).copied());
        color.map_or(t, |color| t.of_color(ctx, color))
    }

    /// Whether `folder` keeps its place before the others of its shared mailbox, as Inbox does.
    pub(crate) fn shared_leads(&self, folder: Id) -> bool {
        self.shared.found.leads(folder)
    }

    /// Whether what is under the folder or heading `id` is folded away in the pane: in a shared
    /// mailbox until the owner opens it, elsewhere once they folded it.
    pub(crate) fn folded(&self, id: Id) -> bool {
        if self.shared.found.index_of(id).is_some() { !self.ui.open_folders.contains(&id) } else { self.ui.collapsed_folders.contains(&id) }
    }

    /// `ui.toggleFolder`: folds what is under `id` away, or shows it. Whether it is folded now.
    pub(crate) fn toggle_folder(&mut self, id: Id) -> bool {
        let shared = self.shared_trees().index_of(id).is_some();
        let kept = if shared { &mut self.ui.open_folders } else { &mut self.ui.collapsed_folders };
        match kept.iter().position(|x| *x == id) {
            Some(i) => {
                kept.remove(i);
            }
            None => kept.push(id),
        }
        self.folded(id)
    }
}

/// What a settings file holds of the shared mailboxes, cut to what is kept.
pub(crate) fn sanitize(ui: &mut crate::UiState) {
    ui.open_folders.truncate(MAX_KEPT);
    ui.shared_colors.truncate(MAX_KEPT);
}

/// What the folder pane needs of the shared mailboxes for one frame.
pub(crate) struct Pane {
    pub all: Arc<SharedTrees>,
    open: HashSet<Id>,
    /// The unread mail in each, by its number.
    unread: Vec<usize>,
}

impl Pane {
    pub fn new(app: &mut MailApp, counts: &FolderCounts) -> Pane {
        let all = app.shared_trees();
        let mut unread = vec![0usize; all.mailboxes.len()];
        if !unread.is_empty() {
            for f in &app.session.mailbox.folders {
                let held = counts.folder(f.id);
                if let Some(sum) = all.index_of(f.id).and_then(|n| unread.get_mut(n))
                    && let Count::Unread(n) = Count::of(f.kind, held.total, held.unread)
                {
                    *sum = sum.saturating_add(n);
                }
            }
        }
        Pane { all, open: app.ui.open_folders.iter().copied().collect(), unread }
    }

    /// The folders of theirs that are folded away, for what each hides ([`nav::unread_under_folded`]).
    pub fn folded<'a>(&'a self, folders: &'a [Folder]) -> impl Iterator<Item = Id> + 'a {
        folders.iter().map(|f| f.id).filter(|id| self.all.index_of(*id).is_some() && !self.open.contains(id))
    }

    /// The unread mail of all that `account` was given, which its own heading doesn't count.
    pub fn unread_with(&self, account: Id) -> usize {
        self.all.with(account).fold(0, |sum, (n, _)| sum.saturating_add(self.unread.get(n).copied().unwrap_or(0)))
    }

    /// The mailboxes shared with `account`, each by its number with its folders as the pane lists
    /// them (none while it is shut), out of `tree`, all of the account's folders. They are a level
    /// further in than an account's own, so that the arrow of one isn't taken for a mailbox's.
    pub fn rows(&self, mailbox: &Mailbox, tree: &nav::Tree<'_>, account: Id) -> Vec<(usize, Vec<(Folder, usize, bool)>)> {
        let folded = |id: Id| !self.open.contains(&id);
        let listed = |m: &SharedTree| {
            let mut out = Vec::new();
            for f in m.first.iter().filter_map(|id| mailbox.folder(*id)) {
                // (The mailbox's own level, where it is a row, has its folders beside it.)
                let has_children = !self.all.is_top(f.id) && tree.get(&Some(f.id)).is_some_and(|under| !under.is_empty());
                out.push((f.clone(), 0, has_children));
                if has_children && !folded(f.id) {
                    nav::list_under(tree, &folded, Some(f.id), 1, &mut out);
                }
            }
            for (_, depth, _) in &mut out {
                *depth = depth.saturating_add(1);
            }
            out
        };
        self.all.with(account).map(|(n, m)| (n, if folded(m.id) { Vec::new() } else { listed(m) })).collect()
    }

    /// Takes the shared mailboxes out of `tree`, all of an account's folders: its own stay.
    pub fn leave_out(&self, tree: &mut nav::Tree<'_>) {
        if !self.all.mailboxes.is_empty() {
            for under in tree.values_mut() {
                under.retain(|f| !self.all.is_apart(f.id));
            }
        }
    }
}

/// The line of a shared mailbox: an arrow, its name in its colour and its domain beside it, and
/// while it is shut the unread mail of everything in it. A click opens or shuts it.
pub(crate) fn line(app: &mut MailApp, ui: &mut Ui, pane: &Pane, number: usize) {
    let Some(m) = pane.all.mailboxes.get(number) else { return };
    let t = app.folder_tokens(ui.ctx(), m.id);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), LINE_H), Sense::hover());
    app.hit.add("sharedMailbox", m.id, r);
    if !ui.is_rect_visible(r) {
        return;
    }
    let resp = ui.interact(r, ui.scope_id().with(("shared_mailbox", m.id)), Sense::click());
    let open = pane.open.contains(&m.id);
    let y = r.center().y;
    nav::chevron(ui.painter(), pos2(r.min.x + nav::CHEVRON_X, y), nav::HEADING_CHEVRON, open, if resp.hovered() { t.accent_text } else { t.text });
    let count = if open { Count::Nothing } else { nav::folded_count(pane.unread.get(number).copied().unwrap_or(0)) };
    let end = nav::count_pill(ui, &t, r, count, false);
    if count != Count::Nothing {
        app.hit.add("sharedMailboxCount", m.id, Rect::from_min_max(pos2(end, r.min.y), r.max));
    }
    let (name, domain) = m.name();
    let left = r.min.x + nav::NAME_LEFT;
    let font = semibold(nav::HEADING_SIZE);
    let width = crate::theme::text_width(ui.painter(), &name, &font, 0.0, t.accent_text);
    paint_clipped(ui.painter(), pos2(left, y), (end - left).max(0.0), &name, font, t.accent_text);
    let left = left + width + DOMAIN_GAP;
    if !domain.is_empty() && end > left {
        // (On the name's line of writing.)
        paint_clipped(ui.painter(), pos2(left, y - DOMAIN_UP), end - left, &domain, regular(nav::NAME_SIZE), t.text_dim);
    }
    let address = mailcraft_names::shown(&m.owner, 256);
    let said = match count {
        Count::Unread(n) => format!("{address}, {}", tln!(n, "{n} unread", "{n} unread")),
        _ => address.clone(),
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &said));
    ui.ctx().accesskit_node_builder(resp.id, |node| node.set_expanded(open));
    if resp.has_focus() {
        ui.painter().rect_stroke(r.shrink2(vec2(6.0, 2.0)), 6.0, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
    }
    let resp = crate::widgets::tip(resp, address);
    if resp.clicked() {
        let _ = app.execute("ui.toggleFolder", json!({"id": m.id}));
    }
    resp.context_menu(|ui| {
        ui.set_min_width(190.0);
        // Its place among the others shared with the account, as its folder had.
        let peers = nav::reorder_peers(app, m.id, false);
        for (label, up) in [(tl!("Move Up"), true), (tl!("Move Down"), false)] {
            let before = nav::move_before(&peers, m.id, up);
            if ui.add_enabled(before.is_some(), egui::Button::new(label).min_size(vec2(180.0, 0.0))).clicked() {
                if let Some(before) = before {
                    let _ = app.run("folder.reorder", json!({"id": m.id, "before": before}));
                }
                ui.close();
            }
        }
        ui.separator();
        if ui.add(egui::Button::new(tl!("Properties…")).min_size(vec2(180.0, 0.0))).clicked() {
            let _ = app.run("folder.properties", json!({"id": m.id}));
            ui.close();
        }
    });
}

#[cfg(test)]
#[path = "shared_trees_tests.rs"]
mod shared_trees_tests;
