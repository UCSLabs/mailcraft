// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Where line of an appointment's or a meeting's form: the places it is held at, each as a
//! chip, before whatever else is typed there; the list of the owner's places under it, those that
//! are booked with whether they are free at the meeting's time; and the small dialog that list is
//! written in. What the places mean is the model's ([`mailcraft_model::places`]): the line goes
//! into the meeting as one text, and what is booked is invited.

use egui::{Key, Modifiers, Rect, RichText, Sense, Stroke, Ui, vec2};
use mailcraft_engine::Session;
use mailcraft_engine::sync_driver::free_busy::{Day, address_key};
use mailcraft_model::places::{self, Place, PlaceDetail};
use mailcraft_model::{Address, Attendee, GuestKind, Response, ShowAs};
use serde_json::{Value, json};

use crate::forms::kit::{self, Pass};
use crate::icons;
use crate::theme::Tokens;
use crate::widgets::icon_button;

/// The last minute of a day, and one past it.
const DAY: u32 = 24 * 60;
/// The strip that shows a place's day, in points.
const STRIP: egui::Vec2 = egui::vec2(110.0, 8.0);
/// Most places the list shows at a time.
const SHOWN: usize = 60;

/// One place of the line that is more than text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Picked {
    name: String,
    /// What is said beside its name (`Design` of `Discord: Design`).
    detail: String,
    /// Where it is booked; `None` for a place that is always available.
    booked: Option<Address>,
    kind: GuestKind,
    /// What it answered, for one that is booked.
    response: Response,
}

/// The places of a form.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Where {
    picked: Vec<Picked>,
    /// The list under the line is open, and the row of it the arrow keys are at.
    open: bool,
    row: Option<usize>,
    /// What was booked when the form opened, and when the meeting was then (minutes of its day):
    /// the meeting itself is no reason for a room to be taken.
    /// (With each, whether it has accepted: until then it may be taken by somebody else then.)
    own: Option<(Vec<(String, bool)>, mailcraft_time::Date, u32, u32)>,
    /// What is known of the days of the places that are booked, and why nothing is.
    days: Vec<(String, Day)>,
    note: String,
    pub(crate) editor: Option<Editor>,
}

/// What the line needs to know of the rest of the form.
pub(crate) struct Around {
    /// From when to when it is, in minutes of its day; `None` while the form doesn't say.
    pub span: Option<(u32, u32)>,
    /// That is all of it: it doesn't go on past that day.
    pub whole: bool,
    pub day: mailcraft_time::Date,
    /// It is a Teams meeting; the server has made it one; it can be made one.
    pub teams: bool,
    pub teams_made: bool,
    pub teams_offered: bool,
}

/// What was done on the line, for the form to follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Did {
    /// A place was booked: the appointment is a meeting.
    Booked,
    Teams(bool),
}

/// Whether a piece of a line is how a Teams meeting says so.
fn says_teams(piece: &str) -> bool {
    matches!(piece.trim().to_lowercase().as_str(), "teams" | "microsoft teams" | "microsoft teams meeting")
}

