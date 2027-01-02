// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Grammar from LanguageTool on this computer in the composer (#954): off until turned on, a late
//! answer dropped, a failure said and asked again later, and a suggestion put in as one step of
//! undo only while the text is the one checked. A stand-in host answers: no server is spoken to.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use mailcraft_model::grammar::{Failure, Found, GrammarJob, Problem};
use serde_json::json;

use crate::grammar::{self, Note, QUIET, RETRY};
use crate::{MailApp, Services, UiState};

type Asked = Arc<Mutex<Vec<(GrammarJob, Sender<Result<Found, Failure>>)>>>;

/// A window whose host hands every check to the test, which answers it when it likes.
fn window() -> (MailApp, Asked) {
    let asked: Asked = Default::default();
    let kept = asked.clone();
    let services = Services {
        grammar: Some(Box::new(move |job| {
            let (tx, rx) = channel();
            kept.lock().unwrap().push((job, tx));
            rx
        })),
        ..Default::default()
    };
    let mut app = MailApp::new(mailcraft_engine::Session::at(mailcraft_engine::sample::mailbox(0, 0), 0, 0), services);
    app.autosave = false;
    (app, asked)
}

/// One frame at `time` seconds: what the composer would underline.
fn frame(app: &mut MailApp, ctx: &egui::Context, time: f64) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut out = ctx.run_ui(egui::RawInput { time: Some(time), ..Default::default() }, |ui| problems = grammar::tick(app, ui.ctx()));
    // (Nothing is drawn: the fonts' first upload goes nowhere.)
    out.textures_delta.clear();
    problems
}

fn body(app: &MailApp) -> String {
    app.session.compose.as_ref().unwrap().body.plain()
}

fn thiss() -> Problem {
    Problem { from: 0, to: 5, message: "Possible spelling mistake found.".into(), replacements: vec!["This".into(), "Thus".into()], rule: "R".into() }
}

#[test]
fn it_is_off_until_the_owner_turns_it_on_and_older_settings_read_it_as_off() {
    assert!(!UiState::default().grammar_local);
    let older: UiState = serde_json::from_value(json!({"checkSpellingAsYouType": true})).unwrap();
    assert!(!older.grammar_local);
    for odd in [json!("yes"), json!(1), json!(null), json!({"on": true})] {
        let read: UiState = serde_json::from_value(json!({"grammarLocal": odd})).unwrap();
        assert!(!read.grammar_local, "{odd}");
    }
    let on: UiState = serde_json::from_value(json!({"grammarLocal": true})).unwrap();
    assert!(on.grammar_local);

    let (mut app, asked) = window();
    let ctx = egui::Context::default();
    app.execute("mail.new", json!({})).unwrap();
    app.execute("compose.set", json!({"body": "Thiss is mine."})).unwrap();
    for time in [0.0, 5.0, 10.0] {
        assert!(frame(&mut app, &ctx, time).is_empty());
    }
    assert!(asked.lock().unwrap().is_empty(), "nothing is asked while it is off");
    assert_eq!(grammar::note(&app), None);
}

#[test]
fn the_switch_is_a_command() {
    let (mut app, _asked) = window();
    assert_eq!(app.execute("ui.grammar", json!({})).unwrap(), json!({"local": false, "available": true}));
    assert_eq!(app.execute("ui.grammar", json!({"local": true})).unwrap()["local"], json!(true));
    assert!(app.ui.grammar_local);
    assert!(app.execute("ui.grammar", json!({"local": "yes"})).is_err());
    assert!(app.ui.grammar_local, "a refused change changes nothing");
    let saved = serde_json::to_value(&app.ui).unwrap();
    assert_eq!(saved["grammarLocal"], json!(true));
}

