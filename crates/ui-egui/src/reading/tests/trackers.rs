// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pictures that only tell the sender that a message was opened (#1559): not asked for whatever
//! allowed the others, counted above the message, and loaded when the owner says so.

use serde_json::json;

use super::{Host, app_with, png, says, select, shown, web_message, window};
use crate::MailApp;

const HAT: &str = "https://shop.example/hat.png";
/// One at a service's address, with no size, and one of a pixel.
const SERVICE: &str = "https://abc.emltrk.com/abc?d=1";
const PIXEL: &str = "https://shop.example/open?id=7";

fn newsletter(pictures: &[&str]) -> mailcraft_model::Message {
    let mut m = web_message(0, "news@shop.example", "Hats", &pictures.iter().map(|p| p.to_string()).collect::<Vec<_>>());
    let html = m.body.html.take().unwrap_or_default();
    m.body.html = Some(format!("<p>Hello.</p>{html}<img src=\"{SERVICE}\"><img src=\"{PIXEL}\" width=1 height=1>"));
    m
}

fn asked(host: &Host) -> Vec<String> {
    let mut asked = host.asked();
    asked.sort();
    asked
}

#[test]
fn trackers_stay_out_until_the_owner_loads_them() {
    let (mut app, ids) = app_with(vec![newsletter(&[HAT])]);
    let id = ids[0];
    let host = Host::answering(&mut app, |_| Ok(png(40, 30)));
    let mut harness = window(app, (1280.0, 900.0));
    select(&mut harness, id);
    // While no picture is asked for, none of them is worth a line; and they take no place.
    assert!(!says(&harness, "tracking picture"));
    assert_eq!(shown(&harness, id), (0, 1, 1));

    harness.state_mut().execute("ui.downloadPictures", json!({"message": id})).unwrap();
    harness.run_steps(12);
    assert_eq!(asked(&host), [HAT]);
    assert_eq!(shown(&harness, id), (1, 0, 0));
    assert!(says(&harness, "2 tracking pictures blocked."));

    let load = harness.state().hit.rect("loadTrackers", id).unwrap().center();
    super::click_at(&mut harness, load);
    harness.run_steps(12);
    let mut all = [HAT, SERVICE, PIXEL];
    all.sort_unstable();
    assert_eq!(asked(&host), all, "each once");
    // The one that has a size of its own is seen now; the pixel never is.
    assert_eq!(shown(&harness, id), (2, 0, 0));
    assert!(!says(&harness, "tracking picture"));

    // A reply takes none along to whoever it goes to.
    harness.state_mut().execute("mail.reply", json!({"id": id})).unwrap();
    let quoted = harness.state().session.compose.as_ref().unwrap().quote.as_ref().unwrap().html.clone();
    assert!(quoted.contains("Hello.") && quoted.contains(HAT), "{quoted}");
    assert!(!quoted.contains("emltrk") && !quoted.contains("open?id"), "{quoted}");
}

/// With no room left for them, those the owner loads are spoken of as pictures left out, each once.
#[test]
fn those_past_the_room_of_a_message_are_counted_as_left_out() {
    let many = super::web_pictures("shop.example", crate::reading::remote::MAX_PER_MESSAGE);
    let m = newsletter(&many.iter().map(String::as_str).collect::<Vec<_>>());
    let doc = |load: bool| super::super::view::Doc::of_in(&m, true, mailcraft_html::Env::default().with_trackers(load));
    assert_eq!((doc(false).trackers, doc(false).remote_left_out), (2, 0));
    assert_eq!((doc(true).trackers, doc(true).remote_left_out, doc(true).remote.len()), (0, 2, many.len()));
}

