// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options › Reading: the message list, the folder pane, opening a message, pictures and
//! attachments.

use mailcraft_engine::{AfterRemoval, ListDates};
use serde_json::json;

use super::{BASE, Choice, Kind, Section, Setting, choice, date_format, numbers, run};
use crate::reading::{attachment_pictures, remote};

const PAGE: Setting = Setting { page: Section::Reading, ..BASE };
const LIST: Setting = Setting { group: tl_later!("Message list"), ..PAGE };
const FOLDERS: Setting = Setting { group: tl_later!("Folder pane"), ..PAGE };
const OPENING: Setting = Setting { group: tl_later!("Opening a message"), ..PAGE };
const PICTURES: Setting = Setting { group: tl_later!("Pictures"), ..PAGE };
const ATTACHMENTS: Setting = Setting { group: tl_later!("Attachments"), ..PAGE };

const SWIPE_TIP: &str = tl_later!("On Windows, a horizontal mouse wheel does it too");

/// How a message's date is written in the list, each with today's as its example (#2868).
fn list_dates(app: &crate::MailApp) -> Vec<Choice> {
    let (now, today) = (app.session.prefs.list_dates, app.session.local_now());
    let day = crate::dates::numeric(today.date);
    let time = crate::dates::clock(today, app.session.prefs.twelve_hour);
    let example = |what: &str, shown: &str| crate::i18n::fmt(what, &[("example", shown)]);
    vec![
        choice(tl!("Automatic (as short as possible)"), "auto", now == ListDates::Auto),
        choice(example(tl!("Whole date ({example})"), &day), "date", now == ListDates::Date),
        choice(example(tl!("Whole date and time ({example})"), &format!("{day} {time}")), "dateTime", now == ListDates::DateTime),
        // (Its example is under its field.)
        choice(tl!("Custom"), "custom", now == ListDates::Custom),
    ]
}

fn swipes(now: crate::swipe::Action) -> Vec<Choice> {
    crate::swipe::Action::ALL.into_iter().map(|a| choice(a.label(), a.code(), a == now)).collect()
}