#[test]
fn the_text_is_asked_about_once_it_rests_and_a_late_answer_is_dropped() {
    let (mut app, asked) = window();
    let ctx = egui::Context::default();
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    app.execute("mail.new", json!({})).unwrap();
    app.execute("compose.set", json!({"body": "Thiss is mine."})).unwrap();
    assert!(frame(&mut app, &ctx, 10.0).is_empty());
    assert!(asked.lock().unwrap().is_empty(), "not while it may still be typed");
    assert!(frame(&mut app, &ctx, 10.0 + QUIET).is_empty());
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert!(asked[0].0.text.starts_with("Thiss is mine."), "{:?}", asked[0].0.text);
        assert_eq!(asked[0].0.language, "en", "the interface's language when there is no spelling language");
    }
    // Written on while the check is out: its answer comes late, for text that is no more.
    app.execute("compose.set", json!({"body": "Thiss is mine, all of it."})).unwrap();
    let (_, late) = asked.lock().unwrap().remove(0);
    late.send(Ok(Found { problems: vec![Problem { from: 6, to: 14, ..thiss() }], partial: false })).unwrap();
    assert!(frame(&mut app, &ctx, 11.2).is_empty(), "the late answer is dropped");
    assert!(!grammar::asked(&app));
    assert!(frame(&mut app, &ctx, 11.3).is_empty());
    assert!(asked.lock().unwrap().is_empty(), "the new text rests first");
    frame(&mut app, &ctx, 11.2 + QUIET);
    let (job, answer) = asked.lock().unwrap().remove(0);
    assert!(job.text.starts_with("Thiss is mine, all of it."));
    answer.send(Ok(Found { problems: vec![thiss()], partial: false })).unwrap();
    assert_eq!(frame(&mut app, &ctx, 13.0), vec![thiss()]);
    assert_eq!(frame(&mut app, &ctx, 20.0), vec![thiss()], "kept while the text is the same, and not asked again");
    assert!(asked.lock().unwrap().is_empty());
    // Changed again: nothing is shown of the old answer.
    app.execute("compose.set", json!({"body": "Hello."})).unwrap();
    assert!(frame(&mut app, &ctx, 21.0).is_empty());
}

#[test]
fn a_suggestion_replaces_the_words_as_one_step_of_undo() {
    let (mut app, asked) = window();
    let ctx = egui::Context::default();
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    app.execute("mail.new", json!({})).unwrap();
    app.execute("compose.set", json!({"body": "Thiss is mine."})).unwrap();
    frame(&mut app, &ctx, 0.0);
    frame(&mut app, &ctx, QUIET);
    let (_, answer) = asked.lock().unwrap().remove(0);
    answer.send(Ok(Found { problems: vec![thiss()], partial: false })).unwrap();
    let problems = frame(&mut app, &ctx, 2.0);
    assert!(grammar::menu_at(&app, &problems, 5).is_none(), "past its end");
    let menu = grammar::menu_at(&app, &problems, 2).unwrap();
    assert!(grammar::apply(&mut app, &ctx, &menu, "This"));
    assert!(body(&app).starts_with("This is mine."), "{}", body(&app));
    app.execute("compose.undo", json!({})).unwrap();
    assert!(body(&app).starts_with("Thiss is mine."), "one step: {}", body(&app));
}

#[test]
fn a_suggestion_chosen_after_the_text_changed_changes_nothing() {
    let (mut app, asked) = window();
    let ctx = egui::Context::default();
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    app.execute("mail.new", json!({})).unwrap();
    app.execute("compose.set", json!({"body": "Thiss is mine."})).unwrap();
    frame(&mut app, &ctx, 0.0);
    frame(&mut app, &ctx, QUIET);
    let (_, answer) = asked.lock().unwrap().remove(0);
    answer.send(Ok(Found { problems: vec![thiss()], partial: false })).unwrap();
    let problems = frame(&mut app, &ctx, 2.0);
    let menu = grammar::menu_at(&app, &problems, 0).unwrap();
    // Text elsewhere changes: the same words at the same place are still not the text checked.
    app.execute("compose.select", json!({"from": 13})).unwrap();
    app.execute("compose.type", json!({"text": "!"})).unwrap();
    let before = body(&app);
    assert!(!grammar::apply(&mut app, &ctx, &menu, "This"));
    assert_eq!(body(&app), before);
    // And the words themselves changed: nothing either.
    app.execute("compose.set", json!({"body": "Thus is mine."})).unwrap();
    assert!(!grammar::apply(&mut app, &ctx, &menu, "This"));
    assert!(body(&app).starts_with("Thus is mine."));
}