impl Where {
    /// The places of an event that says `line` and has these guests, and the text of the line
    /// that names none of them.
    pub(crate) fn of(s: &Session, line: &str, guests: &[Attendee], online: bool) -> (Where, String) {
        let mut picked: Vec<Picked> = Vec::new();
        let mut rest: Vec<&str> = Vec::new();
        let mut booked: Vec<&Attendee> = guests.iter().filter(|a| !a.kind.is_person()).collect();
        let list = &s.prefs.places;
        let listed = |who: &Attendee| list.iter().find(|p| p.is_booked() && p.address.eq_ignore_ascii_case(who.address.email.trim()));
        let of_guest = |who: &Attendee| Picked {
            name: listed(who).map(|p| p.name.clone()).unwrap_or_else(|| {
                let name = kit::shown(&who.address.name, places::MAX_PLACE_NAME);
                if name.is_empty() { kit::shown(&who.address.email, 120) } else { name }
            }),
            detail: String::new(),
            booked: Some(who.address.clone()),
            kind: listed(who).map_or(who.kind, Place::kind),
            response: who.response,
        };
        for piece in places::pieces(line) {
            let guest = booked.iter().position(|who| {
                let called = |name: &str| !name.trim().is_empty() && name.trim().eq_ignore_ascii_case(piece);
                called(&who.address.name) || listed(who).is_some_and(|p| called(&p.name))
            });
            if let Some(at) = guest {
                picked.push(of_guest(booked.remove(at)));
            } else if online && says_teams(piece) {
                // (Its own mark, which goes with whether it is one.)
            } else if let Some((place, detail)) = places::find(list, piece).filter(|(p, _)| !p.is_booked()) {
                picked.push(Picked { name: place.name.clone(), detail, booked: None, kind: GuestKind::Person, response: Response::None });
            } else {
                rest.push(piece);
            }
        }
        // (A line that names none of them stays as it was written.)
        let text = if picked.is_empty() && !rest.is_empty() { line.to_string() } else { places::joined(rest) };
        picked.extend(booked.into_iter().map(of_guest));
        (Where { picked, ..Default::default() }, text)
    }

    /// Remember when a saved meeting is, for [`taken`](Self::taken).
    pub(crate) fn note_own(&mut self, around: &Around) {
        let held = self.booked().filter(|p| p.response != Response::Declined);
        let rooms = held.filter_map(|p| Some((address_key(&p.booked.as_ref()?.email)?, p.response == Response::Accepted))).collect();
        self.own = around.span.map(|(from, to)| (rooms, around.day, from, to));
    }

    fn booked(&self) -> impl Iterator<Item = &Picked> {
        self.picked.iter().filter(|p| p.booked.is_some())
    }

    pub(crate) fn has_booked(&self) -> bool {
        self.booked().next().is_some()
    }

    /// Nothing is booked any more: nobody is invited.
    pub(crate) fn unbook(&mut self) {
        self.picked.retain(|p| p.booked.is_none());
    }

    /// The whole line as the meeting says it: the places, then `text`. Teams is named beside
    /// another place only: otherwise the meeting's server names it.
    pub(crate) fn line(&self, text: &str, teams: bool) -> String {
        if self.picked.is_empty() {
            return text.to_string();
        }
        let picked = self.picked.iter().map(|p| places::piece(&p.name, &p.detail));
        places::joined(picked.chain(teams.then(|| "Teams".to_string())).chain([text.to_string()]))
    }

    /// What is written about the places, and `text`, each on a line of its own: where the links are.
    pub(crate) fn words(&self, text: &str) -> String {
        let mut words: Vec<&str> = self.picked.iter().map(|p| p.detail.as_str()).filter(|detail| !detail.is_empty()).collect();
        words.push(text);
        words.join("\n")
    }

    /// What is booked, as `calendar.new` takes `rooms`.
    pub(crate) fn rooms(&self) -> String {
        let named = self.booked().filter_map(|p| Some(Address::new(p.name.as_str(), p.booked.as_ref()?.email.as_str())));
        mailcraft_model::format_list(&named.collect::<Vec<_>>())
    }

    /// The addresses of what is booked, for Find a Time.
    pub(crate) fn guests(&self) -> Vec<Address> {
        self.booked().filter_map(|p| Some(Address::new(p.name.as_str(), p.booked.as_ref()?.email.as_str()))).collect()
    }

    /// Whose days the line wants to know: what is booked, and while the list is open all that can
    /// be. Nobody's while there is neither.
    pub(crate) fn wanted(&self, s: &Session) -> Vec<String> {
        let mut wanted: Vec<String> = self.booked().filter_map(|p| address_key(&p.booked.as_ref()?.email)).collect();
        if self.open {
            wanted.extend(s.prefs.places.iter().filter(|p| p.is_booked()).filter_map(|p| address_key(&p.address)));
        }
        wanted.sort();
        wanted.dedup();
        wanted
    }