pub(super) static SETTINGS: &[Setting] = &[
    Setting {
        label: tl_later!("Preview lines"),
        words: tl_later!("snippet, density, first lines, message list"),
        kind: Kind::Pick {
            choices: |app| {
                let now = app.session.prefs.preview_lines;
                (0u8..=3).map(|n| choice(n.to_string(), n, n == now)).collect()
            },
            set: |app, value| run(app, "file.options", json!({"previewLines": value})),
            few: true,
        },
        ..LIST
    },
    Setting {
        label: tl_later!("Dates in the message list"),
        words: tl_later!("time, year, format, received"),
        kind: Kind::Pick { choices: list_dates, set: |app, value| run(app, "file.options", json!({"listDates": value})), few: false },
        ..LIST
    },
    Setting {
        label: tl_later!("Date format"),
        words: tl_later!("time, year, format, received"),
        kind: Kind::Own(date_format::field),
        below: Some(date_format::sample),
        shown: |app| app.session.prefs.list_dates == ListDates::Custom,
        sub: true,
        ..LIST
    },
    Setting {
        label: tl_later!("Swipe to the left"),
        words: tl_later!("gesture, trackpad, touchpad, wheel"),
        tip: SWIPE_TIP,
        kind: Kind::Pick {
            choices: |app| swipes(app.ui.swipe_left),
            set: |app, value| run(app, "ui.swipeAction", json!({"direction": "left", "action": value})),
            few: false,
        },
        ..LIST
    },
    Setting {
        label: tl_later!("Swipe to the right"),
        words: tl_later!("gesture, trackpad, touchpad, wheel"),
        tip: SWIPE_TIP,
        kind: Kind::Pick {
            choices: |app| swipes(app.ui.swipe_right),
            set: |app, value| run(app, "ui.swipeAction", json!({"direction": "right", "action": value})),
            few: false,
        },
        ..LIST
    },
    // (Whose Favorites the folder pane shows, for an account that signs in with Microsoft.)
    Setting {
        label: tl_later!("Show the Favorites from Outlook in the folder pane"),
        words: tl_later!("favourites, Microsoft, folders"),
        tip: tl_later!("Never changed on the server. Turned off, the ones you mark in MailCraft are shown."),
        shown: |app| app.session.mailbox.account_rows().iter().any(|a| app.is_microsoft(a.id)),
        hit: "favoritesOption",
        kind: Kind::Switch { on: |app| !app.session.prefs.own_favorites, set: |app, on| run(app, "view.favorites", json!({"own": !on})) },
        below: Some(crate::favorites_sync::option_offer),
        ..FOLDERS
    },
    Setting {
        label: tl_later!("Mark as read in the reading pane"),
        words: tl_later!("unread, opened"),
        kind: Kind::Switch { on: |app| app.session.prefs.mark_read_on_open, set: |app, on| run(app, "file.options", json!({"markReadOnOpen": on})) },
        ..OPENING
    },
    // How long it stays in the pane first (#1757): greyed while nothing is marked.
    Setting {
        label: tl_later!("Mark it as read"),
        words: tl_later!("delay, wait, unread, seconds"),
        sub: true,
        enabled: |app| app.session.prefs.mark_read_on_open,
        kind: Kind::Pick {
            choices: |app| {
                let mut all = numbers(&[0, 2, 5, 10, 30, 60], app.session.prefs.read_delay, |n| {
                    if n == 0 { tl!("At once").to_string() } else { tln!(n, "After {n} second", "After {n} seconds") }
                });
                all.sort_by_key(|c| c.value.as_u64());
                all
            },
            set: |app, value| run(app, "file.options", json!({"readDelay": value})),
            few: false,
        },
        ..OPENING
    },
    Setting {
        label: tl_later!("After moving or deleting"),
        words: tl_later!("next message, archive, selection"),
        kind: Kind::Pick {
            choices: |app| {
                let now = app.session.prefs.after_removal;
                let heading = tl!("Above after Up, below after Down or a click");
                vec![
                    Choice { tip: heading, ..choice(tl!("Go on the way I was going"), "heading", now == AfterRemoval::Heading) },
                    choice(tl!("Go to the message below"), "below", now == AfterRemoval::Below),
                    choice(tl!("Go to the message above"), "above", now == AfterRemoval::Above),
                ]
            },
            set: |app, value| run(app, "file.options", json!({"afterRemoval": value})),
            few: false,
        },
        ..OPENING
    },
    Setting {
        label: tl_later!("Remove tracking codes from links I open or copy"),
        words: tl_later!("links, web addresses, privacy, utm, fbclid, gclid, clean"),
        tip: tl_later!("A tracking link that goes through the sender's own server, or a security service's, still tells them of your click."),
        hit: "optionRemoveTrackingCodes",
        kind: Kind::Switch { on: |app| app.ui.remove_tracking_codes, set: |app, on| run(app, "ui.removeTrackingCodes", json!({"value": on})) },
        ..OPENING
    },
    Setting {
        label: tl_later!("Download pictures in mail automatically"),
        words: tl_later!("images, remote, tracking, privacy, external content"),
        tip: tl_later!("A picture on the web tells its sender that you opened the message, and when."),
        foot: Some(remote::cant_download_said),
        kind: Kind::Switch { on: |app| app.ui.download_pictures, set: |app, on| run(app, "ui.downloadPicturesAutomatically", json!({"value": on})) },
        ..PICTURES
    },
    Setting {
        label: tl_later!("Download pictures in mail from people in my contacts"),
        words: tl_later!("images, remote, tracking, privacy"),
        tip: tl_later!("Tells them that you opened the message, and when. Only if your server confirms their domain, never in Junk E-mail."),
        foot: Some(remote::cant_download_said),
        enabled: |app| !app.ui.download_pictures,
        kind: Kind::Switch {
            on: |app| app.ui.download_pictures_from_contacts,
            set: |app, on| run(app, "ui.downloadPicturesFromContacts", json!({"value": on})),
        },
        ..PICTURES
    },
    // The senders and the domains "Always download pictures from" has put on the list.
    Setting {
        label: tl_later!("Senders remembered for their pictures"),
        words: tl_later!("always download pictures from, domains, images, trusted, exceptions"),
        kind: Kind::Own(remote::remembered_count),
        below: Some(remote::remembered_list),
        ..PICTURES
    },
    Setting {
        label: tl_later!("Show picture attachments as pictures"),
        words: tl_later!("images, photos, thumbnails, attached"),
        tip: tl_later!("In Junk E-mail they are always shown by name"),
        hit: attachment_pictures::OPTION_HIT,
        kind: Kind::Switch { on: |app| app.ui.attachment_pictures, set: |app, on| run(app, "ui.attachmentPictures", json!({"value": on})) },
        ..PICTURES
    },
    // Who is asked and what each is told stands under it: the owner has read it before turning it on.
    Setting {
        label: tl_later!("Show sender images from Gravatar, favicon.im and Google"),
        words: tl_later!("avatar, photo, icon, logo, privacy"),
        note: Some(|_| Some(crate::sender_images::told().to_string())),
        kind: Kind::Switch { on: |app| app.ui.sender_images, set: |app, on| run(app, "ui.senderImages", json!({"value": on})) },
        ..PICTURES
    },
    // What the host keeps of them between runs, when it keeps anything.
    Setting {
        label: tl_later!("Keep downloaded pictures on this computer"),
        words: tl_later!("cache, disk, images, privacy, offline"),
        tip: tl_later!("Turned off, new ones are never written to disk, so servers may see more openings. Those kept stay until cleared."),
        shown: |app| app.services.picture_cache.is_some(),
        kind: Kind::Switch { on: |app| app.ui.keep_pictures, set: |app, on| run(app, "ui.keepPictures", json!({"value": on})) },
        ..PICTURES
    },
    Setting {
        label: tl_later!("Downloaded pictures"),
        label_now: Some(remote::kept_said),
        words: tl_later!("cache, disk, size, clear, delete, images"),
        tip: tl_later!("Kept for a month, so that the sender's server isn't asked again"),
        shown: |app| app.services.picture_cache.is_some(),
        sub: true,
        kind: Kind::Own(remote::clear_kept),
        ..PICTURES
    },
    Setting {
        label: tl_later!("Preview attachments"),
        label_now: Some(|app| crate::attachment_preview::option_label(app).unwrap_or_default().to_string()),
        words: tl_later!("PDF, images, open, viewer"),
        tip: tl_later!("A program on this computer opens the file, with your permissions"),
        shown: |app| crate::attachment_preview::option_label(app).is_some(),
        hit: "attachmentPreviewOption",
        kind: Kind::Switch { on: |app| app.ui.attachment_previews, set: crate::attachment_preview::set_option },
        ..ATTACHMENTS
    },
    Setting {
        label: tl_later!("Attachment preview warnings"),
        words: tl_later!("ask again, don't ask, restore"),
        shown: |app| crate::attachment_preview::option_label(app).is_some() && !app.ui.attachment_preview_without_warning.is_empty(),
        sub: true,
        kind: Kind::Own(crate::attachment_preview::restore_warnings),
        ..ATTACHMENTS
    },
];
