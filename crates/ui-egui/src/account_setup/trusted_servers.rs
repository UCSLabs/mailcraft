// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Account Settings › other servers that receive the mail (#2198): the names of those whose
//! verdict on a sender is believed, a mail filter's say, typed into one field. Saved by
//! `account.setTrustedServers`, which checks them.

use egui::{RichText, TextEdit, Ui};
use mailcraft_model::{Account, Id, MAX_TRUSTED_SERVERS, TrustedServerProblem, clean_trusted_servers};
use serde_json::{Value, json};

use super::{FIELD_MARGIN, caption, field_id};
use crate::forms::kit::{Pass, shown};
use crate::i18n::fmt;

/// Most characters of the field: the longest names, as many as are kept, with what separates them.
const LIMIT: usize = MAX_TRUSTED_SERVERS * 256;

/// The names as they were, and as the field has them now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TrustedServers {
    pub(crate) text: String,
    was: String,
    /// The incoming host the account had when the page opened: the names are trusted only for mail
    /// that passed this server, so `account.edit` clears them if it changes (#2198).
    was_host: Option<String>,
}

/// The names in the field, which commas, semicolons or spaces separate.
fn names(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|name| !name.is_empty()).map(str::to_string).collect()
}

/// A host as `account.edit` compares it when it decides whether the route changed: trimmed, without
/// a trailing dot, lower case. `None` for an empty one.
fn host_key(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

impl TrustedServers {
    /// For an account that takes them; `None` for any other.
    pub(crate) fn of(a: &Account) -> Option<TrustedServers> {
        if !a.takes_trusted_servers() {
            return None;
        }
        let text = a.trusted_servers.join(", ");
        let was_host = a.incoming.as_ref().and_then(|server| host_key(&server.host));
        Some(TrustedServers { was: text.clone(), text, was_host })
    }

    /// `account.setTrustedServers` for account `id`, when the page changed them.
    pub(crate) fn command(&self, id: Id) -> Option<(&'static str, Value)> {
        self.changed().then(|| ("account.setTrustedServers", json!({"id": id, "servers": self.cleaned()})))
    }

    /// The names as they are kept; as typed while they can't be.
    fn cleaned(&self) -> Vec<String> {
        let typed = names(&self.text);
        clean_trusted_servers(&typed).unwrap_or(typed)
    }

    /// Why `account.setTrustedServers` would refuse the page's names for `proposed`, the account
    /// as Save is about to leave it.
    pub(crate) fn unfit(&self, proposed: &Account) -> Option<String> {
        (self.changed() && !self.cleaned().is_empty() && !proposed.takes_trusted_servers())
            .then(|| tl!("only an IMAP account whose incoming server isn't at Microsoft names servers").to_string())
    }

    /// Whether the page changed them since they were opened or last saved.
    pub(crate) fn changed(&self) -> bool {
        names(&self.text) != names(&self.was)
    }

    /// Whether Save would drop the names the field still has because the incoming host changed to
    /// another one: `account.edit` clears them, and the UI resends the list only when the field
    /// itself changed, so a host-only edit would silently remove them. `proposed_host` is the host
    /// the incoming-server field now holds. Matches `account.edit`'s own host comparison (#2198).
    pub(crate) fn will_clear(&self, proposed_host: Option<&str>) -> bool {
        // Only while the list itself is unchanged: if the owner retyped it, Save stores the new list
        // after the host-change clear (`account.edit` runs first), so nothing is net removed and the
        // warning would be false.
        let proposed = proposed_host.and_then(host_key);
        !self.changed() && !names(&self.text).is_empty() && proposed != self.was_host
    }

    /// Why Save must not store the names: another caller moved the account's incoming host while the
    /// page was open, so the host the account will end up with differs from the one the page shows,
    /// and a list the owner chose for the shown server would land on a different route. `shown` is the
    /// host the page displays; `after` is the host the account will have once Save runs (the page's
    /// host when Save sends it, otherwise the live one). Only while a non-empty list would be sent:
    /// clearing withdraws trust and is safe on any route. Matches `account.edit`'s host comparison
    /// (#2198).
    pub(crate) fn host_moved(&self, shown: Option<&str>, after: Option<&str>) -> bool {
        self.changed() && !self.cleaned().is_empty() && after.and_then(host_key) != shown.and_then(host_key)
    }

    /// Why `account.setTrustedServers` would refuse what the page has, checked before Save
    /// changes anything else.
    pub(crate) fn problem(&self) -> Option<String> {
        if !self.changed() {
            return None;
        }
        match clean_trusted_servers(&names(&self.text)) {
            Ok(_) => None,
            Err(TrustedServerProblem::NotAName(name)) => Some(fmt(tl!("\"{name}\" isn't a server's name"), &[("name", &shown(&name, 80))])),
            Err(TrustedServerProblem::TooMany) => {
                Some(fmt(tl!("an account names {max} servers at most"), &[("max", &MAX_TRUSTED_SERVERS.to_string())]))
            }
        }
    }

    /// Saved: what the field has is what the account has.
    pub(crate) fn saved(&mut self) {
        self.was = self.text.clone();
    }

    pub(crate) fn show(&mut self, ui: &mut Ui, pass: &mut Pass, proposed_host: Option<&str>) {
        let t = &pass.t;
        caption(ui, tl!("Other servers that receive your mail"), t);
        ui.label(
            RichText::new(tl!(
                "If another server, such as a mail filter, receives your mail before yours does, enter the name its Authentication-Results header starts with. What it says of a sender is then believed when its header is the topmost one, so add only a server that all your mail passes through."
            ))
            .color(t.text_dim),
        );
        ui.label(RichText::new(tl!("This works only if that server also adds a Received header under the same name. Don't enter a name your own mail server uses. Mail already on this computer may stay unconfirmed until it is downloaded again. If new mail stays unconfirmed too, remove the name.")).color(t.text_dim));
        let field = TextEdit::singleline(&mut self.text)
            .id(field_id(("account", "trustedServers")))
            .desired_width(ui.available_width())
            .margin(FIELD_MARGIN)
            .char_limit(LIMIT)
            .hint_text(tl!("Server names, separated by commas"));
        pass.field(&crate::text_menu::field(ui.add(field)));
        if self.will_clear(proposed_host) {
            ui.label(
                RichText::new(tl!(
                    "Because your incoming server changed, saving will remove these names: they are trusted only for the server your mail already passed through. If your mail still passes another server first, add the names again after you have set the new incoming server."
                ))
                .color(pass.t.orange),
            );
        }
    }
}
