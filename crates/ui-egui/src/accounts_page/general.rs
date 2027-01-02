// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Accounts › General (#798): what of an account is kept in step with its server, then its
//! settings that take effect as soon as they are changed, each group in a card of its own: the
//! account's names, Always Cc, colour and time zone; its default signatures; alerts and deleting; the shared
//! mailboxes opened through it; the mail kept on this computer; Gmail's categories; and, folded
//! away, how it signs its mail. Each change runs the command File › Info or Account Settings ran
//! for it; a name is the account's once its field is left, or Enter is pressed.

use egui::{Align, RichText, Sense, Stroke, Ui, vec2};
use mailcraft_model::{Account, AccountKind, Id, OAuthProvider};
use serde_json::json;

use super::kept::{self, Act, Line, State, What};
use super::{Going, Tab, go, title};
use crate::MailApp;
use crate::server_sync::Overall;
use crate::theme::{Tokens, regular, semibold};

/// The most characters a name typed here keeps.
const NAME_MAX: usize = 200;
/// The widest a row's control is.
const CONTROL_W: f32 = 280.0;
/// Below this width, a row's control goes under its label, and a line of Local / Server under its
/// name.
const WIDE: f32 = 500.0;

/// What General shows of `account`, read before anything on it is drawn.
struct Facts {
    lines: Vec<Line>,
    /// Where Sync with Outlook stands, and what File › Info's line said of it: its tip.
    sync: Option<(Overall, String, bool)>,
    has_server: bool,
    shared: bool,
    opens_shared: bool,
    /// Whether it keeps a window of its mail here (an IMAP account too, #653), and whether it
    /// also downloads messages in full in the background (not an IMAP account).
    keeps_window: bool,
    limits_offline: bool,
    signs: bool,
    signatures: bool,
    /// Whether its settings can be changed here: not those of an account a newer MailCraft added.
    changes: bool,
}

impl Facts {
    fn of(app: &MailApp, account: &Account) -> Option<Facts> {
        let row = app.session.mailbox.account_row(account.id)?;
        let sync = app
            .sync_state(account.id)
            .zip(app.sync_line(account.id))
            .map(|((state, _, again), (line, details, _))| (state, format!("{line}\n{details}"), again));
        Some(Facts {
            lines: kept::lines(app, &row),
            sync,
            has_server: row.has_server(),
            shared: row.is_shared(),
            opens_shared: row.can_open_shared_mailbox(),
            keeps_window: account.kind.keeps_offline_window() && !row.is_shared() && !row.is_archive(),
            limits_offline: account.kind.has_offline_window() && row.can_limit_offline_mail(),
            signs: mailcraft_engine::cmd::signing::can_sign(account),
            signatures: row.can_have_signatures(),
            changes: row.can_change_settings(),
        })
    }
}

/// The General tab of `account`, whose tabs are `tabs`.
pub(super) fn show(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account, tabs: &[Tab]) {
    let Some(facts) = Facts::of(app, account) else { return };
    if !facts.changes {
        newer_card(ui, t);
        return;
    }
    kept_in_step(app, ui, t, account, &facts, tabs);
    account_card(app, ui, t, account, &facts);
    // (Only for an account whose server lets it send from other addresses.)
    super::connection::aliases_card(app, ui, t, account);
    if facts.signatures {
        signatures_card(app, ui, t, account);
    }
    if !facts.shared {
        alerts_card(app, ui, t, account, &facts);
    }
    shared_card(app, ui, t, account, &facts);
    if facts.keeps_window {
        offline_card(app, ui, t, account, facts.limits_offline);
    }
    if account.is_gmail() {
        card(ui, t, tl!("Gmail"), "", |ui| {
            let mut on = account.shows_gmail_categories();
            let tip = tl!("Primary, Social, Promotions, Updates and Forums, as Gmail sorts your Inbox. Your mail stays in the Inbox.");
            row(ui, t, tl!("Show Gmail's categories under the Inbox"), tip, |ui, _| {
                if switch(ui, &mut on, tl!("Show Gmail's categories under the Inbox")).changed() {
                    edit(app, account.id, json!({"showGmailCategories": on}));
                }
            });
        });
    }
    // (Of an IMAP account, as Account Settings has it, #3355.)
    if account.kind == AccountKind::Imap && account.incoming.is_some() {
        card(ui, t, tl!("Categories"), "", |ui| {
            let mut keep = account.categories_on_server() == Some(true);
            let label = tl!("Keep categories on the mail server");
            let about = tl!("They then show on your other computers, and to anyone else who opens this mailbox.");
            row(ui, t, label, about, |ui, _| {
                // (The owner's click only: never input the control channel injected.)
                if switch(ui, &mut keep, label).changed()
                    && crate::mailbox_encryption::by_owner(app)
                    && let Err(e) = app.answer_categories(account.id, keep)
                {
                    app.status(e);
                }
            });
        });
    }
    if facts.signs {
        advanced(app, ui, t, account);
    }
}

/// Run `account.edit` on `id` with `fields`; what goes wrong is said in the status bar.
fn edit(app: &mut MailApp, id: Id, fields: serde_json::Value) {
    let mut params = fields;
    params["id"] = json!(id);
    if let Err(e) = app.run("account.edit", params) {
        app.status(e);
    }
}

// ---- Local / Server ----

