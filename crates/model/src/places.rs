// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where meetings are held: the owner's list of places, and the one line of text a meeting says
//! its places in. A place is either booked (a room, or an account that holds one meeting at a
//! time: it has an address, is invited as a guest of its own kind and answers), or always
//! available (a chat program where any number of meetings are held at once), perhaps with more
//! to say: one of a list, or a few words.
//!
//! A meeting's places are written as `Elm; Discord: Design`, which every calendar program shows
//! as it is. Nothing else is kept: what of the line is a place of the list is found again by its
//! name, so a list that changes never changes a meeting.

use serde::{Deserialize, Serialize};

use crate::calendar::GuestKind;

/// Most places in the list, and choices in one place.
pub const MAX_PLACES: usize = 200;
/// Longest name of a place, of a choice and of what is said about one, in characters.
pub const MAX_PLACE_NAME: usize = 80;
/// Most pieces a line of places is taken apart in; the rest stays one piece.
const MAX_PIECES: usize = 50;

/// What a place always available asks for beside its name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlaceDetail {
    /// Nothing: its name says it.
    #[default]
    None,
    /// One of [`Place::choices`].
    List,
    /// A few words of the owner's.
    Text,
}

impl PlaceDetail {
    pub const ALL: [PlaceDetail; 3] = [PlaceDetail::None, PlaceDetail::List, PlaceDetail::Text];

    pub fn parse(s: &str) -> Option<PlaceDetail> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" | "" => Some(PlaceDetail::None),
            "list" => Some(PlaceDetail::List),
            "text" => Some(PlaceDetail::Text),
            _ => None,
        }
    }
}

/// One place of the owner's list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Place {
    pub name: String,
    /// The address it is booked at; empty for a place that is always available.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub address: String,
    /// It is booked as a thing (an account for online meetings) and not as a room.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub online: bool,
    /// A few words about it (`4 seats, first floor`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    #[serde(deserialize_with = "lenient_detail")]
    pub detail: PlaceDetail,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
}

/// A kind this program doesn't know (a later version's) asks for nothing, so that the rest of the
/// settings is still read.
fn lenient_detail<'de, D: serde::Deserializer<'de>>(d: D) -> Result<PlaceDetail, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(value.as_str().and_then(PlaceDetail::parse).unwrap_or_default())
}

/// One line with no `;` (which parts the places of a meeting).
fn one_piece(text: &str) -> String {
    let text: String = text.chars().map(|c| if c.is_control() || c == ';' { ' ' } else { c }).collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A name as the list keeps it.
fn plain(text: &str) -> String {
    one_piece(text).chars().take(MAX_PLACE_NAME).collect::<String>().trim_end().to_string()
}

/// Two names are one place whatever their case.
fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

impl Place {
    /// It is booked: it has an address, and is asked.
    pub fn is_booked(&self) -> bool {
        !self.address.is_empty()
    }

    /// The kind of guest it is invited as.
    pub fn kind(&self) -> GuestKind {
        if self.online { GuestKind::Resource } else { GuestKind::Room }
    }

    /// Within the limits, with nothing that doesn't go with what it is.
    fn tidied(mut self) -> Place {
        self.name = plain(&self.name);
        self.about = plain(&self.about);
        self.address = self.address.trim().chars().filter(|c| !c.is_control()).take(320).collect();
        if self.is_booked() {
            (self.detail, self.choices) = (PlaceDetail::None, Vec::new());
        } else {
            self.online = false;
        }
        if self.detail != PlaceDetail::List {
            self.choices.clear();
        }
        let mut choices: Vec<String> = Vec::new();
        for choice in self.choices.iter().take(MAX_PLACES).map(|c| plain(c)) {
            if !choice.is_empty() && !choices.iter().any(|have| same(have, &choice)) {
                choices.push(choice);
            }
        }
        self.choices = choices;
        self
    }
}

/// The list as it is kept: each place tidied, none without a name, each name once.
pub fn tidied(list: Vec<Place>) -> Vec<Place> {
    let mut kept: Vec<Place> = Vec::new();
    for place in list.into_iter().take(MAX_PLACES).map(Place::tidied) {
        if !place.name.is_empty() && !kept.iter().any(|have| same(&have.name, &place.name)) {
            kept.push(place);
        }
    }
    kept
}

/// The pieces of a line of places, in order.
pub fn pieces(line: &str) -> Vec<&str> {
    line.splitn(MAX_PIECES, ';').map(str::trim).filter(|piece| !piece.is_empty()).collect()
}

/// A piece of the line for a place: its name, with what is said beside it, however long that is
/// (a meeting that came with more keeps it).
pub fn piece(name: &str, detail: &str) -> String {
    let detail = one_piece(detail);
    if detail.is_empty() { name.to_string() } else { format!("{name}: {detail}") }
}

/// The places of `line` as one line again.
pub fn joined<I: IntoIterator<Item = S>, S: AsRef<str>>(parts: I) -> String {
    let mut line = String::new();
    for part in parts {
        let part = part.as_ref().trim();
        if !part.is_empty() {
            if !line.is_empty() {
                line.push_str("; ");
            }
            line.push_str(part);
        }
    }
    line
}

/// The place of the list that `piece` names, with what it says beside the name. The longest name
/// wins (`Discord: Stage` is a place of its own beside `Discord`).
pub fn find<'a>(list: &'a [Place], piece: &str) -> Option<(&'a Place, String)> {
    let piece = piece.trim();
    if let Some(place) = list.iter().find(|place| same(&place.name, piece)) {
        return Some((place, String::new()));
    }
    let mut best: Option<(&Place, String)> = None;
    for (at, _) in piece.match_indices(':') {
        let (Some(name), Some(rest)) = (piece.get(..at), piece.get(at.saturating_add(1)..)) else { continue };
        // (A room that is booked has nothing beside its name: `Elm: back door` is the owner's text.)
        if let Some(place) = list.iter().find(|place| !place.is_booked() && same(&place.name, name)) {
            best = Some((place, rest.trim().to_string()));
        }
    }
    best
}
