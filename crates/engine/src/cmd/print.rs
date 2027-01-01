// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Print and Save as PDF: what is asked to be printed, and what the print is called. The print
//! itself is [`crate::print`].

use mailcraft_model::Id;
use serde_json::{Value, json};

use super::{bad, deliver, with};
use crate::opening::export_name_or;
use crate::{CmdError, CmdResult, CommandSpec, Session, p};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("file.print", "Print", "File › Print", print).pure().key("Mod+P").params(
            r#"{"what"?: "messages" | "calendar" | "contacts" | "tasks" (default the module in view; with `id` or `ids` and no `what`, messages whatever is in view), "ids"?: [number] (messages, default the selected, at most 100; contacts or tasks, default what the list shows), "from"?, "to"?: "YYYY-MM-DD" (calendar, default the days in view), "style"?: "month" | "agenda" (calendar), "path"?: string, "paper"?: "a4" | "letter" (default the region's), "labels"?: {"from"?, "page"? (with {n} and {m}), …: the words of the print}} — laid out for printing, as a PDF written to `path` (without one, answered as base64 `data`), with {"pages", "messages"} (and `"truncated": true`, `"maxPages"` when the print stopped at the most pages with the rest left out). The window shows the Print dialog and prints on the printer the owner picks"#,
        ),
        CommandSpec::new("file.saveAsPdf", "Save as PDF", "File › Save As", save_as_pdf).pure().params(
            r#"{"what"?, "ids"?, "from"?, "to"?, "style"?, "path"?, "paper"?, "labels"? as file.print} — what the module in view prints, as .pdf"#,
        ),
    ]
}

/// What `file.print` and `file.saveAsPdf` are asked to print; the window's Print dialog reads its
/// params the same way. `id` or `ids` without `what` names messages, whatever module is in view.
pub fn print_request(s: &Session, v: &Value) -> Result<crate::print::Request, CmdError> {
    use crate::print::What;
    use crate::print_views::CalendarStyle;
    let named = v.get("id").is_some() || v.get("ids").is_some();
    let what = match p::str(v, "what") {
        None if named => What::Messages,
        None => What::of_view(s),
        Some("messages") => What::Messages,
        Some("contacts") => What::Contacts,
        Some("tasks") => What::Tasks,
        Some("calendar") => What::Calendar { from: None, to: None, style: None },
        Some(other) => return Err(bad(format!("unknown `what` {other:?}; expected messages, calendar, contacts or tasks"))),
    };
    let ids = match what {
        What::Messages => p::ids_strict(v)?.unwrap_or_default(),
        What::Contacts => item_ids(v, "contact")?,
        What::Tasks => item_ids(v, "task")?,
        What::Calendar { .. } if named => return Err(bad("the calendar is printed by its days (`from`, `to`), not by `id` or `ids`")),
        What::Calendar { .. } => Vec::new(),
    };
    let paper = match p::str(v, "paper") {
        None => None,
        Some(p) if p.eq_ignore_ascii_case("a4") => Some(mailcraft_print::Paper::A4),
        Some(p) if p.eq_ignore_ascii_case("letter") => Some(mailcraft_print::Paper::LETTER),
        Some(other) => return Err(bad(format!("unknown paper {other:?}; expected a4 or letter"))),
    };
    let what = match what {
        What::Calendar { .. } => {
            let style = match p::str(v, "style") {
                None => None,
                Some("month") => Some(CalendarStyle::Month),
                Some("agenda") => Some(CalendarStyle::Agenda),
                Some(other) => return Err(bad(format!("unknown `style` {other:?}; expected month or agenda"))),
            };
            What::Calendar { from: p::date(v, "from")?, to: p::date(v, "to")?, style }
        }
        other => other,
    };
    Ok(crate::print::Request { what, ids, labels: crate::print::Labels::from_params(v.get("labels")), paper, ..Default::default() })
}

/// The contacts or tasks (`kind`) `id` or `ids` names; none for what the list shows.
fn item_ids(v: &Value, kind: &str) -> Result<Vec<Id>, CmdError> {
    let wrong = || bad(format!("`ids` is a list of 1 to {} {kind} ids: whole numbers above 0", crate::print_views::MAX_ITEMS));
    let id = |x: &Value| x.as_u64().filter(|i| *i != 0);
    match (v.get("id"), v.get("ids")) {
        (None, None) => Ok(Vec::new()),
        (Some(_), Some(_)) => Err(bad(format!("name the {kind}s by `id` (one) or by `ids` (several), not both"))),
        (Some(x), None) => id(x).map(|i| vec![i]).ok_or_else(|| bad(format!("`id` is a {kind} id: a whole number above 0"))),
        (None, Some(x)) => {
            let list = x.as_array().filter(|a| !a.is_empty() && a.len() <= crate::print_views::MAX_ITEMS).ok_or_else(wrong)?;
            list.iter().map(|x| id(x).ok_or_else(wrong)).collect()
        }
    }
}

/// The name of a print as a file: its first message's subject, as `.pdf`.
pub fn pdf_name(s: &Session, ids: &[Id]) -> String {
    // (Never a collapsed group's row, which prints nothing, #929.)
    let first = ids.first().copied().or_else(|| s.selected_alone_now().first().copied());
    let subject = first.and_then(|id| s.mailbox.message(id)).map(|m| m.subject.clone()).unwrap_or_default();
    export_name_or(&subject, "pdf", "message")
}

/// The name of a print as a file: a message's subject, else what it prints, as `.pdf`.
pub fn print_name(s: &Session, request: &crate::print::Request) -> String {
    use crate::print::What;
    match request.what {
        What::Messages => pdf_name(s, &request.ids),
        What::Calendar { .. } => export_name_or(&request.labels.calendar, "pdf", "calendar"),
        What::Contacts => export_name_or(&request.labels.contacts, "pdf", "contacts"),
        What::Tasks => export_name_or(&request.labels.tasks, "pdf", "tasks"),
    }
}

fn print(s: &mut Session, v: &Value) -> CmdResult {
    let request = print_request(s, v)?;
    let (bytes, pages, messages, cut) = s.print_pdf(&request)?;
    let r = deliver(v, &print_name(s, &request), bytes)?;
    Ok(with_cut(with(with(r, "pages", json!(pages)), "messages", json!(messages)), cut))
}

fn save_as_pdf(s: &mut Session, v: &Value) -> CmdResult {
    let request = print_request(s, v)?;
    let (bytes, pages, _, cut) = s.print_pdf(&request)?;
    let r = deliver(v, &print_name(s, &request), bytes)?;
    Ok(with_cut(with(r, "pages", json!(pages)), cut))
}

/// `r` with `"truncated": true` and the most pages a print has, when the print stopped there with
/// something left out: never silently.
fn with_cut(r: Value, cut: bool) -> Value {
    if cut { with(with(r, "truncated", json!(true)), "maxPages", json!(mailcraft_print::MAX_PAGES)) } else { r }
}