/// What of the account is the same as on its server, and what stays only on this computer: a line
/// for each kind of thing it has, with where Sync with Outlook stands over them while it isn't on.
fn kept_in_step(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account, facts: &Facts, tabs: &[Tab]) {
    let id = account.id;
    if facts.lines.is_empty() {
        card(ui, t, tl!("Local / Server"), "", |ui| {
            chip(ui, t, State::OnlyHere, State::OnlyHere.label());
            ui.add(
                egui::Label::new(
                    RichText::new(tl!(
                        "Mail, calendar, contacts, tasks, rules and categories are kept only on this computer. To keep mail on a server, add an account."
                    ))
                    .font(regular(12.5))
                    .color(t.text_dim),
                )
                .wrap(),
            );
        });
        return;
    }
    card(ui, t, tl!("Local / Server"), "", |ui| {
        // The sign-in that sending, the calendar and the contacts through Microsoft wait for.
        crate::backstage::account_consent(app, ui, account);
        if let Some((state, tip, again)) = facts.sync.as_ref().filter(|(state, ..)| *state != Overall::On) {
            sync_with_outlook(app, ui, t, id, *state, tip, *again);
        }
        // The names and the marks each in a column as wide as the widest of them.
        let width = |text: &str, font: egui::FontId| ui.painter().layout_no_wrap(text.to_string(), font, t.text).size().x;
        let what_w = facts.lines.iter().map(|line| width(line.what.label(), semibold(13.0))).fold(0.0, f32::max) + 14.0;
        let chip_w = facts.lines.iter().map(|line| width(&line.mark, semibold(11.5)) + 14.0).fold(0.0, f32::max) + 16.0;
        for line in &facts.lines {
            divider(ui, t);
            kept_line(app, ui, t, id, line, tabs, (what_w, chip_w));
        }
        // How much of its room on the server is left, where the server says it (#2089).
        if let Some(quota) = account.quota.filter(|quota| quota.limit > 0) {
            divider(ui, t);
            room_left(app, ui, t, id, quota);
        }
    });
}

/// How much of the account's room on its server is left, in words beside a bar; orange once it is
/// nearly full.
fn room_left(app: &mut MailApp, ui: &mut Ui, t: &Tokens, id: Id, quota: mailcraft_model::Quota) {
    let size = |bytes| mailcraft_model::size_label_in(crate::i18n::current(), bytes);
    let left = crate::i18n::fmt(
        tl!("{free} free of {limit} on the server"),
        &[("free", &size(quota.limit.saturating_sub(quota.used))), ("limit", &size(quota.limit))],
    );
    let share = (quota.used as f64 / quota.limit as f64).clamp(0.0, 1.0) as f32;
    let full = quota.nearly_full();
    let row = crate::rtl::line(ui, |ui| {
        // (Drawn here: a `ProgressBar`'s empty part can't be told from the page.)
        let (bar, _) = ui.allocate_exact_size(vec2(140.0, 6.0), Sense::hover());
        let mut taken = bar;
        if crate::rtl::is_rtl() {
            taken.min.x = bar.max.x - bar.width() * share;
        } else {
            taken.max.x = bar.min.x + bar.width() * share;
        }
        ui.painter().rect_filled(bar, 3.0, t.border);
        ui.painter().rect_filled(taken, 3.0, if full { t.orange } else { t.accent });
        ui.label(RichText::new(left).font(regular(12.0)).color(if full { t.orange } else { t.text_dim }));
    });
    app.hit.add("accountQuota", id, row.response.rect);
}

/// Where Sync with Outlook stands while it isn't on, with the way to ask for it again.
fn sync_with_outlook(app: &mut MailApp, ui: &mut Ui, t: &Tokens, id: Id, state: Overall, tip: &str, again: bool) {
    let (word, mark, text) = match state {
        Overall::Asking => (tl!("Asking…"), State::NotShown, tl!("Answer on Microsoft's page in your browser. Nothing changes until you do.")),
        Overall::PartlyOn => (tl!("Partly on"), State::Attention, tl!("Some of what is listed below waits for your permission: its line says so.")),
        Overall::Off | Overall::On => (
            tl!("Off"),
            State::Attention,
            tl!(
                "Your sign-in doesn't cover everything below yet: what waits for it stays on this computer or is only read, as its line says. Microsoft asks for your permission once."
            ),
        ),
    };
    row(ui, t, tl!("Sync with Outlook"), text, |ui, _| {
        if again {
            let tip = app.sync_tip(id);
            let link = ui.link(tl!("Allow…")).on_hover_text(tip);
            app.hit.add("accountsSyncAgain", id, link.rect);
            if link.clicked() {
                app.ask_sync_again(id);
            }
        }
        chip(ui, t, mark, word).on_hover_text(tip);
    });
}

