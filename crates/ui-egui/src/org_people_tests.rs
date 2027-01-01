// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The people of the owner's organisation among the suggestions while addressing (#2886): asked
//! only while the owner has it on, once the typing pauses, one lookup at a time, with a token for
//! that alone; the owner's yes asked for on a page of its own.

use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

use mailcraft_engine::Session;
use mailcraft_engine::cmd::compose::Suggestion;
use mailcraft_host::fetch::{Access, Renewal};
use mailcraft_host::people_lookup::{PeopleFound, PeopleLookup, Why};
use mailcraft_model::sync::Tokens;
use mailcraft_model::{Address, Directory, Id};
use serde_json::json;

use crate::org_people::{MIN_TYPED, MOST, PAUSE_MS, merged, want};
use crate::{MailApp, SignInRequest};

/// A directory of an organisation, as an identity token names it.
const TENANT: &str = "0b3e7a52-1c2d-4e5f-8a9b-0c1d2e3f4a5b";

type Lookups = Arc<Mutex<Vec<(PeopleLookup, Sender<PeopleFound>)>>>;

/// A window with one work account that signs in with Microsoft, and lookups that wait to be
/// answered.
fn app() -> (MailApp, Id, Lookups, egui::Context) {
    let (mut app, a, lookups, ctx) = app_not_signed_in();
    app.seed_graph_token(a, Tokens { refresh: "first-refresh".into(), tenant: TENANT.into(), ..Default::default() });
    (app, a, lookups, ctx)
}

