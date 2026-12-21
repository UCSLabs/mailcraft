// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An event changed here, written into the document a calendar server sent (#209 D6):
//! only the properties that changed here are replaced; every other line of the document (alarms,
//! attachments, another program's own properties, the zones it names) is kept as it came, folded
//! as it came (RFC 5545 section 3.1).

use crate::values::When;

/// The properties of the event that are always written anew: the stamps of a change.
const STAMPS: [&str; 2] = ["DTSTAMP", "LAST-MODIFIED"];

/// Most alarms looked at for the one the reminder is (as many as the reader keeps).
const MAX_ALARMS: usize = 16;

/// Most lines a document may have to be changed here (a document is at most a megabyte).
const MAX_LINES: usize = 100_000;

/// One content line with the lines folded into it, as they came, and its name in upper case.
struct Group<'a> {
    lines: Vec<&'a str>,
    name: String,
}

fn groups(doc: &str) -> Option<Vec<Group<'_>>> {
    let mut out: Vec<Group<'_>> = Vec::new();
    // (The mark some servers begin a file with is no part of its first line.)
    let doc = doc.strip_prefix('\u{feff}').unwrap_or(doc);
    for (n, line) in doc.split('\n').enumerate() {
        if n >= MAX_LINES {
            return None;
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.starts_with([' ', '\t']) {
            // (A folded line goes with the one before; one with none before is no document.)
            out.last_mut()?.lines.push(line);
            continue;
        }
        if line.is_empty() {
            continue;
        }
        let name = line.split([':', ';']).next().unwrap_or_default().trim().to_ascii_uppercase();
        out.push(Group { lines: vec![line], name });
    }
    Some(out)
}

/// The value of a group's first line after its name and parameters (`BEGIN:VEVENT` → `VEVENT`).
fn value<'a>(g: &Group<'a>) -> &'a str {
    g.lines.first().and_then(|l| l.split_once(':')).map(|(_, v)| v.trim()).unwrap_or_default()
}

