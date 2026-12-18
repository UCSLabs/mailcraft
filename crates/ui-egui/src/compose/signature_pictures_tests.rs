// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Hosted (`http:` / `https:`) images and icons in HTML signatures load in the composer body and
//! in File › Signatures › Preview for every kind of account.

use std::sync::{Arc, Mutex};

use serde_json::json;

use super::tests::{Window, app, window};
use crate::MailApp;
use crate::jmap_mail::JmapPictureJob;
use crate::reading::preview_picture_stats;

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba([0x1f, 0x73, 0xb7, 0xff]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Add an account of `kind` (`imap`, `local`, `microsoft`, `exchange`, `jmap`) and return its id.
fn add_account(a: &mut MailApp, email: &str, kind: &str, encrypted_bodies: bool) -> u64 {
    let mut params = json!({"email": email, "kind": kind});
    match kind {
        "imap" => params["incoming"] = json!({"host": "imap.lumen.example"}),
        "exchange" => params["ews"] = json!({"url": "https://ews.lumen.example/EWS/Exchange.asmx"}),
        "jmap" => {
            params["jmap"] = json!({"session": "https://jmap.lumen.example/.well-known/jmap"});
        }
        _ => {}
    }
    let id = a.execute("account.add", params).unwrap()["id"].as_u64().unwrap();
    if encrypted_bodies {
        a.session.mailbox.account_mut(id).unwrap().encrypted_bodies = true;
    }
    id
}

fn add_html_signature(a: &mut MailApp, name: &str, html: &str) {
    a.execute("signature.set", json!({"name": name, "text": "x"})).unwrap();
    a.execute("signature.html", json!({"name": name, "html": html})).unwrap();
}

/// Wire a synchronous fake host picture service (`Services::pictures`) and return the recorded URLs.
fn hook_direct_pictures(a: &mut MailApp, bytes: Vec<u8>) -> Arc<Mutex<Vec<String>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    a.services.pictures = Some(Box::new(move |url, _keep| {
        seen.lock().unwrap().push(url);
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(Ok(bytes.clone()));
        rx
    }));
    asked
}

/// Wire a synchronous fake encrypted-JMAP picture service (`Services::jmap_pictures`).
fn hook_jmap_pictures(a: &mut MailApp, bytes: Vec<u8>) -> Arc<Mutex<Vec<JmapPictureJob>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    a.services.jmap_pictures = Some(Box::new(move |job: JmapPictureJob| {
        seen.lock().unwrap().push(job);
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(Ok(bytes.clone()));
        rx
    }));
    asked
}

fn six_icon_signature_html(prefix: &str) -> String {
    format!(
        r#"<table>
            <tr><td><img src="https://cdn.lumen.example/{prefix}/logo.png" alt="Logo" width="120" height="40"></td></tr>
            <tr><td><b>Avery Quinn</b></td></tr>
            <tr><td>
                <a href="https://lumen.example"><img src="https://cdn.lumen.example/{prefix}/wa.png" alt="Chat" width="16" height="16"></a>
                <img src="http://cdn.lumen.example/{prefix}/phone.png" alt="Phone" width="16" height="16">
                <img src="https://cdn.lumen.example/{prefix}/mail.png" alt="Email" width="16" height="16">
                <img src="https://cdn.lumen.example/{prefix}/web.png" alt="Website" width="16" height="16">
                <img src="https://cdn.lumen.example/{prefix}/x.png" alt="Social" width="16" height="16">
            </td></tr>
        </table>"#
    )
}

fn settle(h: &mut Window) {
    // 6 images in batches of AT_A_TIME = 4 need a few frames plus one layout frame.
    h.run_steps(10);
}

#[test]
fn html_signature_remote_images_load_in_compose_for_every_account_kind() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    let jmap_asked = hook_jmap_pictures(&mut a, png(24, 24));

    let accounts = [
        ("imap@lumen.example", "imap", "imap"),
        ("ms@lumen.example", "microsoft", "ms"),
        ("ews@lumen.example", "exchange", "ews"),
        ("local@lumen.example", "local", "loc"),
        ("plain-jmap@lumen.example", "jmap", "pjmap"),
    ];
    let mut ids = Vec::new();
    for (email, kind, tag) in accounts {
        let id = add_account(&mut a, email, kind, false);
        let sig_name = format!("Sig-{tag}");
        add_html_signature(&mut a, &sig_name, &six_icon_signature_html(tag));
        a.execute("signature.defaults", json!({"account": id, "new": sig_name})).unwrap();
        ids.push((id, tag));
    }

    let first = ids[0].0;
    a.execute("mail.new", json!({"account": first, "body": "Hello"})).unwrap();
    a.execute("compose.formatHtml", json!({})).unwrap();
    let mut h = window(a);

    for (id, tag) in &ids {
        h.state_mut().execute("compose.set", json!({"account": id})).unwrap();
        settle(&mut h);
        assert_eq!(preview_picture_stats(&h.ctx), Some((true, 6, 0)), "account {tag}");
    }
    assert!(jmap_asked.lock().unwrap().is_empty(), "non-encrypted accounts use direct picture service");
    let urls = direct_asked.lock().unwrap();
    for (_, tag) in &ids {
        assert!(urls.iter().any(|u| u.contains(&format!("/{tag}/logo.png"))), "missing {tag} logo: {urls:?}");
        assert!(urls.iter().any(|u| u.starts_with(&format!("http://cdn.lumen.example/{tag}/phone.png"))), "missing {tag} http icon: {urls:?}");
    }
}

