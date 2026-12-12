// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Rules that wait for their turn (#2146) decide of mail whose content went back to disk
//! meanwhile (#2616), or that was opened again with it there, as they would have as it arrived:
//! what they read of it besides its body (calendar parts, header lines, pictures) is brought in.

use std::collections::BTreeMap;
use std::time::Duration;

use mailcraft_model::sync::{FolderDelta, SyncResult};
use mailcraft_model::{Address, FolderKind, HeaderBlock, HeaderLine};

use super::*;

/// No more work is given while this is the period.
const NEVER: Duration = Duration::from_secs(1 << 20);

fn calendar(method: &str, len: usize) -> Vec<u8> {
    let mut ics = format!("BEGIN:VCALENDAR\r\nMETHOD:{method}\r\n").into_bytes();
    ics.resize(len.max(ics.len()), b'x');
    ics
}

fn picture(bytes: &[u8], mime: &str) -> Attachment {
    let mut data = bytes.to_vec();
    data.resize(4 << 10, 7);
    Attachment { inline: true, content_id: "pic@example.org".into(), ..Attachment::new("pic", mime, data) }
}

/// New mail, one message for each thing a rule can read that is kept outside memory. The body of
/// each is small enough to stay in the mailbox file, and `tag`'s own: what one shows is remembered
/// across the program, and costs the rules nothing again.
fn mail(tag: &str) -> Vec<Message> {
    let make = |subject: &str, change: &dyn Fn(&mut Message)| {
        let mut m = Message {
            from: Address::new("Zoe Park", "zoe@example.org"),
            subject: subject.into(),
            read_header: "From: Zoe Park <zoe@example.org>\n".into(),
            ..Default::default()
        };
        m.body.html = Some(format!("<!-- {tag} --><p>{subject}</p><img src=\"cid:pic@example.org\">"));
        change(&mut m);
        m
    };
    let lines = |line: &str| {
        let filler = HeaderLine { at: 0, name: "X-Filler".into(), value: "f".repeat(2 << 10) };
        HeaderBlock::of(&[filler, HeaderLine { at: 1, name: line.into(), value: "yes".into() }])
    };
    let mut mail = vec![
        make("first", &|_| ()),
        make("invitation", &|m| m.attachments.push(Attachment::new("invite.ics", "text/calendar", calendar("REQUEST", 4 << 10)))),
        make("large invitation", &|m| {
            let large = calendar("REQUEST", crate::session::MAX_CALENDAR_PART + 1);
            m.attachments.push(Attachment::new("invite.ics", "text/calendar", large));
        }),
        make("answer", &|m| m.attachments.push(Attachment::new("reply.ics", "text/calendar", calendar("REPLY", 4 << 10)))),
        // (With a long text: a message goes back to disk for its body or a file, its header with it.)
        make("listed", &|m| {
            m.header_block = lines("X-Team-List");
            m.body.text = "Long. ".repeat(400);
        }),
        make("not listed", &|m| m.header_block = lines("X-Other-List")),
        // As a version from before the mark stayed on the message kept it.
        make("away", &|m| {
            m.header_block = HeaderBlock::of(&[
                HeaderLine { at: 0, name: "X-Filler".into(), value: "f".repeat(2 << 10) },
                HeaderLine { at: 1, name: "Auto-Submitted".into(), value: "auto-replied".into() },
            ]);
        }),
        // Shown in place though it isn't called a picture; called one, and none by its bytes.
        make("picture", &|m| m.attachments.push(picture(b"\x89PNG\r\n\x1a\n", "application/octet-stream"))),
        make("no picture", &|m| m.attachments.push(picture(b"plain", "image/png"))),
        // All it shows is the picture, so its text part isn't shown.
        make("only a picture", &|m| {
            m.body.text = "A quixotic plan.".into();
            m.body.html = Some(format!("<!-- {tag} --><img src=\"cid:pic@example.org\">"));
            m.attachments.push(picture(b"\x89PNG\r\n\x1a\n", "application/octet-stream"));
        }),
        make("only no picture", &|m| {
            m.body.text = "A quixotic plan.".into();
            m.body.html = Some(format!("<!-- {tag} --><img src=\"cid:pic@example.org\">"));
            m.attachments.push(picture(b"plain", "image/png"));
        }),
        make("hidden", &|m| m.hidden_text = "quixotic ".repeat(400)),
    ];
    for (n, m) in mail.iter_mut().enumerate() {
        m.uid = n as u32 + 2;
        m.message_id = format!("{}@example.org", m.uid);
    }
    mail
}

