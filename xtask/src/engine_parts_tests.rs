// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{Modules, PARTS, Tie, module_of, names, part_of, problems, sources, ties};

/// The names `text`, the file `file`, takes from the engine's other files, sorted.
fn taken(file: &str, text: &str) -> Vec<String> {
    let files = ["lib.rs", "session.rs", "cmd/mod.rs", "cmd/mail.rs", "cmd/graph_up.rs", "cmd/calendar.rs", "cmd/calendar/share.rs", "import_pst.rs"];
    let modules: Modules = files.iter().map(|f| (module_of(f), f.to_string())).collect();
    let mut taken: Vec<String> = names(&modules, file, text).into_keys().map(|(_, name)| name).collect();
    taken.sort();
    taken
}

#[test]
fn a_file_goes_with_the_one_above_it() {
    let part = |file| part_of(file).map(|p| p.name);
    assert_eq!(part("session.rs"), Some("base"));
    assert_eq!(part("cmd/calendar/share.rs"), Some("pim"));
    assert_eq!(part("sync_driver/fetch.rs"), Some("top"));
    assert_eq!(part("cmd/not_there.rs"), None);
}

#[test]
fn a_part_stands_only_on_those_before_it_and_a_file_is_in_one() {
    for (n, part) in PARTS.iter().enumerate() {
        for on in &part.on {
            assert!(PARTS.iter().take(n).any(|p| p.name == *on), "{} stands on {on}", part.name);
        }
        for file in &part.files {
            assert_eq!(PARTS.iter().flat_map(|p| &p.files).filter(|f| *f == file).count(), 1, "{file}");
        }
    }
}

#[test]
fn paths_are_followed_to_the_file_they_name() {
    assert_eq!(taken("session.rs", "fn f() { crate::cmd::graph_up::walk(1); }"), ["cmd::graph_up::walk"]);
    assert_eq!(taken("session.rs", "memo: Option<crate::import_pst::Running>,"), ["import_pst::Running"]);
    // Only the first name after the module counts, and each name once.
    assert_eq!(taken("session.rs", "crate::import_pst::Running::new(); crate::import_pst::Running::end()"), ["import_pst::Running"]);
    assert_eq!(taken("cmd/mail.rs", "super::graph_up::walk(); super::fail(1); self::own(); std::mem::take(x)"), ["cmd::fail", "cmd::graph_up::walk"]);
    assert_eq!(taken("cmd/calendar/share.rs", "super::day(); super::super::mail::open()"), ["cmd::calendar::day", "cmd::mail::open"]);
    // A module below the file's own is named without `self`.
    assert_eq!(taken("cmd/mod.rs", "graph_up::walk(); other::thing()"), ["cmd::graph_up::walk"]);
}

#[test]
fn use_trees_are_followed_branch_by_branch() {
    let text = "use crate::{Session, cmd::{fail, graph_up::{self, walk as go}, mail}};\npub use super::*;\nfn f() { graph_up::end(); mail::open() }";
    let all = ["Session", "cmd::calendar::*", "cmd::fail", "cmd::graph_up::end", "cmd::graph_up::walk", "cmd::mail::open"];
    assert_eq!(taken("cmd/calendar/share.rs", text), all);
    // By another name; and a module brought in and not used takes nothing.
    assert_eq!(taken("cmd/mail.rs", "use crate::cmd::graph_up as up;\nfn f() { up::walk() }"), ["cmd::graph_up::walk"]);
    assert!(taken("cmd/mail.rs", "use super::graph_up;").is_empty());
    assert_eq!(taken("cmd/mail.rs", "use super::graph_up::*;"), ["cmd::graph_up::*"]);
}