    /// [`wanted`](Self::wanted) with the list closed and with it open, without those that are nobody.
    pub(crate) fn asked(&self, s: &Session) -> Vec<Vec<String>> {
        let with = |open| Where { open, picked: self.picked.clone(), ..Default::default() }.wanted(s);
        let mut asked = vec![with(false), with(true)];
        asked.dedup();
        asked.retain(|people| !people.is_empty());
        asked
    }

    pub(crate) fn note_days(&mut self, days: Vec<(String, Day)>, note: String) {
        (self.days, self.note) = (days, note);
    }

    /// The day of the place at `email`, when its server said something of it.
    fn day_of(&self, email: &str) -> Option<&Day> {
        let key = address_key(email)?;
        self.days.iter().find(|(who, _)| *who == key).map(|(_, day)| day).filter(|day| day.unknown.is_empty())
    }

    /// The stretch of the day that keeps the place at `email` from being free at the meeting's
    /// time, if one does; `None` when nothing is known of it, or not enough to call it free. The
    /// time the saved meeting itself takes up is left out.
    fn taken(&self, email: &str, around: &Around) -> Option<Option<(u32, u32)>> {
        let (from, to) = around.span?;
        let day = self.day_of(email)?;
        let key = address_key(email);
        let own = self.own.as_ref().filter(|(_, on, ..)| *on == around.day);
        let own = own.and_then(|(rooms, _, x, y)| rooms.iter().find(|(room, _)| Some(room) == key.as_ref()).map(|(_, accepted)| (*accepted, x, y)));
        let others = day.busy.iter().filter(|(.., show_as)| !matches!(show_as, ShowAs::Free | ShowAs::WorkingElsewhere));
        let mut stretches = others.clone().flat_map(|(a, b, _)| match own {
            // (What is left of it before and after the meeting's own time.)
            Some((_, x, y)) => [(*a, (*b).min(*x)), ((*a).max(*y), *b)],
            None => [(*a, *b), (0, 0)],
        });
        // (A meeting that takes no time is at its start.)
        let to = to.max(from.saturating_add(1));
        let found = stretches.find(|(a, b)| a < b && *a < to && *b > from);
        // (Taken at the meeting's own time without having accepted it: by it, or by another.)
        let unsure = own.is_some_and(|(accepted, ..)| !accepted) && others.clone().any(|(a, b, _)| *a < to && *b > from);
        if found.is_none() && (unsure || !around.whole) {
            return None;
        }
        Some(found)
    }

    fn book(&mut self, place: &Place) {
        let booked = place.is_booked().then(|| Address::new(place.name.as_str(), place.address.as_str()));
        self.picked.push(Picked {
            name: place.name.clone(),
            detail: if place.detail == PlaceDetail::List { place.choices.first().cloned().unwrap_or_default() } else { String::new() },
            kind: if booked.is_some() { place.kind() } else { GuestKind::Person },
            booked,
            response: Response::None,
        });
    }