/// One line of Local / Server: what, where it stands, a few words more, and what can be done about
/// it.
fn kept_line(app: &mut MailApp, ui: &mut Ui, t: &Tokens, id: Id, line: &Line, tabs: &[Tab], (what_w, chip_w): (f32, f32)) {
    let wide = ui.available_width() >= WIDE;
    let act = line.act.filter(|act| *act != Act::AutomaticReplies || tabs.contains(&Tab::AutomaticReplies));
    let mut clicked = false;
    let icon = match line.what {
        What::Mail => "mail",
        What::Calendar => "calendar",
        What::Contacts => "people",
        What::Tasks => "tasks",
        What::Rules => "rules",
        What::Categories => "categories",
        What::Favorites => "star",
        What::AutomaticReplies => "reply",
        What::JunkMail => "junk",
    };
    crate::rtl::line(ui, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(18.0, 20.0), Sense::hover());
        crate::icons::paint(ui.painter(), egui::Rect::from_center_size(r.center(), vec2(15.0, 15.0)), icon, t.icon, t.icon);
        if !wide {
            ui.add(egui::Label::new(RichText::new(line.what.label()).font(semibold(13.0)).color(t.text)).wrap());
            return;
        }
        ui.allocate_ui_with_layout(vec2(what_w, 20.0), crate::rtl::leading_layout(Align::Center), |ui| {
            ui.set_min_width(what_w);
            ui.label(RichText::new(line.what.label()).font(semibold(13.0)).color(t.text));
        });
        ui.allocate_ui_with_layout(vec2(chip_w, 20.0), crate::rtl::leading_layout(Align::Center), |ui| {
            ui.set_min_width(chip_w);
            chip(ui, t, line.state, &line.mark);
        });
        ui.with_layout(crate::rtl::trailing_layout(Align::Center), |ui| {
            if let Some(act) = act {
                clicked = kept_link(app, ui, id, line.what, act);
            }
            if !line.detail.is_empty() {
                ui.with_layout(crate::rtl::leading_layout(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&line.detail).font(regular(12.0)).color(t.text_dim)).wrap());
                });
            }
        });
    });
    // Narrow, as the mock has it: the mark, a few words more and the button each on a line of its
    // own under the name, so that nothing runs past the card's edge.
    if !wide {
        const UNDER: f32 = 26.0;
        crate::rtl::line(ui, |ui| {
            ui.add_space(UNDER);
            chip(ui, t, line.state, &line.mark);
        });
        if !line.detail.is_empty() {
            crate::rtl::line(ui, |ui| {
                ui.add_space(UNDER);
                ui.add(egui::Label::new(RichText::new(&line.detail).font(regular(12.0)).color(t.text_dim)).wrap());
            });
        }
        if let Some(act) = act {
            crate::rtl::line(ui, |ui| {
                ui.add_space(UNDER);
                clicked = kept_link(app, ui, id, line.what, act);
            });
        }
    }
    if clicked && let Some(act) = act {
        run(app, id, act);
    }
}

/// A line's button, named for screen readers by what it does, not only "Open"; `true` when
/// clicked.
fn kept_link(app: &mut MailApp, ui: &mut Ui, id: Id, what: What, act: Act) -> bool {
    let name = act_name(act);
    let link = ui.link(act_label(act)).on_hover_text(name);
    link.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, name));
    let hit = if act == Act::AllowFavorites { ("favoritesConnect", id) } else { ("accountsKept", what_code(what)) };
    app.hit.add(hit.0, hit.1, link.rect);
    link.clicked()
}

/// What a line's button says.
fn act_label(act: Act) -> &'static str {
    match act {
        Act::KeepLess => tl!("Change…"),
        Act::Options => tl!("Options…"),
        Act::TryAgain => tl!("Try again"),
        Act::SendToToDo => tl!("Send to To Do…"),
        Act::Rules | Act::JunkOptions => tl!("Open…"),
        Act::Categories | Act::AutomaticReplies => tl!("Open"),
        Act::AllowFavorites => tl!("Allow…"),
        Act::Connection => tl!("Review…"),
        Act::DavPassword => tl!("Enter Password…"),
    }
}

/// What a line's button does, in a few words: its tip, and its name for screen readers.
fn act_name(act: Act) -> &'static str {
    match act {
        Act::KeepLess => tl!("Keep less mail on this computer"),
        Act::Options => tl!("How many messages of each folder are downloaded, in File › Options"),
        Act::TryAgain => tl!(
            "Ask for these messages again at the next Send / Receive. The mail on the server is untouched, and nothing is lost if they fail again."
        ),
        Act::SendToToDo => tl!("Choose whether these tasks are sent to a Microsoft account's To Do. Nothing is sent unless you say so."),
        Act::Rules => tl!("Manage Rules"),
        Act::Categories => tl!("Categories"),
        Act::AllowFavorites => tl!("Connect Outlook's Favorites"),
        Act::AutomaticReplies => tl!("Automatic Replies"),
        Act::JunkOptions => tl!("Junk E-mail Options"),
        Act::Connection => tl!("The server's certificate, on the Connection tab"),
        Act::DavPassword => tl!("Give the password of this account's calendars and contacts. Nothing is sent until the server asks for it."),
    }
}

/// The number a line's button goes by for agents (`accountsKept` in the hit map).
fn what_code(what: What) -> u64 {
    what as u64
}

/// What a line's button does.
fn run(app: &mut MailApp, id: Id, act: Act) {
    let done = match act {
        Act::KeepLess => {
            app.accounts_page.to_offline = true;
            Ok(())
        }
        Act::Options => {
            go(app, Going::Page(Some("options".into())));
            Ok(())
        }
        Act::TryAgain => {
            app.retry_left_out(id);
            Ok(())
        }
        Act::SendToToDo => {
            app.ui.backstage = false;
            app.offer_local_tasks();
            Ok(())
        }
        Act::Rules => app.run("ui.dialog", json!({"name": "rules", "account": id})).map(|_| ()),
        Act::Categories => {
            go(app, Going::Account(id, Tab::Categories));
            Ok(())
        }
        Act::AutomaticReplies => {
            go(app, Going::Account(id, Tab::AutomaticReplies));
            Ok(())
        }
        Act::AllowFavorites => app.run("ui.connectFavorites", json!({"account": id})).map(|_| ()),
        Act::DavPassword => app.run("ui.dialog", json!({"name": "davPassword", "id": id})).map(|_| ()),
        Act::JunkOptions => app.run("ui.dialog", json!({"name": "junkOptions", "account": id})).map(|_| ()),
        Act::Connection => {
            go(app, Going::Account(id, Tab::Connection));
            Ok(())
        }
    };
    if let Err(e) = done {
        app.status(e);
    }
}

