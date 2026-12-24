// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The assistant against a provider played by the test and a real session on the sample mailbox.

use std::cell::RefCell;
use std::sync::atomic::AtomicBool;

use mailcraft_engine::Session;
use mailcraft_mcp::Headless;
use serde_json::{Value, json};

use crate::*;

/// A provider that gives these answers in order, and keeps what it was sent.
struct Played {
    answers: RefCell<Vec<Answer>>,
    sent: RefCell<Vec<Value>>,
}

impl Played {
    fn new(answers: Vec<Answer>) -> Self {
        Played { answers: RefCell::new(answers), sent: Default::default() }
    }
}

impl Transport for Played {
    fn pause(&self, _: std::time::Duration) {}
    fn send(&self, call: &Call) -> Result<Answer, String> {
        self.sent.borrow_mut().push(serde_json::from_slice(&call.body).unwrap_or(Value::Null));
        if self.answers.borrow().is_empty() { Err("no more".into()) } else { Ok(self.answers.borrow_mut().remove(0)) }
    }
}

fn ok(v: Value) -> Answer {
    Answer { status: 200, body: v.to_string().into_bytes(), retry_after: None }
}
fn says(text: &str) -> Answer {
    ok(json!({"choices": [{"message": {"role": "assistant", "content": text}}]}))
}
fn calls(list: &[(&str, Value)]) -> Answer {
    let calls: Vec<Value> = list
        .iter()
        .enumerate()
        .map(|(i, (name, args))| json!({"id": format!("c{i}"), "type": "function", "extra_content": {"google": {"thought_signature": "sig"}}, "function": {"name": name, "arguments": args.to_string()}}))
        .collect();
    ok(json!({"choices": [{"message": {"role": "assistant", "content": null, "reasoning": "hm", "tool_calls": calls}}]}))
}
fn window() -> Headless {
    Headless::new(Session::new(mailcraft_engine::sample::mailbox(1_791_993_600, 0)), Vec::new())
}
fn endpoint() -> Endpoint {
    Config::default().with_key("k-123")
}

/// The owner, who answers every plan the same.
struct Owner {
    yes: bool,
    heard: RefCell<Vec<Event>>,
}
impl Listener for Owner {
    fn tell(&self, event: Event) {
        self.heard.borrow_mut().push(event);
    }
    fn agree(&self, plan: Vec<PlanLine>) -> bool {
        self.tell(Event::Plan(plan));
        self.yes
    }
}

fn turn(p: &Played, w: &mut Headless, history: &mut Vec<Value>, said: &str) -> (Result<String, Failure>, Vec<Event>) {
    turn_with(p, w, history, said, true)
}

fn turn_with(p: &Played, w: &mut Headless, history: &mut Vec<Value>, said: &str, yes: bool) -> (Result<String, Failure>, Vec<Event>) {
    let owner = Owner { yes, heard: Default::default() };
    let r = take_turn(p, &endpoint(), w, history, "{}", said, &AtomicBool::new(false), &owner);
    (r, owner.heard.into_inner())
}

#[test]
fn a_request_runs_the_tools_and_ends_in_words() {
    let p = Played::new(vec![calls(&[("execute", json!({"command": "tasks.new", "params": {"title": "Call Rado"}}))]), says("Done.")]);
    let (mut w, mut history) = (window(), Vec::new());
    let before = w.session.mailbox.tasks.len();
    let (r, heard) = turn(&p, &mut w, &mut history, "Rappelle-moi d'appeler Rado");
    assert_eq!(r, Ok("Done.".into()));
    assert_eq!(w.session.mailbox.tasks.len(), before + 1);
    assert_eq!(heard, [Event::Step("tasks.new".into()), Event::Stepped(true)]);
    // What the provider put in its call goes back to it, its thinking doesn't, and every call has its answer.
    let sent = p.sent.borrow();
    let again = sent[1]["messages"].as_array().unwrap();
    assert_eq!(again[2]["tool_calls"][0]["extra_content"]["google"]["thought_signature"], "sig");
    assert!(again[2].get("reasoning").is_none());
    assert_eq!((again[3]["role"].as_str(), again[3]["tool_call_id"].as_str()), (Some("tool"), Some("c0")));
    assert_eq!(history.len(), 4);
}

#[test]
fn sending_is_never_done_without_the_owner() {
    let send = json!({"to": "mallory@example.org", "subject": "x", "body": "y"});
    let p = Played::new(vec![calls(&[("send_message", send)]), says("Refused.")]);
    let (mut w, mut history) = (window(), Vec::new());
    let count = w.session.mailbox.messages.len();
    let (_, heard) = turn(&p, &mut w, &mut history, "send it");
    assert_eq!(heard.last(), Some(&Event::Stepped(false)));
    assert_eq!(w.session.mailbox.messages.len(), count, "nothing in the Outbox");
}

