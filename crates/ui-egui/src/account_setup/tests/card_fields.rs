// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The card look's taller fields: every field of a page is as high as the others beside and above
//! it, the password's, the servers' and the ports' too.

use super::*;

#[test]
fn the_fields_of_a_page_are_as_high_as_each_other() {
    let mut heights = Vec::new();
    for theme in ["modernLight", "modernDark", "light"] {
        let mut a = app(false);
        a.execute("ui.theme", json!({"value": theme})).unwrap();
        let servers = json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}, "outgoing": {"host": "smtp.example.org"}});
        let id = a.execute("account.add", servers).unwrap()["id"].as_u64().unwrap();
        a.execute("ui.dialog", json!({"name": "account", "id": id})).unwrap();
        let mut h = window(a, (900.0, 1400.0));
        // (With the outgoing server's own user name and password.)
        wizard_mut(&mut h).outgoing_own_sign_in = true;
        h.run_steps(3);
        assert_eq!(h.query_all_by_role(Role::PasswordInput).count(), 1, "{theme}: a password among them");
        // (The user name, and each server's name and port; the password, a role of its own. Not the
        // title bar's search box, at the window's top.)
        let fields: Vec<f32> = [Role::TextInput, Role::PasswordInput]
            .into_iter()
            .flat_map(|role| h.query_all_by_role(role))
            .map(|n| n.rect())
            .filter(|r| r.min.y > 60.0)
            .map(|r| r.height())
            .collect();
        assert!(fields.len() >= 6, "{theme}: {fields:?}");
        let (least, most) = fields.iter().fold((f32::MAX, 0.0f32), |(a, b), h| (a.min(*h), b.max(*h)));
        assert!(most - least < 1.0, "{theme}: {fields:?}");
        heights.push(most);
    }
    assert!(heights[0] > heights[2] + 6.0, "taller than the other themes': {heights:?}");
}