/// A session at `path` with `mail` come into an account's Inbox and the rules that file it,
/// within `work` ([`Session::rule_work`]).
fn arrived(path: &Path, mail: Vec<Message>, work: u64) -> Session {
    let mut s = Session::empty();
    let servers = json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}});
    let account = s.run("account.add", &servers).unwrap()["id"].as_u64().unwrap();
    let inbox = |uid_seen: u32, new: Vec<Message>| FolderDelta {
        remote: "INBOX".into(),
        kind: FolderKind::Inbox,
        uid_validity: 7,
        uid_seen,
        new,
        complete: true,
        ..Default::default()
    };
    let sync =
        |s: &mut Session, delta| crate::cmd::account::apply_sync(s, SyncResult { account, folders: vec![delta], ..Default::default() }).unwrap();
    sync(&mut s, inbox(1, Vec::new()));
    let mut rule = |name: &str, conditions: serde_json::Value| {
        let to = s.mailbox.add_folder(account, None, name).unwrap();
        s.run("rules.add", &json!({"name": name, "conditions": [conditions], "actions": [{"type": "moveTo", "value": to}], "stop": true})).unwrap();
    };
    rule("Words", json!({"type": "bodyContains", "value": "quixotic"}));
    rule("Meetings", json!({"type": "meetingRequest"}));
    rule("Lists", json!({"type": "headerContains", "value": "x-team-list"}));
    rule("Away", json!({"type": "automaticReply"}));
    rule("Files", json!({"type": "hasAttachment"}));
    (s.rule_work, s.rule_period) = (work, NEVER);
    s.path = Some(path.to_path_buf());
    let last = mail.len() as u32 + 1;
    sync(&mut s, inbox(last, mail));
    s
}

/// The folder each message is in, by its subject.
fn filed(s: &Session) -> BTreeMap<String, String> {
    s.mailbox.messages.values().map(|m| (m.subject.clone(), s.mailbox.folder(m.folder).unwrap().name.clone())).collect()
}

fn waiting(s: &Session) -> Vec<String> {
    s.mailbox.messages.values().filter(|m| m.rules_waiting.is_some()).map(|m| m.subject.clone()).collect()
}

/// Saved, and past the memory budget: what it holds goes back to disk, as a download lets it go.
fn evicted(path: &Path, s: &mut Session) {
    save(path, &s.mailbox).unwrap();
    s.loaded_budget = 1;
    let ids: Vec<Id> = s.mailbox.messages.keys().copied().collect();
    for _ in 0..2 {
        s.took_whole(&ids);
    }
    let folder = s.mailbox.inbox().unwrap();
    let next = Message { folder, subject: "next".into(), hidden_text: "n".repeat(INLINE_MAX + 1), ..Default::default() };
    let next = s.mailbox.add_message(next).unwrap();
    s.took_whole(&[next]);
    s.mailbox.messages.remove(&next);
}

fn all_on_disk(s: &Session) -> bool {
    s.mailbox.messages.values().all(|m| m.hidden_text.is_empty() && m.attachments.iter().all(|a| !a.is_loaded()))
}

fn filed_as_on_arrival(tag: &str, to_disk: impl Fn(&Path, Session) -> Session) {
    let tmp = Temp::new(tag);
    let path = tmp.file();
    let at_once = filed(&arrived(&path, mail("at once"), u64::MAX));
    assert_eq!(
        at_once.iter().map(|(m, f)| (m.as_str(), f.as_str())).collect::<Vec<_>>(),
        [
            ("answer", "Files"),
            ("away", "Away"),
            ("first", "Inbox"),
            ("hidden", "Words"),
            ("invitation", "Meetings"),
            ("large invitation", "Meetings"),
            ("listed", "Lists"),
            ("no picture", "Files"),
            ("not listed", "Inbox"),
            ("only a picture", "Inbox"),
            ("only no picture", "Files"),
            ("picture", "Inbox"),
        ]
    );
    let s = arrived(&path, mail(tag), 1);
    assert_eq!(waiting(&s).len(), mail(tag).len() - 1, "all but the first wait");
    let mut s = to_disk(&path, s);
    assert!(all_on_disk(&s));
    let in_memory =
        |s: &Session| s.mailbox.messages.values().filter(|m| !m.header_block.none_in_memory()).map(|m| m.subject.clone()).collect::<Vec<_>>();
    let headers = in_memory(&s);
    assert!(!headers.contains(&"listed".to_string()), "{headers:?}");
    // One message a turn, then none.
    (s.rule_work, s.rule_period) = (1, Duration::ZERO);
    for left in (0..mail(tag).len() - 1).rev() {
        s.rules_tick();
        assert_eq!(waiting(&s).len(), left);
    }
    assert!(!s.rules_still_waiting);
    assert_eq!(filed(&s), at_once);
    assert_eq!(in_memory(&s), headers, "the header lines brought in are let go of");
}

