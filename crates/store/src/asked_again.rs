// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What is asked of a message's server again when a part of it is gone from the content folder
//! (#30, #3100): marks on the message alone, which the next Send/Receive goes by. The store marks
//! what it finds gone as it opens a mailbox; the engine, what it finds later (`mail.checkAgain`).

use mailcraft_model::sync::DraftState;
use mailcraft_model::{AccountKind, ContentRef, Message, ORIGINAL_TRIES};

/// Whether a server still has message `m`, of an account of `kind`, whole, to download again.
pub fn on_server(kind: Option<AccountKind>, m: &Message) -> bool {
    // Only a message whose body is here: one that is only its headers and preview is fetched
    // whole, original and all, when it is opened, and what Check again brings is taken for the
    // original alone, which would leave the preview as its body.
    held_whole(kind, m) && !m.unfetched
}

/// [`on_server`], whether or not it waits to be fetched whole. (What is kept of a draft on its server
/// says nothing against it; a message that has that and is no draft was queued to be sent.)
fn held_whole(kind: Option<AccountKind>, m: &Message) -> bool {
    let there = match kind {
        Some(AccountKind::Imap) => m.uid != 0 && m.not_downloaded == 0,
        Some(AccountKind::Microsoft | AccountKind::Jmap | AccountKind::Exchange) => {
            m.server.as_ref().is_some_and(|s| !s.gone && !s.id.is_empty()) && (m.draft || m.server_draft.is_none())
        }
        _ => false,
    };
    there && !m.incomplete && m.moving_out.is_none()
}

/// Mark `m`, of an account of `kind`, to have the bytes it came as downloaded at the next
/// Send/Receive, alone ([`Message::original_wanted`]): by its UID (IMAP) or fetched whole again,
/// keeping meanwhile all it has here. Nothing when no server has it whole, or a part was removed.
pub fn ask(kind: Option<AccountKind>, m: &mut Message) {
    if m.draft || m.parts_removed || m.original_wanted || m.refetch || !on_server(kind, m) {
        return;
    }
    m.original_wanted = true;
    if kind == Some(AccountKind::Imap) {
        m.refetch = true;
    } else {
        // Its text and files stay until the new copy comes and is taken in.
        m.attachments_on_server = m.has_attachments();
        m.unfetched = true;
    }
}

/// The original of `m`, of an account of `kind`, couldn't be read (gone from the content folder,
/// a build before #30 swept it, say): a message a server still has whole asks the server for it
/// again ([`ask`]). Either way it stays named, until a download brings the bytes it came as to
/// take its place: a look that wrongly found it gone (a drive put back later) loses nothing, and
/// a server whose copy isn't protected (one put there from its parts) never takes it away. It is
/// written from its parts meanwhile. Asked once: when what came brought none
/// ([`Message::original_asked`]), not again. Whether the server was asked.
pub fn lost(kind: Option<AccountKind>, m: &mut Message) -> bool {
    if m.draft || m.parts_removed || m.original_wanted || m.original_asked || m.refetch || given_up(m) || !on_server(kind, m) {
        log::warn!("message {}: the bytes it came as can't be read from the content folder; it is written from its parts", m.id);
        return false;
    }
    ask(kind, m);
    true
}

/// The text, HTML or a file of `m`, of an account of `kind`, is surely gone from the content
/// folder (#3100): a message a server still has whole is fetched whole again, files and all, as
/// one that is only its headers and preview is ([`Message::unfetched`], #143 and #653, an IMAP
/// message by its UID too): within the account's Mail to keep offline at its next downloads,
/// older mail once it is opened. (Not as Check again asks for an IMAP message's original,
/// [`ask`], whose download leaves its files as they are.) It reads as unavailable meanwhile. One
/// no server has whole (a part removed here, a local one), or already being asked for otherwise,
/// stays as it is. So does a draft changed here since its server had it ([`changed_here`]), unless
/// its words went with the files (`gone` says which did): the words the server has, earlier ones,
/// are then all there are, and are asked for alone ([`wants_words`]). One whose original its own
/// server is asked for alone ([`lost`], Check again) is asked for whole instead, which brings the
/// original too: what is taken for the original alone would leave its text and files missing. Each
/// is named in the log, by its id alone. Whether the server was asked.
pub fn content_lost(kind: Option<AccountKind>, m: &mut Message, gone: impl Fn(&ContentRef) -> bool) -> bool {
    let changed = m.draft && changed_here(m);
    let original_alone = m.original_wanted && asked_of_own(kind, m);
    let asked_otherwise = (m.original_wanted || m.refetch || m.unfetched) && !original_alone;
    if (changed && !words_gone(m, gone)) || m.parts_removed || asked_otherwise || !held_whole(kind, m) {
        log::warn!("message {}: its text or a file is missing from the content folder, and no server is asked for it again", m.id);
        return false;
    }
    (m.original_wanted, m.refetch) = (false, false);
    m.attachments_on_server = m.has_attachments();
    m.unfetched = true;
    if changed {
        m.server_draft.get_or_insert_with(Default::default).earlier = true;
    }
    log::warn!("message {}: its text or a file is missing from the content folder; it is downloaded again from its server", m.id);
    true
}

