// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The words that say a file comes with a message (#3740), in the languages MailCraft speaks: a
//! message with one of them and no file is asked about before it goes
//! ([`crate::send_warnings::SendWarning::MissingAttachment`]).
//!
//! Every language's words are looked for, whichever the interface is in, as many people write in
//! more than one. A word that often means something else ("enclosure", a housing; "please find"
//! alone; Turkish "ekte", which is "genuine" in Norwegian) is left out, or is in only with the
//! words that make it clear: a question asked without need is soon answered without reading.

use std::collections::VecDeque;

use crate::words;

/// The words, folded as [`words::each`] folds them, a phrase's with one space between them (a
/// Chinese character or a Japanese kana is a word by itself). A `*` at the end lets its last
/// word go on.
pub(crate) const PHRASES: &[&str] = &[
    // English
    "attached",
    "attachment",
    "attachments",
    "attaching",
    "i attach",
    "we attach",
    "enclosed",
    // Czech, Slovenian
    "priloha",
    "prilohu",
    "prilohy",
    "priloze",
    "prilohou",
    "prilohach",
    "prilozen*",
    "prikladam",
    "priloga",
    "prilogi",
    "prilogo",
    "prilogah",
    "prilagam",
    "priponka",
    "priponki",
    "priponko",
    "priponkah",
    "pripenjam",
    // German
    "anbei",
    "anhang",
    "anhange",
    "angehangt*",
    "beigefugt*",
    "beiliegend*",
    "in der anlage",
    "als anlage",
    // Spanish
    "adjunto",
    "adjunta",
    "adjuntos",
    "adjuntas",
    "adjuntado",
    "adjuntamos",
    // Finnish
    "liite",
    "liitteet",
    "liitteena",
    "liitteessa",
    "liitteista",
    "liitetiedosto*",
    "ohessa",
    // French
    "ci joint*",
    "piece jointe",
    "pieces jointes",
    "en pj",
    "en annexe",
    // Hebrew
    "מצורף",
    "מצורפת",
    "מצורפים",
    "מצורפות",
    "המצורף",
    "המצורפת",
    "המצורפים",
    "המצורפות",
    "מצ ב",
    // Hungarian
    "csatolva",
    "csatolt*",
    "csatolom",
    "csatolmany*",
    "melleklet*",
    "mellekel*",
    // Italian
    "allegato",
    "allegata",
    "allegati",
    "allegate",
    "allego",
    "alleghiamo",
    // Japanese, Chinese
    "添 付",
    "附 件",
    "附 上",
    "附 檔",
    "附 档",
    // Georgian
    "თანდართულ*",
    "მიმაგრებულ*",
    "დანართ*",
    // Korean
    "첨부*",
    // Dutch
    "bijlage",
    "bijlagen",
    "bijgevoegd*",
    "bijgesloten",
    // Polish
    "zalacznik*",
    "zalaczam",
    "zalaczamy",
    "zalaczon*",
    "w zalaczeniu",
    // Portuguese
    "anexo",
    "anexos",
    "anexado",
    "anexados",
    "anexada",
    "anexadas",
    "anexei",
    // Romanian
    "atasat*",
    "atasament*",
    "atasez",
    "anexat*",
    "in anexa",
    // Turkish
    "ekteki*",
    "ektedir",
    "ekte yer",
    "ekte bulabilir*",
    "ekte gonder*",
    "dosya ekte",
    "ekli dosya*",
    "ilisikte*",
];

/// The most words of a phrase.
pub(crate) const MAX_PHRASE: usize = 3;
/// The most characters of what was found that are said back.
const MAX_SAID: usize = 40;

/// The first of the words in `line` that says a file comes with the message, as it is written
/// there.
pub fn mentioned(line: &str) -> Option<String> {
    let mut last: VecDeque<(String, usize)> = VecDeque::with_capacity(MAX_PHRASE);
    let mut found = None;
    words::each_at(line, |word, at| {
        if last.len() >= MAX_PHRASE {
            last.pop_front();
        }
        last.push_back((word.to_string(), at.start));
        found = PHRASES.iter().find_map(|phrase| starts(phrase, &last)).map(|start| start..at.end);
        found.is_some()
    });
    line.get(found?).map(|said| said.chars().filter(|c| !c.is_control()).take(MAX_SAID).collect())
}

/// Where `phrase` starts, when `last` (the words so far, each with where it starts) ends with it.
fn starts(phrase: &str, last: &VecDeque<(String, usize)>) -> Option<usize> {
    let (phrase, goes_on) = phrase.strip_suffix('*').map_or((phrase, false), |phrase| (phrase, true));
    let mut start = None;
    let mut said = last.iter().rev();
    for (n, wanted) in phrase.rsplit(' ').enumerate() {
        let (word, at) = said.next()?;
        if !(word == wanted || (goes_on && n == 0 && word.starts_with(wanted))) {
            return None;
        }
        start = Some(*at);
    }
    start
}
