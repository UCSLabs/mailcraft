// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options (#3167): the settings, on a page for each subject, and the search that finds
//! one of them.
//!
//! Every setting is a [`Setting`] of one table ([`all`]; each page's part of it is in a file of
//! its own under `options/`): the page and the group it is under, its label, the related words it
//! is also found by, its tooltip, and how it is drawn and set. A page is drawn from that table
//! and from nothing else, so a setting that is on a page is found by the search too. To add a
//! setting, add its entry to its page's table.
//!
//! What a setting needs explained is in its tooltip, on its label and on its control; the page
//! itself says only what the settings are, and states (what is kept, what is in the way).
//! Changing one runs its command, as everywhere.

use std::ops::Range;

use egui::text::{LayoutJob, TextFormat};
use egui::{Rect, Sense, Stroke, Ui, pos2, vec2};
use mailcraft_model::words;
use serde_json::Value;

use crate::theme::{Tokens, regular, semibold};
use crate::{MailApp, icons, widgets};

mod accent_picker;
mod accounts;
mod appearance;
mod calendar;
mod date_format;
mod general;
mod notifications;
mod reading;
mod security;
#[cfg(test)]
pub(crate) mod tests;
mod writing;

pub(crate) use writing::{DICTIONARY, SPELLING};

/// The widest a page of settings gets, however wide the window is: one column, its controls near
/// their labels.
pub(crate) const PAGE_W: f32 = 680.0;
/// How tall a setting's row is at least.
const ROW_H: f32 = 39.0;
/// How far in a setting is that belongs to the one above it.
const INSET: f32 = 18.0;
/// The room between a label and its control.
const GAP: f32 = 14.0;
/// A control that leaves its label less room than this goes under it.
const LABEL_MIN: f32 = 150.0;
/// Drop-downs whose widths differ by no more than this are made one width.
const NEARLY: f32 = 64.0;
/// The most characters the search takes.
const FIND_MAX: usize = 200;

/// A page of File › Options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    General,
    Appearance,
    Reading,
    Writing,
    Notifications,
    Calendar,
    Accounts,
    Security,
}

impl Section {
    /// In the order of the column.
    pub(crate) const ALL: [Section; 8] = [
        Section::General,
        Section::Appearance,
        Section::Reading,
        Section::Writing,
        Section::Notifications,
        Section::Calendar,
        Section::Accounts,
        Section::Security,
    ];

    /// What `ui.backstage` calls it (`section`).
    pub(crate) fn code(self) -> &'static str {
        match self {
            Section::General => "general",
            Section::Appearance => "appearance",
            Section::Reading => "reading",
            Section::Writing => "writing",
            Section::Notifications => "notifications",
            Section::Calendar => "calendar",
            Section::Accounts => "accounts",
            Section::Security => "security",
        }
    }

    pub(crate) fn from_code(code: &str) -> Option<Section> {
        Section::ALL.into_iter().find(|s| s.code() == code)
    }

    /// Its name in the column and over its page (English; translated with `tl!` where shown).
    pub(crate) fn label(self) -> &'static str {
        match self {
            Section::General => tl_later!("General"),
            Section::Appearance => tl_later!("Appearance"),
            Section::Reading => tl_later!("Reading"),
            Section::Writing => tl_later!("Writing"),
            Section::Notifications => tl_later!("Notifications"),
            Section::Calendar => tl_later!("Calendar"),
            Section::Accounts => tl_later!("Accounts and sync"),
            Section::Security => tl_later!("Security"),
        }
    }

    pub(crate) fn icon(self) -> &'static str {
        match self {
            Section::General => "options",
            Section::Appearance => "appearance",
            Section::Reading => "book",
            Section::Writing => "edit",
            Section::Notifications => "bell",
            Section::Calendar => "calendar",
            Section::Accounts => "sync",
            Section::Security => "shield",
        }
    }
}