/// [`app`], before its account has signed in: no sign-in of its is kept.
fn app_not_signed_in() -> (MailApp, Id, Lookups, egui::Context) {
    let mut app = MailApp::new(Session::empty(), crate::Services::default());
    let a = app.execute("account.add", json!({"email": "ada@example.org", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    let lookups: Lookups = Default::default();
    let capture = lookups.clone();
    app.services.graph_people = Some(Box::new(move |job| {
        let (tx, rx) = mpsc::channel();
        capture.lock().unwrap().push((job, tx));
        rx
    }));
    (app, a, lookups, egui::Context::default())
}

fn people(names: &[(&str, &str)]) -> Vec<Address> {
    names.iter().map(|(name, email)| Address::new(*name, *email)).collect()
}

fn token(access: &str) -> Tokens {
    Tokens { access: access.into(), email: "ada@example.org".into(), expires_at: mailcraft_time::now() + 3600, ..Default::default() }
}

/// The lookup asked for first, answered with `people`, all there are of them (and `renewal`).
fn answer(lookups: &Lookups, people: Result<Vec<Address>, Why>, renewal: Renewal) -> PeopleLookup {
    answer_of(lookups, people, false, renewal)
}

/// [`answer`], with whether the organisation may have `more` than these.
fn answer_of(lookups: &Lookups, people: Result<Vec<Address>, Why>, more: bool, renewal: Renewal) -> PeopleLookup {
    let (job, tx) = lookups.lock().unwrap().remove(0);
    tx.send(PeopleFound { account: job.account, typed: job.typed.clone(), people, more, renewal }).unwrap();
    job
}

/// The choice turned on, and the account's sign-in tried for it: it brought a token.
fn turned_on(app: &mut MailApp, lookups: &Lookups, ctx: &egui::Context) {
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    app.drive_org_people_at(ctx, 0.0);
    answer(lookups, Ok(Vec::new()), Renewal { tokens: Some(token("people-access")), ..Default::default() });
    app.drive_org_people_at(ctx, 10.0);
}

/// `typed` typed at `at` ms, and the pause after it waited out. How many lookups then wait.
fn typed_and_paused(app: &mut MailApp, lookups: &Lookups, ctx: &egui::Context, account: Id, typed: &str, at: f64) -> usize {
    typing(app, ctx, account, typed, at);
    typing(app, ctx, account, typed, at + PAUSE_MS + 1.0);
    asked(lookups)
}

/// The line being typed in says it wants `typed`, and the window looks, at `at` ms.
fn typing(app: &mut MailApp, ctx: &egui::Context, account: Id, typed: &str, at: f64) {
    want(ctx, account, typed);
    app.drive_org_people_at(ctx, at);
}

fn status(app: &MailApp) -> String {
    app.status_msg.as_ref().map(|(text, _)| text.clone()).unwrap_or_default()
}

fn asked(lookups: &Lookups) -> usize {
    lookups.lock().unwrap().len()
}

#[test]
fn nothing_is_looked_up_while_the_choice_is_off() {
    let (mut app, a, lookups, ctx) = app();
    assert!(!app.ui.suggest_organisation, "off until the owner turns it on");
    assert_eq!(app.org_account(a), None);
    for at in [0.0, 1_000.0, 60_000.0] {
        typing(&mut app, &ctx, a, "ada lovelace", at);
    }
    assert_eq!(asked(&lookups), 0);
}

#[test]
fn the_organisation_is_asked_once_the_typing_pauses_and_once_for_each_name() {
    let (mut app, a, lookups, ctx) = app();
    let said = app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    assert_eq!(said["value"], true);
    assert_eq!(app.org_account(a), Some(a));
    // Turned on, the account's sign-in is tried for it: renewed with its refresh token, with
    // nothing typed.
    app.drive_org_people_at(&ctx, 0.0);
    let probe = answer(&lookups, Ok(Vec::new()), Renewal { tokens: Some(token("people-access")), ..Default::default() });
    assert_eq!(probe.typed, "");
    assert!(matches!(&probe.access, Access::Renew { refresh, .. } if refresh == "first-refresh"));
    app.drive_org_people_at(&ctx, 10.0);

    // Too little typed: nothing is asked, however long the pause.
    typing(&mut app, &ctx, a, &"a".repeat(MIN_TYPED - 1), 100.0);
    typing(&mut app, &ctx, a, &"a".repeat(MIN_TYPED - 1), 10_000.0);
    assert_eq!(asked(&lookups), 0);
    // Typing: nothing until it pauses, then once, with the token of the session.
    typing(&mut app, &ctx, a, "ada", 20_000.0);
    typing(&mut app, &ctx, a, "ada", 20_000.0 + PAUSE_MS / 2.0);
    assert_eq!(asked(&lookups), 0);
    typing(&mut app, &ctx, a, "ada", 20_000.0 + PAUSE_MS);
    assert_eq!(asked(&lookups), 1);
    // One at a time: the next name waits for the answer.
    typing(&mut app, &ctx, a, "adam", 21_000.0);
    typing(&mut app, &ctx, a, "adam", 22_000.0);
    assert_eq!(asked(&lookups), 1);
    let generation = app.org_people.generation;
    let found = people(&[("Ada Lovelace", "ada.lovelace@example.org"), ("Adam Smith", "adam@example.org")]);
    let job = answer(&lookups, Ok(found.clone()), Renewal::default());
    assert_eq!((job.account, job.typed.as_str(), job.most), (a, "ada", MOST));
    assert!(matches!(&job.access, Access::Held(token) if token == "people-access"));
    app.drive_org_people_at(&ctx, 22_100.0);
    assert_ne!(app.org_people.generation, generation, "the suggestions are asked again");
    assert_eq!(app.org_people.found_for(a, "ADA "), found);
    // The answer had all there were for "ada": "adam" is answered by it, and not asked.
    assert_eq!(app.org_people.found_for(a, "adam"), people(&[("Adam Smith", "adam@example.org")]));
    typing(&mut app, &ctx, a, "adam", 23_000.0);
    typing(&mut app, &ctx, a, "adam", 24_000.0);
    // The same name again isn't asked again either.
    typing(&mut app, &ctx, a, "ada", 25_000.0);
    typing(&mut app, &ctx, a, "ada", 26_000.0);
    assert_eq!(asked(&lookups), 0);
    // Another account's organisation, or a line nobody types in, asks nothing.
    app.drive_org_people_at(&ctx, 27_000.0);
    assert_eq!(asked(&lookups), 0);

    // Turned off, what was found goes, and nothing more is asked.
    app.execute("ui.suggestOrganisation", json!({"value": false})).unwrap();
    assert!(app.org_people.found_for(a, "ada").is_empty());
    typing(&mut app, &ctx, a, "bea", 30_000.0);
    typing(&mut app, &ctx, a, "bea", 31_000.0);
    assert_eq!(asked(&lookups), 0);
}

#[test]
fn a_sign_in_that_doesnt_cover_it_is_said_and_the_owner_is_asked_on_a_page_of_its_own() {
    let (mut app, a, lookups, ctx) = app();
    let pages: Arc<Mutex<Vec<(SignInRequest, Sender<Result<Tokens, String>>)>>> = Default::default();
    let capture = pages.clone();
    app.services.sign_in = Some(Box::new(move |request| {
        let (tx, rx) = mpsc::channel();
        capture.lock().unwrap().push((request, tx));
        rx
    }));
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    app.drive_org_people_at(&ctx, 0.0);
    answer(&lookups, Err(Why::NoToken), Renewal { consent_needed: true, ..Default::default() });
    app.drive_org_people_at(&ctx, 10.0);
    assert!(app.org_people.consent_needed.contains(&a));
    assert!(status(&app).contains("File › Options › Mail"), "{}", status(&app));
    // Nothing is asked while it isn't allowed.
    typing(&mut app, &ctx, a, "ada", 1_000.0);
    typing(&mut app, &ctx, a, "ada", 5_000.0);
    assert_eq!(asked(&lookups), 0);
    assert_eq!(app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap()["consentNeeded"], json!([a]));

    // The owner asks: one page, for Graph, for looking people up alone.
    let said = app.execute("ui.connectPeople", json!({"account": a})).unwrap();
    assert_eq!(said["pending"], "signIn");
    let (request, tx) = pages.lock().unwrap().remove(0);
    assert!(request.graph && request.people && !request.favorites && !request.sync && !request.mail_only);
    assert_eq!(request.email, "ada@example.org");
    let refresh_before = app.tokens[&a].refresh.clone();
    tx.send(Ok(token("page-access"))).unwrap();
    app.poll_sign_in();
    assert!(!app.org_people.consent_needed.contains(&a));
    // The account's own sign-in is as it was: the page's token is for looking people up alone.
    assert_eq!(app.tokens[&a].refresh, refresh_before);
    assert_ne!(app.graph_tokens[&a].access, "page-access");
    typing(&mut app, &ctx, a, "ada", 10_000.0);
    typing(&mut app, &ctx, a, "ada", 11_000.0);
    let job = answer(&lookups, Ok(Vec::new()), Renewal::default());
    assert!(matches!(&job.access, Access::Held(token) if token == "page-access"));
}

#[test]
fn somebody_elses_page_is_not_taken() {
    let (mut app, a, _, _) = app();
    let pages: Arc<Mutex<Vec<Sender<Result<Tokens, String>>>>> = Default::default();
    let capture = pages.clone();
    app.services.sign_in = Some(Box::new(move |_| {
        let (tx, rx) = mpsc::channel();
        capture.lock().unwrap().push(tx);
        rx
    }));
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    app.execute("ui.connectPeople", json!({"account": a})).unwrap();
    let tx = pages.lock().unwrap().remove(0);
    tx.send(Ok(Tokens { email: "eve@example.org".into(), ..token("eves-access") })).unwrap();
    app.poll_sign_in();
    assert!(app.org_people.found_for(a, "ada").is_empty());
    assert!(!status(&app).contains("will be suggested"), "{}", status(&app));
}

#[test]
fn a_lookup_that_fails_leaves_the_account_alone_a_while_and_a_dead_token_is_dropped() {
    let (mut app, a, lookups, ctx) = app();
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    app.drive_org_people_at(&ctx, 0.0);
    answer(&lookups, Ok(Vec::new()), Renewal { tokens: Some(token("people-access")), ..Default::default() });
    app.drive_org_people_at(&ctx, 10.0);
    // A token of the session that Graph won't take goes; the next pause has one made.
    typing(&mut app, &ctx, a, "ada", 1_000.0);
    typing(&mut app, &ctx, a, "ada", 2_000.0);
    let job = answer(&lookups, Err(Why::TokenRefused), Renewal::default());
    assert!(matches!(job.access, Access::Held(_)));
    app.drive_org_people_at(&ctx, 2_100.0);
    typing(&mut app, &ctx, a, "ada", 3_000.0);
    typing(&mut app, &ctx, a, "ada", 4_000.0);
    let job = answer(&lookups, Err(Why::Unreachable), Renewal { offline: true, ..Default::default() });
    assert!(matches!(job.access, Access::Renew { .. }));
    app.drive_org_people_at(&ctx, 4_100.0);
    // That one came to nothing: the account is left alone a while.
    typing(&mut app, &ctx, a, "ada", 5_000.0);
    typing(&mut app, &ctx, a, "ada", 6_000.0);
    assert_eq!(asked(&lookups), 0);
    typing(&mut app, &ctx, a, "ada", 70_000.0);
    typing(&mut app, &ctx, a, "ada", 71_000.0);
    assert_eq!(asked(&lookups), 1);
}

/// Changes of how the account signs in: another application, another directory.
const SIGN_IN_EDITS: [(&str, &str); 2] = [("clientId", "another-client"), ("tenant", "another-tenant")];

#[test]
fn an_answer_that_comes_after_the_sign_in_changed_is_dropped() {
    for (setting, value) in SIGN_IN_EDITS {
        let (mut app, a, lookups, ctx) = app();
        app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
        app.drive_org_people_at(&ctx, 0.0);
        answer(&lookups, Ok(Vec::new()), Renewal::default());
        typing(&mut app, &ctx, a, "ada", 1_000.0);
        typing(&mut app, &ctx, a, "ada", 2_000.0);
        assert_eq!(asked(&lookups), 1, "{setting}");
        app.execute("account.edit", json!({"id": a, setting: value})).unwrap();
        let found = people(&[("Ada Lovelace", "ada.lovelace@example.org")]);
        answer(&lookups, Ok(found), Renewal { tokens: Some(token("old-sign-ins")), ..Default::default() });
        app.drive_org_people_at(&ctx, 2_100.0);
        assert!(app.org_people.found_for(a, "ada").is_empty(), "{setting}: who the old sign-in found");
        assert!(!app.org_people.holds_token(a), "{setting}: the old sign-in's token");
    }
}

#[test]
fn what_is_kept_for_an_account_goes_when_its_sign_in_changes_or_it_goes() {
    let ways: [&dyn Fn(&mut MailApp, Id); 4] = [
        &|app, a| drop(app.execute("account.edit", json!({"id": a, "clientId": "another-client"})).unwrap()),
        &|app, a| drop(app.execute("account.edit", json!({"id": a, "tenant": "another-tenant"})).unwrap()),
        &|app, _| drop(app.execute("edit.undo", json!({})).unwrap()),
        &|app, a| drop(app.execute("account.remove", json!({"id": a})).unwrap()),
    ];
    for (n, way) in ways.iter().enumerate() {
        let (mut app, a, lookups, ctx) = app();
        // (Something for the Undo to take back.)
        app.execute("account.edit", json!({"id": a, "clientId": "an-earlier-client"})).unwrap();
        app.seed_graph_token(a, Tokens { refresh: "first-refresh".into(), tenant: TENANT.into(), ..Default::default() });
        app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
        app.drive_org_people_at(&ctx, 0.0);
        answer(&lookups, Ok(Vec::new()), Renewal { tokens: Some(token("people-access")), ..Default::default() });
        app.drive_org_people_at(&ctx, 10.0);
        typing(&mut app, &ctx, a, "ada", 1_000.0);
        typing(&mut app, &ctx, a, "ada", 2_000.0);
        answer(&lookups, Ok(people(&[("Ada Lovelace", "ada.lovelace@example.org")])), Renewal::default());
        app.drive_org_people_at(&ctx, 2_100.0);
        assert!(app.org_people.holds_token(a) && !app.org_people.found_for(a, "ada").is_empty(), "{n}");
        way(&mut app, a);
        assert!(!app.org_people.holds_token(a), "{n}: the token");
        assert!(app.org_people.found_for(a, "ada").is_empty(), "{n}: the people found");
    }
}

#[test]
fn only_a_work_or_school_account_that_signs_in_is_asked() {
    let (mut app, a, _, _) = app();
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    assert_eq!(app.org_account(a), Some(a));
    // A personal Microsoft account has no organisation.
    app.note_directory(a, Directory::PERSONAL_TENANT);
    assert_eq!(app.org_account(a), None);
    // An account of another kind has no Microsoft Graph.
    let imap = app.execute("account.add", json!({"email": "bo@example.org", "kind": "imap"})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(app.org_account(imap), None);
    // Offline, nothing goes.
    let (mut app, a, _, _) = self::app();
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    app.session.prefs.offline = true;
    assert_eq!(app.org_account(a), None);
}

#[test]
fn the_organisations_people_come_after_this_computers_each_address_once() {
    let local = vec![
        Suggestion { name: "Ada Lovelace".into(), email: "ada@example.org".into(), contact: true },
        Suggestion { name: String::new(), email: "adam@example.org".into(), contact: false },
    ];
    let org =
        people(&[("Ada L.", "ADA@example.org"), ("Adele Org", "adele@example.org"), ("Adam", "adam@example.org"), ("Adrian", "adrian@example.org")]);
    let (all, shown) = merged(local, &org);
    assert_eq!(shown, 2);
    let emails: Vec<&str> = all.iter().map(|s| s.email.as_str()).collect();
    assert_eq!(emails, ["ada@example.org", "adam@example.org", "adele@example.org", "adrian@example.org"]);
    assert!(!all[2].contact);
    // No more of the organisation's than [`MOST`].
    let many: Vec<Address> = (0..50).map(|i| Address::new("P", format!("p{i}@example.org"))).collect();
    assert_eq!(merged(Vec::new(), &many).0.len(), MOST);
}

#[test]
fn an_agent_may_not_turn_it_on_nor_open_the_page() {
    for id in ["ui.suggestOrganisation", "ui.connectPeople"] {
        assert!(matches!(mailcraft_engine::agent::access(id), Some(mailcraft_engine::agent::Access::Owner(_))), "{id}");
    }
}

/// The list under To shows the organisation's people when they come, after it opened with this
/// computer's alone: egui would keep it at the height it opened with (two rows and a half), and
/// the rest would be hidden below.
#[test]
fn the_list_grows_to_show_the_organisations_people_when_they_come() {
    use egui_kittest::Harness;
    let (mut app, a, _, _) = app();
    app.services.graph_people = Some(Box::new(|job: PeopleLookup| {
        let (tx, rx) = mpsc::channel();
        let found =
            people(&[("Adebayo Lawal", "adebayo.lawal@example.org"), ("Adela Ruiz", "adela.ruiz@example.org"), ("Ade Desk", "ade.desk@example.org")]);
        let _ = tx.send(PeopleFound { account: job.account, typed: job.typed, people: Ok(found), more: false, renewal: Renewal::default() });
        rx
    }));
    app.autosave = false;
    app.execute("people.new", json!({"first": "Adele", "last": "Brook", "email": "adele.brook@example.org"})).unwrap();
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    app.execute("mail.new", json!({"account": a})).unwrap();
    let compose = app.session.compose_id().unwrap();
    let mut h = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(6);
    h.event(egui::Event::Text("ade".into()));
    h.run_steps(4);
    let popup = crate::compose::header_id(compose, "to").with("completion_popup");
    let height = |h: &Harness<'static, MailApp>| egui::AreaState::load(&h.ctx, popup).and_then(|s| s.size).map_or(0.0, |s| s.y);
    let one = height(&h);
    assert!(one > 0.0, "the list is open with this computer's suggestion");
    // The typing pauses: the organisation is asked, and its three come.
    std::thread::sleep(std::time::Duration::from_millis((PAUSE_MS + 50.0) as u64));
    h.run_steps(10);
    assert_eq!(h.state().org_people.found_for(a, "ade").len(), 3);
    let four = height(&h);
    assert!(four > one * 3.0, "four rows have room: {one} then {four}");
}

/// A window drawn with `app`'s message being written.
fn window(app: MailApp) -> egui_kittest::Harness<'static, MailApp> {
    egui_kittest::Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    )
}

/// The typing pauses for longer than the organisation waits, and the window is drawn again.
fn pause(h: &mut egui_kittest::Harness<'static, MailApp>) {
    std::thread::sleep(std::time::Duration::from_millis((PAUSE_MS + 50.0) as u64));
    h.run_steps(10);
}

/// What the lookups that wait were asked for.
fn asked_for(lookups: &Lookups) -> Vec<String> {
    lookups.lock().unwrap().iter().map(|(job, _)| job.typed.clone()).collect()
}

/// Only what the owner types is looked up (#2886 review). egui asks every recipient line for its
/// suggestions each frame, with the last name on the line as the word, whether the line has the
/// keyboard or not: the names Reply All put in Cc and Bcc went to Microsoft Graph though nobody
/// typed them, and took the place of what To asked for.
#[test]
fn a_line_nobody_types_in_asks_the_organisation_nothing() {
    let (mut app, a, lookups, _) = app();
    app.autosave = false;
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    app.execute("mail.new", json!({"account": a})).unwrap();
    // As a Reply All fills them in: nobody typed these, and the last of each line is the word
    // its list would be asked for.
    app.execute("compose.set", json!({"cc": "Bea Adams <bea@example.org>; Carol Jones", "bcc": "Dave Smith"})).unwrap();
    let compose = app.session.compose_id().unwrap();
    let mut h = window(app);
    h.run_steps(6);
    // (The account's sign-in is tried for it, with nothing typed: it covers it.)
    assert_eq!(asked_for(&lookups), [""]);
    answer(&lookups, Ok(Vec::new()), Renewal { tokens: Some(token("people-access")), ..Default::default() });
    h.run_steps(2);
    // Nothing typed, however long, and no line has the keyboard (the message has recipients
    // already, as a reply has, so its To wasn't given it): nobody is asked about Carol Jones or
    // Dave Smith.
    assert!(h.ctx.memory(|m| m.focused().is_none()));
    pause(&mut h);
    assert_eq!(asked_for(&lookups), Vec::<String>::new(), "nothing was typed");
    // A name typed in To is the one asked for: the lines below it don't put theirs in its place.
    let to = crate::compose::header_id(compose, "to");
    h.ctx.memory_mut(|m| m.request_focus(to));
    h.run_steps(2);
    h.event(egui::Event::Text("ade".into()));
    h.run_steps(4);
    pause(&mut h);
    assert_eq!(asked_for(&lookups), ["ade"]);
    answer(&lookups, Ok(Vec::new()), Renewal::default());
    h.run_steps(2);
    // Cc gets the keyboard, its cursor after the last name: that name stood there, and isn't
    // looked up for having the cursor at its end.
    let cc = crate::compose::header_id(compose, "cc");
    h.ctx.memory_mut(|m| m.request_focus(cc));
    h.run_steps(4);
    assert!(h.ctx.memory(|m| m.has_focus(cc)), "Cc has the keyboard");
    pause(&mut h);
    assert_eq!(asked_for(&lookups), Vec::<String>::new(), "a name that stood there");
    // Typed on, it is the owner's own: asked for as it now reads.
    h.event(egui::Event::Text("on".into()));
    h.run_steps(4);
    pause(&mut h);
    assert_eq!(asked_for(&lookups), ["Carol Joneson"]);
}

/// An answer that had all there were answers every longer name that starts with it, word by
/// word, whatever the case or the accents: typed on as one text against each word, a second
/// word hid everybody and was never asked for (#2886 review).
#[test]
fn a_whole_answer_covers_a_longer_name_word_by_word() {
    let (mut app, a, lookups, ctx) = app();
    turned_on(&mut app, &lookups, &ctx);
    assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ann", 1_000.0), 1);
    let anns = people(&[("Anna Maria Smith", "amsmith@example.org"), ("Ann Lee", "ann.lee@example.org"), ("Joanne Ford", "annie@example.org")]);
    answer(&lookups, Ok(anns.clone()), Renewal::default());
    app.drive_org_people_at(&ctx, 2_000.0);
    let names = |app: &MailApp, typed: &str| -> Vec<String> { app.org_people.found_for(a, typed).into_iter().map(|who| who.name).collect() };
    // A second word, a middle name passed over, the words the other way round, an address.
    assert_eq!(names(&app, "anna smith"), ["Anna Maria Smith"]);
    assert_eq!(names(&app, "Ann  L"), ["Ann Lee"]);
    assert_eq!(names(&app, "ann lee"), ["Ann Lee"]);
    assert_eq!(names(&app, "annie@ex"), ["Joanne Ford"]);
    assert_eq!(names(&app, "anna b"), Vec::<String>::new());
    // None of them is asked for: the answer for "ann" says who there is.
    for (n, typed) in ["anna smith", "ann l", "annie@ex", "anna b"].iter().enumerate() {
        assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, typed, 10_000.0 * (n + 1) as f64), 0, "{typed}");
    }
    // An accent left out, or put in, is the same name.
    assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "jos", 60_000.0), 1);
    answer(&lookups, Ok(people(&[("José Álvarez", "j.alvarez@example.org")])), Renewal::default());
    app.drive_org_people_at(&ctx, 61_000.0);
    for typed in ["jose", "josé", "jose alv", "JOSÉ ÁLV"] {
        assert_eq!(names(&app, typed), ["José Álvarez"], "{typed}");
    }
}