    /// What the list offers for what is typed: the places that aren't on the line yet.
    fn offered<'a>(&self, s: &'a Session, typed: &str) -> Vec<&'a Place> {
        let typed = typed.trim().to_lowercase();
        let has = |p: &Place| {
            self.picked.iter().any(|have| match &have.booked {
                Some(at) => p.is_booked() && at.email.eq_ignore_ascii_case(&p.address),
                None => !p.is_booked() && have.name == p.name,
            })
        };
        let fits = |p: &&Place| !has(p) && (typed.is_empty() || p.name.to_lowercase().contains(&typed) || p.about.to_lowercase().contains(&typed));
        let (mut booked, open): (Vec<&Place>, Vec<&Place>) = s.prefs.places.iter().filter(fits).partition(|p| p.is_booked());
        booked.extend(open);
        booked.truncate(SHOWN);
        booked
    }

    /// The line, with the list under it while it is open.
    pub(crate) fn show(&mut self, ui: &mut Ui, pass: &mut Pass, s: &Session, text: &mut String, around: &Around) -> Option<Did> {
        let t = pass.t;
        let mut did = None;
        let id = kit::field_id("location");
        let offered = self.offered(s, text);
        let teams = around.teams_offered && !around.teams && (text.trim().is_empty() || "teams".contains(&text.trim().to_lowercase()));
        // (Teams comes first of those always available.)
        let booked = offered.iter().filter(|p| p.is_booked()).count();
        let rows = offered.len().saturating_add(usize::from(teams));
        let focused = ui.memory(|m| m.has_focus(id));
        // The arrows, Enter on a row and Escape are the list's while it is open.
        let mut take = None;
        if self.open && focused {
            let pressed = |key| ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, key));
            if rows > 0 && pressed(Key::ArrowDown) {
                self.row = Some(self.row.map_or(0, |row| row.saturating_add(1) % rows));
            }
            if rows > 0 && pressed(Key::ArrowUp) {
                self.row = Some(self.row.map_or(rows, |row| if row == 0 { rows } else { row }).saturating_sub(1));
            }
            self.row = self.row.filter(|row| *row < rows);
            if self.row.is_some() && crate::keys::take_enter_out(ui.ctx(), ui.layer_id()) {
                take = self.row;
            }
            if crate::keys::take_escape_in(ui.ctx(), ui.layer_id(), id) {
                (self.open, self.row) = (false, None);
            }
        }
        let width = (ui.available_width() - 28.0).max(120.0);
        let resp = if self.picked.is_empty() && !around.teams {
            pass.text(ui, "location", text, width, "")
        } else {
            let framed = egui::Frame::NONE
                .fill(t.input)
                .stroke(Stroke::new(1.0, if focused { t.accent } else { t.input_border }))
                .corner_radius(ui.visuals().widgets.inactive.corner_radius)
                .inner_margin(egui::Margin::symmetric(4, 2));
            let inner = framed.show(ui, |ui| {
                ui.set_width(width - 10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    let mut gone = None;
                    for at in 0..self.picked.len() {
                        if self.chip(ui, pass, s, at, around) {
                            gone = Some(at);
                        }
                    }
                    if let Some(at) = gone {
                        self.picked.remove(at);
                    }
                    if around.teams {
                        let tip = if around.teams_made {
                            tl!("The account's server has made this a Teams meeting, and it stays one")
                        } else {
                            tl!("Teams Meeting")
                        };
                        if chip_frame(&t, false).show(ui, |ui| chip_parts(ui, &t, "onlineMeeting", "Teams", tip, !around.teams_made, |_| {})).inner {
                            did = Some(Did::Teams(false));
                        }
                    }
                    // (What is left of the row; a little field goes on to the next.)
                    let left = ui.available_size_before_wrap().x - 4.0;
                    let room = if left < 90.0 { ui.max_rect().width() - 4.0 } else { left };
                    let edit = egui::TextEdit::singleline(text).id(id).frame(egui::Frame::NONE).desired_width(room);
                    let resp = crate::text_menu::field(ui.add(edit));
                    pass.field(&resp);
                    resp
                })
                .inner
            });
            inner.inner
        };
        if self.open {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(id, egui::EventFilter { escape: true, vertical_arrows: true, horizontal_arrows: true, ..Default::default() })
            });
        }
        let button = icon_button(ui, "dropdown", tl!("Places"), 12.0, ui.is_enabled());
        let shown = egui::Popup::from_response(&resp)
            .id(id.with("places"))
            .open(self.open && ui.is_enabled())
            .align(egui::RectAlign::BOTTOM_START)
            .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
            .show(|ui| {
                ui.set_width((width - 14.0).max(300.0));
                ui.spacing_mut().item_spacing.y = 1.0;
                let mut edit = false;
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    if booked > 0 {
                        heading(ui, &t, tl!("Bookable"));
                    }
                    for (at, place) in offered.iter().enumerate().take(booked) {
                        if self.place_row(ui, &t, pass.twelve, s, place, self.row == Some(at), around) {
                            take = Some(at);
                        }
                    }
                    if rows > booked {
                        heading(ui, &t, tl!("Always available"));
                    }
                    if teams && plain_row(ui, &t, "onlineMeeting", "Teams", self.row == Some(booked)) {
                        take = Some(booked);
                    }
                    for (at, place) in offered.iter().enumerate().skip(booked) {
                        let at = at.saturating_add(usize::from(teams));
                        if plain_row(ui, &t, icon_of(false, place.kind()), &place.name, self.row == Some(at)) {
                            take = Some(at);
                        }
                    }
                });
                if rows > 0 {
                    ui.separator();
                }
                edit |= plain_row(ui, &t, "options", tl!("Edit Places…"), false);
                edit
            });
        if let Some(at) = take {
            if teams && at == booked {
                did = Some(Did::Teams(true));
            } else if let Some(place) = offered.get(if teams && at > booked { at.saturating_sub(1) } else { at }) {
                self.book(place);
                if place.is_booked() {
                    did = Some(Did::Booked);
                }
            }
            // What was typed was to find it.
            text.clear();
            (self.open, self.row) = (false, None);
            resp.request_focus();
        } else if let Some(shown) = &shown {
            if shown.inner {
                self.editor = Some(Editor::open(s));
                (self.open, self.row) = (false, None);
            } else if !focused && shown.response.clicked_elsewhere() && !resp.clicked() && !button.clicked() {
                (self.open, self.row) = (false, None);
            }
        }
        // It opens by itself when there is something to choose, and always from its button.
        if button.clicked() {
            self.open = !self.open;
            resp.request_focus();
        } else if (resp.gained_focus() || resp.clicked() || resp.changed()) && take.is_none() && rows > 0 {
            self.open = true;
        } else if resp.lost_focus() && !ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
            (self.open, self.row) = (false, None);
        }
        did
    }

    /// One place of the line. `true` when it was taken off.
    fn chip(&mut self, ui: &mut Ui, pass: &Pass, s: &Session, at: usize, around: &Around) -> bool {
        let t = pass.t;
        let Some(p) = self.picked.get(at) else { return false };
        let email = p.booked.as_ref().map(|a| a.email.clone());
        let taken = email.as_deref().and_then(|email| self.taken(email, around));
        let clash = taken.flatten();
        let (wrong, tip) = match (&email, clash) {
            (Some(_), Some((from, to))) => (true, taken_words(from, to, pass.twelve)),
            (Some(_), None) if p.response == Response::Declined => (true, tl!("Declined").to_string()),
            (Some(_), None) if p.response == Response::Accepted => (false, tl!("Accepted").to_string()),
            (Some(email), None) if taken.is_some() => (false, format!("{} · {email}", tl!("Free"))),
            (Some(email), None) => (false, email.clone()),
            (None, _) => (false, String::new()),
        };
        let icon = icon_of(p.booked.is_some(), p.kind);
        let name = kit::shown(&p.name, 60);
        let asks = s.prefs.places.iter().find(|have| p.booked.is_none() && have.name == p.name);
        let (detail, choices) = asks.map(|place| (place.detail, place.choices.clone())).unwrap_or_default();
        let Some(p) = self.picked.get_mut(at) else { return false };
        chip_frame(&t, wrong)
            .show(ui, |ui| {
                chip_parts(ui, &t, icon, &name, &tip, true, |ui| match detail {
                    PlaceDetail::List => {
                        let shown = kit::shown(&p.detail, 40);
                        ui.spacing_mut().interact_size.y = 20.0;
                        ui.spacing_mut().button_padding.y = 0.0;
                        egui::ComboBox::from_id_salt(kit::field_id(("place", at))).width(90.0).selected_text(shown).show_ui(ui, |ui| {
                            for choice in &choices {
                                ui.selectable_value(&mut p.detail, choice.clone(), kit::shown(choice, 60));
                            }
                        });
                    }
                    PlaceDetail::Text => {
                        let edit = egui::TextEdit::singleline(&mut p.detail).id(kit::field_id(("place", at))).desired_width(110.0);
                        crate::text_menu::field(ui.add(edit.char_limit(places::MAX_PLACE_NAME)));
                    }
                    PlaceDetail::None if !p.detail.is_empty() => {
                        ui.label(kit::shown(&p.detail, 40));
                    }
                    PlaceDetail::None => {}
                })
            })
            .inner
    }

    /// A row of the list for a place that is booked: its name, its day, and whether it is free.
    #[allow(clippy::too_many_arguments)]
    fn place_row(&self, ui: &mut Ui, t: &Tokens, twelve: bool, s: &Session, place: &Place, at: bool, around: &Around) -> bool {
        let taken = self.taken(&place.address, around);
        let words = match taken {
            Some(Some((from, to))) => taken_words(from, to, twelve),
            Some(None) => tl!("Free").to_string(),
            None => String::new(),
        };
        let (rect, resp) = row_space(ui, t, icon_of(true, place.kind()), &place.name, at);
        let right = rect.right() - 8.0;
        let color = if matches!(taken, Some(None)) { t.green } else { t.text_dim };
        let font = crate::theme::regular(11.5);
        ui.painter().text(egui::pos2(right, rect.center().y), egui::Align2::RIGHT_CENTER, &words, font, color);
        if let Some(day) = self.day_of(&place.address) {
            let strip = Rect::from_min_size(egui::pos2(right - 150.0 - STRIP.x, rect.center().y - STRIP.y / 2.0), STRIP);
            // The working day, and as much more as the meeting is outside it.
            let hours = (u32::from(s.prefs.work_start) * 60, u32::from(s.prefs.work_end) * 60);
            let (from, to) = around.span.map_or(hours, |(a, b)| (hours.0.min(a), hours.1.max(b)));
            let x = |minute: u32| {
                let part = minute.clamp(from, to).saturating_sub(from) as f32 / to.saturating_sub(from).max(1) as f32;
                strip.left() + strip.width() * part
            };
            let painter = ui.painter().with_clip_rect(strip.expand(1.0));
            painter.rect_filled(strip, 2.0, t.pressed);
            for (a, b, _) in day.busy.iter().take(200) {
                painter.rect_filled(Rect::from_x_y_ranges(x(*a)..=x(*b), strip.y_range()), 1.0, t.text_disabled);
            }
            if let Some((a, b)) = around.span {
                let band = Rect::from_x_y_ranges(x(a)..=x(b).max(x(a) + 3.0), strip.y_range());
                painter.rect_stroke(band, 2.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
            }
        }
        let mut tip = vec![place.about.clone(), kit::shown(&place.address, 120)];
        if taken.is_none() {
            tip.push(kit::shown(&self.note, 300));
        }
        tip.retain(|line| !line.is_empty());
        resp.on_hover_text(tip.join("\n")).clicked()
    }
}

