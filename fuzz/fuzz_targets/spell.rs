// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Arbitrary text against the bundled US English dictionary, and an arbitrary affix file and word
//! list (installed dictionaries are files like any other, #2238): ranges stay inside the string,
//! and suggestions come back.
#![no_main]

use mailcraft_spell::Dictionary;

/// The flag directives, so the fuzzer reaches the rules that depend on them.
const HEADS: [&str; 4] = [
    "NEEDAFFIX A\nFORBIDDENWORD B\nCIRCUMFIX C\n",
    "FLAG long\nNEEDAFFIX aa\nFORBIDDENWORD bb\nCIRCUMFIX cc\n",
    "FLAG num\nNEEDAFFIX 1\nFORBIDDENWORD 2\nCIRCUMFIX 3\n",
    "AF 2\nAF AB\nAF C\nNEEDAFFIX A\nCOMPOUNDRULE AB*\n",
];

fn exercise(dict: &Dictionary, text: &str) {
    let ranges = dict.check_text(text, 32);
    let mut last = 0usize;
    for range in ranges {
        assert!(range.start <= range.end && range.end <= text.len());
        assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
        assert!(range.start >= last);
        last = range.end;
    }
    let word: String = text.chars().take(80).collect();
    let _ = dict.suggest(&word, &[]);
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let all = String::from_utf8_lossy(data);
    if let Some(dict) = mailcraft_spell::en_us() {
        exercise(dict, &all);
    }
    // The affix file, the word list and the text, separated by NUL.
    let mut parts = all.splitn(3, '\0');
    let (aff, dic, text) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let head = HEADS.get(data.len() % HEADS.len()).copied().unwrap_or("");
    for dict in [Dictionary::parse(aff, dic), Dictionary::parse_decoded(&format!("{head}{aff}"), dic)].into_iter().flatten() {
        let _ = dict.checks_text();
        exercise(&dict, text);
    }
});
