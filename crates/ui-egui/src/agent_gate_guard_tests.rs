// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Keys and clicks on their way to where the owner was working don't answer an agent's question
//! while they keep coming (#2233). The question asks for the main window to come forward, and the
//! system then gives it the keyboard, the owner having done nothing: keys meant for a message
//! (Shift+Tab back to Subject, a word and a space; an Enter for a new line) would reach the
//! question, whose buttons Tab reaches and Space presses, and on which Enter and Escape say no. So
//! for a second once the question is on the screen, after it comes forward or its window gets the
//! keyboard, and after each key or click that may have come meanwhile, none of its buttons, Don't
//! with the yes, can be pressed or takes the keyboard, and Enter and Escape don't say no. After a
//! second with no key or click, the keys that answered it before do again.
//!
//! Frames are 1/60 s apart on the harness's own clock, which is the clock the hold is kept by:
//! [`PAST_THE_HOLD`] frames are a little more than its second, and the keys that keep coming come
//! half a second apart. A frame can be made to begin late ([`late_frame`]), and frames can be drawn
//! only when the window asks for them, as the system's event loop draws them ([`frames_until`]).
//!
//! A question that waited behind another (two agents ask at once) and comes up with less than ten
//! seconds left has ten from then, so that the hold doesn't take all its time, and no question
//! runs out later than five seconds before the control channel stops waiting for its answer,
//! whether the window is drawn or not. Questions run out by the clock the control channel waits
//! by (`crate::control::clock_ms`), not egui's: those tests give [`crate::agent_gate::expire`]
//! the time (or [`crate::agent_gate::expire_unshown`], as the main window's `logic` does while it
//! isn't drawn), and move it on with egui's ([`steps_on_both_clocks`]). That clock is stopped in
//! each test ([`window`]) and goes on only as the test moves it, so when a question was asked is
//! known exactly, however long the test takes. Nor by the wall clock: the computer's clock set
//! back or on doesn't move when a question runs out (the clocks moved with `crate::move_clocks`,
//! read by the frames themselves).

use std::sync::mpsc::Receiver;
use std::time::Duration;

use egui::{Event, Key, Modifiers, PointerButton, ViewportId};
use serde_json::{Value, json};

use crate::people_view::testing::{self, Window};

/// A little more than the second the question is held, in frames.
const PAST_THE_HOLD: usize = 66;

/// Five recipients at two organisations other than the owner's (Lumen): a send to them is warned
/// about and offers Move to Bcc (#509).
const OUTSIDERS: &str =
    "a.one@brightfield.example; b.two@brightfield.example; c.three@brightfield.example; d.four@corvid.example; e.five@corvid.example";

/// The sample mailbox with a message being written to `to`, and the clock questions run out by
/// stopped where it is (`crate::stop_clock`).
fn window(to: &str) -> Window {
    crate::stop_clock();
    let mut h = testing::window("view.mail");
    let app = h.state_mut();
    let _ = app.execute("ui.dismissReminder", json!({"all": true}));
    app.execute("mail.new", json!({"to": to, "subject": "Half written"})).unwrap();
    h.run_steps(3);
    h
}