#[test]
fn a_failed_check_is_said_and_asked_again_later() {
    let (mut app, asked) = window();
    let ctx = egui::Context::default();
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    app.execute("mail.new", json!({})).unwrap();
    app.execute("compose.set", json!({"body": "Thiss is mine."})).unwrap();
    frame(&mut app, &ctx, 0.0);
    frame(&mut app, &ctx, QUIET);
    let (_, answer) = asked.lock().unwrap().remove(0);
    answer.send(Err(Failure::NoServer)).unwrap();
    assert!(frame(&mut app, &ctx, 2.0).is_empty());
    assert_eq!(grammar::note(&app), Some(Note::Failed(Failure::NoServer)));
    assert!(!grammar::note_text(Note::Failed(Failure::NoServer)).is_empty());
    frame(&mut app, &ctx, 2.0 + RETRY - 1.0);
    assert!(asked.lock().unwrap().is_empty(), "not before it is time");
    frame(&mut app, &ctx, 2.0 + RETRY);
    let (_, answer) = asked.lock().unwrap().remove(0);
    // A host that went away is no server either; the composer never waits on it.
    drop(answer);
    assert!(frame(&mut app, &ctx, 2.5 + RETRY).is_empty());
    assert_eq!(grammar::note(&app), Some(Note::Failed(Failure::NoServer)));
    frame(&mut app, &ctx, 3.0 + 2.0 * RETRY);
    let (_, answer) = asked.lock().unwrap().remove(0);
    answer.send(Ok(Found { problems: vec![thiss()], partial: false })).unwrap();
    assert_eq!(frame(&mut app, &ctx, 4.0 + 2.0 * RETRY), vec![thiss()]);
    assert_eq!(grammar::note(&app), None, "said no more once a check went through");
}

#[test]
fn a_reply_with_its_original_in_the_text_is_never_asked_about() {
    let (mut app, asked) = window();
    let ctx = egui::Context::default();
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    let id = app.session.mailbox.messages.values().find(|m| m.subject == "RE: Release checklist").unwrap().id;
    app.execute("mail.reply", json!({"id": id})).unwrap();
    for time in [0.0, 5.0, 50.0] {
        assert!(frame(&mut app, &ctx, time).is_empty());
    }
    assert!(asked.lock().unwrap().is_empty());
    assert!(matches!(grammar::note(&app), Some(Note::Paused(_))));
}

#[test]
fn the_language_follows_the_messages_spelling_language() {
    let (mut app, asked) = window();
    let ctx = egui::Context::default();
    app.services.spelling = Some(Box::new(crate::spelling::BundledChecker));
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    app.execute("mail.new", json!({})).unwrap();
    app.execute("compose.set", json!({"body": "Colour me impressed."})).unwrap();
    let chosen = crate::compose::editor::id(&app).with("spelling-language");
    ctx.data_mut(|d| d.insert_temp(chosen, "en_GB".to_string()));
    frame(&mut app, &ctx, 0.0);
    frame(&mut app, &ctx, QUIET);
    assert_eq!(asked.lock().unwrap()[0].0.language, "en-GB");
    // The built-in dictionary's language is US English.
    ctx.data_mut(|d| d.insert_temp(chosen, mailcraft_spell::EN_US_TAG.to_string()));
    let (_, answer) = asked.lock().unwrap().remove(0);
    answer.send(Ok(Found::default())).unwrap();
    frame(&mut app, &ctx, 3.0);
    assert!(asked.lock().unwrap().is_empty(), "the language changed: it rests first");
    frame(&mut app, &ctx, 3.0 + QUIET);
    assert_eq!(asked.lock().unwrap()[0].0.language, "en-US");
}

type Window = egui_kittest::Harness<'static, MailApp>;

/// "Thiss is mine." being written in a window drawn in full ([`drawn_with`]).
fn drawn(problem: Problem, spelling: bool) -> Window {
    drawn_with("Thiss is mine.", problem, spelling)
}

