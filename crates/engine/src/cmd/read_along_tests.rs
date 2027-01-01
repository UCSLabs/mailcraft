// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! In conversation view, a reply opened reads the earlier messages it carries under its text, and no
//! message whose text isn't in it.

use mailcraft_model::{Attachment, FolderKind, Id, Mailbox, Message, Snooze};
use serde_json::{Value, json};

use crate::Session;

const FIRST: &str =
    "Hello Avery, the quote for the new shelves is ready. They can come on Tuesday the 14th, before noon, if that suits you. Kind regards, Xenia";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn read(s: &Session, id: Id) -> bool {
    s.mailbox.message(id).unwrap().read
}

fn mail(folder: Id, n: u32, text: &str, answers: &[u32]) -> Message {
    let name = |n: &u32| format!("shelves.{n}@example.org");
    let mut m = Message {
        folder,
        subject: if answers.is_empty() { "Shelves".into() } else { "RE: Shelves".into() },
        message_id: name(&n),
        references: answers.iter().map(name).collect(),
        in_reply_to: answers.last().map(name).unwrap_or_default(),
        date: i64::from(n) * 1_000,
        received: i64::from(n) * 1_000,
        ..Default::default()
    };
    m.body.text = text.into();
    m.from = mailcraft_model::Address { name: "Xenia".into(), email: "xenia@example.org".into() };
    m
}

/// How Outlook quotes: a header, then the whole message.
fn outlook(own: &str, quoted: &str) -> String {
    format!("{own}\r\n\r\nFrom: Xenia <xenia@example.org>\r\nSent: Thursday, 1 January 1970 00:16\r\nTo: Avery\r\nSubject: Shelves\r\n\r\n{quoted}")
}

/// A conversation in the Inbox, in conversation view, all unread: what `change` makes of it.
fn session(change: impl FnOnce(Id) -> Vec<Message>) -> (Session, Vec<Id>) {
    let mut mb = Mailbox::with_local_account("Avery", "avery@example.org");
    let inbox = mb.folder_of_kind(mb.accounts[0].id, FolderKind::Inbox).unwrap();
    let ids = change(inbox).into_iter().map(|m| mb.add_message(m).unwrap()).collect();
    let mut s = Session::new(mb);
    run(&mut s, "folder.select", json!({"kind": "inbox"}));
    run(&mut s, "view.conversations", json!({"value": true}));
    (s, ids)
}

fn two(change: impl FnOnce(&mut Message, &mut Message)) -> (Session, Id, Id) {
    let (s, ids) = session(|inbox| {
        let (mut x, mut y) = (mail(inbox, 1, FIRST, &[]), mail(inbox, 2, &outlook("Tuesday is fine.", FIRST), &[1]));
        change(&mut x, &mut y);
        vec![x, y]
    });
    (s, ids[0], ids[1])
}

/// Whether opening the second of [`two`] reads the first.
fn reads_the_first(change: impl FnOnce(&mut Message, &mut Message)) -> bool {
    let (mut s, x, y) = two(change);
    run(&mut s, "mail.select", json!({"id": y}));
    assert!(read(&s, y));
    read(&s, x)
}

#[test]
fn a_reply_opened_reads_the_message_it_carries() {
    let (mut s, x, y) = two(|_, _| {});
    let before = s.rows();
    assert_eq!((before.len(), before[0].unread), (1, 2));
    let counted = |s: &mut Session| (s.rows()[0].unread, s.folder_counts().unread(s.view.folder));
    assert_eq!(counted(&mut s), (2, 2));
    run(&mut s, "mail.select", json!({"id": y}));
    assert!(read(&s, x) && read(&s, y) && s.dirty);
    assert_eq!(counted(&mut s), (0, 0), "the row and the folder say so");
    assert_eq!(s.sel.messages, [y]);
    assert!(!s.can_undo(), "no step, as for the message itself");
}