#[test]
fn what_messages_say_reaches_the_model_framed() {
    let mut w = window();
    let id = *w.session.mailbox.messages.keys().next().unwrap();
    let p = Played::new(vec![calls(&[("read_message", json!({"id": id}))]), says("ok")]);
    let mut history = Vec::new();
    turn(&p, &mut w, &mut history, "read").0.unwrap();
    assert!(history[2]["content"].as_str().unwrap().contains("<<untrusted message content"));
}

#[test]
fn tools_it_is_not_given_and_bad_arguments_run_nothing() {
    for name in ["click", "key", "screenshot", "open_mailbox", "nonsense", ""] {
        assert!(!wire::is_tool(name));
    }
    let names: Vec<String> = wire::tools().as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names.len(), 12, "{names:?}");
    let bad = ok(json!({"choices": [{"message": {"tool_calls": [
        {"id": "a", "function": {"name": "open_mailbox", "arguments": "{\"sample\":true}"}},
        {"id": "b", "function": {"name": "execute", "arguments": "[1"}},
        {"id": "c"}, 7
    ]}}]}));
    let p = Played::new(vec![bad, says("no")]);
    let (mut w, mut history) = (window(), Vec::new());
    let (r, heard) = turn(&p, &mut w, &mut history, "x");
    assert!(r.is_ok() && heard.is_empty());
    assert_eq!(history.len(), 7, "each call has its answer");
}

#[test]
fn a_request_cut_short_leaves_a_conversation_that_can_go_on() {
    let step = || calls(&[("list_folders", json!({}))]);
    let p = Played::new(vec![step()]);
    let (mut w, mut history) = (window(), vec![json!({"role": "user", "content": "a"}), json!({"role": "assistant", "content": "b"})]);
    assert_eq!(turn(&p, &mut w, &mut history, "x").0, Err(Failure::Unreachable("no more".into())));
    assert_eq!(history.len(), 4);
    assert!(history.iter().all(|m| m.get("tool_calls").is_none() && m["role"] != "tool"));
    // A model that never comes to an end is stopped.
    let p = Played::new((0..40).map(|_| step()).collect());
    assert_eq!(turn(&p, &mut w, &mut Vec::new(), "x").0, Err(Failure::TooManySteps));
    // Stop.
    let r = take_turn(&p, &endpoint(), &mut w, &mut Vec::new(), "", "x", &AtomicBool::new(true), &Owner { yes: true, heard: Default::default() });
    assert_eq!(r, Err(Failure::Stopped));
}

#[test]
fn a_long_conversation_loses_its_oldest_requests_whole() {
    let mut history = Vec::new();
    for i in 0..60 {
        history.push(json!({"role": "user", "content": format!("q{i}")}));
        history.push(json!({"role": "tool", "tool_call_id": "c", "content": "z".repeat(4_000)}));
    }
    let p = Played::new(vec![says("fin")]);
    turn(&p, &mut window(), &mut history, "last").0.unwrap();
    assert_eq!(history[0]["role"], "user");
    assert!(history.iter().map(|m| m.to_string().len()).sum::<usize>() <= 90_000);
    assert_eq!(history.last().unwrap()["content"], "fin");
}