/// The five the review of #3722 found.
#[test]
fn a_module_is_known_by_whatever_name_it_was_brought_in() {
    let walk = ["cmd::graph_up::walk"];
    // By a name another `use` gave, whichever stands first.
    assert_eq!(taken("cmd/mail.rs", "use crate::cmd as c;\nuse c::graph_up as up;\nfn f() { up::walk() }"), walk);
    assert_eq!(taken("cmd/mail.rs", "use c::graph_up as up;\nuse crate::cmd as c;\nfn f() { up::walk() }"), walk);
    // With all there is beside it; not one of the same name below the file's own module.
    assert_eq!(taken("cmd/mail.rs", "use crate::cmd::*;\nfn f() { graph_up::walk() }"), ["cmd::*", "cmd::graph_up::walk"]);
    assert_eq!(taken("cmd/mod.rs", "use crate::*;\nfn f() { graph_up::walk() }"), ["*", "cmd::graph_up::walk"]);
    // Nor does a name given in one function hide the module of that name from another.
    let text = "fn f() { use crate::session as graph_up; graph_up::end() }\nfn g() { graph_up::walk() }";
    assert!(taken("cmd/mod.rs", text).contains(&"cmd::graph_up::walk".to_string()));
    // A module passed on to others is taken where it is passed on; its raw name is its name.
    assert_eq!(taken("lib.rs", "pub use crate::cmd::graph_up as bridge;"), ["cmd::graph_up"]);
    assert_eq!(taken("lib.rs", "pub(crate) use crate::cmd::{graph_up, mail::open};"), ["cmd::graph_up", "cmd::mail::open"]);
    assert!(taken("lib.rs", "use crate::cmd::graph_up as bridge;").is_empty());
    assert_eq!(taken("session.rs", "fn f() { crate::cmd::r#graph_up::walk() }"), walk);
    // One name for two modules, in two functions: each use counts for both, so none is missed.
    let text = "fn f() { use crate::cmd::graph_up as up; up::walk() }\nfn g() { use crate::session as up; up::end() }";
    assert_eq!(taken("cmd/mail.rs", text), ["cmd::graph_up::end", "cmd::graph_up::walk", "session::end", "session::walk"]);
}

#[test]
fn what_only_tests_have_is_known_by_its_whole_condition_and_to_its_end() {
    let only = |condition: &str| taken("cmd/mail.rs", &format!("#[cfg({condition})]\nfn f() {{ crate::cmd::graph_up::walk() }}")).is_empty();
    for condition in
        ["test", "all(unix, test)", "all(test, unix)", "all(unix, any(test, feature = \"test-support\"))", "any(feature = \"test-support\", test)"]
    {
        assert!(only(condition), "{condition}");
    }
    for condition in ["unix", "not(test)", "any(unix, test)", "all(unix, not(any(windows, test, unix)))", "feature = \"test-support\""] {
        assert!(!only(condition), "{condition}");
    }
    let text = "fn f() {\n    #[cfg(test)]\n    let _ = if on { 0 } else { crate::cmd::graph_up::walk() };\n    crate::session::end()\n}";
    assert_eq!(taken("cmd/mail.rs", text), ["session::end"]);
    for item in [
        "const N: usize = if ON { 0 } else { crate::cmd::graph_up::walk() };",
        "#[allow(unused)]\n#[doc(alias = \"n\")]\nstatic N: usize = if ON { 0 } else { crate::cmd::graph_up::walk() };",
        "pub(crate) const fn walk() -> usize { crate::cmd::graph_up::walk() }",
        "fn walk() -> std::array::IntoIter<u8, { 1 + 3 }> { crate::cmd::graph_up::walk() }",
        "pub const unsafe fn walk() -> usize { crate::cmd::graph_up::walk() }",
    ] {
        assert_eq!(taken("cmd/mail.rs", &format!("#[cfg(test)]\n{item}\nfn f() {{ crate::session::end(); }}")), ["session::end"], "{item}");
    }
}

#[test]
fn a_statement_only_tests_have_is_left_out_whole_and_nothing_after_it() {
    for statement in [
        "if on { a() } else if off { b() } else { crate::cmd::graph_up::walk() }",
        "{ let x = 1; crate::cmd::graph_up::walk(x) }",
        "for x in y { crate::cmd::graph_up::walk(x) }",
    ] {
        let text = format!("fn f() {{\n    #[cfg(test)]\n    {statement}\n    crate::session::end();\n}}");
        assert_eq!(taken("cmd/mail.rs", &text), ["session::end"], "{statement}");
    }
}