/// An answer that may go on answers only its own name: a longer one is asked for. Whether it
/// may is what Graph's answer said, not how many of it could be shown: five people of a page of
/// six, one of whom had no address, are not all there are (#2886 review).
#[test]
fn an_answer_that_may_go_on_covers_no_longer_name() {
    let (mut app, a, lookups, ctx) = app();
    turned_on(&mut app, &lookups, &ctx);
    assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "bea", 1_000.0), 1);
    let five: Vec<Address> = (0..5).map(|i| Address::new(format!("Bea {i}"), format!("bea{i}@example.org"))).collect();
    assert!(five.len() < MOST);
    answer_of(&lookups, Ok(five.clone()), true, Renewal::default());
    app.drive_org_people_at(&ctx, 2_000.0);
    assert_eq!(app.org_people.found_for(a, "bea"), five);
    // "beat" is somebody the first five may not have had: nothing is shown for it from them…
    assert!(app.org_people.found_for(a, "beat").is_empty());
    // …and it is asked for.
    assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "beat", 3_000.0), 1);
    assert_eq!(asked_for(&lookups), ["beat"]);
}

/// The fewest characters are counted on what is sent, and an answer is kept by it: the quotation
/// marks and backslashes that never go don't count, so `"An` sent two characters where three are
/// the least (#2886 review).
#[test]
fn the_fewest_characters_are_counted_on_what_is_sent() {
    let (mut app, a, lookups, ctx) = app();
    turned_on(&mut app, &lookups, &ctx);
    // (`İx` is two characters, and three in small letters, which is how the answers are kept.)
    for (n, typed) in ["\"An", "A\\n\"", " \"\"a ", "\\\\\\", "  an  ", "İx", "\"İx\""].iter().enumerate() {
        assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, typed, 10_000.0 * (n + 1) as f64), 0, "{typed:?}");
    }
    // A third character that is sent, and it is asked.
    assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "\"Ann", 100_000.0), 1);
    answer(&lookups, Ok(people(&[("Ann Lee", "ann.lee@example.org")])), Renewal::default());
    app.drive_org_people_at(&ctx, 102_000.0);
    // What sends the same is the same name: answered, and not asked again.
    for (n, typed) in ["ann", "ANN", "\"Ann\"", " an\\n "].iter().enumerate() {
        assert_eq!(app.org_people.found_for(a, typed).len(), 1, "{typed:?}");
        assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, typed, 110_000.0 + 10_000.0 * n as f64), 0, "{typed:?}");
    }
}

