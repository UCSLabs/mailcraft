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
            open_for_window(&path, &OpenProgress::default()).unwrap();
            see_to_left(&path, on);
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
        // (Turned off, Remove is only for after the switch: there it is the old form's file that is listed.)
        stopped_at(if on { 6 } else { 7 }, || if on { turn_on(&sealed, &path) } else { turn_off(&path) });
        sealed.restart(&path);
        assert_eq!(convert::remove_left(&path).unwrap(), Vec::<PathBuf>::new(), "{on}");
        assert!(blob_path(&blob_dir(&path), &r.hash).unwrap().1.exists(), "{on}");
    }
}

/// A calendar's document, a temporary file or a folder that came there since isn't on the list, and one of a
/// name that isn't MailCraft's never is.
#[test]
fn documents_and_temporary_files_that_came_since_stay() {
    for (on, step) in [(true, 6), (true, 7), (false, 7)] {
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

/// Turning encryption off was cut short here; another computer turned it off too and finished, and its files
/// in the clear are here before its mailbox file is. They have the names and the bytes of the ones made
/// here: nothing is removed.
#[test]
fn what_turning_it_off_left_before_the_switch_is_only_moved_aside() {
    for step in 1..=6 {
        let (_t, path, _, mb) = cut_short(&format!("listed-off-{step}"), false, step);
        // (All that the other has, in the place it has there.)
        let there = Temp::new(&format!("listed-off-there-{step}"));
        save(&there.file(), &mb).unwrap();
        let theirs = snapshot(&beside(&there.file(), PLAIN));
        for (file, bytes) in &theirs {
            let to = path.parent().unwrap().join(file.strip_prefix(&there.0).unwrap());
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, bytes).unwrap();
        }
        only_moved_aside(&path, &step.to_string());
        let moved = convert::set_aside(&path).unwrap();
        assert!(snapshot(&moved[0]).len() >= theirs.len(), "{step}");
        // It is in the clear, and is told for as long as it is there.
        assert!(convert::in_the_clear(&path).contains(&moved[0]), "{step}");
        assert_is(&path, &mb);
    }
}

/// The same with a piece that is damaged here, and good there: theirs may be the only one there is.
#[test]
fn a_good_copy_of_a_piece_that_is_damaged_here_is_not_removed() {
    // Cut short, or refused without a crash.
    for crash in [true, false] {
        let t = Temp::new(&format!("listed-damaged-{crash}"));
        let path = t.file();
        let mb = secret_mailbox(4);
        save(&path, &mb).unwrap();
        let sealed = Sealed::new();
        sealed.encrypt(&path);
        let html = mb.messages.values().next().unwrap().body.html.clone().unwrap().into_bytes();
        let hash = Digest::of(&html);
        fs::write(blob_path(&blob_dir(&path), &hash).unwrap().1, "damaged").unwrap();
        clear_cache();
        let Err(Refused::Missing(lost)) = turn_off(&path) else { panic!("it is missing") };
        assert!(!other_folder(&path).exists(), "nothing else is in the way");
        let good = named_path(&beside(&path, PLAIN), &hash).unwrap().1;
        let to = good.clone();
        convert::AFTER_CHECK.set(Some(Box::new(move || {
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, html).unwrap();
            if !crash {
                convert::ADD_FAILS.set(1);
            }
        })));
        let run = || convert::decrypt(&path, &lost, &ConvertProgress::default());
        if crash {
            stopped_at(6, run);
            sealed.restart(&path);
            unlock_with(&path, &sealed).unwrap();
            only_moved_aside(&path, "damaged");
        } else {
            assert!(run().unwrap_err().to_string().ends_with(REMAINS));
            assert_eq!(snapshot(&beside(&path, PLAIN)).into_keys().collect::<Vec<_>>(), std::slice::from_ref(&good));
        }
        assert!(good.exists() && convert::unfinished(&path), "{crash}");
    }
}

