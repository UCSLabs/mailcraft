// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's own font and icons: junk is refused, never a crash.

use serde_json::json;

use super::*;

const ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18M5 6v14h14V6"/></svg>"#;

fn app() -> MailApp {
    MailApp::new(mailcraft_engine::Session::at(mailcraft_engine::sample::mailbox(0, 0), 0, 0), Default::default())
}

#[test]
fn junk_and_relative_paths_are_refused() {
    let dir = std::env::temp_dir().join(format!("mailcraft-personal-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let junk = dir.join("junk.ttf");
    std::fs::write(&junk, b"not a font").unwrap();
    let mut app = app();
    for path in [json!(junk.to_str().unwrap()), json!("relative.ttf"), json!(dir.to_str().unwrap()), json!(4)] {
        assert!(app.run("ui.personalFont", json!({"path": path})).is_err());
    }
    assert!(app.ui.custom_font.is_empty());

    // An icon by a known name is read; a broken one and an unknown name are left out.
    std::fs::write(dir.join("delete.svg"), ICON).unwrap();
    std::fs::write(dir.join("reply.svg"), b"<svg").unwrap();
    std::fs::write(dir.join("nonsense.svg"), ICON).unwrap();
    assert_eq!(install_icons(&egui::Context::default(), dir.to_str().unwrap()), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}