/// "Not now, later" is not a token gone bad: it is kept, and the account is left alone for as
/// long as Microsoft Graph asked, a minute at the least and a day at the most (#2886 review: the
/// wait was lost, the token dropped, and Graph asked again at once with a new one).
#[test]
fn a_busy_graph_is_left_alone_for_as_long_as_it_asks_and_the_token_is_kept() {
    const MINUTE: f64 = 60_000.0;
    const DAY: f64 = 86_400_000.0;
    for (wait, quiet) in [(Some(120), 120_000.0), (Some(5), MINUTE), (None, MINUTE), (Some(u32::MAX), DAY)] {
        let (mut app, a, lookups, ctx) = app();
        turned_on(&mut app, &lookups, &ctx);
        assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", 1_000.0), 1, "{wait:?}");
        let job = answer(&lookups, Err(Why::Busy(wait)), Renewal::default());
        assert!(matches!(job.access, Access::Held(_)), "{wait:?}");
        let at = 2_000.0;
        app.drive_org_people_at(&ctx, at);
        assert!(app.org_people.holds_token(a), "{wait:?}: the token is as good as it was");
        // Not before the time is up…
        assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", at + 1.0), 0, "{wait:?}");
        assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", at + quiet - PAUSE_MS - 10.0), 0, "{wait:?}");
        // …and then with the token it had.
        assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", at + quiet + 1.0), 1, "{wait:?}");
        let job = answer(&lookups, Ok(Vec::new()), Renewal::default());
        assert!(matches!(&job.access, Access::Held(token) if token == "people-access"), "{wait:?}");
    }
}