/// An agent asks for `command` (allowed nothing in advance): the question comes up and is drawn.
fn agent(h: &mut Window, command: &str, params: Value) -> Receiver<Value> {
    let (req, rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
    let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
    h.run_steps(2);
    assert_eq!(h.state().asking.len(), 1, "{command} waits for the owner");
    rx
}

/// A message of the mailbox that isn't a draft.
fn received(h: &Window) -> u64 {
    h.state().session.mailbox.messages.values().find(|m| !m.draft).map(|m| m.id).unwrap()
}

/// What the owner does: a key with its modifiers, or a click on the question's button.
#[derive(Clone, Copy, Debug)]
enum Act {
    Key(Key, Modifiers),
    Click(&'static str),
}

const TAB: Act = Act::Key(Key::Tab, Modifiers::NONE);
const SHIFT_TAB: Act = Act::Key(Key::Tab, Modifiers::SHIFT);
const SPACE: Act = Act::Key(Key::Space, Modifiers::NONE);
const LEFT: Act = Act::Key(Key::ArrowLeft, Modifiers::NONE);
const ENTER: Act = Act::Key(Key::Enter, Modifiers::NONE);
const ESCAPE: Act = Act::Key(Key::Escape, Modifiers::NONE);

/// A click where the pointer already is: no pause before it, as one on its way would come.
fn click(h: &mut Window, at: egui::Pos2) {
    press_and_release(h, at);
    h.step();
}

/// [`click`] up to the frame that brings the release, where what it pressed acts.
fn press_and_release(h: &mut Window, at: egui::Pos2) {
    h.input_mut().events.push(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.input_mut().events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
}

fn act(h: &mut Window, acts: &[Act]) {
    for a in acts {
        match *a {
            Act::Key(key, modifiers) => {
                for pressed in [true, false] {
                    h.input_mut().events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
                }
                h.run_steps(2);
            }
            Act::Click(button) => {
                let at = h.state().hit.rect(button, 0).unwrap_or_else(|| panic!("the question has no {button}")).center();
                click(h, at);
            }
        }
    }
}

/// The owner types on, as into a message: a word and a space, half a second apart, for `seconds`.
fn typing(h: &mut Window, seconds: usize) {
    for _ in 0..seconds * 2 {
        h.input_mut().events.push(Event::Text("word".into()));
        act(h, &[SPACE]);
        h.run_steps(30 - 3);
    }
}

/// What the question got: no answer yet, the owner's no, or their yes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Got {
    Nothing,
    No,
    Yes,
}

fn got(h: &Window, rx: &Receiver<Value>) -> Got {
    match rx.try_recv() {
        Err(_) => {
            assert_eq!(h.state().asking.len(), 1, "an unanswered question is still up");
            Got::Nothing
        }
        Ok(v) if v["ok"] == true => Got::Yes,
        Ok(v) => {
            assert!(v["error"].as_str().is_some_and(|e| e.contains("the owner said no")), "{v}");
            Got::No
        }
    }
}

/// The ways keys pressed a button of a send question as soon as it came up, or said no to it (the
/// reviews of #2774): what each does with the question once the owner has had it in front of them
/// for a second, as before. The hold stops only keys that come within a second of each other:
/// after a quiet second, Shift+Tab gives the keyboard to the yes, the last button, and Space,
/// Shift+Enter or Cmd+Return press it; Enter and Escape say no, and so does a click on Don't.
const SEQUENCES: [(&str, &[Act], Got); 11] = [
    ("Space", &[SPACE], Got::Nothing),
    ("Tab Space", &[TAB, SPACE], Got::No),
    ("Tab Tab Space", &[TAB, TAB, SPACE], Got::Yes),
    ("Shift+Tab Space", &[SHIFT_TAB, SPACE], Got::Yes),
    ("Tab ArrowLeft Space", &[TAB, LEFT, SPACE], Got::Yes),
    ("a click on Send", &[Act::Click("agentYes")], Got::Yes),
    ("Shift+Tab Shift+Enter", &[SHIFT_TAB, Act::Key(Key::Enter, Modifiers::SHIFT)], Got::Yes),
    ("Shift+Tab Cmd+Enter", &[SHIFT_TAB, Act::Key(Key::Enter, Modifiers::COMMAND)], Got::Yes),
    ("Enter", &[ENTER], Got::No),
    ("Escape", &[ESCAPE], Got::No),
    ("a click on Don't", &[Act::Click("agentNo")], Got::No),
];

/// The owner is writing a message when the agent asks to send another: what they type and click
/// next was on its way to their message, and answers nothing, neither yes nor no. Once they have
/// had the question in front of them for a second, the same keys and clicks do what they did
/// before.
#[test]
fn keys_and_clicks_on_their_way_dont_answer_an_agents_question() {
    for (how, acts, then) in SEQUENCES {
        let mut h = window("someone@example.org");
        let rx = agent(&mut h, "compose.send", json!({}));
        act(&mut h, acts);
        assert_eq!(got(&h, &rx), Got::Nothing, "{how}, as the question comes up");
        h.run_steps(PAST_THE_HOLD);
        act(&mut h, acts);
        assert_eq!(got(&h, &rx), then, "{how}, a second later");
    }
}

/// Every button that says yes, whatever the question is about: Send (Send Anyway when the send is
/// warned about), Move to Bcc, Delete and Allow. A click on it or a key as the question comes up
/// answers nothing; a click a second later is the owner's yes. (Don't is held the same way:
/// [`dont_is_held_as_the_yes_is`].)
#[test]
fn no_button_that_says_yes_can_be_pressed_as_the_question_comes_up() {
    let cases: [(&str, &str, &str, fn(&Window) -> Value); 5] = [
        ("Send", "someone@example.org", "compose.send", |_| json!({})),
        ("Send Anyway", OUTSIDERS, "compose.send", |_| json!({})),
        ("Move to Bcc", OUTSIDERS, "compose.send", |_| json!({})),
        ("Delete", "someone@example.org", "mail.deletePermanently", |h| json!({"ids": [received(h)]})),
        ("Allow", "someone@example.org", "junk.add", |_| json!({"list": "safe", "entry": "friend@example.org"})),
    ];
    for (yes, to, command, params) in cases {
        let button = if yes == "Move to Bcc" { "agentBcc" } else { "agentYes" };
        for acts in [&[Act::Click(button)][..], &[SHIFT_TAB, SPACE], &[TAB, TAB, SPACE]] {
            let mut h = window(to);
            let params = params(&h);
            let rx = agent(&mut h, command, params);
            let q = &h.state().asking[0];
            let label = match crate::agent_gate::verbs(q.class, command).0 {
                _ if crate::send_warnings::offers_bcc(&q.warnings) && button == "agentBcc" => "Move to Bcc",
                _ if !q.warnings.is_empty() => "Send Anyway",
                label => label,
            };
            assert_eq!(label, yes, "the question has the button");
            act(&mut h, acts);
            assert_eq!(got(&h, &rx), Got::Nothing, "{yes} {acts:?}, as the question comes up");
            h.run_steps(PAST_THE_HOLD);
            act(&mut h, &[Act::Click(button)]);
            assert_eq!(got(&h, &rx), Got::Yes, "{yes}, clicked a second later");
        }
    }
}

/// The owner types on without looking: as long as keys keep coming, the yes stays held, however
/// long ago the question came up. So do clicks. A second without either, and it can be pressed.
#[test]
fn keys_and_clicks_that_keep_coming_keep_the_yes_held() {
    let mut h = window("someone@example.org");
    let rx = agent(&mut h, "compose.send", json!({}));
    typing(&mut h, 3);
    act(&mut h, &[SHIFT_TAB, SPACE]);
    assert_eq!(got(&h, &rx), Got::Nothing, "typed on for three seconds, then Shift+Tab and a space");
    h.run_steps(PAST_THE_HOLD);
    act(&mut h, &[SHIFT_TAB, SPACE]);
    assert_eq!(got(&h, &rx), Got::Yes);

    let mut h = window("someone@example.org");
    let rx = agent(&mut h, "compose.send", json!({}));
    for _ in 0..6 {
        act(&mut h, &[Act::Click("agentYes")]);
        h.run_steps(30 - 4);
    }
    assert_eq!(got(&h, &rx), Got::Nothing, "clicked on Send every half second for three seconds");
    h.run_steps(PAST_THE_HOLD);
    act(&mut h, &[Act::Click("agentYes")]);
    assert_eq!(got(&h, &rx), Got::Yes);
}

/// The owner copies, cuts or pastes while the yes is held. The window gets those shortcuts (Cmd+C,
/// Cmd+X, Cmd+V, and the keys that are the same elsewhere) as a copy, cut or paste and not as a key
/// (egui-winit, and `paste_keys` under Wayland), and they keep the yes held as a key does, as does
/// text from an input method. With nothing pressed, Shift+Tab and a space just after the first
/// second say yes; after any of these half-way through it, they answer nothing, and a second later
/// they say yes.
#[test]
fn copy_cut_and_paste_keep_the_yes_held_too() {
    let a = |pressed| Event::Key { key: Key::A, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let picture = std::sync::Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::WHITE));
    let cases: [(&str, Vec<Event>, Got); 7] = [
        ("nothing", vec![], Got::Yes),
        ("a key", vec![a(true), a(false)], Got::Nothing),
        ("a paste", vec![Event::Paste("pasted".into())], Got::Nothing),
        ("a picture pasted", vec![Event::PasteImage(picture)], Got::Nothing),
        ("a copy", vec![Event::Copy], Got::Nothing),
        ("a cut", vec![Event::Cut], Got::Nothing),
        ("text from an input method", vec![Event::Ime(egui::ImeEvent::Commit("語".into()))], Got::Nothing),
    ];
    for (how, events, then) in cases {
        let mut h = window("someone@example.org");
        let rx = agent(&mut h, "compose.send", json!({}));
        h.run_steps(30);
        h.input_mut().events.extend(events);
        h.step();
        h.run_steps(33);
        act(&mut h, &[SHIFT_TAB, SPACE]);
        assert_eq!(got(&h, &rx), then, "{how} half-way through the second, then Shift+Tab and a space just after it");
        if then == Got::Nothing {
            h.run_steps(PAST_THE_HOLD);
            act(&mut h, &[SHIFT_TAB, SPACE]);
            assert_eq!(got(&h, &rx), Got::Yes, "{how}, then Shift+Tab and a space a second later");
        }
    }
}

/// When the window draws its next frame of itself, with no input, on egui's clock: when the last
/// one asked for it (egui's delay for the system's event loop), at once being a sixtieth of a
/// second later. None when it waits for input.
fn next_frame_due(h: &Window) -> Option<f64> {
    let delay = h.output().viewport_output.get(&ViewportId::ROOT)?.repaint_delay;
    (delay < Duration::from_secs(60)).then(|| h.ctx.input(|i| i.time) + delay.as_secs_f64().max(1.0 / 60.0))
}

/// The frames the window draws of itself, each when the last one asked for it, before `until`;
/// when they were drawn.
fn frames_until(h: &mut Window, until: f64) -> Vec<f64> {
    let mut drawn = Vec::new();
    while let Some(at) = next_frame_due(h).filter(|at| *at < until) {
        h.input_mut().time = Some(at);
        h.step();
        drawn.push(at);
        assert!(drawn.len() < 600, "the window keeps asking for frames");
    }
    drawn
}

/// The owner presses `key` at `at`, and the frames it asks for follow, up to `until`.
fn key_at(h: &mut Window, at: f64, key: Act, until: f64) {
    let Act::Key(key, modifiers) = key else { panic!("a key, not {key:?}") };
    h.input_mut().time = Some(at);
    for pressed in [true, false] {
        h.input_mut().events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
    }
    h.step();
    frames_until(h, until);
}

/// The window draws a frame only when input comes or one was asked for, as the system's event loop
/// has it (egui_kittest draws one each step, so the other tests can't tell). The question asks for
/// the frame after the one that drew it, where its second starts, then for one when the second is
/// up, then for none. Without the last, the yes would stay dimmed, and each key after a pause would
/// come in a frame that began while it held, and hold it again. With it, Tab, Tab and a space after
/// a pause say yes.
#[test]
fn the_question_asks_for_the_frames_that_start_and_end_its_second() {
    let mut h = window("someone@example.org");
    let (req, rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "compose.send", "params": {}}));
    let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
    let drawn_at = h.ctx.input(|i| i.time) + 1.0 / 60.0;
    h.input_mut().time = Some(drawn_at);
    h.step();
    assert_eq!(h.state().asking.len(), 1, "compose.send waits for the owner");
    let next = next_frame_due(&h);
    assert!(next.is_some_and(|at| at <= drawn_at + 1.0 / 60.0 + 1e-9), "the frame that drew the question asks for the next at once: {next:?}");
    let frames: Vec<f64> = frames_until(&mut h, drawn_at + 3.0).iter().map(|at| at - drawn_at).collect();
    for (at, key) in [(3.0, TAB), (3.3, TAB), (3.6, SPACE)] {
        key_at(&mut h, drawn_at + at, key, drawn_at + at + 0.3);
    }
    h.input_mut().time = None;
    assert_eq!(got(&h, &rx), Got::Yes, "Tab, Tab and a space two seconds after the second was up (frames drawn at {frames:?})");
    assert!(frames.iter().any(|at| (1.0..1.1).contains(at)), "a frame is drawn as the second is up: {frames:?}");
    assert!(frames.iter().all(|at| *at < 1.1), "and none after it, with nothing pressed: {frames:?}");
}