/// `text`, which begins "Thiss is mine.", being written in a window drawn in full, with `spelling`
/// or without, and `problem` found in it.
fn drawn_with(text: &str, problem: Problem, spelling: bool) -> Window {
    let (mut app, asked) = window();
    if spelling {
        app.services.spelling = Some(Box::new(crate::spelling::BundledChecker));
    }
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    app.execute("mail.new", json!({})).unwrap();
    app.execute("compose.set", json!({"body": text})).unwrap();
    let mut harness =
        egui_kittest::Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
            |ui, app: &mut MailApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    harness.run_steps(2);
    // Answer the check once it is asked, as a host on its thread would.
    let mut answered = false;
    for _ in 0..200 {
        if let Some((job, answer)) = asked.lock().unwrap().pop() {
            assert!(job.text.starts_with("Thiss is mine."), "{:?}", job.text);
            answer.send(Ok(Found { problems: vec![problem.clone()], partial: false })).unwrap();
            answered = true;
            break;
        }
        harness.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(answered, "the text was asked about");
    harness.run_steps(3);
    harness
}

/// Where characters `from` to `to` of the body, on one line, are in the window.
fn place(h: &Window, from: usize, to: usize) -> egui::Rect {
    use crate::compose::editor::{Which, caret_rect};
    let body = h.state().hit.rect("composeBody", 0).expect("the body is drawn");
    let caret = |pos| caret_rect(&h.ctx, h.state(), Which::Message, pos).translate(body.min.to_vec2());
    caret(from).union(caret(to))
}

/// The straight lines in grammar's blue painted in the last frame on the row `words` are on, from
/// left to right.
fn underlines(h: &Window, words: egui::Rect) -> Vec<(f32, f32)> {
    fn add(shape: &egui::Shape, ink: egui::Color32, out: &mut Vec<[egui::Pos2; 2]>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| add(s, ink, out)),
            egui::Shape::LineSegment { points, stroke } if stroke.color == ink => out.push(*points),
            _ => {}
        }
    }
    let mut lines = Vec::new();
    let ink = crate::theme::Tokens::get(&h.ctx).blue;
    h.output().shapes.iter().for_each(|s| add(&s.shape, ink, &mut lines));
    let row = words.y_range().expand(3.0);
    lines.iter().filter(|[a, b]| a.y == b.y && row.contains(a.y)).map(|[a, b]| (a.x, b.x)).collect()
}

#[test]
fn the_composer_underlines_what_was_found() {
    let mut h = drawn(thiss(), false);
    let words = place(&h, 0, 5);
    // What was painted, not what was meant to be: the two lines under "Thiss", and nothing else.
    let lines = underlines(&h, words);
    assert_eq!(lines.len(), 2, "{lines:?}");
    for (left, right) in lines {
        assert!((left - words.min.x).abs() < 1.5 && (right - words.max.x).abs() < 1.5, "{left} to {right} under {words:?}");
    }
    h.state_mut().execute("ui.grammar", json!({"local": false})).unwrap();
    h.run_steps(2);
    assert_eq!(underlines(&h, words), [], "none once it is off");
}

