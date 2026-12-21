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

/// The sample mailbox with a message being written to `to`.
fn window(to: &str) -> Window {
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
