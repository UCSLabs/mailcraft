// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Writing in rich text: the selection in the message being written, typing, formatting and
//! undo inside the message (`mailcraft_model::rich`).
//!
//! These are pure commands: they change the message being written, never the mailbox, so they
//! are not on the mailbox's undo history. The message has its own (`compose.undo`). While a
//! signature is open in File › Signatures they work on it instead ([`Session::doc`]).
//! Positions count characters of the body's text, a paragraph break being one.

use mailcraft_mime_model::rich::{Img, ImgRef};
use mailcraft_model::rich::{Align, Font, Format, ListKind, MAX_SIZE, MIN_SIZE, Mark, Paragraph, Run, Style, safe_color};
use mailcraft_model::signature::Picture;
use mailcraft_model::{ModelError, RichBody, RichText};
use serde_json::{Value, json};
use std::sync::Arc;

use super::{bad, fail, needs_compose};
use crate::Doc;
use crate::session::{Copied, enum_code, parse_enum};
use crate::{BodyFormat, CmdError, CmdResult, CommandSpec, Compose, ComposeMode, Session, p};

const RANGE: &str = r#"{"from"?: number, "to"?: number} (default: the selection)"#;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("compose.select", "Select Text", "Message", select).pure().params(r#"{"from": number, "to"?: number} (to: the caret, default from)"#).when_writing(needs_doc),
        CommandSpec::new("compose.type", "Type", "Message", type_text)
            .pure()
            .params(r#"{"text": string, "autoList"?: bool, "autoLink"?: bool, "autoCapitalize"?: bool, "capitalLanguage"?: string} — over the selection, in the formatting at the caret; a line break starts a paragraph (of the same kind; a line break alone in an empty list item ends the list there). "autoList" (the keyboard's, with a space): when the paragraph so far is `* `, `- `, `1. ` or `1) ` in an HTML message and File › Options has Automatic bulleted and numbered lists on, it becomes a list item without the marker, an undo step of its own. "autoLink" (the keyboard's, with a space or line break): a web address just before it (http://, https:// or www.) becomes a link to itself in an HTML message, an undo step of its own. "autoCapitalize" (the keyboard's, with a space or line break): capitalize the first word of a sentence when this option is on, as its own undo step. "capitalLanguage" is its language tag, or the interface's language when omitted"#)
            .when_writing(needs_doc),
        CommandSpec::new("compose.replaceText", "Replace Text at Position", "Message", replace_text)
            .pure()
            .params(r#"{"from": number, "to": number, "expected": string, "text": string} — replace the expected text at [from, to) as one undo step, preserving the first character's style. Each string is on one line and at most 255 characters. The caret moves to the end of the replacement, and a stale range or different text leaves the body alone"#)
            .when_writing(needs_doc),
        CommandSpec::new("compose.setTableCell", "Edit Table Cell", "Message", set_table_cell)
            .pure()
            .params(r#"{"at": number, "row": number, "cell": number, "text": string, "more"?: bool} — make the text of one cell of the table standing at position `at` be `text` (`\n` starts a new line). `row` and `cell` count from 0, `cell` over the cells that row has. What is unchanged keeps its look. With `more`, joins the undo step of the last change of that cell"#)
            .when_writing(needs_doc),
        CommandSpec::new("compose.addTableRow", "Add Table Row", "Message", add_table_row)
            .pure()
            .params(r#"{"at": number} — put an empty row after the last one of the table standing at position `at`; one undo step"#)
            .when_writing(needs_doc),
        CommandSpec::new("compose.addTableColumn", "Add Table Column", "Message", add_table_column)
            .pure()
            .params(r#"{"at": number} — put an empty column after the last one of the table standing at position `at`; one undo step"#)
            .when_writing(needs_doc),
        CommandSpec::new("compose.delete", "Delete Text", "Message", delete)
            .pure()
            .params(r#"{"from"?: number, "to"?: number, "forward"?: bool} (default: the selection, else the character before the caret, or after it with forward)"#)
            .when_writing(needs_doc),
        CommandSpec::new("compose.undo", "Undo Typing", "Message", undo).pure().when_writing(undo_enabled),
        CommandSpec::new("compose.redo", "Redo Typing", "Message", redo).pure().when_writing(redo_enabled),
        CommandSpec::new("format.bold", "Bold", "Message › Basic Text", bold).pure().params(RANGE).when_writing(needs_html),
        CommandSpec::new("format.italic", "Italic", "Message › Basic Text", italic).pure().params(RANGE).when_writing(needs_html),
        CommandSpec::new("format.underline", "Underline", "Message › Basic Text", underline).pure().params(RANGE).when_writing(needs_html),
        CommandSpec::new("format.size", "Font Size", "Message › Basic Text", size)
            .pure()
            .params(r#"{"size": number (points, 8–36) | null (the message's own size), "from"?: number, "to"?: number}"#)
            .when_writing(needs_html),
        CommandSpec::new("format.color", "Font Color", "Message › Basic Text", color)
            .pure()
            .params(r##"{"value": "#rrggbb" | null (the message's own colour), "from"?: number, "to"?: number}"##)
            .when_writing(needs_html),
        CommandSpec::new("format.highlight", "Text Highlight Color", "Message › Basic Text", highlight)
            .pure()
            .params(r##"{"value": "#rrggbb" | null (no highlight), "from"?: number, "to"?: number}"##)
            .when_writing(needs_html),
        CommandSpec::new("insert.symbol", "Symbol", "Insert › Symbols", symbol)
            .pure()
            .params(r#"{"char": string (one character)} | {"code": number | "U+20AC"} — put in at the caret, over the selection; a control or format character, a private-use or non-character code point, or white space other than the no-break space is refused"#)
            .when_writing(needs_doc),
        CommandSpec::new("format.font", "Font", "Message › Basic Text", font)
            .pure()
            .params(r#"{"value": string (a font family, as it is named on this computer — the window offers what is installed; "ui.fonts" over the control port lists them; a family that isn't installed is drawn in the window's own font), or null (the message's own font), "from"?: number, "to"?: number}"#)
            .when_writing(needs_html),
        CommandSpec::new("format.bullets", "Bullets", "Message › Basic Text", bullets).pure().params(RANGE).when_writing(needs_html),
        CommandSpec::new("format.numbering", "Numbering", "Message › Basic Text", numbering).pure().params(RANGE).when_writing(needs_html),
        CommandSpec::new("format.align", "Align Text", "Message › Basic Text", align)
            .pure()
            .params(r#"{"value": "left"|"center"|"right", "from"?: number, "to"?: number} — every ordinary paragraph the range (default: the selection) touches; a list item stays left. Kept when sent (text-align) and on a paste, but not for a blank line; a plain-text message has none. Answers {"value"}: the alignment where the range starts. The Commands list doesn't offer it, having no way to say which"#)
            .when_writing(needs_html),
        CommandSpec::new("format.clear", "Clear All Formatting", "Message › Basic Text", clear).pure().params(RANGE).when_writing(needs_html),
        CommandSpec::new("compose.link", "Link", "Message › Include", link)
            .pure()
            .params(r#"{"url"?: string (any URI scheme but javascript, vbscript, data, file and cid, e.g. https, mailto, tel, ms-settings; none: remove the link), "from"?: number, "to"?: number}"#)
            .when_writing(needs_html),
        CommandSpec::new("format.indent", "Increase Indent", "Message › Basic Text", indent)
            .pure()
            .params(r#"{"from"?: number, "to"?: number} — the list items there a level deeper (eight levels)"#)
            .when_writing(needs_html),
        CommandSpec::new("format.outdent", "Decrease Indent", "Message › Basic Text", outdent)
            .pure()
            .params(r#"{"from"?: number, "to"?: number} — the list items there a level out; from the outermost level, out of the list"#)
            .when_writing(needs_html),
        CommandSpec::new("edit.copy", "Copy", "Message › Clipboard", copy)
            .pure()
            .params(r#"{"from"?: number, "to"?: number} — answers the selection as {"html", "text", "pictures"} for the clipboard (HTML only in an HTML message); a picture of the message's own, or of the open signature, is an <img> naming it by a cid: (never its bytes), and its description in brackets in the text; "pictures" counts the pictures its HTML names; changes nothing"#)
            .when_writing(needs_doc),
        CommandSpec::new("edit.cut", "Cut", "Message › Clipboard", cut)
            .pure()
            .params(r#"{"from"?: number, "to"?: number} — answers the selection as edit.copy does, and takes it out of the text (a picture taken out comes back with edit.paste, in the same message or signature)"#)
            .when_writing(needs_doc),
        CommandSpec::new("edit.paste", "Paste", "Message › Clipboard", paste)
            .pure()
            .params(r#"{"html"?: string, "text"?: string} — over the selection; supported HTML formatting includes bold, italic, underline, font, size, colours, links, lists and a paragraph's indent and alignment. The HTML composer keeps bounded tables as selectable objects. Tables flatten to text in plain-text messages and signatures. A plain-text message takes `text` when it comes to something; otherwise HTML is the text a copy of it gives: lists with their markers, links with their address, each picture named by cid: as its description. HTML that comes to no text gives way to `text`, and nothing to paste changes nothing. A cid: picture comes only when it is one edit.copy named of the message's own pictures (in a signature, the open signature's) that it holds now, the same bytes, as wide and described as it has it; one edit.copy named of another message being written (into the open signature, of the current one too) or of a stored signature, the same bytes, comes as a new picture of the message or the open signature, as wide and described as the HTML has it, as a picture written into the HTML does (below); a paste that would show one in the message's signature (which goes out with its own pictures only), or have the text show pictures more than 30 times (a signature's, 10), each time counted, is refused; any other picture is left out, which a signature's answer says in `note` when the reading pane shows it (and then `text` doesn't come in its place). A picture written into the HTML as a data: address (a copy in the reading pane writes them so) is kept as a new picture of the message or the open signature, within its caps: one the message or signature can't hold is left out (it is a copy), while a paste that would have the text show pictures more often than it may is refused, as above; such HTML resolves no cid: of its own. Web and email addresses in pasted text, or in unlinked pasted HTML, become links in HTML messages and signatures"#)
            .when_writing(needs_doc),
        CommandSpec::new("compose.formatHtml", "HTML", "Format Text › Format", format_html).pure().when_writing(needs_compose),
        CommandSpec::new("compose.formatPlain", "Plain Text", "Format Text › Format", format_plain).pure().when_writing(needs_compose),
    ]
}

/// Enabled while a message is being written or a signature is open.
pub(super) fn needs_doc(s: &Session) -> Option<&'static str> {
    if s.doc().is_none() { Some("no message is being written") } else { None }
}

/// Enabled only while a message in HTML is being written (or a signature is open).
pub(super) fn needs_html(s: &Session) -> Option<&'static str> {
    match s.doc() {
        None => Some("no message is being written"),
        Some((_, true)) => Some("the message is plain text; switch it to HTML first"),
        Some(_) => None,
    }
}

fn compose_mut(s: &mut Session) -> Result<&mut Compose, CmdError> {
    s.compose.as_mut().ok_or_else(|| fail("no message is being written"))
}

fn doc_mut(s: &mut Session) -> Result<Doc<'_>, CmdError> {
    s.doc_mut().ok_or_else(|| fail("no message is being written"))
}

fn model(e: ModelError) -> CmdError {
    fail(e.to_string())
}

/// A position from the params.
pub(super) fn position(v: &Value, key: &str) -> Result<Option<usize>, CmdError> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => p::u64(v, key).and_then(|n| usize::try_from(n).ok()).map(Some).ok_or_else(|| bad(format!("`{key}` is a position (a number)"))),
    }
}

/// Where the spelling check stops, in characters of the message being written (or the signature
/// open). A signature block is inside that text. In a reply or forward, or a draft continuing
/// one, a plain-text quoted original is not, and neither is anything written below it. A new
/// message is checked in full, even when the owner pastes the opening line. An HTML original is
/// kept beside the body and is not in this length. Find and Replace search the whole body; a
/// `spans` replacement still refuses a place past here. The formats and a selection are not
/// limited by it.
pub(crate) fn spelling_stop(s: &Session) -> usize {
    let Some((body, _)) = s.doc() else { return 0 };
    let len = body.text().len();
    if s.signature_edit.is_some() || !spelling_cuts_at_plain_quote(s) {
        return len;
    }
    match super::compose::plain_quote_start(&body.plain()) {
        Some(at) => at.min(len),
        None => len,
    }
}

/// A reply or forward MailCraft wrote, so the plain-text opening line in the body is its quoted
/// original. A new message is not one. An HTML original is not in the body.
fn spelling_cuts_at_plain_quote(s: &Session) -> bool {
    let Some(c) = &s.compose else { return false };
    if c.quote.is_some() {
        return false;
    }
    match c.mode {
        ComposeMode::Reply | ComposeMode::ReplyAll | ComposeMode::Forward => true,
        ComposeMode::Draft => draft_continues_reply_or_forward(s, c),
        ComposeMode::New => false,
    }
}

/// A draft reopened from one MailCraft saved of a reply or forward. Reopening drops `source`.
/// A reply still carries `In-Reply-To`; a forward does not, and the saved draft records what it
/// answers or forwards.
fn draft_continues_reply_or_forward(s: &Session, c: &Compose) -> bool {
    c.source.is_some() || !c.in_reply_to.is_empty() || c.draft.is_some_and(|id| s.mailbox.message(id).is_some_and(|m| m.answers.is_some()))
}

/// Select what `from` and `to` name, when the params name something.
fn select_range(body: &mut RichBody, v: &Value) -> Result<(), CmdError> {
    let (from, to) = (position(v, "from")?, position(v, "to")?);
    if from.is_none() && to.is_none() {
        return Ok(());
    }
    let sel = body.selection();
    let from = from.unwrap_or(sel.start());
    let to = to.unwrap_or(from);
    let len = body.text().len();
    if from > len || to > len {
        return Err(model(ModelError::Invalid(format!("the text has {len} characters"))));
    }
    body.select(from, to).map_err(model)
}

/// Run an edit of the text; the message (or signature) is changed when its text is. An edit that
/// makes the open signature longer than a signature may be is refused, so that it can always be
/// saved (`Session::run` puts it back as it was).
pub(super) fn edit<T>(s: &mut Session, v: &Value, f: impl FnOnce(&mut RichBody) -> Result<T, ModelError>) -> Result<T, CmdError> {
    let signature = s.signature_edit.is_some();
    let (out, changed) = {
        let d = doc_mut(s)?;
        select_range(d.body, v)?;
        let before = d.body.text().clone();
        let out = f(d.body).map_err(model)?;
        let after = d.body.text();
        if signature {
            fits_a_signature(before.len(), after.len())?;
        }
        let changed = *after != before;
        if changed {
            *d.dirty = true;
        }
        (out, changed)
    };
    // A new step of the message clears Redo of a Subject replacement undone just before it.
    if changed
        && s.signature_edit.is_none()
        && let Some(c) = s.compose.as_mut()
    {
        c.note_body_edit();
    }
    Ok(out)
}

/// Refused when an edit of the open signature makes its text, `before` characters long, `after`
/// long, past what a signature may hold, so that it can always be saved; an edit that leaves it no
/// longer is never refused.
pub(super) fn fits_a_signature(before: usize, after: usize) -> Result<(), CmdError> {
    let most = mailcraft_model::signature::MAX_TEXT;
    if after > most && after > before {
        return Err(failed!("a signature holds at most {n} characters", n = most));
    }
    Ok(())
}

/// What the answer of an edit says: the selection now.
pub(super) fn state(s: &Session) -> Value {
    match s.doc() {
        Some((body, _)) => {
            let sel = body.selection();
            json!({"from": sel.anchor, "to": sel.head, "length": body.text().len()})
        }
        None => json!({}),
    }
}

fn select(s: &mut Session, v: &Value) -> CmdResult {
    let from = position(v, "from")?.ok_or_else(|| bad("`from` (number) is required"))?;
    let to = position(v, "to")?.unwrap_or(from);
    doc_mut(s)?.body.select(from, to).map_err(model)?;
    Ok(state(s))
}

fn type_text(s: &mut Session, v: &Value) -> CmdResult {
    let text = p::req_str(v, "text")?.to_string();
    let before = s.doc().map(|(b, _)| b.selection().start());
    if s.prefs.auto_capitalize && s.signature_edit.is_none() && p::bool(v, "autoCapitalize").unwrap_or(false) {
        let language = p::str(v, "capitalLanguage").filter(|tag| !tag.is_empty() && tag.len() <= 63).unwrap_or_else(|| s.interface_language.code());
        edit(s, &json!({}), |b| b.type_with_auto_capitalization(&text, language))?;
    } else {
        edit(s, &json!({}), |b| b.type_text(&text))?;
    }
    // Lists as you type (#973): only after a space, in HTML, when the owner leaves them on.
    if text == " " && p::bool(v, "autoList").unwrap_or(false) && s.prefs.auto_lists && matches!(s.doc(), Some((_, false))) {
        edit(s, &json!({}), |b| b.auto_list())?;
    }
    // Links as you type: a web address becomes a link when a space or a line end follows it, in HTML.
    let ends_word = matches!(text.as_str(), " " | "\n" | "\r" | "\r\n" | "\u{2028}");
    // (Enter in an empty list item only ends the list: nothing was typed after a word then.)
    let typed = before.is_some_and(|at| s.doc().is_some_and(|(b, _)| b.selection().head == at + 1));
    if ends_word && typed && p::bool(v, "autoLink").unwrap_or(false) && matches!(s.doc(), Some((_, false))) {
        edit(s, &json!({}), |b| b.auto_link())?;
    }
    Ok(state(s))
}

fn replace_text(s: &mut Session, v: &Value) -> CmdResult {
    let from = position(v, "from")?.ok_or_else(|| bad("`from` (number) is required"))?;
    let to = position(v, "to")?.ok_or_else(|| bad("`to` (number) is required"))?;
    let expected = p::req_str(v, "expected")?;
    let text = p::req_str(v, "text")?;
    edit(s, &json!({}), |body| body.replace_exact((from, to), expected, text))?;
    Ok(state(s))
}

fn set_table_cell(s: &mut Session, v: &Value) -> CmdResult {
    let at = position(v, "at")?.ok_or_else(|| bad("`at` (number) is required"))?;
    let row = position(v, "row")?.ok_or_else(|| bad("`row` (number) is required"))?;
    let cell = position(v, "cell")?.ok_or_else(|| bad("`cell` (number) is required"))?;
    let text = p::req_str(v, "text")?;
    let more = p::bool(v, "more").unwrap_or(false);
    edit(s, &json!({}), |body| body.set_table_cell(at, row, cell, text, more))?;
    Ok(state(s))
}

fn add_table_row(s: &mut Session, v: &Value) -> CmdResult {
    grow_table(s, v, false)
}

fn add_table_column(s: &mut Session, v: &Value) -> CmdResult {
    grow_table(s, v, true)
}

fn grow_table(s: &mut Session, v: &Value, column: bool) -> CmdResult {
    let at = position(v, "at")?.ok_or_else(|| bad("`at` (number) is required"))?;
    edit(s, &json!({}), |body| body.grow_table(at, column))?;
    Ok(state(s))
}

fn delete(s: &mut Session, v: &Value) -> CmdResult {
    let forward = p::bool(v, "forward").unwrap_or(false);
    let named = position(v, "from")?.is_some() || position(v, "to")?.is_some();
    edit(s, v, |b| {
        let sel = b.selection();
        if named || !sel.is_empty() {
            b.delete(sel.start(), sel.end())
        } else if forward {
            b.delete_forward()
        } else {
            b.backspace()
        }
    })?;
    Ok(state(s))
}

fn undo_enabled(s: &Session) -> Option<&'static str> {
    if s.signature_edit.is_some() {
        return match s.doc() {
            None => Some("no message is being written"),
            Some((body, _)) if !body.can_undo() => Some("nothing to undo in the message"),
            Some(_) => None,
        };
    }
    if s.compose.is_none() {
        return Some("no message is being written");
    }
    if super::compose::writing_can_undo(s) { None } else { Some("nothing to undo in the message") }
}

fn redo_enabled(s: &Session) -> Option<&'static str> {
    if s.signature_edit.is_some() {
        return match s.doc() {
            None => Some("no message is being written"),
            Some((body, _)) if !body.can_redo() => Some("nothing to redo in the message"),
            Some(_) => None,
        };
    }
    if s.compose.is_none() {
        return Some("no message is being written");
    }
    if super::compose::writing_can_redo(s) { None } else { Some("nothing to redo in the message") }
}

fn undo(s: &mut Session, _: &Value) -> CmdResult {
    // A signature open in File › Signatures has its own text, and its own undo.
    // The open message interleaves body steps with Subject replacements (`undo_writing`);
    // a body step still puts a picture's width back.
    if s.signature_edit.is_some() {
        if !step_signature(s, false)? {
            return Err(fail("nothing to undo in the message"));
        }
        return Ok(state(s));
    }
    super::compose::undo_writing(s)
}

fn redo(s: &mut Session, _: &Value) -> CmdResult {
    if s.signature_edit.is_some() {
        if !step_signature(s, true)? {
            return Err(fail("nothing to redo in the message"));
        }
        return Ok(state(s));
    }
    super::compose::redo_writing(s)
}

/// One step back (or forward, `redo`) in a signature open in File › Signatures.
fn step_signature(s: &mut Session, redo: bool) -> Result<bool, CmdError> {
    let d = doc_mut(s)?;
    let done = if redo { d.body.redo() } else { d.body.undo() };
    *d.dirty |= done;
    Ok(done)
}

/// One step of the message being written. A step can put a picture's width back
/// (`compose.picture.set`), or the original Edit Original or Remove Original took out
/// (`quote_edit.rs`). Whether there was one.
pub(super) fn step_compose_body(c: &mut Compose, redo: bool) -> bool {
    let Compose { body, pictures, quote, quote_away, attachments, .. } = c;
    let swap = |mark: Mark| {
        if mark.picture == super::quote_edit::QUOTE_STEP {
            super::quote_edit::swap_quote(quote, quote_away, attachments);
            mark
        } else {
            super::picture::swap_width(pictures, mark)
        }
    };
    let done = if redo { body.redo_with(swap) } else { body.undo_with(swap) };
    c.dirty |= done;
    done
}

fn bold(s: &mut Session, v: &Value) -> CmdResult {
    let on = edit(s, v, |b| b.toggle_bold())?;
    Ok(json!({"bold": on}))
}

fn italic(s: &mut Session, v: &Value) -> CmdResult {
    let on = edit(s, v, |b| b.toggle_italic())?;
    Ok(json!({"italic": on}))
}

fn underline(s: &mut Session, v: &Value) -> CmdResult {
    let on = edit(s, v, |b| b.toggle_underline())?;
    Ok(json!({"underline": on}))
}

fn color(s: &mut Session, v: &Value) -> CmdResult {
    let value = match v.get("value") {
        Some(Value::Null) => None,
        Some(_) => Some(p::str(v, "value").and_then(safe_color).ok_or_else(|| bad("`value` is a colour written #rrggbb, or null"))?),
        None => return Err(bad("`value` (#rrggbb, or null) is required")),
    };
    edit(s, v, |b| b.format(Format::Color(value.clone())))?;
    Ok(json!({"value": value}))
}

fn highlight(s: &mut Session, v: &Value) -> CmdResult {
    let value = match v.get("value") {
        Some(Value::Null) => None,
        Some(_) => Some(p::str(v, "value").and_then(safe_color).ok_or_else(|| bad("`value` is a colour written #rrggbb, or null"))?),
        None => return Err(bad("`value` (#rrggbb, or null) is required")),
    };
    edit(s, v, |b| b.format(Format::Highlight(value.clone())))?;
    Ok(json!({"value": value}))
}

/// Symbols Insert › Symbol offers: common marks the fonts the window draws in all have.
pub const SYMBOLS: [char; 36] = [
    '©', '®', '™', '€', '£', '¥', '¢', '§', '¶', '°', '±', '×', '÷', '≠', '≤', '≥', '≈', '∞', 'µ', '½', '¼', '¾', '…', '–', '—', '•', '·', '←', '→',
    '↑', '↓', '«', '»', '¿', '¡', '\u{a0}',
];

/// Whether `c` may be put in as a symbol: something that shows (or the no-break space), not a
/// control or format character, a private-use code point, a non-character or the character a
/// picture stands as.
pub fn symbol_ok(c: char) -> bool {
    let n = u32::from(c);
    let private = (0xe000..=0xf8ff).contains(&n) || n >= 0xf_0000;
    let nonchar = (0xfdd0..=0xfdef).contains(&n) || n & 0xfffe == 0xfffe;
    !(c.is_control()
        || mailcraft_names::is_format(c)
        || private
        || nonchar
        || c == mailcraft_model::rich::OBJECT
        || (c.is_whitespace() && c != '\u{a0}'))
}

/// The symbol the params name.
fn symbol_of(v: &Value) -> Result<char, CmdError> {
    let bad_code = || bad("`code` is a Unicode code point, a number or written U+20AC");
    let c = match (v.get("char"), v.get("code")) {
        (Some(Value::String(t)), None) => {
            let mut chars = t.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => c,
                _ => return Err(bad("`char` is one character")),
            }
        }
        (None, Some(Value::Number(_))) => p::u64(v, "code").and_then(|n| u32::try_from(n).ok()).and_then(char::from_u32).ok_or_else(bad_code)?,
        (None, Some(Value::String(t))) => {
            let hex = t.trim();
            let hex = hex.strip_prefix("U+").or_else(|| hex.strip_prefix("u+")).unwrap_or(hex);
            if hex.is_empty() || hex.len() > 6 {
                return Err(bad_code());
            }
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32).ok_or_else(bad_code)?
        }
        _ => return Err(bad("`char` (one character) or `code` (a code point) is required")),
    };
    if !symbol_ok(c) {
        return Err(bad("that character can't be put in: it is a control or format character, white space, or shows nothing"));
    }
    Ok(c)
}

fn symbol(s: &mut Session, v: &Value) -> CmdResult {
    let c = symbol_of(v)?;
    edit(s, &json!({}), |b| b.type_text(&c.to_string()))?;
    let mut out = state(s);
    if let Some(o) = out.as_object_mut() {
        o.insert("char".into(), json!(c.to_string()));
        o.insert("code".into(), json!(format!("U+{:04X}", u32::from(c))));
    }
    Ok(out)
}

fn font(s: &mut Session, v: &Value) -> CmdResult {
    let value = match v.get("value") {
        Some(Value::Null) => None,
        // Any family the owner has installed, named by its own name: the window lists what this
        // computer has (`FontIndex`), and this only checks the shape of the name — the engine
        // never looks at the fonts folders, and a font that isn't installed here is drawn in the
        // window's own and named to the recipient all the same.
        Some(_) => Some(p::str(v, "value").and_then(Font::parse).ok_or_else(|| bad("`value` is a font family, or null"))?),
        None => return Err(bad("`value` (a font, or null) is required")),
    };
    edit(s, v, |b| b.format(Format::Font(value.clone())))?;
    Ok(json!({"value": value.as_ref().map(|f| f.label().to_string())}))
}

fn size(s: &mut Session, v: &Value) -> CmdResult {
    let size = match v.get("size") {
        Some(Value::Null) => None,
        Some(_) => {
            let n = p::u64(v, "size").filter(|n| (u64::from(MIN_SIZE)..=u64::from(MAX_SIZE)).contains(n));
            Some(
                n.and_then(|n| u8::try_from(n).ok())
                    .ok_or_else(|| bad(format!("`size` is a number of points, {MIN_SIZE} to {MAX_SIZE}, or null")))?,
            )
        }
        None => return Err(bad("`size` (points, or null) is required")),
    };
    edit(s, v, |b| b.format(Format::Size(size)))?;
    Ok(json!({"size": size}))
}

fn list(s: &mut Session, v: &Value, kind: ListKind) -> CmdResult {
    let now = edit(s, v, |b| b.toggle_list(kind))?;
    Ok(json!({"list": now}))
}

fn bullets(s: &mut Session, v: &Value) -> CmdResult {
    list(s, v, ListKind::Bullet)
}

fn numbering(s: &mut Session, v: &Value) -> CmdResult {
    list(s, v, ListKind::Numbered)
}

fn align(s: &mut Session, v: &Value) -> CmdResult {
    let align = p::str(v, "value").and_then(parse_enum::<Align>).ok_or_else(|| bad("`value` is left, center or right"))?;
    edit(s, v, |b| b.set_align(align))?;
    Ok(json!({"value": s.doc().map(|(b, _)| enum_code(&b.text().align_at(b.selection().start())))}))
}

fn clear(s: &mut Session, v: &Value) -> CmdResult {
    edit(s, v, |b| b.clear_formatting())?;
    Ok(state(s))
}

fn link(s: &mut Session, v: &Value) -> CmdResult {
    let url = match v.get("url") {
        None | Some(Value::Null) => None,
        Some(Value::String(u)) => Some(u.clone()),
        Some(_) => return Err(bad("`url` is a string")),
    };
    edit(s, v, |b| b.set_link(url.as_deref()))?;
    Ok(state(s))
}

fn indent(s: &mut Session, v: &Value) -> CmdResult {
    edit(s, v, |b| b.indent(1))?;
    Ok(json!({"level": s.doc().map_or(0, |(b, _)| b.text().level_at(b.selection().start()))}))
}

fn outdent(s: &mut Session, v: &Value) -> CmdResult {
    edit(s, v, |b| b.indent(-1))?;
    let d = s.doc();
    Ok(json!({
        "level": d.map_or(0, |(b, _)| b.text().level_at(b.selection().start())),
        "list": d.map(|(b, _)| b.text().list_at(b.selection().start())),
    }))
}

/// The selection (after the params' range, when they name one) as the clipboard takes it: HTML
/// of the set, written as the message's own HTML part is, and its plain text. A picture of the
/// text's holder ([`held`]) is an `<img>` naming it ([`picture_cid`]), never its bytes, and its
/// description in brackets in the text, so that a picture alone is never an empty text.
///
/// With it, the pictures it names, for [`Session::copied`]: a paste into another message or
/// signature takes their bytes from there.
fn clipboard(s: &mut Session, v: &Value) -> Result<(Value, Copied), CmdError> {
    select_range(doc_mut(s)?.body, v)?;
    let (body, plain) = s.doc().ok_or_else(|| fail("no message is being written"))?;
    let sel = body.selection();
    if sel.is_empty() {
        return Err(fail("nothing is selected in the message"));
    }
    let part = own(s, &body.text().slice(sel.start(), sel.end()).map_err(model)?);
    let (prefix, pictures, _) = held(s);
    // Each picture shown named once, however often it is shown: a name hashes every byte.
    let shown: std::collections::HashSet<u32> = part.pictures().into_iter().collect();
    let mut copied = Copied { from: place(s), pictures: Vec::new() };
    if !plain {
        copied.pictures = pictures.iter().filter(|p| shown.contains(&p.id)).map(|p| (picture_cid(prefix, p), p.clone())).collect();
    }
    let img = |id: u32| copied.pictures.iter().find(|(_, p)| p.id == id).map(|(cid, p)| Img::of(p, cid.clone()));
    let html = (!plain).then(|| mailcraft_mime_model::rich::to_html_with(&part, &img));
    Ok((json!({"text": plain_text(s, &part), "html": html, "pictures": copied.pictures.len()}), copied))
}

/// `part` of the text being edited as plain text, as a copy of it has it: a picture of the
/// text's holder ([`held`]) its description in brackets. Also what goes to the primary selection.
pub fn plain_text(s: &Session, part: &RichText) -> String {
    let (_, pictures, _) = held(s);
    own(s, part).to_plain_with(|id| pictures.iter().find(|p| p.id == id).map(|p| super::compose::said(&p.alt)))
}

/// `part` of the text being edited with only its holder's pictures ([`held`]) named by their
/// ids: in a message, a picture of the signature put in it (whose id may be one of the message's
/// own) names none, so that it is copied, described and counted as nothing, as ever.
fn own(s: &Session, part: &RichText) -> RichText {
    if s.signature_edit.is_some() || !part.paragraphs().iter().any(|p| p.signature) {
        return part.clone();
    }
    // (No picture of a message has an id below the first.)
    let none = mailcraft_model::pictures::FIRST_ID.saturating_sub(1);
    let paragraphs = part.paragraphs().iter().cloned().map(|mut p| {
        if p.signature {
            p.runs.iter_mut().filter(|r| r.picture.is_some()).for_each(|r| r.picture = Some(none));
        }
        p
    });
    RichText::from_paragraphs(paragraphs.collect())
}

/// The ids of the message's own pictures its text `t` shows: never those of the signature put in
/// it, whose ids are the signature's and may be those of other pictures of the message.
pub(super) fn message_shows(t: &RichText) -> std::collections::HashSet<u32> {
    t.paragraphs().iter().filter(|p| !p.signature).flat_map(|p| p.runs.iter().filter_map(|r| r.picture)).collect()
}

/// Whose pictures the text being edited shows, as a copy names them: the open signature's
/// (`sig-`), else the message's own (`pic-`; never its signature's, which go out only in their
/// signature); and the most times its text may show them.
fn held(s: &Session) -> (&'static str, &[Picture], usize) {
    match (&s.signature_edit, &s.compose) {
        (Some(e), _) => ("sig-", e.signature.pictures(), mailcraft_model::signature::MAX_PICTURES),
        (None, Some(c)) => ("pic-", &c.pictures, mailcraft_model::pictures::MAX_PICTURES),
        (None, None) => ("pic-", &[], 0),
    }
}

/// The text being edited, as a copy made in it is known by ([`Copied::from`]): the message being
/// written, or the open signature by its name.
pub(super) fn place(s: &Session) -> String {
    match (&s.signature_edit, &s.compose) {
        (Some(e), _) => format!("sig-{}", e.signature.name),
        (None, Some(c)) => format!("pic-{}", c.id),
        (None, None) => String::new(),
    }
}

/// How many more times a paste or a new picture may show the pictures of the text's holder
/// ([`held`]): as many as it may hold, each time it shows one counted, less those it shows outside
/// the selection it takes the place of; `None` in the signature put in a message, which goes out
/// with its own pictures only ([`not_in_signature`]).
pub(super) fn room(s: &Session) -> Option<usize> {
    let (prefix, pictures, most) = held(s);
    let (body, _) = s.doc()?;
    let (text, sel) = (body.text(), body.selection());
    let in_signature = text.signature_start().zip(text.signature()).is_some_and(|(at, sig)| (at..=at + sig.len()).contains(&sel.start()));
    if prefix == "pic-" && in_signature {
        return None;
    }
    let shown = |t: &RichText| own(s, t).pictures().iter().filter(|id| pictures.iter().any(|p| p.id == **id)).count();
    let selected = text.slice(sel.start(), sel.end()).map_or(0, |t| shown(&t));
    Some(most.saturating_sub(shown(text).saturating_sub(selected)))
}

/// Why a picture of the message does not go in the signature put in it.
pub(super) fn not_in_signature() -> CmdError {
    fail("the signature in the message goes out with its own pictures only: put the picture outside it")
}

/// Why no more pictures go in the text of its holder ([`held`]).
pub(super) fn too_many(s: &Session) -> CmdError {
    match s.signature_edit {
        Some(_) => failed!("a signature holds at most {n} pictures", n = mailcraft_model::signature::MAX_PICTURES),
        None => failed!("a message holds at most {n} pictures", n = mailcraft_model::pictures::MAX_PICTURES),
    }
}

/// The Content-ID a copy names a picture by: its holder, its id and its bytes' [`fingerprint`].
fn picture_cid(prefix: &str, p: &Picture) -> String {
    format!("{prefix}{}.{}@mailcraft.invalid", p.id, fingerprint(&p.data))
}

/// What a copy names a picture by beside its id: 16 hex digits of the FNV-1a hash of its bytes, so
/// that a picture of the same id in another message or signature is never taken for it.
pub(super) fn fingerprint(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash = (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn copy(s: &mut Session, v: &Value) -> CmdResult {
    let (out, copied) = clipboard(s, v)?;
    s.copied = copied;
    Ok(out)
}

fn cut(s: &mut Session, v: &Value) -> CmdResult {
    let (out, copied) = clipboard(s, v)?;
    edit(s, &json!({}), |b| {
        let sel = b.selection();
        b.delete(sel.start(), sel.end())
    })?;
    // (Only once it is cut: one refused leaves the copy before it to be pasted.)
    s.copied = copied;
    Ok(out)
}

/// Most HTML or text one paste takes, in bytes.
pub(crate) const MAX_PASTE: usize = 4 << 20;

/// Web and mail addresses in pasted rich text become links, keeping each run's formatting.
///
/// A run that is already a link, a picture, or a table is left as it is, and an address never
/// reaches across one. The unlinked text between them is read as one with
/// [`mailcraft_html::autolink`], so an address whose formatting changes part way is one link, and
/// each run it covers keeps its own formatting. [`RichText::from_paragraphs`] then cleans styles
/// and keeps the document within its caps.
fn autolink_rich(text: RichText) -> RichText {
    let linkable = |run: &Run| run.picture.is_none() && run.table.is_none() && run.style.link.is_none();
    let mut paragraphs = Vec::new();
    for p in text.paragraphs() {
        let mut runs = Vec::new();
        for stretch in p.runs.chunk_by(|a, b| linkable(a) == linkable(b)) {
            if stretch.first().is_some_and(linkable) {
                autolink_runs(stretch, &mut runs);
            } else {
                runs.extend_from_slice(stretch);
            }
        }
        paragraphs.push(Paragraph { runs, list: p.list, level: p.level, align: p.align, signature: p.signature });
    }
    RichText::from_paragraphs(paragraphs)
}

/// `runs`, unlinked text side by side, onto `out` with the addresses their joined text spells
/// made into links: a run an address starts, ends or falls in is cut where the address does.
fn autolink_runs(runs: &[Run], out: &mut Vec<Run>) {
    let text: String = runs.iter().map(|run| run.text.as_str()).collect();
    let mut links = Vec::new();
    let mut at = 0;
    for span in mailcraft_html::autolink(&text) {
        let end = at + span.text.len();
        if let Some(url) = span.link {
            links.push((at, end, url.to_string()));
        }
        at = end;
    }
    let mut piece = |run: &Run, from: usize, to: usize, link: Option<&String>| {
        if let Some(words) = text.get(from..to).filter(|words| !words.is_empty()) {
            out.push(Run::new(words, Style { link: link.cloned(), ..run.style.clone() }));
        }
    };
    let (mut start, mut next) = (0, 0);
    for run in runs {
        let end = start + run.text.len();
        let mut cut = start;
        for (from, to, url) in links.get(next..).unwrap_or(&[]).iter().take_while(|(from, ..)| *from < end) {
            let (from, to) = ((*from).max(cut), (*to).min(end));
            piece(run, cut, from, None);
            piece(run, from, to, Some(url));
            cut = to;
        }
        piece(run, cut, end, None);
        while links.get(next).is_some_and(|(_, to, _)| *to <= end) {
            next += 1;
        }
        start = end;
    }
}

fn paste(s: &mut Session, v: &Value) -> CmdResult {
    let plain = s.doc().is_some_and(|(_, plain)| plain);
    let (html, text) = (p::str(v, "html"), p::str(v, "text"));
    if html.is_none() && text.is_none() {
        return Err(bad("`html` or `text` (string) is required"));
    }
    let too_much = || fail("that is too much to paste into one message");
    // Into a plain-text message, the text when it comes to something: the HTML's text can differ
    // from it (a link's words, where the text is its address).
    let own = match text {
        Some(text) if plain && text.len() > MAX_PASTE => return Err(too_much()),
        Some(text) if plain => Some(RichText::from_plain(text)).filter(|rich| !rich.is_empty()),
        _ => None,
    };
    // Otherwise the HTML when there is some, reduced to the set; when it comes to nothing at all
    // (a picture not taken, alone), the text beside it, weighed only then; and nothing at all
    // changes nothing, the selection included. Lines left blank on purpose are something. (What
    // is looked at is what would be pasted, once cleaned of what a text never keeps.)
    // Each picture is asked about where the reading pane shows it, and only there: one written
    // into the HTML as a `data:` address (as a copy in the reading pane writes them, #2275) by the
    // bytes the pane decoded, kept once as a new picture of the message or the open signature,
    // within its caps (`pasted_pictures`); one named by `cid:` only when it is one the text's
    // holder holds now, by the name a copy gives it (bytes and all), and then as the holder has
    // it, whatever width or description the HTML gives it. Either way while there is room
    // ([`room`]): a paste that would show more than that, or show one in the message's signature,
    // is refused (and keeps nothing), so that nothing it names is lost unsaid. A plain-text
    // message with no text beside the HTML takes the text a copy of it gives: lists with their
    // markers, links with their address, and each attached picture the reading pane shows as its
    // description, the holder's as it has it.
    let mut left_out = 0usize;
    // Whether what was left out is said instead of pasted ([`held`]'s pictures named, below).
    let mut say_instead = false;
    let from_html = match html {
        _ if own.is_some() => None,
        Some(html) if html.len() > MAX_PASTE => return Err(too_much()),
        Some(html) => {
            // The HTML composer keeps a table's cells as a table; a plain-text message and a
            // signature have them as text.
            let tables = !plain && s.signature_edit.is_none();
            // What each `cid:` a copy made here gives stands for: a picture the holder has now, or
            // one of the last copy ([`Session::copied`]; from nowhere else, so that HTML from
            // outside that names a picture of another message brings nothing). One in both is the
            // holder's when it was copied here, or is the same in all but its place: the same
            // picture put in two messages may have one name in both, described otherwise, and is
            // then the one copied. Worked out once, and only when the HTML names a picture: a hash
            // goes over every byte.
            let (prefix, pictures, _) = held(s);
            let holder: Vec<Picture> = pictures.to_vec();
            let copied = s.copied.clone();
            let here = copied.from == place(s);
            let mut names: Option<Vec<(String, bool, Picture)>> = None;
            let mut named_by = |img: &ImgRef| {
                let names = names.get_or_insert_with(|| {
                    let mut names: Vec<(String, bool, Picture)> = holder.iter().map(|p| (picture_cid(prefix, p), true, p.clone())).collect();
                    for (cid, p) in &copied.pictures {
                        match names.iter_mut().find(|(held, ..)| held == cid) {
                            Some((_, _, h)) if here || (&h.alt, h.width, &h.name) == (&p.alt, p.width, &p.name) => {}
                            Some(entry) => *entry = (cid.clone(), false, p.clone()),
                            None => names.push((cid.clone(), false, p.clone())),
                        }
                    }
                    names
                });
                names
                    .iter()
                    .find(|(cid, ..)| img.data.is_none() && *cid == img.cid)
                    .map(|(_, mine, p)| (*mine, p.id, p.alt.clone(), Arc::clone(&p.data)))
            };
            // In a plain-text message, what each picture says, by the number it is given.
            let mut described: Vec<String> = Vec::new();
            // Pictures written into the HTML are kept where the paste goes (`pasted_pictures`).
            // A message's own pictures the paste names are kept for it first: a picture written
            // into it could otherwise make room by letting go of one cut from the text that the
            // paste names too. Looked for only when that can happen: the message holds a picture
            // its text no longer shows. The read asks about the same pictures whatever it is
            // answered.
            let mut named: std::collections::HashSet<u32> = std::collections::HashSet::new();
            let unshown = s.signature_edit.is_none()
                && s.compose.as_ref().is_some_and(|c| {
                    let shown = message_shows(c.body.text());
                    c.pictures.iter().any(|p| !shown.contains(&p.id))
                });
            if !plain && unshown {
                let _ = mailcraft_mime_model::rich::from_html_with_pictures_and_others(html, tables, &mut |img| {
                    if let Some((true, id, ..)) = named_by(img) {
                        named.insert(id);
                    }
                    None
                });
            }
            let mut keeper = if plain { None } else { Some(super::pasted_pictures::Keeper::of(s, named)?) };
            let mut claim = |img: &ImgRef| {
                if plain {
                    // One written into the HTML that a message never takes (an SVG the pane draws)
                    // is left out, as it is in HTML: its line goes on without a description.
                    if img.data.as_ref().is_some_and(|bytes| mailcraft_model::pictures::picture_mime(bytes).is_none()) {
                        left_out += 1;
                        return None;
                    }
                    let n = u32::try_from(described.len()).ok();
                    // (One of the last copy as the HTML describes it, which may be an older copy's of the
                    // same name: never in words that are nowhere in what is pasted.)
                    let alt = named_by(img).filter(|(mine, ..)| *mine).map_or_else(|| img.alt.clone(), |(_, _, alt, _)| alt);
                    described.push(super::compose::said(&alt));
                    return n;
                }
                let id = match (&img.data, keeper.as_mut()) {
                    (Some(bytes), Some(keeper)) => keeper.keep(bytes, &img.alt, img.width),
                    // One the holder doesn't hold, copied in another place: kept as a new picture,
                    // as one written into the HTML is.
                    (None, Some(keeper)) => match named_by(img) {
                        Some((true, id, ..)) => Some(id),
                        Some((false, _, _, bytes)) => keeper.keep(&bytes, &img.alt, img.width),
                        None => None,
                    },
                    (_, None) => None,
                };
                left_out += usize::from(id.is_none());
                id
            };
            let (rich, others) = mailcraft_mime_model::rich::from_html_with_pictures_and_others(html, tables, &mut claim);
            if let Some(keeper) = keeper {
                keeper.finish();
            }
            left_out += others;
            say_instead = left_out > 0;
            let rich = if plain {
                RichText::from_plain(&rich.to_plain_with(|n| described.get(usize::try_from(n).ok()?).cloned()))
            } else {
                // Counted as they are pasted, the pictures written into the HTML as well: one past
                // the most paragraphs a text holds is not. (A paste refused here keeps nothing,
                // though the keeper above has already added pictures, and may have let go of
                // unshown ones: `Session::run` puts the message and the open signature back as
                // they were when a command fails. A caller that runs `paste` without it must do
                // the same.)
                let shown = rich.pictures().len();
                match room(s) {
                    None if shown > 0 => return Err(not_in_signature()),
                    Some(room) if shown > room => return Err(too_many(s)),
                    _ => rich,
                }
            };
            Some(rich).filter(|rich| !rich.is_empty())
        }
        None => None,
    };
    // A signature says what it left out (below): the text beside it, the left-out pictures'
    // descriptions as a copy gives them, doesn't come in their place.
    let said = say_instead && s.signature_edit.is_some();
    let fragment = match (own.or(from_html), text) {
        (Some(rich), _) => Some(rich),
        (None, _) if said => None,
        (None, Some(text)) if text.len() > MAX_PASTE => return Err(too_much()),
        (None, Some(text)) => Some(RichText::from_plain(text)),
        (None, None) => None,
    };
    if let Some(fragment) = fragment.filter(|f| !f.is_empty()) {
        let fragment = if plain { fragment } else { autolink_rich(fragment) };
        edit(s, &json!({}), |b| b.paste(&fragment))?;
    }
    let mut out = state(s);
    // A signature's pictures come from files only (nothing is fetched), from its own copied, or
    // from a copy in the reading pane: say so when the paste left out others, even with nothing
    // else pasted.
    if left_out > 0
        && s.signature_edit.is_some()
        && let Some(o) = out.as_object_mut()
    {
        o.insert("note".into(), json!(said!("pictures in what was pasted were left out: save each one and add it with Insert Picture").to_string()));
    }
    Ok(out)
}

fn set_format(s: &mut Session, format: BodyFormat) -> CmdResult {
    let c = compose_mut(s)?;
    if c.format != format {
        c.format = format;
        c.dirty = true;
    }
    Ok(json!({"format": c.format}))
}

fn format_html(s: &mut Session, _: &Value) -> CmdResult {
    set_format(s, BodyFormat::Html)
}

fn format_plain(s: &mut Session, _: &Value) -> CmdResult {
    set_format(s, BodyFormat::Plain)
}

#[cfg(test)]
#[path = "highlight_tests.rs"]
mod highlight_tests;
#[cfg(test)]
#[path = "paste_link_tests.rs"]
mod paste_link_tests;
