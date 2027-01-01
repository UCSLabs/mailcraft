// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::Pool;

#[test]
fn a_word_nothing_has_any_more_is_let_go_of() {
    let mut pool = Pool::default();
    let kept = pool.word("avery@example.org");
    assert!(std::sync::Arc::ptr_eq(&kept, &pool.word("avery@example.org")));
    drop(pool.word("gone@example.org"));
    pool.forget_unused();
    assert_eq!(pool.words.iter().map(|w| w.to_string()).collect::<Vec<_>>(), ["avery@example.org"]);
    // Of itself too, as others come.
    for n in 0..10_000 {
        drop(pool.word(&format!("{n}@example.org")));
    }
    assert!(pool.words.len() <= 1100 && pool.words.contains("avery@example.org"), "{}", pool.words.len());
}
