// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Contact Groups (#3687): the groups by name, and the form that makes or changes one. It only
//! collects: Save and Delete run `people.newGroup`, `people.editGroup` and `people.deleteGroup`.

use std::collections::{HashMap, HashSet};

use egui::{RichText, Ui};
use mailcraft_engine::Session;
use mailcraft_engine::cmd::{compose::as_typed, people_groups};
use mailcraft_model::{Address, ContactGroup, GroupMember, Id, Mailbox, is_member_email, search};
use serde_json::{Value, json};

use crate::MailApp;
use crate::dialogs::{button_row, buttons};

/// The dialog's width.
pub const WIDTH: f32 = 460.0;
/// The longest a name or an address is shown here, in characters.
const SHOWN: usize = 120;

#[derive(Debug, Default)]
pub struct ContactGroups {
    chosen: Option<Id>,
    /// Whether Delete asked about the chosen one.
    deleting: bool,
    form: Option<Form>,
    error: String,
}

/// A group being made (`id` `None`) or changed.
#[derive(Debug, Default)]
struct Form {
    id: Option<Id>,
    name: String,
    members: Vec<GroupMember>,
    /// What is typed to add somebody.
    adding: String,
    /// The form has just opened: its name takes the keyboard.
    fresh: bool,
}

impl Form {
    fn of(group: Option<&ContactGroup>) -> Form {
        let group = group.cloned();
        Form {
            id: group.as_ref().map(|g| g.id),
            name: group.as_ref().map(|g| g.name.clone()).unwrap_or_default(),
            members: group.map(|g| g.members).unwrap_or_default(),
            adding: String::new(),
            fresh: true,
        }
    }

    /// Puts who is typed among the members: an address as the contact with it where there is one, a
    /// name as the one contact it stands for, another group's as everybody in it. What is neither
    /// stays in the line, and is said (`false`).
    fn add(&mut self, session: &Session) -> bool {
        let mailbox = &session.mailbox;
        let (line, _) = crate::forms::check_names(session, &self.adding);
        let (good, bad): (Vec<Address>, Vec<Address>) = Address::parse_list(&line).into_iter().partition(|a| is_member_email(&a.email));
        if !good.is_empty() {
            let mut there: HashSet<String> = self.members.iter().map(|m| search::address_key(&mailbox.member_address(m).email)).collect();
            let mut contacts = HashMap::new();
            for c in mailbox.contacts.values() {
                for e in &c.emails {
                    contacts.entry(search::address_key(&e.value)).or_insert(c);
                }
            }
            for who in good {
                let key = search::address_key(&who.email);
                let contact = contacts.get(&key);
                if there.insert(key) {
                    let name = contact.map_or(who.name, |c| c.name());
                    self.members.push(GroupMember { contact: contact.map_or(0, |c| c.id), name, email: who.email });
                }
            }
        }
        self.adding = bad.iter().map(as_typed).collect::<Vec<_>>().join("; ");
        bad.is_empty()
    }

    fn params(&self, mailbox: &Mailbox) -> Value {
        // (A contact that is gone, or has another address now, leaves the address it is written to.)
        let member = |m: &GroupMember| {
            let now = mailbox.member_address(m);
            let key = search::address_key(&now.email);
            let has = mailbox.contact(m.contact).is_some_and(|c| c.emails.iter().any(|e| search::address_key(&e.value) == key));
            if has { json!({"contact": m.contact, "email": now.email}) } else { json!(now.full()) }
        };
        let mut params = json!({"name": self.name, "members": self.members.iter().map(member).collect::<Vec<_>>()});
        if let (Some(id), Some(map)) = (self.id, params.as_object_mut()) {
            map.insert("id".into(), json!(id));
        }
        params
    }
}

fn shown(text: &str) -> String {
    crate::forms::kit::shown(text, SHOWN)
}

impl ContactGroups {
    /// The groups, or with `new` the form for another one.
    pub fn open(new: bool) -> ContactGroups {
        ContactGroups { form: new.then(|| Form::of(None)), ..ContactGroups::default() }
    }

    /// Draws it; true once it is closed.
    pub fn show(&mut self, app: &mut MailApp, ui: &mut Ui, enter: bool) -> bool {
        if self.form.is_some() {
            self.show_form(app, ui, enter);
            return false;
        }
        if self.deleting { self.ask(app, ui) } else { self.show_list(app, ui) }
    }

    fn show_list(&mut self, app: &mut MailApp, ui: &mut Ui) -> bool {
        let t = crate::theme::Tokens::get(ui.ctx());
        let groups = people_groups::sorted(&app.session);
        self.chosen = self.chosen.filter(|id| groups.iter().any(|g| g.id == *id)).or_else(|| groups.first().map(|g| g.id));
        let mut open = None;
        // (Above the list: in some languages it does not fit beside the others.)
        let new = crate::widgets::primary_button(ui, tl!("New Contact Group"), true).clicked();
        ui.add_space(4.0);
        egui::ScrollArea::vertical().max_height(280.0).auto_shrink([false, true]).show_rows(ui, 28.0, groups.len().max(1), |ui, rows| {
            for g in groups.get(rows).unwrap_or_default() {
                let label = format!("{} ({})", shown(&g.name), tln!(g.members.len(), "{n} member", "{n} members"));
                let row = egui::Button::selectable(self.chosen == Some(g.id), RichText::new(label).color(t.text))
                    .min_size(egui::vec2(ui.available_width(), 28.0));
                let r = ui.add(row);
                if r.clicked() {
                    self.chosen = Some(g.id);
                }
                if r.double_clicked() {
                    open = Some(Form::of(Some(g)));
                }
            }
            if groups.is_empty() {
                ui.label(RichText::new(tl!("No contact groups yet. A group is a name for several people you write to together.")).color(t.text_dim));
            }
        });
        let (mut edit, mut delete, mut write, mut done) = (false, false, false, false);
        let some = self.chosen.is_some();
        ui.add_space(4.0);
        button_row(ui, |ui| {
            let button = |ui: &mut Ui, label: &str, on: bool| ui.add_enabled(on, egui::Button::new(label).min_size(egui::vec2(72.0, 26.0))).clicked();
            done = button(ui, tl!("Close"), true);
            delete = button(ui, tl!("Delete"), some);
            edit = button(ui, tl!("Edit"), some);
            write = button(ui, tl!("New Email"), some);
        });
        if edit {
            open = groups.iter().find(|g| Some(g.id) == self.chosen).map(|g| Form::of(Some(g)));
        }
        self.form = if new { Some(Form::of(None)) } else { open };
        self.deleting = delete;
        if write && let Some(group) = self.chosen.and_then(|id| app.session.mailbox.contact_group(id)) {
            let to = mailcraft_model::format_list(&app.session.mailbox.group_addresses(group));
            // (In a window of its own where the owner has it so; a refusal is said in the status bar.)
            let _ = app.run("mail.new", json!({"to": to}));
            done = true;
        }
        done
    }