/// The components a document's groups are in, for each group: the path of `BEGIN`s it is under.
fn paths(groups: &[Group<'_>]) -> Option<Vec<Vec<String>>> {
    let mut stack: Vec<String> = Vec::new();
    let mut out = Vec::with_capacity(groups.len());
    for g in groups {
        match g.name.as_str() {
            "BEGIN" => {
                out.push(stack.clone());
                if stack.len() >= 16 {
                    return None;
                }
                stack.push(value(g).to_ascii_uppercase());
            }
            "END" => {
                let ends = value(g).to_ascii_uppercase();
                if stack.last() != Some(&ends) {
                    return None;
                }
                stack.pop();
                out.push(stack.clone());
            }
            _ => out.push(stack.clone()),
        }
    }
    stack.is_empty().then_some(out)
}

fn is_event(path: &[String]) -> bool {
    path.len() == 2 && path.first().is_some_and(|c| c == "VCALENDAR") && path.get(1).is_some_and(|c| c == "VEVENT")
}

/// Whether a group is a line of one of the event's alarms, or begins or ends one.
fn in_alarm(g: &Group<'_>, path: &[String]) -> bool {
    path.get(2).is_some_and(|c| c == "VALARM")
        || (is_event(path) && matches!(g.name.as_str(), "BEGIN" | "END") && value(g).eq_ignore_ascii_case("VALARM"))
}

fn events(groups: &[Group<'_>]) -> usize {
    groups.iter().filter(|g| g.name == "BEGIN" && value(g).eq_ignore_ascii_case("VEVENT")).count()
}

/// A document's zones: each one's `TZID` and the groups of its block.
fn zones(groups: &[Group<'_>], paths: &[Vec<String>]) -> Vec<(String, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < groups.len() {
        let top = paths.get(at).is_some_and(|p| p.len() == 1);
        if top && groups.get(at).is_some_and(|g| g.name == "BEGIN" && value(g).eq_ignore_ascii_case("VTIMEZONE")) {
            let start = at;
            let mut tzid = String::new();
            while at < groups.len() {
                let Some(g) = groups.get(at) else { break };
                if g.name == "TZID" && paths.get(at).is_some_and(|p| p.len() == 2) {
                    tzid = value(g).to_string();
                }
                at += 1;
                if g.name == "END" && value(g).eq_ignore_ascii_case("VTIMEZONE") && paths.get(at - 1).is_some_and(|p| p.len() == 1) {
                    break;
                }
            }
            out.push((tzid, start..at));
            continue;
        }
        at += 1;
    }
    out
}

/// The groups of each of the event's alarms, [`MAX_ALARMS`] at most.
fn alarms(groups: &[Group<'_>], paths: &[Vec<String>]) -> Vec<std::ops::Range<usize>> {
    let mut alarms: Vec<std::ops::Range<usize>> = Vec::new();
    let mut start = None;
    for (at, (g, p)) in groups.iter().zip(paths).enumerate() {
        if !is_event(p) || !in_alarm(g, p) {
            continue;
        }
        if g.name == "BEGIN" {
            start = Some(at);
        } else if let Some(from) = start.take() {
            alarms.push(from..at + 1);
            if alarms.len() >= MAX_ALARMS {
                break;
            }
        }
    }
    alarms
}

/// A group's line without its folds.
fn unfolded(g: &Group<'_>) -> String {
    g.lines.iter().enumerate().map(|(n, l)| if n == 0 { *l } else { l.get(1..).unwrap_or_default() }).collect()
}

/// Whether a `TRIGGER` goes by the event's end.
fn from_end(g: &Group<'_>) -> bool {
    unfolded(g).to_ascii_uppercase().replace('"', "").split(':').next().is_some_and(|head| head.contains("RELATED=END"))
}

/// A `TRIGGER` that names a moment, `minutes` later; `None` for one that doesn't.
fn moved_trigger(g: &Group<'_>, minutes: i64) -> Option<String> {
    let line = unfolded(g);
    let value = value_at(&line)?;
    let at = When::parse(line.get(value..)?)?;
    let utc = match at {
        When::Date(_) => return None,
        When::Local(_) => "",
        When::Utc(_) => "Z",
    };
    let (head, at) = (line.get(..value)?, at.wall().add_minutes(minutes));
    let d = at.date;
    // (A moment the form has no room for stays as it was.)
    (1..=9999).contains(&d.year).then(|| format!("{head}{:04}{:02}{:02}T{:02}{:02}{:02}{utc}", d.year, d.month, d.day, at.hour, at.minute, at.second))
}

/// Whether a part of a rule says where it ends (`UNTIL=…`, `COUNT=…`).
fn ends_rule(part: &str) -> bool {
    let name = part.split('=').next().unwrap_or_default().trim();
    name.eq_ignore_ascii_case("UNTIL") || name.eq_ignore_ascii_case("COUNT")
}

/// Where the value of a content line begins: after the first colon outside quotes.
fn value_at(line: &str) -> Option<usize> {
    let mut quoted = false;
    line.char_indices().find_map(|(at, c)| {
        quoted ^= c == '"';
        (c == ':' && !quoted).then(|| at.saturating_add(1))
    })
}

/// The groups of the alarm of `groups` that MailCraft shows as the event's reminder: the first
/// the reader takes one from. Each is read by itself, with the event's times and the zones.
fn reminder_alarm(groups: &[Group<'_>], paths: &[Vec<String>], offset_at: &dyn Fn(i64) -> i32) -> Option<std::ops::Range<usize>> {
    let lines = |range: std::ops::Range<usize>| groups.get(range).into_iter().flatten().flat_map(|g| g.lines.iter().copied());
    let times = groups.iter().zip(paths).filter(|(g, p)| is_event(p) && TIMES.contains(&g.name.as_str())).flat_map(|(g, _)| g.lines.iter().copied());
    let mut head: Vec<&str> = vec!["BEGIN:VCALENDAR"];
    head.extend(zones(groups, paths).into_iter().flat_map(|(_, range)| lines(range)));
    head.push("BEGIN:VEVENT");
    head.extend(times);
    alarms(groups, paths).into_iter().find(|alarm| {
        let mut doc = head.clone();
        doc.extend(lines(alarm.clone()));
        doc.extend(["END:VEVENT", "END:VCALENDAR", ""]);
        crate::parse(&doc.join("\r\n"), offset_at).events.first().is_some_and(|e| e.reminder_minutes.is_some())
    })
}

/// What a calendar server's document of one event holds that decides whether the event read from
/// it shows all of it (#209 D6): a reader keeps what it knows and skips the rest, so a meeting
/// whose people it can't name, or days it doesn't read, would otherwise look like one appointment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    /// How many events (`VEVENT`) the document has, a day of a series changed on its own included.
    pub events: usize,
    /// Whether people are in it (`ORGANIZER`, `ATTENDEE`), however they are named.
    pub people: bool,
    /// Whether it gives days of its own other than [`Shape::instances`]: `RDATE`, `EXRULE`, or a
    /// `RECURRENCE-ID` with a `RANGE` parameter (RFC 5545 section 3.8.4.4) or that is no changed
    /// day of the one series the document has.
    pub own_days: bool,
    /// How many of its events are days of its series changed on their own: a `VEVENT` with a
    /// `RECURRENCE-ID` (without a `RANGE` parameter) and the series' `UID`, beside exactly one
    /// series (one without).
    pub instances: usize,
    /// How many rules (`RRULE`) it has.
    pub rules: usize,
}

/// The [`Shape`] of `raw`; `None` when it is no calendar whose components open and close in turn.
pub fn shape(raw: &str) -> Option<Shape> {
    let groups = groups(raw)?;
    let paths = paths(&groups)?;
    let mut out = Shape { events: events(&groups), ..Shape::default() };
    for (g, path) in groups.iter().zip(&paths) {
        if !is_event(path) {
            continue;
        }
        match g.name.as_str() {
            "ORGANIZER" | "ATTENDEE" => out.people = true,
            "RDATE" | "EXRULE" => out.own_days = true,
            "RRULE" => out.rules = out.rules.saturating_add(1),
            _ => {}
        }
    }
    // Each top-level event's UID, and whether it names a day of a series.
    let blocks = event_blocks(&groups, &paths);
    let uid_of = |block: &std::ops::Range<usize>| {
        groups
            .get(block.clone())
            .into_iter()
            .flatten()
            .zip(paths.get(block.clone()).into_iter().flatten())
            .find(|(g, p)| is_event(p) && g.name == "UID")
            .map(|(g, _)| value(g).trim().to_string())
    };
    let has_range = |block: &std::ops::Range<usize>| {
        groups.get(block.clone()).into_iter().flatten().zip(paths.get(block.clone()).into_iter().flatten()).any(|(g, p)| {
            is_event(p)
                && g.name == "RECURRENCE-ID"
                && crate::lines::ContentLine::parse(&unfolded(g)).is_none_or(|line| line.params.iter().any(|p| p.name.eq_ignore_ascii_case("RANGE")))
        })
    };
    let series: Vec<Option<String>> = blocks.iter().filter(|(_, rid)| rid.is_none()).map(|(b, _)| uid_of(b)).collect();
    let instances = blocks.iter().filter(|(_, rid)| rid.is_some()).count();
    out.instances = match series.as_slice() {
        [Some(uid)] => blocks.iter().filter(|(b, rid)| rid.is_some() && !has_range(b) && uid_of(b).as_ref() == Some(uid)).count(),
        _ => 0,
    };
    out.own_days |= instances > out.instances;
    Some(out)
}

/// The properties that say when the event is: named together in what changed, or not at all.
pub const TIMES: [&str; 3] = ["DTSTART", "DTEND", "DURATION"];

/// For [`patch_event`]'s `changed`: only where the series' rule ends (`UNTIL`, `COUNT`) is taken
/// from `fresh`, into the rule as the server wrote it, which keeps all else it says (parts that
/// aren't read here among them).
pub const RULE_END: &str = "RRULE;UNTIL";

/// `raw` (the server's document of one event) with the event's `changed` properties (`SUMMARY`,
/// [`TIMES`], `CATEGORIES`…) taken from `fresh` (a document [`crate::write_in`] made of the event
/// as it is now), its stamps new, its `SEQUENCE` one higher, and, with the times or `EXDATE` (which
/// names its days in a zone), the zones `fresh` names that `raw` lacks added; everything else as it came. `VALARM` gives the alarm that is the
/// reminder the trigger of `fresh`'s (added when there is none, dropped when `fresh` has none);
/// every other alarm stays. With the times, the reminder gets that trigger too when its own names
/// a moment or goes by the event's end, or it would go off at another time than it says here; and
/// every other alarm that names a moment is put off by `later` minutes, as the event's start is
/// (but for an `ACTION:NONE`, which is no alarm). `None` when either is not a whole calendar of
/// exactly one event (a series with changed occurrences is not changed this way). `offset_at` is the
/// zone the event is shown in, as for [`crate::parse`].
pub fn patch_event(raw: &str, fresh: &str, changed: &[&str], later: i64, offset_at: &dyn Fn(i64) -> i32) -> Option<String> {
    let (old, new) = (groups(raw)?, groups(fresh)?);
    let (old_paths, new_paths) = (paths(&old)?, paths(&new)?);
    let top = |p: &Vec<String>| is_event(p);
    if events(&old) != 1 || events(&new) != 1 || !old_paths.iter().any(top) || !new_paths.iter().any(top) {
        return None;
    }
    let wanted = |g: &Group<'_>, p: &[String]| is_event(p) && (STAMPS.contains(&g.name.as_str()) || changed.contains(&g.name.as_str()));
    let timed = changed.contains(&"DTSTART");
    // (Where the rule ends, as `fresh` says it: its `UNTIL` and `COUNT` parts.)
    let rule_end: Option<Vec<String>> = (changed.contains(&RULE_END) && !changed.contains(&"RRULE")).then(|| {
        new.iter()
            .zip(&new_paths)
            .filter(|(g, p)| is_event(p) && g.name == "RRULE")
            .flat_map(|(g, _)| {
                let line = unfolded(g);
                let parts = value_at(&line).and_then(|at| line.get(at..)).unwrap_or_default().to_string();
                parts.split(';').filter(|part| ends_rule(part)).map(str::to_string).collect::<Vec<_>>()
            })
            .collect()
    });
    let shown = if timed || changed.contains(&"VALARM") { reminder_alarm(&old, &old_paths, offset_at) } else { None };
    let trigger_of = |r: &std::ops::Range<usize>| old.get(r.clone()).into_iter().flatten().find(|g| g.name == "TRIGGER");
    let stuck = timed
        && shown.as_ref().and_then(trigger_of).is_some_and(|t| from_end(t) || (later != 0 && moved_trigger(t, later).is_some()))
        && new.iter().zip(&new_paths).any(|(g, p)| in_alarm(g, p) && g.name == "TRIGGER");
    let alarms_change = changed.contains(&"VALARM") || stuck;
    let silent =
        |r: &std::ops::Range<usize>| old.get(r.clone()).into_iter().flatten().any(|g| g.name == "ACTION" && value(g).eq_ignore_ascii_case("NONE"));
    let put_off: Vec<std::ops::Range<usize>> =
        if timed && later != 0 { alarms(&old, &old_paths).into_iter().filter(|r| !silent(r)).collect() } else { Vec::new() };
    let new_alarm: Vec<&Group<'_>> = new.iter().zip(&new_paths).filter(|(g, p)| alarms_change && in_alarm(g, p)).map(|(g, _)| g).collect();
    let mut trigger = new_alarm.iter().find(|g| g.name == "TRIGGER");
    let stays = trigger.is_some();
    let reminder = shown.filter(|_| alarms_change);
    // (A new one goes before the others: the reader takes the first as the reminder.)
    let mut adding = if reminder.is_none() { new_alarm.as_slice() } else { &[] };
    let taken: Vec<&Group<'_>> = new.iter().zip(&new_paths).filter(|(g, p)| wanted(g, p)).map(|(g, _)| g).collect();
    let have: Vec<String> = zones(&old, &old_paths).into_iter().map(|(tzid, _)| tzid).collect();
    let missing: Vec<std::ops::Range<usize>> = if timed || changed.contains(&"EXDATE") { zones(&new, &new_paths) } else { Vec::new() }
        .into_iter()
        .filter(|(tzid, _)| !tzid.is_empty() && !have.contains(tzid))
        .map(|(_, r)| r)
        .collect();
    let sequence = old
        .iter()
        .zip(&old_paths)
        .find(|(g, p)| is_event(p) && g.name == "SEQUENCE")
        .and_then(|(g, _)| value(g).parse::<u32>().ok())
        .map_or(1, |n| n.saturating_add(1));
    let mut out = String::with_capacity(raw.len().saturating_add(fresh.len()));
    let mut push = |line: &str| {
        out.push_str(line);
        out.push_str("\r\n");
    };
    for (at, (g, path)) in old.iter().zip(&old_paths).enumerate() {
        let opens_event = g.name == "BEGIN" && value(g).eq_ignore_ascii_case("VEVENT");
        if opens_event {
            for range in &missing {
                for line in new.get(range.clone()).into_iter().flatten().flat_map(|g| g.lines.iter()) {
                    push(line);
                }
            }
        }
        // (The END of the event is the event's own line: its path is the calendar's.)
        let closes_event = g.name == "END" && value(g).eq_ignore_ascii_case("VEVENT") && path.len() == 1;
        if closes_event || (g.name == "BEGIN" && in_alarm(g, path) && is_event(path)) {
            for line in std::mem::take(&mut adding).iter().flat_map(|g| g.lines.iter()) {
                push(line);
            }
        }
        if closes_event {
            for line in taken.iter().flat_map(|g| g.lines.iter()) {
                push(line);
            }
            push(&format!("SEQUENCE:{sequence}"));
        }
        if reminder.as_ref().is_some_and(|r| r.contains(&at)) {
            // The reminder: all of it stays but when it goes off, and that it was seen.
            // (Seen already, and no other moment: it stays seen.)
            if !stays || (path.len() == 3 && g.name == "ACKNOWLEDGED" && (later != 0 || changed.contains(&"VALARM"))) {
                continue;
            }
            if path.len() == 3 && g.name == "TRIGGER" {
                for line in trigger.take().into_iter().flat_map(|t| t.lines.iter()) {
                    push(line);
                }
                continue;
            }
        }
        if path.len() == 3
            && g.name == "TRIGGER"
            && put_off.iter().any(|r| r.contains(&at))
            && let Some(line) = moved_trigger(g, later)
        {
            push(&line);
            continue;
        }
        if let Some(end) = &rule_end
            && is_event(path)
            && g.name == "RRULE"
        {
            let line = unfolded(g);
            let at = value_at(&line).unwrap_or(line.len());
            let (head, parts) = (line.get(..at).unwrap_or_default(), line.get(at..).unwrap_or_default());
            let kept = parts.split(';').filter(|part| !part.is_empty() && !ends_rule(part));
            let parts: Vec<&str> = kept.chain(end.iter().map(String::as_str)).collect();
            let mut folded = String::new();
            crate::lines::fold(&mut folded, &format!("{head}{}", parts.join(";")));
            push(&folded);
            continue;
        }
        let replaced = wanted(g, path) || (is_event(path) && g.name == "SEQUENCE");
        if !replaced {
            for line in &g.lines {
                push(line);
            }
        }
    }
    Some(out)
}

/// Whether MailCraft holds the whole rule of the series in `raw` (the server's document of one
/// event): written back, it says what it says there. Not when a part of it is ignored on reading
/// (`BYSETPOS` beside several days, several `BYMONTHDAY`, …); a part that only restates the start, or
/// the default, is nothing lost.
pub fn rule_held(raw: &str) -> bool {
    held(raw).unwrap_or(true)
}

/// [`rule_held`]; `None` without a rule.
fn held(raw: &str) -> Option<bool> {
    let groups = groups(raw)?;
    let paths = paths(&groups)?;
    let line = |name: &str| groups.iter().zip(&paths).find(|(g, p)| is_event(p) && g.name == name).map(|(g, _)| unfolded(g));
    let rule = line("RRULE")?;
    let rule = rule.get(value_at(&rule)?..)?;
    let start = line("DTSTART").and_then(|l| When::parse(l.get(value_at(&l)?..)?).map(When::wall));
    let (Some(read), Some(start)) = (crate::parse_rrule(rule), start) else { return Some(false) };
    let parts = |rule: &str| -> Vec<(String, Vec<String>)> {
        let mut out = Vec::new();
        for part in rule.split(';').filter(|p| !p.trim().is_empty()) {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            let mut values: Vec<String> = value.split(',').map(|v| v.trim().trim_start_matches('+').to_ascii_uppercase()).collect();
            values.sort();
            values.dedup();
            out.push((key.trim().to_ascii_uppercase(), values));
        }
        out
    };
    let (there, here) = (parts(rule), parts(&crate::rrule::format_for(&read, start, false)));
    let is = |values: &[String], one: u32| matches!(values, [v] if v.parse() == Ok(one));
    let month = matches!(read.freq, mailcraft_model::Freq::Monthly | mailcraft_model::Freq::Yearly);
    let restates = |key: &str, values: &[String]| match key {
        "INTERVAL" => is(values, 1),
        // (The first day of the week matters only to weeks that are left out.)
        "WKST" => read.interval <= 1 || read.freq != mailcraft_model::Freq::Weekly || matches!(values, [v] if v == "MO"),
        // (Without its month, a yearly rule means that day of every month.)
        "BYMONTHDAY" if read.freq == mailcraft_model::Freq::Yearly && !there.iter().any(|(k, _)| k == "BYMONTH") => false,
        "BYMONTHDAY" => month && read.nth.is_none() && is(values, start.date.day.into()),
        "BYMONTH" => read.freq == mailcraft_model::Freq::Yearly && is(values, start.date.month.into()),
        _ => false,
    };
    let kept = there.iter().all(|(key, values)| match here.iter().find(|(k, _)| k == key) {
        // (The end is the same day, however exactly it is given.)
        Some((_, ours)) => key == "UNTIL" || ours == values,
        None => restates(key, values),
    });
    Some(kept && here.iter().all(|(key, _)| there.iter().filter(|(k, _)| k == key).count() == 1))
}

/// `doc` (a calendar server's document of one series) skipping the days `now` instead of `was`, as
/// [`mailcraft_model::Event::exceptions`] names them for a series that starts on `start` here. Each
/// is named by the document's own `DTSTART`: its zone, its form and its time, or other programs
/// would not find the occurrence. What it skips already stays as it is written, unless one of
/// `was` is skipped no longer. `None` when it has no start that says how.
pub fn skip_days(doc: &str, start: mailcraft_time::Date, was: &[mailcraft_time::Date], now: &[mailcraft_time::Date]) -> Option<String> {
    let groups = groups(doc)?;
    let paths = paths(&groups)?;
    let first = groups.iter().zip(&paths).find(|(g, p)| is_event(p) && g.name == "DTSTART").map(|(g, _)| unfolded(g))?;
    let value = value_at(&first)?;
    // (`;TZID=…:` as it is there.)
    let head = first.get("DTSTART".len()..value)?;
    let at = When::parse(first.get(value..)?)?;
    let named: std::collections::HashSet<_> = now.iter().collect();
    let anew = was.iter().any(|day| !named.contains(day));
    let mut seen: std::collections::HashSet<_> = if anew { Default::default() } else { was.iter().collect() };
    let mut out = String::with_capacity(doc.len().saturating_add(now.len().saturating_mul(48)));
    for (g, path) in groups.iter().zip(&paths) {
        if g.name == "END" && path.len() == 1 && self::value(g).eq_ignore_ascii_case("VEVENT") {
            for day in now.iter().filter(|day| seen.insert(day)) {
                let t = at.wall();
                let d = t.date.add_days(start.days_until(*day));
                let date = format!("{:04}{:02}{:02}", d.year, d.month, d.day);
                let time = format!("T{:02}{:02}{:02}", t.hour, t.minute, t.second);
                let text = match at {
                    When::Date(_) => date,
                    When::Local(_) => date + &time,
                    When::Utc(_) => date + &time + "Z",
                };
                crate::lines::fold(&mut out, &format!("EXDATE{head}{text}"));
            }
        }
        if anew && is_event(path) && g.name == "EXDATE" {
            continue;
        }
        for line in &g.lines {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    Some(out)
}

/// A day of a series changed on its own that its server doesn't have yet, for [`patch_series`]:
/// made of the series' own block, with its `changed` properties (and its times) taken from `fresh`
/// (a document [`crate::write_in`] made of the day), and named by `rid_line` (its
/// `RECURRENCE-ID` line, [`recurrence_id`]). Alarms that name a moment are put off by `later`
/// minutes, as the day's start is from the series'.
pub struct Added<'a> {
    pub fresh: &'a str,
    pub changed: Vec<&'static str>,
    pub later: i64,
    pub rid_line: String,
}

/// What becomes of one changed day of a series (a `VEVENT` with a `RECURRENCE-ID`) in
/// [`patch_series`].
pub enum Instance<'a> {
    /// Kept as it came.
    Keep,
    /// Gone (the series skips the day, or no longer has it).
    Drop,
    /// Its `changed` properties taken from `fresh`, as [`patch_event`] takes them.
    /// Alarms that name a moment are put off by `later` minutes, as the day's start is.
    Patch { fresh: &'a str, changed: Vec<&'static str>, later: i64 },
}

/// The groups of each top-level `VEVENT` of a document: where it begins and ends, and the value of
/// its `RECURRENCE-ID` (`None` for the series itself).
fn event_blocks(groups: &[Group<'_>], paths: &[Vec<String>]) -> Vec<(std::ops::Range<usize>, Option<String>)> {
    let mut out = Vec::new();
    let mut start = None;
    let mut rid = None;
    for (at, (g, p)) in groups.iter().zip(paths).enumerate() {
        if p.len() == 1 && g.name == "BEGIN" && value(g).eq_ignore_ascii_case("VEVENT") {
            (start, rid) = (Some(at), None);
        } else if is_event(p) && g.name == "RECURRENCE-ID" && rid.is_none() {
            rid = Some(rid_of(g));
        } else if p.len() == 1
            && g.name == "END"
            && value(g).eq_ignore_ascii_case("VEVENT")
            && let Some(from) = start.take()
        {
            out.push((from..at.saturating_add(1), rid.take()));
        }
    }
    out
}

/// The value a `RECURRENCE-ID` group names its day by, as the reader keys the day (`<uid>#<this>`):
/// after its parameters, read with their quotes (a zone named `"(UTC+01:00) Amsterdam"` holds a
/// colon), trimmed and cut as the reader cuts it. Empty when the line can't be read.
fn rid_of(g: &Group<'_>) -> String {
    crate::lines::ContentLine::parse(&unfolded(g))
        .map(|line| crate::lines::prefix(line.value.trim(), crate::read::MAX_KEYWORD).to_string())
        .unwrap_or_default()
}

/// A document of `groups`' calendar line, its zones and the groups of `block`, for
/// [`patch_event`] to change one event of several by.
fn alone(groups: &[Group<'_>], paths: &[Vec<String>], block: std::ops::Range<usize>) -> String {
    let mut out = String::from("BEGIN:VCALENDAR\r\n");
    let lines = |range: std::ops::Range<usize>| groups.get(range).into_iter().flatten().flat_map(|g| g.lines.iter().copied()).collect::<Vec<_>>();
    for (_, range) in zones(groups, paths) {
        for line in lines(range) {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    for line in lines(block) {
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str("END:VCALENDAR\r\n");
    out
}

/// A new series begun from one of the days of the series in `raw` on: the series' own block
/// (without its changed days), with the `changed` properties of `fresh` (a document
/// [`crate::write_in`] made of the new series; its `UID` is taken too), as [`patch_event`] takes
/// them. All else of the series (attachments, links, every other alarm, what this doesn't read)
/// the new one has as well. `None` when `raw` has no series.
pub fn series_from(raw: &str, fresh: &str, changed: &[&str], later: i64, offset_at: &dyn Fn(i64) -> i32) -> Option<String> {
    let groups = groups(raw)?;
    let paths = paths(&groups)?;
    let (block, _) = event_blocks(&groups, &paths).into_iter().find(|(_, rid)| rid.is_none())?;
    let more = ["UID", "RRULE", "EXDATE"].into_iter().filter(|name| !changed.contains(name));
    let changed: Vec<&str> = changed.iter().copied().chain(more).collect();
    patch_event(&alone(&groups, &paths, block), fresh, &changed, later, offset_at)
}

/// The `DTSTART` line of the event of `raw` that isn't one changed day (a series' own, or the one
/// event's), unfolded.
fn start_line(raw: &str) -> Option<String> {
    let groups = groups(raw)?;
    let paths = paths(&groups)?;
    let (block, _) = event_blocks(&groups, &paths).into_iter().find(|(_, rid)| rid.is_none())?;
    groups.get(block.clone())?.iter().zip(paths.get(block)?).find(|(g, p)| is_event(p) && g.name == "DTSTART").map(|(g, _)| unfolded(g))
}

/// Whether the event of `raw` (a series' own, or the one event) starts at a time by no zone's
/// clock (a "floating" time: RFC 5545 section 3.3.5): a document written to go into it is then to
/// name its times so too, or its skipped days name another moment than its occurrences.
pub fn floating(raw: &str) -> bool {
    start_line(raw).and_then(|line| crate::lines::ContentLine::parse(&line)).is_some_and(|line| {
        let value = line.value.trim();
        value.contains('T') && !value.ends_with(['Z', 'z']) && !line.params.iter().any(|p| p.name.eq_ignore_ascii_case("TZID"))
    })
}

/// [`alone`] of the series' `block` as one day of it: without the lines that make it a series (its
/// rule, and the days it adds or skips), for [`patch_event`] to make the day of it by. All else
/// of the series (attachments, links, every alarm, what this doesn't read) the day has as well.
fn day_of(groups: &[Group<'_>], paths: &[Vec<String>], block: std::ops::Range<usize>) -> String {
    const SERIES: [&str; 5] = ["RRULE", "RDATE", "EXDATE", "EXRULE", "RECURRENCE-ID"];
    let mut out = String::from("BEGIN:VCALENDAR\r\n");
    for (_, range) in zones(groups, paths) {
        for line in groups.get(range).into_iter().flatten().flat_map(|g| g.lines.iter()) {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    for at in block {
        let (Some(g), Some(path)) = (groups.get(at), paths.get(at)) else { continue };
        if is_event(path) && SERIES.contains(&g.name.as_str()) {
            continue;
        }
        for line in &g.lines {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    out.push_str("END:VCALENDAR\r\n");
    out
}

/// The lines of the one `VEVENT` of `doc`, and its zones whose `TZID` isn't in `have`.
fn taken_apart(doc: &str, have: &[String]) -> Option<(Vec<String>, Vec<(String, Vec<String>)>)> {
    let groups = groups(doc)?;
    let paths = paths(&groups)?;
    let (block, _) = event_blocks(&groups, &paths).into_iter().next()?;
    let lines = |range: std::ops::Range<usize>| -> Vec<String> {
        groups.get(range).into_iter().flatten().flat_map(|g| g.lines.iter().map(|l| (*l).to_string())).collect()
    };
    let zones =
        zones(&groups, &paths).into_iter().filter(|(tzid, _)| !tzid.is_empty() && !have.contains(tzid)).map(|(tzid, r)| (tzid, lines(r))).collect();
    Some((lines(block), zones))
}

/// The `RECURRENCE-ID` line for one occurrence of the series in `raw`, written as its `DTSTART`
/// is, so that the server knows which occurrence is meant: `named`, the occurrence's start as the
/// series' rule names it (by the clock of the zone `DTSTART` names, or for a floating time by the
/// clock here; its date for a series of whole days), or `utc` for a `DTSTART` in UTC. (The two
/// can name another date than the day here.) `None` when `raw` has no series with a start.
pub fn recurrence_id(raw: &str, named: mailcraft_time::DateTime, utc: mailcraft_time::DateTime) -> Option<String> {
    let start = start_line(raw)?;
    // (The parameters read with their quotes: a zone's name may hold a colon.)
    let line = crate::lines::ContentLine::parse(&start)?;
    let head = start.get(..start.len().checked_sub(line.value.len().checked_add(1)?)?)?;
    let params = head.get("DTSTART".len()..).unwrap_or_default();
    let value = line.value.trim();
    let date = |d: mailcraft_time::Date| format!("{:04}{:02}{:02}", d.year, d.month, d.day);
    let time = |t: mailcraft_time::DateTime| format!("{}T{:02}{:02}{:02}", date(t.date), t.hour, t.minute, t.second);
    let written = if !value.contains('T') {
        date(named.date)
    } else if value.ends_with(['Z', 'z']) {
        format!("{}Z", time(utc))
    } else {
        time(named)
    };
    Some(format!("RECURRENCE-ID{params}:{written}"))
}

/// `raw`, the server's document of a series with or without changed days of its own, with the
/// series itself changed as [`patch_event`] changes one event (its `changed` properties from
/// `master`), each changed day as `instance` says of its `RECURRENCE-ID` value, and the days of
/// `added` (a document of the day as [`crate::write_in`] made it, with the series' `UID`, and its
/// `RECURRENCE-ID` line) written in after the others. Every other line stays as it came, the zones
/// any of them names that `raw` lacks are added. `None` when `raw` is not a calendar with exactly
/// one series, or a part can't be written. `master`'s alarms that name a moment are put off by
/// `later` minutes, as [`patch_event`] puts them off; `offset_at` as there.
pub fn patch_series<'a>(
    raw: &str,
    master: (&str, &[&str], i64),
    instance: &dyn Fn(&str) -> Instance<'a>,
    added: &[Added<'_>],
    offset_at: &dyn Fn(i64) -> i32,
) -> Option<String> {
    let old = groups(raw)?;
    let old_paths = paths(&old)?;
    let blocks = event_blocks(&old, &old_paths);
    if blocks.iter().filter(|(_, rid)| rid.is_none()).count() != 1 || blocks.len() != events(&old) {
        return None;
    }
    let mut have: Vec<String> = zones(&old, &old_paths).into_iter().map(|(tzid, _)| tzid).collect();
    let mut missing: Vec<Vec<String>> = Vec::new();
    let mut take = |doc: &str, have: &mut Vec<String>| -> Option<Vec<String>> {
        let (lines, zones) = taken_apart(doc, have)?;
        for (tzid, lines) in zones {
            have.push(tzid);
            missing.push(lines);
        }
        Some(lines)
    };
    // What each block becomes: its lines, or none.
    let mut written: Vec<Option<Vec<String>>> = Vec::with_capacity(blocks.len());
    for (block, rid) in &blocks {
        let own = || -> Vec<String> { old.get(block.clone()).into_iter().flatten().flat_map(|g| g.lines.iter().map(|l| (*l).to_string())).collect() };
        let doc = |fresh: &str, changed: &[&str], later: i64| patch_event(&alone(&old, &old_paths, block.clone()), fresh, changed, later, offset_at);
        written.push(match rid {
            None => Some(take(&doc(master.0, master.1, master.2)?, &mut have)?),
            Some(rid) => match instance(rid) {
                Instance::Keep => Some(own()),
                Instance::Drop => None,
                Instance::Patch { fresh, changed, later } => Some(take(&doc(fresh, &changed, later)?, &mut have)?),
            },
        });
    }
    let mut more: Vec<Vec<String>> = Vec::new();
    let master_block = blocks.iter().find(|(_, rid)| rid.is_none()).map(|(b, _)| b.clone())?;
    for day in added {
        // (Made of the series as the server has it, with what differs on that day.)
        let mut changed = day.changed.clone();
        changed.extend(TIMES.iter().filter(|t| !day.changed.contains(t)));
        let made = patch_event(&day_of(&old, &old_paths, master_block.clone()), day.fresh, &changed, day.later, offset_at)?;
        let mut lines = take(&made, &mut have)?;
        if lines.len() < 2 {
            return None;
        }
        lines.retain(|l| !l.to_ascii_uppercase().starts_with("RECURRENCE-ID"));
        lines.insert(1, day.rid_line.clone());
        more.push(lines);
    }
    let mut out = String::with_capacity(raw.len().saturating_add(1024));
    let mut push = |line: &str| {
        out.push_str(line);
        out.push_str("\r\n");
    };
    let first = blocks.first().map(|(b, _)| b.start)?;
    let mut at = 0;
    while at < old.len() {
        if at == first {
            for line in missing.iter().flatten() {
                push(line);
            }
        }
        if let Some(n) = blocks.iter().position(|(b, _)| b.start == at) {
            for line in written.get(n).into_iter().flatten().flatten() {
                push(line);
            }
            at = blocks.get(n).map_or(at + 1, |(b, _)| b.end);
            continue;
        }
        let Some(g) = old.get(at) else { break };
        let ends = g.name == "END" && old_paths.get(at).is_some_and(Vec::is_empty);
        if ends {
            for line in more.iter().flatten() {
                push(line);
            }
        }
        for line in &g.lines {
            push(line);
        }
        at += 1;
    }
    Some(out)
}

#[cfg(test)]
#[path = "patch_tests.rs"]
mod tests;