#[test]
fn rules_that_waited_decide_of_mail_gone_back_to_disk_as_when_it_arrived() {
    filed_as_on_arrival("waiting-evicted", |path, mut s| {
        evicted(path, &mut s);
        s
    });
}

#[test]
fn rules_that_waited_decide_of_mail_opened_again_as_when_it_arrived() {
    filed_as_on_arrival("waiting-reopened", |path, s| {
        save(path, &s.mailbox).unwrap();
        clear_cache();
        session_without_bodies(path)
    });
}

/// A part that can't be read back is no part that doesn't match: the rules wait on, asking the
/// disk once a session, hold nobody else up, and have their say when it can be read at the next
/// opening.
#[test]
fn rules_wait_on_for_a_part_that_cant_be_read() {
    let tmp = Temp::new("waiting-unread");
    let path = tmp.file();
    let at_once = filed(&arrived(&path, mail("at once"), u64::MAX));
    let s = arrived(&path, mail("unread"), 1);
    save(&path, &s.mailbox).unwrap();
    drop(s);
    clear_cache();
    let mut s = session_without_bodies(&path);
    let (blobs, away) = (blob_dir(&path), path.with_extension("away"));
    fs::rename(&blobs, &away).unwrap();
    (s.rule_work, s.rule_period) = (1, Duration::ZERO);
    // (The marked text of "away" and the calendar parts among them: all of it is gone.)
    for _ in 0..mail("unread").len() {
        s.rules_tick();
    }
    let still = waiting(&s);
    assert_eq!(still, mail("unread").iter().skip(1).map(|m| m.subject.clone()).collect::<Vec<_>>());
    assert!(filed(&s).values().all(|f| f == "Inbox"));
    assert!(!s.rules_still_waiting, "the window doesn't come back for them");
    // The disk isn't asked again this session.
    fs::rename(&away, &blobs).unwrap();
    let loads = s.loads();
    s.rules_tick();
    assert_eq!((waiting(&s), s.loads()), (still, loads));
    // Mail that comes meanwhile has its rules' say.
    let account = s.mailbox.accounts[0].id;
    let late = Message { uid: 90, subject: "late".into(), ..mail("unread").swap_remove(1) };
    let delta = FolderDelta { remote: "INBOX".into(), kind: FolderKind::Inbox, uid_validity: 7, uid_seen: 90, new: vec![late], ..Default::default() };
    crate::cmd::account::apply_sync(&mut s, SyncResult { account, folders: vec![delta], ..Default::default() }).unwrap();
    assert_eq!(filed(&s)["late"], "Meetings");
    let late = s.mailbox.messages.values().find(|m| m.subject == "late").unwrap().id;
    s.mailbox.messages.remove(&late);

    save(&path, &s.mailbox).unwrap();
    clear_cache();
    let mut s = session_without_bodies(&path);
    s.rule_period = Duration::ZERO;
    s.rules_tick();
    assert!(waiting(&s).is_empty());
    assert_eq!(filed(&s), at_once);
}

/// What is brought in for rules that wait is charged to the work of the period (#2146) and
/// counted against the memory budget (#2616).
#[test]
fn parts_brought_in_for_waiting_rules_are_charged_and_counted() {
    const LEN: usize = 512 << 10;
    let tmp = Temp::new("waiting-charged");
    let path = tmp.file();
    let mail = (0..4)
        .map(|n| {
            let mut m = mail(&format!("charged {n}")).swap_remove(1);
            (m.uid, m.subject, m.message_id) = (n + 2, format!("invitation {n}"), format!("{n}@example.org"));
            let mut ics = calendar("REQUEST", LEN);
            ics.push(n as u8);
            m.attachments = vec![Attachment::new("invite.ics", "text/calendar", ics)];
            m
        })
        .collect();
    let mut s = arrived(&path, mail, 1);
    evicted(&path, &mut s);
    clear_cache();
    s.loaded_budget = LEN as u64 + 1024;
    // Room for one and a half of them: one a turn, whatever its small body leaves.
    (s.rule_work, s.rule_period) = (LEN as u64 * 3 / 2, Duration::ZERO);
    for left in [2, 1, 0] {
        s.rules_tick();
        assert_eq!(waiting(&s).len(), left);
        let held: usize = s.mailbox.messages.values().flat_map(|m| &m.attachments).map(|a| a.data.len()).sum();
        assert!(s.resident_bytes() >= held as u64, "{} counted, {held} held", s.resident_bytes());
        // (One that a rule just moved can go back once a save has written it.)
        save(&path, &s.mailbox).unwrap();
    }
    assert!(s.resident_bytes() <= 2 * s.loaded_budget, "{}", s.resident_bytes());
}

