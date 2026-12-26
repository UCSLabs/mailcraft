// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Accounts › Automatic Replies (#798): the replies as cards, as the page's other tabs
//! have their settings: whether they go, when, what people inside the organisation get, and who
//! outside gets what. The form is Automatic Replies' own ([`Draft`]); Save and Cancel are on the
//! page's bar.

use egui::{RichText, Ui, vec2};
use mailcraft_model::Id;

use super::general::{card, row};
use crate::MailApp;
use crate::auto_replies::Permission;
use crate::auto_replies::{Draft, REPLY_ROWS};
use crate::forms::kit;
use crate::theme::{Tokens, regular};

/// How wide a start's or an end's date and time are together.
const DATE_TIME_W: f32 = 360.0;

/// Draw `form` for the page; `true` when Enter was pressed in one of its dates or times, which
/// saves, as OK in their window does.
pub(super) fn show(form: &mut Draft, app: &mut MailApp, ui: &mut Ui, t: &Tokens) -> bool {
    form.fill(app);
    notices(form, app, ui, t);
    if !form.filled && app.auto_replies_need_password(form.account) {
        banner(ui, t, tl!("The account's password is needed first: press Send/Receive and type it"), |_| {});
    } else if !form.filled && !app.session.driver.auto_replies.trouble.contains_key(&form.account) {
        ui.label(RichText::new(tl!("Reading your automatic replies from the server…")).color(t.text_dim));
    } else if app.offline() {
        ui.label(RichText::new(crate::send_receive::said()).color(t.text_dim));
    }
    let editable = form.editable(app);
    let mut entered = false;
    ui.add_enabled_ui(editable, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
        card(ui, t, tl!("Automatic replies"), "", |ui| {
            crate::rtl::line(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                if ui.radio(!form.on, tl!("Don't send")).clicked() {
                    form.on = false;
                }
                if ui.radio(form.on, tl!("Send automatic replies")).clicked() {
                    form.on = true;
                }
            });
        });
        if !form.on {
            return;
        }
        entered = when(form, app, ui, t);
        card(ui, t, tl!("Inside my organization"), tl!("Each sender gets one reply."), |ui| {
            let text = kit::multiline(ui, ("autoReplies", "internal"), &mut form.internal, REPLY_ROWS - 2);
            text.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tl!("Reply inside my organization")));
        });
        card(ui, t, tl!("Outside my organization"), "", |ui| {
            ui.checkbox(&mut form.outside, tl!("Reply to people outside my organization"));
            if !form.outside {
                return;
            }
            crate::rtl::line(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                if ui.radio(form.contacts_only, tl!("Only my contacts")).clicked() {
                    form.contacts_only = true;
                }
                if ui.radio(!form.contacts_only, tl!("Everyone")).clicked() {
                    form.contacts_only = false;
                }
            });
            let text = kit::multiline(ui, ("autoReplies", "external"), &mut form.external, REPLY_ROWS - 2);
            text.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tl!("Reply outside my organization")));
        });
    });
    kit::error(ui, &form.error);
    entered && editable
}

/// When they go: always while they are on, or only during a time range, with its start and end;
/// `true` when Enter was pressed in one of them.
fn when(form: &mut Draft, app: &MailApp, ui: &mut Ui, t: &Tokens) -> bool {
    let mut focus = false;
    let mut pass = kit::Pass::new(ui, &app.session, &mut focus);
    // (On the page only Enter in a date or a time saves: with nothing in focus it saves nothing.)
    pass.submit = false;
    card(ui, t, tl!("When"), "", |ui| {
        ui.checkbox(&mut form.ranged, tl!("Only during this time range"));
        if !form.ranged {
            return;
        }
        for (label, key) in [(tl!("Starts"), "start"), (tl!("Ends"), "end")] {
            let (date, time) = if key == "start" { (&mut form.start_date, &mut form.start_time) } else { (&mut form.end_date, &mut form.end_time) };
            row(ui, t, label, "", |ui, _| {
                // At the row's end, the date before the time: as wide as they were the last time.
                let width = egui::Id::unique(("autoRepliesWidth", key));
                let w = ui.data(|d| d.get_temp::<f32>(width)).unwrap_or(DATE_TIME_W).min(ui.available_width());
                ui.allocate_ui_with_layout(vec2(w, kit::ROW_H), crate::rtl::leading_layout(egui::Align::Center), |ui| {
                    pass.date(ui, ("autoReplies", key, "date"), date, true);
                    pass.time(ui, ("autoReplies", key, "time"), time, true, None);
                    let used = ui.min_rect().width();
                    ui.data_mut(|d| d.insert_temp(width, used));
                });
            });
        }
        if !form.range_ok() {
            ui.label(RichText::new(tl!("The end must come after the start.")).font(regular(12.0)).color(t.red));
        }
    });
    pass.submit
}