/// The question comes up over Tasks while the owner types on: a Space, alone or in the frame of an
/// Escape, doesn't tick off the task selected under it. Once the question is answered it does.
#[test]
fn keys_on_their_way_leave_the_tasks_under_the_question() {
    let mut h = testing::window("view.tasks");
    let task = h.state().session.mailbox.tasks.values().find(|t| !t.is_complete()).unwrap().id;
    h.state_mut().execute("tasks.select", json!({"id": task})).unwrap();
    h.run_steps(2);
    let complete = |h: &Window| h.state().session.mailbox.task(task).unwrap().is_complete();
    let message = received(&h);
    let rx = agent(&mut h, "mail.deletePermanently", json!({"ids": [message]}));
    for keys in [&[SPACE][..], &[ESCAPE, SPACE]] {
        late_frame(&mut h, 1.0 / 60.0, keys);
        assert_eq!((got(&h, &rx), complete(&h)), (Got::Nothing, false), "{keys:?}");
    }
    crate::agent_gate::answer(h.state_mut(), false);
    h.run_steps(3);
    act(&mut h, &[SPACE]);
    assert!(complete(&h), "the list has its keys again");
}

/// The same over the Calendar with a time picked, where typing starts a new appointment: what was
/// typed under the question isn't in the one begun after it.
#[test]
fn words_on_their_way_make_no_appointment_under_the_question() {
    let mut h = testing::window("view.calendar");
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.run_steps(2);
    act(&mut h, &[Act::Key(Key::ArrowDown, Modifiers::NONE)]);
    let made = |h: &Window| -> Vec<String> {
        h.state().session.mailbox.events.values().filter(|e| e.title.contains("word")).map(|e| e.title.clone()).collect()
    };
    let word = |h: &mut Window| {
        h.input_mut().events.push(Event::Text("word".into()));
        h.run_steps(4);
    };
    let message = received(&h);
    let rx = agent(&mut h, "mail.deletePermanently", json!({"ids": [message]}));
    word(&mut h);
    assert_eq!(got(&h, &rx), Got::Nothing);
    crate::agent_gate::answer(h.state_mut(), false);
    h.run_steps(3);
    assert!(made(&h).is_empty(), "{:?}", made(&h));
    word(&mut h);
    act(&mut h, &[ENTER]);
    assert_eq!(made(&h), ["word"]);
}

/// The main window gets the keyboard, or loses it, as the system tells egui.
fn focused(h: &mut Window, focused: bool) {
    h.input_mut().focused = focused;
    h.input_mut().events.push(Event::WindowFocused(focused));
    h.step();
}

/// One frame that begins `late` seconds after the last, as when the window was busy (requests of
/// the control channel handled in that frame): what came in meanwhile comes in it, at once.
fn late_frame(h: &mut Window, late: f64, acts: &[Act]) {
    let time = h.ctx.input(|i| i.time) + late;
    h.input_mut().time = Some(time);
    for a in acts {
        let Act::Key(key, modifiers) = *a else { panic!("a late frame brings keys, not {a:?}") };
        for pressed in [true, false] {
            h.input_mut().events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
        }
    }
    h.step();
    h.input_mut().time = None;
    h.run_steps(2);
}

/// The question has been up a while in a main window without the keyboard (the owner was in
/// another program, or in a message window). When the main window gets the keyboard, the yes is
/// held again: what the owner types next was meant for where they were. (An agent's `ui.focus`,
/// which it may send while its question is up, gives the main window the keyboard the same way.)
#[test]
fn the_yes_is_held_again_when_the_main_window_gets_the_keyboard() {
    let mut h = window("someone@example.org");
    focused(&mut h, false);
    let rx = agent(&mut h, "compose.send", json!({}));
    h.run_steps(3 * 60);
    focused(&mut h, true);
    act(&mut h, &[SHIFT_TAB, SPACE]);
    assert_eq!(got(&h, &rx), Got::Nothing, "Shift+Tab and a space as the main window gets the keyboard");
    act(&mut h, &[Act::Click("agentYes")]);
    assert_eq!(got(&h, &rx), Got::Nothing, "and a click on Send");
    h.run_steps(PAST_THE_HOLD);
    act(&mut h, &[Act::Click("agentYes")]);
    assert_eq!(got(&h, &rx), Got::Yes);
}