/// `Taken 13:00 – 14:00`.
fn taken_words(from: u32, to: u32, twelve: bool) -> String {
    let clock = |minute: u32| {
        let minute = minute.min(DAY) % DAY;
        crate::dates::time((minute / 60) as u8, (minute % 60) as u8, twelve)
    };
    crate::i18n::fmt(tl!("Taken {from} – {to}"), &[("from", &clock(from)), ("to", &clock(to))])
}

fn icon_of(booked: bool, kind: GuestKind) -> &'static str {
    match (booked, kind) {
        (true, GuestKind::Resource) => "onlineMeeting",
        (true, _) => "location",
        (false, _) => "web",
    }
}

fn chip_frame(t: &Tokens, wrong: bool) -> egui::Frame {
    let stroke = Stroke::new(1.0, if wrong { t.red } else { t.checked });
    egui::Frame::NONE.fill(if wrong { t.input } else { t.checked }).stroke(stroke).corner_radius(4.0).inner_margin(egui::Margin::symmetric(6, 1))
}

/// The inside of a chip: its icon, its name, what it asks for, and the cross. `true` when the
/// cross was pressed.
fn chip_parts(ui: &mut Ui, t: &Tokens, icon: &str, name: &str, tip: &str, off: bool, more: impl FnOnce(&mut Ui)) -> bool {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let (r, _) = ui.allocate_exact_size(vec2(14.0, 20.0), Sense::hover());
        icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(14.0, 14.0)), icon, t.icon, t.accent);
        let label = ui.label(name);
        if !tip.is_empty() {
            label.on_hover_text(tip);
        }
        more(ui);
        off && icon_button(ui, "close", &crate::i18n::fmt(tl!("Remove {name}"), &[("name", name)]), 9.0, ui.is_enabled()).clicked()
    })
    .inner
}