/// A token of the session that Graph says doesn't cover it goes, as one it doesn't take does:
/// the next lookup has one made, which is where the owner's page is found to be needed.
#[test]
fn a_held_token_that_may_not_look_people_up_is_dropped() {
    let (mut app, a, lookups, ctx) = app();
    turned_on(&mut app, &lookups, &ctx);
    assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", 1_000.0), 1);
    answer(&lookups, Err(Why::Forbidden), Renewal::default());
    app.drive_org_people_at(&ctx, 2_000.0);
    assert!(!app.org_people.holds_token(a));
    assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", 3_000.0), 1);
    let job = answer(&lookups, Err(Why::NoToken), Renewal { consent_needed: true, ..Default::default() });
    assert!(matches!(job.access, Access::Renew { .. }));
    app.drive_org_people_at(&ctx, 4_000.0);
    assert!(app.org_people.page_needed(a));
}

/// An account no sign-in is kept for can have no token made: the Options offer the owner's page
/// for it, and the status bar says so, where the choice used to stay on with nothing suggested
/// and nothing to press (#2886 review). Once it has signed in, it is asked as any other.
#[test]
fn an_account_with_no_sign_in_kept_is_offered_the_page() {
    let (mut app, a, lookups, ctx) = app_not_signed_in();
    let said = app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    assert_eq!(said["consentNeeded"], json!([]), "not known before it is tried");
    app.drive_org_people_at(&ctx, 0.0);
    assert_eq!(asked(&lookups), 0, "no token, and none to be had: nobody is asked");
    assert!(app.org_people.page_needed(a));
    assert!(status(&app).contains("File › Options › Mail"), "{}", status(&app));
    assert_eq!(app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap()["consentNeeded"], json!([a]));
    assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", 1_000.0), 0);
    // It signs in (for its mail, as it would anyway): the next name is asked for with that.
    app.seed_graph_token(a, Tokens { refresh: "first-refresh".into(), tenant: TENANT.into(), ..Default::default() });
    assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", 10_000.0), 1);
    let job = answer(&lookups, Ok(Vec::new()), Renewal { tokens: Some(token("people-access")), ..Default::default() });
    assert!(matches!(&job.access, Access::Renew { refresh, .. } if refresh == "first-refresh"));
    assert!(!app.org_people.page_needed(a));
    assert_eq!(app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap()["consentNeeded"], json!([]));
}

