// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The bounded Sieve reader, and a value quoted as one Sieve string.

use proptest::prelude::*;

use crate::sieve::*;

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

proptest! {
    #[test]
    fn any_value_is_one_string(text in proptest::collection::vec(prop_oneof![
        Just('"'), Just('\\'), Just('\r'), Just('\n'), Just('.'), Just('#'), Just(';'), Just('{'), Just('}'), Just('/'), Just('*'),
        Just('\0'), Just('\u{7}'), any::<char>(),
    ], 0..200).prop_map(|cs| cs.into_iter().collect::<String>())) {
        prop_assert_eq!(tokens(&quoted(&text)), Some(vec![Tok::Str(as_written(&text))]));
    }

    #[test]
    fn arbitrary_scripts_never_panic(script in ".{0,400}") {
        let _ = tokens(&script);
        let _ = lex_or_why(&script);
    }
}
