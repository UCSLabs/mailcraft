// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Sieve script MailCraft writes and reads back.

use mailcraft_model::auto_replies::{AutoReplyStatus, ExternalAudience};
use proptest::prelude::*;

use crate::sieve::*;

fn owner() -> Owner {
    Owner { domain: "example.org".into(), addresses: vec!["ada@example.org".into(), "ada.lovelace@example.org".into()] }
}

fn on(internal: &str, external: &str) -> Vacation {
    Vacation {
        status: AutoReplyStatus::AlwaysEnabled,
        start: None,
        end: None,
        internal: internal.into(),
        external: external.into(),
        audience: ExternalAudience::All,
    }
}

/// The script's tokens with every string's value blanked: its shape.
fn shape(script: &str) -> Vec<Tok> {
    tokens(script).unwrap().into_iter().map(|t| if let Tok::Str(_) = t { Tok::Str(String::new()) } else { t }).collect()
}

/// 2026-11-24 08:00 UTC and a week later.
const START: i64 = 1_795_507_200;
const END: i64 = START + 7 * 86_400;

#[test]
fn replies_always_on_are_one_vacation_for_inside_and_one_for_outside() {
    let script = vacation_script(&on("In the office on Monday.", "Back on Monday."), &owner());
    assert_eq!(
        script,
        "# MailCraft: automatic replies kept on this server. Changed elsewhere, MailCraft leaves it as it is.\r\n\
         require [\"vacation\"];\r\n\
         if address :domain :is \"from\" \"example.org\" {\r\n    \
         vacation :days 7 :addresses [\"ada@example.org\", \"ada.lovelace@example.org\"] :handle \"mailcraft-internal-2e7f438ff416756c\" \"In the office on Monday.\";\r\n\
         } else {\r\n    \
         vacation :days 7 :addresses [\"ada@example.org\", \"ada.lovelace@example.org\"] :handle \"mailcraft-external-44ac74d14291558d\" \"Back on Monday.\";\r\n\
         }\r\n"
    );
    assert_eq!(read_vacation(&script), Some(on("In the office on Monday.", "Back on Monday.")));
}

#[test]
fn a_time_range_is_a_currentdate_test_in_utc() {
    let vacation = Vacation { status: AutoReplyStatus::Scheduled, start: Some(START), end: Some(END), ..on("in", "out") };
    let script = vacation_script(&vacation, &owner());
    assert!(script.contains("require [\"vacation\", \"date\", \"relational\"];"), "{script}");
    assert!(
        script.contains(
            "if allof (currentdate :zone \"+0000\" :value \"ge\" \"iso8601\" \"2026-11-24T08:00:00\", currentdate :zone \"+0000\" :value \"lt\" \"iso8601\" \"2026-12-01T08:00:00\") {"
        ),
        "{script}"
    );
    assert_eq!(read_vacation(&script), Some(vacation));
}

/// Text of several lines in a reply sent during a time range is the reply's own, line for line:
/// the block's indentation stays out of its string (#2058).
#[test]
fn a_reply_of_several_lines_during_a_time_range_keeps_its_lines() {
    let text = "First\nSecond\n  indented \"quoted\" \\ end";
    let always = on(text, "Out\nthere");
    let ranged = Vacation { status: AutoReplyStatus::Scheduled, start: Some(START), end: Some(END), ..always.clone() };
    let script = vacation_script(&ranged, &owner());
    assert!(!script.contains("    Second") && !script.contains("    there"), "{script}");
    let read = read_vacation(&script).unwrap();
    assert_eq!((read.internal.as_str(), read.external.as_str()), (text, "Out\nthere"));
    assert_eq!(read, ranged);
    assert_eq!(read_vacation(&vacation_script(&always, &owner())).unwrap().internal, read.internal);
}

#[test]
fn nobody_outside_gets_no_reply_outside() {
    let vacation = Vacation { audience: ExternalAudience::None, external: String::new(), ..on("in", "") };
    let script = vacation_script(&vacation, &owner());
    assert!(!script.contains("mailcraft-external") && !script.contains("} else {"), "{script}");
    assert_eq!(read_vacation(&script), Some(vacation));
}

