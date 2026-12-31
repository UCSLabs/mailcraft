// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What meeting mail an attachment is, noted when its bytes are put on disk.

use mailcraft_model::MeetingMail;

/// What meeting mail an attachment is: by its bytes, or as noted when they were put on disk
/// (they are never read for this). `None` for any other file, and for a part on disk nobody has
/// noted. The row's mark and its paperclip both go by this, so that it wears one or the other.
pub fn meeting_mail(a: &mailcraft_model::Attachment) -> Option<MeetingMail> {
    if !a.is_calendar() {
        return None;
    }
    if a.is_loaded() { read_meeting(&a.data) } else { a.kept_meeting }
}

/// What a calendar part says it is, from its first lines. A glance, not a reading: the part is
/// read when the message is opened.
pub fn read_meeting(data: &[u8]) -> Option<MeetingMail> {
    let head = data.get(..16 * 1024).unwrap_or(data);
    let method = head.split(|byte| *byte == b'\n').take(400).find_map(|line| {
        let line = line.trim_ascii();
        line.get(..7).filter(|start| start.eq_ignore_ascii_case(b"METHOD:")).and_then(|_| line.get(7..)).map(<[u8]>::trim_ascii)
    })?;
    let is = |word: &[u8]| method.eq_ignore_ascii_case(word);
    if is(b"REQUEST") || is(b"COUNTER") {
        return Some(MeetingMail::Request);
    }
    if is(b"CANCEL") {
        return Some(MeetingMail::Cancelled);
    }
    if !is(b"REPLY") {
        return None;
    }
    // What the one who answers said.
    const SAID: &[u8] = b"PARTSTAT=";
    let said = head.windows(SAID.len()).position(|window| window.eq_ignore_ascii_case(SAID)).and_then(|at| head.get(at + SAID.len()..));
    let said = said.map(|rest| rest.split(|byte| !byte.is_ascii_alphabetic() && *byte != b'-').next().unwrap_or(&[]));
    let answer = |word: &[u8]| said.is_some_and(|said| said.eq_ignore_ascii_case(word));
    Some(if answer(b"ACCEPTED") {
        MeetingMail::Accepted
    } else if answer(b"DECLINED") {
        MeetingMail::Declined
    } else if answer(b"TENTATIVE") {
        MeetingMail::Tentative
    } else {
        MeetingMail::Request
    })
}
