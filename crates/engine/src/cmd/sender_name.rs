// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The first and the last name in the name a sender is shown by, for a contact made of the sender.

/// Words that stand after a comma without being a first name: `Acme, Inc.`, `Ann Lee, MD PhD`. (In
/// small letters, without dots.)
const NO_FIRST_NAMES: &str = "ab co company corp corporation esq ii iii inc incorporated iv jr limited ltd oy ph phd pty ptyltd se sr the";

/// Those that are the first letters of several words, so that each may have its dot: `Acme, S.A.`.
/// (The others with a dot after each letter are initials: `Smith, J.R.`.)
const OF_SEVERAL_WORDS: &str = "ag aps as bv cpa gmbh kg llc llp lp mba md nv plc sa sarl sas spa srl sro";

/// Most words either side of the comma has in a person's name.
const MAX_WORDS: usize = 3;

/// `First Last` splits at the last space, and a single word is a first name. `Last, First`, as
/// many directories write a name, splits at its comma (#3675); a comma in a name that doesn't look
/// like a person's is a character like any other.
pub(crate) fn first_and_last(name: &str) -> (String, String) {
    let (first, last) = last_name_first(name).or_else(|| name.rsplit_once(' ')).unwrap_or((name, ""));
    (first.trim().to_string(), last.trim().to_string())
}

/// Whether `word` is one of those, or has no letter.
fn is_known(word: &str) -> bool {
    let bare: String = word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    let is_in = |list: &str| list.split(' ').any(|known| known == bare);
    let initials = word.contains('.') && word.split('.').all(|part| part.chars().count() < 2);
    bare.is_empty() || is_in(OF_SEVERAL_WORDS) || (!initials && is_in(NO_FIRST_NAMES))
}

/// The first and the last name in `Last, First`.
fn last_name_first(name: &str) -> Option<(&str, &str)> {
    let (last, first) = name.split_once(',')?;
    let is_name = |part: &str| (1..=MAX_WORDS).contains(&part.split_whitespace().count()) && !part.contains(|c: char| c == ',' || c.is_numeric());
    // `Ph. D.` is one word, and `Pty.Ltd.` is two.
    let is_first_name = |(before, word): (&str, &str)| !is_known(word) && !is_known(&format!("{before}{word}")) && !word.split('.').all(is_known);
    let words = first.split_whitespace();
    (is_name(last) && is_name(first) && std::iter::once("").chain(words.clone()).zip(words).any(is_first_name)).then_some((first, last))
}