/// Where File › Options is. Nothing of it is saved: File opens on Info at each start.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// The page in view.
    pub section: Section,
    /// What the search looks for; the pages with hits are shown in place of the one in view.
    pub find: String,
    /// The group to bring in view at the next frame (its English name in the table), for what
    /// opens Options at a place.
    pub reveal: Option<&'static str>,
}

/// A setting: an entry of the table the pages are drawn from.
pub(crate) struct Setting {
    pub page: Section,
    /// The heading it is under. The settings of a group follow each other in the table.
    pub group: &'static str,
    /// Its label (English, marked with `tl_later!`).
    pub label: &'static str,
    /// Its label when that says a state too (a count); `label` still names it in the table.
    pub label_now: Option<fn(&MailApp) -> String>,
    /// Other words it is looked for by, translated as one text.
    pub words: &'static str,
    /// What it does, in its tooltip (English, marked with `tl_later!`; empty for none).
    pub tip: &'static str,
    /// What its tooltip says on top of that, as things are now.
    pub tip_now: Option<fn(&MailApp) -> Option<String>>,
    /// What stands under it in sight, not in its tooltip: what the owner is to know before they
    /// turn it on, or why it doesn't do all it says here.
    pub note: Option<fn(&MailApp) -> Option<String>>,
    /// Whether there is such a setting on this computer, in this build, with these accounts.
    pub shown: fn(&MailApp) -> bool,
    /// Whether it does anything as the others are set: greyed otherwise.
    pub enabled: fn(&MailApp) -> bool,
    /// Whether its label would only say the heading again: its control is on the heading's line,
    /// and the heading stands for the label. (For the first setting of a group.)
    pub on_heading: bool,
    /// Whether it belongs to the one above it, and is a little in under it.
    pub sub: bool,
    /// What its control is called in the hit map (empty for none).
    pub hit: &'static str,
    pub kind: Kind,
    /// What stands under it on its card: a list, a state, what is in the way.
    pub below: Option<fn(&mut MailApp, &mut Ui, &Tokens)>,
    /// What stands at the foot of its group's card, once, whichever settings of the group are
    /// shown: what is in the way of them all.
    pub foot: Option<fn(&mut MailApp, &mut Ui, &Tokens)>,
}

/// How a setting is set.
pub(crate) enum Kind {
    Switch {
        on: fn(&MailApp) -> bool,
        set: fn(&mut MailApp, bool),
    },
    /// One of a list: a drop-down, or side by side when they are `few` and there is room.
    Pick {
        choices: fn(&MailApp) -> Vec<Choice>,
        set: fn(&mut MailApp, &Value),
        few: bool,
    },
    /// Drawn by a function of its own, at the end of the row. It names its controls after the
    /// setting ([`Row::label`]).
    Own(fn(&mut MailApp, &mut Ui, &Row<'_>)),
    /// Nothing to set: a line that says a state.
    Said,
}

/// What a [`Kind::Own`] is given of its row.
pub(crate) struct Row<'a> {
    pub label: &'a str,
    pub tip: &'a str,
    pub t: &'a Tokens,
}

/// A value a setting can have.
pub(crate) struct Choice {
    pub name: String,
    pub tip: &'static str,
    pub value: Value,
    /// It is the one in use.
    pub on: bool,
}

pub(crate) fn choice(name: impl Into<String>, value: impl Into<Value>, on: bool) -> Choice {
    Choice { name: name.into(), tip: "", value: value.into(), on }
}

/// A choice among numbers: `offered`, and the one in use when a file or a script set another.
fn numbers(offered: &[u32], now: u32, name: impl Fn(u32) -> String) -> Vec<Choice> {
    let mut all = offered.to_vec();
    if !all.contains(&now) {
        all.push(now);
    }
    all.into_iter().map(|n| choice(name(n), n, n == now)).collect()
}

/// What an entry of the table says nothing of.
const BASE: Setting = Setting {
    page: Section::General,
    group: "",
    label: "",
    label_now: None,
    words: "",
    tip: "",
    tip_now: None,
    note: None,
    shown: |_| true,
    enabled: |_| true,
    on_heading: false,
    sub: false,
    hit: "",
    kind: Kind::Said,
    below: None,
    foot: None,
};

/// Every setting there is, page by page.
pub(crate) fn all() -> impl Iterator<Item = &'static Setting> {
    [
        general::SETTINGS,
        appearance::SETTINGS,
        reading::SETTINGS,
        writing::SETTINGS,
        notifications::SETTINGS,
        calendar::SETTINGS,
        accounts::SETTINGS,
        security::SETTINGS,
    ]
    .into_iter()
    .flatten()
}