fn right_click(h: &mut Window, pos: egui::Pos2) {
    h.event(egui::Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
}

/// A problem in "Thiss" whose suggestion spelling doesn't have.
fn both() -> Problem {
    Problem { message: "Say which one.".into(), replacements: vec!["That one".into()], ..thiss() }
}

#[test]
fn a_word_both_checks_mark_offers_spellings_items_and_then_grammars() {
    use egui_kittest::kittest::Queryable;
    let mut h = drawn(both(), true);
    let at = place(&h, 0, 5).center();
    right_click(&mut h, at);
    let spelling = h.get_by_label("Add to Dictionary").rect();
    let said = h.get_by_label("Say which one.").rect();
    let suggestion = h.get_by_label("That one").rect();
    assert!(spelling.max.y <= said.min.y && said.max.y <= suggestion.min.y, "{spelling:?} {said:?} {suggestion:?}");
    h.get_by_label("That one").click();
    h.run_steps(3);
    assert!(body(h.state()).starts_with("That one is mine."), "{}", body(h.state()));
    h.state_mut().execute("compose.undo", json!({})).unwrap();
    assert!(body(h.state()).starts_with("Thiss is mine."), "one step: {}", body(h.state()));
    // Spelling's own items still do what they do.
    h.run_steps(3);
    right_click(&mut h, at);
    h.get_by_label("Ignore All").click();
    h.run_steps(3);
    assert!(body(h.state()).starts_with("Thiss is mine."));
    right_click(&mut h, at);
    assert!(h.query_by_label("Ignore All").is_none(), "spelling has nothing more to say of it");
}

#[test]
fn escape_from_a_grammar_suggestion_gives_the_text_the_keyboard_back() {
    use egui_kittest::kittest::Queryable;
    let mut h = drawn(both(), false);
    let at = place(&h, 0, 5).center();
    right_click(&mut h, at);
    h.get_by_label("That one").focus();
    h.run_steps(2);
    let id = crate::compose::editor::id(h.state());
    assert!(!h.ctx.memory(|m| m.has_focus(id)), "the suggestion has it");
    for pressed in [true, false] {
        h.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
    assert!(h.query_by_label("That one").is_none(), "the menu is shut");
    assert!(h.ctx.memory(|m| m.has_focus(id)));
}

#[test]
fn words_too_long_to_replace_are_explained_with_nothing_to_choose() {
    use egui_kittest::kittest::Queryable;
    use mailcraft_model::rich::MAX_FIND;
    for (length, offered) in [(MAX_FIND, true), (MAX_FIND + 1, false)] {
        let problem = Problem { to: length, message: "Say it shorter.".into(), replacements: vec![String::new()], ..thiss() };
        let text = format!("Thiss is mine. {}", "na ".repeat(100));
        let mut h = drawn_with(&text, problem, false);
        let at = place(&h, 0, 5).center();
        right_click(&mut h, at);
        assert!(h.query_by_label("Say it shorter.").is_some(), "{length}: what was found is said");
        assert_eq!(h.query_by_label("Remove these words").is_some(), offered, "{length}");
        assert_eq!(h.query_by_label("No grammar suggestions").is_some(), !offered, "{length}");
        if offered {
            let before = body(h.state()).chars().count();
            h.get_by_label("Remove these words").click();
            h.run_steps(3);
            assert_eq!(body(h.state()).chars().count(), before - length, "what is offered works");
        }
    }
}

#[test]
fn what_any_host_answers_is_held_to_the_text() {
    let (mut app, asked) = window();
    let ctx = egui::Context::default();
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    app.execute("mail.new", json!({})).unwrap();
    app.execute("compose.set", json!({"body": "Thiss is mine."})).unwrap();
    frame(&mut app, &ctx, 0.0);
    frame(&mut app, &ctx, QUIET);
    let (job, answer) = asked.lock().unwrap().remove(0);
    let length = job.text.chars().count();
    let wild = vec![
        Problem { from: 6, to: 8, ..thiss() },
        Problem { from: 3, to: 3, ..thiss() },
        Problem { from: 0, to: length + 1, ..thiss() },
        Problem { from: usize::MAX - 1, to: usize::MAX, ..thiss() },
        thiss(),
        Problem { from: 4, to: 7, ..thiss() },
    ];
    answer.send(Ok(Found { problems: wild, partial: false })).unwrap();
    let kept: Vec<(usize, usize)> = frame(&mut app, &ctx, 2.0).iter().map(|p| (p.from, p.to)).collect();
    assert_eq!(kept, [(0, 5), (6, 8)]);
}

#[test]
fn a_failure_holds_only_for_the_text_it_was_for() {
    let (mut app, asked) = window();
    let ctx = egui::Context::default();
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    app.execute("mail.new", json!({})).unwrap();
    // A is checked.
    app.execute("compose.set", json!({"body": "Thiss is mine."})).unwrap();
    frame(&mut app, &ctx, 0.0);
    frame(&mut app, &ctx, QUIET);
    let (_, answer) = asked.lock().unwrap().remove(0);
    answer.send(Ok(Found { problems: vec![thiss()], partial: false })).unwrap();
    assert_eq!(frame(&mut app, &ctx, 2.0), vec![thiss()]);
    // B fails.
    app.execute("compose.set", json!({"body": "Thiss is yours."})).unwrap();
    frame(&mut app, &ctx, 3.0);
    frame(&mut app, &ctx, 3.0 + QUIET);
    let (_, answer) = asked.lock().unwrap().remove(0);
    answer.send(Err(Failure::NoServer)).unwrap();
    frame(&mut app, &ctx, 4.5);
    assert_eq!(grammar::note(&app), Some(Note::Failed(Failure::NoServer)));
    // Back to A (as Undo would): its answer, and nothing said of B's failure.
    app.execute("compose.set", json!({"body": "Thiss is mine."})).unwrap();
    assert_eq!(frame(&mut app, &ctx, 5.0), vec![thiss()]);
    assert_eq!(grammar::note(&app), None);
    // C is new: B's failure doesn't hold it back for the retry time, only until it rests.
    app.execute("compose.set", json!({"body": "Thiss is ours."})).unwrap();
    frame(&mut app, &ctx, 6.0);
    assert_eq!(grammar::note(&app), None);
    frame(&mut app, &ctx, 6.0 + QUIET);
    assert_eq!(asked.lock().unwrap().len(), 1, "asked well before {RETRY} s");
}

#[test]
fn a_host_gone_away_while_the_text_changed_holds_nothing_back() {
    let (mut app, asked) = window();
    let ctx = egui::Context::default();
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    app.execute("mail.new", json!({})).unwrap();
    app.execute("compose.set", json!({"body": "Thiss is mine."})).unwrap();
    frame(&mut app, &ctx, 0.0);
    frame(&mut app, &ctx, QUIET);
    app.execute("compose.set", json!({"body": "Thiss is yours."})).unwrap();
    drop(asked.lock().unwrap().remove(0));
    frame(&mut app, &ctx, 1.5);
    assert_eq!(grammar::note(&app), None, "the failure was for text that is no more");
    frame(&mut app, &ctx, 1.5 + QUIET);
    assert_eq!(asked.lock().unwrap().len(), 1);
}

/// The text of what was written in one mailbox, and a check of it still out, go with that mailbox.
#[test]
fn nothing_of_a_check_outlives_its_mailbox() {
    let (mut app, asked) = window();
    let ctx = egui::Context::default();
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    app.execute("mail.new", json!({})).unwrap();
    app.execute("compose.set", json!({"body": "Thiss is mine."})).unwrap();
    frame(&mut app, &ctx, 0.0);
    frame(&mut app, &ctx, QUIET);
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert!(!app.grammar.is_empty());
    let other = app.session.mailbox.clone();
    app.session.replace_mailbox(other, None);
    app.drop_secrets_if_replaced();
    assert!(app.grammar.is_empty());
}

#[test]
fn a_message_never_has_two_checks_out() {
    let (mut app, asked) = window();
    let ctx = egui::Context::default();
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    app.execute("mail.new", json!({})).unwrap();
    app.execute("compose.set", json!({"body": "Thiss is mine."})).unwrap();
    frame(&mut app, &ctx, 0.0);
    frame(&mut app, &ctx, QUIET);
    assert_eq!(asked.lock().unwrap().len(), 1);
    // Emptied while it is out, written again: still waits for the first.
    app.execute("compose.set", json!({"body": ""})).unwrap();
    frame(&mut app, &ctx, 2.0);
    app.execute("compose.set", json!({"body": "Thiss is yours."})).unwrap();
    frame(&mut app, &ctx, 3.0);
    frame(&mut app, &ctx, 3.0 + 2.0 * QUIET);
    assert_eq!(asked.lock().unwrap().len(), 1, "no second check beside the first");
    // Turned off and on again: still the same one out.
    app.execute("ui.grammar", json!({"local": false})).unwrap();
    frame(&mut app, &ctx, 6.0);
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    frame(&mut app, &ctx, 7.0);
    frame(&mut app, &ctx, 7.0 + 2.0 * QUIET);
    assert_eq!(asked.lock().unwrap().len(), 1);
    // Its answer comes, for text that is no more: dropped, and the text as it is is asked about.
    let (_, answer) = asked.lock().unwrap().remove(0);
    answer.send(Ok(Found { problems: vec![thiss()], partial: false })).unwrap();
    assert!(frame(&mut app, &ctx, 10.0).is_empty());
    frame(&mut app, &ctx, 10.0 + QUIET);
    let (job, _) = asked.lock().unwrap().remove(0);
    assert!(job.text.starts_with("Thiss is yours."));
}

#[test]
fn a_long_note_in_a_narrow_composer_is_given_all_its_lines() {
    use egui::vec2;
    let (mut app, _asked) = window();
    app.execute("ui.grammar", json!({"local": true})).unwrap();
    let id = app.session.mailbox.messages.values().find(|m| m.subject == "RE: Release checklist").unwrap().id;
    app.execute("mail.reply", json!({"id": id})).unwrap();
    let size = vec2(760.0, 600.0);
    let mut harness = egui_kittest::Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(size).build_ui_state(
        |ui, app: &mut MailApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    harness.run_steps(6);
    assert!(matches!(grammar::note(harness.state()), Some(Note::Paused(_))));
    let note = harness.state().hit.rect("composeGrammarNote", 0).expect("the note is drawn");
    let body = harness.state().hit.rect("composeBody", 0);
    assert!(note.height() > 20.0, "wrapped onto more than one line here: {note:?}");
    assert!(note.max.y <= size.y, "its last line is in the window: {note:?}");
    if let Some(body) = body {
        assert!(body.min.y < note.min.y);
    }
}