/// Whether `m` came from its server as it is here: what is written here has no header lines of its own.
pub fn came(m: &Message) -> bool {
    m.hops_kept || !m.headers.is_empty() || !m.header_block.is_empty()
}

/// Whether the draft `m` has changes its server hasn't: they wait to go up, the server refused them,
/// or it was saved here in an account whose drafts don't go up (no saves are counted there), which
/// leaves it without the header lines it came with.
fn changed_here(m: &Message) -> bool {
    let sd = m.server_draft.as_ref();
    let refused = |was: &DraftState| {
        let same_files = was.attachments.iter().map(|a| &a.name).eq(m.attachments.iter().map(|a| &a.name));
        !same_files || (&was.subject, &was.to, &was.cc, &was.bcc) != (&m.subject, &m.to, &m.cc, &m.bcc)
    };
    sd.is_some_and(|sd| sd.pending || (sd.saves > 0 && sd.synced.as_ref().is_some_and(refused))) || (!came(m) && sd.is_none_or(|sd| sd.saves == 0))
}

/// Whether the draft `m`, changed here, waits for its server's words alone ([`content_lost`]): the
/// rest of it is its owner's, and stays.
pub fn wants_words(m: &Message) -> bool {
    m.draft && m.unfetched && m.server_draft.as_ref().is_some_and(|sd| sd.earlier) && changed_here(m)
}

/// No words come for the draft `m` ([`wants_words`]): its server has it no more, or another version
/// that is kept beside it, or its own can be read again (`Session::words_back`).
pub fn no_words_come(m: &mut Message) {
    if wants_words(m) {
        (m.unfetched, m.not_downloaded, m.attachments_on_server) = (false, 0, false);
        if let Some(sd) = m.server_draft.as_mut() {
            sd.earlier = false;
        }
    }
}

/// Whether `m` has its text or its HTML in memory.
pub fn words_here(m: &Message) -> bool {
    m.body.html.is_some() || !(m.body.text.is_empty() || m.body.text == crate::store_placeholder())
}

/// Whether nothing of what `m` says can be read any more: its text and its HTML are gone, or the one
/// it has is.
fn words_gone(m: &Message, gone: impl Fn(&ContentRef) -> bool) -> bool {
    let Some(kept) = m.kept.as_deref() else { return false };
    let no_text = (m.body.text.is_empty() || m.body.text == crate::store_placeholder()) && kept.text.is_none_or(|r| gone(&r));
    let no_html = m.body.html.is_none() && kept.html.is_none_or(|r| gone(&r));
    (kept.text.is_some() || kept.html.is_some()) && no_text && no_html
}

/// Whether the bytes `m` came as are asked for no more (#30): refused too often, too large to
/// take here ([`Message::original_tries`]), or no room for them here until there is
/// ([`Message::original_no_room`], which a caller with the mailbox looks at).
pub fn given_up(m: &Message) -> bool {
    m.original_tries >= ORIGINAL_TRIES || m.original_no_room > 0
}

/// Whether the ask for the bytes `m` came as goes to its own account's server (of `kind`), which
/// has it: by its UID there (IMAP), or fetched whole from there.
pub fn asked_of_own(kind: Option<AccountKind>, m: &Message) -> bool {
    match kind {
        Some(AccountKind::Imap) => m.refetch && m.uid != 0,
        Some(AccountKind::Microsoft | AccountKind::Jmap | AccountKind::Exchange) => {
            m.unfetched && m.server.as_ref().is_some_and(|s| !s.gone && !s.id.is_empty())
        }
        _ => false,
    }
}