impl Setting {
    pub(crate) fn label(&self, app: &MailApp) -> String {
        self.label_now.map_or_else(|| tl!(self.label).to_string(), |now| now(app))
    }

    pub(crate) fn tip(&self, app: &MailApp) -> String {
        let said = if self.tip.is_empty() { "" } else { tl!(self.tip) };
        match self.tip_now.and_then(|now| now(app)) {
            Some(now) if said.is_empty() => now,
            Some(now) => format!("{said}\n\n{now}"),
            None => said.to_string(),
        }
    }

    /// What stands under it, as things are now.
    pub(crate) fn note(&self, app: &MailApp) -> Option<String> {
        self.note.and_then(|now| now(app))
    }

    /// Whether every word of `find` ([`wanted`]) is in one of its words: its label, what its
    /// tooltip and the line under it say, its group, its page, the words it is also looked for by, or a value it can have.
    fn found(&self, app: &MailApp, find: &[String]) -> bool {
        if find.is_empty() {
            return true;
        }
        let mut has = wanted(&self.label(app));
        has.extend(wanted(&self.tip(app)));
        has.extend(self.note(app).iter().flat_map(|text| wanted(text)));
        for text in [self.group, self.page.label(), self.words] {
            if !text.is_empty() {
                has.extend(wanted(tl!(text)));
            }
        }
        if let Kind::Pick { choices, .. } = self.kind {
            has.extend(choices(app).iter().flat_map(|c| wanted(&c.name)));
        }
        find.iter().all(|word| has.iter().any(|h| h.contains(word.as_str())))
    }
}

/// The words of `text`, looked for or looked in, as mail search reads them: case and accents don't
/// count.
fn wanted(text: &str) -> Vec<String> {
    pieces(text).into_iter().map(|(word, _)| word).collect()
}

/// [`wanted`], with where each stands in `text`. Characters written without spaces between words
/// (Chinese, Japanese), each a word by itself to mail search, are one piece as far as they follow
/// each other: what is typed in them is found as it stands, not each character anywhere.
fn pieces(text: &str) -> Vec<(String, Range<usize>)> {
    let mut out: Vec<(String, Range<usize>)> = Vec::new();
    let unspaced = |word: &str| word.chars().all(words::stands_alone);
    words::each_at(text, |word, at| {
        match out.last_mut() {
            Some((last, r)) if r.end == at.start && unspaced(word) && unspaced(last) => {
                last.push_str(word);
                r.end = at.end;
            }
            _ => out.push((word.to_string(), at)),
        }
        false
    });
    out
}

/// Whether something is looked for: the hits are shown in place of a page.
pub(crate) fn searching(app: &MailApp) -> bool {
    !app.options.find.trim().is_empty()
}

/// The settings of `section` there are now that the search finds (all of them with none).
fn listed(app: &MailApp, section: Section, find: &[String]) -> Vec<&'static Setting> {
    all().filter(|s| s.page == section && (s.shown)(app) && s.found(app, find)).collect()
}

/// The pages there are here: the browser has no desktop alerts, and so no Notifications.
pub(crate) fn sections(app: &MailApp) -> Vec<Section> {
    Section::ALL.into_iter().filter(|section| all().any(|s| s.page == *section && (s.shown)(app))).collect()
}

