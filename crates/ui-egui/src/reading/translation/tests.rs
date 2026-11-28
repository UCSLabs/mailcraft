// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use mailcraft_html::Env;

#[test]
fn supported_interface_languages_have_models_in_both_directions() {
    use crate::i18n::Lang;
    use crate::translation::route;

    for locale in Lang::ALL {
        let language = Language::for_interface(locale);
        match locale {
            Lang::Georgian | Lang::PortugueseBrazil | Lang::PortuguesePortugal | Lang::Turkish | Lang::Pseudo => assert_eq!(language, None),
            Lang::English => assert_eq!(language, Some(Language::En)),
            _ => {
                let language = language.unwrap_or_else(|| panic!("{} has no model language", locale.code()));
                assert_eq!(route(Language::En, language).count(), 1, "{}", locale.code());
                assert_eq!(route(language, Language::En).count(), 1, "{}", locale.code());
            }
        }
    }
    assert_eq!(Language::for_interface(Lang::ChineseSimplified).unwrap().code(), "zh");
}

fn mail(html: &str) -> Message {
    let mut message = Message { subject: "The schedule".into(), ..Message::default() };
    message.body.html = Some(html.to_string());
    message
}

#[test]
fn only_visible_prose_is_translated_and_original_links_are_retained() {
    let message = mail(
        "<style>.hidden { display:none } td.held { visibility:hidden }</style>
         <p>See <a href='https://example.org/schedule?a=1'>the schedule</a>.</p>
         <table><tr><td>Tomorrow</td><td class='held'>Private cell</td></tr></table>
         <div class='hidden'>Hidden sender text</div>
         <blockquote><p>Quoted reply</p></blockquote>
         <script>Script</script><pre>keep this code</pre>",
    );
    let doc = Doc::of_in(&message, false, Env::default());
    let plan = Plan::from_message(&message, &doc).unwrap();
    assert_eq!(plan.parts, ["The schedule", "See", "Tomorrow"]);
    let translated = plan.finish(&["Beosztás".into(), "Lásd".into(), "Holnap".into()], Language::Hu).unwrap();
    assert_eq!(translated.subject, "Beosztás");
    let paragraph = translated.paragraphs.first().unwrap();
    assert_eq!(paragraph.first().unwrap().text, "Lásd ");
    assert_eq!(paragraph.get(1).unwrap().link.as_deref(), Some("https://example.org/schedule?a=1"));
    assert!(translated.paragraphs.iter().flatten().any(|span| span.text == "keep this code"));
}

#[test]
fn translation_uses_the_responsive_look_that_was_requested() {
    let message = mail(
        "<style>@media (max-width: 500px) { .wide {display:none} }
         @media (min-width: 501px) {.narrow {display:none}}</style>
         <p class='wide'>Wide layout</p><p class='narrow'>Narrow layout</p>",
    );
    let wide = Doc::of_in(&message, false, Env::for_pane(700.0, false));
    let narrow = Doc::of_in(&message, false, Env::for_pane(320.0, false));
    assert_eq!(Plan::from_message(&message, &wide).unwrap().parts, ["The schedule", "Wide layout"]);
    assert_eq!(Plan::from_message(&message, &narrow).unwrap().parts, ["The schedule", "Narrow layout"]);
}

#[test]
fn long_messages_are_refused_without_partial_translation() {
    let message = mail(&format!("<p>{}</p>", "s".repeat(MAX_INPUT_BYTES + 1)));
    let doc = Doc::of(&message);
    assert!(matches!(Plan::from_message(&message, &doc), Err(Error::TooLong)));
}
