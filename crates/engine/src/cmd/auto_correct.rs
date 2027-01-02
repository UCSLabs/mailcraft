// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's autocorrect list ([`mailcraft_model::auto_correct`]): listed, added to, changed,
//! taken from, and brought in from or written to a plain text file. It is a preference
//! ([`crate::Prefs::auto_correct_list`]), which the front end saves. What it does while a message
//! is written is `compose.type`'s, with `autoCorrect`, which only the keyboard sends.

use mailcraft_model::auto_correct::{List, MAX_ENTRIES, MAX_FILE, MAX_REPLACE, MAX_WITH, Refused, Set};
use serde_json::{Value, json};

use super::{deliver, fail, source_within};
use crate::{CmdError, CmdResult, CommandSpec, Session, p};

/// The name an exported list is given.
pub const FILE_NAME: &str = "autocorrect.txt";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("autoCorrect.list", "Autocorrect List", "File › Options › Autocorrect", list)
            .params(r#"{} — the owner's own list: {"on": bool (`file.options` `autoCorrect`), "entries": [{"replace", "with", "starter"?}]}, in alphabetical order. `starter`: true for one of the English slips the list has to start with, as it came: only for text in English; the owner's own are for any language"#)
            .reads(),
        CommandSpec::new("autoCorrect.set", "Add to Autocorrect", "File › Options › Autocorrect", set).pure().params(
            r#"{"replace": string (up to 64 characters, starting and ending with a letter or a digit), "with": string (one line, up to 255), "was"?: string (the entry's `replace` before, when that is what changes)} — replaces `replace` with `with` as the owner types it from now on. Written with a capital, `replace` is only for text typed just so; in small letters it is for any, and what goes in follows its capitals. At most 2,000 entries. One of the entries there are to start with becomes the owner's own by it. Answers {"done": "added"|"changed"|"unchanged", "entries": number}"#,
        ),
        CommandSpec::new("autoCorrect.remove", "Remove from Autocorrect", "File › Options › Autocorrect", remove)
            .pure()
            .params(r#"{"replace": string} — letter for letter, as `autoCorrect.list` gives it. Absent is an error. One of the entries there are to start with stays away, also after an update. Answers {"entries": number}"#),
        CommandSpec::new("autoCorrect.import", "Import Autocorrect List", "File › Options › Autocorrect", import).pure().params(
            r#"{"data": base64 | "path": string, "name"?: string} — a plain text file (UTF-8, up to 4 MB): an entry a line, a tab between what is replaced and what goes in. An entry of the file takes the place of the list's for the same text; the others stay. Answers {"added", "changed", "leftOut" (lines that are no entry, or are past the 2,000), "entries"}"#,
        ),
        CommandSpec::new("autoCorrect.export", "Export Autocorrect List", "File › Options › Autocorrect", export)
            .params(r#"{"path"?: string} — the list as `autoCorrect.import` reads it; without a path, as base64 `data`"#)
            .reads(),
    ]
}

/// What the owner is told when an entry isn't taken.
fn refused(why: Refused) -> CmdError {
    match why {
        Refused::Replace => {
            failed!("the text to replace is up to {n} characters on one line, and starts and ends with a letter or a digit", n = MAX_REPLACE)
        }
        Refused::With => failed!("the text to put in is up to {n} characters on one line", n = MAX_WITH),
        Refused::Same => fail("the text to replace and the text to put in are the same"),
        Refused::Full => failed!("the autocorrect list has {n} entries, which is as many as it takes", n = MAX_ENTRIES),
    }
}

fn list(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &[])?;
    let entries: Vec<_> = s.prefs.auto_correct_list.iter().collect();
    Ok(json!({"on": s.prefs.auto_correct, "entries": entries}))
}

fn set(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["replace", "with", "was"])?;
    let (replace, with) = (p::req_str(v, "replace")?, p::req_str(v, "with")?);
    let mut next = s.prefs.auto_correct_list.clone();
    // (Taken out first: a full list still takes a change.)
    let was = p::str(v, "was").is_some_and(|was| was.trim() != replace.trim() && next.remove(was));
    let done = match next.set(replace, with).map_err(refused)? {
        Set::Changed => "changed",
        // (With `was` taken out the list isn't as it was, also when it had the pair already.)
        Set::Added | Set::Unchanged if was => "changed",
        Set::Added => "added",
        Set::Unchanged => "unchanged",
    };
    s.prefs.auto_correct_list = next;
    Ok(json!({"done": done, "entries": s.prefs.auto_correct_list.len()}))
}

fn remove(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["replace"])?;
    if !s.prefs.auto_correct_list.remove(p::req_str(v, "replace")?) {
        return Err(fail("that text isn't in the autocorrect list"));
    }
    Ok(json!({"entries": s.prefs.auto_correct_list.len()}))
}

fn import(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["data", "path", "name"])?;
    let too_large = || failed!("the file is larger than an autocorrect list can be ({mb} MB)", mb = MAX_FILE >> 20);
    // (Refused before it is decoded: base64 of more than the largest file.)
    if p::str(v, "data").is_some_and(|d| d.len() > (MAX_FILE.saturating_mul(4) / 3).saturating_add(1024)) {
        return Err(too_large());
    }
    let (_, bytes) = source_within(v, MAX_FILE as u64)?;
    if bytes.len() > MAX_FILE {
        return Err(too_large());
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| fail("the file isn't plain text (UTF-8)"))?;
    let mut next: List = s.prefs.auto_correct_list.clone();
    let done = next.add_text(text);
    if done.added + done.changed + done.unchanged + done.no_room == 0 {
        return Err(fail("the file has no autocorrect entries: each is a line, with a tab between the text to replace and the text to put in"));
    }
    s.prefs.auto_correct_list = next;
    Ok(json!({"added": done.added, "changed": done.changed, "leftOut": done.left_out, "entries": s.prefs.auto_correct_list.len()}))
}

fn export(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["path"])?;
    if s.prefs.auto_correct_list.is_empty() {
        return Err(fail("the autocorrect list is empty"));
    }
    deliver(v, FILE_NAME, s.prefs.auto_correct_list.to_text().into_bytes())
}
