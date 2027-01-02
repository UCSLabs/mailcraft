// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options (#3167): every setting is on its page and is found by the search, File is a
//! place in the window like Mail, and the keyboard goes where the pointer does.

use std::ops::Range;
use std::sync::mpsc::channel;

use egui::accesskit::Role;
use egui::{Key, PointerButton, vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use super::*;
use crate::people_view::testing::{self, Window};

/// The tooltip of the setting called `label` (its name in the table) as things are.
pub(crate) fn tip(app: &MailApp, label: &str) -> String {
    let setting = all().find(|s| s.label == label).unwrap_or_else(|| panic!("no setting {label:?}"));
    setting.tip(app)
}

/// Where a setting was drawn in the last frames ([`drawn`]).
#[derive(Clone, Debug)]
pub(crate) struct Drawn {
    pub label: &'static str,
    pub text: egui::Rect,
    pub row: egui::Rect,
    /// Its control is under its label, in a window too narrow for both on a line.
    pub under: bool,
}

pub(crate) fn drawn_id() -> egui::Id {
    egui::Id::unique("options_drawn")
}

/// Where each setting of the page in view is, now that it stands still.
fn drawn(w: &mut Window) -> Vec<Drawn> {
    w.ctx.data_mut(|d| d.remove::<Vec<Drawn>>(drawn_id()));
    w.run_steps(1);
    let mut last: Vec<Drawn> = Vec::new();
    for d in w.ctx.data_mut(|d| d.remove_temp::<Vec<Drawn>>(drawn_id())).unwrap_or_default() {
        match last.iter_mut().find(|l| l.label == d.label) {
            Some(l) => *l = d,
            None => last.push(d),
        }
    }
    last
}

struct Quiet;

/// A computer that has desktop alerts turned off.
struct Barred;

impl crate::alerts::AlertHost for Barred {
    fn show(&self, _: &crate::alerts::DesktopAlert) -> Result<(), String> {
        Ok(())
    }
    fn trouble(&self) -> Option<crate::alerts::AlertTrouble> {
        Some(crate::alerts::AlertTrouble::TurnedOff)
    }
}

impl crate::alerts::AlertHost for Quiet {
    fn show(&self, _: &crate::alerts::DesktopAlert) -> Result<(), String> {
        Ok(())
    }
}

impl mailcraft_spell::HostChecker for Quiet {
    fn locales(&self) -> Vec<String> {
        vec!["en-GB".into(), "en-US".into()]
    }
    fn check(&self, _: &str, _: &str) -> Option<Vec<Range<usize>>> {
        None
    }
    fn suggest(&self, _: &str, _: &str) -> Vec<String> {
        Vec::new()
    }
}

impl crate::PictureCache for Quiet {
    fn usage(&self) -> (usize, u64) {
        (3, 9_000)
    }
    fn forget(&self, _: &str) {}
    fn clear(&self) -> Result<(), String> {
        Ok(())
    }
}

/// The window with everything a setting can depend on: a host for desktop alerts, spelling, kept
/// pictures and attachment previews, an account that signs in with Microsoft, a second time zone,
/// remembered senders and a warning put away.
fn full() -> Window {
    let mut w = testing::window("view.mail");
    let app = w.state_mut();
    app.session.driver.set_auto_sync(false);
    app.execute("ui.dismissReminder", json!({"all": true})).unwrap();
    app.services.alert = Some(Box::new(Quiet));
    app.services.spelling = Some(Box::new(Quiet));
    app.services.picture_cache = Some(Box::new(Quiet));
    app.services.attachment_preview = Some(crate::attachment_preview::Host { pdf: true, images: true, render: Box::new(|_| channel().1) });
    app.execute("account.add", json!({"email": "ada@example.org", "incoming": {"host": "outlook.office365.com"}, "auth": "oauth2"})).unwrap();
    app.execute("view.timeZone", json!({"second": "UTC"})).unwrap();
    app.ui.picture_senders = vec!["news@shop.example".into()];
    app.ui.attachment_preview_without_warning = [crate::attachment_preview::Format::Pdf].into();
    w.run_steps(3);
    w
}

fn open(w: &mut Window, section: Section) {
    w.state_mut().execute("ui.backstage", json!({"value": true, "page": "options", "section": section.code()})).unwrap();
    w.run_steps(4);
}

fn look_for(w: &mut Window, text: &str) {
    w.get_by_role(Role::SearchInput).set_text_value_accesskit(text);
    w.run_steps(3);
}

/// The names of the controls of a page, whatever their kind.
fn controls(w: &Window) -> Vec<String> {
    [Role::CheckBox, Role::ComboBox, Role::RadioGroup]
        .into_iter()
        .flat_map(|role| w.query_all_by_role(role).filter_map(|n| n.accesskit_node().label()).collect::<Vec<_>>())
        .collect()
}

thread_local! {
    /// The commands the settings have run in this test.
    pub(crate) static RAN: std::cell::RefCell<Vec<(String, Value)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether the page in view says `text` in sight, not in a tooltip.
fn in_sight(w: &Window, text: &str) -> bool {
    w.query_all_by_role(Role::Label).any(|n| n.accesskit_node().value().is_some_and(|said| said.contains(text)))
}

fn count(w: &Window, role: Role) -> usize {
    w.query_all_by_role(role).count()
}

#[test]
fn every_switch_and_list_of_every_page_is_found_by_its_label() {
    let mut w = full();
    w.set_size(vec2(1280.0, 2600.0));
    for section in Section::ALL {
        open(&mut w, section);
        let controls = controls(&w);
        if section != Section::Security {
            assert!(!controls.is_empty(), "{section:?} has nothing on it");
        }
        for name in controls {
            // (Two of them in one setting are named after it: "Working hours: Start".)
            let of = |s: &&Setting| {
                let label = s.label(w.state());
                name == label || name.starts_with(&format!("{label}: "))
            };
            let setting = all().find(|s| s.page == section && of(s)).unwrap_or_else(|| panic!("{name:?} is on {section:?} and in no table"));
            w.state_mut().options.find = setting.label(w.state());
            let found = hits(w.state(), section);
            assert!(found.is_some_and(|n| n > 0), "{name:?}: {found:?}");
            w.run_steps(3);
            assert!(super::tests::controls(&w).contains(&name), "{name:?} is shown for its own label");
            open(&mut w, section);
        }
    }
}

#[test]
fn every_entry_of_the_table_is_whole_and_drawn() {
    let mut w = full();
    w.set_size(vec2(1280.0, 2600.0));
    let mut seen = std::collections::BTreeSet::new();
    for s in all() {
        assert!(!s.group.is_empty() && !s.label.is_empty(), "{:?} {:?}", s.page, s.label);
        assert!(seen.insert((s.page.code(), s.label)), "{:?} is there twice", s.label);
    }
    // The settings of a group follow each other, so that each group has one card.
    for section in Section::ALL {
        let groups: Vec<&str> = all().filter(|s| s.page == section).map(|s| s.group).collect();
        let runs = groups.chunk_by(|a, b| a == b).count();
        let distinct: std::collections::BTreeSet<&str> = groups.iter().copied().collect();
        assert_eq!(runs, distinct.len(), "{section:?}");
    }
    // What there is on this computer is on its page, with this window's hosts and accounts.
    for section in Section::ALL {
        open(&mut w, section);
        let drawn = controls(&w);
        for s in all().filter(|s| s.page == section && (s.shown)(w.state()) && matches!(s.kind, Kind::Switch { .. } | Kind::Pick { .. })) {
            assert!(drawn.contains(&s.label(w.state())), "{:?} is not on {section:?}", s.label);
        }
    }
    let missing: Vec<&str> = all().filter(|s| !(s.shown)(w.state())).map(|s| s.label).collect();
    // (The format is there once Dates in the message list is Custom.)
    let mut expected = vec!["Date format", "Spelling is unavailable on this platform"];
    if !cfg!(target_os = "macos") {
        expected.push("Show the unread count on the Dock icon");
    }
    assert_eq!(missing, expected);
}

#[test]
fn a_page_without_its_host_is_not_there() {
    let mut w = testing::window("view.mail");
    // (No desktop alerts and no Dock: nothing to set under Notifications.)
    let expected = cfg!(target_os = "macos");
    assert_eq!(sections(w.state()).contains(&Section::Notifications), expected);
    let asked = w.state_mut().execute("ui.backstage", json!({"value": true, "section": "notifications"}));
    assert_eq!(asked.is_ok(), expected);
    // Without a spelling host the page says so, in a line.
    open(&mut w, Section::Writing);
    assert!(w.query_all_by_label_contains("Spelling is unavailable on this platform").next().is_some());
}

#[test]
fn the_search_takes_words_in_any_case_and_order_with_or_without_accents() {
    let mut w = full();
    let mut found = |text: &str| {
        w.state_mut().options.find = text.into();
        let find = wanted(text);
        Section::ALL.into_iter().flat_map(|s| listed(w.state(), s, &find)).map(|s| s.label).collect::<Vec<_>>()
    };
    assert_eq!(found("high contrast"), ["High contrast"]);
    assert_eq!(found("CONTRAST hi"), ["High contrast"]);
    assert_eq!(found("hígh cöntrast"), ["High contrast"]);
    // The related words, the group, the page, and the values of a list.
    assert!(found("night mode").contains(&"Interface theme"));
    assert!(found("spellcheck").contains(&"Check spelling as you type"));
    assert!(found("undo send").contains(&"Wait before sending"));
    assert_eq!(found("time zones second bar"), ["Second time zone in the time bar"]);
    assert!(found("graphite").contains(&"Accent"));
    assert!(found("24-hour").contains(&"Clock"));
    // What a tooltip says.
    assert_eq!(found("stronger edges"), ["High contrast"]);
    // Every word must match.
    assert!(found("contrast calendar").is_empty());
    assert!(found("zzzz").is_empty());
}

#[test]
fn the_column_counts_the_hits_and_the_pages_with_none_are_left_out() {
    let mut w = full();
    open(&mut w, Section::General);
    look_for(&mut w, "pictures");
    let app = w.state();
    assert_eq!(app.options.find, "pictures");
    let reading = hits(app, Section::Reading).unwrap();
    assert!(reading >= 5, "{reading}");
    assert_eq!(hits(app, Section::Security), Some(0));
    let row = w.get_by_role_and_label(Role::Button, "Reading");
    assert_eq!(row.accesskit_node().description().as_deref(), Some(format!("Reading: {reading}").as_str()));
    // The page's own heading is over what was found on it, and no other's is there.
    let headings: Vec<String> = w.get_all_by_role(Role::Heading).filter_map(|n| n.accesskit_node().label().or(n.accesskit_node().value())).collect();
    assert!(headings.iter().any(|h| h == "Reading") && !headings.iter().any(|h| h == "Security"), "{headings:?}");
    // A page chosen shows it whole again.
    w.get_by_role_and_label(Role::Button, "Calendar").click();
    w.run_steps(3);
    assert!(!searching(w.state()));
    assert_eq!(w.state().options.section, Section::Calendar);
    assert_eq!(hits(w.state(), Section::Reading), None);
    // Nothing found is said; so is it for signs that are in no word.
    for nothing in ["zzzz", "!!"] {
        look_for(&mut w, nothing);
        assert!(w.query_all_by_label_contains("No settings found").next().is_some() || w.query_all_by_value("No settings found").next().is_some());
        assert_eq!((count(&w, Role::CheckBox), count(&w, Role::ComboBox)), (0, 0));
    }
}

/// Why there are no desktop alerts is said once, also when a search shows one of their settings.
#[test]
fn what_is_in_the_way_of_alerts_is_said_under_any_of_them() {
    let mut w = full();
    w.state_mut().services.alert = Some(Box::new(Barred));
    let notice = crate::alerts::AlertTrouble::TurnedOff.notice();
    // (A text has a node for each of its lines too: how many places it is at.)
    let said = |w: &Window| w.query_all_by_value(&notice).map(|n| n.rect().top().round() as i32).collect::<std::collections::BTreeSet<_>>().len();
    open(&mut w, Section::Notifications);
    assert_eq!(said(&w), 1);
    for (text, switches) in [("new mail arrives", 1), ("reminders", 1)] {
        look_for(&mut w, text);
        assert!(count(&w, Role::CheckBox) >= switches, "{text}");
        assert_eq!(said(&w), 1, "{text}");
    }
}

#[test]
fn what_is_looked_for_is_marked_in_the_label() {
    let part = |text: &str, find: &str| marks(text, &wanted(find)).into_iter().map(|r| text[r].to_string()).collect::<Vec<_>>();
    assert_eq!(part("High contrast", "contr"), ["contr"]);
    assert_eq!(part("Réglages généraux", "regl gene"), ["Régl", "géné"]);
    // Characters that stand without spaces are marked as they were typed, together.
    assert_eq!(part("画像の表示設定", "表示"), ["表示"]);
    assert!(part("示された表", "表示").is_empty());
    // Two parts of one word that meet are one mark, and nothing looked for marks nothing.
    assert_eq!(part("Pictures", "pict ture"), ["Picture"]);
    assert!(part("Pictures", "").is_empty());
    // Whatever is typed, a mark is on characters' edges.
    for find in ["ß", "ss", "İ", "ﬁ", "e\u{301}", "ש", "\u{0}"] {
        for text in ["Straße ﬁne İstanbul", "e\u{301}te\u{301}", "שלום עולם", ""] {
            for r in marks(text, &wanted(find)) {
                assert!(text.get(r.clone()).is_some(), "{find:?} in {text:?}: {r:?}");
            }
        }
    }
}

#[test]
fn escape_ends_the_search_first_and_leaves_file_next() {
    let mut w = full();
    open(&mut w, Section::General);
    w.get_by_role(Role::SearchInput).focus();
    w.run_steps(2);
    testing::text(&mut w, "clock");
    assert!(searching(w.state()));
    testing::key(&mut w, Key::Escape);
    assert!(!searching(w.state()) && w.state().ui.backstage);
    assert_eq!(w.ctx.memory(|m| m.focused()), Some(find_id()), "the field keeps the keyboard");
    testing::key(&mut w, Key::Escape);
    assert!(!w.state().ui.backstage);
    // The same with the keyboard elsewhere on the page.
    open(&mut w, Section::General);
    look_for(&mut w, "clock");
    w.ctx.memory_mut(|m| m.focused().map(|id| m.surrender_focus(id)));
    w.run_steps(2);
    testing::key(&mut w, Key::Escape);
    assert!(!searching(w.state()) && w.state().ui.backstage);
    testing::key(&mut w, Key::Escape);
    assert!(!w.state().ui.backstage);
}

#[test]
fn file_is_a_place_in_the_window_that_a_tab_or_a_module_leaves() {
    let mut w = full();
    let tab = |w: &Window, name: &str| w.state().hit.rect("ribbonTab", crate::ribbon::hit_id(name));
    let (home, module) = (tab(&w, "Home").unwrap(), w.state().hit.rect("module", 1).unwrap());
    w.state_mut().execute("ui.tab", json!({"tab": "File"})).unwrap();
    w.run_steps(3);
    // The tabs and the modules stay where they were, and the page stands under the tabs.
    assert_eq!(tab(&w, "Home"), Some(home));
    assert_eq!(w.state().hit.rect("module", 1), Some(module));
    let first = w.state().hit.rect("filePage_general", 0).expect("the column of pages");
    assert!(first.min.y > home.max.y && first.min.x > module.max.x);
    testing::click(&mut w, home.center(), PointerButton::Primary, 1);
    assert!(!w.state().ui.backstage && w.state().ui.tab == "Home");
    w.state_mut().execute("ui.tab", json!({"tab": "File"})).unwrap();
    w.run_steps(3);
    testing::click(&mut w, module.center(), PointerButton::Primary, 1);
    assert!(!w.state().ui.backstage);
    assert_eq!(w.state().session.view.module, mailcraft_engine::Module::Calendar);
    // The module that is behind File is gone back to as well.
    w.state_mut().execute("ui.tab", json!({"tab": "File"})).unwrap();
    w.run_steps(3);
    testing::click(&mut w, module.center(), PointerButton::Primary, 1);
    assert!(!w.state().ui.backstage);
}

#[test]
fn the_arrows_go_along_the_pages_and_down_from_the_search() {
    let mut w = full();
    open(&mut w, Section::General);
    w.get_by_role(Role::SearchInput).focus();
    w.run_steps(2);
    for _ in 0..3 {
        testing::key(&mut w, Key::ArrowDown);
    }
    testing::key(&mut w, Key::ArrowUp);
    assert!(w.get_by_role_and_label(Role::Button, "Appearance").is_focused());
    assert_eq!(w.state().options.section, Section::General, "the arrows only move the keyboard");
    testing::key(&mut w, Key::Enter);
    assert_eq!(w.state().options.section, Section::Appearance);
    assert_eq!(w.get_by_role_and_label(Role::Button, "Appearance").accesskit_node().is_selected(), Some(true));
}

#[test]
fn the_command_opens_a_page_and_says_which() {
    let mut w = full();
    let app = w.state_mut();
    let said = app.execute("ui.backstage", json!({"value": true, "section": "security"})).unwrap();
    assert_eq!(said, json!({"value": true, "page": "options", "section": "security"}));
    // Options again, while it is open, stays where it is; File opened afresh starts over.
    assert_eq!(app.execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap()["section"], "security");
    app.execute("ui.backstage", json!({"value": false})).unwrap();
    assert_eq!(app.execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap()["section"], "general");
    for bad in [json!({"section": "mail"}), json!({"section": ""}), json!({"page": "about", "section": "general"})] {
        let was = (app.ui.backstage, app.ui.backstage_page.clone(), app.options.section);
        assert!(app.execute("ui.backstage", bad.clone()).is_err(), "{bad}");
        assert_eq!((app.ui.backstage, app.ui.backstage_page.clone(), app.options.section), was);
    }
}

#[test]
fn a_page_is_one_column_however_wide_the_window_is() {
    let mut w = full();
    for width in [1280.0, 2560.0] {
        w.set_size(vec2(width, 1400.0));
        open(&mut w, Section::Reading);
        let left = w.state().hit.rect("filePage_general", 0).unwrap().max.x;
        for role in [Role::CheckBox, Role::ComboBox] {
            for node in w.query_all_by_role(role) {
                assert!(node.rect().max.x <= left + PAGE_W + 60.0, "{:?} at {:?}", node.accesskit_node().label(), node.rect());
            }
        }
    }
}

/// A label and its controls are on one centre line, in the middle of their row, and the controls
/// of a page all end at one edge: at the left where text runs from right to left.
#[test]
fn labels_and_controls_line_up() {
    let _language = crate::i18n::RestoreLanguage::hold();
    for language in ["en", "he", "de"] {
        let mut w = full();
        w.set_size(vec2(1500.0, 2600.0));
        w.state_mut().execute("ui.accent", json!({"accent": "custom", "color": "#c4185c"})).unwrap();
        w.state_mut().execute("ui.language", json!({"language": language})).unwrap();
        for section in Section::ALL {
            open(&mut w, section);
            for kept in [true, false] {
                // (The remembered senders are a count that unfolds, or "None".)
                w.state_mut().ui.picture_senders = if kept { vec!["news@shop.example".into()] } else { Vec::new() };
                w.run_steps(3);
                let rows = drawn(&mut w);
                assert!(!rows.is_empty(), "{section:?}");
                let roles = [Role::CheckBox, Role::ComboBox, Role::RadioButton, Role::Button, Role::TextInput, Role::Label];
                let nodes: Vec<egui::Rect> = roles.into_iter().flat_map(|r| w.query_all_by_role(r).map(|n| n.rect()).collect::<Vec<_>>()).collect();
                let edge = |r: egui::Rect| if language == "he" { r.min.x } else { r.max.x };
                let end = edge(rows[0].row);
                for d in &rows {
                    let what = format!("{language} {section:?} {:?}: {d:?}", d.label);
                    assert!(!d.under, "{what}");
                    assert!((d.text.center().y - d.row.center().y).abs() <= 1.0, "{what}");
                    assert_eq!(edge(d.row), end, "{what}");
                    let beside = |r: &&egui::Rect| d.row.contains(r.center()) && !d.text.contains(r.center());
                    let controls: Vec<egui::Rect> = nodes.iter().filter(beside).copied().collect();
                    if all().any(|s| s.label == d.label && matches!(s.kind, Kind::Said)) {
                        continue;
                    }
                    // (A heading with nothing to press beside it, as Your organisation without an Exchange account.)
                    if controls.is_empty() && all().any(|s| s.label == d.label && s.on_heading) {
                        continue;
                    }
                    assert!(!controls.is_empty(), "{what}");
                    for r in &controls {
                        assert!((r.center().y - d.text.center().y).abs() <= 1.0, "{what}: {r:?}");
                    }
                    let last = controls.iter().map(|r| (edge(*r) - end).abs()).fold(f32::MAX, f32::min);
                    assert!(last <= 1.0, "{what}: the last ends {last} from the edge: {controls:?}");
                }
            }
        }
    }
}

/// Lists under each other are one width where they would be nearly the same.
#[test]
fn drop_downs_of_nearly_one_width_are_one_width() {
    let mut w = full();
    w.set_size(vec2(1500.0, 2600.0));
    for section in Section::ALL {
        open(&mut w, section);
        let mut widths: Vec<f32> = all()
            .filter(|s| s.page == section && matches!(s.kind, Kind::Pick { few: false, .. }))
            .filter_map(|s| w.query_by_role_and_label(Role::ComboBox, &s.label(w.state())).map(|n| n.rect().width()))
            .collect();
        widths.sort_by(f32::total_cmp);
        for pair in widths.windows(2) {
            let apart = pair[1] - pair[0];
            assert!(apart < 0.5 || apart > NEARLY - 0.5, "{section:?}: {widths:?}");
        }
    }
}

/// Every page draws, and its controls are on it, in a narrow window, at twice the size, from right
/// to left and in high contrast.
#[test]
fn every_page_fits_whatever_the_window() {
    let _language = crate::i18n::RestoreLanguage::hold();
    for (language, scale, size, high) in [
        ("en", 100, vec2(700.0, 900.0), false),
        ("he", 100, vec2(1000.0, 900.0), true),
        ("de", 200, vec2(1500.0, 1200.0), false),
        ("he", 200, vec2(900.0, 900.0), false),
        ("en", 100, vec2(320.0, 500.0), true),
    ] {
        let mut w = full();
        w.set_size(size);
        let app = w.state_mut();
        app.execute("ui.language", json!({"language": language})).unwrap();
        app.execute("ui.interfaceSize", json!({"value": scale})).unwrap();
        app.execute("ui.highContrast", json!({"on": high})).unwrap();
        for section in Section::ALL {
            open(&mut w, section);
            let screen = w.ctx.content_rect();
            for role in [Role::CheckBox, Role::ComboBox, Role::RadioButton, Role::TextInput] {
                for node in w.query_all_by_role(role) {
                    let r = node.rect();
                    let (name, inside) = (node.accesskit_node().label(), r.min.x >= screen.min.x - 0.5 && r.max.x <= screen.max.x + 0.5);
                    assert!(inside, "{language} {scale}% {size:?} {section:?}: {name:?} at {r:?} in {screen:?}");
                }
            }
        }
    }
}

#[test]
fn a_narrow_window_keeps_the_pages_and_the_search() {
    let mut w = full();
    w.set_size(vec2(700.0, 700.0));
    open(&mut w, Section::General);
    // The column is icons, each with its name; the search is over the page.
    let row = w.get_by_role_and_label(Role::Button, "Security").rect();
    assert!(row.width() < FULL_COLUMN, "{row:?}");
    let find = w.state().hit.rect("findSetting", 0).unwrap();
    assert!(find.min.x > row.max.x);
    // Over the settings alone: there are none on the other pages of File.
    for page in ["info", "open", "signatures", "about"] {
        w.state_mut().execute("ui.backstage", json!({"value": true, "page": page})).unwrap();
        w.run_steps(3);
        assert!(w.state().hit.rect("findSetting", 0).is_none(), "{page}");
    }
    open(&mut w, Section::General);
    look_for(&mut w, "clock");
    assert!(w.query_by_role_and_label(Role::RadioGroup, "Clock").is_some() || w.query_by_role_and_label(Role::ComboBox, "Clock").is_some());
}

/// Narrower than the column with its names is.
const FULL_COLUMN: f32 = 200.0;

/// The label of a switch is a part of it, as that of a checkbox.
#[test]
fn a_click_on_a_switchs_label_turns_it() {
    let mut w = full();
    open(&mut w, Section::Appearance);
    let was = w.state().ui.high_contrast;
    let switch = w.get_by_role_and_label(Role::CheckBox, "High contrast").rect();
    let page = w.state().hit.rect("filePage_general", 0).unwrap().max.x;
    testing::click(&mut w, egui::pos2(page + 70.0, switch.center().y), PointerButton::Primary, 1);
    assert_ne!(w.state().ui.high_contrast, was);
}

/// What a setting tells the owner before it is turned on is still told.
#[test]
fn what_leaves_the_computer_is_in_the_tooltips() {
    let w = full();
    let app = w.state();
    assert!(tip(app, "Download pictures in mail automatically").contains("tells its sender that you opened the message, and when"));
    let contacts = tip(app, "Download pictures in mail from people in my contacts");
    assert!(contacts.contains("Tells them that you opened the message, and when") && contacts.contains("never in Junk E-mail"), "{contacts}");
    assert!(tip(app, "Keep downloaded pictures on this computer").contains("never written to disk, so servers may see more openings"));
    assert!(tip(app, "Remove tracking codes from links I open or copy").contains("still tells them of your click"));
    assert!(tip(app, "Preview attachments").contains("with your permissions"));
    assert!(tip(app, "Remember passwords and sign-ins on this computer").contains("never in the mailbox or its settings"));
}

/// A tooltip is two short lines at most: a page of text under the pointer is read by nobody.
#[test]
fn tooltips_are_short() {
    for setting in all() {
        assert!(setting.tip.chars().count() <= 120, "{}: {}", setting.label, setting.tip);
    }
}

/// Who is asked for a sender's image and what each is told, and what doesn't work on this computer,
/// is read without pointing at anything.
#[test]
fn what_the_owner_must_know_first_is_in_sight() {
    let mut w = full();
    w.set_size(vec2(1280.0, 2600.0));
    open(&mut w, Section::Reading);
    for told in [
        "Gravatar is asked for the sender's picture and told a hash of their address",
        "favicon.im, then Google, are asked for their website's icon and told the sender's domain",
        "Only for the people you know",
        "never for Junk E-mail",
        "only when your mail server confirms the mail is from them",
    ] {
        assert!(in_sight(&w, told), "{told}");
    }
    // It is found by its words too.
    look_for(&mut w, "website's icon");
    assert!(in_sight(&w, "Gravatar is asked"));
    w.state_mut().services.pictures = None;
    w.state_mut().services.jmap_pictures = None;
    open(&mut w, Section::Reading);
    assert!(in_sight(&w, "This build can't download pictures"));
    w.state_mut().services.own_keys = Some(Box::new(|_| channel().1));
    let missing = crate::own_keys::Listing { gnupg: crate::own_keys::Gnupg::Missing, smime: crate::own_keys::SmimePlace::None, ..Default::default() };
    w.state_mut().security.listing = Some(missing);
    open(&mut w, Section::Security);
    assert!(in_sight(&w, "GnuPG isn't installed") && in_sight(&w, "no place MailCraft knows for S/MIME certificates"));
    open(&mut w, Section::General);
    assert_eq!(in_sight(&w, "On Wayland, this needs XWayland"), cfg!(any(target_os = "linux", target_os = "freebsd")));
}

/// Undo and Redo in the title bar change what File covers, so they do nothing there, as their keys.
#[test]
fn undo_in_the_title_bar_does_nothing_over_file() {
    let mut w = full();
    let deleted = |w: &Window| w.state().session.can_undo();
    let mailbox = &w.state().session.mailbox;
    let inbox = mailbox.folder_of_kind(mailbox.default_account_row().expect("an account").id, mailcraft_model::FolderKind::Inbox).expect("an Inbox");
    let id = mailbox.messages_in(inbox).next().expect("a message").id;
    let folder = |w: &Window| w.state().session.mailbox.message(id).map(|m| m.folder);
    let before = folder(&w);
    w.state_mut().execute("mail.delete", json!({"id": id})).unwrap();
    w.run_steps(3);
    let gone = folder(&w);
    assert!(gone != before && deleted(&w));
    open(&mut w, Section::General);
    let undo = w.state().hit.rect("qat", crate::ribbon::hit_id("edit.undo")).expect("Undo in the title bar").center();
    testing::click(&mut w, undo, PointerButton::Primary, 1);
    assert_eq!(folder(&w), gone, "over File");
    crate::backstage::leave(w.state_mut());
    w.run_steps(3);
    testing::click(&mut w, undo, PointerButton::Primary, 1);
    assert_eq!(folder(&w), before, "with File left");
}

/// A module's tooltip names its shortcut only where the shortcut does something.
#[test]
fn a_modules_tooltip_over_file_names_no_shortcut() {
    let mut w = full();
    let tip = |w: &Window| crate::nav::switch_tip(w.state(), mailcraft_engine::Module::Calendar, "view.calendar");
    assert!(tip(&w).contains('('), "{}", tip(&w));
    open(&mut w, Section::General);
    assert!(!tip(&w).contains('('), "{}", tip(&w));
}

/// A command chosen in Search commands acts on what File covers, so File isn't left over it.
#[test]
fn search_commands_leaves_file_first() {
    let mut w = full();
    open(&mut w, Section::General);
    let button = w.state().hit.rect("ribbonSearch", 0).expect("Search commands").center();
    testing::click(&mut w, button, PointerButton::Primary, 1);
    assert_eq!(testing::dialog(&w), Some("commands"));
    assert!(!w.state().ui.backstage);
}

/// The command opens the page it names, whether File is open or not.
#[test]
fn a_page_named_alone_is_opened() {
    let mut w = full();
    for _ in 0..2 {
        let said = w.state_mut().execute("ui.backstage", json!({"section": "calendar"})).unwrap();
        assert_eq!(said, json!({"value": true, "page": "options", "section": "calendar"}));
    }
    w.state_mut().execute("ui.backstage", json!({})).unwrap();
    assert!(!w.state().ui.backstage, "with nothing named it is a toggle");
}

/// Tab goes on down a page that is longer than the window, and what has the keyboard is seen.
#[test]
fn the_keyboard_scrolls_the_page() {
    let mut w = full();
    w.set_size(vec2(1000.0, 420.0));
    open(&mut w, Section::Reading);
    w.get_by_role_and_label(Role::ComboBox, "Dates in the message list").focus();
    w.run_steps(3);
    for _ in 0..12 {
        testing::key(&mut w, Key::Tab);
        w.run_steps(20);
        let id = w.ctx.memory(|m| m.focused()).expect("something has the keyboard");
        let control = w.ctx.read_response(id).expect("it is drawn").rect;
        let page = egui::Rect::from_min_max(w.state().hit.rect("filePage_general", 0).unwrap().right_top(), w.ctx.content_rect().max);
        assert!(control.min.x < page.min.x || page.y_range().contains(control.center().y), "{control:?} in {page:?}");
    }
}

/// Every switch and list there is, and the command it runs: written down here, so that a page that
/// loses one, or one that does nothing any more, is noticed. Each is used once as the owner does.
#[test]
fn every_setting_is_there_and_runs_its_command() {
    let mut expected = vec![
        ("When MailCraft starts, show", "ui.startView"),
        ("Close to system tray", "ui.closeToTray"),
        ("Language", "ui.language"),
        ("Clock", "file.options"),
        ("Interface theme", "ui.theme"),
        ("Dark theme", "ui.darkStyle"),
        ("High contrast", "ui.highContrast"),
        ("Show messages on a light background", "ui.lightMessages"),
        ("Write messages on a light background", "ui.lightCompose"),
        ("Interface size", "ui.interfaceSize"),
        ("Animations", "ui.animations"),
        ("Preview lines", "file.options"),
        ("Dates in the message list", "file.options"),
        ("Swipe to the left", "ui.swipeAction"),
        ("Swipe to the right", "ui.swipeAction"),
        ("Show the Favorites from Outlook in the folder pane", "view.favorites"),
        ("Mark as read in the reading pane", "file.options"),
        ("Mark it as read", "file.options"),
        ("After moving or deleting", "file.options"),
        ("Remove tracking codes from links I open or copy", "ui.removeTrackingCodes"),
        ("Download pictures in mail automatically", "ui.downloadPicturesAutomatically"),
        ("Download pictures in mail from people in my contacts", "ui.downloadPicturesFromContacts"),
        ("Show picture attachments as pictures", "ui.attachmentPictures"),
        ("Show sender images from Gravatar, favicon.im and Google", "ui.senderImages"),
        ("Keep downloaded pictures on this computer", "ui.keepPictures"),
        // (Set by hand only: there is no command that could.)
        ("Preview attachments", ""),
        ("Open in a new window", "ui.repliesInWindow"),
        ("Include the original message when replying", "file.options"),
        ("Edit the original as part of my text", "file.options"),
        ("Wait before sending", "sync.waitBeforeSending"),
        ("Automatic bulleted and numbered lists", "file.options"),
        ("Capitalize the first word of sentences", "file.options"),
        ("Check spelling as you type", "ui.spelling"),
        ("Default spelling language", "ui.spelling"),
        ("Ignore words in UPPERCASE", "ui.spelling"),
        ("Ignore words that contain numbers", "ui.spelling"),
        ("When new mail arrives", "ui.desktopAlerts"),
        ("For reminders", "ui.desktopAlerts"),
        ("Hide names and subjects in desktop alerts and window titles", "ui.privateTitles"),
        ("Week starts on", "file.options"),
        ("Use my own working hours", "view.workHours"),
        ("Time scale", "view.timeScale"),
        ("Show week numbers in the Month view and the date navigator", "view.weekNumbers"),
        ("Reminder for new appointments", "file.options"),
        (crate::reading::DELETE_ANSWERED, "calendar.deleteAnsweredRequests"),
        ("Follow this computer's time zone", "view.timeZone"),
        ("Second time zone in the time bar", "view.timeZone"),
        ("Send and receive automatically", "file.options"),
        ("Messages to download per folder", "file.options"),
        ("Remember passwords and sign-ins on this computer", "ui.rememberSignIn"),
    ];
    if cfg!(target_os = "macos") {
        expected.push(("Show the unread count on the Dock icon", "ui.dockBadge"));
    }
    let mut w = full();
    w.set_size(vec2(1280.0, 2600.0));
    let mut ran = Vec::new();
    let set_by_hand: Vec<&Setting> = all().filter(|s| matches!(s.kind, Kind::Switch { .. } | Kind::Pick { .. }) && (s.shown)(w.state())).collect();
    for s in set_by_hand {
        open(&mut w, s.page);
        RAN.take();
        let label = s.label(w.state());
        match &s.kind {
            Kind::Switch { on, set } => {
                let was = on(w.state());
                w.get_by_role_and_label(Role::CheckBox, &label).click();
                w.run_steps(3);
                let commands = RAN.take();
                if commands.is_empty() {
                    assert_ne!(on(w.state()), was, "{label}");
                }
                ran.push((s.label, commands));
                set(w.state_mut(), was);
            }
            Kind::Pick { choices, set, .. } => {
                let list = choices(w.state());
                let was = list.iter().find(|c| c.on).unwrap_or_else(|| panic!("{label}: none is in use")).value.clone();
                // (No other language than the tests' own: it is the whole program's.)
                let other = list
                    .iter()
                    .find(|c| if s.label == "Language" { c.value == "en" } else { !c.on })
                    .unwrap_or_else(|| panic!("{label}: one choice"));
                if let Some(drop_down) = w.query_by_role_and_label(Role::ComboBox, &label) {
                    drop_down.click();
                    w.run_steps(4);
                }
                w.query_all_by_label(&other.name).last().unwrap_or_else(|| panic!("{label}: no {:?}", other.name)).click();
                w.run_steps(3);
                ran.push((s.label, RAN.take()));
                set(w.state_mut(), &was);
            }
            _ => {}
        }
        let app = w.state_mut();
        app.dialog = None;
        app.asking = Default::default();
        w.run_steps(2);
    }
    let ran: Vec<(&str, &str)> = ran.iter().map(|(label, commands)| (*label, commands.first().map_or("", |(id, _)| id.as_str()))).collect();
    assert_eq!(ran, expected);
}
