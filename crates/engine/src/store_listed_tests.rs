// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Remove (File › Info) takes only what the change of a mailbox's encryption wrote down as its own
//! (#3264): not what another computer put beside it, not without a list that is whole.

use std::collections::BTreeSet;

use super::*;

/// The content folder of the other form than the mailbox has.
fn other_folder(path: &Path) -> PathBuf {
    beside(path, if sealed_id(path).unwrap().is_some() { PLAIN } else { seal::FOLDER })
}

/// Everything beside the mailbox but what looking at it may write.
fn all_but_notes(path: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let dir = path.parent().unwrap();
    snapshot(dir).into_iter().filter(|(f, _)| *f != marker(path) && *f != beside(path, convert::NOTE)).collect()
}

/// It isn't offered, and called all the same it takes nothing; the folders can be moved aside, whole.
#[track_caller]
fn only_moved_aside(path: &Path, what: &str) {
    open_for_window(path, &OpenProgress::default()).unwrap();
    let there = all_but_notes(path);
    assert!(!convert::removable(path), "{what}");
    assert_eq!(convert::remove_left(path).unwrap_err(), convert::UNFIT, "{what}");
    assert_eq!(all_but_notes(path), there, "{what}");
    assert!(convert::unfinished(path), "{what}");
}

/// A mailbox stopped at `step` of its change, opened again as after a restart.
fn cut_short(name: &str, on: bool, step: u32) -> (Temp, PathBuf, Sealed, Mailbox) {
    let t = Temp::new(name);
    let path = t.file();
    let mb = secret_mailbox(4);
    save(&path, &mb).unwrap();
    let mut docs = crate::dav_raw::Store::open(&path, 7);
    assert!(docs.keep("/cal/one.ics", "\"1\"", SECRETS[6], 0, &HashMap::new));
    drop(docs);
    crate::dav_raw::settle();
    let sealed = Sealed::new();
    if !on {
        sealed.encrypt(&path);
    }
    stopped_at(step, || if on { turn_on(&sealed, &path) } else { turn_off(&path) });
    sealed.restart(&path);
    if sealed_id(&path).unwrap().is_some() {
        unlock_with(&path, &sealed).unwrap();
    }
    (t, path, sealed, mb)
}

/// The issue's first case: this computer stopped while turning encryption on, another encrypted the same
/// mailbox, and its content is here before its mailbox file is.
#[test]
fn another_computers_encrypted_content_is_not_removed() {
    for step in [1, 2, 3, 6] {
        let (t, path, _, mb) = cut_short(&format!("listed-theirs-{step}"), true, step);
        let there = Temp::new(&format!("listed-theirs-there-{step}"));
        save(&there.file(), &mb).unwrap();
        let theirs = Sealed::new();
        theirs.encrypt(&there.file());
        // (Its pack of header lines has the name, and the length, of the one made here.)
        let mut put = BTreeMap::new();
        for (file, bytes) in snapshot(&beside(&there.file(), seal::FOLDER)) {
            let to = t.0.join(file.strip_prefix(&there.0).unwrap());
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(&to, &bytes).unwrap();
            put.insert(to, bytes);
        }
        assert!(put.len() > 8 && put.keys().any(|f| f.ends_with("headers-1.pack")));
        open_for_window(&path, &OpenProgress::default()).unwrap();
        assert!(convert::removable(&path), "{step}");
        assert_eq!(convert::remove_left(&path).unwrap(), [beside(&path, seal::FOLDER)], "{step}");
        // All of theirs is there, and nothing of what was made here.
        assert_eq!(snapshot(&beside(&path, seal::FOLDER)), put, "{step}");
        assert_is(&path, &mb);
        // What is there now is nobody's to remove without its list.
        assert!(!convert::unfinished(&path) && !convert::removable(&path));
        assert_eq!(convert::remove_left(&path).unwrap_err(), convert::UNFIT);
        // Their mailbox file arrives: all of it opens.
        fs::copy(there.file(), &path).unwrap();
        theirs.restart(&path);
        unlock_with(&path, &theirs).unwrap();
        assert_is(&path, &mb);
    }
}

