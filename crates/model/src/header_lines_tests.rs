// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use proptest::prelude::*;

use crate::HeaderLines;
use crate::headers::WORKING;

fn l(name: &str, value: &str) -> (String, String) {
    (name.into(), value.into())
}

#[test]
fn lines_come_back_in_order_and_as_they_were_written() {
    let long = "è".repeat(5000);
    let all = vec![l("List-Id", "<a>"), l("LIST-ID", "<b>"), l("", ""), l("X-MailCraft-Odd\u{0}", &long), l("List-Id", "")];
    let mut lines = HeaderLines::from(all.clone());
    assert_eq!(lines.to_vec(), all);
    assert_eq!((lines.len(), lines.is_empty()), (5, false));
    lines.push(l("Sender", "x"));
    assert_eq!(lines.iter().last(), Some(("Sender", "x")));
    lines.retain(|(name, _)| !name.eq_ignore_ascii_case("list-id"));
    assert_eq!(lines.to_vec(), vec![all[2].clone(), all[3].clone(), l("Sender", "x")]);
    lines.retain(|_| false);
    assert!(lines.is_empty() && lines == HeaderLines::default());
}

#[test]
fn every_name_known_by_its_place_reads_back() {
    let all: Vec<_> = WORKING.iter().map(|name| l(name, "v")).collect();
    assert_eq!(HeaderLines::from(all.clone()).to_vec(), all);
}

proptest! {
    #[test]
    fn any_lines_are_held_and_written_as_a_list_of_pairs(all in proptest::collection::vec((".{0,80}", ".{0,300}"), 0..12)) {
        let lines = HeaderLines::from(all.clone());
        prop_assert_eq!(lines.to_vec(), all.clone());
        let json = serde_json::to_string(&lines).unwrap();
        prop_assert_eq!(&json, &serde_json::to_string(&all).unwrap());
        prop_assert_eq!(serde_json::from_str::<HeaderLines>(&json).unwrap(), lines);
    }
}