/// A change that fails without a crash takes away what it wrote, whatever moment it fails at, and nothing
/// else.
#[test]
fn a_change_that_fails_takes_all_of_its_own_away() {
    for on in [true, false] {
        for add in 1..=4 {
            let t = Temp::new(&format!("listed-fails-{on}-{add}"));
            let path = t.file();
            let mb = secret_mailbox(4);
            save(&path, &mb).unwrap();
            let sealed = Sealed::new();
            if !on {
                sealed.encrypt(&path);
            }
            let before = all_but_notes(&path);
            // (The second is that of the pack, which is written by then and on no list.)
            convert::ADD_FAILS.set(add);
            let why = if on { turn_on(&sealed, &path) } else { turn_off(&path) }.unwrap_err();
            assert_eq!(convert::ADD_FAILS.get(), 0);
            assert!(why.to_string().contains("the disk is full") && !why.to_string().contains(REMAINS), "{on} {add}: {why}");
            assert_eq!(all_but_notes(&path), before, "{on} {add}");
            assert!(!convert::unfinished(&path), "{on} {add}");
            if on { turn_on(&sealed, &path) } else { turn_off(&path) }.unwrap();
            assert_is(&path, &mb);
        }
    }
}

/// A mailbox with more files than a list may name: a change that fails takes its own away all the same (a full
/// disk would stay full), and nothing else.
#[test]
fn a_change_that_fails_without_a_list_takes_its_own_away() {
    for (on, add, theirs) in [(true, 2, false), (true, 4, false), (true, 4, true), (false, 2, false), (false, 4, true)] {
        let t = Temp::new(&format!("listed-fails-long-{on}-{add}-{theirs}"));
        let path = t.file();
        let mb = secret_mailbox(4);
        save(&path, &mb).unwrap();
        for n in 0..4_000 {
            let bytes = format!("a piece only Undo wants {n}").into_bytes();
            put(&blob_dir(&path), &Ref::of(&bytes), &bytes).unwrap();
        }
        let sealed = Sealed::new();
        if !on {
            sealed.encrypt(&path);
        }
        let mut left = all_but_notes(&path);
        let folder = beside(&path, if on { seal::FOLDER } else { PLAIN });
        convert::ADD_FAILS.set(add);
        if theirs {
            let put = [folder.join("ab").join("ab".repeat(32)), folder.join("headers-7.pack")];
            left.extend(put.iter().map(|f| (f.clone(), b"theirs".to_vec())));
            convert::AFTER_CHECK.set(Some(Box::new(move || {
                for file in put {
                    fs::create_dir_all(file.parent().unwrap()).unwrap();
                    fs::write(file, "theirs").unwrap();
                }
            })));
        }
        let why = if on { turn_on(&sealed, &path) } else { turn_off(&path) }.unwrap_err().to_string();
        assert_eq!(convert::ADD_FAILS.get(), 0);
        assert!(all_but_notes(&path) == left, "{on} {add} {theirs}");
        assert_eq!((why.ends_with(REMAINS), convert::unfinished(&path)), (theirs, theirs), "{on} {add}: {why}");
        assert_is(&path, &mb);
    }
}

/// The same with another computer's content there by then: that stays, and is told.
#[test]
fn a_change_that_fails_leaves_another_computers_files() {
    let t = Temp::new("listed-fails-theirs");
    let path = t.file();
    let mb = secret_mailbox(4);
    save(&path, &mb).unwrap();
    let there = Temp::new("listed-fails-theirs-there");
    save(&there.file(), &mb).unwrap();
    Sealed::new().encrypt(&there.file());
    let put: BTreeMap<PathBuf, Vec<u8>> = snapshot(&beside(&there.file(), seal::FOLDER))
        .into_iter()
        .map(|(file, bytes)| (t.0.join(file.strip_prefix(&there.0).unwrap()), bytes))
        .chain([(t.0.join("mailbox.mailcraft.99-ab-1.tmp"), b"theirs".to_vec())])
        .collect();
    let theirs = put.clone();
    convert::AFTER_CHECK.set(Some(Box::new(move || {
        for (file, bytes) in theirs {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, bytes).unwrap();
        }
        convert::ADD_FAILS.set(1);
    })));
    let before = all_but_notes(&path);
    let why = turn_on(&Sealed::new(), &path).unwrap_err().to_string();
    assert!(why.ends_with(REMAINS), "{why}");
    let now: BTreeMap<_, _> = all_but_notes(&path).into_iter().filter(|(file, _)| !before.contains_key(file)).collect();
    assert!(put.keys().any(|f| f.ends_with("headers-1.pack")) && now == put);
    assert!(convert::left_behind(&path).contains(&beside(&path, seal::FOLDER)));
    assert_is(&path, &mb);
}