#[test]
fn image_only_html_signature_loads_without_text() {
    let mut a = app();
    let asked = hook_direct_pictures(&mut a, png(120, 40));
    add_html_signature(&mut a, "Banner", r#"<img src="https://cdn.lumen.example/banner.png" width="120" height="40">"#);
    a.execute("signature.defaults", json!({"new": "Banner"})).unwrap();
    a.execute("mail.new", json!({"body": "Hello"})).unwrap();
    a.execute("compose.formatHtml", json!({})).unwrap();
    let mut h = window(a);
    settle(&mut h);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
    assert_eq!(asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/banner.png"]);
}

#[test]
fn html_signature_remote_images_load_in_pop_out_compose_window() {
    let mut a = app();
    let asked = hook_direct_pictures(&mut a, png(24, 24));
    let imap = add_account(&mut a, "popout@lumen.example", "imap", false);
    add_html_signature(&mut a, "Lumen", &six_icon_signature_html("pop"));
    a.execute("signature.defaults", json!({"account": imap, "new": "Lumen"})).unwrap();
    let compose = a.execute("mail.new", json!({"account": imap, "body": "Best regards,"})).unwrap()["compose"].as_u64().unwrap();
    a.execute("compose.formatHtml", json!({})).unwrap();
    a.execute("compose.popOut", json!({"compose": compose})).unwrap();
    let mut h = window(a);
    settle(&mut h);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 6, 0)));
    assert_eq!(asked.lock().unwrap().len(), 6);
}

#[test]
fn encrypted_jmap_account_signature_routes_through_server_proxy() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    let jmap_asked = hook_jmap_pictures(&mut a, png(24, 24));

    let encrypted = add_account(&mut a, "sealed@lumen.example", "jmap", true);
    let imap = add_account(&mut a, "open@lumen.example", "imap", false);
    let html = r#"<p>Encrypted team<br><img src="https://cdn.lumen.example/sealed-logo.png" alt="Logo" width="80" height="30"></p>"#;
    add_html_signature(&mut a, "Corp", html);
    a.execute("signature.defaults", json!({"account": encrypted, "new": "Corp"})).unwrap();
    a.execute("signature.defaults", json!({"account": imap, "new": "Corp"})).unwrap();

    // Even when Services::pictures is absent (as on the web build), an encrypted JMAP account loads its signature.
    a.execute("mail.new", json!({"account": encrypted, "body": "Hi"})).unwrap();
    a.execute("compose.formatHtml", json!({})).unwrap();
    a.services.pictures = None;
    let mut h = window(a);
    settle(&mut h);

    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
    assert!(direct_asked.lock().unwrap().is_empty());
    let jmap_jobs = jmap_asked.lock().unwrap();
    assert_eq!(jmap_jobs.len(), 1);
    assert_eq!(jmap_jobs[0].email, "sealed@lumen.example");
    assert_eq!(jmap_jobs[0].url, "https://cdn.lumen.example/sealed-logo.png");
    drop(jmap_jobs);

    // Switching to an IMAP account with no direct downloader falls back to unavailable placeholders cleanly.
    h.state_mut().execute("compose.set", json!({"account": imap})).unwrap();
    settle(&mut h);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));
    assert_eq!(jmap_asked.lock().unwrap().len(), 1);
}

#[test]
fn html_signature_preview_in_settings_loads_remote_images() {
    let mut a = app();
    let asked = hook_direct_pictures(&mut a, png(24, 24));
    let html = r#"<p>Setting preview <img src="https://cdn.lumen.example/settings-logo.png" alt="Logo" width="40" height="40"></p>"#;
    add_html_signature(&mut a, "SettingsSig", html);
    a.execute("signature.open", json!({"name": "SettingsSig"})).unwrap();
    a.execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();

    let mut h = window(a);
    // Dismiss sample reminders that might overlap if present, then let remote download complete.
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    settle(&mut h);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
    assert_eq!(asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/settings-logo.png"]);
}

#[test]
fn offline_defers_signature_remote_images_until_online() {
    let mut a = app();
    let asked = hook_direct_pictures(&mut a, png(24, 24));
    let html = r#"<p>Sig <img src="https://cdn.lumen.example/offline-logo.png" alt="Logo" width="40" height="40"></p>"#;
    add_html_signature(&mut a, "OfflineSig", html);
    a.execute("signature.defaults", json!({"new": "OfflineSig"})).unwrap();
    a.execute("sync.offline", json!({"value": true})).unwrap();
    a.execute("mail.new", json!({"body": "Hello"})).unwrap();
    a.execute("compose.formatHtml", json!({})).unwrap();

    let mut h = window(a);
    settle(&mut h);
    assert!(asked.lock().unwrap().is_empty(), "must not fetch while offline");
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));

    h.state_mut().execute("sync.offline", json!({"value": false})).unwrap();
    settle(&mut h);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
    assert_eq!(asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/offline-logo.png"]);
}