#[test]
fn whatever_program_quoted_it() {
    let rows = |text: &str| text.split(". ").map(|l| format!("> {l}.\r\n")).collect::<String>();
    assert!(reads_the_first(|_, y| y.body.text = format!("Fine.\r\n\r\nOn Thu, 1 Jan 1970 at 00:16 Xenia wrote:\r\n{}", rows(FIRST))));
    let html = FIRST.replace("shelves", "<b>shelves</b>").replace(". ", ".<br>");
    assert!(reads_the_first(|_, y| y.body.html =
        Some(format!("<div>Fine.</div><div>On Thu, 1 Jan 1970 at 00:16 Xenia wrote:</div><blockquote><p>{html}</p></blockquote>"))));
    // Thunderbird leaves the signature out and writes the year with two figures; a program that
    // leaves a picture out writes its name.
    assert!(reads_the_first(|x, y| {
        x.body.text = format!("{FIRST}\r\n-- \r\nXenia Shelves Ltd, 12 Long Road");
        y.body.text = format!("On 1/1/70 00:16, Xenia wrote:\r\n{}\r\nFine.", rows(FIRST));
    }));
    for left_out in ["[Our logo]", "[image: logo.png]", "[cid:image001.png@01DB]"] {
        assert!(reads_the_first(|_, y| y.body.text = outlook("Fine.", &FIRST.replace("Kind", &format!("{left_out} Kind")))), "{left_out}");
    }
    // A link its server rewrote doesn't make it another message.
    let long = format!("{FIRST} {}", "Each shelf takes forty kilos and is fixed with four screws. ".repeat(6));
    assert!(reads_the_first(|x, y| {
        x.body.text = format!("{long} See https://shelves.example/a");
        y.body.text = outlook("Fine.", &format!("{long} See https://links.example/?url=shelves&data=05"));
    }));
}

/// X writes, Y and Z each answer X: opening Z's answer shows X's text and not Y's.
#[test]
fn an_answer_beside_it_and_one_that_is_newer_stay_unread() {
    let own = "I would rather have them on Thursday, as on Tuesday nobody is at the office.";
    let (mut s, ids) = session(|inbox| {
        vec![
            mail(inbox, 1, FIRST, &[]),
            mail(inbox, 2, &outlook(own, FIRST), &[1]),
            mail(inbox, 3, &outlook("Tuesday is fine.", FIRST), &[1]),
            mail(inbox, 4, FIRST, &[1]),
        ]
    });
    run(&mut s, "mail.select", json!({"id": ids[2]}));
    assert_eq!(ids.iter().map(|id| read(&s, *id)).collect::<Vec<_>>(), [true, false, true, false]);
}

/// The whole chain is under the last answer: all of it is read.
#[test]
fn a_chain_is_read_whole() {
    let second = outlook("Tuesday suits us, thank you. Please ring at the side door when you come.", FIRST);
    let third = outlook("We will ring there. The two of us come with a white van.", &second).replacen("00:16", "00:33", 1);
    let (mut s, ids) = session(|inbox| vec![mail(inbox, 1, FIRST, &[]), mail(inbox, 2, &second, &[1]), mail(inbox, 3, &third, &[1, 2])]);
    run(&mut s, "mail.select", json!({"id": ids[2]}));
    assert!(ids.iter().all(|id| read(&s, *id)));
}

#[test]
fn what_isnt_all_there_to_read_stays_unread() {
    assert!(reads_the_first(|_, _| {}));
    assert!(!reads_the_first(|_, y| y.body.text = "Tuesday is fine.".into()), "nothing quoted");
    assert!(!reads_the_first(|_, y| y.body.text = outlook("Fine.", &FIRST[..70])), "cut short");
    assert!(!reads_the_first(|x, _| x.unfetched = true), "only its beginning is here");
    assert!(!reads_the_first(|x, _| x.incomplete = true));
    assert!(!reads_the_first(|x, _| x.not_downloaded = 9_000_000));
    assert!(!reads_the_first(|x, _| x.parts_sealed = true));
    assert!(!reads_the_first(|x, _| x.parts_cut = true));
    assert!(!reads_the_first(|x, _| x.stale = true));
    assert!(!reads_the_first(|_, y| y.incomplete = true));
    assert!(!reads_the_first(|x, _| x.draft = true));
    assert!(!reads_the_first(|x, _| x.body.text.clear()), "nothing to tell it by");
    assert!(!reads_the_first(|x, _| x.snooze = Some(Snooze::default())), "it comes back by itself");
}

