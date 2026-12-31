// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The web page an event of a file names (`URL`).

#[test]
fn an_events_web_page_is_told_beside_it_by_its_place() {
    let event = |uid: &str, more: &str| {
        format!("BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:20261015T183000Z\r\nDTEND:20261015T203000Z\r\nSUMMARY:{uid}\r\n{more}END:VEVENT\r\n")
    };
    let long = format!("URL:https://example.org/{}\r\n", "a".repeat(5_000));
    let text = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}{}{}{}END:VCALENDAR\r\n",
        event("a", ""),
        event("b", "URL:https://example.org/b?x=1\r\n"),
        event("c", &long),
        event("d", "URL;VALUE=URI:https://example.org/d\r\n")
    );
    let file = crate::parse(&text, &|_| 0);
    assert_eq!(file.events.len(), 4);
    let links: Vec<(&str, &str)> = file.links.iter().map(|(n, link)| (file.events[*n].title.as_str(), link.as_str())).collect();
    assert_eq!(links, [("b", "https://example.org/b?x=1"), ("d", "https://example.org/d")]);
}