/// The main window is minimized, or back on screen, as the system tells egui.
fn minimized(h: &mut Window, minimized: bool) {
    h.input_mut().viewports.entry(ViewportId::ROOT).or_default().minimized = Some(minimized);
    h.step();
}

/// The question came up while the main window was minimized, and was up a while. When the main
/// window is back on screen and asked to come forward for it, the yes is held again.
#[test]
fn the_yes_is_held_again_when_the_question_comes_forward() {
    let mut h = window("someone@example.org");
    minimized(&mut h, true);
    let rx = agent(&mut h, "compose.send", json!({}));
    h.run_steps(3 * 60);
    minimized(&mut h, false);
    act(&mut h, &[SHIFT_TAB, SPACE]);
    assert_eq!(got(&h, &rx), Got::Nothing, "Shift+Tab and a space as the main window comes forward");
    h.run_steps(PAST_THE_HOLD);
    act(&mut h, &[SHIFT_TAB, SPACE]);
    assert_eq!(got(&h, &rx), Got::Yes);
}

/// The ways the question comes up, or takes the keyboard, as the owner types on where they were
/// working: what the owner presses next was on its way there. Each brings up a send question and
/// gives back its answer.
const ON_THEIR_WAY: [(&str, fn(&mut Window) -> Receiver<Value>); 4] = [
    ("as the question comes up", |h| agent(h, "compose.send", json!({}))),
    ("after typing on for three seconds", |h| {
        let rx = agent(h, "compose.send", json!({}));
        typing(h, 3);
        rx
    }),
    ("as the main window gets the keyboard", |h| {
        focused(h, false);
        let rx = agent(h, "compose.send", json!({}));
        h.run_steps(3 * 60);
        focused(h, true);
        rx
    }),
    ("as the main window comes forward", |h| {
        minimized(h, true);
        let rx = agent(h, "compose.send", json!({}));
        h.run_steps(3 * 60);
        minimized(h, false);
        rx
    }),
];

/// The owner is writing a message, or is in another program, when the agent's question comes up
/// and takes the keyboard: an Enter for a new line, or an Escape to close a list, was on its way
/// there. It doesn't say no, and the question stays up, as it does for a key that would say yes.
/// The same key in the same frame as the keyboard comes to the main window doesn't either. Once
/// the owner has had the question in front of them for a second with no key or click, Enter and
/// Escape say no.
#[test]
fn an_enter_or_escape_on_its_way_doesnt_say_no() {
    for key in [Key::Enter, Key::Escape] {
        let press = Act::Key(key, Modifiers::NONE);
        for (how, comes_up) in ON_THEIR_WAY {
            let mut h = window("someone@example.org");
            let rx = comes_up(&mut h);
            act(&mut h, &[press]);
            assert_eq!(got(&h, &rx), Got::Nothing, "{key:?} {how}");
            h.run_steps(PAST_THE_HOLD);
            act(&mut h, &[press]);
            assert_eq!(got(&h, &rx), Got::No, "{key:?} {how}, then a second later");
        }
        // The keyboard comes to the main window in the frame that brings the key.
        let mut h = window("someone@example.org");
        focused(&mut h, false);
        let rx = agent(&mut h, "compose.send", json!({}));
        h.run_steps(3 * 60);
        h.input_mut().focused = true;
        h.input_mut().events.push(Event::WindowFocused(true));
        act(&mut h, &[press]);
        assert_eq!(got(&h, &rx), Got::Nothing, "{key:?} in the frame the main window gets the keyboard");
        h.run_steps(PAST_THE_HOLD);
        act(&mut h, &[press]);
        assert_eq!(got(&h, &rx), Got::No, "{key:?} a second after the main window got the keyboard");
        // Pressed half a second after the main window got the keyboard, and brought by a frame that
        // begins a second late.
        let mut h = window("someone@example.org");
        focused(&mut h, false);
        let rx = agent(&mut h, "compose.send", json!({}));
        h.run_steps(3 * 60);
        focused(&mut h, true);
        h.run_steps(30);
        late_frame(&mut h, 1.0, &[press]);
        assert_eq!(got(&h, &rx), Got::Nothing, "{key:?} brought by a frame a second late");
        h.run_steps(PAST_THE_HOLD);
        act(&mut h, &[press]);
        assert_eq!(got(&h, &rx), Got::No, "{key:?} a second after the late frame");
    }
}

/// Half-way through the second, the owner presses Enter or Escape, meant for where they were
/// working. It says nothing, and holds the question a second more, as any key does: just after
/// the first second, Shift+Tab and a space, a click on Don't, and the same key again, answer
/// nothing; a second later they answer as before. With nothing pressed half-way through, the same
/// key just after the first second says no.
#[test]
fn a_stray_enter_or_escape_holds_the_question_again() {
    for key in [Key::Enter, Key::Escape] {
        let press = Act::Key(key, Modifiers::NONE);
        let mut h = window("someone@example.org");
        let rx = agent(&mut h, "compose.send", json!({}));
        h.run_steps(30 + 2);
        h.run_steps(33);
        act(&mut h, &[press]);
        assert_eq!(got(&h, &rx), Got::No, "{key:?} just after the first second, with nothing pressed before it");
        let thens: [(&str, &[Act], Got); 3] = [
            ("Shift+Tab and a space", &[SHIFT_TAB, SPACE], Got::Yes),
            ("a click on Don't", &[Act::Click("agentNo")], Got::No),
            ("the same key", &[press], Got::No),
        ];
        for (then, acts, later) in thens {
            let mut h = window("someone@example.org");
            let rx = agent(&mut h, "compose.send", json!({}));
            h.run_steps(30);
            act(&mut h, &[press]);
            assert_eq!(got(&h, &rx), Got::Nothing, "{key:?} half-way through the second");
            h.run_steps(33);
            act(&mut h, acts);
            assert_eq!(got(&h, &rx), Got::Nothing, "{key:?} half-way through the second, then {then} just after it");
            h.run_steps(PAST_THE_HOLD);
            act(&mut h, acts);
            assert_eq!(got(&h, &rx), later, "{key:?} half-way through the second, then {then} a second later");
        }
    }
}

