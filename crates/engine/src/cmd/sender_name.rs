// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The first and the last name in the name a sender is shown by, for a contact made of the sender.

/// What stands after a comma without being a first name: `Acme, Inc.`, `Ann Lee, PhD`. (In small
/// letters, without dots and spaces.)
const NO_FIRST_NAMES: &str = "ab ag aps as bv co company corp corporation cpa esq gmbh ii iii inc incorporated iv jr kg limited llc llp \
lp ltd mba md nv oy phd plc ptyltd sa sarl sas se spa sr srl the";

/// Most words either side of the comma has in a person's name.
const MAX_WORDS: usize = 3;

/// `First Last` splits at the last space, and a single word is a first name. `Last, First`, as
/// many directories write a name, splits at its comma (#3675); a comma in a name that doesn't look
/// like a person's is a character like any other.
pub(crate) fn first_and_last(name: &str) -> (String, String) {
    let (first, last) = last_name_first(name).or_else(|| name.rsplit_once(' ')).unwrap_or((name, ""));
    (first.trim().to_string(), last.trim().to_string())
}

/// The first and the last name in `Last, First`.
fn last_name_first(name: &str) -> Option<(&str, &str)> {
    let (last, first) = name.split_once(',')?;
    let is_name = |part: &str| (1..=MAX_WORDS).contains(&part.split_whitespace().count()) && !part.contains(|c: char| c == ',' || c.is_numeric());
    let bare: String = first.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    (is_name(last) && is_name(first) && !bare.is_empty() && !NO_FIRST_NAMES.split(' ').any(|word| word == bare)).then_some((first, last))
}