/// The issue's second case: the encrypted file came back, got mail without a window here having opened it,
/// and then the file in the clear was put back.
#[test]
fn mail_the_other_form_got_unseen_is_not_removed() {
    for on in [true, false] {
        let t = Temp::new(&format!("listed-unseen-{on}"));
        let path = t.file();
        let mut mb = secret_mailbox(4);
        save(&path, &mb).unwrap();
        let sealed = Sealed::new();
        if !on {
            sealed.encrypt(&path);
        }
        let old = fs::read(&path).unwrap();
        UNREMOVABLE.set(true);
        if on { turn_on(&sealed, &path) } else { turn_off(&path) }.unwrap();
        UNREMOVABLE.set(false);
        let new = fs::read(&path).unwrap();
        let folder = other_folder(&path);
        let before = snapshot(&folder);
        // (No window: nothing looks at the marker.)
        let aside = marker(&path).with_extension("elsewhere");
        fs::rename(marker(&path), &aside).unwrap();
        fs::write(&path, &old).unwrap();
        sealed.restart(&path);
        if on {
            convert::accept_plain(&path)
        } else {
            unlock_with(&path, &sealed).unwrap()
        }
        open(&path).unwrap();
        let mut m: Message = (**mb.messages.values().next().unwrap()).clone();
        m.id = 0;
        m.body.html = Some(format!("<p>{}</p>", "only here ".repeat(4_000)));
        let mut lines = m.all_headers().to_vec();
        lines.push(("X-Only-Here".into(), "yes ".repeat(2_000)));
        (m.headers, m.header_block) = mailcraft_model::headers::split(lines);
        mb.add_message(m).unwrap();
        save(&path, &mb).unwrap();
        let with_new = snapshot(&folder);
        let added: BTreeMap<_, _> = with_new.into_iter().filter(|(f, bytes)| before.get(f) != Some(bytes)).collect();
        assert!(!added.is_empty());
        fs::rename(&aside, marker(&path)).unwrap();
        fs::write(&path, &new).unwrap();
        sealed.restart(&path);
        if on {
            unlock_with(&path, &sealed).unwrap();
        }
        assert!(convert::removable(&path), "{on}");
        assert_eq!(convert::remove_left(&path).unwrap()[0], folder, "{on}");
        // What came since is all there, header lines too (their pack grew), and the rest is gone.
        assert_eq!(snapshot(&folder), added, "{on}");
        assert!(added.keys().any(|f| f.extension().is_some_and(|x| x == "pack")), "{on}");
    }
}

/// What the marker's lines are made over by.
type Edit<'a> = (&'a str, &'a dyn Fn(Vec<&str>) -> Vec<String>);

fn owned(lines: Vec<&str>) -> Vec<String> {
    lines.into_iter().map(str::to_string).collect()
}