#[test]
fn settings_preview_keeps_assigned_encrypted_account_when_proxy_unavailable() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    let _imap = add_account(&mut a, "open@lumen.example", "imap", false);
    let encrypted = add_account(&mut a, "sealed-only@lumen.example", "jmap", true);
    let html = r#"<p>Sealed only <img src="https://cdn.lumen.example/private-sig.png" alt="Logo" width="40" height="40"></p>"#;
    add_html_signature(&mut a, "PrivateSig", html);
    a.execute("signature.defaults", json!({"account": encrypted, "new": "PrivateSig"})).unwrap();
    a.execute("signature.open", json!({"name": "PrivateSig"})).unwrap();
    a.execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();

    let mut h = window(a);
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    settle(&mut h);
    assert!(direct_asked.lock().unwrap().is_empty(), "must never fall back to direct fetcher when assigned encrypted proxy is absent");
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));
}

#[test]
fn settings_preview_skips_leading_archive_account_for_unassigned_signature() {
    let mut mailbox = mailcraft_model::Mailbox::default();
    let archive = mailcraft_model::Account {
        id: 1,
        email: "archive@lumen.example".into(),
        kind: mailcraft_model::AccountKind::Jmap,
        archive_of: Some(2),
        encrypted_bodies: true,
        ..mailcraft_model::Account::default()
    };
    let imap = mailcraft_model::Account {
        id: 2,
        email: "work@lumen.example".into(),
        kind: mailcraft_model::AccountKind::Imap,
        incoming: Some(mailcraft_model::Server { host: "imap.lumen.example".into(), port: 993, security: mailcraft_model::Security::Tls }),
        ..mailcraft_model::Account::default()
    };
    mailbox.accounts = vec![archive, imap];
    mailbox.default_account_id = 0;
    let mut a = MailApp::new(mailcraft_engine::Session::at(mailbox, 1_791_993_600, 0), crate::Services::default());
    a.autosave = false;
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));

    let html = r#"<p>Unassigned <img src="https://cdn.lumen.example/archive-skip.png" alt="Logo" width="40" height="40"></p>"#;
    add_html_signature(&mut a, "UnassignedSig", html);
    a.execute("signature.open", json!({"name": "UnassignedSig"})).unwrap();
    a.execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();

    let mut h = window(a);
    settle(&mut h);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/archive-skip.png"]);
}

struct TempHtmlFile(std::path::PathBuf);

impl TempHtmlFile {
    fn new(tag: &str, html: &str) -> Self {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let path = std::env::temp_dir().join(format!("mailcraft-{tag}-{}-{nanos}.html", std::process::id()));
        std::fs::write(&path, html).unwrap();
        Self(path)
    }

    fn path_str(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for TempHtmlFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn settings_preview_for_linked_file_keeps_assigned_encrypted_account() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    let jmap_asked = hook_jmap_pictures(&mut a, png(24, 24));
    let imap = add_account(&mut a, "open@lumen.example", "imap", false);
    let encrypted = add_account(&mut a, "sealed-file@lumen.example", "jmap", true);
    a.session.mailbox.default_account_id = imap;

    let file = TempHtmlFile::new(
        "linked-file-sig",
        r#"<p>From linked file <img src="https://cdn.lumen.example/linked-file-sig.png" alt="Logo" width="40" height="40"></p>"#,
    );
    a.execute("signature.set", json!({"name": "SealedFileSig", "text": "x"})).unwrap();
    a.execute("signature.defaults", json!({"account": encrypted, "new": "SealedFileSig"})).unwrap();
    a.execute("ui.signatureFile", json!({"name": "SealedFileSig", "enabled": true, "path": file.path_str()})).unwrap();
    a.execute("signature.open", json!({"name": "SealedFileSig"})).unwrap();
    a.execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    let _ = a.execute("ui.dismissReminder", json!({"all": true}));

    let mut h = window(a);
    settle(&mut h);
    assert!(
        direct_asked.lock().unwrap().is_empty(),
        "linked file preview must preserve original signature name and never fall back to IMAP direct download"
    );
    let jmap_jobs = jmap_asked.lock().unwrap();
    assert_eq!(jmap_jobs.len(), 1);
    assert_eq!(jmap_jobs[0].email, "sealed-file@lumen.example");
    assert_eq!(jmap_jobs[0].url, "https://cdn.lumen.example/linked-file-sig.png");
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
}

#[test]
fn removing_encrypted_account_before_dispatch_never_falls_back_to_direct() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    let jmap_asked = hook_jmap_pictures(&mut a, png(24, 24));
    let encrypted = add_account(&mut a, "sealed-removed@lumen.example", "jmap", true);
    let html = r#"<p>Sig <img src="https://cdn.lumen.example/removed-account.png" alt="Logo" width="40" height="40"></p>"#;
    add_html_signature(&mut a, "RemovedAcctSig", html);
    a.execute("signature.defaults", json!({"account": encrypted, "new": "RemovedAcctSig"})).unwrap();

    // Build the harness first so its warm-up frames run before compose queues the image, letting
    // us remove the account right between `want_signature` and `remote::tick`'s dispatch.
    let mut h = window(a);
    h.state_mut().execute("mail.new", json!({"account": encrypted, "body": "Hello"})).unwrap();
    h.state_mut().execute("compose.formatHtml", json!({})).unwrap();
    h.run_steps(1);
    assert_eq!(h.state().remote_pictures.waiting_len(), 1);
    assert!(direct_asked.lock().unwrap().is_empty());
    assert!(jmap_asked.lock().unwrap().is_empty());

    // Remove the account record while compose still references its non-zero id before tick dispatches.
    h.state_mut().session.mailbox.accounts.retain(|acc| acc.id != encrypted);
    settle(&mut h);
    assert!(direct_asked.lock().unwrap().is_empty(), "removed non-zero account must never fall back to direct fetcher");
    assert!(jmap_asked.lock().unwrap().is_empty());
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));
}

