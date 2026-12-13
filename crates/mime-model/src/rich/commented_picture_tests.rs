// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A draft read back with its pictures (#2579): an `<img>` in an HTML comment is never asked
//! about, so a picture is never taken with the `alt` and `width` of a tag the text doesn't show.
//! A comment ends where the reading of the text ends it.

use proptest::prelude::*;

use super::*;

/// The `alt` of each `<img>` that `claim` is asked about while `html` is read back (each taken
/// under a new id, from 1), and the pictures the text then holds.
fn asked(html: &str) -> (Vec<String>, Vec<u32>) {
    let mut asked: Vec<String> = Vec::new();
    let back = from_html_with_pictures(html, &mut |img| {
        asked.push(img.alt.clone());
        u32::try_from(asked.len()).ok()
    });
    (asked, back.pictures())
}

fn img(alt: &str) -> String {
    format!("<img src=\"cid:chart@example.org\" alt=\"{alt}\" width=\"120\">")
}

#[test]
fn an_img_in_a_comment_is_never_asked_about() {
    let cases = [
        (format!("<!-- {} --><p>See{}</p>", img("hidden"), img("shown")), vec!["shown"]),
        (format!("<p>See{}</p><!--{}-->", img("shown"), img("hidden")), vec!["shown"]),
        (format!("<!-- {} --><p>See{}</p>", img("hidden").to_uppercase(), img("shown")), vec!["shown"]),
        // `<!-->` and `<!--->` are comments ended where they start.
        (format!("<p><!-->{}<!--->{}</p>", img("one"), img("two")), vec!["one", "two"]),
        // `--!>` and `-- >` don't end one; `-->` does.
        (format!("<!-- --!>{} -- >{} --><p>{}</p>", img("hidden"), img("also hidden"), img("shown")), vec!["shown"]),
        // One never ended runs to the end of the HTML.
        (format!("<p>See{}</p><!-- {}", img("shown"), img("hidden")), vec!["shown"]),
        // A `-->` with no comment open is text.
        (format!("<p>a --> b{}</p>", img("shown")), vec!["shown"]),
    ];
    for (html, shown) in cases {
        let (asked, pictures) = asked(&html);
        assert_eq!(asked, shown, "{html}");
        assert_eq!(pictures, (1..=u32::try_from(asked.len()).unwrap()).collect::<Vec<_>>(), "each where it was: {html}");
    }
}

fn piece() -> impl Strategy<Value = &'static str> {
    let img = "<img src=\"cid:chart@example.org\">";
    prop::sample::select(vec!["<!--", "-->", "--!>", "<!-->", "<!--->", "-", "!", ">", " ", "x", "<p>", "</p>", img])
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    /// Whatever comments the HTML has, the `<img>`s asked about are the ones the text shows: each
    /// stands in the text, and there are as many as the reading of the text finds.
    #[test]
    fn the_imgs_asked_about_are_the_ones_the_text_shows(pieces in prop::collection::vec(piece(), 0..24)) {
        let html = pieces.concat();
        let (asked, pictures) = asked(&html);
        prop_assert_eq!(&pictures, &(1..=u32::try_from(asked.len()).unwrap()).collect::<Vec<_>>(), "{}", html);
        prop_assert_eq!(asked.len(), mailcraft_html::quotable(&html).matches("<img").count(), "{}", html);
    }
}