/// A blank reply inside the organisation, the one outside filled in, sends nobody inside an empty
/// message (#2058): no `vacation` with an empty reason is written, a comment stands in its place,
/// and the replies read back as on, the inside one blank.
#[test]
fn a_blank_reply_is_never_written_as_an_empty_vacation() {
    for blank in ["", "  ", "\r\n\t", "\u{7}"] {
        let vacation = on(blank, "Back on Monday.");
        let script = vacation_script(&vacation, &owner());
        assert!(!script.contains(":handle \"mailcraft-internal") && !script.contains("\"\";"), "{script}");
        assert!(script.contains("# mailcraft-internal: the reply is blank, so none is sent\r\n"), "{script}");
        assert!(script.contains(":handle \"mailcraft-external-") && script.contains("\" \"Back on Monday.\";"), "{script}");
        assert!(crate::sieve_check::check(&script, None).is_ok(), "{script}");
        let read = read_vacation(&script).unwrap();
        assert_eq!(read, on("", "Back on Monday."), "{script}");
        // So does a blank one outside, during a time range too, and both blank.
        let ranged = Vacation { status: AutoReplyStatus::Scheduled, start: Some(START), end: Some(END), ..on("In.", blank) };
        let script = vacation_script(&ranged, &owner());
        assert!(!script.contains(":handle \"mailcraft-external") && script.contains("    # mailcraft-external: the reply"), "{script}");
        assert_eq!(read_vacation(&script), Some(Vacation { external: String::new(), ..ranged }));
        let both = vacation_script(&on(blank, blank), &owner());
        assert!(!both.contains("vacation :"), "{both}");
        assert_eq!(read_vacation(&both), Some(on("", "")));
        // With no domain to tell the organisation by, the one reply there is.
        let nobody = Owner { domain: String::new(), ..owner() };
        let script = vacation_script(&on("In.", blank), &nobody);
        assert!(!script.contains("vacation :"), "{script}");
        assert_eq!(read_vacation(&script).map(|v| (v.status, v.audience)), Some((AutoReplyStatus::AlwaysEnabled, ExternalAudience::All)));
    }
    // A reply that only says the comment's words is a reply, in its string.
    let words = "# mailcraft-internal: the reply is blank, so none is sent";
    assert_eq!(read_vacation(&vacation_script(&on(words, "x"), &owner())), Some(on(words, "x")));
}

#[test]
fn replies_off_keep_mail_and_send_nothing() {
    let vacation = Vacation { status: AutoReplyStatus::Disabled, ..on("in", "out") };
    let script = vacation_script(&vacation, &owner());
    // (No explicit `keep`: a rule after it that files mail away would leave a copy in the Inbox.)
    assert!(!script.contains("vacation ") && !script.contains("keep;") && !script.contains("require"), "{script}");
    assert_eq!(read_vacation(&script).map(|v| v.status), Some(AutoReplyStatus::Disabled));
}

#[test]
fn a_script_of_another_shape_is_not_read_as_mailcrafts() {
    for script in [
        "require \"vacation\";\r\nvacation \"Away\";\r\n",
        "",
        "# MailCraft: automatic replies kept on this server. Changed elsewhere, MailCraft leaves it as it is.\r\nvacation :handle \"other\" \"x\";\r\n",
        "# MailCraft: automatic replies kept on this server. Changed elsewhere, MailCraft leaves it as it is.\r\n\"unterminated",
    ] {
        assert_eq!(read_vacation(script), None, "{script:?}");
    }
}

#[test]
fn the_reader_knows_comments_text_blocks_numbers_and_escapes() {
    let script =
        "# a comment\r\n/* a\r\nblock */ if size :over 100K { vacation text: # note\r\nline one\r\n..dotted\r\n.\r\n; }\r\nx \"a\\\"b\\\\c\\d\";";
    assert_eq!(
        tokens(script).unwrap(),
        vec![
            Tok::Ident("if".into()),
            Tok::Ident("size".into()),
            Tok::Tag("over".into()),
            Tok::Num(100 * 1024),
            Tok::Punct('{'),
            Tok::Ident("vacation".into()),
            Tok::Str("line one\n.dotted\n".into()),
            Tok::Punct(';'),
            Tok::Punct('}'),
            Tok::Ident("x".into()),
            Tok::Str("a\"b\\cd".into()),
            Tok::Punct(';'),
        ]
    );
    for broken in ["\"open", "/* open", "text:\r\nno end\r\n", "text: junk\r\n.\r\n", "99999999999999999999G", "@", ":"] {
        assert_eq!(tokens(broken), None, "{broken:?}");
    }
    assert_eq!(tokens(&"#".repeat(MAX_SCRIPT + 1)), None);
}

#[test]
fn values_that_look_like_sieve_stay_values() {
    // (#2057) A reply, an address or a domain with quotes, backslashes, line breaks, lone dots,
    // comments, semicolons or braces in it is one string: the script has the shape it has with
    // plain words, and reads back as what was written.
    let nasty = "Away\" ; discard ; # \r\n.\r\n\\\";\nredirect \"x@example.net\";\r\n/* } */ text:\r\nhi\r\n.\r\n}";
    let plain = vacation_script(&on("in", "out"), &Owner { domain: "example.org".into(), addresses: vec!["ada@example.org".into()] });
    let script = vacation_script(&on(nasty, nasty), &Owner { domain: nasty.into(), addresses: vec![nasty.into()] });
    assert_eq!(shape(&script), shape(&plain));
    let read = read_vacation(&script).unwrap();
    assert_eq!(read.internal, as_written(nasty));
    assert_eq!(read.external, as_written(nasty));
}