#[test]
fn comments_strings_and_tests_take_nothing() {
    for text in [
        "/// As [`crate::cmd::graph_up::walk`].",
        "let s = \"crate::cmd::graph_up::walk\";",
        "#[cfg(test)]\nmod t {\n    fn f() { crate::cmd::graph_up::walk() }\n}",
        "#[cfg(test)]\nuse crate::cmd::graph_up::walk;",
        "#[cfg(any(test, feature = \"test-support\"))]\npub fn f() -> [u8; 2] { crate::cmd::graph_up::walk() }",
    ] {
        assert!(taken("cmd/mail.rs", text).is_empty(), "{text}");
    }
    // What comes after them does.
    let text = "struct A {\n    #[cfg(test)]\n    seen: crate::import_pst::Running,\n    memo: crate::cmd::graph_up::Memo,\n}";
    assert_eq!(taken("session.rs", text), ["cmd::graph_up::Memo"]);
    // A field ends at its own comma, not at one of its type, and whether or not it is `pub`.
    for field in ["pub seen: u8", "pub(crate) seen: u8", "seen: HashMap<String, crate::import_pst::Running>", "pub seen: Box<dyn Fn(u8) -> Vec<u8>>"]
    {
        let text = format!("struct A {{\n    #[cfg(test)]\n    {field},\n    memo: crate::cmd::graph_up::Memo,\n}}");
        assert_eq!(taken("session.rs", &text), ["cmd::graph_up::Memo"], "{field}");
    }
    assert_eq!(taken("session.rs", "#[cfg(not(test))]\nuse crate::import_pst::Running;"), ["import_pst::Running"]);
}

/// Every file of [`PARTS`], empty but for `texts`.
fn engine(texts: &[(&str, &str)]) -> Vec<(String, String)> {
    let text = |file: &str| texts.iter().find(|(f, _)| *f == file).map_or(String::new(), |(_, t)| t.to_string());
    PARTS.iter().flat_map(|p| &p.files).map(|f| (f.to_string(), text(f))).collect()
}

#[test]
fn a_name_from_a_part_not_stood_on_is_a_tie() {
    let files = engine(&[
        ("session.rs", "fn f() {}\nfn g() { crate::cmd::graph_up::walk() }"),
        // Down, and within a part, is no tie.
        ("cmd/graph_up.rs", "crate::cmd::mail::open(); crate::cmd::graph_down::take()"),
        // `import` doesn't stand on `mail`.
        ("print.rs", "crate::cmd::mail::open()"),
    ]);
    let found = ties(&files).unwrap();
    assert_eq!(found.iter().map(Tie::listed).collect::<Vec<_>>(), ["print.rs cmd::mail::open", "session.rs cmd::graph_up::walk"]);
    let tie = found.last().unwrap();
    assert_eq!((tie.line, tie.from, tie.to), (2, "base", "servers"));
}

#[test]
fn a_new_tie_and_a_line_whose_tie_is_gone_are_said() {
    let files = engine(&[("session.rs", "crate::cmd::graph_up::walk(); crate::cmd::mail::open()")]);
    let found = ties(&files).unwrap();
    let (new, gone) = problems(&found, &["session.rs cmd::graph_up::walk", "session.rs cmd::graph_up::end"]);
    assert_eq!(new.into_iter().map(Tie::listed).collect::<Vec<_>>(), ["session.rs cmd::mail::open"]);
    assert_eq!(gone, ["session.rs cmd::graph_up::end"]);
}

/// A new tie that is right has a way in: its line, with the reason.
#[test]
fn a_line_may_say_why_its_tie_is_right() {
    let list = "# About the list.\n\nsession.rs cmd::a::b\nsession.rs cmd::graph_up::walk  # the walk is the session's own\nlist.rs cmd::c::d #\n";
    let (ties, unsaid) = super::listed_ties(list);
    assert_eq!(ties, ["session.rs cmd::a::b", "session.rs cmd::graph_up::walk", "list.rs cmd::c::d"]);
    assert_eq!(unsaid, ["list.rs cmd::c::d"], "a `#` with nothing after it is no reason");
    let found = ties_of_walk();
    assert!(super::problems(&found, &ties).0.is_empty(), "a line with a reason allows its tie");
}

fn ties_of_walk() -> Vec<super::Tie> {
    vec![super::Tie { file: "session.rs".into(), name: "cmd::graph_up::walk".into(), line: 2, from: "base", to: "servers" }]
}

#[test]
fn a_file_in_no_part_and_one_that_is_gone_are_said() {
    let mut files = engine(&[]);
    files.retain(|(f, _)| f != "undo.rs");
    files.push(("cmd/new_thing.rs".into(), String::new()));
    let said = ties(&files).unwrap_err();
    assert!(said.contains("cmd/new_thing.rs is in no part") && said.contains("undo.rs is no longer there"), "{said}");
}

/// The check reads the engine as it is: a word that nothing else would notice missing.
#[test]
fn the_engines_own_files_are_read() {
    let files = sources(&crate::root()).unwrap();
    assert!(files.iter().any(|(f, _)| f == "cmd/calendar/share.rs"));
    assert!(!files.iter().any(|(f, _)| f == "cmd/calendar/meeting/tests.rs" || f.ends_with("_tests.rs")));
    ties(&files).unwrap();
}