/// A marker that an earlier version left, or whose list isn't whole: nothing is removed by it.
#[test]
fn without_a_whole_list_nothing_is_removed() {
    let edits: [Edit; 10] = [
        // As it was written before there was a list.
        ("old", &|l| owned(l).into_iter().filter(|l| !["file ", "pack ", "part ", "sum ", "ready"].iter().any(|k| l.starts_with(k))).collect()),
        ("no sum", &|l| owned(l).into_iter().filter(|l| !l.starts_with("sum ")).collect()),
        ("last sum gone", &|l| {
            let last = l.iter().rposition(|l| l.starts_with("sum ")).unwrap();
            owned(l).into_iter().enumerate().filter(|(n, _)| *n != last).map(|(_, l)| l).collect()
        }),
        ("a name gone", &|l| {
            let one = l.iter().position(|l| l.starts_with("file ")).unwrap();
            owned(l).into_iter().enumerate().filter(|(n, _)| *n != one).map(|(_, l)| l).collect()
        }),
        ("a name changed", &|l| {
            let mut l = owned(l);
            let one = l.iter_mut().find(|l| l.starts_with("file ")).unwrap();
            *one = format!("file {}", "ab".repeat(32));
            l
        }),
        ("a name added at the end", &|l| owned(l).into_iter().chain([format!("file {}", "ab".repeat(32))]).collect()),
        ("a wrong sum", &|l| owned(l).into_iter().chain(["sum 00".into()]).collect()),
        ("another computer's", &|l| owned(l).into_iter().map(|l| if l.starts_with("here ") { "here 0-0".into() } else { l }).collect()),
        ("not text", &|l| owned(l).into_iter().map(|l| if l.starts_with("file ") { "file \u{fffd}../../x".into() } else { l }).collect()),
        ("empty", &|_| Vec::new()),
    ];
    for on in [true, false] {
        for step in [2, 7] {
            for (what, edit) in &edits {
                let what = format!("{what} {on} {step}");
                let (_t, path, _, mb) = cut_short(&format!("listed-bad-{}", what.replace([' ', '\''], "-")), on, step);
                let text = fs::read_to_string(marker(&path)).unwrap();
                let lines = edit(text.lines().collect());
                fs::write(marker(&path), lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
                if convert::in_sealed_place(&path) {
                    convert::accept_plain(&path);
                }
                if lines.is_empty() && !other_folder(&path).exists() {
                    continue;
                }
                only_moved_aside(&path, &what);
                convert::set_aside(&path).unwrap();
                assert!(!convert::unfinished(&path) && convert::left_behind(&path).is_empty(), "{what}");
                assert_is(&path, &mb);
            }
        }
    }
}

/// Cut off after any byte (a drive that brought part of it, a disk that lost the rest), the marker never
/// has more removed than it listed; and of what was the only copy there is, nothing.
#[test]
fn a_list_cut_short_never_removes_more() {
    let t = Temp::new("listed-cut");
    let path = t.file();
    let mb = secret_mailbox(3);
    save(&path, &mb).unwrap();
    // One damaged piece: it isn't copied, the owner agrees, and it is to stay.
    let html = Ref::of(mb.messages.values().next().unwrap().body.html.as_ref().unwrap().as_bytes());
    let damaged = blob_path(&blob_dir(&path), &html.hash).unwrap().1;
    fs::write(&damaged, "damaged").unwrap();
    clear_cache();
    let sealed = Sealed::new();
    let Err(Refused::Missing(lost)) = turn_on(&sealed, &path) else { panic!("it is missing") };
    let agreed = Agreed { without: lost, ..shown(&path) };
    stopped_at(8, || {
        // (Nothing goes: all of it is there to be looked at.)
        UNREMOVABLE.set(true);
        convert::encrypt(&path, sealed.id, &sealed.key, &agreed, &ConvertProgress::default())
    });
    UNREMOVABLE.set(false);
    let folder = beside(&path, PLAIN);
    let stranger = folder.join("ab").join("ab".repeat(32));
    fs::create_dir_all(stranger.parent().unwrap()).unwrap();
    fs::write(&stranger, "theirs").unwrap();
    let (whole, there) = (fs::read(marker(&path)).unwrap(), snapshot(&folder));
    // Every end of a line and the bytes beside it, and some between.
    let ends: BTreeSet<usize> = (0..whole.len()).filter(|n| whole[*n] == b'\n' || n % 97 == 0).flat_map(|n| [n, n + 1]).collect();
    let kept: Vec<&PathBuf> = there.keys().filter(|f| **f == damaged || **f == stranger).collect();
    let same_file = marker(&path).with_extension("same");
    fs::hard_link(marker(&path), &same_file).unwrap();
    let mut removed = 0;
    for end in ends {
        fs::write(marker(&path), &whole[..end]).unwrap();
        if convert::remove_left(&path).is_ok() {
            removed += 1;
            assert_eq!(snapshot(&folder).keys().collect::<Vec<_>>(), kept, "{end}");
            fs::hard_link(&same_file, marker(&path)).unwrap();
        } else {
            assert_eq!(snapshot(&folder), there, "{end}");
        }
        // As it was, for the next.
        for (file, bytes) in &there {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, bytes).unwrap();
        }
        let _ = fs::remove_file(beside(&path, convert::NOTE));
    }
    assert!((1..=12).contains(&removed), "{removed}: only once all of the list is there");
}

/// Whatever moment it stops at, what is there of the new form is on the list already (but for a pack that
/// was still being written).
#[test]
fn what_is_written_is_on_the_list_first() {
    for on in [true, false] {
        for step in 1..=6 {
            let (_t, path, _, mb) = cut_short(&format!("listed-first-{on}-{step}"), on, step);
            assert!(convert::removable(&path), "{on} {step}");
            assert_eq!(convert::remove_left(&path).unwrap(), Vec::<PathBuf>::new(), "{on} {step}");
            assert!(!other_folder(&path).exists() && convert::left_behind(&path).is_empty(), "{on} {step}");
            // (No half-written mailbox file either.)
            assert!(!files(path.parent().unwrap()).iter().any(|(f, _)| f.extension().is_some_and(|x| x == "tmp")), "{on} {step}");
            assert_is(&path, &mb);
        }
    }
}

/// Content that comes while the change runs is listed before it is copied.
#[test]
fn content_that_comes_during_the_change_is_listed_too() {
    for on in [true, false] {
        let t = Temp::new(&format!("listed-late-{on}"));
        let path = t.file();
        save(&path, &secret_mailbox(4)).unwrap();
        let sealed = Sealed::new();
        if !on {
            sealed.encrypt(&path);
        }
        let bytes = "late ".repeat(3_000).into_bytes();
        let (dir, r) = (blob_dir(&path), Ref::of(&bytes));
        convert::AFTER_CHECK.set(Some(Box::new(move || assert!(put(&dir, &r, &bytes).unwrap()))));
        stopped_at(6, || if on { turn_on(&sealed, &path) } else { turn_off(&path) });
        sealed.restart(&path);
        if !on {
            unlock_with(&path, &sealed).unwrap();
        }
        assert_eq!(convert::remove_left(&path).unwrap(), Vec::<PathBuf>::new(), "{on}");
        assert!(blob_path(&blob_dir(&path), &r.hash).unwrap().1.exists(), "{on}");
    }
}