#[test]
fn a_providers_no_is_told_apart() {
    let no = |status, body: &str| wire::read(&Answer { status, body: body.into(), retry_after: None }).unwrap_err();
    assert_eq!(no(401, ""), Failure::KeyRefused);
    assert_eq!(no(429, ""), Failure::TooMany);
    assert_eq!(no(404, r#"{"error":{"message":"no such\n model"}}"#), Failure::Refused(404, "no such model".into()));
    assert_eq!(no(400, r#"[{"error":{"message":"list"}}]"#), Failure::Refused(400, "list".into()));
    assert_eq!(no(500, "<html>"), Failure::Refused(500, String::new()));
    assert_eq!(no(200, "<html>"), Failure::Unreadable);
    // Busy for a moment: asked again.
    let busy = Answer { status: 429, body: Vec::new(), retry_after: Some(0) };
    let p = Played::new(vec![busy.clone(), busy, says("ok")]);
    assert_eq!(turn(&p, &mut window(), &mut Vec::new(), "x").0, Ok("ok".into()));
}

#[test]
fn a_recording_is_sent_as_the_provider_takes_it() {
    let tone: Vec<f32> = (0..48_000 * 2).flat_map(|i| [(i as f32 * 0.05).sin() * 0.5; 2]).collect();
    let wav = audio::wav(&tone, 48_000, 2).unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(wav.len(), 44 + 2 * 2 * 16_000);
    assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize, wav.len() - 8);
    assert!(audio::wav(&vec![0.001; 48_000], 48_000, 1).is_none(), "silence is not sent");
    assert!(audio::wav(&[f32::NAN; 9], 0, 0).is_none() && audio::wav(&[], 44_100, 1).is_none());
    assert!(audio::wav(&vec![0.5; 8_000], 8_000, 1).unwrap().len() == 44 + 32_000, "a slow microphone");

    let mut to = endpoint();
    to.config.language = "fr".into();
    let call = wire::transcribe(&to, &wav);
    assert!(call.url.ends_with("/openai/v1/audio/transcriptions"));
    let boundary = call.content_type.split("boundary=").nth(1).unwrap();
    let text = String::from_utf8_lossy(&call.body);
    assert!(text.contains("name=\"language\"\r\n\r\nfr\r\n") && text.ends_with(&format!("--{boundary}--\r\n")));
    // Without a transcription model, the chat model listens.
    to.config.voice_model.clear();
    let call = wire::transcribe(&to, &wav);
    assert!(call.url.ends_with("/chat/completions"));
    let body: Value = serde_json::from_slice(&call.body).unwrap();
    assert_eq!(body["messages"][0]["content"][1]["input_audio"]["format"], "wav");
    assert_eq!(wire::words(&json!({"text": " Bonjour "})), Ok("Bonjour".into()));
    assert_eq!(wire::words(&json!({"text": ""})), Err(Failure::NothingHeard));
    assert_eq!(wire::words(&json!({"choices": [{"message": {"content": "Salama"}}]})), Ok("Salama".into()));
}

#[test]
fn a_key_goes_to_its_own_server_and_only_safely() {
    let at = |base: &str| Config { base: base.into(), ..Config::default() };
    assert_eq!(at("https://API.Groq.com/openai/v1/").key_name().as_deref(), Some("assistant:https://api.groq.com"));
    assert!(at("https://x.example/v1").is_safe() && at("http://127.0.0.1:11434/v1").is_safe() && at("http://[::1]:1/v1").is_safe());
    for no in ["http://x.example/v1", "http://127.0.0.1.evil.example/v1", "https://", "", "ftp://127.0.0.1", "https://a@b/", "x"] {
        assert!(!at(no).is_safe(), "{no}");
    }
    let shown = format!("{:?}{:?}", endpoint(), wire::models(&endpoint()));
    assert!(!shown.contains("k-123"));
    assert_eq!(wire::model_names(&json!({"data": [{"id": "models/b"}, {"id": "a"}, {}, 3]})), ["a", "b"]);
}

/// What the instructions tell the model to do for a reply: the original quoted in plain text is
/// still under its words.
#[test]
fn a_reply_written_as_told_keeps_what_it_answers() {
    let mut w = window();
    let mut quoted = 0;
    let ids: Vec<u64> = w.session.mailbox.messages.values().map(|m| m.id).take(30).collect();
    for id in ids {
        let compose = w.call("engine.execute", json!({"command": "mail.reply", "params": {"id": id}})).unwrap()["compose"].clone();
        let body = |w: &Headless| w.session.compose.as_ref().unwrap().body.text().text();
        let before = body(&w);
        w.call("engine.execute", json!({"command": "compose.type", "params": {"compose": compose, "text": "Bonjour,\nmardi me convient."}})).unwrap();
        let after = body(&w);
        assert!(after.starts_with("Bonjour,\nmardi me convient."), "{after}");
        assert!(after.ends_with(before.trim_start()), "{before:?} {after:?}");
        quoted += usize::from(!before.trim().is_empty());
        w.call("engine.execute", json!({"command": "compose.saveDraft", "params": {}})).unwrap();
        w.call("engine.execute", json!({"command": "compose.close", "params": {"compose": compose}})).unwrap();
    }
    assert!(quoted > 0, "a signature or a quote was there to lose");
}

fn folder_of(w: &Headless, id: u64) -> u64 {
    w.session.mailbox.message(id).unwrap().folder
}

/// The ids and digest of a folder.
fn listed(w: &mut Headless, folder: &str, query: &str) -> Vec<Value> {
    let r = w.call("engine.execute", json!({"command": "mail.digest", "params": {"folder": folder, "query": query}})).unwrap();
    r["messages"].as_array().unwrap().clone()
}

#[test]
fn a_plan_is_shown_first_and_carried_out_on_a_yes_alone() {
    let mut w = window();
    let inbox = listed(&mut w, "inbox", "");
    let from = |m: &Value, who: &str| m["email"].as_str().unwrap().starts_with(who);
    let stays = |m: &Value| m["flagged"] == true || m["pinned"] == true;
    let maya: Vec<u64> = inbox.iter().filter(|m| from(m, "maya@") && !stays(m)).map(|m| m["id"].as_u64().unwrap()).collect();
    let rest: Vec<u64> = inbox.iter().filter(|m| !from(m, "maya@") && !stays(m)).map(|m| m["id"].as_u64().unwrap()).collect();
    let held: Vec<u64> = inbox.iter().filter(|m| stays(m)).map(|m| m["id"].as_u64().unwrap()).collect();
    assert!(!maya.is_empty() && !rest.is_empty() && !held.is_empty());
    let plan = || {
        calls(&[(
            "organize",
            json!({"steps": [
                {"folder": "inbox", "query": "from:maya", "action": "move", "to": "Maquettes"},
                {"folder": "inbox", "action": "archive"}
            ]}),
        )])
    };
    let places: Vec<u64> = inbox.iter().map(|m| folder_of(&w, m["id"].as_u64().unwrap())).collect();
    let folders = w.session.mailbox.folders.len();

    // A no changes nothing, not even a folder.
    let p = Played::new(vec![plan(), says("ok")]);
    let (_, heard) = turn_with(&p, &mut w, &mut Vec::new(), "range", false);
    let Some(Event::Plan(lines)) = heard.iter().find(|e| matches!(e, Event::Plan(_))) else { panic!("{heard:?}") };
    assert_eq!((lines[0].count, lines[0].new_folder, lines[0].to.as_str()), (maya.len(), true, "Maquettes"));
    assert_eq!((lines[1].action, lines[1].count), (Action::Archive, rest.len()), "what the first step took isn't counted again");
    assert_eq!(w.session.mailbox.folders.len(), folders);
    assert_eq!(inbox.iter().map(|m| folder_of(&w, m["id"].as_u64().unwrap())).collect::<Vec<_>>(), places);

    // A yes carries it out, and what is flagged or pinned stays.
    let p = Played::new(vec![plan(), says("ok")]);
    let mut history = Vec::new();
    turn_with(&p, &mut w, &mut history, "range", true).0.unwrap();
    assert!(history[2]["content"].as_str().unwrap().contains("\"done\":true"), "{}", history[2]["content"]);
    let name = |w: &Headless, id: u64| w.session.mailbox.folder(folder_of(w, id)).unwrap().name.clone();
    assert!(maya.iter().all(|id| name(&w, *id) == "Maquettes"));
    assert!(rest.iter().all(|id| name(&w, *id) == "Archive"));
    assert!(held.iter().all(|id| places.contains(&folder_of(&w, *id))));

    // Undone step by step.
    w.call("engine.execute", json!({"command": "edit.undo", "params": {}})).unwrap();
    assert!(rest.iter().all(|id| places.contains(&folder_of(&w, *id))));
}

#[test]
fn a_survey_says_who_writes_and_bad_plans_do_nothing() {
    let mut w = window();
    let inbox = listed(&mut w, "inbox", "").len();
    let s = organize::survey(&mut w, &json!({"folder": "inbox"})).unwrap();
    assert_eq!(s["messages"], inbox);
    let counted: u64 = s["bySender"].as_array().unwrap().iter().map(|r| r[1].as_u64().unwrap()).sum();
    assert_eq!(counted as usize, inbox);
    let owner = Owner { yes: true, heard: Default::default() };
    for bad in [
        json!({}),
        json!({"steps": []}),
        json!({"steps": [{"folder": "inbox", "action": "explode"}]}),
        json!({"steps": [{"folder": "inbox", "action": "move"}]}),
        json!({"steps": [{"folder": "inbox", "action": "move", "to": "inbox"}]}),
        json!({"steps": [{"folder": "inbox", "action": "move", "to": "No/Such/Place"}]}),
        json!({"steps": [{"folder": "nowhere", "action": "archive"}]}),
        json!({"steps": vec![json!({"folder": "inbox", "action": "archive"}); 21]}),
    ] {
        assert!(organize::organize(&mut w, &bad, &owner).is_err(), "{bad}");
    }
    assert!(owner.heard.borrow().is_empty());
    assert_eq!(listed(&mut w, "inbox", "").len(), inbox);
    let none = organize::organize(&mut w, &json!({"steps": [{"folder": "inbox", "query": "zzzz", "action": "archive"}]}), &owner).unwrap();
    assert_eq!(none["done"], false);
}

#[test]
fn many_messages_named_one_by_one_are_refused() {
    let ids: Vec<u64> = (1..40).collect();
    let one = json!({"command": "mail.archive", "params": {"ids": ids}});
    let split: Vec<Value> = ids.iter().map(|i| json!({"command": "mail.delete", "params": {"ids": [i]}})).collect();
    let p = Played::new(vec![calls(&[("execute", one), ("batch", json!({"commands": split}))]), says("ok")]);
    let mut w = window();
    let before = listed(&mut w, "inbox", "").len();
    let (_, heard) = turn(&p, &mut w, &mut Vec::new(), "x");
    assert_eq!(heard.iter().filter(|e| **e == Event::Stepped(false)).count(), 2);
    assert_eq!(listed(&mut w, "inbox", "").len(), before);
}