/// A pixel that couldn't be had is nothing to point at, and an address that is a picture elsewhere
/// in the message isn't blocked.
#[test]
fn only_what_is_seen_is_spoken_of() {
    let (mut app, ids) = app_with(vec![newsletter(&[PIXEL])]);
    let host = Host::answering(&mut app, |url| if url == SERVICE { Ok(png(40, 30)) } else { Err("not found".into()) });
    let mut harness = window(app, (1280.0, 900.0));
    select(&mut harness, ids[0]);
    harness.state_mut().execute("ui.downloadPictures", json!({})).unwrap();
    harness.run_steps(12);
    assert_eq!(host.asked(), [PIXEL]);
    assert!(says(&harness, "1 tracking picture blocked."));
    assert!(says(&harness, "A picture couldn't be downloaded."));

    let (mut app, ids) = app_with(vec![newsletter(&[])]);
    let host = Host::answering(&mut app, |url| if url == SERVICE { Ok(png(40, 30)) } else { Err("not found".into()) });
    let mut harness = window(app, (1280.0, 900.0));
    select(&mut harness, ids[0]);
    harness.state_mut().execute("ui.downloadPictures", json!({"trackers": true})).unwrap();
    harness.run_steps(12);
    assert_eq!(host.asked().len(), 2);
    assert!(!says(&harness, "couldn't be downloaded"));
}

/// A message whose text is shown because its HTML is a tracking picture alone still says so, and
/// goes on showing the text once the picture is asked for.
#[test]
fn it_is_said_above_the_text_part_too() {
    let mut m = newsletter(&[]);
    m.body.html = Some(format!("<img src=\"{SERVICE}\">"));
    m.body.text = "Hello.".into();
    let (mut app, ids) = app_with(vec![m]);
    let host = Host::answering(&mut app, |_| Ok(png(40, 30)));
    app.ui.download_pictures = true;
    let mut harness = window(app, (1280.0, 900.0));
    select(&mut harness, ids[0]);
    harness.run_steps(12);
    assert!(says(&harness, "1 tracking picture blocked."));
    assert!(host.asked().is_empty());
    harness.state_mut().execute("ui.downloadPictures", json!({"trackers": true})).unwrap();
    harness.run_steps(12);
    assert_eq!(host.asked(), [SERVICE]);
    assert_eq!(shown(&harness, ids[0]), (0, 0, 0));
    assert!(super::super::view::kept(&harness.ctx, ids[0], |laid, _| laid.stats.texts).unwrap() > 0);
    harness.state_mut().execute("mail.reply", json!({"id": ids[0]})).unwrap();
    assert!(harness.state().session.compose.as_ref().unwrap().body.plain().contains("Hello."));
}

/// The switch for all mail doesn't reach them, nor does a yes for another message.
#[test]
fn a_yes_is_for_one_message() {
    let (mut app, ids) = app_with(vec![newsletter(&[]), newsletter(&[])]);
    let host = Host::answering(&mut app, |_| Ok(png(40, 30)));
    app.ui.download_pictures = true;
    let mut harness = window(app, (1280.0, 900.0));
    select(&mut harness, ids[0]);
    harness.run_steps(12);
    assert!(says(&harness, "2 tracking pictures blocked."), "said where there is no other picture too");
    assert!(host.asked().is_empty());
    harness.state_mut().execute("ui.downloadPictures", json!({"trackers": true})).unwrap();
    harness.run_steps(12);
    assert_eq!(host.asked().len(), 2);
    select(&mut harness, ids[1]);
    harness.run_steps(12);
    assert!(says(&harness, "2 tracking pictures blocked."));
    assert_eq!(host.asked().len(), 2);
}

/// In a build that can't download, and before the owner lets pictures come, nothing is said of them.
#[test]
fn nothing_is_said_where_no_picture_comes() {
    let (app, ids) = app_with(vec![newsletter(&[])]);
    let mut harness: egui_kittest::Harness<'static, MailApp> = window(app, (1280.0, 900.0));
    select(&mut harness, ids[0]);
    assert!(!says(&harness, "tracking picture"));
    assert!(!says(&harness, "Pictures not"));
}