/// How many settings of `section` the search finds; `None` while nothing is looked for.
pub(crate) fn hits(app: &MailApp, section: Section) -> Option<usize> {
    if !searching(app) {
        return None;
    }
    let find = wanted(&app.options.find);
    // (Signs alone, "!!", are in no word.)
    Some(if find.is_empty() { 0 } else { listed(app, section, &find).len() })
}

/// Where in `text` the words looked for are: the part of a word that was typed, or the whole word
/// where its letters fold to another number of them (`ß`).
fn marks(text: &str, find: &[String]) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    if find.is_empty() {
        return found;
    }
    for (word, at) in pieces(text) {
        for wanted in find {
            let Some(from) = word.find(wanted.as_str()) else { continue };
            let shown = text.get(at.clone()).unwrap_or_default();
            let part = (shown.chars().count() == word.chars().count()).then(|| {
                let first = word.get(..from).map_or(0, |before| before.chars().count());
                let byte = |n: usize| shown.char_indices().nth(n).map_or(shown.len(), |(i, _)| i);
                at.start + byte(first)..at.start + byte(first + wanted.chars().count())
            });
            found.push(part.unwrap_or_else(|| at.clone()));
        }
        if found.len() >= words::MAX_FOUND {
            break;
        }
    }
    found.sort_by_key(|r| (r.start, r.end));
    // (Two words typed can be in one: "pict" and "ture".)
    let mut out: Vec<Range<usize>> = Vec::with_capacity(found.len());
    for r in found {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// What is behind a word that is looked for. In the dark theme with high contrast the marks of the
/// message list are too light for text to be read on them as well as that theme promises.
pub(crate) fn mark(t: &Tokens) -> egui::Color32 {
    if t.dark && t.high_contrast { t.find_highlight.gamma_multiply(0.5) } else { t.find_highlight }
}

/// `text` in one style, with what is looked for marked in it.
fn marked(text: &str, find: &[String], font: egui::FontId, color: egui::Color32, t: &Tokens) -> LayoutJob {
    let mut job = LayoutJob::single_section(text.to_string(), TextFormat { font_id: font, color, ..Default::default() });
    let fill = mark(t);
    crate::search_marks::tint(&mut job, &marks(text, find), fill);
    // (On the mark a heading is as dark, or as light, as other text: its accent doesn't read there.)
    for section in job.sections.iter_mut().filter(|s| s.format.background == fill) {
        section.format.color = t.text;
    }
    if crate::rtl::is_rtl() {
        job.halign = egui::Align::RIGHT;
    }
    job
}

/// A heading: for a screen reader one too.
fn heading(ui: &mut Ui, job: LayoutJob) {
    let resp = ui.add(egui::Label::new(job).wrap());
    ui.ctx().accesskit_node_builder(resp.id, |node| node.set_role(egui::Role::Heading));
}

/// A line under a setting: a state, or what is in the way.
pub(crate) fn note(ui: &mut Ui, text: &str, t: &Tokens) {
    ui.add(egui::Label::new(egui::RichText::new(text).font(regular(12.0)).color(t.text_dim)).wrap());
}

/// The page in view, or every page with what the search finds.
pub(crate) fn page(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let find = wanted(&app.options.find);
    let pages = match (searching(app), find.is_empty()) {
        (true, true) => Vec::new(),
        (true, false) => sections(app),
        (false, _) => vec![app.options.section],
    };
    let mut any = false;
    for section in pages {
        let shown = listed(app, section, &find);
        if shown.is_empty() {
            continue;
        }
        any = true;
        ui.spacing_mut().item_spacing.y = 0.0;
        heading(ui, marked(tl!(section.label()), &[], semibold(21.0), t.text, t));
        ui.add_space(12.0);
        for group in shown.chunk_by(|a, b| a.group == b.group) {
            card(app, ui, group, &find, t);
            ui.add_space(18.0);
        }
    }
    if !any {
        ui.add_space(30.0);
        ui.label(egui::RichText::new(tl!("No settings found")).font(regular(widgets::SETTING_TEXT)).color(t.text_dim));
    }
}

/// A group of settings, in a card of its own.
fn card(app: &mut MailApp, ui: &mut Ui, group: &[&'static Setting], find: &[String], t: &Tokens) {
    let Some(name) = group.first().map(|s| s.group) else { return };
    let on_heading = group.first().is_some_and(|s| s.on_heading);
    let frame = egui::Frame::NONE.fill(t.panel).stroke(Stroke::new(1.0, t.border)).corner_radius(t.sheet_radius).inner_margin(egui::Margin {
        left: 16,
        right: 16,
        // (A heading with a control beside it has room around it for the control: it stands where
        // the others do.)
        top: if on_heading { 9 } else { 12 },
        bottom: 6,
    });
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        if !on_heading {
            heading(ui, marked(tl!(name), find, semibold(14.0), t.accent_text, t));
            ui.add_space(4.0);
        }
        for (i, setting) in group.iter().enumerate() {
            row(app, ui, setting, i == 0, find, t);
        }
        if let Some(foot) = group.iter().find_map(|s| s.foot) {
            draw_under(app, ui, foot, 0.0, egui::Id::unique(("setting foot", name)), t);
        }
    });
    if app.options.reveal == Some(name) {
        app.options.reveal = None;
        ui.scroll_to_rect(shown.response.rect, Some(egui::Align::TOP));
    }
}