proptest! {
    #[test]
    fn any_value_is_one_string(text in proptest::collection::vec(prop_oneof![
        Just('"'), Just('\\'), Just('\r'), Just('\n'), Just('.'), Just('#'), Just(';'), Just('{'), Just('}'), Just('/'), Just('*'),
        Just('\0'), Just('\u{7}'), any::<char>(),
    ], 0..200).prop_map(|cs| cs.into_iter().collect::<String>())) {
        prop_assert_eq!(tokens(&quoted(&text)), Some(vec![Tok::Str(as_written(&text))]));
    }

    #[test]
    fn any_replies_keep_the_scripts_shape(internal in ".{0,80}", external in ".{0,80}", domain in ".{0,30}", address in ".{0,30}") {
        let owner = Owner { domain: if domain.is_empty() { "x".into() } else { domain }, addresses: vec![address] };
        let plain = vacation_script(&on("a", "b"), &Owner { domain: "x".into(), addresses: vec!["c".into()] });
        // (A blank reply is a comment instead, #2058: its own test.)
        prop_assume!(!is_blank(&internal) && !is_blank(&external));
        let script = vacation_script(&on(&internal, &external), &owner);
        prop_assert_eq!(shape(&script), shape(&plain));
        let read = read_vacation(&script).unwrap();
        prop_assert_eq!(read.internal, as_written(&internal));
        prop_assert_eq!(read.external, as_written(&external));
    }

    #[test]
    fn arbitrary_scripts_never_panic(script in ".{0,400}") {
        let _ = tokens(&script);
        let _ = read_vacation(&script);
        let with_header = format!("{HEADER}\r\n{script}");
        let _ = read_vacation(&with_header);
    }
}

/// A text with everything that could end a string or a comment early.
const AWKWARD: &str = "Back \"Monday\".\r\n# not a comment\\n\\\nvacation \"x\"; */ keep;  ";

#[test]
fn replies_turned_off_keep_both_texts_and_who_outside_got_one() {
    for audience in [ExternalAudience::All, ExternalAudience::None] {
        let off = Vacation { status: AutoReplyStatus::Disabled, audience, ..on(AWKWARD, "Away until Monday.") };
        let script = vacation_script(&off, &owner());
        // Nothing of it is Sieve: the server sends no reply and needs no extension.
        assert_eq!(tokens(&script), Some(vec![]), "{script}");
        assert!(script.lines().all(|l| l.starts_with('#')), "{script}");
        let back = read_vacation(&script).unwrap();
        assert_eq!(back, Vacation { internal: as_written(AWKWARD), ..off.clone() }, "{script}");
        // Turned on again from what was read, the replies are the ones there were.
        let again = vacation_script(&Vacation { status: AutoReplyStatus::AlwaysEnabled, ..back }, &owner());
        assert_eq!(again, vacation_script(&Vacation { status: AutoReplyStatus::AlwaysEnabled, ..off }, &owner()));
    }
}

#[test]
fn the_text_for_outside_is_kept_while_nobody_outside_gets_one() {
    let inside_only = Vacation { audience: ExternalAudience::None, ..on("In the office on Monday.", AWKWARD) };
    let script = vacation_script(&inside_only, &owner());
    // One reply goes out, the one for inside; the other is a comment.
    assert_eq!(tokens(&script).unwrap().iter().filter(|t| **t == Tok::Ident("vacation".into())).count(), 1, "{script}");
    assert!(!script.contains("} else {"), "{script}");
    assert_eq!(read_vacation(&script), Some(Vacation { external: as_written(AWKWARD), ..inside_only.clone() }), "{script}");
    // In a time range too, where the replies are indented: the comment stays at the end.
    let scheduled = Vacation { status: AutoReplyStatus::Scheduled, start: Some(START), end: Some(END), ..inside_only };
    let script = vacation_script(&scheduled, &owner());
    assert_eq!(read_vacation(&script), Some(Vacation { external: as_written(AWKWARD), ..scheduled }), "{script}");
}

#[test]
fn a_blank_text_is_not_kept_and_an_off_script_of_before_reads_as_it_did() {
    let off = Vacation { status: AutoReplyStatus::Disabled, audience: ExternalAudience::None, ..on(" \r\n", "") };
    let script = vacation_script(&off, &owner());
    assert_eq!(script, format!("{}\r\n# Automatic replies are off.\r\n", script.lines().next().unwrap()));
    assert_eq!(read_vacation(&script), Some(Vacation { internal: String::new(), ..off }));
}

