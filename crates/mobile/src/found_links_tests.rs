// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Addresses an HTML message has as ordinary text are links on the phone too (#3259). The people
//! and addresses are invented.

use mailcraft_model::{FolderKind, Message};

use crate::Core;
use crate::blocks::{BlockKindView, BlockView, MAX_NODES, Pictures, SpanView, views_with_room};
use crate::fake_tests::{FakePlatform, block_on, now};

fn spans(blocks: &[BlockView]) -> Vec<&SpanView> {
    let mut out = Vec::new();
    for b in blocks {
        out.extend(&b.spans);
        if let BlockKindView::Table { table } = &b.kind {
            out.extend(table.rows.iter().flat_map(|r| &r.cells).flat_map(|c| spans(&c.blocks)));
        }
    }
    out
}

#[test]
fn addresses_in_the_text_of_a_message_are_links() {
    let core = Core::start(FakePlatform::new(), || {
        let mut mb = mailcraft_model::Mailbox::with_local_account("Avery", "avery@example.org");
        let account = mb.accounts[0].id;
        let folder = mb.folder_of_kind(account, FolderKind::Inbox).unwrap();
        let mut m = Message { account, folder, subject: "Away".into(), ..Message::default() };
        m.body.html = Some("<p>Write to <b>ada.lovelace</b><i>@example.org</i> or see <a href=\"https://lumen.example/\">Lumen</a></p>".into());
        mb.add_message(m).unwrap();
        mailcraft_engine::Session::at(mb, now(), 0)
    })
    .unwrap();
    let inbox = block_on(core.folders(0)).unwrap().folders.iter().find(|f| f.kind == "inbox").unwrap().id;
    let id = block_on(core.messages(inbox, "all".into(), 0, 5)).unwrap().rows[0].id;
    let view = block_on(core.message(id, 390.0, false)).unwrap();
    let got: Vec<(&str, Option<&str>, bool, bool)> =
        spans(&view.blocks).into_iter().map(|s| (s.text.as_str(), s.link.as_deref(), s.bold, s.italic)).collect();
    let ada = Some("mailto:ada.lovelace@example.org");
    assert_eq!(
        got,
        [
            ("Write to ", None, false, false),
            ("ada.lovelace", ada, true, false),
            ("@example.org", ada, false, true),
            (" or see ", None, false, false),
            ("Lumen", Some("https://lumen.example/"), false, false)
        ]
    );
}

/// The spans that links add take no room of the words of a message at the phone's limit.
#[test]
fn links_leave_no_words_out_of_a_very_large_message() {
    // A block and a span each.
    let html = "<p>a <b>b</b> <i>c</i> <u>d</u> at a@example.org now</p>".repeat(MAX_NODES / 7);
    let mut blocks = mailcraft_html::parse(&html);
    let pictures = Pictures { has_part: &|_| false, width: 400, dark: false };
    let text = |views: &[BlockView]| spans(views).iter().map(|s| s.text.as_str()).collect::<String>();
    let before = text(&views_with_room(&blocks, &pictures, 0));
    let added = mailcraft_html::link_addresses(&mut blocks);
    assert!(added > 0);
    let after = text(&views_with_room(&blocks, &pictures, added));
    assert!(after == before, "{} characters, {} before", after.len(), before.len());
}
