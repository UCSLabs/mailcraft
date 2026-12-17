// SPDX-License-Identifier: MIT OR Apache-2.0
//! Dump every attachment of a mailbox into a spool folder plus a `manifest.jsonl`,
//! for the external full-text index pipeline (no mbox export needed).
//!
//! `cargo run --release -p mailcraft-engine --example dump_attachments -- <mailbox.mailcraft> <spool-dir>`
//!
//! Opens the mailbox read-only (the app may keep running), writes each attachment's
//! bytes as `<spool>/att-<n>.bin` and one JSON line per attachment into
//! `<spool>/manifest.jsonl`. Content kept outside the mailbox file is read from the
//! `<file>.blobs` folder by its SHA-256 name.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use mailcraft_engine::store;
use mailcraft_model::{Id, Mailbox};

fn hex(hash: &[u8; 32]) -> String {
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

fn blob_file(blobs: &Path, hash: &[u8; 32]) -> Option<PathBuf> {
    let name = hex(hash);
    Some(blobs.join(name.get(..2)?).join(&name))
}

/// The folder's path from its parents, `A/B/C`.
fn folder_path(mb: &Mailbox, by_id: &HashMap<Id, usize>, id: Id) -> String {
    let mut parts = Vec::new();
    let mut cur = Some(id);
    for _ in 0..32 {
        let Some(f) = cur.and_then(|c| by_id.get(&c).and_then(|&ix| mb.folders.get(ix))) else { break };
        parts.push(f.name.clone());
        cur = f.parent;
    }
    parts.reverse();
    parts.join("/")
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(mailbox), Some(spool)) = (args.next(), args.next()) else {
        eprintln!("usage: dump_attachments <mailbox.mailcraft> <spool-dir>");
        std::process::exit(2);
    };
    let path = Path::new(&mailbox);
    let spool = Path::new(&spool);
    std::fs::create_dir_all(spool).unwrap_or_else(|e| {
        eprintln!("{}: {e}", spool.display());
        std::process::exit(1);
    });

    let opened = match store::open(path) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("open {}: {e}", path.display());
            std::process::exit(1);
        }
    };
    if let Some(notice) = opened.notice() {
        eprintln!("warning: {}: {notice}", path.display());
    }
    let mb = opened.mailbox;
    let blobs = store::blob_dir(path);

    let folder_ix: HashMap<Id, usize> = mb.folders.iter().enumerate().map(|(ix, f)| (f.id, ix)).collect();
    let accounts: HashMap<Id, String> = mb.accounts.iter().map(|a| (a.id, a.email.clone())).collect();

    let manifest_path = spool.join("manifest.jsonl");
    let mut manifest = std::io::BufWriter::new(std::fs::File::create(&manifest_path).expect("manifest"));

    let (mut n, mut n_bytes, mut missing, mut mails) = (0u64, 0u64, 0u64, 0u64);
    for m in mb.messages.values() {
        if m.attachments.is_empty() {
            continue;
        }
        mails += 1;
        let folder = folder_path(&mb, &folder_ix, m.folder);
        let account = accounts.get(&m.account).cloned().unwrap_or_default();
        let from = if m.from.name.is_empty() { m.from.email.clone() } else { format!("{} <{}>", m.from.name, m.from.email) };
        let date = if m.received != 0 { m.received } else { m.date };
        for att in &m.attachments {
            let bytes: std::borrow::Cow<'_, [u8]> = if !att.data.is_empty() {
                std::borrow::Cow::Borrowed(att.data.as_slice())
            } else if let Some(r) = &att.kept {
                match blob_file(&blobs, &r.sha256).map(std::fs::read) {
                    Some(Ok(b)) => std::borrow::Cow::Owned(b),
                    _ => {
                        missing += 1;
                        continue;
                    }
                }
            } else {
                missing += 1;
                continue;
            };
            n += 1;
            n_bytes += bytes.len() as u64;
            let file = format!("att-{n}.bin");
            if let Err(e) = std::fs::write(spool.join(&file), &bytes) {
                eprintln!("write {file}: {e}");
                continue;
            }
            let line = serde_json::json!({
                "file": file,
                "name": att.name,
                "mime": att.mime,
                "inline": att.inline,
                "size": bytes.len(),
                "message_id": m.message_id,
                "subject": m.subject,
                "from": from,
                "date": date,
                "folder": folder,
                "account": account,
            });
            let _ = writeln!(manifest, "{line}");
            if n % 2000 == 0 {
                eprintln!("  ... {n} attachments, {} MB", n_bytes / 1_048_576);
            }
        }
    }
    eprintln!("fertig: {n} attachments ({mails} mails, {} MB, {missing} fehlend) -> {}", n_bytes / 1_048_576, spool.display());
}