proptest! {
    /// Whatever the texts, a script with the replies off is comments alone, and gives them back.
    #[test]
    fn any_texts_kept_while_off_come_back_and_are_never_sieve(internal in any::<String>(), external in any::<String>(), all in any::<bool>()) {
        let audience = if all { ExternalAudience::All } else { ExternalAudience::None };
        let off = Vacation { status: AutoReplyStatus::Disabled, audience, ..on(&internal, &external) };
        let script = vacation_script(&off, &owner());
        prop_assert_eq!(tokens(&script), Some(vec![]));
        let kept = |t: &str| if is_blank(t) { String::new() } else { as_written(t) };
        prop_assert_eq!(read_vacation(&script), Some(Vacation { internal: kept(&internal), external: kept(&external), ..off }));
    }
}

/// The handle of the reply for inside in `script`.
fn inside_handle(script: &str) -> String {
    let all = tokens(script).unwrap();
    let at = all.iter().position(|t| *t == Tok::Tag("handle".into())).unwrap();
    let Some(Tok::Str(handle)) = all.get(at + 1) else { panic!("{script}") };
    handle.clone()
}

/// A server answers a sender once in seven days for each handle, whatever the text (RFC 5230
/// §4.2): a corrected text, or another time range, has a handle of its own, so it reaches those
/// already answered (#2107). The same replies written again keep theirs.
#[test]
fn a_changed_reply_or_time_range_has_a_handle_of_its_own() {
    let first = Vacation { status: AutoReplyStatus::Scheduled, start: Some(START), end: Some(END), ..on("Back on Monday.", "Away.") };
    let handle = inside_handle(&vacation_script(&first, &owner()));
    assert!(handle.starts_with("mailcraft-internal-") && handle.len() == "mailcraft-internal-".len() + 16, "{handle}");
    assert_eq!(inside_handle(&vacation_script(&first.clone(), &owner())), handle);
    // (A line break the script writes its own way is the same text.)
    let same = Vacation { internal: "Back on Monday.".into(), ..first.clone() };
    assert_eq!(inside_handle(&vacation_script(&same, &owner())), handle);
    let corrected = Vacation { internal: "Back on Tuesday.".into(), ..first.clone() };
    let later = Vacation { start: Some(END), end: Some(END + 86_400), ..first.clone() };
    let always = Vacation { status: AutoReplyStatus::AlwaysEnabled, start: None, end: None, ..first.clone() };
    let mut seen = vec![handle];
    for other in [corrected, later, always] {
        let script = vacation_script(&other, &owner());
        let handle = inside_handle(&script);
        assert!(!seen.contains(&handle), "{script}");
        seen.push(handle);
        // And is read back as the reply it is.
        assert_eq!(read_vacation(&script), Some(other));
    }
    // The other reply's handle goes by its own text.
    let script = vacation_script(&Vacation { external: "Away until Tuesday.".into(), ..first.clone() }, &owner());
    assert_eq!(inside_handle(&script), seen[0]);
    // A script with the handles of before the digest is still read.
    let old = vacation_script(&first, &owner()).replace(&seen[0], "mailcraft-internal");
    assert_eq!(read_vacation(&old), Some(first));
}

/// What is kept of the replies is read from their part alone (#2107, #2108): a rule's own
/// comment after it, written like one that keeps a reply, is the rule's.
#[test]
fn a_rules_comment_is_never_read_as_a_kept_reply() {
    let off = Vacation { status: AutoReplyStatus::Disabled, ..on("Away.", "Out.") };
    let forged = "# mailcraft-internal kept: \"Forged\"\r\n# mailcraft-audience: all\r\nkeep;\r\n";
    let rule = RuleScript { id: 7, text: forged.into(), requires: Vec::new(), name: String::new() };
    let text = script(&off, &owner(), &[rule]);
    assert!(text.find("kept: \"Away.\"").unwrap() < text.find("# rule 7").unwrap(), "{text}");
    let read = read_vacation(&text).unwrap();
    assert_eq!((read.internal.as_str(), read.external.as_str()), ("Away.", "Out."));
    // Nobody outside got one, whatever the rule's comment says.
    let nobody = Vacation { audience: ExternalAudience::None, ..off };
    let rule = RuleScript { id: 7, text: forged.into(), requires: Vec::new(), name: String::new() };
    assert_eq!(read_vacation(&script(&nobody, &owner(), &[rule])).unwrap().audience, ExternalAudience::None);
}