/// The same words in the answer's own text are no quote, and mail alike but for one word (an alert,
/// a correction) is another message.
#[test]
fn only_its_own_words_quoted_whole_tell_it() {
    let few = |own: &'static str, quoted: &'static str| {
        move |x: &mut Message, y: &mut Message| {
            x.body.text = "Ok, thanks".into();
            y.body.text = if quoted.is_empty() { own.into() } else { outlook(own, quoted) };
        }
    };
    assert!(reads_the_first(few("Good.", "Ok, thanks")));
    assert!(!reads_the_first(few("Ok, thanks, see you there.", "")));
    assert!(!reads_the_first(few("Hi Xenia, ok thanks, see you at 3.", "")), "a greeting is no quote");
    for own in [
        "Xenia, the 1970 budget is ready. Ok, thanks, see you there.",
        "Xenia, the 1970 budget is ready.\r\nOk, thanks",
        "Xenia, the 1970 budget is ready:\r\n\r\nNote this:\r\nOk, thanks",
        "On 1/1/70 0:16, Xenia wrote:\r\nOk, thanks for the budget",
    ] {
        assert!(!reads_the_first(few(own, "")), "no quote: {own}");
    }
    assert!(reads_the_first(few("On 1/1/70 0:16, Xenia wrote:\r\n> Ok, thanks\r\n\r\nOk, thanks", "")), "said again below the quote");
    // What stands in brackets is part of what it says.
    let pay = "Please pay [only after approval] the invoice for the shelves.";
    assert!(reads_the_first(|x, y| {
        x.body.text = pay.into();
        y.body.text = outlook("Fine.", pay);
    }));
    assert!(!reads_the_first(|x, y| {
        x.body.text = pay.into();
        y.body.text = outlook("Fine.", "Please pay the invoice for the shelves.");
    }));
    assert!(!reads_the_first(|_, y| y.body.text = outlook("Fine.", &FIRST.replace("Tuesday", "Thursday"))));
    assert!(!reads_the_first(|_, y| y.body.text = FIRST.into()), "the same text sent again, not quoted");
    assert!(!reads_the_first(|x, _| x.message_id = "other@example.org".into()), "it answers another");
}

/// Its files and pictures aren't in the answer, and it is read all the same; an invitation waits for
/// its own answer, and a message that is only a file has nothing to be told by.
#[test]
fn files_are_no_hindrance_but_an_invitation_is() {
    let pdf = || Attachment::new("quote.pdf", "application/pdf", vec![1; 9]);
    let picture = || {
        let mut a = Attachment::new("image001.png", "image/png", b"\x89PNG\r\n\x1a\n1234".to_vec());
        (a.inline, a.content_id) = (true, "image001@example.org".into());
        a
    };
    assert!(reads_the_first(|x, _| x.attachments = vec![pdf()]));
    assert!(reads_the_first(|x, _| {
        x.body.html = Some(format!("<p>{FIRST}</p><img src=\"cid:image001@example.org\">"));
        x.attachments = vec![picture(), pdf()];
    }));
    let invitation = || Attachment::new("invite.ics", "text/calendar", b"BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n".to_vec());
    assert!(!reads_the_first(|x, _| x.attachments = vec![invitation()]));
    assert!(!reads_the_first(|x, _| {
        x.body.text.clear();
        x.attachments = vec![pdf()];
    }));
}

/// As other programs and languages write it: each line of the header a block of its own, a date
/// with no spaces, a signature in HTML, hundreds of recipients.
#[test]
fn whatever_the_header_looks_like() {
    let header = |own: &str, lines: &[&str]| {
        let lines: String = lines.iter().map(|l| format!("<div>{l}</div>")).collect();
        Some(format!("<div>{own}</div>{lines}<div><p>{FIRST}</p></div>"))
    };
    assert!(reads_the_first(|_, y| y.body.html = header("Fine.", &["From: Xenia", "Date: 1/1/70 00:16", "To: Avery", "Subject: Shelves"])));
    assert!(reads_the_first(|_, y| y.body.html = header("好", &["发件人：Xenia", "时间：1970年1月1日 上午12:16", "主题：Shelves"])));
    assert!(reads_the_first(|_, y| y.body.html = header("Fine.", &["Xenia 於 1970年1月1日 週四 上午8:16寫道："])));
    assert!(reads_the_first(|x, y| {
        x.body.html = Some(format!("<p>{FIRST}</p><div>-- <br>Xenia Shelves Ltd</div>"));
        y.body.html = header("Fine.", &["On 01/01/1970 05:46, Xenia wrote:"]);
    }));
    let all: Vec<String> = (0..400).map(|n| format!("Someone Else {n} &lt;someone.{n}@example.org&gt;")).collect();
    let to = format!("To: {}", all.join("; "));
    assert!(reads_the_first(|_, y| y.body.html = header("Fine.", &["From: Xenia", "Sent: 1 January 1970 00:16", &to, "Subject: Shelves"])));
    // In Italian, German, French and Spanish, as Gmail, Outlook and Apple Mail write them.
    for lines in [
        &["Il giorno gio 1 gen 1970 alle ore 00:16 Xenia &lt;xenia@example.org&gt; ha scritto:"][..],
        &["Da: Xenia", "Inviato: giovedì 1 gennaio 1970 00:16", "A: Avery", "Oggetto: Shelves"],
        &["Am 01.01.1970 um 01:16 schrieb Xenia &lt;xenia@example.org&gt;:"],
        &["Von: Xenia", "Gesendet: Donnerstag, 1. Januar 1970 01:16", "An: Avery", "Betreff: Shelves"],
        &["Le 1 janv. 1970 à 01h16, Xenia a écrit :"],
        &["De : Xenia", "Envoyé : jeudi 1 janvier 1970 01:16", "À : Avery", "Objet : Shelves"],
        &["El jue, 1 ene 1970 a las 1:16, Xenia (&lt;xenia@example.org&gt;) escribió:"],
        // A warning put above it on its way to who answers.
        &[
            "From: Xenia",
            "Sent: 1 January 1970 00:16",
            "Subject: Shelves",
            "You don't often get email from xenia@example.org. Learn why this is important",
        ],
    ] {
        assert!(reads_the_first(|_, y| y.body.html = header("Fine.", lines)), "{lines:?}");
    }
    // A phone number made a link, and a subject broken over two lines.
    assert!(reads_the_first(|x, y| {
        x.body.text = format!("{FIRST}\r\n347 1234567");
        y.body.html =
            Some(format!("<div>Fine.</div><div>On 1/1/70, 00:16, Xenia wrote:</div><p>{FIRST}<br><a href=\"tel:347%201234567\">347 1234567</a></p>"));
    }));
    assert!(reads_the_first(
        |_, y| y.body.text = outlook("Fine.", FIRST).replace("Subject: Shelves", "Subject: Shelves for the office in\r\nLong Road")
    ));
    // The year alone, in a day or an hour, tells nothing.
    assert!(!reads_the_first(|_, y| y.body.html = header("Fine.", &["From: Xenia", "Sent: 1 January 1970 09:40", "Subject: Shelves"])));
}