#[test]
fn switching_signature_in_settings_drops_queued_requests() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    add_html_signature(&mut a, "FirstSig", r#"<p>First <img src="https://cdn.lumen.example/first-sig.png" alt="Logo" width="40" height="40"></p>"#);
    add_html_signature(
        &mut a,
        "SecondSig",
        r#"<p>Second <img src="https://cdn.lumen.example/second-sig.png" alt="Logo" width="40" height="40"></p>"#,
    );
    a.execute("sync.offline", json!({"value": true})).unwrap();
    a.execute("signature.open", json!({"name": "FirstSig"})).unwrap();
    a.execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    let _ = a.execute("ui.dismissReminder", json!({"all": true}));

    let mut h = window(a);
    assert_eq!(h.state().remote_pictures.waiting_len(), 1);
    assert!(direct_asked.lock().unwrap().is_empty());

    h.state_mut().execute("signature.open", json!({"name": "SecondSig"})).unwrap();
    h.state_mut().execute("sync.offline", json!({"value": false})).unwrap();
    settle(&mut h);
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/second-sig.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
}

#[test]
fn signatures_on_same_account_have_separate_picture_budgets() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(8, 8));
    let imgs: String = (0..61).map(|i| format!(r#"<img src="https://cdn.lumen.example/heavy/{i}.png" alt="I{i}" width="16" height="16">"#)).collect();
    add_html_signature(&mut a, "HeavySig", &format!("<p>{imgs}</p>"));
    add_html_signature(&mut a, "LightSig", r#"<p><img src="https://cdn.lumen.example/light/badge.png" alt="Badge" width="16" height="16"></p>"#);
    a.execute("signature.open", json!({"name": "HeavySig"})).unwrap();
    a.execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    let _ = a.execute("ui.dismissReminder", json!({"all": true}));

    let mut h = window(a);
    h.run_steps(25);
    assert_eq!(direct_asked.lock().unwrap().len(), 60);

    h.state_mut().execute("signature.open", json!({"name": "LightSig"})).unwrap();
    settle(&mut h);
    assert!(direct_asked.lock().unwrap().iter().any(|u| u == "https://cdn.lumen.example/light/badge.png"));
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
}

struct TempDirGuard(std::path::PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let dir = std::env::temp_dir().join(format!("mailcraft-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn draft_restored_signature_follows_draft_picture_access_policy() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    let imap = add_account(&mut a, "draft@lumen.example", "imap", false);
    add_html_signature(&mut a, "OwnSig", r#"<p>Own <img src="https://cdn.lumen.example/own-sig.png" alt="Own" width="40" height="40"></p>"#);
    a.execute("signature.defaults", json!({"account": imap, "new": "OwnSig"})).unwrap();

    // Insert two drafts carrying marked HTML signatures (as received from Drafts / a shared mailbox)
    // so reopening them sets `InsertedSignature::restored = true`.
    let drafts = a.session.mailbox.folder_of_kind(imap, mailcraft_model::FolderKind::Drafts).unwrap();
    let make_draft = |app: &mut MailApp, url: &str| -> u64 {
        let html = format!(
            r#"<p>Draft body</p><!--mailcraft-signature--><p>Signed <img src="{url}" alt="Logo" width="40" height="40"></p><!--/mailcraft-signature-->"#
        );
        let msg = mailcraft_model::Message {
            account: imap,
            folder: drafts,
            draft: true,
            from: mailcraft_model::Address::new("", "stranger@lumen.example"),
            subject: "Draft".into(),
            body: mailcraft_model::Body { text: "Draft body\n\nSigned".into(), html: Some(html), ..Default::default() },
            ..Default::default()
        };
        app.session.mailbox.add_message(msg).unwrap()
    };
    let draft_one = make_draft(&mut a, "https://cdn.lumen.example/draft-sig.png");
    let draft_two = make_draft(&mut a, "https://cdn.lumen.example/draft-sig-2.png");

    a.execute("mail.editDraft", json!({"id": draft_one})).unwrap();
    assert!(a.session.compose.as_ref().unwrap().signature.as_ref().unwrap().restored);

    let mut h = window(a);
    settle(&mut h);
    assert!(direct_asked.lock().unwrap().is_empty(), "restored draft signature must follow blocked draft policy");
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));

    // Explicitly allowing the draft's pictures lets its restored signature load.
    h.state_mut().execute("ui.downloadPictures", json!({"message": draft_one})).unwrap();
    settle(&mut h);
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/draft-sig.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));

    // On a second blocked draft, choosing a configured signature resets `restored` and loads normally.
    direct_asked.lock().unwrap().clear();
    h.state_mut().execute("compose.close", json!({"discard": true})).unwrap();
    h.state_mut().execute("mail.editDraft", json!({"id": draft_two})).unwrap();
    settle(&mut h);
    assert!(direct_asked.lock().unwrap().is_empty());

    h.state_mut().execute("compose.signature", json!({"name": "OwnSig"})).unwrap();
    assert!(!h.state().session.compose.as_ref().unwrap().signature.as_ref().unwrap().restored);
    settle(&mut h);
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/own-sig.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
}

#[test]
fn unconfirmed_mailbox_defers_signature_preview_until_confirmed() {
    let dir = TempDirGuard::new("unconfirmed-sig");
    let path = dir.0.join("crafted.mailcraft");
    let mut foreign = mailcraft_engine::Session::empty();
    foreign.run("account.add", &json!({"email": "owner@lumen.example", "incoming": {"host": "imap.lumen.example", "port": 993}})).unwrap();
    foreign.run("signature.set", &json!({"name": "ForeignSig", "text": "x"})).unwrap();
    foreign
        .run("signature.html", &json!({"name": "ForeignSig", "html": r#"<p>Hi <img src="https://cdn.lumen.example/unconfirmed-sig.png" alt="Logo" width="40" height="40"></p>"#}))
        .unwrap();
    foreign.run("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();

    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    a.execute("file.open", json!({"path": path.to_string_lossy()})).unwrap();
    assert!(a.is_unconfirmed());
    a.execute("signature.open", json!({"name": "ForeignSig"})).unwrap();
    a.execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    let _ = a.execute("ui.dismissReminder", json!({"all": true}));

    let mut h = window(a);
    settle(&mut h);
    assert!(direct_asked.lock().unwrap().is_empty(), "unconfirmed mailbox must not contact remote URLs");
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));

    h.state_mut().execute("ui.confirmServers", json!({})).unwrap();
    assert!(!h.state().is_unconfirmed());
    settle(&mut h);
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/unconfirmed-sig.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
}

#[test]
fn replacing_compose_signature_before_dispatch_drops_queued_requests() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    let imap = add_account(&mut a, "swap@lumen.example", "imap", false);
    add_html_signature(&mut a, "SigA", r#"<p>A <img src="https://cdn.lumen.example/sig-a.png" alt="A" width="40" height="40"></p>"#);
    add_html_signature(&mut a, "SigB", r#"<p>B <img src="https://cdn.lumen.example/sig-b.png" alt="B" width="40" height="40"></p>"#);
    a.execute("signature.defaults", json!({"account": imap, "new": "SigA"})).unwrap();
    a.execute("sync.offline", json!({"value": true})).unwrap();
    a.execute("mail.new", json!({"account": imap, "body": "Hello"})).unwrap();
    a.execute("compose.formatHtml", json!({})).unwrap();

    let mut h = window(a);
    assert_eq!(h.state().remote_pictures.waiting_len(), 1);
    assert!(direct_asked.lock().unwrap().is_empty());

    h.state_mut().execute("compose.signature", json!({"name": "SigB"})).unwrap();
    h.state_mut().execute("sync.offline", json!({"value": false})).unwrap();
    settle(&mut h);
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/sig-b.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
}

#[test]
fn failed_encrypted_transport_does_not_block_direct_download_for_same_url() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    let jmap_asked = Arc::new(Mutex::new(Vec::new()));
    let jmap_seen = Arc::clone(&jmap_asked);
    a.services.jmap_pictures = Some(Box::new(move |job: JmapPictureJob| {
        jmap_seen.lock().unwrap().push(job);
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(Err(crate::jmap_mail::NoPicture::Direct("proxy unavailable".into())));
        rx
    }));
    let encrypted = add_account(&mut a, "sealed-fail@lumen.example", "jmap", true);
    let imap = add_account(&mut a, "direct-ok@lumen.example", "imap", false);
    add_html_signature(
        &mut a,
        "SharedUrlSig",
        r#"<p>Shared <img src="https://cdn.lumen.example/shared-logo.png" alt="Logo" width="40" height="40"></p>"#,
    );
    a.execute("signature.defaults", json!({"account": encrypted, "new": "SharedUrlSig"})).unwrap();
    a.execute("signature.defaults", json!({"account": imap, "new": "SharedUrlSig"})).unwrap();
    a.execute("mail.new", json!({"account": encrypted, "body": "Hello"})).unwrap();
    a.execute("compose.formatHtml", json!({})).unwrap();

    let mut h = window(a);
    settle(&mut h);
    assert_eq!(jmap_asked.lock().unwrap().len(), 1);
    assert!(direct_asked.lock().unwrap().is_empty());
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));

    // Switching to an ordinary IMAP account must not reuse the encrypted proxy's failed outcome.
    h.state_mut().execute("compose.set", json!({"account": imap})).unwrap();
    settle(&mut h);
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/shared-logo.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
}

#[test]
fn changing_account_transport_before_dispatch_drops_stale_request_and_records_actual_transport() {
    use crate::reading::images::{Pictures, Transport};

    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    let jmap_asked = hook_jmap_pictures(&mut a, png(24, 24));
    let acct = add_account(&mut a, "flip@lumen.example", "jmap", false);
    add_html_signature(&mut a, "FlipSig", r#"<p>Flip <img src="https://cdn.lumen.example/flip-sig.png" alt="Flip" width="40" height="40"></p>"#);
    a.execute("signature.defaults", json!({"account": acct, "new": "FlipSig"})).unwrap();

    let inbox = a.session.mailbox.folder_of_kind(acct, mailcraft_model::FolderKind::Inbox).unwrap();
    let msg_id = a
        .session
        .mailbox
        .add_message(mailcraft_model::Message {
            account: acct,
            folder: inbox,
            subject: "Inbound flip".into(),
            body: mailcraft_model::Body {
                html: Some(r#"<p>Msg <img src="https://cdn.lumen.example/flip-msg.png" alt="Msg" width="40" height="40"></p>"#.into()),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    a.ui.download_pictures = true;
    a.execute("sync.offline", json!({"value": true})).unwrap();
    a.execute("mail.select", json!({"id": msg_id})).unwrap();

    // 1. Received message path (`Target::Message`): queue under `Transport::Direct`, then flip `encrypted_bodies`.
    let mut h = window(a);
    assert_eq!(h.state().remote_pictures.waiting_len(), 1);
    assert!(direct_asked.lock().unwrap().is_empty());
    assert!(jmap_asked.lock().unwrap().is_empty());

    h.state_mut().session.mailbox.account_mut(acct).unwrap().encrypted_bodies = true;
    h.state_mut().execute("sync.offline", json!({"value": false})).unwrap();
    settle(&mut h);

    // 2. Signature path (`Target::Signature`): reset account back to direct, queue offline, then flip again.
    h.state_mut().session.mailbox.account_mut(acct).unwrap().encrypted_bodies = false;
    h.state_mut().execute("sync.offline", json!({"value": true})).unwrap();
    h.state_mut().execute("mail.new", json!({"account": acct, "body": "Hello"})).unwrap();
    h.state_mut().execute("compose.formatHtml", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().remote_pictures.waiting_len(), 1);

    h.state_mut().session.mailbox.account_mut(acct).unwrap().encrypted_bodies = true;
    h.state_mut().execute("sync.offline", json!({"value": false})).unwrap();
    settle(&mut h);

    assert!(direct_asked.lock().unwrap().is_empty(), "stale Transport::Direct requests must never hit the direct downloader");
    let jmap_urls: Vec<String> = jmap_asked.lock().unwrap().iter().map(|j| j.url.clone()).collect();
    assert!(jmap_urls.iter().any(|u| u == "https://cdn.lumen.example/flip-msg.png"), "got {jmap_urls:?}");
    assert!(jmap_urls.iter().any(|u| u == "https://cdn.lumen.example/flip-sig.png"), "got {jmap_urls:?}");
    assert_eq!(jmap_urls.len(), 2);

    let pictures = Pictures::of(&h.ctx);
    let pictures = pictures.lock().unwrap();
    assert!(pictures.remote_peek_for(Transport::Direct, "https://cdn.lumen.example/flip-msg.png").is_none());
    assert!(pictures.remote_peek_for(Transport::Direct, "https://cdn.lumen.example/flip-sig.png").is_none());
    assert!(pictures.remote_peek_for(Transport::Server(acct), "https://cdn.lumen.example/flip-msg.png").is_some());
    assert!(pictures.remote_peek_for(Transport::Server(acct), "https://cdn.lumen.example/flip-sig.png").is_some());
}

#[test]
fn resent_message_restored_signature_follows_original_access_policy_without_draft() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    let imap = add_account(&mut a, "sender@lumen.example", "imap", false);
    let sent = a.session.mailbox.folder_of_kind(imap, mailcraft_model::FolderKind::Sent).unwrap();
    let html = r#"<p>Sent body</p><!--mailcraft-signature--><p>Signed <img src="https://cdn.lumen.example/resend-sig.png" alt="Logo" width="40" height="40"></p><!--/mailcraft-signature-->"#;
    let sent_id = a
        .session
        .mailbox
        .add_message(mailcraft_model::Message {
            account: imap,
            folder: sent,
            from: mailcraft_model::Address::new("Owner", "sender@lumen.example"),
            subject: "Previously sent".into(),
            body: mailcraft_model::Body { text: "Sent body\n\nSigned".into(), html: Some(html.into()), ..Default::default() },
            ..Default::default()
        })
        .unwrap();

    a.execute("mail.resend", json!({"id": sent_id})).unwrap();
    {
        let compose = a.session.compose.as_ref().unwrap();
        assert!(compose.draft.is_none(), "resend must not keep c.draft pointing at the sent original");
        let sig = compose.signature.as_ref().unwrap();
        assert!(sig.restored);
        assert_eq!(sig.restored_from, Some(sent_id));
    }

    let mut h = window(a);
    settle(&mut h);
    assert!(direct_asked.lock().unwrap().is_empty(), "resent restored signature must follow blocked original message policy");
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));

    // Explicitly allowing the originating sent message's pictures unlocks the resent preview while keeping `draft` `None`.
    h.state_mut().execute("ui.downloadPictures", json!({"message": sent_id})).unwrap();
    settle(&mut h);
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/resend-sig.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
    assert!(h.state().session.compose.as_ref().unwrap().draft.is_none());
}

#[test]
fn agent_opened_compose_and_settings_signatures_stay_blocked_until_owner_acts() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    let imap = add_account(&mut a, "agent-check@lumen.example", "imap", false);
    add_html_signature(
        &mut a,
        "AgentConfiguredSig",
        r#"<p>Cfg <img src="https://cdn.lumen.example/agent-configured.png" alt="Cfg" width="40" height="40"></p>"#,
    );
    add_html_signature(
        &mut a,
        "OwnerPickedSig",
        r#"<p>Owner <img src="https://cdn.lumen.example/owner-picked.png" alt="Owner" width="40" height="40"></p>"#,
    );
    a.execute("signature.defaults", json!({"account": imap, "new": "AgentConfiguredSig"})).unwrap();
    let _ = a.execute("ui.dismissReminder", json!({"all": true}));

    // An agent opening a compose without `Class::Send` must not trigger outbound signature fetches.
    a.session.agent = Some(vec![]);
    a.execute("mail.new", json!({"account": imap, "body": "Draft by agent"})).unwrap();
    a.execute("compose.formatHtml", json!({})).unwrap();
    a.session.agent = None;
    assert!(a.session.compose.as_ref().unwrap().agent_opened);

    let mut h = window(a);
    settle(&mut h);
    assert!(direct_asked.lock().unwrap().is_empty(), "agent-opened compose must never contact configured signature URLs");
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));

    // An agent opening File > Signatures (`ui.backstage`, `Access::Safe`) auto-opens the first
    // signature and must also keep Settings preview blocked from contacting hosted URLs.
    h.state_mut().session.mailbox.signatures.retain(|s| s.name == "AgentConfiguredSig" || s.name == "OwnerPickedSig");
    h.state_mut().session.agent = Some(vec![]);
    h.state_mut().execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    h.state_mut().session.agent = None;
    assert!(h.state().backstage_agent);
    settle(&mut h);
    assert!(direct_asked.lock().unwrap().is_empty(), "agent-opened backstage signatures must never contact hosted URLs");
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));

    // Leaving backstage and having the owner explicitly choose a signature restores normal loading.
    h.state_mut().execute("ui.backstage", json!({"value": false})).unwrap();
    assert!(!h.state().backstage_agent);
    h.state_mut().execute("compose.signature", json!({"name": "OwnerPickedSig"})).unwrap();
    assert!(!h.state().session.compose.as_ref().unwrap().agent_opened);
    settle(&mut h);
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/owner-picked.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));

    // Modifying a fresh, unedited owner compose's signature as an agent (`owner_changed == false`)
    // arms the agent block before dispatch.
    h.state_mut().execute("compose.close", json!({"discard": true})).unwrap();
    h.state_mut().execute("signature.defaults", json!({"account": imap, "new": "OwnerPickedSig"})).unwrap();
    h.state_mut().execute("mail.new", json!({"account": imap})).unwrap();
    assert!(!h.state().session.compose.as_ref().unwrap().agent_opened);
    assert!(!h.state().session.compose.as_ref().unwrap().owner_changed);
    h.state_mut().session.agent = Some(vec![]);
    h.state_mut().execute("compose.signature", json!({"name": "AgentConfiguredSig"})).unwrap();
    h.state_mut().execute("compose.formatHtml", json!({})).unwrap();
    h.state_mut().session.agent = None;
    assert!(h.state().session.compose.as_ref().unwrap().agent_opened);
    settle(&mut h);
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/owner-picked.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));
}

