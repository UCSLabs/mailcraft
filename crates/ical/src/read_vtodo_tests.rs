// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

fn utc(text: &str) -> IcsFile {
    parse(text, &|_| 0)
}

#[test]
fn vtodo_with_recurrence_id_gets_distinct_uid() {
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VTODO\r\nUID:rec-1\r\nRECURRENCE-ID:20261012T140000\r\nSUMMARY:Override\r\nEND:VTODO\r\n\
        BEGIN:VTODO\r\nUID:rec-1\r\nSUMMARY:Master\r\nEND:VTODO\r\n\
        END:VCALENDAR\r\n";
    let file = utc(ics);
    assert_eq!(file.tasks.len(), 2);
    assert_eq!(file.tasks[0].uid, "rec-1#20261012T140000");
    assert_eq!(file.tasks[0].title, "Override");
    assert_eq!(file.tasks[1].uid, "rec-1");
    assert_eq!(file.tasks[1].title, "Master");
}

#[test]
fn invalid_lone_recurrence_id_does_not_produce_vtodo() {
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nRECURRENCE-ID:not-a-date\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
    let file = utc(ics);
    assert!(file.tasks.is_empty());
}
