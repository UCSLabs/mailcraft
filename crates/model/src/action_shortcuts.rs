// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Action Shortcuts (#2335): several steps on the selected messages in one click. A shortcut is
//! a name, an icon drawn in code, an optional keyboard shortcut (Ctrl+Shift+1 to 9) and a list
//! of steps, each a command of the engine with its parameters. They are kept in the mailbox file.
//!
//! The model only keeps them sound: a file can say anything, so [`repair`] caps their number,
//! their names, their steps and the size of each step's parameters. Which commands a step may
//! name, and what they do, is the engine's to say (`quickSteps.run`).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Most shortcuts a mailbox keeps.
pub const MAX_SHORTCUTS: usize = 50;
/// Most steps one shortcut takes.
pub const MAX_STEPS: usize = 12;
/// Most bytes one step's parameters take, written as JSON.
pub const MAX_STEP_PARAMS: usize = 4096;
/// The longest command id a step names.
pub const MAX_COMMAND: usize = 64;
/// The keyboard shortcuts a shortcut can have: Ctrl+Shift+1 to Ctrl+Shift+9 (0: none).
pub const MAX_KEY: u8 = 9;

/// The icons a shortcut can show, each drawn in code by the window. The first is the default,
/// and what a name this version doesn't know becomes.
pub const ICONS: [&str; 12] = ["bolt", "folder", "read", "flag", "reply", "forward", "tag", "delete", "archive", "check", "star", "pin"];

/// One shortcut.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ActionShortcut {
    /// Its id, unique among the mailbox's shortcuts (above 0). One a file gives out of range is
    /// read as one [`repair`] gives a new one, never as a reason to drop the shortcut.
    #[serde(deserialize_with = "read_id")]
    pub id: u32,
    pub name: String,
    /// One of [`ICONS`].
    pub icon: String,
    /// Ctrl+Shift+`key` runs it: 1 to [`MAX_KEY`], 0 for none. No two shortcuts share one.
    /// One a file gives out of range is read as one [`repair`] takes away.
    #[serde(skip_serializing_if = "is_zero", deserialize_with = "read_key")]
    pub key: u8,
    pub steps: Vec<ShortcutStep>,
}

impl Default for ActionShortcut {
    fn default() -> Self {
        ActionShortcut { id: 0, name: String::new(), icon: ICONS[0].into(), key: 0, steps: Vec::new() }
    }
}

/// One step of a shortcut: a command and its parameters. The messages it acts on aren't among
/// them: they are those the shortcut is run on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ShortcutStep {
    pub command: String,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub params: Map<String, Value>,
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

/// A number from a file, whatever it says: one too large is the largest `u64`, anything that
/// isn't a number 0 (CodeRabbit on #2519: a key of 300 dropped the whole shortcut).
fn lenient_number<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match Value::deserialize(deserializer)? {
        Value::Number(n) => n.as_u64().or_else(|| n.as_f64().filter(|f| *f >= 1.0).map(|_| u64::MAX)).unwrap_or(0),
        _ => 0,
    })
}

/// An id from a file: one past `u32` is `u32::MAX`, which [`repair`] renumbers.
fn read_id<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(u32::try_from(lenient_number(deserializer)?).unwrap_or(u32::MAX))
}

/// A key from a file: one past `u8` is `u8::MAX`, which [`repair`] takes away.
fn read_key<'de, D>(deserializer: D) -> Result<u8, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(u8::try_from(lenient_number(deserializer)?).unwrap_or(u8::MAX))
}

/// The shortcuts a new mailbox starts with, and one written before there were any: our own.
/// None names a folder, so each works in any mailbox.
pub fn starters() -> Vec<ActionShortcut> {
    let step = |command: &str| ShortcutStep { command: command.into(), params: Map::new() };
    vec![
        ActionShortcut {
            id: 1,
            name: "Read and archive".into(),
            icon: "archive".into(),
            key: 0,
            steps: vec![step("mail.markRead"), step("mail.archive")],
        },
        ActionShortcut { id: 2, name: "Flag and reply".into(), icon: "reply".into(), key: 0, steps: vec![step("mail.flag"), step("mail.reply")] },
        ActionShortcut { id: 3, name: "Finished".into(), icon: "check".into(), key: 0, steps: vec![step("mail.markRead"), step("mail.complete")] },
    ]
}