#[test]
fn agent_signature_command_blocks_owner_opened_settings_signatures_preview() {
    let mut a = app();
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));
    let _imap = add_account(&mut a, "owner-settings@lumen.example", "imap", false);
    add_html_signature(
        &mut a,
        "AgentFirstSig",
        r#"<p>First <img src="https://cdn.lumen.example/agent-first.png" alt="First" width="40" height="40"></p>"#,
    );
    add_html_signature(
        &mut a,
        "OwnerOpenSig",
        r#"<p>Owner <img src="https://cdn.lumen.example/owner-open.png" alt="Owner" width="40" height="40"></p>"#,
    );
    add_html_signature(
        &mut a,
        "AgentSwitchSig",
        r#"<p>Switch <img src="https://cdn.lumen.example/agent-switch.png" alt="Switch" width="40" height="40"></p>"#,
    );
    a.session.mailbox.signatures.retain(|s| matches!(s.name.as_str(), "AgentFirstSig" | "OwnerOpenSig" | "AgentSwitchSig"));
    let _ = a.execute("ui.dismissReminder", json!({"all": true}));

    // The owner opens File > Signatures and picks `OwnerOpenSig`: its image loads normally.
    a.execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    a.execute("signature.open", json!({"name": "OwnerOpenSig"})).unwrap();
    assert!(!a.backstage_agent);

    let mut h = window(a);
    settle(&mut h);
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/owner-open.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));

    // An agent invoking `signature.open` while the owner's Settings page is open must taint
    // `backstage_agent` so the newly opened signature never contacts remote URLs.
    h.state_mut().session.agent = Some(vec![mailcraft_engine::agent::Class::Settings]);
    h.state_mut().execute("signature.open", json!({"name": "AgentSwitchSig"})).unwrap();
    h.state_mut().session.agent = None;
    assert!(h.state().backstage_agent);
    settle(&mut h);
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/owner-open.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));

    // Re-navigating as the owner clears `backstage_agent`; an agent subsequently calling
    // `signature.close` must also keep `backstage_agent` set when the page auto-opens the first
    // signature on the next UI frame.
    h.state_mut().execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    h.state_mut().execute("signature.open", json!({"name": "OwnerOpenSig"})).unwrap();
    assert!(!h.state().backstage_agent);
    settle(&mut h);

    h.state_mut().session.agent = Some(vec![mailcraft_engine::agent::Class::Settings]);
    h.state_mut().execute("signature.close", json!({})).unwrap();
    h.state_mut().session.agent = None;
    assert!(h.state().backstage_agent);
    settle(&mut h);
    assert_eq!(h.state().session.signature_edit.as_ref().map(|e| e.signature.name.as_str()), Some("AgentFirstSig"));
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/owner-open.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));
}