/// What stands in the way of a change, and the way past it: a sign-in to do again, or the
/// permission that Save asks for.
fn notices(form: &mut Draft, app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    use crate::auto_replies::Trouble;
    let id: Id = form.account;
    let trouble = app.session.driver.auto_replies.trouble.get(&id).cloned();
    let perm = app.session.driver.auto_replies.perm.get(&id).cloned();
    if let Some(trouble) = trouble {
        let (text, sign_in) = match &trouble {
            Trouble::SignInToRead => (
                tl!(
                    "MailCraft needs you to sign in again to read your automatic replies: Microsoft's page opens in your browser. Mail and your calendar work as they are meanwhile."
                )
                .to_string(),
                true,
            ),
            Trouble::SignInOver(_) => (tl!("Microsoft no longer takes your sign-in. Sign in again to read and change your automatic replies.").to_string(), true),
            Trouble::Failed(why) => {
                let why = kit::shown(why, crate::server_sync::REASON_SHOWN);
                (crate::i18n::fmt(tl!("Your automatic replies couldn't be read: {error}"), &[("error", &why)]), false)
            }
        };
        banner(ui, t, &text, |ui| {
            if sign_in {
                let button = ui.add_enabled(app.signing_in.is_none() && !app.offline(), egui::Button::new(tl!("Sign In Again")));
                app.hit.add("autoRepliesSignIn", id, button.rect);
                if button.clicked()
                    && let Err(e) = app.auto_replies_sign_in(id)
                {
                    form.error = e;
                }
            }
        });
        return;
    }
    // A change that waits for Microsoft's answer.
    if app.session.driver.auto_replies.held.contains_key(&id) {
        let text = tl!("Your change waits for Microsoft's answer. If Microsoft says no, the change is dropped and MailCraft tells you.");
        banner(ui, t, text, |_| {});
        return;
    }
    let again = match perm {
        Some(Permission::Asking) => {
            banner(ui, t, tl!("Microsoft is asking you for Sync with Outlook in your browser. Changes here can be saved once it answers."), |_| {});
            return;
        }
        // The organisation keeps them: asking again wouldn't change that.
        Some(Permission::Denied) => {
            banner(ui, t, tl!("Your organisation doesn't let MailCraft change your automatic replies. Ask your administrator."), |_| {});
            return;
        }
        Some(Permission::Needed | Permission::Declined) => tl!("Allow…"),
        Some(Permission::Refused(_) | Permission::SignInOver(_)) => tl!("Ask Again…"),
        None | Some(Permission::Given) => return,
    };
    let text = tl!("Saving a change here asks Microsoft for Sync with Outlook. The change goes if it says yes, and is dropped if not.");
    banner(ui, t, text, |ui| {
        let button = ui.button(again).on_hover_text(app.sync_tip(id));
        app.hit.add("autoRepliesAllow", id, button.rect);
        if button.clicked() {
            app.ask_sync_again(id);
        }
    });
}

/// A band across the top of the tab that says what stands in the way, with its button.
fn banner(ui: &mut Ui, t: &Tokens, text: &str, add: impl FnOnce(&mut Ui)) {
    super::general::banner(ui, t, false, "", text, add);
}