fn heading(ui: &mut Ui, t: &Tokens, words: &str) {
    ui.add_space(3.0);
    ui.label(RichText::new(words).color(t.text_dim).size(11.5));
}

/// The space of one row of the list, with its icon and name drawn.
fn row_space(ui: &mut Ui, t: &Tokens, icon: &str, name: &str, at: bool) -> (Rect, egui::Response) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    if at || resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, if at { t.checked } else { t.hover });
    }
    if at {
        resp.scroll_to_me(None);
    }
    let middle = rect.center().y;
    icons::paint(ui.painter(), Rect::from_center_size(egui::pos2(rect.left() + 15.0, middle), vec2(15.0, 15.0)), icon, t.icon, t.accent);
    let name = kit::shown(name, 60);
    let painter = ui.painter().with_clip_rect(rect.with_max_x(rect.left() + 190.0));
    painter.text(egui::pos2(rect.left() + 30.0, middle), egui::Align2::LEFT_CENTER, &name, crate::theme::regular(13.0), t.text);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, at, &name));
    (rect, resp)
}

fn plain_row(ui: &mut Ui, t: &Tokens, icon: &str, name: &str, at: bool) -> bool {
    row_space(ui, t, icon, name, at).1.clicked()
}

/// What a row of the editor is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Room,
    Account,
    Open,
}

