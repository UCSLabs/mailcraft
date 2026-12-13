// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

#[test]
fn detects_english_hungarian_and_japanese_locally() {
    for (sample, expected) in [
        ("Please let me know whether the revised schedule works for your team. We can book the room for the following week.", Language::En),
        ("Kérlek, jelezd, hogy megfelel-e a csapatodnak az új időpont. A következő hétre is lefoglalhatjuk a tárgyalót.", Language::Hu),
        ("お世話になっております。来週の会議の日程についてご連絡いたします。ご都合のよい時間をお知らせください。", Language::Ja),
    ] {
        assert_eq!(detect(&[sample.to_string()]), Ok(expected));
    }
    assert_eq!(detect(&["OK".into()]), Err(Error::UnknownLanguage));
}

#[test]
fn japanese_to_hungarian_uses_the_two_required_packs() {
    assert_eq!(route(Language::Ja, Language::Hu).map(Pack::id).collect::<Vec<_>>(), ["translate-ja_en", "translate-en_hu"]);
    assert_eq!(route(Language::Hu, Language::Hu).count(), 0);
    assert_eq!(route(Language::En, Language::Hu).map(Pack::id).collect::<Vec<_>>(), ["translate-en_hu"]);
}

#[test]
fn detects_the_added_model_languages_locally() {
    for (sample, expected) in [
        ("请告诉我们您是否可以参加下周四的会议。我们会提前发送更新后的议程，以便大家有时间准备。", Language::Zh),
        ("Prosím, dejte nám vědět, zda se můžete zúčastnit schůzky příští týden. Aktualizovaný program vám pošleme předem.", Language::Cs),
        (
            "Laat ons weten of u volgende week bij de vergadering kunt zijn. Wij sturen de bijgewerkte agenda vooraf naar alle deelnemers.",
            Language::Nl,
        ),
        ("אנא הודיעו לנו אם תוכלו להשתתף בפגישה בשבוע הבא. נשלח את סדר היום המעודכן מראש לכל המשתתפים.", Language::He),
        (
            "Proszę dać nam znać, czy mogą Państwo uczestniczyć w spotkaniu w przyszłym tygodniu. Zaktualizowany program prześlemy wcześniej.",
            Language::Pl,
        ),
        ("Vă rugăm să ne spuneți dacă puteți participa la întâlnirea de săptămâna viitoare. Vom trimite agenda actualizată în avans.", Language::Ro),
        (
            "Sporočite nam, ali se lahko udeležite sestanka naslednji teden. Posodobljeni dnevni red bomo vnaprej poslali vsem udeležencem.",
            Language::Sl,
        ),
    ] {
        assert_eq!(detect(&[sample.into()]), Ok(expected));
    }
}

#[test]
#[ignore = "downloads all pinned Argos packs and tests their real models"]
fn real_models_install_and_smoke_test_every_pinned_direction() {
    let root = tempfile::tempdir().unwrap();
    for pack in PACKS {
        let result = work(root.path(), Request::Download(pack));
        assert!(matches!(&result, Ok(Reply::Models(packs)) if packs.contains(&pack)), "{}: {:?}", pack.id(), result.err());
        assert!(matches!(work(root.path(), Request::Remove(pack)), Ok(Reply::Models(packs)) if !packs.contains(&pack)));
    }
}

#[test]
fn unfinished_model_is_not_offered_as_installed() {
    let dir = tempfile::tempdir().unwrap();
    let pack = route(Language::En, Language::Hu).next().unwrap();
    let path = dir.path().join(pack.id());
    fs::create_dir_all(path.join("model")).unwrap();
    fs::create_dir_all(path.join("minisbd")).unwrap();
    fs::write(path.join("metadata.json"), r#"{"from_code":"en","to_code":"hu"}"#).unwrap();
    fs::write(path.join("model/model.bin"), "model").unwrap();
    assert!(installed(dir.path()).is_empty());
    fs::write(path.join(SENTENCES), "sentence model").unwrap();
    assert!(installed(dir.path()).is_empty());
    fs::write(path.join(RECEIPT), receipt(pack)).unwrap();
    assert_eq!(installed(dir.path()), [pack]);
    remove(dir.path(), dir.path(), pack).unwrap();
    assert!(installed(dir.path()).is_empty());
}

#[test]
fn checksum_check_rejects_modified_downloads() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    fs::write(file.path(), b"abc").unwrap();
    assert_eq!(check_checksum(file.path(), expected), Ok(()));
    fs::write(file.path(), b"abd").unwrap();
    assert_eq!(check_checksum(file.path(), expected), Err(Error::ChecksumMismatch));
}

#[test]
#[ignore = "downloads Argos models into a temporary directory; requires the Argos CLI and internet access"]
fn real_model_downloads_and_translates_a_sample_message() {
    let root = tempfile::tempdir().unwrap();
    let packs = route(Language::Ja, Language::Hu).collect::<Vec<_>>();
    for pack in &packs {
        let result = work(root.path(), Request::Download(*pack));
        assert!(matches!(&result, Ok(Reply::Models(models)) if models.contains(pack)), "{}: {:?}", pack.id(), result.err());
    }
    for (source, parts) in [
        (Language::En, vec!["Can you send the agenda tomorrow?".into(), "Thank you for your help.".into()]),
        (Language::Ja, vec!["明日、会議の日程をお知らせください。".into()]),
    ] {
        let reply = work(root.path(), Request::Translate { source: Some(source), target: Language::Hu, parts: parts.clone() });
        let Ok(Reply::Translation(translated)) = reply else { panic!("real model did not translate the sample") };
        assert_eq!(translated.len(), parts.len());
        assert_ne!(translated, parts);
    }
    for pack in packs {
        assert!(matches!(work(root.path(), Request::Remove(pack)), Ok(Reply::Models(_))));
    }
}