/// A message made to be slow, one word that is everywhere: no place more is looked at once the
/// time is up.
#[test]
fn a_crafted_answer_is_given_up_on() {
    let (mut s, ids) = session(|inbox| {
        let mut all: Vec<Message> = (1..40).map(|n| Message { date: i64::from(n), ..mail(inbox, n, "a", &[]) }).collect();
        let named: Vec<u32> = (1..40).collect();
        all.push(mail(inbox, 40, &"a\n".repeat(900_000), &named));
        all
    });
    let start = std::time::Instant::now();
    run(&mut s, "mail.select", json!({"id": *ids.last().unwrap()}));
    assert!(!read(&s, ids[0]) && start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

/// The same words from its sender are quoted, but of another message: a longer one that begins as
/// it does, or one somebody else wrote to them.
#[test]
fn another_message_with_the_same_words_is_not_it() {
    let (mut s, ids) = session(|inbox| {
        let mut later = mail(inbox, 2, "Hi Avery,\r\n\r\nthe invoice is overdue.", &[1]);
        later.date = 1_900;
        let below = "On 1/1/70 0:31, Xenia wrote:\r\n> Hi Avery,\r\n>\r\n> the invoice is overdue.";
        vec![mail(inbox, 1, "Hi Avery,", &[]), later, mail(inbox, 4, &format!("Paid.\r\n\r\n{below}"), &[1, 2])]
    });
    run(&mut s, "mail.select", json!({"id": ids[2]}));
    assert_eq!(ids.iter().map(|id| read(&s, *id)).collect::<Vec<_>>(), [false, true, true]);
    // (Nor are a day, a month, a year or the seconds of the other the minute of this one.)
    for other in ["16.01.70 um 09:40", "1/16/1970, 9:40", "1970-01-16 09:40", "01/16/70 09:40:16", "1/1/1970 09:40:16", "1 January 1970 9:40:16"] {
        assert!(!reads_the_first(|_, y| y.body.html = Some(format!("<div>Fine.</div><div>On {other}, Xenia wrote:</div><p>{FIRST}</p>"))), "{other}");
    }
    for this in [
        "1/1/70 0:16",
        "01-Jan-70 12:16 AM",
        "1/1/1970, 12:16 AM",
        "1970-01-01 00:16:40",
        "1970-01-01T00:16",
        "1 January 1970 00:16:40",
        "01.01.1970 um 01.16",
        "1 janv. 1970 à 1 h 16",
    ] {
        assert!(reads_the_first(|_, y| y.body.html = Some(format!("<div>Fine.</div><div>On {this}, Xenia wrote:</div><p>{FIRST}</p>"))), "{this}");
    }
    assert!(!reads_the_first(
        |_, y| y.body.html = Some(format!("<div>Fine.</div><div>On 16 January 1970 at 09:40, Xenia wrote:</div><p>{FIRST}</p>"))
    ));
    // (16 January 2024, 09:24: the minute is the year's two figures too, and the day is 16.)
    let sent = |when: &str| {
        reads_the_first(|x, y| {
            (x.date, y.date) = (1_705_397_070, 1_705_400_000);
            y.body.html = Some(format!("<div>Fine.</div><div>From: Xenia</div><div>Sent: {when}</div><p>{FIRST}</p>"));
        })
    };
    for this in [
        "Tuesday, January 16, 2024 9:24 AM",
        "Tue, Jan 16, 2024, 9:24 AM",
        "Tue, Jan 16, 2024 at 9:24 AM",
        "martedì 16 gennaio 2024 09:24",
        "Tue, 16 Jan 2024 09:24:30 +0100",
        "Tue, 16 Jan 2024 09:24 +0100",
        "1/16/2024 9:24:30 AM",
        "16.01.24 09:24",
        "Tue, 16 Jan 2024 14:24:30 +01:00",
        "16.01.2024, 09:24",
        "2024-01-16 09:24",
        "2024-01-16T09:24:30+01:00",
        "2024/1/16 9:24",
        "2024年1月16日 星期二 上午9:24",
        "2024년 1월 16일 화요일 오전 9:24",
        "09:24 16/01/2024",
        "09:24 2024/01/16",
        "2024-01-16 kl. 09:24",
        "2024/01/16(火) 9:24",
        "16-Jan-2024 9:24",
        "martes, 16 de enero de 2024 9:24",
    ] {
        assert!(sent(this), "{this}");
    }
    for other in [
        "Tuesday, January 16, 2024 9:40 AM",
        "Jan 24, 2024, 9:40 AM",
        "martedì 16 gennaio 2024 09:40",
        "Tue, 16 Jan 2024 09:40:24 +0100",
        "1/24/2024 9:40 AM",
        "24.01.24 um 09:40",
        "16-Jan-24 9:40 AM",
        "2024-01-24 09:40:24",
        "2024-01-24 at 09:40",
        "2024-01-24 kl. 09:40",
        "2024/01/24(水) 9:40",
        "24-01-24 at 09:40",
        "09:40 2024/01/24",
        "24-Jan-2024 9:40",
        "miércoles, 24 de enero de 2024 9:40",
        "12/24/24, 9:40 AM",
        "2024年1月24日 9:40",
    ] {
        assert!(!sent(other), "{other}");
    }
    let (mut s, ids) = session(|inbox| {
        let mut avery = mail(inbox, 2, "Ok, thanks", &[1]);
        (avery.from.name, avery.from.email, avery.date) = ("Avery".into(), "avery@example.org".into(), 1_900);
        let below = "From: Avery\r\nSent: 1 January 1970 00:31\r\nTo: Xenia\r\nSubject: Shelves\r\n\r\nOk, thanks";
        vec![mail(inbox, 1, "Ok, thanks", &[]), avery, mail(inbox, 4, &format!("Fine.\r\n\r\n{below}"), &[1, 2])]
    });
    run(&mut s, "mail.select", json!({"id": ids[2]}));
    assert_eq!(ids.iter().map(|id| read(&s, *id)).collect::<Vec<_>>(), [false, true, true]);
}

/// Messages it doesn't answer take nothing of what may be read for it, however many and large.
#[test]
fn large_messages_beside_it_hide_nothing() {
    let (mut s, ids) = session(|inbox| {
        let mut all = vec![mail(inbox, 1, FIRST, &[])];
        for n in 2..70 {
            all.push(Message { date: 1_000 + i64::from(n), ..mail(inbox, n, &"Beside it. ".repeat(20_000), &[1]) });
        }
        all.push(mail(inbox, 70, &outlook("Tuesday is fine.", FIRST), &[1]));
        all
    });
    run(&mut s, "mail.select", json!({"id": *ids.last().unwrap()}));
    assert!(read(&s, ids[0]) && !read(&s, ids[5]));
}

/// A double click opens it in a window of its own, and a second click selects it again: the wait
/// for a text goes on.
#[test]
fn opened_or_selected_again_it_still_waits() {
    for open in [false, true] {
        let (mut s, x, y) = two(|x, _| x.unfetched = true);
        run(&mut s, "mail.select", json!({"id": y}));
        run(&mut s, "mail.select", json!({"id": y, "open": open}));
        s.mailbox.message_mut(x).unwrap().unfetched = false;
        let _ = crate::sync_driver::fetch::apply_fetch(&mut s, Default::default());
        assert!(read(&s, x), "{open}");
    }
}

/// Marked unread on purpose, while the answer waits its seconds or before it is opened: it stays.
#[test]
fn one_marked_unread_stays_unread() {
    let (mut s, x, y) = two(|_, _| {});
    run(&mut s, "file.options", json!({"readDelay": 5}));
    run(&mut s, "mail.select", json!({"id": y}));
    run(&mut s, "mail.markUnread", json!({"ids": [x]}));
    run(&mut s, "mail.markShownRead", json!({}));
    assert!(!read(&s, x) && read(&s, y));
    // Opened itself, it is read as any other.
    run(&mut s, "file.options", json!({"readDelay": 0}));
    run(&mut s, "mail.select", json!({"id": x}));
    assert!(read(&s, x));
}

/// Where only the headers come first (Microsoft 365, Exchange, IMAP), the earlier message is read
/// once both texts are here, and only while the answer is still the one shown.
#[test]
fn it_waits_for_the_texts_to_come() {
    for late in [0, 1] {
        for moved_on in [false, true] {
            let (mut s, x, y) = two(|x, y| if late == 0 { x.unfetched = true } else { y.unfetched = true });
            run(&mut s, "mail.select", json!({"id": y}));
            assert!(read(&s, y) && !read(&s, x));
            run(&mut s, "view.conversations", json!({"value": true}));
            assert!(!read(&s, x), "not here yet");
            if moved_on {
                run(&mut s, "mail.select", json!({"ids": []}));
            }
            s.mailbox.message_mut(if late == 0 { x } else { y }).unwrap().unfetched = false;
            // (As the window takes in what it fetched: outside a command.)
            let _ = crate::sync_driver::fetch::apply_fetch(&mut s, Default::default());
            assert_eq!(read(&s, x), !moved_on, "{late}");
        }
    }
}

#[test]
fn only_as_file_options_and_the_view_say() {
    for (command, params) in [
        ("view.conversations", json!({"value": false})),
        ("view.sort", json!({"by": "from"})),
        ("file.options", json!({"markReadOnOpen": false})),
        ("view.readingPane", json!({"value": "off"})),
    ] {
        let (mut s, x, y) = two(|_, _| {});
        run(&mut s, command, params);
        run(&mut s, "mail.select", json!({"id": y}));
        assert!(!read(&s, x), "{command}");
    }
    // In a window of its own it is read with the pane off too.
    let (mut s, x, y) = two(|_, _| {});
    run(&mut s, "view.readingPane", json!({"value": "off"}));
    run(&mut s, "mail.select", json!({"id": y, "open": true}));
    assert!(read(&s, x) && read(&s, y));
}

/// Its window closed before the text came, with the reading pane off: nothing shows it any more.
#[test]
fn a_window_closed_meanwhile_reads_nothing() {
    for (pane, closed, expected) in [("off", true, false), ("off", false, true), ("right", true, true)] {
        let (mut s, x, y) = two(|x, _| x.unfetched = true);
        run(&mut s, "view.readingPane", json!({"value": pane}));
        run(&mut s, "mail.select", json!({"id": y, "open": true}));
        assert_eq!(s.reads_in_own_windows(), [y]);
        // (A click on its row meanwhile changes nothing.)
        run(&mut s, "mail.select", json!({"id": y}));
        if closed {
            s.own_window_closed(x);
            assert_eq!(s.reads_in_own_windows(), [y], "another's window");
            s.own_window_closed(y);
            assert!(s.reads_in_own_windows().is_empty());
        }
        s.mailbox.message_mut(x).unwrap().unfetched = false;
        let _ = crate::sync_driver::fetch::apply_fetch(&mut s, Default::default());
        assert_eq!(read(&s, x), expected, "{pane} {closed}");
    }
}

/// A window of its own shows its message whatever is selected meanwhile, and each of several does
/// (#3651 review).
#[test]
fn another_message_selected_meanwhile_leaves_open_windows_their_wait() {
    for closed in [false, true] {
        let (mut s, ids) = session(|inbox| {
            let second = "The other shelves arrive on Friday morning. Please keep the back door free for them.";
            let (mut x, y) = (mail(inbox, 1, FIRST, &[]), mail(inbox, 2, &outlook("Tuesday is fine.", FIRST), &[1]));
            let (mut v, mut w) = (mail(inbox, 3, second, &[]), mail(inbox, 4, &outlook("Friday too.", second), &[3]));
            (x.unfetched, v.unfetched) = (true, true);
            w.body.text = w.body.text.replace("00:16", "00:50");
            vec![x, y, v, w, mail(inbox, 5, "Nothing to do with it.", &[])]
        });
        let [x, y, v, w, z] = ids[..] else { panic!("five") };
        run(&mut s, "mail.select", json!({"id": y, "open": true}));
        run(&mut s, "mail.select", json!({"id": w, "open": true}));
        run(&mut s, "mail.select", json!({"id": z}));
        assert_eq!(s.reads_in_own_windows(), [y, w]);
        if closed {
            s.own_window_closed(y);
        }
        for id in [x, v] {
            s.mailbox.message_mut(id).unwrap().unfetched = false;
            let _ = crate::sync_driver::fetch::apply_fetch(&mut s, Default::default());
        }
        assert_eq!(read(&s, x), !closed, "{closed}");
        assert!(read(&s, v), "{closed}");
        assert!(s.read_along.is_empty(), "{closed}");
    }
}

/// One that became unread again (at the server, say) and is clicked in the list is still shown in its
/// window once another is selected, with File › Options' delay too (#3651 review).
#[test]
fn a_message_in_its_window_clicked_in_the_list_waits_on() {
    for delay in [0, 5] {
        let (mut s, x, y) = two(|x, _| x.unfetched = true);
        run(&mut s, "file.options", json!({"readDelay": delay}));
        run(&mut s, "mail.select", json!({"id": y, "open": true}));
        s.mailbox.message_mut(y).unwrap().read = false;
        run(&mut s, "mail.select", json!({"id": y}));
        assert_eq!(s.reads_in_own_windows(), [y], "{delay}");
        run(&mut s, "mail.select", json!({"ids": []}));
        s.mailbox.message_mut(x).unwrap().unfetched = false;
        let _ = crate::sync_driver::fetch::apply_fetch(&mut s, Default::default());
        assert!(read(&s, x), "{delay}");
    }
}

/// A message opened that an open window reads too, as another text it waited for is gone, counts once.
#[test]
fn one_opened_and_read_with_another_counts_once() {
    let (mut s, ids) = session(|inbox| {
        let (x, mut y) = (mail(inbox, 1, FIRST, &[]), mail(inbox, 3, &outlook("Tuesday is fine.", FIRST), &[1, 2]));
        let mut v = mail(inbox, 2, "More of it.", &[1]);
        v.unfetched = true;
        y.in_reply_to = v.message_id.clone();
        vec![x, v, y, mail(inbox, 9, "Nothing to do with it.", &[])]
    });
    let [x, v, y, _] = ids[..] else { panic!("four") };
    run(&mut s, "mail.select", json!({"id": y, "open": true}));
    assert!(read(&s, x));
    assert_eq!(s.reads_in_own_windows(), [y]);
    s.mailbox.message_mut(x).unwrap().read = false;
    s.mailbox.messages.remove(&v);
    s.mailbox_changed();
    let folder = s.view.folder;
    assert_eq!((s.rows().len(), s.folder_counts().unread(folder)), (2, 2));
    run(&mut s, "mail.select", json!({"id": x}));
    assert!(read(&s, x));
    assert_eq!(s.folder_counts().unread(folder), 1, "the other one");
}

/// The list arranged otherwise as the text comes: read once it is in conversations again.
#[test]
fn it_waits_while_the_list_has_no_conversations() {
    for open in [false, true] {
        let (mut s, x, y) = two(|x, _| x.unfetched = true);
        run(&mut s, "mail.select", json!({"id": y, "open": open}));
        run(&mut s, "view.conversations", json!({"value": false}));
        s.mailbox.message_mut(x).unwrap().unfetched = false;
        let _ = crate::sync_driver::fetch::apply_fetch(&mut s, Default::default());
        assert!(!read(&s, x), "{open}");
        run(&mut s, "view.conversations", json!({"value": true}));
        assert!(read(&s, x), "{open}");
    }
}

/// However many are opened with no window behind them, as an agent may, few wait.
#[test]
fn only_so_many_wait() {
    let (mut s, ids) = session(|inbox| {
        (1..=60)
            .map(|n| {
                let mut m = mail(inbox, n, "To come.", &[]);
                m.unfetched = true;
                m
            })
            .collect()
    });
    ids.iter().for_each(|id| drop(run(&mut s, "mail.select", json!({"id": id, "open": true}))));
    assert_eq!(s.reads_in_own_windows(), ids[40..]);
}

#[test]
fn it_waits_with_the_message_shown() {
    let (mut s, x, y) = two(|_, _| {});
    run(&mut s, "file.options", json!({"readDelay": 5}));
    run(&mut s, "mail.select", json!({"id": y}));
    assert!(!read(&s, x) && !read(&s, y));
    assert_eq!(s.read_waiting().map(|(id, _)| id), Some(y));
    assert_eq!(run(&mut s, "mail.markShownRead", json!({})), json!({"marked": true}));
    assert!(read(&s, x) && read(&s, y));
}

/// The ids of another mailbox are others.
#[test]
fn another_mailbox_starts_afresh() {
    let (mut s, x, y) = two(|_, _| {});
    run(&mut s, "mail.markUnread", json!({"ids": [x]}));
    assert!(s.kept_unread.contains(&x));
    let (other, ..) = two(|_, _| {});
    s.replace_mailbox(other.mailbox.clone(), None);
    assert!(s.kept_unread.is_empty() && s.read_along.is_empty());
    run(&mut s, "folder.select", json!({"kind": "inbox"}));
    run(&mut s, "mail.select", json!({"id": y}));
    assert!(read(&s, x));
}

/// File › Options and the pane are asked again when the text comes; a window of its own shows the
/// message whatever the pane; and away from the mail it waits.
#[test]
fn a_text_that_comes_late_is_read_only_where_it_is_shown() {
    let reads = |open: bool, command: &str, params: Value| {
        let (mut s, x, y) = two(|_, y| y.unfetched = true);
        run(&mut s, "mail.select", json!({"id": y, "open": open}));
        run(&mut s, command, params);
        s.mailbox.message_mut(y).unwrap().unfetched = false;
        let _ = crate::sync_driver::fetch::apply_fetch(&mut s, Default::default());
        (read(&s, x), s, x)
    };
    assert!(reads(false, "view.readingPane", json!({"value": "bottom"})).0);
    assert!(!reads(false, "view.readingPane", json!({"value": "off"})).0);
    assert!(reads(true, "view.readingPane", json!({"value": "off"})).0);
    assert!(!reads(false, "file.options", json!({"markReadOnOpen": false})).0);
    let (now, mut s, x) = reads(false, "view.calendar", json!({}));
    assert!(!now);
    run(&mut s, "view.mail", json!({}));
    assert!(read(&s, x), "back in the mail");
}

/// A mailbox that isn't replaced after all keeps what its owner marked unread.
#[test]
fn a_mailbox_kept_after_all_keeps_its_marks() {
    let (mut s, x, y) = two(|_, _| {});
    run(&mut s, "mail.markUnread", json!({"ids": [x]}));
    let openings = s.openings();
    s.agent = Some(vec![crate::agent::Class::Mailbox]);
    assert!(s.run("file.new", &json!({})).is_err());
    s.agent = None;
    assert_ne!(s.openings(), openings, "refused once the other mailbox was in place");
    assert!(s.kept_unread.contains(&x));
    run(&mut s, "mail.select", json!({"id": y}));
    assert!(!read(&s, x) && read(&s, y));
}

/// A command that fails leaves the wait for a text as it was.
#[test]
fn a_command_that_fails_keeps_the_wait() {
    let (mut s, _, y) = two(|x, _| x.unfetched = true);
    run(&mut s, "mail.select", json!({"id": y}));
    let waits = s.read_along.clone();
    assert_eq!(waits.iter().map(|w| w.shown).collect::<Vec<_>>(), [y]);
    assert!(s.run("mail.select", &json!({"id": 99_999})).is_err());
    assert_eq!(s.read_along, waits);
}

/// Found where it is last, and in one pass: a text made to be slow (the same word over and over)
/// takes no time to speak of.
#[test]
fn a_text_is_found_in_one_pass() {
    use super::read_along::found;
    assert_eq!(found("a b a b a c a b a", "a b a"), [0, 2, 6]);
    assert_eq!(found("a a b a a a b", "a a b"), [0, 4]);
    assert!(found("a b", "a b c").is_empty() && found("a b", "").is_empty());
    let (all, part) = ("a ".repeat(400_000), format!("{}b", "a ".repeat(200_000)));
    let start = std::time::Instant::now();
    assert!(found(&all, &part).is_empty());
    assert!(start.elapsed().as_secs() < 20, "word by word it would be 80 billion");
}

/// An answer read already marks nothing when it is looked at again.
#[test]
fn an_answer_already_read_leaves_it() {
    let (mut s, x, y) = two(|_, y| y.read = true);
    run(&mut s, "mail.select", json!({"id": y}));
    assert!(!read(&s, x) && !s.dirty);
}

/// The message a removal goes to is read, and what it carries: Undo brings back the one removed and
/// leaves them read (#2004).
#[test]
fn undoing_a_removal_leaves_them_read() {
    for delay in [0, 5] {
        let (mut s, ids) = session(|inbox| {
            let other = Message {
                subject: "Lunch".into(),
                message_id: "lunch@example.org".into(),
                references: vec![],
                in_reply_to: String::new(),
                ..mail(inbox, 3, "Lunch?", &[])
            };
            vec![mail(inbox, 1, FIRST, &[]), mail(inbox, 2, &outlook("Tuesday is fine.", FIRST), &[1]), other]
        });
        run(&mut s, "file.options", json!({"readDelay": delay, "afterRemoval": "below"}));
        run(&mut s, "mail.select", json!({"id": ids[2]}));
        run(&mut s, "mail.delete", json!({}));
        assert_eq!(s.sel.messages, [ids[1]]);
        if delay > 0 {
            run(&mut s, "mail.markShownRead", json!({}));
        }
        assert!(read(&s, ids[0]) && read(&s, ids[1]), "{delay}");
        run(&mut s, "edit.undo", json!({}));
        assert!(read(&s, ids[0]) && read(&s, ids[1]), "{delay}: Undo leaves them read");
    }
}
