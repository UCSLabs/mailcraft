// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use mailcraft_model::FolderKind;
use serde_json::json;

use super::quote_tests::{compose, run, session};
use crate::ComposeMode;

#[test]
fn grammar_checks_fresh_text_but_never_a_reopened_draft_with_an_unmarked_signature() {
    for reply in [false, true] {
        let mut s = session();
        if reply {
            let source = s.mailbox.messages.values().find(|m| m.subject == "Your October invoice is ready").unwrap().id;
            run(&mut s, "mail.reply", json!({"id": source}));
            assert!(compose(&s).quote.is_some());
            run(&mut s, "compose.type", json!({"text": "We is here."}));
        } else {
            run(&mut s, "mail.new", json!({"body": "We is here."}));
        }

        let fresh = compose(&s);
        assert!(fresh.body.text().signature_start().is_some());
        assert_eq!(s.grammar_text(16 * 1024).unwrap().trim_end(), "We is here.");
        let id = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
        assert_eq!(s.grammar_text(16 * 1024).unwrap().trim_end(), "We is here.");
        run(&mut s, "compose.close", json!({}));
        run(&mut s, "mail.editDraft", json!({"id": id}));

        let reopened = compose(&s);
        assert_eq!(reopened.mode, ComposeMode::Draft);
        assert!(reopened.body.plain().contains("Avery Quinn"));
        assert_eq!(reopened.body.text().signature_start(), None);
        assert_eq!(s.grammar_text(16 * 1024), None);
    }
}

#[test]
fn grammar_skips_resending_a_body_reconstructed_from_sent_mail() {
    let mut s = session();
    let sent = s.mailbox.folders.iter().find(|folder| folder.kind == FolderKind::Sent).unwrap().id;
    let source = s.mailbox.messages.values().find(|m| m.folder == sent && m.subject == "Lisbon conference travel").unwrap().id;
    run(&mut s, "mail.resend", json!({"id": source}));
    assert_eq!(compose(&s).mode, ComposeMode::New);
    assert_eq!(s.grammar_text(16 * 1024), None);
}

#[test]
fn grammar_distinguishes_inline_originals_from_forwarded_attachments() {
    let mut s = session();
    let source = s.mailbox.messages.values().find(|m| m.subject == "Welcome to the Atlas project").unwrap().id;
    run(&mut s, "mail.reply", json!({"id": source}));
    assert_eq!(s.grammar_text(16 * 1024), None);
    run(&mut s, "compose.close", json!({}));
    run(&mut s, "mail.forwardAsAttachment", json!({"ids": [source]}));
    run(&mut s, "compose.type", json!({"text": "One 🙂 here."}));
    assert_eq!(s.grammar_text(6).as_deref(), Some("One "));
    assert_eq!(s.grammar_text(8).as_deref(), Some("One 🙂"));
}

#[test]
fn grammar_skips_a_quoted_original_folded_into_editable_text() {
    let mut s = session();
    let source = s.mailbox.messages.values().find(|m| m.subject == "Your October invoice is ready").unwrap().id;
    run(&mut s, "mail.reply", json!({"id": source}));
    run(&mut s, "compose.type", json!({"text": "My reply."}));
    assert_eq!(s.grammar_text(16 * 1024).unwrap().trim_end(), "My reply.");
    run(&mut s, "compose.editQuote", json!({}));
    assert_eq!(s.grammar_text(16 * 1024), None);
    run(&mut s, "compose.undo", json!({}));
    assert_eq!(s.grammar_text(16 * 1024).unwrap().trim_end(), "My reply.");
}
