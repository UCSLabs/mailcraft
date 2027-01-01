// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's list of places meetings are held at ([`mailcraft_model::places`]), and the places
//! that are booked for a meeting.

use mailcraft_model::places::{MAX_PLACES, Place, PlaceDetail, tidied};
use mailcraft_model::{Address, Attendee, Event, GuestKind, Response};
use serde_json::{Value, json};

use crate::cmd::{bad, fail};
use crate::{CmdError, CmdResult, CommandSpec, Session};

/// Most places booked for one meeting.
const MAX_BOOKED: usize = 50;

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec::new("calendar.places", "Meeting Places", "Meeting › Attendees", places).pure().params(
        r#"{"places"?: [{"name": string, "address"?: string (it is booked: a meeting held there invites this address, which answers; without one it is always available), "online"?: bool (booked, and an account for online meetings, not a room), "about"?: string, "detail"?: "none" (default) | "list" | "text" (what an always available place asks for beside its name), "choices"?: [string] (for "list")}] (the whole list, in place of the one there is)} — the places the Where line of a meeting offers; changes no meeting"#,
    )]
}

fn places(s: &mut Session, v: &Value) -> CmdResult {
    if let Some(list) = v.get("places") {
        let list = list.as_array().ok_or_else(|| bad("`places` is a list"))?;
        if list.len() > MAX_PLACES {
            return Err(failed!("The list holds at most {n} places.", n = MAX_PLACES));
        }
        let mut kept = Vec::new();
        for place in list {
            if let Some(detail) = place.get("detail")
                && detail.as_str().and_then(PlaceDetail::parse).is_none()
            {
                return Err(bad("`detail` is \"none\", \"list\" or \"text\""));
            }
            let place: Place = serde_json::from_value(place.clone()).map_err(|_| bad("a place is {\"name\": string, …}"))?;
            let address = place.address.trim();
            if !address.is_empty() && !Address::new("", address).is_valid() {
                return Err(failed!("\"{address}\" isn't an e-mail address", address = address));
            }
            kept.push(place);
        }
        // (As the list keeps them: nothing named is left out of it without a word.)
        let named = kept.len();
        let kept = tidied(kept);
        if kept.len() != named {
            return Err(fail("Each place needs a name of its own."));
        }
        s.prefs.places = kept;
    }
    Ok(json!({"places": s.prefs.places}))
}

/// What is booked for `e`, as `rooms` names it. One that was there keeps its answer and its kind;
/// a new one is of the kind the owner's list says, else a room.
pub(super) fn parse_rooms(s: &Session, e: &Event, text: &str) -> Result<Vec<Attendee>, CmdError> {
    let mut booked: Vec<Attendee> = Vec::new();
    for address in Address::parse_list(text) {
        if !address.is_valid() {
            return Err(failed!("\"{address}\" isn't an e-mail address", address = address.email));
        }
        if booked.iter().any(|b| b.address.same_mailbox(&address)) {
            continue;
        }
        if booked.len() >= MAX_BOOKED {
            return Err(failed!("At most {n} places can be booked for one meeting.", n = MAX_BOOKED));
        }
        let old = e.attendees.iter().find(|a| a.address.same_mailbox(&address));
        let listed = s.prefs.places.iter().find(|p| p.is_booked() && p.address.eq_ignore_ascii_case(address.email.trim()));
        let kind = old.map(|a| a.kind).filter(|kind| !kind.is_person()).or(listed.map(Place::kind)).unwrap_or(GuestKind::Room);
        booked.push(Attendee { address, optional: false, response: old.map_or(Response::None, |a| a.response), kind });
    }
    Ok(booked)
}