/// The colours an account can have, side by side: none, each of the palette, and the account's
/// own when it has one that isn't there. What was picked, `Some(None)` for none; `None` when
/// nothing was.
fn swatches(ui: &mut Ui, t: &Tokens, now: Option<mailcraft_model::Rgb>, label: egui::Id) -> Option<Option<mailcraft_model::Rgb>> {
    let mut choices: Vec<Option<mailcraft_model::Rgb>> = vec![None];
    choices.extend(now.filter(|c| !mailcraft_model::PALETTE.contains(c)).map(Some));
    choices.extend(mailcraft_model::PALETTE.iter().copied().map(Some));
    let mut picked = None;
    // Left to right, wrapped, in the width of the row's control.
    let w = ui.available_width().min(CONTROL_W);
    ui.allocate_ui_with_layout(vec2(w, 24.0), crate::rtl::leading_layout(Align::Center).with_main_wrap(true), |ui| {
        ui.set_max_width(w);
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for choice in choices {
            let on = choice == now;
            let (r, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
            let dot = r.center();
            if on {
                ui.painter().circle_stroke(dot, 11.5, Stroke::new(2.0, t.text));
            }
            match choice {
                Some(c) => {
                    ui.painter().circle_filled(dot, 8.5, crate::theme::c32(c));
                }
                None => {
                    let edge = Stroke::new(1.0, t.border_strong);
                    ui.painter().circle_stroke(dot, 8.0, edge);
                    ui.painter().line_segment([dot + vec2(-5.5, 5.5), dot + vec2(5.5, -5.5)], edge);
                }
            }
            if resp.hovered() {
                ui.painter().circle_stroke(dot, 10.5, Stroke::new(1.0, t.text_dim));
            }
            let name = match choice {
                Some(c) => crate::i18n::fmt(tl!("Colour {hex}"), &[("hex", &c.hex())]),
                None => tl!("No colour").to_string(),
            };
            let resp = resp.labelled_by(label).on_hover_text(&name);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &name));
            if resp.clicked() && !on {
                picked = Some(choice);
            }
        }
    });
    picked
}

/// A band across the page that says what stands in the way, before anything else, with its
/// button: orange with a warning sign where something waits for the owner (`warn`), else in the
/// accent's soft colour with an information sign. `lead` is said first, in bold; it may be empty.
pub(super) fn banner(ui: &mut Ui, t: &Tokens, warn: bool, lead: &str, text: &str, add: impl FnOnce(&mut Ui)) {
    let (fill, edge, icon, ink) = if warn {
        (t.orange.gamma_multiply(0.10), t.orange.gamma_multiply(0.45), "warning", t.orange)
    } else {
        (t.accent_soft, t.border, "info", t.accent_text)
    };
    egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, edge)).corner_radius(8).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        crate::rtl::line(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
            crate::icons::paint(ui.painter(), egui::Rect::from_center_size(r.center(), vec2(15.0, 15.0)), icon, ink, ink);
            crate::rtl::line_wrapped(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if !lead.is_empty() {
                    ui.label(RichText::new(lead).font(semibold(13.0)).color(t.text));
                }
                ui.label(RichText::new(text).font(regular(13.0)).color(t.text));
                ui.add_space(6.0);
                add(ui);
            });
        });
    });
    ui.add_space(6.0);
}

/// Where something stands, as a small mark: green where it is the same as on the server, orange
/// where it needs the owner, grey otherwise.
fn chip(ui: &mut Ui, t: &Tokens, state: State, text: &str) -> egui::Response {
    let ink = match state {
        State::WithServer => t.green,
        State::ReadOnly => t.blue,
        State::Attention => t.orange,
        State::OnlyHere | State::NotShown | State::NotAvailable => t.text_dim,
    };
    let galley = ui.painter().layout_no_wrap(text.to_string(), semibold(11.5), ink);
    let (r, resp) = ui.allocate_exact_size(galley.size() + vec2(14.0, 6.0), Sense::hover());
    ui.painter().rect(r, 9.0, ink.gamma_multiply(0.12), Stroke::new(1.0, ink.gamma_multiply(0.35)), egui::StrokeKind::Inside);
    ui.painter().galley(r.min + vec2(7.0, 3.0), galley, ink);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    resp
}

// ---- the settings ----

/// The account: what the folder pane calls it, the name people see, its colour, and the time zone
/// its mail's times are shown in.
fn account_card(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account, facts: &Facts) {
    let id = account.id;
    card(ui, t, tl!("Account"), "", |ui| {
        let about = if facts.shared {
            tl!("Shown in the folder pane. Empty shows the address. Kept on this computer only.")
        } else if account.email.trim().is_empty() {
            tl!("Shown in the folder pane.")
        } else {
            tl!("Shown in the folder pane. Empty shows the address.")
        };
        let hint = if account.email.trim().is_empty() { title_of(app, id) } else { account.email.clone() };
        row(ui, t, tl!("Account name"), about, |ui, label| text_setting(app, ui, id, "name", &account.name, &hint, label));
        refused_text(app, ui, id, "name");
        if facts.has_server && !facts.shared {
            divider(ui, t);
            row(ui, t, tl!("Your name"), tl!("What the people you write to see."), |ui, label| {
                text_setting(app, ui, id, "displayName", &account.display_name, "", label);
            });
            refused_text(app, ui, id, "displayName");
        }
        // Who is put on the Cc line of what is written from it (#1996), a shared mailbox too.
        if !account.email.trim().is_empty() {
            divider(ui, t);
            let about = tl!("Put on the Cc line of each new message, reply and forward from this account. You can take them out before sending.");
            row(ui, t, tl!("Always Cc"), about, |ui, label| {
                let now = mailcraft_model::format_list(&account.always_cc);
                text_setting(app, ui, id, "alwaysCc", &now, tl!("(none)"), label);
            });
            refused_text(app, ui, id, "alwaysCc");
        }
        divider(ui, t);
        row(
            ui,
            t,
            tl!("Colour"),
            tl!("Beside the account's name, and on its mail where mail of several accounts is listed together."),
            |ui, label| {
                if let Some(picked) = swatches(ui, t, account.color, label) {
                    edit(app, id, json!({"color": picked.map(mailcraft_model::Rgb::hex)}));
                }
            },
        );
        divider(ui, t);
        zone_row(app, ui, t, account);
    });
}

