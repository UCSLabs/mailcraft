// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use proptest::prelude::*;

use crate::attachment_words::{MAX_PHRASE, PHRASES, mentioned};
use crate::words;

#[test]
fn the_word_is_found_in_every_language_and_said_as_written() {
    for (line, word) in [
        ("Please see the Attached plan.", "Attached"),
        ("Two attachments, as agreed", "attachments"),
        ("Enclosed: the contract", "Enclosed"),
        ("Plán je v příloze.", "příloze"),
        ("Anbei der Plan", "Anbei"),
        ("Den Plan finden Sie in der Anlage.", "in der Anlage"),
        ("die angehängte Datei", "angehängte"),
        ("Te envío el archivo adjunto", "adjunto"),
        ("Suunnitelma on liitteenä.", "liitteenä"),
        ("Veuillez trouver ci-joint le plan", "ci-joint"),
        ("Voir la pièce jointe", "pièce jointe"),
        ("הקובץ מצורף", "מצורף"),
        ("מצ\"ב התוכנית", "מצ\"ב"),
        ("Csatoltam a tervet", "Csatoltam"),
        ("In allegato il piano", "allegato"),
        ("計画書を添付します", "添付"),
        ("გეგმა თანდართულია", "თანდართულია"),
        ("계획서를 첨부합니다", "첨부합니다"),
        ("Zie de bijlage", "bijlage"),
        ("Plan w załączniku", "załączniku"),
        ("Segue em anexo o plano", "anexo"),
        ("Am atașat planul", "atașat"),
        ("Načrt je v priponki", "priponki"),
        ("Plan ekte yer alıyor", "ekte yer"),
        ("请看附件", "附件"),
    ] {
        assert_eq!(mentioned(line).as_deref(), Some(word), "{line}");
    }
}

#[test]
fn other_words_ask_nothing() {
    for line in [
        "",
        "See you at ten",
        "Please find a time that suits you",
        "The cat is unattached",
        "An enclosure for the board",
        "Ekte ost fra Norge",
        "Die Anlage steht still",
        "We attacked the problem",
        "joint ci",
    ] {
        assert_eq!(mentioned(line), None, "{line}");
    }
}

/// A phrase that isn't written as words are compared would never be found.
#[test]
fn every_phrase_is_written_as_words_compare() {
    for phrase in PHRASES {
        let bare = phrase.trim_end_matches('*');
        let split = words::words(bare);
        assert_eq!(split.join(" "), bare, "{phrase}");
        assert!((1..=MAX_PHRASE).contains(&split.len()), "{phrase}");
        assert!(mentioned(bare).is_some(), "{phrase}");
    }
}

proptest! {
    #[test]
    fn any_text_is_read(line in ".{0,200}") {
        if let Some(word) = mentioned(&line) {
            prop_assert!(!word.is_empty());
        }
    }
}