/// A setting: its label where a line starts, its control at the line's end, and under both what
/// goes with it. A control too wide for that goes under the label. One that is on its heading's
/// line has the heading in its label's place.
fn row(app: &mut MailApp, ui: &mut Ui, s: &Setting, first: bool, find: &[String], t: &Tokens) {
    let (label, tip, enabled) = (s.label(app), s.tip(app), (s.enabled)(app));
    let room = ui.available_rect_before_wrap();
    let (left, top, width) = (room.min.x, room.min.y, room.width());
    if !first {
        ui.painter().hline(left..=left + width, top, Stroke::new(1.0, t.border));
    }
    let inset = if s.sub { INSET } else { 0.0 };
    let ink = if enabled { t.text } else { t.text_disabled };
    let galley = |ui: &Ui, wide: f32| {
        let mut job = if s.on_heading {
            marked(tl!(s.group), find, semibold(14.0), t.accent_text, t)
        } else {
            marked(&label, find, regular(widgets::SETTING_TEXT), ink, t)
        };
        job.wrap.max_width = wide.max(40.0);
        ui.painter().layout_job(job)
    };
    // How wide the control was when it was last drawn says where it goes, and how much room the
    // label has beside it.
    let key = egui::Id::unique(("setting", s.page.code(), s.label));
    let last = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(0.0);
    let wide = |used: f32| !matches!(s.kind, Kind::Switch { .. } | Kind::Said) && width - inset - used - GAP < LABEL_MIN;
    let under = wide(last);
    let place = |ui: &mut Ui, app: &mut MailApp, area: Rect, layout: egui::Layout| {
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(key).max_rect(area).layout(layout));
        child.spacing_mut().item_spacing = vec2(8.0, 6.0);
        if !enabled {
            child.disable();
        }
        control(app, &mut child, s, &Row { label: &label, tip: &tip, t });
        let used = child.min_rect();
        if (used.width() - last).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(key, used.width()));
            // (The label was laid out for another width this once.)
            ui.ctx().request_discard("a setting's control has another width");
        }
        used
    };
    let text = galley(ui, if under { width - inset } else { width - inset - last - GAP });
    let above = if s.on_heading { 3.0 } else { 9.0 };
    let start = pos2(left, top);
    let (at, height) = if under {
        let below = top + above + text.size().y + 5.0;
        let area = Rect::from_min_size(pos2(if crate::rtl::is_rtl() { left } else { left + inset }, below), vec2(width - inset, 26.0));
        let used = place(ui, app, area, crate::rtl::leading_layout(egui::Align::Center).with_main_wrap(true));
        (top + above + text.size().y / 2.0, used.max.y.max(below) + 9.0 - top)
    } else {
        // Both in the middle of the row, which is as tall as the taller of them.
        let height = if s.on_heading { text.size().y + 2.0 * above } else { ROW_H.max(text.size().y + 12.0) };
        let used = place(ui, app, Rect::from_min_size(start, vec2(width, height)), crate::rtl::trailing_layout(egui::Align::Center));
        (top + height / 2.0, height.max(used.height()))
    };
    let whole = Rect::from_min_size(start, vec2(width, height));
    // (A galley aligned to the right hangs from its right edge.)
    let (x, size) = (crate::rtl::x_at(whole, inset), text.size());
    let min = pos2(if crate::rtl::is_rtl() { x - size.x } else { x }, at - size.y / 2.0);
    ui.painter().galley(pos2(x, min.y), text, ink);
    let toggles = enabled && matches!(s.kind, Kind::Switch { .. });
    let sense = if toggles { Sense::CLICK } else { Sense::hover() };
    let on_label = ui.interact(Rect::from_min_size(min, size), key.with("label"), sense);
    // A label that says a state is read by itself; the others are their controls' names.
    if s.on_heading {
        ui.ctx().accesskit_node_builder(on_label.id, |node| {
            node.set_role(egui::Role::Heading);
            node.set_label(tl!(s.group));
        });
    } else if matches!(s.kind, Kind::Said) || s.label_now.is_some() && matches!(s.kind, Kind::Own(_)) {
        on_label.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, label.as_str()));
    }
    if !tip.is_empty() {
        widgets::tip(on_label.clone(), tip.as_str());
    }
    // The label of a switch is a part of it, as that of a checkbox.
    if let (true, Kind::Switch { on, set }) = (on_label.clicked(), &s.kind) {
        let now = on(app);
        set(app, !now);
    }
    #[cfg(test)]
    ui.data_mut(|d| {
        let drawn = d.get_temp_mut_or_default::<Vec<tests::Drawn>>(tests::drawn_id());
        drawn.push(tests::Drawn { label: s.label, text: Rect::from_min_size(min, size), row: whole, under });
    });
    ui.allocate_rect(whole, Sense::hover());
    if let Some(said) = s.note(app) {
        let mut area = ui.available_rect_before_wrap();
        // (As wide as its label's line, and right under it.)
        area.min.y -= if s.on_heading { 0.0 } else { 5.0 };
        if crate::rtl::is_rtl() {
            area.max.x -= inset;
        } else {
            area.min.x += inset;
        }
        ui.scope_builder(egui::UiBuilder::new().id_salt(key.with("note")).max_rect(area), |ui| crate::rtl::body(ui, |ui| note(ui, &said, t)));
        ui.add_space(9.0);
    }
    if let Some(below) = s.below {
        if s.on_heading {
            ui.add_space(5.0);
        }
        draw_under(app, ui, below, inset, key.with("below"), t);
    }
}