/// The time zone the times of the account's mail are shown in (#1903), as Account Settings had it:
/// ticked, the one picked under it; unticked, the one in File › Options.
fn zone_row(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account) {
    let id = account.id;
    let about = tl!("For the times of this account's mail in the list and the reading pane. Without one, they follow File › Options.");
    let mut own = !account.time_zone.is_empty();
    row(ui, t, tl!("Time zone"), about, |ui, _| {
        let resp = ui.checkbox(&mut own, tl!("A time zone of its own"));
        app.hit.add("accountsZoneOwn", id, resp.rect);
        if resp.changed() {
            // (Ticked, it starts from the zone its mail is shown in now.)
            let zone = own.then(|| Some(app.session.zone().id()).filter(|zone| !zone.is_empty()).unwrap_or_else(|| "UTC".into()));
            edit(app, id, json!({"timeZone": zone}));
        }
    });
    let Some(current) = mailcraft_time::Zone::named(&account.time_zone).filter(|_| own) else { return };
    let (w, typed) = (ui.available_width(), super::key(app, ("accounts_zone_query", id)));
    let mut query = ui.data(|d| d.get_temp::<String>(typed)).unwrap_or_default();
    let side = if w < WIDE { crate::rtl::leading_layout(Align::Center) } else { crate::rtl::trailing_layout(Align::Center) };
    let picked = ui
        .allocate_ui_with_layout(vec2(w, 28.0), side, |ui| {
            crate::zones::picker(ui, super::key(app, ("accounts_zone", id)), &app.session, current, &mut query, CONTROL_W.min(w) - 16.0)
        })
        .inner;
    ui.data_mut(|d| d.insert_temp(typed, query));
    if let Some(zone) = picked {
        edit(app, id, json!({"timeZone": zone.id()}));
    }
}

/// What the page calls the account `id`.
fn title_of(app: &MailApp, id: Id) -> String {
    app.session.mailbox.account_row(id).map(|row| title(&row)).unwrap_or_default()
}

/// A name of the account `id` as a field: `key` of `account.edit`, `now` what it is. What is typed
/// is the account's once the field is left, or Enter is pressed; Escape puts back what it was. What
/// the command refuses (an address that isn't one) stays in the field, with why under it.
fn text_setting(app: &mut MailApp, ui: &mut Ui, id: Id, key: &'static str, now: &str, hint: &str, label: egui::Id) {
    let field = super::key(app, ("accounts_text", id, key));
    let refused_key = refused_key(app, id, key);
    let refused = ui.data(|d| d.get_temp::<(String, String)>(refused_key));
    let mut text = super::typed(ui, field, refused.as_ref().map_or(now, |(text, _)| text));
    let most = if key == "alwaysCc" { crate::account_setup::ALWAYS_CC } else { NAME_MAX };
    // (Escape stays with the field, as in a category's name: egui would let go of it first.)
    let keys = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: false, escape: true };
    let edit_box =
        egui::TextEdit::singleline(&mut text).id(field).hint_text(hint).desired_width(CONTROL_W - 16.0).char_limit(most).event_filter(keys);
    let resp = crate::text_menu::field(ui.add(edit_box)).labelled_by(label);
    let hit = match key {
        "name" => "accountsName",
        "alwaysCc" => "accountsAlwaysCc",
        _ => "accountsYourName",
    };
    app.hit.add(hit, id, resp.rect);
    // Escape in the field gives up what was typed there, and is the field's: File stays open.
    if crate::keys::take_escape_in(ui.ctx(), ui.layer_id(), field) {
        ui.memory_mut(|m| m.surrender_focus(field));
        super::forget_typed(ui, field);
        ui.data_mut(|d| d.remove::<(String, String)>(refused_key));
        return;
    }
    if resp.has_focus() {
        super::keep_typed(ui, field, &text, now);
    }
    if resp.lost_focus() {
        super::forget_typed(ui, field);
        ui.data_mut(|d| d.remove::<(String, String)>(refused_key));
        if text.trim() != now.trim()
            && let Err(e) = app.run("account.edit", json!({"id": id, key: text.trim()}))
        {
            // (Nothing was changed: no closing with what was typed refused. It is said under the
            // field, so not in a box too.)
            app.accounts_page.closing = false;
            app.refused = None;
            ui.data_mut(|d| d.insert_temp(refused_key, (text, e)));
        }
    }
}

/// Where what was typed for `key` and refused is kept, with why ([`text_setting`]).
fn refused_key(app: &MailApp, id: Id, key: &'static str) -> egui::Id {
    super::key(app, ("accounts_text_refused", id, key))
}

/// Why what is typed for `key` was refused, under its row.
fn refused_text(app: &MailApp, ui: &mut Ui, id: Id, key: &'static str) {
    if let Some((_, why)) = ui.data(|d| d.get_temp::<(String, String)>(refused_key(app, id, key))) {
        crate::forms::kit::error(ui, &why);
    }
}