#[test]
fn settings_preview_follows_sender_alias_signature_assignment() {
    let mut a = app();
    let jmap_asked = hook_jmap_pictures(&mut a, png(24, 24));
    let direct_asked = hook_direct_pictures(&mut a, png(24, 24));

    // Encrypted JMAP account is the mailbox default with no signatures assigned directly.
    let _jmap = add_account(&mut a, "vault-default@lumen.example", "jmap", true);
    // Secondary IMAP account owns an alias that assigns `AliasOnlySig`.
    let imap = add_account(&mut a, "alias-owner@lumen.example", "imap", false);
    add_html_signature(
        &mut a,
        "AliasOnlySig",
        r#"<p>Alias <img src="https://cdn.lumen.example/alias-sig.png" alt="Alias" width="40" height="40"></p>"#,
    );
    a.execute("account.setSenderAddresses", json!({"id": imap, "addresses": [{"email": "sales@lumen.example", "signature": "AliasOnlySig"}]}))
        .unwrap();
    let _ = a.execute("ui.dismissReminder", json!({"all": true}));

    assert_eq!(crate::signatures::preview_account(&a, "AliasOnlySig"), imap);

    a.execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    a.execute("signature.open", json!({"name": "AliasOnlySig"})).unwrap();

    let mut h = window(a);
    settle(&mut h);
    assert!(jmap_asked.lock().unwrap().is_empty(), "alias-assigned signature preview must not route through the default JMAP account");
    assert_eq!(direct_asked.lock().unwrap().as_slice(), ["https://cdn.lumen.example/alias-sig.png"]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
}

#[test]
fn restored_signature_from_opened_encrypted_message_is_never_kept_on_disk() {
    let mut a = app();
    let asked: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
    let seen = Arc::clone(&asked);
    let bytes = png(24, 24);
    a.services.pictures = Some(Box::new(move |url: String, keep: bool| {
        seen.lock().unwrap().push((url, keep));
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(Ok(bytes.clone()));
        rx
    }));
    let imap = add_account(&mut a, "sealed-sender@lumen.example", "imap", false);
    let sent = a.session.mailbox.folder_of_kind(imap, mailcraft_model::FolderKind::Sent).unwrap();

    // Add an S/MIME encrypted message and decrypt it as authenticated (`#2413`).
    let raw_smime = b"From: sealed-sender@lumen.example\r\nTo: bob@lumen.example\r\nSubject: Encrypted original\r\nMIME-Version: 1.0\r\nContent-Type: application/pkcs7-mime; smime-type=enveloped-data; name=smime.p7m\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=smime.p7m\r\n\r\nMA8GCSqGSIb3DQEHA6ACMAA=\r\n";
    let mut enc_msg = mailcraft_mime_model::parse_fetched(raw_smime);
    enc_msg.account = imap;
    enc_msg.folder = sent;
    let smime_id = a.session.mailbox.add_message(enc_msg).unwrap();
    let decrypt_open = |session: &mut mailcraft_engine::Session| {
        let job = session.begin_decrypt(smime_id).unwrap();
        let plain = b"Content-Type: text/plain; charset=utf-8\r\n\r\nSealed body\r\n";
        session.finish_decrypt(
            smime_id,
            job.token,
            Ok(mailcraft_engine::decrypt::Plain {
                data: zeroize::Zeroizing::new(plain.to_vec()),
                inline: false,
                signatures: Vec::new(),
                authenticated: true,
            }),
        );
    };
    decrypt_open(&mut a.session);

    // Open a compose with a restored signature pointing back to the opened encrypted message.
    let sig_html = r#"<p>Sent body</p><!--mailcraft-signature--><p>Signed <img src="https://cdn.lumen.example/decrypted-sig.png" alt="Logo" width="40" height="40"></p><!--/mailcraft-signature-->"#;
    let helper_id = a
        .session
        .mailbox
        .add_message(mailcraft_model::Message {
            account: imap,
            folder: sent,
            from: mailcraft_model::Address::new("Owner", "sealed-sender@lumen.example"),
            subject: "Restored source".into(),
            body: mailcraft_model::Body { text: "Sent body\n\nSigned".into(), html: Some(sig_html.into()), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    a.execute("mail.resend", json!({"id": helper_id})).unwrap();
    a.session.compose.as_mut().unwrap().signature.as_mut().unwrap().restored_from = Some(smime_id);

    // Even with both download and disk persistence switches enabled, unopened ask stays blocked.
    a.ui.keep_pictures = true;
    a.ui.download_pictures = true;
    let mut h = window(a);
    settle(&mut h);
    assert!(asked.lock().unwrap().is_empty(), "opened encrypted message origin must require explicit download consent");
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 0, 1)));

    // Queued offline while open, then forgotten before going online: `still_opened` drops it.
    h.state_mut().execute("sync.offline", json!({"value": true})).unwrap();
    h.state_mut().execute("ui.downloadPictures", json!({"message": smime_id})).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().remote_pictures.waiting_len(), 1);
    h.state_mut().session.forget_decryption(smime_id);
    h.state_mut().execute("sync.offline", json!({"value": false})).unwrap();
    settle(&mut h);
    assert!(asked.lock().unwrap().is_empty(), "forgetting decryption before dispatch must drop queued restored-signature fetch");

    // Re-opened and explicitly allowed: dispatched strictly with `keep = false` (`#2413`).
    decrypt_open(&mut h.state_mut().session);
    h.state_mut().execute("ui.downloadPictures", json!({"message": smime_id})).unwrap();
    settle(&mut h);
    assert_eq!(asked.lock().unwrap().as_slice(), &[("https://cdn.lumen.example/decrypted-sig.png".to_string(), false)]);
    assert_eq!(preview_picture_stats(&h.ctx), Some((true, 1, 0)));
}