/// With frames drawn only when the window asks for one, as the system's event loop draws them,
/// Enter and Escape say no once the question has been on the screen for a second with no key or
/// click, with nothing else pressed first: the frame drawn as the second is up lets them through.
/// So they do a second after a stray one half-way through, which held the question again.
#[test]
fn enter_and_escape_say_no_after_a_quiet_second() {
    for key in [Key::Enter, Key::Escape] {
        let press = Act::Key(key, Modifiers::NONE);
        for stray in [false, true] {
            let mut h = window("someone@example.org");
            let (req, rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "compose.send", "params": {}}));
            let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
            let drawn_at = h.ctx.input(|i| i.time) + 1.0 / 60.0;
            h.input_mut().time = Some(drawn_at);
            h.step();
            assert_eq!(h.state().asking.len(), 1, "compose.send waits for the owner");
            let mut frames: Vec<f64> = frames_until(&mut h, drawn_at + 0.5).iter().map(|at| at - drawn_at).collect();
            if stray {
                key_at(&mut h, drawn_at + 0.5, press, drawn_at + 0.5);
                assert_eq!(got(&h, &rx), Got::Nothing, "{key:?} half-way through the second");
            }
            frames.extend(frames_until(&mut h, drawn_at + 2.5).iter().map(|at| at - drawn_at));
            key_at(&mut h, drawn_at + 2.5, press, drawn_at + 2.8);
            h.input_mut().time = None;
            let how = if stray { "after a stray one half-way through the second" } else { "with nothing pressed" };
            assert_eq!(got(&h, &rx), Got::No, "{key:?} {how}, two and a half seconds after the question came up (frames drawn at {frames:?})");
            let up = if stray { 0.5 + 1.0 } else { 1.0 / 60.0 + 1.0 };
            assert!(frames.iter().any(|at| (up - 0.001..up + 0.1).contains(at)), "{key:?} {how}: a frame is drawn as the second is up: {frames:?}");
        }
    }
}

/// Don't, the question's default answer, is held as the yes is: a click on it that was on its way
/// to where the owner was working (as the question comes up, after typing on, as the main window
/// gets the keyboard or comes forward), or clicks on it that keep coming, answer nothing. A click
/// on it a second later is the owner's no.
#[test]
fn dont_is_held_as_the_yes_is() {
    let dont = Act::Click("agentNo");
    for (how, comes_up) in ON_THEIR_WAY {
        let mut h = window("someone@example.org");
        let rx = comes_up(&mut h);
        act(&mut h, &[dont]);
        assert_eq!(got(&h, &rx), Got::Nothing, "a click on Don't {how}");
        h.run_steps(PAST_THE_HOLD);
        act(&mut h, &[dont]);
        assert_eq!(got(&h, &rx), Got::No, "a click on Don't {how}, then a second later");
    }
    let mut h = window("someone@example.org");
    let rx = agent(&mut h, "compose.send", json!({}));
    for _ in 0..6 {
        act(&mut h, &[dont]);
        h.run_steps(30 - 4);
    }
    assert_eq!(got(&h, &rx), Got::Nothing, "clicked on Don't every half second for three seconds");
    h.run_steps(PAST_THE_HOLD);
    act(&mut h, &[dont]);
    assert_eq!(got(&h, &rx), Got::No);
}

/// The owner says no to one question with Enter or Escape, and the next comes up at once: the same
/// key pressed again was for the first, and doesn't say no to the next. A second later it does.
#[test]
fn a_no_to_one_question_doesnt_carry_to_the_next() {
    for key in [Key::Enter, Key::Escape] {
        let press = Act::Key(key, Modifiers::NONE);
        let mut h = window("someone@example.org");
        let first = agent(&mut h, "junk.add", json!({"list": "safe", "entry": "friend@example.org"}));
        let message = received(&h);
        let (req, next) =
            crate::control::ControlRequest::new("engine.execute", json!({"command": "mail.deletePermanently", "params": {"ids": [message]}}));
        let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
        h.run_steps(PAST_THE_HOLD);
        act(&mut h, &[press]);
        assert_eq!(got(&h, &first), Got::No, "{key:?} on the first question");
        act(&mut h, &[press]);
        assert_eq!(got(&h, &next), Got::Nothing, "{key:?} again: the next question doesn't take the key meant for the first");
        h.run_steps(PAST_THE_HOLD);
        act(&mut h, &[press]);
        assert_eq!(got(&h, &next), Got::No, "{key:?} a second later");
    }
}

/// The owner answers one question with a click, on Don't or on the yes, and the next comes up in
/// the frame after (it was waiting, or is asked just then). In that frame the question's layer is
/// still on top from the frame before, so an Enter or Escape pressed in it is the question's,
/// though the next one isn't on the screen yet. It says nothing: a question is held until it is on
/// the screen. A second later the same key says no.
#[test]
fn an_enter_or_escape_before_the_next_question_is_drawn_says_nothing() {
    let ask_next = |h: &mut Window| {
        let message = received(h);
        let (req, rx) =
            crate::control::ControlRequest::new("engine.execute", json!({"command": "mail.deletePermanently", "params": {"ids": [message]}}));
        let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
        rx
    };
    for key in [Key::Enter, Key::Escape] {
        let press = Act::Key(key, Modifiers::NONE);
        for (button, said) in [("agentNo", Got::No), ("agentYes", Got::Yes)] {
            for waiting in [true, false] {
                let how = if waiting { "waiting" } else { "asked just then" };
                let mut h = window("someone@example.org");
                let first = agent(&mut h, "junk.add", json!({"list": "safe", "entry": "friend@example.org"}));
                let next = waiting.then(|| ask_next(&mut h));
                h.run_steps(PAST_THE_HOLD);
                let at = h.state().hit.rect(button, 0).unwrap_or_else(|| panic!("the question has no {button}")).center();
                press_and_release(&mut h, at);
                assert_eq!(got(&h, &first), said, "a click on {button}");
                let next = next.unwrap_or_else(|| ask_next(&mut h));
                assert!(h.ctx.memory(|m| m.top_modal_layer()).is_some(), "the question's layer is still on top from the frame before");
                for pressed in [true, false] {
                    h.input_mut().events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
                }
                h.step();
                assert_eq!(got(&h, &next), Got::Nothing, "{key:?} in the frame after a click on {button}, the next question {how}");
                h.run_steps(PAST_THE_HOLD);
                act(&mut h, &[press]);
                assert_eq!(got(&h, &next), Got::No, "{key:?} a second later, after a click on {button}, the next question {how}");
            }
        }
    }
}

/// The window was busy while the owner pressed Shift+Tab and Space, during the hold, and the frame
/// that brings the two keys begins after the hold would have ended. They came while it held, so
/// they answer nothing. (The question had been up a while, so its yes is the last button that
/// could take the keyboard, where Shift+Tab goes.)
#[test]
fn keys_a_late_frame_brings_were_pressed_while_the_yes_was_held() {
    let mut h = window("someone@example.org");
    focused(&mut h, false);
    let rx = agent(&mut h, "compose.send", json!({}));
    h.run_steps(3 * 60);
    focused(&mut h, true);
    h.run_steps(30);
    late_frame(&mut h, 1.0, &[SHIFT_TAB, SPACE]);
    assert_eq!(got(&h, &rx), Got::Nothing, "Shift+Tab and a space, brought by a frame a second late");
    h.run_steps(PAST_THE_HOLD);
    act(&mut h, &[SHIFT_TAB, SPACE]);
    assert_eq!(got(&h, &rx), Got::Yes);
}

