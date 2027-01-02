// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! People arranged by first name (#1702): "Aisha Rahman" before "Ben Ahmad", favourites first,
//! which the list starts with; and arranging by name goes by the last name.

use mailcraft_model::{AccountChoice, Contact, Id};
use serde_json::json;

use super::sorted_of;
use crate::{PeopleSort, Session};

const NOW: i64 = 1_790_000_000;

/// A mailbox with only these contacts, by first and last name (or a display name alone).
fn session(people: &[(&str, &str, &str)]) -> (Session, Vec<Id>) {
    let mut s = Session::at(crate::sample::mailbox(NOW, 0), NOW, 0);
    s.mailbox.contacts.clear();
    let ids = people
        .iter()
        .map(|(first, last, shown)| {
            s.mailbox.add_contact(Contact { first: (*first).into(), last: (*last).into(), display_name: (*shown).into(), ..Default::default() })
        })
        .collect();
    (s, ids)
}

fn names(s: &Session) -> Vec<String> {
    sorted_of(s, "", AccountChoice::All).iter().filter_map(|id| s.mailbox.contact(*id)).map(Contact::name).collect()
}

#[test]
fn by_first_name_the_list_runs_as_the_names_are_shown() {
    let (mut s, _) = session(&[("Chong Wei", "Tan", ""), ("Ben", "Ahmad", ""), ("Aisha", "Rahman", ""), ("", "", "Zed Display")]);
    let by_first = ["Aisha Rahman", "Ben Ahmad", "Chong Wei Tan", "Zed Display"];
    assert_eq!((s.view.people_sort, names(&s)), (PeopleSort::FirstName, by_first.map(String::from).to_vec()), "until it is arranged");
    s.run("people.arrange", &json!({"by": "name"})).unwrap();
    assert_eq!(names(&s), ["Ben Ahmad", "Aisha Rahman", "Chong Wei Tan", "Zed Display"], "by name is by the last name");
    assert_eq!(s.run("people.arrange", &json!({"by": "firstName"})).unwrap()["by"], "firstName");
    assert_eq!(names(&s), by_first);
}

#[test]
fn favourites_stay_first_by_first_name() {
    let (mut s, ids) = session(&[("Aisha", "Rahman", ""), ("Zara", "Ali", "")]);
    s.mailbox.contact_mut(ids[1]).unwrap().favorite = true;
    s.run("people.arrange", &json!({"by": "firstName"})).unwrap();
    assert_eq!(names(&s), ["Zara Ali", "Aisha Rahman"]);
}

/// By first name, a contact sits where the name its row shows puts it: a display name, when it
/// has one, rather than the first and last names behind it.
#[test]
fn by_first_name_a_contact_goes_by_the_name_its_row_shows() {
    let (mut s, _) = session(&[("Aisha", "Rahman", "Dr Rahman"), ("Ben", "Ahmad", ""), ("", "", "Lumen Studio")]);
    s.run("people.arrange", &json!({"by": "firstName"})).unwrap();
    assert_eq!(names(&s), ["Ben Ahmad", "Dr Rahman", "Lumen Studio"]);
}

/// A name is shown without what shows nothing (#454), so a contact sits where the name without it
/// puts it, and one whose display name shows nothing goes by its first and last name.
#[test]
fn by_first_name_what_shows_nothing_in_a_name_doesnt_move_a_contact() {
    let (mut s, ids) = session(&[("", "", "\u{202e}Maya Chen"), ("Zoe", "Ali", "\u{200b}"), ("Aisha", "Rahman", "")]);
    s.run("people.arrange", &json!({"by": "firstName"})).unwrap();
    assert_eq!(sorted_of(&s, "", AccountChoice::All), [ids[2], ids[0], ids[1]]);
}

#[test]
fn an_arrangement_it_doesnt_know_is_refused() {
    let (mut s, _) = session(&[("Aisha", "Rahman", "")]);
    assert!(s.run("people.arrange", &json!({"by": "nickname"})).is_err());
    assert_eq!(s.view.people_sort, PeopleSort::FirstName);
}

/// #3702: an accent sends no name to the end of the list, first letter or later, however the list
/// is arranged. Of two names that differ in one alone, the plain one comes first.
#[test]
fn a_name_with_an_accent_is_with_its_letter() {
    let people = [("Zoë", "Ali", ""), ("Zora", "Bell", ""), ("Élodie", "Martin", ""), ("Zoe", "Ali", ""), ("Ed", "Özdemir", ""), ("Ben", "Zane", "")];
    let (mut s, _) = session(&people);
    assert_eq!(names(&s), ["Ben Zane", "Ed Özdemir", "Élodie Martin", "Zoe Ali", "Zoë Ali", "Zora Bell"]);
    for by in ["name", "categories"] {
        s.run("people.arrange", &json!({"by": by})).unwrap();
        assert_eq!(names(&s), ["Zoe Ali", "Zoë Ali", "Zora Bell", "Élodie Martin", "Ed Özdemir", "Ben Zane"], "{by}");
    }
}

/// So it is where Unicode has the letter with the accent before the plain one, as in Greek.
#[test]
fn the_plain_one_of_two_greek_names_comes_first() {
    let (s, _) = session(&[("Άννα", "", ""), ("Αννα", "", ""), ("Βίκυ", "", "")]);
    assert_eq!(names(&s), ["Αννα", "Άννα", "Βίκυ"]);
}

/// A letter the window's language has in its alphabet keeps its place there.
#[test]
fn a_letter_of_the_languages_own_has_its_own_place() {
    use mailcraft_i18n::Lang;
    let (mut s, _) =
        session(&[("Örjan", "", ""), ("Čeněk", "", ""), ("Cyril", "", ""), ("Dana", "", ""), ("Zoe", "", ""), ("Olle", "", ""), ("Åsa", "", "")]);
    let mut by = |lang| {
        s.interface_language = lang;
        names(&s)
    };
    assert_eq!(by(Lang::English), ["Åsa", "Čeněk", "Cyril", "Dana", "Olle", "Örjan", "Zoe"]);
    assert_eq!(by(Lang::Czech), ["Åsa", "Cyril", "Čeněk", "Dana", "Olle", "Örjan", "Zoe"]);
    assert_eq!(by(Lang::Finnish), ["Čeněk", "Cyril", "Dana", "Olle", "Zoe", "Åsa", "Örjan"]);
}