/// What `draw` draws under a setting, or at the foot of a card, `inset` from where a line starts.
fn draw_under(app: &mut MailApp, ui: &mut Ui, draw: fn(&mut MailApp, &mut Ui, &Tokens), inset: f32, id: egui::Id, t: &Tokens) {
    let mut area = ui.available_rect_before_wrap();
    if crate::rtl::is_rtl() {
        area.max.x -= inset;
    } else {
        area.min.x += inset;
    }
    let used = ui.scope_builder(egui::UiBuilder::new().id_salt(id).max_rect(area), |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        crate::rtl::body(ui, |ui| draw(app, ui, t));
    });
    if used.response.rect.height() > 1.0 {
        ui.add_space(9.0);
    }
}

/// A setting's control, or its controls.
fn control(app: &mut MailApp, ui: &mut Ui, s: &Setting, row: &Row<'_>) {
    match &s.kind {
        Kind::Said => {}
        Kind::Own(draw) => draw(app, ui, row),
        Kind::Switch { on, set } => {
            let mut now = on(app);
            let resp = widgets::switch(ui, &mut now, row.label);
            hit(app, s, resp.rect);
            let changed = resp.changed();
            if !row.tip.is_empty() {
                widgets::tip(resp, row.tip);
            }
            if changed {
                set(app, now);
            }
        }
        Kind::Pick { choices, set, few } => {
            let list = choices(app);
            let names = || list.iter().map(|c| c.name.as_str());
            let side_by_side = *few && widgets::segments_width(ui, names()) + GAP + LABEL_MIN < ui.available_width();
            let chosen = if side_by_side {
                let items: Vec<widgets::Segment<'_>> =
                    list.iter().map(|c| widgets::Segment { name: &c.name, tip: if c.tip.is_empty() { row.tip } else { c.tip }, on: c.on }).collect();
                let chosen = widgets::segments(ui, row.label, &items);
                hit(app, s, ui.min_rect());
                chosen
            } else {
                let mut chosen = None;
                let now = list.iter().find(|c| c.on).map_or("", |c| c.name.as_str());
                let width = list_width(app, ui, s, widgets::drop_down_width(ui, names()));
                let resp = widgets::drop_down(ui, s.label, row.label, now, width, row.tip, |ui| {
                    for (i, c) in list.iter().enumerate() {
                        let mut resp = ui.selectable_label(c.on, c.name.as_str());
                        if !c.tip.is_empty() {
                            resp = resp.on_hover_text(c.tip);
                        }
                        if resp.clicked() {
                            chosen = Some(i);
                        }
                    }
                });
                hit(app, s, resp.rect);
                chosen
            };
            if let Some(c) = chosen.and_then(|i| list.get(i)) {
                set(app, &c.value);
            }
        }
    }
}