/// The frame that brought the question took most of a second (the agent's other requests were
/// handled in it, before it was drawn). The second is counted from when the question is on the
/// screen, so Tab, Tab and Space a moment later answer nothing.
#[test]
fn the_second_counts_from_when_the_question_is_on_the_screen() {
    let mut h = window("someone@example.org");
    let (req, rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "compose.send", "params": {}}));
    let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
    h.step();
    assert_eq!(h.state().asking.len(), 1, "compose.send waits for the owner");
    late_frame(&mut h, 0.9, &[]);
    h.run_steps(12);
    act(&mut h, &[TAB, TAB, SPACE]);
    assert_eq!(got(&h, &rx), Got::Nothing, "Tab, Tab and a space, 0.2 s after the question is on the screen");
    h.run_steps(PAST_THE_HOLD);
    act(&mut h, &[TAB, TAB, SPACE]);
    assert_eq!(got(&h, &rx), Got::Yes);
}

/// The owner says yes to one question with the keyboard, and the next comes up at once: the keys
/// that follow were for the first, and don't answer the next.
#[test]
fn a_yes_to_one_question_doesnt_carry_to_the_next() {
    let mut h = window("someone@example.org");
    let first = agent(&mut h, "junk.add", json!({"list": "safe", "entry": "friend@example.org"}));
    let message = received(&h);
    let (req, next) =
        crate::control::ControlRequest::new("engine.execute", json!({"command": "mail.deletePermanently", "params": {"ids": [message]}}));
    let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
    h.run_steps(PAST_THE_HOLD);
    act(&mut h, &[SHIFT_TAB, SPACE]);
    assert_eq!(got(&h, &first), Got::Yes);
    act(&mut h, &[SHIFT_TAB, SPACE]);
    assert_eq!(got(&h, &next), Got::Nothing, "the next question doesn't take the keys meant for the first");
    h.run_steps(PAST_THE_HOLD);
    act(&mut h, &[Act::Click("agentYes")]);
    assert_eq!(got(&h, &next), Got::Yes);
}

/// Two agents, each on a connection of its own, ask one just after the other: the first question
/// comes up, and the second waits behind it, asked a millisecond later. With the answers to come,
/// when each was asked, on the clock the questions run out by (`crate::control::clock_ms`, which
/// [`crate::agent_gate::expire`] is given, stopped in [`window`]).
fn two_agents(h: &mut Window) -> (Receiver<Value>, Receiver<Value>, f64, f64) {
    let (first, second, _, first_asked, asked) = two_agents_handed_over(h, 0.0);
    (first, second, first_asked, asked)
}

/// [`two_agents`], the control channel having handed the second request over `early` ms before the
/// window took it in (a busy window), and when it was made
/// ([`crate::control::ControlRequest::made`]).
fn two_agents_handed_over(h: &mut Window, early: f64) -> (Receiver<Value>, Receiver<Value>, f64, f64, f64) {
    let first = agent(h, "junk.add", json!({"list": "safe", "entry": "friend@example.org"}));
    let first_asked = crate::control::clock_ms();
    let message = received(h);
    crate::move_clocks(0.0, 1.0);
    let (mut req, second) =
        crate::control::ControlRequest::new("engine.execute", json!({"command": "mail.deletePermanently", "params": {"ids": [message]}}));
    req.made -= early;
    let made = req.made;
    let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
    let asked = crate::control::clock_ms();
    assert_eq!(h.state().asking.len(), 2, "the second question waits behind the first");
    (first, second, made, first_asked, asked)
}

/// The owner says no to the first of [`two_agents`]' questions, by a click on Don't once it has
/// been up a second.
fn no_to_the_first(h: &mut Window, first: &Receiver<Value>) {
    h.run_steps(PAST_THE_HOLD);
    let dont = h.state().hit.rect("agentNo", 0).expect("the first question has Don't").center();
    press_and_release(h, dont);
    assert_eq!(got(h, first), Got::No, "a click on Don't");
}

/// The agent's answer, if it has one: whether it says the question ran out.
fn ran_out(rx: &Receiver<Value>) -> Option<bool> {
    rx.try_recv().ok().map(|v| v["error"].as_str().is_some_and(|e| e.contains("didn't answer") && e.contains("in time")))
}

/// `frames` frames, with the questions' clock going on with egui's: `at` on it was `time` on
/// egui's. The frames read it themselves.
fn steps_on_both_clocks(h: &mut Window, (at, time): (f64, f64), frames: usize) {
    for _ in 0..frames {
        let now = at + (h.ctx.input(|i| i.time) - time) * 1000.0;
        crate::move_clocks(0.0, now - crate::control::clock_ms());
        h.step();
    }
}

/// A question that waited behind another comes up with less than a second left of the time it had
/// from when it was asked: the first ran out, or the owner said no to it just before it would
/// have. It is held for its first second on the screen, as any question is (#2233), and a second
/// after it came up it is still there for the owner to answer.
#[test]
fn a_question_that_comes_up_with_under_a_second_left_can_still_be_answered() {
    for ran_out in [true, false] {
        let how = if ran_out { "the first ran out" } else { "the owner said no to the first late" };
        let mut h = window("someone@example.org");
        let (first, second, first_asked, asked) = two_agents(&mut h);
        let at = if ran_out {
            first_asked + crate::agent_gate::WAIT_MS
        } else {
            no_to_the_first(&mut h, &first);
            asked + crate::agent_gate::WAIT_MS - 500.0
        };
        crate::agent_gate::expire(h.state_mut(), at);
        if ran_out {
            let said = first.try_recv().unwrap_or_default();
            assert!(said["error"].as_str().is_some_and(|e| e.contains("in time")), "{how}: {said}");
        }
        assert_eq!(h.state().asking.len(), 1, "{how}: the second comes up");
        let time = h.ctx.input(|i| i.time);
        steps_on_both_clocks(&mut h, (at, time), PAST_THE_HOLD);
        let ran = second.try_recv().ok();
        assert!(ran.is_none() && h.state().asking.len() == 1, "{how}: the second is still up a second after it came up, got {ran:?}");
        act(&mut h, &[Act::Click("agentYes")]);
        assert_eq!(got(&h, &second), Got::Yes, "{how}: a click on Delete a second after it came up");
    }
}