/// The pages the window opened, each with where its answer goes.
type Pages = Arc<Mutex<Vec<(SignInRequest, Sender<Result<Tokens, String>>)>>>;

/// `app` opens its sign-in pages here.
fn pages(app: &mut MailApp) -> Pages {
    let pages: Pages = Default::default();
    let capture = pages.clone();
    app.services.sign_in = Some(Box::new(move |request| {
        let (tx, rx) = mpsc::channel();
        capture.lock().unwrap().push((request, tx));
        rx
    }));
    pages
}

/// The page came back after the owner turned the choice off: its token is for nothing now. None
/// is kept, and nothing is said of suggestions that won't come (#2886 review).
#[test]
fn a_page_that_comes_back_after_the_choice_was_turned_off_brings_nothing() {
    let (mut app, a, _, _) = app();
    let pages = pages(&mut app);
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    app.execute("ui.connectPeople", json!({"account": a})).unwrap();
    app.execute("ui.suggestOrganisation", json!({"value": false})).unwrap();
    let (_, tx) = pages.lock().unwrap().remove(0);
    tx.send(Ok(token("page-access"))).unwrap();
    app.poll_sign_in();
    assert!(!app.org_people.holds_token(a));
    assert!(!status(&app).contains("will be suggested"), "{}", status(&app));
    // (Turned on again, it starts from nothing: the account's sign-in is tried as the first time.)
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    assert!(!app.org_people.holds_token(a));
}