/// The signatures the account adds, chosen from those written on File › Signatures.
fn signatures_card(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account) {
    let id = account.id;
    let mut edit_them = false;
    card_with(
        ui,
        t,
        tl!("Signatures"),
        tl!("Written on File › Signatures and kept only on this computer. Choose which this account adds."),
        |ui| edit_them = ui.link(tl!("Edit Signatures…")).clicked(),
        |ui| {
            let names: Vec<String> = app.session.mailbox.signatures.iter().map(|s| s.name.clone()).collect();
            let (new, reply) = (account.signature.clone(), account.reply_signature().to_string());
            row(ui, t, tl!("New messages"), "", |ui, label| {
                crate::signatures::default_choice(app, ui, id, "new", &new, &names, CONTROL_W - 16.0).labelled_by(label);
            });
            divider(ui, t);
            row(ui, t, tl!("Replies and forwards"), "", |ui, label| {
                crate::signatures::default_choice(app, ui, id, "reply", &reply, &names, CONTROL_W - 16.0).labelled_by(label);
            });
        },
    );
    if edit_them {
        go(app, Going::Page(Some("signatures".into())));
    }
}

/// Desktop alerts for its new mail, asking before a conversation is deleted, and, for an account
/// that signs in with Microsoft, asking to keep it in step with Outlook (#1129).
fn alerts_card(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account, facts: &Facts) {
    let id = account.id;
    let heading = if facts.has_server { tl!("Alerts and deleting") } else { tl!("Deleting") };
    card(ui, t, heading, "", |ui| {
        if facts.has_server {
            let mut on = !account.mute_desktop_mail;
            row(ui, t, tl!("Desktop alert for new mail"), tl!("Also the alerts your rules ask for."), |ui, _| {
                if switch(ui, &mut on, tl!("Desktop alert for new mail")).changed() {
                    edit(app, id, json!({"desktopMailAlerts": on}));
                }
            });
            if account.is_gmail() && on {
                divider(ui, t);
                let mut primary = account.alert_primary_only;
                row(ui, t, tl!("Only for mail in Primary"), tl!("Social, Promotions, Updates and Forums arrive quietly."), |ui, _| {
                    if switch(ui, &mut primary, tl!("Only for mail in Primary")).changed() {
                        edit(app, id, json!({"alertPrimaryOnly": primary}));
                    }
                });
            }
            divider(ui, t);
        }
        let mut ask = app.session.mailbox.asks_before_deleting_conversation(id);
        row(ui, t, tl!("Ask before deleting a conversation"), tl!("When Delete on a conversation would take more than one message."), |ui, _| {
            if switch(ui, &mut ask, tl!("Ask before deleting a conversation")).changed() {
                edit(app, id, json!({"askBeforeDeletingConversation": ask}));
            }
        });
        // (Of an account that signs in with Microsoft, as Account Settings had it.)
        if account.kind == AccountKind::Microsoft || account.oauth.as_ref().is_some_and(|o| o.provider == OAuthProvider::Microsoft) {
            divider(ui, t);
            let mut ask = !account.skip_sync_question;
            let label = tl!("Ask to keep tasks, rules and settings in step with Outlook");
            row(ui, t, label, crate::server_sync::ask_sync_tip(), |ui, _| {
                if switch(ui, &mut ask, label).changed() {
                    let params = json!({"id": id, "askToKeepInStep": ask});
                    match app.run("account.edit", params) {
                        // (Turned back on, the question comes again, as Account Settings' Save had it.)
                        Ok(_) if ask => app.sync_question_back_on(id),
                        Ok(_) => {}
                        Err(e) => app.status(e),
                    }
                }
            });
        }
    });
}

/// The shared mailboxes opened with this account's sign-in, each a click away, and the way to open
/// one more (#70).
fn shared_card(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account, facts: &Facts) {
    let id = account.id;
    let boxes: Vec<(Id, String, mailcraft_model::Address)> =
        app.session.mailbox.shared_mailbox_rows(id).into_iter().map(|row| (row.id, title(&row), row.address())).collect();
    if boxes.is_empty() && !facts.opens_shared {
        return;
    }
    let mut picked = None;
    card(ui, t, tl!("Shared mailboxes"), tl!("Opened with this account's sign-in. Each has its own page."), |ui| {
        if boxes.is_empty() {
            ui.label(RichText::new(tl!("None yet")).font(regular(12.5)).color(t.text_dim));
        }
        for (shared, name, address) in &boxes {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 6.0, t.hover);
            }
            // (In Hebrew from the right: the picture, the name, and the arrow at the left end.)
            let (rtl, x_at) = (crate::rtl::is_rtl(), |inset: f32| crate::rtl::x_at(r, inset));
            crate::widgets::avatar(ui, egui::pos2(x_at(18.0), r.center().y), 14.0, address);
            let w = (r.width() - 80.0).max(0.0);
            crate::theme::paint_clipped_from(ui.painter(), egui::pos2(x_at(42.0), r.min.y + 15.0), w, name, semibold(13.0), t.text, rtl);
            crate::theme::paint_clipped_from(
                ui.painter(),
                egui::pos2(x_at(42.0), r.min.y + 31.0),
                w,
                tl!("Shared mailbox"),
                regular(11.5),
                t.text_dim,
                rtl,
            );
            crate::icons::paint(
                ui.painter(),
                egui::Rect::from_center_size(egui::pos2(x_at(r.width() - 16.0), r.center().y), vec2(12.0, 12.0)),
                if rtl { "previous" } else { "collapsed" },
                t.icon,
                t.icon,
            );
            app.hit.add("accountsShared", *shared, r);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            if resp.clicked() {
                picked = Some(*shared);
            }
        }
        if facts.opens_shared {
            ui.add_space(4.0);
            let tip = tl!("Open a mailbox of your organisation that you were given Full Access to, such as a team's, under this account");
            if crate::widgets::plain_button(ui, tl!("Add Shared Mailbox…")).on_hover_text(tip).clicked()
                && let Err(e) = app.run("ui.dialog", json!({"name": "sharedMailbox", "account": id}))
            {
                app.status(e);
            }
        }
    });
    if let Some(shared) = picked {
        go(app, Going::Account(shared, Tab::General));
    }
}