/// A pack that came or grew while the change ran holds header lines that weren't copied: the change that
/// succeeds leaves it.
#[test]
fn a_pack_that_came_or_grew_during_the_change_stays() {
    for on in [true, false] {
        for grown in [true, false] {
            let t = Temp::new(&format!("listed-pack-{on}-{grown}"));
            let path = t.file();
            let mb = secret_mailbox(4);
            save(&path, &mb).unwrap();
            let sealed = Sealed::new();
            if !on {
                sealed.encrypt(&path);
            }
            let folder = blob_dir(&path);
            let pack = folder.join("headers-1.pack");
            let mut bytes = fs::read(&pack).unwrap();
            bytes.extend(b"another computer's header lines");
            let theirs = if grown { pack } else { folder.join("headers-7.pack") };
            let (to, put) = (theirs.clone(), bytes.clone());
            convert::AFTER_CHECK.set(Some(Box::new(move || fs::write(to, put).unwrap())));
            let done = if on { turn_on(&sealed, &path) } else { turn_off(&path) }.unwrap();
            assert_eq!(done.left, std::slice::from_ref(&folder), "{on} {grown}");
            assert_eq!(snapshot(&folder), BTreeMap::from([(theirs, bytes)]), "{on} {grown}: and nothing else");
            assert_is(&path, &mb);
        }
    }
}

/// What can't be read just then isn't taken for somebody else's: Remove is offered again.
#[cfg(unix)]
#[test]
fn what_cannot_be_read_just_then_is_removed_later() {
    use std::os::unix::fs::PermissionsExt;
    for (on, what) in [(true, "pack"), (false, "pack"), (true, "documents"), (false, "documents")] {
        let (_t, path, _, mb) = cut_short(&format!("listed-unread-{on}-{what}"), on, 7);
        let file = match what {
            "pack" => other_folder(&path).join("headers-1.pack"),
            _ => beside(&path, if on { PLAIN_DAV } else { SEALED_DAV }).join("7"),
        };
        let mode = fs::metadata(&file).unwrap().permissions();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&file).is_ok() {
            return; // (Nothing is kept from root.)
        }
        assert!(!convert::remove_left(&path).unwrap().is_empty(), "{on} {what}");
        assert!(file.exists() && convert::unfinished(&path), "{on} {what}");
        fs::set_permissions(&file, mode).unwrap();
        assert!(convert::removable(&path), "{on} {what}");
        assert_eq!(convert::remove_left(&path).unwrap(), Vec::<PathBuf>::new(), "{on} {what}");
        assert_is(&path, &mb);
    }
}

/// The marker may name hundreds of thousands of files: a window that asks again and again has it read once,
/// and not at all when it was opened, or the change ended, just before.
#[test]
fn an_unchanged_marker_is_not_read_again() {
    let (_t, path, _, _) = cut_short("listed-glance", true, 7);
    let reads = |run: &dyn Fn()| {
        let before = convert::MARKER_READS.get();
        run();
        convert::MARKER_READS.get() - before
    };
    let ask = || {
        assert!(!convert::left_behind(&path).is_empty());
        convert::left_alone(&path)
    };
    open_for_window(&path, &OpenProgress::default()).unwrap();
    assert_eq!(reads(&|| assert!(!ask())), 0, "read when it was opened");
    // Changed, it is read again, once.
    let text = fs::read_to_string(marker(&path)).unwrap();
    fs::write(marker(&path), format!("{text}void\n")).unwrap();
    assert_eq!(reads(&|| assert!(ask())), 1);
    assert_eq!(reads(&|| assert!(ask())), 0);
    fs::remove_file(marker(&path)).unwrap();
    assert!(!convert::left_alone(&path));
}