/// The page is a sign-in of the account's user through this application: the grant the account
/// holds now, so a line that says its sign-in was forgotten goes, as after any other page of
/// Microsoft's (#2633; #2886 review: it stayed, and went on offering to remove MailCraft's access).
#[test]
fn the_page_for_people_is_a_sign_in_of_the_accounts() {
    let (mut app, a, _, _) = app();
    let pages = pages(&mut app);
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    app.execute("account.remove", json!({"id": a})).unwrap();
    assert_eq!(app.microsoft_removed.len(), 1, "removed: Microsoft keeps the sign-in");
    // Added again, and not signed in yet: the old grant may still be there.
    let again = app.execute("account.add", json!({"email": "ada@example.org", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(app.microsoft_removed.len(), 1, "added again, and not signed in");
    // The owner allows looking people up, on Microsoft's page, as that account.
    app.execute("ui.connectPeople", json!({"account": again})).unwrap();
    let (_, tx) = pages.lock().unwrap().remove(0);
    tx.send(Ok(Tokens { tenant: TENANT.into(), ..token("page-access") })).unwrap();
    app.poll_sign_in();
    assert!(app.org_people.holds_token(again));
    assert!(app.microsoft_removed.is_empty(), "signed in again, through the same application");
}

/// Not when what the page brought isn't kept: the choice was turned off meanwhile, and MailCraft
/// holds no more of that sign-in than before.
#[test]
fn a_page_whose_token_isnt_kept_leaves_the_line_about_a_forgotten_sign_in() {
    let (mut app, a, _, _) = app();
    let pages = pages(&mut app);
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    app.execute("account.remove", json!({"id": a})).unwrap();
    let again = app.execute("account.add", json!({"email": "ada@example.org", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    app.execute("ui.connectPeople", json!({"account": again})).unwrap();
    app.execute("ui.suggestOrganisation", json!({"value": false})).unwrap();
    let (_, tx) = pages.lock().unwrap().remove(0);
    tx.send(Ok(Tokens { tenant: TENANT.into(), ..token("page-access") })).unwrap();
    app.poll_sign_in();
    assert!(!app.org_people.holds_token(again));
    assert_eq!(app.microsoft_removed.len(), 1);
}

/// A sign-in Microsoft takes no more has no token made with it: the Options offer the owner's
/// page, and the status bar says so, where the account was only left alone a minute and tried
/// again, with nothing said and nothing to press (#2886 review). It is still tried again after
/// a while: once the account has signed in again, that is enough.
#[test]
fn a_sign_in_microsoft_takes_no_more_is_offered_the_page() {
    let (mut app, a, lookups, ctx) = app();
    app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
    app.drive_org_people_at(&ctx, 0.0);
    answer(&lookups, Err(Why::NoToken), Renewal { sign_in_refused: true, ..Default::default() });
    app.drive_org_people_at(&ctx, 10.0);
    assert!(app.org_people.page_needed(a));
    assert!(status(&app).contains("File › Options › Mail"), "{}", status(&app));
    assert_eq!(app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap()["consentNeeded"], json!([a]));
    // Left alone a while, as after any lookup that came to nothing…
    assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", 1_000.0), 0);
    // …and refused again then: still offered, and said once.
    app.status_msg = None;
    assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", 70_000.0), 1);
    answer(&lookups, Err(Why::NoToken), Renewal { sign_in_refused: true, ..Default::default() });
    app.drive_org_people_at(&ctx, 72_000.0);
    assert!(app.org_people.page_needed(a));
    assert_eq!(status(&app), "");
    // The account signs in again (for its mail, as it would anyway): that is enough.
    app.seed_graph_token(a, Tokens { refresh: "second-refresh".into(), tenant: TENANT.into(), ..Default::default() });
    assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", 140_000.0), 1);
    let job = answer(&lookups, Ok(Vec::new()), Renewal { tokens: Some(token("people-access")), ..Default::default() });
    assert!(matches!(&job.access, Access::Renew { refresh, .. } if refresh == "second-refresh"));
    app.drive_org_people_at(&ctx, 142_000.0);
    assert!(!app.org_people.page_needed(a));
}

/// A token made for the very lookup that Graph then refuses goes, as one of the session's does,
/// and the account is left alone a while: another made the same way would be no better (#2886
/// review: it was kept, and tried once more before it went).
#[test]
fn a_token_made_for_a_lookup_that_graph_refuses_is_not_kept() {
    for why in [Why::TokenRefused, Why::Forbidden] {
        let (mut app, a, lookups, ctx) = app();
        app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
        app.drive_org_people_at(&ctx, 0.0);
        let job = answer(&lookups, Err(why), Renewal { tokens: Some(token("made-for-it")), ..Default::default() });
        assert!(matches!(job.access, Access::Renew { .. }), "{why:?}");
        app.drive_org_people_at(&ctx, 10.0);
        assert!(!app.org_people.holds_token(a), "{why:?}");
        // Left alone a while…
        assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", 1_000.0), 0, "{why:?}");
        // …and then another is made: that one is not used again.
        assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", 70_000.0), 1, "{why:?}");
        let job = answer(&lookups, Ok(Vec::new()), Renewal::default());
        assert!(matches!(job.access, Access::Renew { .. }), "{why:?}");
    }
}

/// A lookup that was under way when the owner's page came back went with the sign-in before: its
/// answer is dropped, where it said once more that the page is needed just after the owner had
/// agreed on it, or put its own token in the place of the page's (#2886 review). The name is
/// asked for again, with what the page brought.
#[test]
fn a_lookup_under_way_when_the_page_comes_back_is_dropped() {
    let stale = [
        Renewal { consent_needed: true, ..Default::default() },
        Renewal { sign_in_refused: true, ..Default::default() },
        Renewal { tokens: Some(token("made-before-the-page")), ..Default::default() },
    ];
    for (n, renewal) in stale.into_iter().enumerate() {
        let (mut app, a, lookups, ctx) = app();
        let pages = pages(&mut app);
        app.execute("ui.suggestOrganisation", json!({"value": true})).unwrap();
        app.drive_org_people_at(&ctx, 0.0);
        assert_eq!(asked(&lookups), 1, "{n}: the account's sign-in is being tried");
        // The owner agrees on the page before that has answered.
        app.execute("ui.connectPeople", json!({"account": a})).unwrap();
        let (_, tx) = pages.lock().unwrap().remove(0);
        tx.send(Ok(token("page-access"))).unwrap();
        app.poll_sign_in();
        assert!(app.org_people.holds_token(a), "{n}");
        // Now it answers, for the sign-in as it was.
        let found = if renewal.tokens.is_some() { Ok(Vec::new()) } else { Err(Why::NoToken) };
        answer(&lookups, found, renewal);
        app.drive_org_people_at(&ctx, 10.0);
        assert!(!app.org_people.page_needed(a), "{n}: the page was agreed to");
        assert!(status(&app).contains("will be suggested"), "{n}: {}", status(&app));
        assert_eq!(typed_and_paused(&mut app, &lookups, &ctx, a, "ada", 1_000.0), 1, "{n}");
        let job = answer(&lookups, Ok(Vec::new()), Renewal::default());
        assert!(matches!(&job.access, Access::Held(token) if token == "page-access"), "{n}");
    }
}