/// How wide the drop-down of `s` is, whose own values take `own`: as wide as the next wider one of
/// its page where they are nearly the same, so that lists under each other line up.
fn list_width(app: &MailApp, ui: &Ui, s: &Setting, own: f32) -> f32 {
    let mut widths: Vec<f32> = all()
        .filter(|o| o.page == s.page && (o.shown)(app))
        .filter_map(|o| match o.kind {
            Kind::Pick { choices, few: false, .. } => Some(widgets::drop_down_width(ui, choices(app).iter().map(|c| c.name.as_str()))),
            _ => None,
        })
        .collect();
    widths.sort_by(f32::total_cmp);
    widths.into_iter().fold(own, |now, next| if next > now && next - now <= NEARLY { next } else { now })
}

fn hit(app: &mut MailApp, s: &Setting, r: Rect) {
    if !s.hit.is_empty() {
        app.hit.add(s.hit, 0, r);
    }
}

/// Whether the list `key` under a setting is unfolded: until the owner says, when it is `short`.
pub(crate) fn unfolded(ui: &Ui, key: &'static str, short: bool) -> bool {
    ui.data(|d| d.get_temp::<bool>(egui::Id::unique(("unfolded", key)))).unwrap_or(short)
}

/// Whether the owner, or a command, has unfolded the list `key`.
#[cfg(test)]
pub(crate) fn unfolded_in(ctx: &egui::Context, key: &'static str) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::unique(("unfolded", key)))).unwrap_or_default()
}

/// Unfold the list `key`, or fold it.
pub(crate) fn set_unfolded(ctx: &egui::Context, key: &'static str, open: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("unfolded", key)), open));
}

/// The button that unfolds that list, called `name`, with `text` on it.
pub(crate) fn unfold(ui: &mut Ui, key: &'static str, short: bool, name: &str, text: &str, tip: &str) {
    let open = unfolded(ui, key, short);
    let resp = widgets::unfold_button(ui, name, text, open);
    let clicked = resp.clicked();
    if !tip.is_empty() {
        widgets::tip(resp, tip);
    }
    if clicked {
        set_unfolded(ui.ctx(), key, !open);
    }
}