/// The shortcuts of a mailbox file, without the entries that aren't shortcuts. (One written
/// before there were shortcuts has [`starters`]: the field's default.)
pub(crate) fn read_shortcuts<'de, D>(deserializer: D) -> Result<Vec<ActionShortcut>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    crate::sync::lenient_list(deserializer)
}

/// Whether `command` is spelled as a command id: letters and digits in parts joined by dots.
pub fn is_command_id(command: &str) -> bool {
    !command.is_empty()
        && command.len() <= MAX_COMMAND
        && command.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric()))
        && command.contains('.')
}

/// Whether a step's parameters fit ([`MAX_STEP_PARAMS`]).
pub fn params_fit(params: &Map<String, Value>) -> bool {
    serde_json::to_vec(params).is_ok_and(|bytes| bytes.len() <= MAX_STEP_PARAMS)
}

/// The highest id a shortcut has; one above it, or 0, is given a new one ([`repair`]).
pub const MAX_SHORTCUT_ID: u32 = 1_000_000;

/// The id the next shortcut gets: one above the highest, or the lowest free one when that would
/// pass [`MAX_SHORTCUT_ID`].
pub fn next_id(list: &[ActionShortcut]) -> u32 {
    let above = list.iter().map(|s| s.id).max().unwrap_or(0).saturating_add(1);
    if above <= MAX_SHORTCUT_ID {
        return above;
    }
    (1..=MAX_SHORTCUT_ID).find(|id| !list.iter().any(|s| s.id == *id)).unwrap_or(MAX_SHORTCUT_ID)
}

/// Make the shortcuts read from a file sound: at most [`MAX_SHORTCUTS`], each with an id of its
/// own, a name, an icon this version draws, a key no other has, and 1 to [`MAX_STEPS`] steps
/// that name a command and whose parameters fit. Returns whether anything changed.
pub fn repair(list: &mut Vec<ActionShortcut>) -> bool {
    let mut changed = false;
    for s in list.iter_mut() {
        match crate::clean_name(&s.name) {
            Some(name) if name != s.name => {
                s.name = name;
                changed = true;
            }
            Some(_) => {}
            None => {
                s.name.clear();
                changed = true;
            }
        }
        if !ICONS.contains(&s.icon.as_str()) {
            s.icon = ICONS[0].into();
            changed = true;
        }
        let before = s.steps.len();
        s.steps.retain(|step| is_command_id(&step.command) && params_fit(&step.params));
        s.steps.truncate(MAX_STEPS);
        changed |= s.steps.len() != before;
    }
    let before = list.len();
    list.retain(|s| !s.name.is_empty() && !s.steps.is_empty());
    changed |= list.len() != before;
    if list.len() > MAX_SHORTCUTS {
        list.truncate(MAX_SHORTCUTS);
        changed = true;
    }
    // Keys once only the shortcuts kept are left: one dropped doesn't keep its key from the next.
    let mut keys = std::collections::HashSet::new();
    for s in list.iter_mut() {
        if s.key > MAX_KEY || (s.key != 0 && !keys.insert(s.key)) {
            s.key = 0;
            changed = true;
        }
    }
    // An id of 0, past the highest or taken already gets a new one: the lowest that is free.
    let mut seen = std::collections::HashSet::new();
    let mut renumber = Vec::new();
    for (i, s) in list.iter().enumerate() {
        if s.id == 0 || s.id > MAX_SHORTCUT_ID || !seen.insert(s.id) {
            renumber.push(i);
        }
    }
    let mut free = (1..=MAX_SHORTCUT_ID).filter(|id| !seen.contains(id));
    for i in renumber {
        if let (Some(s), Some(id)) = (list.get_mut(i), free.next()) {
            s.id = id;
            changed = true;
        }
    }
    changed
}
