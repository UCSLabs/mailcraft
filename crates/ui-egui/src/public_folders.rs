// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Public Folders in the window (#1263): the calendars and address books of an Exchange server
//! account's public folders, and which of them are shown.
//!
//! The dialog only runs commands: List asks for the listing (`publicFolders.list`) and starts the
//! account's Send/Receive, which brings it; a tick shows a folder (`publicFolders.open`), read at
//! each Send/Receive from then on, and taking the tick off removes it (`publicFolders.close`).
//! Nothing is asked of the server before the owner presses List.

use egui::Ui;
use mailcraft_model::Id;
use serde_json::{Value, json};

use crate::MailApp;
use crate::theme::Tokens;

/// One folder as `publicFolders.listed` answers it.
struct Row {
    id: String,
    name: String,
    calendar: bool,
    open: bool,
}

fn rows(list: Option<&Value>) -> Vec<Row> {
    let mut rows: Vec<Row> = list
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some(Row {
                id: f.get("id")?.as_str()?.to_owned(),
                name: f.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                calendar: f.get("kind").and_then(Value::as_str) == Some("calendar"),
                open: f.get("open").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect();
    rows.sort_by_key(|row| row.name.to_lowercase());
    rows
}

/// `account` as the choice of accounts names it: its address, and what tells it from another one with
/// the same address (#3287 review).
fn named(app: &MailApp, account: &mailcraft_model::Account) -> String {
    let Some(apart) = mailcraft_engine::cmd::public_folders::told_apart(&app.session, account) else { return account.email.clone() };
    let number = apart.number.map(|n| n.to_string()).unwrap_or_default();
    let said: Vec<&str> = [apart.label.trim(), apart.host.as_str(), number.as_str()].into_iter().filter(|part| !part.is_empty()).collect();
    format!("{} ({})", account.email, said.join(", "))
}

#[cfg(test)]
#[path = "public_folders_tests.rs"]
mod tests;

/// The dialog's content for `account`, which the owner can switch when more than one account can
/// show public folders; `error` is what went wrong last. Answers whether it is to close.
pub(crate) fn show(app: &mut MailApp, ui: &mut Ui, account: &mut Id, error: &mut String, t: &Tokens) -> bool {
    // (Several Exchange server accounts can each have public folders: the dialog says whose it
    // lists, ticks and removes.)
    let eligible: Vec<(Id, String)> = app
        .session
        .mailbox
        .account_rows()
        .into_iter()
        .filter(|a| mailcraft_engine::cmd::public_folders::eligible(a))
        .map(|a| (a.id, named(app, &a)))
        .collect();
    // (The shown account can go while the dialog is open — `account.remove`: the choice moves to
    // a remaining one, and the dialog closes when no account can show public folders (#1365 review).)
    if !eligible.iter().any(|(id, _)| id == account) {
        match eligible.first() {
            Some((id, _)) => {
                *account = *id;
                error.clear();
            }
            None => {
                app.status(tl!("No account here can show public folders."));
                return true;
            }
        }
    }
    if eligible.len() > 1 {
        let current = eligible.iter().find(|(id, _)| id == account).map(|(_, email)| email.clone()).unwrap_or_default();
        let shown = *account;
        egui::ComboBox::from_id_salt("public_folders_account").selected_text(current).show_ui(ui, |ui| {
            for (id, email) in &eligible {
                ui.selectable_value(account, *id, email.clone());
            }
        });
        // (An error of the account left is nobody's news for the one coming in (#1270 review).)
        if *account != shown {
            error.clear();
        }
        ui.add_space(4.0);
    }
    let owner = app.session.mailbox.account(*account).map(|a| a.email.clone()).unwrap_or_default();
    let listed = app.session.run("publicFolders.listed", &json!({"account": *account})).unwrap_or_default();
    let pending = listed.get("pending").and_then(Value::as_bool).unwrap_or(false);
    let has_list = listed.get("listed").and_then(Value::as_bool).unwrap_or(false);
    let failed = listed.get("failed").and_then(Value::as_bool).unwrap_or(false);
    // (A listing cut by its caps says nothing about the folders it didn't reach (#1365 review).)
    let truncated = listed.get("truncated").and_then(Value::as_bool).unwrap_or(false);
    // (Reading only while a run that actually carries this account's listing is under way: the
    // browse rides a whole run of that own account, so another account's run neither reads it nor
    // holds up List — a listing whose Send/Receive wouldn't start waits in the account's state,
    // and List can be pressed again meanwhile. A calendar-only job carries no listing either
    // (#1263, #1365 and #1270 reviews).)
    let reading = pending && app.public_listing_reading(*account);
    let mut folders = rows(listed.get("folders"));
    // (What is shown and wasn't in a listing this session: the ones picked before. A saved pick
    // stands beside a listed row of the same id when the server calls that folder something else
    // now: the pick is what the owner opened, the listed row what the folder is today — and
    // ticking that one waits for the pick to be closed. When the kinds match, the listed row
    // carries the pick's tick by itself (#1270 review round 20).)
    for open in rows(listed.get("open")) {
        if !folders.iter().any(|row| row.id == open.id && row.calendar == open.calendar) {
            folders.push(open);
        }
    }
    folders.sort_by_key(|row| row.name.to_lowercase());

    ui.label(crate::i18n::fmt(
        tl!(
            "Calendars and address books in your organisation's public folders, read with {owner}'s sign-in. The calendars you tick are read at each Send/Receive, read-only; an address book that is ticked isn't read yet. What is ticked is kept on this computer only."
        ),
        &[("owner", &owner)],
    ));
    // (Said before it is pressed: the listing rides a whole run, CodeRabbit on #3287.)
    ui.label(
        egui::RichText::new(tl!("Listing them runs this account's Send/Receive, which also sends the mail and changes that are waiting."))
            .color(t.text_dim),
    );
    ui.add_space(6.0);
    let mut toggled: Option<(String, bool)> = None;
    if folders.is_empty() {
        if has_list && !pending && !failed && !truncated {
            ui.label(egui::RichText::new(tl!("The public folders have no calendar or address book that you can see.")).color(t.text_dim));
        }
    } else {
        egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
            for row in &folders {
                ui.horizontal(|ui| {
                    let mut on = row.open;
                    // (An address book can't be shown yet: public address books come with a later
                    // version. One a file kept on the list can still be taken off it.)
                    let can = row.calendar || row.open;
                    let tick = ui
                        .add_enabled(can, egui::Checkbox::new(&mut on, row.name.as_str()))
                        .on_disabled_hover_text(tl!("Public address books come with a later version."));
                    if tick.changed() {
                        toggled = Some((row.id.clone(), on));
                    }
                    let kind = if row.calendar { tl!("Calendar") } else { tl!("Address book") };
                    ui.label(egui::RichText::new(kind).color(t.text_dim).size(11.0));
                });
            }
        });
    }
    if has_list && !pending && truncated {
        ui.label(
            egui::RichText::new(tl!(
                "Not every public folder could be looked through, so this list may be incomplete. Listing again may leave the same folders out."
            ))
            .color(t.text_dim),
        );
    }
    if reading {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(egui::RichText::new(tl!("Reading the list of public folders from the server…")).color(t.text_dim));
        });
    }
    // (Asked for with no run at it: left out of a round, or waiting for its turn. Beside an error too,
    // which says why it didn't start.)
    if pending && !reading && app.public_folders_sync.is_none() {
        ui.label(egui::RichText::new(tl!("The list is read at the next Send/Receive.")).color(t.text_dim));
    }
    if failed && !pending {
        ui.label(egui::RichText::new(tl!("Couldn't read the list of public folders from the server.")).color(t.red));
    }
    if !error.is_empty() {
        ui.label(egui::RichText::new(error.as_str()).color(t.red));
    }
    let mut close = false;
    let mut list = false;
    ui.add_space(4.0);
    crate::dialogs::button_row(ui, |ui| {
        close = ui.add(egui::Button::new(tl!("Close")).min_size(egui::vec2(72.0, 26.0))).clicked();
        let label = if has_list { tl!("List Again") } else { tl!("List Public Folders") };
        list = crate::widgets::primary_button(ui, label, !reading).clicked();
    });
    if let Some((id, on)) = toggled {
        let command = if on { "publicFolders.open" } else { "publicFolders.close" };
        match app.execute(command, json!({"account": *account, "id": id})) {
            Ok(_) => {
                error.clear();
                if on {
                    app.status(tl!("It is read at the next Send/Receive."));
                }
            }
            // (The command's refusal in the window's language, as its parameterised words have
            // it — the plain English string would show the twenty-first folder's limit in English
            // in every language (#1270 review).)
            Err(e) => *error = app.refusal_said(&e),
        }
    }
    if list {
        error.clear();
        match app.execute("publicFolders.list", json!({"account": *account})) {
            // The listing comes with the account's Send/Receive; it is asked for once this
            // dialog's frame is over ([`crate::dialogs::after_show`]), so that a password
            // question it opens isn't restored over by this dialog (#1263 review).
            Ok(_) => app.public_folders_sync = Some(*account),
            Err(e) => *error = app.refusal_said(&e),
        }
    }
    close
}