/// `text` without the colon or the full stop at its end, whichever its language has: a line that
/// is a label here.
pub(crate) fn as_label(text: &str) -> &str {
    text.trim_end_matches([':', '：', '.', '。', ' ', '\u{a0}', '\u{202f}'])
}

/// Run a setting's command: by hand, as the owner does.
fn run(app: &mut MailApp, id: &str, params: Value) {
    #[cfg(test)]
    tests::RAN.with_borrow_mut(|ran| ran.push((id.to_string(), params.clone())));
    let _ = app.run(id, params);
}

/// The search field's id.
pub(crate) fn find_id() -> egui::Id {
    egui::Id::unique("find_setting")
}

/// Forget what is looked for: on going to a page.
pub(crate) fn clear_find(app: &mut MailApp) {
    app.options.find.clear();
}

/// Find a setting: the field over the column of pages. What is typed shows what it finds in
/// place of the page.
pub(crate) fn find_field(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let id = find_id();
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    app.hit.add("findSetting", 0, r);
    let focused = ui.memory(|m| m.has_focus(id));
    let edge = if focused { Stroke::new(2.0, t.accent) } else { Stroke::new(1.0, t.input_border) };
    ui.painter().rect(r, f32::from(t.control_radius), t.input, edge, egui::StrokeKind::Inside);
    let rtl = crate::rtl::is_rtl();
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(crate::rtl::x_at(r, 17.0), r.center().y), vec2(15.0, 15.0)),
        "search",
        t.text_dim,
        t.text_dim,
    );
    let end = if app.options.find.is_empty() { 8.0 } else { 30.0 };
    let (min, max) = if rtl { (r.min.x + end, r.max.x - 32.0) } else { (r.min.x + 32.0, r.max.x - end) };
    let area = Rect::from_min_max(pos2(min, r.min.y + 1.0), pos2(max.max(min + 10.0), r.max.y - 1.0));
    let name = tl!("Find a setting");
    let edit = egui::TextEdit::singleline(&mut app.options.find)
        .id(id)
        .frame(egui::Frame::NONE)
        .hint_text(name)
        .font(regular(widgets::SETTING_TEXT))
        .align(crate::rtl::anchor())
        .char_limit(FIND_MAX)
        .desired_width(area.width())
        // (Escape clears it: `keys::global_shortcuts`.)
        .event_filter(egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: false, escape: true });
    let builder = egui::UiBuilder::new().max_rect(area).layout(egui::Layout::centered_and_justified(egui::Direction::TopDown));
    let resp = ui.scope_builder(builder, |ui| ui.add(edit)).inner;
    let text = app.options.find.clone();
    resp.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::SearchInput, true, name);
        info.current_text_value = Some(text.clone());
        info
    });
    let resp = crate::text_menu::field(resp);
    if resp.changed() && !text.trim().is_empty() {
        app.ui.backstage_page = "options".into();
    }
    if !text.is_empty() {
        let at = Rect::from_center_size(pos2(crate::rtl::x_at(r, r.width() - 17.0), r.center().y), vec2(22.0, 22.0));
        let clear = ui.interact(at, id.with("clear"), Sense::click());
        clear.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Clear")));
        app.hit.add("clearFindSetting", 0, at);
        if clear.hovered() {
            ui.painter().rect_filled(at, 4.0, t.hover);
        }
        if clear.has_focus() {
            ui.painter().rect_stroke(at, 4.0, Stroke::new(2.0, t.focus_ring), egui::StrokeKind::Inside);
        }
        icons::paint(ui.painter(), Rect::from_center_size(at.center(), vec2(12.0, 12.0)), "close", t.text_dim, t.text_dim);
        if clear.on_hover_text(tl!("Clear")).clicked() {
            clear_find(app);
            resp.request_focus();
        }
    }
}