/// How much of its mail is kept here in full, and which messages are downloaded whole (`in_full`:
/// not for an IMAP account, whose messages come whole when they are opened). Kept in step's
/// Change brings it into view.
fn offline_card(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account, in_full: bool) {
    let id = account.id;
    let top = ui.cursor().top();
    card(ui, t, tl!("Mail on this computer"), "", |ui| {
        row(
            ui,
            t,
            tl!("Mail to keep offline"),
            tl!("Older messages keep their header and preview here; the rest is fetched when you open one."),
            |ui, _| {
                ui.with_layout(crate::rtl::leading_layout(Align::Center), |ui| {
                    crate::keep_offline::slider(app, ui, id, account.keep_offline);
                });
            },
        );
        if in_full {
            divider(ui, t);
            row(ui, t, tl!("Download messages in full"), tl!("Larger messages download when you open them."), |ui, label| {
                download_in_full(app, ui, account).labelled_by(label);
            });
        }
    });
    if std::mem::take(&mut app.accounts_page.to_offline) {
        let r = egui::Rect::from_min_max(egui::pos2(ui.min_rect().min.x, top), egui::pos2(ui.min_rect().max.x, ui.cursor().top()));
        ui.scroll_to_rect(r, Some(Align::Center));
    }
}

/// Which messages are downloaded whole: everything, or up to a size; larger ones download when
/// they are opened.
fn download_in_full(app: &mut MailApp, ui: &mut Ui, a: &Account) -> egui::Response {
    use mailcraft_model::DownloadInFull;
    let choices = [
        (DownloadInFull::UpTo10Mb, "upTo10Mb", tl!("Up to 10 MB")),
        (DownloadInFull::UpTo25Mb, "upTo25Mb", tl!("Up to 25 MB")),
        (DownloadInFull::UpTo50Mb, "upTo50Mb", tl!("Up to 50 MB")),
        (DownloadInFull::Everything, "everything", tl!("Everything")),
    ];
    let now = choices.iter().find(|(c, _, _)| *c == a.download_in_full).map_or("", |(_, _, label)| *label);
    let combo = egui::ComboBox::from_id_salt(("download-in-full", a.id)).selected_text(now).width(CONTROL_W - 16.0).show_ui(ui, |ui| {
        for (choice, code, label) in choices {
            if ui.selectable_label(a.download_in_full == choice, label).clicked() && a.download_in_full != choice {
                edit(app, a.id, json!({"downloadInFull": code}));
                app.resume_fetch();
            }
        }
    });
    combo.response.on_hover_text(tl!("Larger messages download when you open them. Choosing less removes nothing already downloaded."))
}

/// What few need: the certificate or key the account's mail is Digitally signed with (#30), folded
/// away.
fn advanced(app: &mut MailApp, ui: &mut Ui, t: &Tokens, account: &Account) {
    let id = account.id;
    let now = match &account.signing.key {
        Some(key) if !key.label.is_empty() => crate::i18n::fmt(tl!("Signs with {key}"), &[("key", &key.label)]),
        Some(_) => tl!("A certificate or key to sign with is chosen").to_string(),
        None => tl!("No certificate or key to sign with is chosen").to_string(),
    };
    frame(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mut title = egui::text::LayoutJob::default();
        title.append(tl!("Advanced"), 0.0, egui::TextFormat::simple(semibold(14.0), t.text));
        fold(ui, t, ("accounts_advanced", id), title, false, false, |ui| {
            row(ui, t, tl!("Digital Signatures"), &now, |ui, _| {
                if ui.link(tl!("Choose…")).clicked()
                    && let Err(e) = app.run("ui.dialog", json!({"name": "digitalSignatures", "account": id}))
                {
                    app.status(e);
                }
            });
        });
    });
}

// ---- the parts of a card ----

/// A card's frame.
fn frame(t: &Tokens) -> egui::Frame {
    egui::Frame::new().fill(t.surface).stroke(Stroke::new(1.0, t.border)).corner_radius(8).inner_margin(egui::Margin::symmetric(16, 12))
}

/// A card: its heading, a line about it, and what `add` lays out in it.
/// The General tab of an account a newer MailCraft added: what it is, and nothing to change, as its
/// settings form says (its settings go back into the mailbox file as that version wrote them).
fn newer_card(ui: &mut Ui, t: &Tokens) {
    card(ui, t, tl!("Account"), "", |ui| {
        let said = [
            tl!(
                "This account was added by a newer version of MailCraft. This version keeps it as it is and doesn't send or receive with it: use the newer version for that, and to change its settings."
            ),
            tl!("Its mail can be read here. What you change in it is kept in this mailbox, and this version tells no mail server about it."),
        ];
        for text in said {
            ui.add(egui::Label::new(RichText::new(text).font(regular(12.5)).color(t.text_dim)).wrap());
        }
    });
}