/// A question that waited behind another comes up with seven seconds left: the owner answered the
/// first late. It has ten from when it came up ([`crate::agent_gate::LEAST_MS`]): held for its
/// first second, it can be answered after it has been up seven and a half, and nobody's answer is
/// a no ten seconds after it came up, not before.
#[test]
fn a_question_that_comes_up_with_a_few_seconds_left_has_ten() {
    use crate::agent_gate::{LEAST_MS, WAIT_MS, expire};
    for answered in [true, false] {
        let mut h = window("someone@example.org");
        let (first, second, _, asked) = two_agents(&mut h);
        no_to_the_first(&mut h, &first);
        let at = asked + WAIT_MS - 7_000.0;
        expire(h.state_mut(), at);
        let time = h.ctx.input(|i| i.time);
        steps_on_both_clocks(&mut h, (at, time), PAST_THE_HOLD);
        expire(h.state_mut(), at + 7_500.0);
        assert_eq!(ran_out(&second), None, "seven and a half seconds after it came up, it is still up");
        if answered {
            act(&mut h, &[Act::Click("agentYes")]);
            assert_eq!(got(&h, &second), Got::Yes, "a click on Delete then");
        } else {
            expire(h.state_mut(), at + LEAST_MS - 1.0);
            assert_eq!(ran_out(&second), None, "just before ten seconds after it came up, it is still up");
            expire(h.state_mut(), at + LEAST_MS);
            assert_eq!(ran_out(&second), Some(true), "ten seconds after it came up, it has run out");
        }
    }
}

/// A question that comes up at once, or with most of its time left, runs out 50 seconds after it
/// was asked ([`crate::agent_gate::WAIT_MS`]): only one that comes up with little time left is
/// given more.
#[test]
fn a_question_that_comes_up_with_most_of_its_time_keeps_its_fifty_seconds() {
    use crate::agent_gate::{WAIT_MS, expire};
    for drawn in [false, true] {
        let how = if drawn { "drawn for a second first" } else { "before any frame" };
        let mut h = window("someone@example.org");
        let (req, rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "compose.send", "params": {}}));
        let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
        let asked = crate::control::clock_ms();
        assert_eq!(h.state().asking.len(), 1, "compose.send waits for the owner");
        if drawn {
            h.run_steps(PAST_THE_HOLD);
        }
        expire(h.state_mut(), asked + WAIT_MS - 1.0);
        assert_eq!(ran_out(&rx), None, "{how}: up from the start, still up just before 50 seconds after it was asked");
        expire(h.state_mut(), asked + WAIT_MS);
        assert_eq!(ran_out(&rx), Some(true), "{how}: up from the start, run out 50 seconds after it was asked");
    }
    // The owner answered the first ten seconds after the second was asked: the second comes up
    // with forty left, and keeps them.
    let mut h = window("someone@example.org");
    let (first, second, _, asked) = two_agents(&mut h);
    no_to_the_first(&mut h, &first);
    expire(h.state_mut(), asked + 10_000.0);
    expire(h.state_mut(), asked + WAIT_MS - 1.0);
    assert_eq!(ran_out(&second), None, "come up with forty seconds left, still up just before 50 seconds after it was asked");
    expire(h.state_mut(), asked + WAIT_MS);
    assert_eq!(ran_out(&second), Some(true), "come up with forty seconds left, run out 50 seconds after it was asked");
}

/// However late a question comes up, it runs out five seconds before the control channel stops
/// waiting for its answer ([`crate::agent_gate::LAST_MS`], from when the request was made and
/// handed over, not when the window took it in): the agent has the no, not a "timeout" with the
/// question still up. Here the second request was handed over three seconds before the window took
/// it in, and the second question comes up with half a second left.
#[test]
fn a_question_runs_out_before_the_control_channel_stops_waiting() {
    use crate::agent_gate::{LAST_MS, LEAST_MS, WAIT_MS, expire};
    let waits = crate::control::ANSWER_WAIT.as_secs_f64() * 1000.0;
    assert!(LAST_MS <= waits - 5_000.0, "{LAST_MS} ms, and the control channel waits {waits} ms");
    let mut h = window("someone@example.org");
    let (first, second, made, _, asked) = two_agents_handed_over(&mut h, 3_000.0);
    no_to_the_first(&mut h, &first);
    let at = asked + WAIT_MS - 500.0;
    assert!(at + LEAST_MS > made + LAST_MS, "ten seconds from when it comes up would be too late");
    expire(h.state_mut(), at);
    let time = h.ctx.input(|i| i.time);
    steps_on_both_clocks(&mut h, (at, time), PAST_THE_HOLD);
    expire(h.state_mut(), made + LAST_MS - 1.0);
    assert_eq!(ran_out(&second), None, "still up just before");
    expire(h.state_mut(), made + LAST_MS);
    assert_eq!(ran_out(&second), Some(true), "run out five seconds before the control channel stops waiting");
    assert!(h.state().asking.is_empty());
}

/// The window can take a request in some time after the control channel handed it over (a frame
/// can come late while the window is busy), and the 50 seconds count from then. A question still
/// runs out five seconds before the control channel stops waiting for its answer
/// ([`crate::agent_gate::LAST_MS`]): one up from the start, taken in twelve seconds late, whose 50
/// seconds would end two seconds after the control channel had answered "timeout"; and one that
/// waited behind another, handed over six seconds before the window took it in, that comes up with
/// five of its 50 seconds left.
#[test]
fn a_question_the_window_took_in_late_runs_out_before_the_control_channel_stops_waiting() {
    use crate::agent_gate::{LAST_MS, WAIT_MS, expire};
    // Up from the start: the message being written, which the agent asks to send.
    let mut h = window("someone@example.org");
    let (mut req, rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "compose.send", "params": {}}));
    req.made -= 12_000.0;
    let made = req.made;
    let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
    assert_eq!(h.state().asking.len(), 1, "compose.send waits for the owner");
    h.run_steps(PAST_THE_HOLD);
    expire(h.state_mut(), made + LAST_MS - 1.0);
    assert_eq!(ran_out(&rx), None, "up from the start: still up just before");
    expire(h.state_mut(), made + LAST_MS);
    assert_eq!(ran_out(&rx), Some(true), "up from the start: run out five seconds before the control channel stops waiting");
    // Behind another: the owner says no to the first with five seconds of the second's 50 left.
    let mut h = window("someone@example.org");
    let (first, second, made, _, asked) = two_agents_handed_over(&mut h, 6_000.0);
    no_to_the_first(&mut h, &first);
    let at = asked + WAIT_MS - 5_000.0;
    assert!(at < made + LAST_MS, "it comes up before the bound");
    expire(h.state_mut(), at);
    let time = h.ctx.input(|i| i.time);
    steps_on_both_clocks(&mut h, (at, time), PAST_THE_HOLD);
    expire(h.state_mut(), made + LAST_MS - 1.0);
    assert_eq!(ran_out(&second), None, "behind another: still up just before");
    expire(h.state_mut(), made + LAST_MS);
    assert_eq!(ran_out(&second), Some(true), "behind another: run out five seconds before the control channel stops waiting");
}