/// Two messages whose rules wait, opened again with everything on disk, `change` made to the
/// second and `rules` in place of the usual ones; then the files of the second gone from the disk,
/// its small body being in the mailbox file. The folder the second is in once its rules had a turn,
/// `None` while they still wait.
fn filed_without_its_files(tag: &str, rules: &[serde_json::Value], change: impl Fn(&mut Message)) -> Option<String> {
    let tmp = Temp::new(tag);
    let path = tmp.file();
    let mut two = mail(tag);
    two.truncate(2);
    two[1].attachments.clear();
    change(&mut two[1]);
    let mut s = arrived(&path, two, 1);
    let id = s.mailbox.messages.values().find(|m| m.subject == "invitation").unwrap().id;
    assert!(s.mailbox.message(id).unwrap().rules_waiting.is_some());
    s.mailbox.rules.clear();
    for rule in rules {
        s.run("rules.add", rule).unwrap();
    }
    save(&path, &s.mailbox).unwrap();
    clear_cache();
    let mut s = session_without_bodies(&path);
    let m = s.mailbox.message(id).unwrap();
    assert!(!m.body_is_kept() && m.attachments.iter().all(|a| !a.is_loaded()));
    fs::remove_dir_all(blob_dir(&path)).unwrap();
    s.rule_period = Duration::ZERO;
    s.rules_tick();
    let m = s.mailbox.message(id).unwrap();
    m.rules_waiting.is_none().then(|| s.mailbox.folder(m.folder).unwrap().name.clone())
}

/// A picture that can't be read holds only rules that turn on it: those that read words or
/// attachments, and only when the body asks for it (#2616).
#[test]
fn a_missing_picture_the_body_doesnt_show_holds_no_rule() {
    let delete = |condition: serde_json::Value| [json!({"name": "Bin", "conditions": [condition], "actions": [{"type": "delete"}]})];
    let words = delete(json!({"type": "bodyContains", "value": "quixotic"}));
    let files = delete(json!({"type": "hasAttachment"}));
    let with = |tag: &'static str, body: &'static str| {
        move |m: &mut Message| {
            m.body.html = Some(format!("<!-- {tag} --><p>quixotic</p>{body}"));
            m.attachments.push(picture(b"\x89PNG\r\n\x1a\n", "image/png"));
        }
    };
    let bin = Some("Deleted Items".to_string());
    assert_eq!(filed_without_its_files("pic-words", &words, with("pic-words", "")), bin);
    assert_eq!(filed_without_its_files("pic-files", &files, with("pic-files", "")), bin);
    let img = "<img src=\"cid:pic@example.org\">";
    assert_eq!(filed_without_its_files("pic-words-shown", &words, with("pic-words-shown", img)), None);
    assert_eq!(filed_without_its_files("pic-files-shown", &files, with("pic-files-shown", img)), None);
}

/// A calendar part that can't be read holds only a rule that may turn on it: not one another
/// condition or exception leaves the message out of, nor one after a rule that takes it and stops.
#[test]
fn a_missing_calendar_part_holds_only_rules_that_may_turn_on_it() {
    let from = |who: &str| json!({"type": "fromContains", "value": who});
    let meeting = json!({"type": "meetingRequest"});
    let rule = |conditions: Vec<serde_json::Value>, exceptions: Vec<serde_json::Value>, action: &str, stop: bool| json!({"name": action, "conditions": conditions, "exceptions": exceptions, "actions": [{"type": action}], "stop": stop});
    let bin = |stop| rule(vec![from("zoe")], vec![], "delete", stop);
    let held = |tag: &str, rules: &[serde_json::Value]| {
        filed_without_its_files(tag, rules, |m| m.attachments.push(Attachment::new("invite.ics", "text/calendar", calendar("REQUEST", 4 << 10))))
            .is_none()
    };
    assert!(!held("ics-other-sender", &[rule(vec![from("bob"), meeting.clone()], vec![], "flag", false), bin(false)]));
    assert!(!held("ics-excepted", &[rule(vec![meeting.clone()], vec![from("zoe")], "flag", false), bin(false)]));
    assert!(!held("ics-stopped", &[bin(true), rule(vec![meeting.clone()], vec![], "flag", false)]));
    assert!(held("ics-may", &[rule(vec![from("zoe"), meeting.clone()], vec![], "flag", false), bin(false)]));
    assert!(held("ics-before", &[rule(vec![meeting.clone()], vec![], "flag", true), bin(true)]));
    // What a rule before it changes may let one take it after all.
    let mark = json!({"name": "Mark", "conditions": [from("zoe")], "actions": [{"type": "flag"}]});
    assert!(held("ics-flagged", &[mark, rule(vec![json!({"type": "flagged"}), meeting], vec![], "markRead", false)]));
}