/// A fold-out titled `title`, closed or `open` the first time it is shown and opened whenever
/// `now` says so, with what it holds (`add`) lined up with the rows of the cards beside it; where
/// its line is. Its arrow is at the start of the line and points along it while it is closed: in
/// Hebrew on the right, pointing left (egui's own puts both on the left).
pub(super) fn fold(
    ui: &mut Ui,
    t: &Tokens,
    salt: impl egui::AsIdSalt,
    title: egui::text::LayoutJob,
    open: bool,
    now: bool,
    add: impl FnOnce(&mut Ui),
) -> egui::Rect {
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), ui.make_persistent_id(salt), open);
    if now && !state.is_open() {
        state.toggle(ui);
    }
    let galley = ui.painter().layout_job(title);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y.max(20.0) + 4.0), Sense::click());
    if resp.clicked() {
        state.toggle(ui);
    }
    let shown = state.is_open();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::DisclosureTriangle, ui.is_enabled(), galley.text()));
    ui.ctx().accesskit_node_builder(resp.id, |node| node.set_expanded(shown));
    let rtl = crate::rtl::is_rtl();
    let ink = if resp.hovered() || resp.has_focus() { t.accent_text } else { t.text_dim };
    let arrow = if shown {
        "expanded"
    } else if rtl {
        "previous"
    } else {
        "collapsed"
    };
    let at = egui::Rect::from_center_size(egui::pos2(crate::rtl::x_at(r, 7.0), r.center().y), vec2(14.0, 14.0));
    crate::icons::paint(ui.painter(), at, arrow, ink, ink);
    let x = crate::rtl::x_at(r, 20.0);
    let left = if rtl { x - galley.size().x } else { x };
    if resp.has_focus() {
        ui.painter().rect_stroke(r.expand(2.0), 4.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    }
    ui.painter().galley(egui::pos2(left, r.center().y - galley.size().y / 2.0), galley, t.text);
    state.show_body_unindented(ui, add);
    r
}

pub(super) fn card(ui: &mut Ui, t: &Tokens, heading: &str, about: &str, add: impl FnOnce(&mut Ui)) {
    card_with(ui, t, heading, about, |_| {}, add);
}

/// A card with something on the right of its heading (`side`), such as a link.
fn card_with(ui: &mut Ui, t: &Tokens, heading: &str, about: &str, side: impl FnOnce(&mut Ui), add: impl FnOnce(&mut Ui)) {
    frame(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        crate::rtl::line(ui, |ui| {
            ui.label(RichText::new(heading).font(semibold(14.0)).color(t.text));
            ui.with_layout(crate::rtl::trailing_layout(Align::Center), side);
        });
        if !about.is_empty() {
            ui.add(egui::Label::new(RichText::new(about).font(regular(12.0)).color(t.text_dim)).wrap());
        }
        ui.add_space(2.0);
        add(ui);
    });
}

/// A thin line between the rows of a card.
fn divider(ui: &mut Ui, t: &Tokens) {
    let y = ui.cursor().top();
    let x = ui.max_rect().x_range();
    ui.painter().hline(x, y, Stroke::new(1.0, t.border));
    ui.add_space(6.0);
}

/// A row of a card: its label and a line about it on the left, its control on the right; in a
/// narrow page the control goes under them.
pub(super) fn row(ui: &mut Ui, t: &Tokens, label: &str, about: &str, add: impl FnOnce(&mut Ui, egui::Id)) {
    let w = ui.available_width();
    if w < WIDE {
        let named = ui.label(RichText::new(label).font(regular(13.0)).color(t.text)).id;
        if !about.is_empty() {
            ui.add(egui::Label::new(RichText::new(about).font(regular(12.0)).color(t.text_dim)).wrap());
        }
        crate::rtl::line(ui, |ui| add(ui, named));
        return;
    }
    let left = (w - CONTROL_W - 16.0).max(160.0);
    // The height of the label and its line, so that the control stands in the middle of them.
    let label_h = ui.painter().layout(label.to_string(), regular(13.0), t.text, left).size().y;
    let about_h = if about.is_empty() { 0.0 } else { ui.painter().layout(about.to_string(), regular(12.0), t.text_dim, left).size().y + 2.0 };
    let h = (label_h + about_h).max(28.0);
    ui.allocate_ui_with_layout(vec2(w, h), crate::rtl::leading_layout(Align::Center), |ui| {
        let named = ui
            .allocate_ui_with_layout(vec2(left, h), crate::rtl::column_layout(), |ui| {
                ui.set_width(left);
                ui.spacing_mut().item_spacing.y = 2.0;
                let named = ui.add(egui::Label::new(RichText::new(label).font(regular(13.0)).color(t.text)).wrap()).id;
                if !about.is_empty() {
                    ui.add(egui::Label::new(RichText::new(about).font(regular(12.0)).color(t.text_dim)).wrap());
                }
                named
            })
            .inner;
        ui.with_layout(crate::rtl::trailing_layout(Align::Center), |ui| add(ui, named));
    });
}

/// An on and off switch, named `label` for screen readers. Changed when it is clicked, or pressed
/// with Space or Enter.
pub(super) fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (r, mut resp) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let now = *on;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, now, label));
    let how = ui.ctx().animate_bool_responsive(resp.id, now);
    let fill = if now { t.accent } else { t.border_strong };
    ui.painter().rect_filled(r, 10.0, fill);
    if resp.has_focus() {
        ui.painter().rect_stroke(r.expand(2.0), 12.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Outside);
    }
    let x = egui::lerp((r.left() + 10.0)..=(r.right() - 10.0), how);
    ui.painter().circle_filled(egui::pos2(x, r.center().y), 7.0, if now { t.on_accent } else { t.surface });
    resp
}