/// The computer's clock is set back half a minute while a question is up (by hand, or by the
/// network's time). The question still runs out 55 seconds after its request was made at the
/// latest ([`crate::agent_gate::LAST_MS`]), on the clock the control channel waits by
/// ([`crate::control::clock_ms`]): the agent has the no before the control channel answers
/// "timeout", and a yes can't run the command after it. The frames read the clocks themselves.
#[test]
fn a_question_runs_out_in_time_when_the_computers_clock_is_set_back() {
    let mut h = window("someone@example.org");
    let rx = agent(&mut h, "compose.send", json!({}));
    crate::move_clocks(-30_000.0, 0.0);
    h.step();
    assert_eq!(ran_out(&rx), None, "set back, it is still up");
    crate::move_clocks(crate::agent_gate::LAST_MS, crate::agent_gate::LAST_MS);
    h.step();
    assert_eq!(ran_out(&rx), Some(true), "55 seconds after its request was made, it has run out");
    assert!(h.state().asking.is_empty());
}

/// The computer's clock is set on a minute while a question is up: it doesn't run out then, and
/// the owner can still answer it.
#[test]
fn a_question_doesnt_run_out_early_when_the_computers_clock_is_set_on() {
    let mut h = window("someone@example.org");
    let rx = agent(&mut h, "compose.send", json!({}));
    h.run_steps(PAST_THE_HOLD);
    crate::move_clocks(60_000.0, 0.0);
    h.step();
    assert_eq!(ran_out(&rx), None, "set on a minute, it is still up");
    act(&mut h, &[Act::Click("agentYes")]);
    assert_eq!(got(&h, &rx), Got::Yes, "a click on Send then");
}

/// The window draws a frame only on input or when it asks for one: a question on the screen asks
/// for one when it runs out, so that nobody's answer is a no then, and reaches the agent before
/// the control channel stops waiting, even with nothing else going on.
#[test]
fn the_window_asks_for_a_frame_when_the_question_runs_out() {
    let mut h = window("someone@example.org");
    let (req, _rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "compose.send", "params": {}}));
    let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
    let drawn_at = h.ctx.input(|i| i.time) + 1.0 / 60.0;
    h.input_mut().time = Some(drawn_at);
    h.step();
    assert_eq!(h.state().asking.len(), 1, "compose.send waits for the owner");
    frames_until(&mut h, drawn_at + 3.0);
    let left = next_frame_due(&h).map(|at| at - h.ctx.input(|i| i.time));
    let wait = crate::agent_gate::WAIT_MS / 1000.0;
    assert!(left.is_some_and(|left| (left - wait).abs() < 1e-6), "a frame is asked for when it runs out, 50 s on: {left:?}");
}

/// While nothing of MailCraft's is on screen, eframe runs the main window's `logic` alone, and
/// questions run out there ([`crate::agent_gate::expire_unshown`]) as they do in the frame that
/// draws them, but none is given more time: the first, up from the start, runs out 50 seconds
/// after it was asked, and the second, which waited behind it and hasn't come up, is kept past its
/// own 50 seconds, up to 55 after its request was made, when it runs out. Drawn before then, it
/// comes up with what is left of those 55 and is held for its first second, as any question is,
/// and a click on Delete after that is a yes.
#[test]
fn questions_run_out_while_the_main_window_isnt_drawn_too() {
    use crate::agent_gate::{LAST_MS, WAIT_MS, expire, expire_unshown};
    for drawn in [false, true] {
        let how = if drawn { "drawn before its latest" } else { "never drawn" };
        let mut h = window("someone@example.org");
        let (first, second, made, first_asked, asked) = two_agents_handed_over(&mut h, 0.0);
        let ends = expire_unshown(h.state_mut(), first_asked + WAIT_MS);
        assert_eq!(ran_out(&first), Some(true), "{how}: the first has run out 50 seconds after it was asked");
        assert_eq!(ends, Some(made + LAST_MS), "{how}: the second hasn't come up, and runs out 55 seconds after its request was made");
        expire_unshown(h.state_mut(), asked + WAIT_MS);
        assert_eq!(ran_out(&second), None, "{how}: the second is kept past its own 50 seconds");
        if drawn {
            let at = asked + WAIT_MS + 1_000.0;
            assert!(at + 2_000.0 < made + LAST_MS, "it comes up with more than two seconds left");
            expire(h.state_mut(), at);
            let time = h.ctx.input(|i| i.time);
            steps_on_both_clocks(&mut h, (at, time), PAST_THE_HOLD);
            assert_eq!(ran_out(&second), None, "{how}: a second after it came up, it is still up");
            act(&mut h, &[Act::Click("agentYes")]);
            assert_eq!(got(&h, &second), Got::Yes, "{how}: a click on Delete then");
        } else {
            expire_unshown(h.state_mut(), made + LAST_MS - 1.0);
            assert_eq!(ran_out(&second), None, "{how}: the second is still kept just before");
            expire_unshown(h.state_mut(), made + LAST_MS);
            assert_eq!(ran_out(&second), Some(true), "{how}: the second has run out 55 seconds after its request was made");
            assert!(h.state().asking.is_empty());
        }
    }
}

/// A question that came to the front while nothing of MailCraft's was on screen is given more
/// time once it is drawn, not before: the owner is to have that time once they can see it. Here
/// the window, busy, took the first request in twelve seconds after it was handed over, so the
/// first runs out unseen 43 seconds after it was taken in, with the second's 50 seconds not up.
/// Drawn when they are, the second has until 55 seconds after its request was made, more than ten
/// from when it came to the front.
#[test]
fn a_question_that_came_up_unseen_has_more_time_from_when_it_is_drawn() {
    use crate::agent_gate::{LAST_MS, LEAST_MS, WAIT_MS, expire, expire_unshown};
    let mut h = window("someone@example.org");
    let (mut req, first) = crate::control::ControlRequest::new(
        "engine.execute",
        json!({"command": "junk.add", "params": {"list": "safe", "entry": "friend@example.org"}}),
    );
    req.made -= 12_000.0;
    let made_first = req.made;
    let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
    h.run_steps(2);
    let message = received(&h);
    let (req, second) =
        crate::control::ControlRequest::new("engine.execute", json!({"command": "mail.deletePermanently", "params": {"ids": [message]}}));
    let made = req.made;
    let _ = crate::control::handle(h.state_mut(), &egui::Context::default(), &req.from_agent(vec![]));
    let asked = crate::control::clock_ms();
    assert_eq!(h.state().asking.len(), 2, "the second question waits behind the first");
    let unseen = made_first + LAST_MS;
    let ends = expire_unshown(h.state_mut(), unseen);
    assert_eq!(ran_out(&first), Some(true), "the first has run out, 55 seconds after its request was made");
    assert_eq!(ends, Some(made + LAST_MS), "the second hasn't come up");
    let at = asked + WAIT_MS;
    assert!(unseen + LEAST_MS < made + LAST_MS - 1.0 && at < made + LAST_MS - 4_000.0);
    expire(h.state_mut(), at);
    expire(h.state_mut(), made + LAST_MS - 1.0);
    assert_eq!(ran_out(&second), None, "drawn, it is still up just before 55 seconds after its request was made");
    expire(h.state_mut(), made + LAST_MS);
    assert_eq!(ran_out(&second), Some(true), "then it has run out");
}
