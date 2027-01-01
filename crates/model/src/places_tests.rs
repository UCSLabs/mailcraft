// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use proptest::prelude::*;

use crate::calendar::GuestKind;
use crate::places::{MAX_PLACE_NAME, MAX_PLACES, Place, PlaceDetail, find, joined, piece, pieces, tidied};

fn open(name: &str, detail: PlaceDetail, choices: &[&str]) -> Place {
    Place { name: name.into(), detail, choices: choices.iter().map(|c| c.to_string()).collect(), ..Default::default() }
}

fn room(name: &str) -> Place {
    Place { name: name.into(), address: format!("{}@example.org", name.to_lowercase()), ..Default::default() }
}

#[test]
fn a_line_of_places_is_taken_apart_and_put_together_again() {
    let list = [room("Elm"), open("Discord", PlaceDetail::List, &["Design"]), open("Discord: Stage", PlaceDetail::Text, &[])];
    let line = joined(["Elm", &piece("Discord", "Design"), "", " 12 High Street "]);
    assert_eq!(line, "Elm; Discord: Design; 12 High Street");
    let found: Vec<_> = pieces(&line).into_iter().map(|p| find(&list, p).map(|(place, said)| (place.name.as_str(), said))).collect();
    assert_eq!(found, [Some(("Elm", String::new())), Some(("Discord", "Design".into())), None]);
    // Whatever its case, and the longest name of two.
    assert_eq!(find(&list, "discord: stage: Friday").map(|(p, said)| (p.name.as_str(), said)), Some(("Discord: Stage", "Friday".into())));
    // A room has nothing beside its name, and a word that only starts as a name is none.
    assert!(find(&list, "Elm: back door").is_none() && find(&list, "Elmwood").is_none());
}

#[test]
fn the_list_is_kept_within_its_limits() {
    let mut booked = Place { online: true, detail: PlaceDetail::List, choices: vec!["x".into()], ..room("Zoom") };
    let list = tidied(vec![
        booked.clone(),
        open("  Dis;cord\n", PlaceDetail::List, &["Design", "design", " ", "a;b"]),
        open("zoom", PlaceDetail::None, &[]),
        open("", PlaceDetail::Text, &[]),
        Place { online: true, ..open(&"x".repeat(500), PlaceDetail::Text, &["left"]) },
    ]);
    (booked.detail, booked.choices) = (PlaceDetail::None, Vec::new());
    assert_eq!(list.len(), 3);
    assert_eq!((&list[0], list[0].kind(), room("Elm").kind()), (&booked, GuestKind::Resource, GuestKind::Room));
    assert_eq!((list[1].name.as_str(), list[1].choices.join("|")), ("Dis cord", "Design|a b".into()));
    assert_eq!((list[2].name.chars().count(), list[2].online, list[2].choices.len()), (MAX_PLACE_NAME, false, 0));
    assert_eq!(tidied((0..2 * MAX_PLACES).map(|n| open(&format!("p{n}"), PlaceDetail::None, &[])).collect()).len(), MAX_PLACES);
}

#[test]
fn a_kind_of_a_later_version_reads_as_none() {
    let place: Place = serde_json::from_str(r#"{"name": "Slack", "detail": "hologram", "later": 1}"#).unwrap();
    assert_eq!(place, open("Slack", PlaceDetail::None, &[]));
    assert_eq!(serde_json::to_string(&open("Slack", PlaceDetail::Text, &[])).unwrap(), r#"{"name":"Slack","detail":"text"}"#);
}

proptest! {
    #[test]
    fn any_line_reads(line in "\\PC{0,200}", name in "\\PC{0,20}", said in "\\PC{0,20}") {
        let list = tidied(vec![open(&name, PlaceDetail::Text, &[])]);
        let again = joined(pieces(&line));
        prop_assert_eq!(pieces(&again), pieces(&line));
        for p in pieces(&line) {
            let _ = find(&list, p);
        }
        if let Some(place) = list.first() {
            let (found, _) = find(&list, &piece(&place.name, &said)).expect("found by its name");
            prop_assert_eq!(found, place);
        }
    }
}
