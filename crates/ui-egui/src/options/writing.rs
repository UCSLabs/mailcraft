// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options › Writing: new messages and replies, what happens as you type, and spelling.

use egui::Ui;
use serde_json::json;

use super::{BASE, Choice, Kind, Row, Section, Setting, choice, run};
use crate::MailApp;
use crate::theme::{Tokens, regular};

const PAGE: Setting = Setting { page: Section::Writing, ..BASE };
const NEW: Setting = Setting { group: tl_later!("New messages and replies"), ..PAGE };
const TYPING: Setting = Setting { group: tl_later!("As you type"), ..PAGE };
/// The group Spelling, which Review › Custom Dictionary… goes to.
pub(crate) const SPELLING: &str = tl_later!("Spelling");
const SPELL: Setting = Setting { group: SPELLING, shown: |app| app.services.spelling.is_some(), ..PAGE };

pub(super) static SETTINGS: &[Setting] = &[
    Setting {
        label: tl_later!("Open in a new window"),
        words: tl_later!("pop out, compose, new messages, replies, forwards"),
        tip: tl_later!("Turned off, they start in the reading pane"),
        hit: "optionRepliesInWindow",
        kind: Kind::Switch { on: |app| app.ui.replies_in_window, set: |app, on| run(app, "ui.repliesInWindow", json!({"value": on})) },
        ..NEW
    },
    Setting {
        label: tl_later!("Include the original message when replying"),
        words: tl_later!("quote, quoted text"),
        kind: Kind::Switch { on: |app| app.session.prefs.quote_on_reply, set: |app, on| run(app, "file.options", json!({"quoteOnReply": on})) },
        ..NEW
    },
    // (For forwards too, which always have the original: never greyed.)
    Setting {
        label: tl_later!("Edit the original as part of my text"),
        words: tl_later!("quote, replies, forwards, inline"),
        tip: tl_later!("In replies and forwards"),
        sub: true,
        kind: Kind::Switch { on: |app| app.session.prefs.edit_original, set: |app, on| run(app, "file.options", json!({"editOriginal": on})) },
        ..NEW
    },
    // Undo Send (#950): how long a message waits in the Outbox after Send, so that it can still be taken back.
    Setting {
        label: tl_later!("Wait before sending"),
        words: tl_later!("undo send, delay, outbox, recall"),
        tip: tl_later!("Time to undo, in the Outbox. Off sends with the next Send/Receive."),
        kind: Kind::Pick { choices: waits, set: |app, value| run(app, "sync.waitBeforeSending", json!({"seconds": value})), few: false },
        ..NEW
    },
    Setting {
        label: tl_later!("Automatic bulleted and numbered lists"),
        words: tl_later!("autoformat, bullets, numbering"),
        tip: tl_later!("Type * or - for bullets, 1. or 1) for numbers, then a space"),
        kind: Kind::Switch { on: |app| app.session.prefs.auto_lists, set: |app, on| run(app, "file.options", json!({"autoLists": on})) },
        ..TYPING
    },
    Setting {
        label: tl_later!("Capitalize the first word of sentences"),
        words: tl_later!("autocorrect, autoformat, capital letters, upper case"),
        tip: tl_later!("Undo restores what you typed"),
        kind: Kind::Switch { on: |app| app.session.prefs.auto_capitalize, set: |app, on| run(app, "file.options", json!({"autoCapitalize": on})) },
        ..TYPING
    },
    Setting {
        label: tl_later!("Check spelling as you type"),
        words: tl_later!("spell check, spellcheck, proofing, mistakes"),
        hit: "optionSpellingAsYouType",
        kind: Kind::Switch { on: |app| app.ui.check_spelling_as_you_type, set: |app, on| run(app, "ui.spelling", json!({"asYouType": on})) },
        ..SPELL
    },
    Setting {
        label: tl_later!("Default spelling language"),
        words: tl_later!("dictionary, proofing"),
        sub: true,
        kind: Kind::Pick { choices: languages, set: |app, value| run(app, "ui.spelling", json!({"language": value})), few: false },
        ..SPELL
    },
    Setting {
        label: tl_later!("Ignore words in UPPERCASE"),
        words: tl_later!("capitals, spell check"),
        sub: true,
        kind: Kind::Switch { on: |app| app.ui.spelling_ignore_uppercase, set: |app, on| run(app, "ui.spelling", json!({"ignoreUppercase": on})) },
        ..SPELL
    },
    Setting {
        label: tl_later!("Ignore words that contain numbers"),
        words: tl_later!("digits, spell check"),
        sub: true,
        kind: Kind::Switch { on: |app| app.ui.spelling_ignore_numbers, set: |app, on| run(app, "ui.spelling", json!({"ignoreNumbers": on})) },
        ..SPELL
    },
    Setting {
        label: tl_later!("Custom dictionary"),
        words: tl_later!("add word, remove word, personal dictionary, spell check"),
        kind: Kind::Own(dictionary_count),
        below: Some(dictionary),
        ..SPELL
    },
    Setting { group: SPELLING, label: tl_later!("Spelling is unavailable on this platform"), shown: |app| app.services.spelling.is_none(), ..PAGE },
];