/// A calendar's document, a temporary file or a folder that came there since isn't on the list, and one of a
/// name that isn't MailCraft's never is.
#[test]
fn documents_and_temporary_files_that_came_since_stay() {
    for (on, step) in [(true, 6), (true, 7), (false, 6), (false, 7)] {
        let (t, path, _, mb) = cut_short(&format!("listed-documents-{on}-{step}"), on, step);
        let docs = beside(&path, if sealed_id(&path).unwrap().is_some() { PLAIN_DAV } else { SEALED_DAV });
        assert_eq!(snapshot(&docs).len(), 1);
        let theirs = [
            docs.join("7").join("ab".repeat(32)),
            docs.join("7/cards").join("cd".repeat(32)),
            docs.join("7/mine.txt"),
            docs.join("notes/mine.txt"),
            t.0.join("mailbox.mailcraft.99-ab-1.tmp"),
        ];
        for file in &theirs {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "theirs").unwrap();
        }
        open_for_window(&path, &OpenProgress::default()).unwrap();
        assert_eq!(convert::remove_left(&path).unwrap(), std::slice::from_ref(&docs), "{on} {step}");
        assert!(theirs.iter().all(|f| f.exists()), "{on} {step}");
        assert_eq!(snapshot(&docs).len(), 4, "{on} {step}: the change's own is gone");
        assert_is(&path, &mb);
    }
}

/// A list may name anything: with its sum right as well, nothing outside the mailbox's folders is reached,
/// nor anything through a link.
#[test]
fn a_hostile_list_reaches_nothing_else() {
    for step in [2, 7] {
        let (t, path, _, mb) = cut_short(&format!("listed-hostile-{step}"), true, step);
        let mine = t.0.join("mine");
        let name = "ab".repeat(32);
        for file in [mine.join("letter.txt"), mine.join(&name), mine.join("headers-9.pack"), t.0.join("letter.txt")] {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "mine").unwrap();
        }
        let folder = other_folder(&path);
        let _ = fs::remove_dir_all(folder.join("ab"));
        super::super::super::link(&mine, &folder.join("ab"));
        let _ = fs::create_dir_all(folder.join("cd"));
        super::super::super::link(&mine.join(&name), &folder.join("cd").join("cd".repeat(32)));
        super::super::super::link(&mine.join("headers-9.pack"), &folder.join("headers-9.pack"));
        let pack = Digest::of(b"mine").hex();
        let text = fs::read_to_string(marker(&path)).unwrap();
        let mut text = text.replace("switched\n", "");
        for line in [
            format!("file {name}"),
            format!("file {}", "cd".repeat(32)),
            "file ../mine/letter.txt".into(),
            format!("file {}", mine.join("letter.txt").display()),
            format!("pack 9 4 {pack}"),
            "pack 0 0 ".into(),
            "pack 99999999999 99999999999999999999999 x y z".into(),
            "pack ../9 4 x".into(),
            "part letter.txt".into(),
            "part ../mine/letter.txt".into(),
            format!("part {}", mine.display()),
            "part mailbox.mailcraft".into(),
            "part mailbox.mailcraft.lock".into(),
        ] {
            text.push_str(&format!("{line}\n"));
        }
        let sum = Digest::of(text.as_bytes()).hex();
        fs::write(marker(&path), format!("{text}sum {sum}\n")).unwrap();
        let before = snapshot(&mine);
        open_for_window(&path, &OpenProgress::default()).unwrap();
        assert!(convert::removable(&path), "{step}");
        convert::remove_left(&path).unwrap();
        assert_eq!(snapshot(&mine), before, "{step}");
        assert!(t.0.join("letter.txt").exists());
        assert_is(&path, &mb);
    }
}

/// More names than are taken in: the change itself goes on, and what it leaves is only moved aside.
#[test]
fn a_list_that_is_too_long_is_none() {
    let (_t, path, _, _) = cut_short("listed-long", true, 7);
    let text = fs::read_to_string(marker(&path)).unwrap();
    let text = format!("{text}{}", (0..5_000).map(|n| format!("file {n:064x}\n")).collect::<String>());
    fs::write(marker(&path), format!("{text}sum {}\n", Digest::of(text.as_bytes()).hex())).unwrap();
    assert!(convert::is_marker_broken(&path));
    only_moved_aside(&path, "too long");
}