    /// "Delete the group?": deleting one is for good, as a contact's is.
    fn ask(&mut self, app: &mut MailApp, ui: &mut Ui) -> bool {
        let group = self.chosen.and_then(|id| app.session.mailbox.contact_group(id));
        let name = group.map(|g| shown(&g.name)).unwrap_or_default();
        ui.label(crate::i18n::fmt(tl!("\"{name}\" will be permanently deleted."), &[("name", &name)]));
        ui.label(tl!("The contacts in it stay."));
        let (ok, cancel) = buttons(ui, tl!("Delete"), group.is_some());
        if ok && let Err(e) = app.execute("people.deleteGroup", json!({"id": self.chosen})) {
            let said = app.refusal_said(&e);
            app.status(said);
        }
        self.deleting = !(ok || cancel);
        false
    }

    fn show_form(&mut self, app: &mut MailApp, ui: &mut Ui, enter: bool) {
        let t = crate::theme::Tokens::get(ui.ctx());
        let Some(form) = self.form.as_mut() else { return };
        let name_label = ui.label(tl!("Name"));
        let name =
            crate::text_menu::field(ui.add(egui::TextEdit::singleline(&mut form.name).desired_width(f32::INFINITY))).labelled_by(name_label.id);
        if std::mem::take(&mut form.fresh) {
            name.request_focus();
        }
        ui.add_space(6.0);
        let members_label = ui.label(tl!("Members")).id;
        let mut gone = None;
        egui::ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show_rows(ui, 24.0, form.members.len().max(1), |ui, rows| {
            for (i, m) in form.members.iter().enumerate().skip(rows.start).take(rows.len()) {
                let who = app.session.mailbox.member_address(m);
                let (name, email) = (shown(&who.name), shown(&who.email));
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        let remove = crate::i18n::fmt(tl!("Remove {name}"), &[("name", if name.is_empty() { &email } else { &name })]);
                        let cross = ui.add(egui::Button::new("×").frame(false).min_size(egui::vec2(24.0, 24.0))).on_hover_text(&remove);
                        cross.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &remove));
                        if cross.clicked() {
                            gone = Some(i);
                        }
                        if !name.is_empty() && name != email {
                            ui.label(name);
                        }
                        ui.add(egui::Label::new(RichText::new(email).color(t.text_dim)).truncate());
                    });
                });
            }
            if form.members.is_empty() {
                ui.label(RichText::new(tl!("Nobody yet")).color(t.text_dim));
            }
        });
        if let Some(i) = gone.filter(|i| *i < form.members.len()) {
            form.members.remove(i);
        }
        let id = egui::Id::unique("contact_group_add");
        let edit =
            egui::TextEdit::singleline(&mut form.adding).id(id).desired_width(f32::INFINITY).hint_text(tl!("Names or addresses, separated by ;"));
        let line = crate::compose::recipient_line(ui, &app.session, id, edit, true);
        let taken = line.accepted.is_some();
        let line = line.text_edit.response.response.labelled_by(members_label);
        // (Enter on a member's × only takes that one out.)
        let enter = enter && gone.is_none();
        // A person chosen from the list is a member at once; Enter adds what was typed, and with
        // nothing typed saves.
        let typed = !form.adding.trim().is_empty();
        if enter && typed {
            // (For the next one: Enter takes the keyboard out of a line.)
            line.request_focus();
        }
        let mut unread = (taken || (enter && typed)) && !form.add(&app.session);
        if !self.error.is_empty() {
            ui.label(RichText::new(self.error.as_str()).color(t.red));
        }
        let (ok, cancel) = buttons(ui, tl!("Save"), !form.name.trim().is_empty());
        if cancel {
            (self.form, self.error) = (None, String::new());
            return;
        }
        let save = ok || (enter && !typed && !taken && !form.name.trim().is_empty());
        if save {
            unread = !form.add(&app.session);
        }
        if unread {
            self.error = tl!("That is no whole address. Choose a contact, or type one like name@example.org.").to_string();
        } else if taken || enter || save {
            self.error.clear();
        }
        if !save || unread {
            return;
        }
        let command = if form.id.is_some() { "people.editGroup" } else { "people.newGroup" };
        match app.execute(command, form.params(&app.session.mailbox)) {
            Ok(said) => {
                self.chosen = said["id"].as_u64();
                self.form = None;
            }
            Err(e) => self.error = app.refusal_said(&e),
        }
    }
}

#[cfg(test)]
#[path = "contact_groups_tests.rs"]
mod contact_groups_tests;