fn waits(app: &MailApp) -> Vec<Choice> {
    let now = app.session.prefs.undo_send();
    let name = |n: u8| match n {
        0 => tl!("Off").to_string(),
        // (A whole number of minutes from a minute on, #1799.)
        n if n >= 60 && n % 60 == 0 => tln!(u64::from(n / 60), "{n} minute", "{n} minutes"),
        n => tln!(u64::from(n), "{n} second", "{n} seconds"),
    };
    mailcraft_engine::Prefs::UNDO_SEND_CHOICES.into_iter().map(|n| choice(name(n), n, n == now)).collect()
}

fn languages(app: &MailApp) -> Vec<Choice> {
    let mut tags = app.services.spelling.as_deref().map(|host| host.locales()).unwrap_or_default();
    tags.sort_unstable();
    tags.dedup();
    let saved = app.ui.spelling_language.as_str();
    // (One that isn't on this computer any more checks as Automatic.)
    let mut all = vec![choice(tl!("Automatic"), "", !tags.iter().any(|tag| tag == saved))];
    all.extend(tags.iter().map(|tag| choice(crate::spelling::locale_name(tag), tag.as_str(), tag == saved)));
    all
}

/// The list of the owner's own words, unfolded ([`super::set_unfolded`]).
pub(crate) const DICTIONARY: &str = "customDictionary";

/// How many words the owner has added, on the button that unfolds them.
fn dictionary_count(app: &mut MailApp, ui: &mut Ui, row: &Row<'_>) {
    let words = tln!(app.ui.custom_dictionary.len(), "{n} word", "{n} words");
    super::unfold(ui, DICTIONARY, false, row.label, &words, row.tip);
}

/// The words of the custom dictionary, each with Remove, and a field to add some.
fn dictionary(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    if !super::unfolded(ui, DICTIONARY, false) {
        return;
    }
    let draft_id = egui::Id::unique("spelling_dict_draft");
    let mut draft = ui.ctx().data(|data| data.get_temp::<String>(draft_id)).unwrap_or_default();
    crate::rtl::line(ui, |ui| {
        let edit = egui::TextEdit::singleline(&mut draft).hint_text(tl!("Words, separated by commas or spaces")).desired_width(280.0);
        let edit = ui.add(edit);
        ui.ctx().accesskit_node_builder(edit.id, |node| node.set_label(tl!("Custom dictionary")));
        let add = ui.button(tl!("Add"));
        if add.clicked() || (edit.lost_focus() && crate::keys::enter(ui.ctx(), ui.layer_id())) {
            let pending: Vec<String> = crate::spelling::split_words(&draft).iter().map(|word| (*word).to_string()).collect();
            draft = crate::spelling::words_not_added(app, pending).join(" ");
        }
    });
    ui.ctx().data_mut(|data| data.insert_temp(draft_id, draft));
    let count = app.ui.custom_dictionary.len();
    if count == 0 {
        return;
    }
    egui::ScrollArea::vertical().id_salt("opt_spelling_dictionary").max_height(156.0).auto_shrink([false, true]).show_rows(
        ui,
        24.0,
        count,
        |ui, range| {
            let shown: Vec<String> = range.filter_map(|index| app.ui.custom_dictionary.get(index).cloned()).collect();
            for word in shown {
                crate::rtl::line(ui, |ui| {
                    if ui.button(tl!("Remove")).clicked() {
                        let _ = app.run("ui.dictionary.remove", json!({"word": word}));
                    }
                    ui.add(egui::Label::new(egui::RichText::new(word).font(regular(12.5)).color(t.text)).truncate());
                });
            }
        },
    );
}