impl What {
    const ALL: [What; 3] = [What::Room, What::Account, What::Open];

    fn label(self) -> &'static str {
        match self {
            What::Room => tl!("Room"),
            What::Account => tl!("Online account"),
            What::Open => tl!("Always available"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Line {
    what: What,
    place: Place,
    /// The choices as they are typed ([`choices_in`]).
    choices: String,
}

/// The choices as a line, parted by commas; by `;`, which no choice has, when one has a comma.
fn choices_line(choices: &[String]) -> String {
    if choices.iter().any(|c| c.contains(',')) { format!("{};", choices.join("; ")) } else { choices.join(", ") }
}

/// The choices a line names.
fn choices_in(line: &str) -> Vec<String> {
    let parted = if line.contains(';') { ';' } else { ',' };
    line.split(parted).map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect()
}

/// The dialog the list of places is written in.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Editor {
    lines: Vec<Line>,
    /// The lines as it opened with them.
    opened: Vec<Line>,
    error: String,
}

impl Editor {
    pub(crate) fn open(s: &Session) -> Editor {
        let line = |place: &Place| Line {
            what: match (place.is_booked(), place.online) {
                (true, true) => What::Account,
                (true, false) => What::Room,
                (false, _) => What::Open,
            },
            choices: choices_line(&place.choices),
            place: place.clone(),
        };
        let mut lines: Vec<Line> = s.prefs.places.iter().map(line).collect();
        if lines.is_empty() {
            lines.push(Line { what: What::Room, place: Place::default(), choices: String::new() });
        }
        Editor { opened: lines.clone(), lines, error: String::new() }
    }

    /// Whether something in it was changed.
    pub(crate) fn touched(&self) -> bool {
        self.lines != self.opened
    }

    /// The list as `calendar.places` takes it; `None` for a room without an address, which can't
    /// be booked. (A line with nothing in it is no place.)
    fn params(&self) -> Option<Value> {
        let mut list = Vec::new();
        for line in &self.lines {
            let mut place = line.place.clone();
            if place.name.trim().is_empty() && place.address.trim().is_empty() {
                continue;
            }
            if line.what == What::Open {
                place.address.clear();
                place.choices = choices_in(&line.choices);
            } else if place.address.trim().is_empty() {
                return None;
            }
            place.online = line.what == What::Account;
            list.push(place);
        }
        Some(json!({"places": list}))
    }

    /// Draw it over the form. `false` when it is done: saved, or left.
    pub(crate) fn show(&mut self, ctx: &egui::Context, app: &mut crate::MailApp) -> bool {
        let t = Tokens::get(ctx);
        let id = kit::field_id("places_dialog");
        let (mut save, mut cancel) = (false, false);
        let frame = egui::Frame::window(&ctx.global_style()).fill(t.surface).inner_margin(egui::Margin::same(16));
        egui::Modal::new(id).frame(frame).backdrop_color(t.scrim).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 48.0).clamp(160.0, 640.0));
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(RichText::new(tl!("Places")).font(crate::theme::semibold(14.0)));
            let mut gone = None;
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for (at, line) in self.lines.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt(id.with(("what", at))).width(130.0).selected_text(line.what.label()).show_ui(ui, |ui| {
                            for what in What::ALL {
                                ui.selectable_value(&mut line.what, what, what.label());
                            }
                        });
                        let text = |ui: &mut Ui, key: &str, value: &mut String, width: f32, hint: &str| {
                            let edit = egui::TextEdit::singleline(value).id(id.with((key, at))).desired_width(width).hint_text(hint);
                            crate::text_menu::field(ui.add(edit.char_limit(2_000)));
                        };
                        text(ui, "name", &mut line.place.name, 120.0, tl!("Name"));
                        if line.what == What::Open {
                            let said = |detail| match detail {
                                PlaceDetail::None => tl!("Name only"),
                                PlaceDetail::List => tl!("List"),
                                PlaceDetail::Text => tl!("Free text"),
                            };
                            let detail = &mut line.place.detail;
                            egui::ComboBox::from_id_salt(id.with(("detail", at))).width(96.0).selected_text(said(*detail)).show_ui(ui, |ui| {
                                for one in PlaceDetail::ALL {
                                    ui.selectable_value(detail, one, said(one));
                                }
                            });
                            if line.place.detail == PlaceDetail::List {
                                let width = (ui.available_width() - 40.0).max(60.0);
                                text(ui, "choices", &mut line.choices, width, tl!("Choices, separated by commas"));
                            }
                        } else {
                            text(ui, "address", &mut line.place.address, 170.0, tl!("Email address"));
                            let width = (ui.available_width() - 40.0).max(60.0);
                            text(ui, "about", &mut line.place.about, width, tl!("Notes"));
                        }
                        // (At the same place in every line, whatever is before it.)
                        ui.add_space((ui.available_width() - 32.0).max(0.0));
                        if icon_button(ui, "delete", tl!("Remove"), 14.0, true).clicked() {
                            gone = Some(at);
                        }
                    });
                }
            });
            if let Some(at) = gone {
                self.lines.remove(at);
            }
            if self.lines.len() < places::MAX_PLACES && ui.button(tl!("Add Place")).clicked() {
                self.lines.push(Line { what: What::Room, place: Place::default(), choices: String::new() });
            }
            kit::error(ui, &self.error);
            (save, cancel) = crate::dialogs::buttons(ui, tl!("Save"), true);
        });
        let layer = crate::keys::modal_layer(id);
        cancel |= crate::keys::escape(ctx, layer);
        save |= crate::keys::enter(ctx, layer);
        if cancel {
            return false;
        }
        if save {
            let Some(params) = self.params() else {
                self.error = tl!("A place that is booked needs its email address.").to_string();
                return true;
            };
            match app.run("calendar.places", params) {
                Ok(_) => return false,
                Err(why) => self.error = why,
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "meeting_places_tests.rs"]
mod tests;
