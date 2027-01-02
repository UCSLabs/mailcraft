// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The public folders of an Exchange server account's organisation (#1263): the calendars and
//! address books in them, listed for the owner to pick from, and the ones picked, read.
//!
//! Both go with the owner's own sign-in to the account's own server, as the rest of a run does:
//! the server answers only what the owner may see. Nothing is written: a public calendar or
//! address book is read-only here, whatever the server would let the owner do.
//!
//! **The listing** walks the tree from `publicfoldersroot` one level at a time (`FindFolder`,
//! `Shallow`: a server need not allow a deep search of the public folders), within caps on the
//! folders looked at, the depth and the requests, and keeps the calendars and the address books
//! with the names of the folders they lie in. It is made only when the owner asks for it.
//!
//! **A calendar picked** is read as one of the account's own is: its events in the stretch asked
//! for, beside the account's own, so that it is kept and removed with them. **An address book
//! picked** is read whole beside the account's own, and what its listing leaves out is confirmed
//! the way theirs is ([`Run::read_book_into`]).
//!
//! Where discovery gave a route for the public folders (Autodiscover's `PublicFolderInformation`,
//! or the address of the folder itself), the requests carry it as routing headers
//! (`X-AnchorMailbox`, `X-PublicFolderMailbox`); where none was found they carry none, and an
//! organisation's own Exchange Server sends such a request on to the public folder mailbox that
//! has the folder.

use std::borrow::Borrow;
use std::collections::VecDeque;
use std::sync::Arc;

use mailcraft_model::contact_sync::{FolderOwner, RemoteContactFolder};
use mailcraft_model::remote::{EventsDownload, RemoteCalendar};
use mailcraft_model::sync::{EwsDirectoryRequest, EwsDirectoryResult};
use mailcraft_model::{MAX_PUBLIC_FOLDERS, MAX_PUBLIC_LISTING, MAX_PUBLIC_NAME, PublicFolder, PublicFolderKind, Rights};

use crate::directory_run::{BookLeft, ContactsRoom, CutCalendar, EventsRoom};
use crate::error::ResponseCode;
use crate::folder::{DistinguishedFolder, FindFolder, FolderId, FolderInfo};
use crate::http::HttpExchange;
use crate::run::{Asked, Run};

/// Most folders a listing looks at, how deep it goes, and how many requests it makes.
const MAX_LOOKED_AT: usize = 2_000;
const MAX_DEPTH: usize = 8;
/// (What this counts is one `FindFolder` asked of the transport — a resend the transport makes of
/// that same body while it re-signs itself (NTLM with `Persistent-Auth: false`) is that one call
/// going through, not a new one; the walk's own re-asks of another folder are.)
const MAX_REQUESTS: usize = 200;
/// Folders asked for in one page.
const PAGE: u32 = 200;
/// What a calendar or an address book is called whose folder has no name.
const UNNAMED: &str = "Public folder";
/// The group public calendars are listed in.
const GROUP: &str = mailcraft_model::PUBLIC_GROUP;

/// What a folder of `class` is, when it is one a listing keeps.
pub(crate) fn kind_of(class: &str) -> Option<PublicFolderKind> {
    let class = class.trim();
    let is = |base: &str| {
        class.len() >= base.len()
            && class.get(..base.len()).is_some_and(|start| start.eq_ignore_ascii_case(base))
            && class.get(base.len()..).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    if is("IPF.Appointment") {
        Some(PublicFolderKind::Calendar)
    } else if is("IPF.Contact") {
        Some(PublicFolderKind::Contacts)
    } else {
        None
    }
}

/// A folder's name as it is shown: one line, never empty.
pub(crate) fn clean_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() { UNNAMED.to_owned() } else { cleaned.to_owned() }
}

/// A folder's name with the names of the folders it lies in (`path`, outermost first, each as
/// [`clean_name`] says it): one line, capped. The name of the folder itself is what the owner
/// picks by, so it is the last thing the cap takes away: two calendars in long-winded folders
/// otherwise get the same cut-off label (#1365 review). The folders are kept apart until the
/// label is made — a slash is a character a folder's name may hold, and splitting the joined
/// label on it would cut a name in two and give two folders one label (#1270 review).
pub(crate) fn path_label<S: Borrow<str>>(path: &[S], name: &str) -> String {
    let name = clean_name(name);
    if path.is_empty() {
        return name.chars().take(MAX_PUBLIC_NAME).collect::<String>().trim_end().to_owned();
    }
    let whole = format!("{} / {name}", path.join(" / "));
    if whole.chars().count() <= MAX_PUBLIC_NAME {
        return whole;
    }
    let leaf: String = name.chars().take(MAX_PUBLIC_NAME).collect::<String>().trim_end().to_owned();
    let room = MAX_PUBLIC_NAME.saturating_sub(leaf.chars().count().saturating_add(3));
    // (The folders nearest the leaf are what tell two of one name apart — two "Holidays" under one
    // long ancestor read as the same calendar when the cap keeps the ancestor and drops the
    // parents. So the cap drops whole folders from the far end, the nearest first kept
    // (#1365 review).)
    let mut head = String::new();
    for seg in path.iter().rev() {
        let seg: &str = seg.borrow();
        let need = seg.chars().count().saturating_add(if head.is_empty() { 0 } else { 3 });
        if head.chars().count().saturating_add(need) > room {
            break;
        }
        head = if head.is_empty() { seg.to_owned() } else { format!("{seg} / {head}") };
    }
    // (When not even the nearest folder fits, its end is what is kept: two folders whose names
    // share a long start and differ at the end would otherwise both lose it, and the picker would
    // show one label for two folders (#1270 review).)
    if head.is_empty()
        && room > 1
        && let Some(nearest) = path.last()
    {
        let tail: Vec<char> = nearest.borrow().chars().rev().take(room.saturating_sub(1)).collect();
        head = format!("…{}", tail.into_iter().rev().collect::<String>());
    }
    if head.is_empty() { leaf } else { format!("{head} / {leaf}") }
}

/// The stable mark of a listing row's whole path: shown behind a label when no cut of the
/// path puts what tells two rows apart inside the bound (#1270 review round 19 follow-up).
/// Each component's length is hashed before its characters, so a folder named "A / B" and a
/// folder "A" holding a folder "B" — one text, two paths — carry different marks
/// (#1270 review round 20 follow-up).
fn path_mark<S: Borrow<str>>(parts: &[S]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        let part: &str = part.borrow();
        for b in (part.chars().count() as u64).to_le_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x100_0000_01b3);
        }
        for c in part.chars() {
            for b in u32::from(c).to_le_bytes() {
                hash ^= u64::from(b);
                hash = hash.wrapping_mul(0x100_0000_01b3);
            }
        }
    }
    format!("{hash:016x}")
}

/// The whole path of a listing row, capped like [`path_label`]: the last thing a label can be
/// when a shortened one reads the same for two folders. Two parents that differ only at their
/// far ends — `A` + two hundred `x` + `/Operations` and `B` + two hundred `x` + `/Operations` —
/// get one cut-off label between them; the whole path tells them apart, and only a folder the
/// server named twice under one parent shares even that (#1270 review). The cap is what the
/// result validator accepts: a longer label would have the whole listing thrown away. A path
/// past it keeps its beginning and its end around an ellipsis — a shortened label collides only
/// where the cut dropped what differs, and what [`path_label`] drops lies toward the path's
/// start, which this keeps. A difference in the middle this cap drops is what [`distinct_labels`]
/// puts back (#1270 review).
fn whole_path_label<S: Borrow<str>>(path: &[S], name: &str) -> String {
    let whole = if path.is_empty() { name.to_owned() } else { format!("{} / {name}", path.join(" / ")) };
    if whole.chars().count() <= MAX_PUBLIC_NAME {
        return whole;
    }
    let chars: Vec<char> = whole.chars().collect();
    let head = MAX_PUBLIC_NAME / 2;
    let tail = chars.len().saturating_sub(MAX_PUBLIC_NAME.saturating_sub(head).saturating_sub(1));
    let mut label: String = chars.get(..head).unwrap_or(&chars).iter().collect();
    label.push('…');
    if let Some(rest) = chars.get(tail..) {
        label.extend(rest.iter());
    }
    label
}

/// Listing rows whose labels read the same get the whole path behind their own: a capped label
/// can hide what tells two deep folders apart, and the picker shows nothing else (#1270
/// review). A difference behind what the bound drops at both ends — under a shared ancestor
/// longer than the bound — gets a stable mark of the path; rows whose whole paths are the same
/// are folders the server named twice under one parent — no label could tell them apart, and
/// they keep the one they have.
fn distinct_labels<S: Borrow<str> + Clone + PartialEq>(found: &mut [PublicFolder], paths: &[(Vec<S>, S)]) {
    let mut counts: std::collections::HashMap<String, usize> = Default::default();
    for row in found.iter() {
        let count = counts.entry(row.name.clone()).or_default();
        *count = count.saturating_add(1);
    }
    if counts.values().all(|n| *n <= 1) {
        return;
    }
    for (row, (path, name)) in found.iter_mut().zip(paths.iter()) {
        if counts.get(row.name.as_str()).is_some_and(|n| *n > 1) {
            row.name = whole_path_label(path, name.borrow());
        }
    }
    // (The whole path's cap drops its middle — and two parents can differ only there, so the
    // fallback still gives them one label. Put the difference back: a row's label keeps its
    // path up to the character where it first parts from every other row sharing the label,
    // an ellipsis, and as much of the end as the bound leaves. The differing character then
    // stands inside every label of the group, so no two of them read alike. Rows whose whole
    // paths are identical — a server that named a folder twice under one parent — keep the
    // one label no label could tell apart (#1270 review round 19).)
    // (The whole path keeps its component boundaries: a folder named "A / B" and a folder "A"
    // holding a folder "B" join to one text, yet they are two paths the server answered, and
    // only the components tell them apart (#1270 review round 20 follow-up).)
    let wholes: Vec<Vec<S>> = paths
        .iter()
        .map(|(path, name)| {
            let mut parts = path.clone();
            parts.push(name.clone());
            parts
        })
        .collect();
    let mut groups: std::collections::HashMap<String, Vec<usize>> = Default::default();
    for (i, row) in found.iter().enumerate() {
        groups.entry(row.name.clone()).or_default().push(i);
    }
    // (The whole path is joined out of its components for the rows sharing a label alone: the
    // cuts below only ever reach those, and a big listing of one-name folders would else build
    // a full path for every row (#1270 review).)
    let shared: std::collections::HashSet<usize> = groups.values().filter(|rows| rows.len() > 1).flatten().copied().collect();
    let flats: Vec<Option<Vec<char>>> =
        wholes.iter().enumerate().map(|(i, parts)| shared.contains(&i).then(|| parts.join(" / ").chars().collect())).collect();
    for rows in groups.values() {
        if rows.len() < 2 {
            continue;
        }
        for (k, &i) in rows.iter().enumerate() {
            let own: &[char] = flats.get(i).and_then(Option::as_deref).unwrap_or(&[]);
            // (Only a path the cap had to cut can lose its difference in the middle.)
            if own.len() <= MAX_PUBLIC_NAME {
                continue;
            }
            let mut keep = 0usize;
            for (j, &o) in rows.iter().enumerate() {
                if j == k {
                    continue;
                }
                let other: &[char] = flats.get(o).and_then(Option::as_deref).unwrap_or(&[]);
                // (Compared up to the label's bound only: a difference past it can't stand in
                // any label, and the pair that parts beyond the bound belongs to the mark pass
                // below — scanning the shared 8 KiB ancestor for every pair of its rows buys
                // nothing (#1270 review round 26).)
                if let Some(d) = own.iter().zip(other.iter()).take(MAX_PUBLIC_NAME).position(|(a, b)| a != b) {
                    keep = keep.max(d.saturating_add(1));
                }
            }
            if keep == 0 || keep >= MAX_PUBLIC_NAME {
                continue;
            }
            let head = keep.max(MAX_PUBLIC_NAME / 2).min(MAX_PUBLIC_NAME.saturating_sub(1));
            let tail = own.len().saturating_sub(MAX_PUBLIC_NAME.saturating_sub(head).saturating_sub(1));
            let mut label: String = own.get(..head).unwrap_or(own).iter().collect();
            label.push('…');
            if let Some(rest) = own.get(tail..) {
                label.extend(rest.iter());
            }
            if let Some(row) = found.get_mut(i) {
                row.name = label;
            }
        }
    }
    // (What no cut of the path can show — a difference behind what the bound drops at both
    // ends, as under a shared ancestor longer than the bound — a stable mark tells apart:
    // rows sharing a label behind different whole paths get the mark of their path appended,
    // inside the bound, and the marks are checked against all labels: a server can name a
    // folder with what another row's marked label looks like, and every row of that collision
    // gets its own path's mark too. The check runs until no label stands behind two different
    // paths or the mark has grown to its bound. Rows whose whole paths are the same — a
    // server that named a folder twice under one parent — carry the same mark and keep the one
    // label no label could tell apart (#1270 review round 19 follow-up, round 20).)
    let marks: Vec<String> = wholes.iter().map(|w| path_mark(w)).collect();
    let bases: Vec<String> = found.iter().map(|row| row.name.clone()).collect();
    let mut width = 8usize;
    let mut marked: std::collections::HashSet<usize> = Default::default();
    loop {
        let mut groups: std::collections::HashMap<String, Vec<usize>> = Default::default();
        for (i, row) in found.iter().enumerate() {
            groups.entry(row.name.clone()).or_default().push(i);
        }
        let mut collided: Vec<usize> = Vec::new();
        for rows in groups.values() {
            if rows.len() < 2 {
                continue;
            }
            if rows.iter().any(|&i| rows.first().is_some_and(|&first| wholes.get(i) != wholes.get(first))) {
                collided.extend(rows.iter().copied());
            }
        }
        if collided.is_empty() {
            break;
        }
        // (A row that already carries a mark of this width stands as it is — re-marking hands
        // it the same text again; the rows a collision newly drew in take their own mark. When
        // a pass added nobody, the mark grows once more, and the answer the grown pass leaves
        // is checked like every other: a server can name a folder with what the wider mark
        // looks like too. Only when the mark stands at its bound and every row of a collision
        // carries it does the loop rest — the paths behind that collision are then the same
        // path twice, which no mark of it can tell apart (#1270 review round 20 follow-up).)
        let fresh: Vec<usize> = collided.iter().copied().filter(|i| !marked.contains(i)).collect();
        let to_mark: Vec<usize> = if !fresh.is_empty() {
            fresh
        } else if width < 16 {
            width = width.saturating_mul(2);
            collided
        } else {
            break;
        };
        for i in to_mark {
            marked.insert(i);
            let Some(mark) = marks.get(i).and_then(|m| m.get(..width)) else { continue };
            let suffix = format!(" #{mark}");
            let bound = MAX_PUBLIC_NAME.saturating_sub(suffix.chars().count());
            let base: String = bases.get(i).map(|b| b.chars().take(bound).collect()).unwrap_or_default();
            if let Some(row) = found.get_mut(i) {
                row.name = format!("{base}{suffix}");
            }
        }
    }
}

/// Whether the run reads what the folder `picked` holds: a calendar always, an address book when it
/// reads contacts at all.
pub(crate) fn is_read(request: &EwsDirectoryRequest, picked: &PublicFolder) -> bool {
    picked.kind == PublicFolderKind::Calendar || request.contacts
}

/// What a folder shown is to the readers: its id, its name as the owner picked it, and no right but
/// to read.
fn shown_folder(id: FolderId, picked: &PublicFolder) -> FolderInfo {
    FolderInfo {
        id,
        change_key: None,
        display_name: path_label::<String>(&[], &picked.name),
        total_count: None,
        unread_count: None,
        child_folder_count: None,
        class: String::new(),
        rights: Rights::Read,
    }
}

/// The run ended, or gave up on the public folders, with calendars picked there that it may not
/// have read: the result says so, or the days would count as read for them too (#3184 review).
pub(crate) fn picks_unread(request: &EwsDirectoryRequest, out: &mut EwsDirectoryResult) {
    out.public_unread |= request.public.iter().any(|p| p.kind == PublicFolderKind::Calendar);
}

impl<E: HttpExchange> Run<'_, E> {
    /// The public folders' part of a directory run: the listing, when the owner asked for it, then
    /// the ones picked are read.
    pub(crate) async fn public_folders(
        &mut self,
        request: &EwsDirectoryRequest,
        out: &mut EwsDirectoryResult,
        events: &mut EventsRoom,
        contacts: &mut ContactsRoom,
        unlisted_own: &[String],
    ) -> Result<(), Asked> {
        let noted = self.exchange.sign_in_noted();
        let own_well = out.errors.is_empty();
        out.own_whole = own_well;
        self.exchange.isolate_sign_in(true);
        let read = self.public_parts(request, out, events, contacts, unlisted_own).await;
        self.exchange.isolate_sign_in(false);
        self.route = None;
        self.routes.clear();
        match read {
            // (The sign-in was taken by this run already, so the refusal is the public folders'
            // own, as it is for their listing below: the account's sign-in stands, and the rest of
            // the run goes on. No further one is asked for: each would be a refused sign-in more.)
            Err(Asked::Stop(crate::run::Stop::Auth)) if self.answered => {
                if !noted {
                    self.exchange.forget_sign_in_trouble();
                }
                picks_unread(request, out);
                out.errors.push("Couldn't read the public folders shown: the server turned the sign-in down for them".to_owned());
                Ok(())
            }
            // (What went wrong is the public folders' alone. Not said of a refused sign-in: that
            // one isn't to be tried again for every other month looked at. Nor of a run asked for the
            // listing, whose refused sign-in comes this way too (#3184 review).)
            Ok(()) => {
                out.public_only = own_well && !out.errors.is_empty() && !request.browse_public;
                Ok(())
            }
            other => other,
        }
    }

    /// [`Run::public_folders`]: the listing and what the picked folders hold, as far as they come.
    async fn public_parts(
        &mut self,
        request: &EwsDirectoryRequest,
        out: &mut EwsDirectoryResult,
        events: &mut EventsRoom,
        contacts: &mut ContactsRoom,
        unlisted_own: &[String],
    ) -> Result<(), Asked> {
        // (Where requests about the public folders go, when the server says. A listing that
        // couldn't learn it leaves the picks asked without the fields, not asked for it again.)
        let mut hierarchy = None;
        // (The listing the owner asked for comes first: a picked folder that keeps ending the run
        // would otherwise leave it asked for and never made.)
        if request.browse_public {
            // (A refusal of theirs, once this run's sign-in was taken — by the account's own
            // folders, or by a page of the hierarchy itself — is theirs alone: it fails the
            // listing, and neither forgets the password nor stops the rest of the run. Whether it
            // was taken is asked when the refusal comes, so the hierarchy's own answers count; a
            // run whose first request is turned down has no such word, and that refusal stays the
            // sign-in's (CodeRabbit on #1270). What the transport noted of a sign-in it couldn't
            // have before them stays.)
            let noted = self.exchange.sign_in_noted();
            out.public_browsed = true;
            out.public_browse_token = request.browse_token;
            let listed = match self.hierarchy_route(request).await {
                Ok(route) => {
                    self.route.clone_from(&route);
                    hierarchy = route;
                    let listed = self.list_public().await;
                    self.route = None;
                    listed
                }
                Err(stop) => Err(stop),
            };
            match listed {
                Err(Asked::Stop(crate::run::Stop::Auth)) if self.answered => {
                    // (The transport's own word of a sign-in it couldn't have goes with the
                    // refusal: the run's result must not say it, CodeRabbit on #1270.)
                    if !noted {
                        self.exchange.forget_sign_in_trouble();
                    }
                    out.errors.push("Couldn't list the public folders: the server turned the sign-in down for them".to_owned());
                }
                Ok((listing, cut)) => {
                    out.public_partial = cut;
                    out.public_listing = Some(listing);
                }
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => out.errors.push("Couldn't list the public folders: the server may have none, or not let this account see them".to_owned()),
            }
        } else if request.public.iter().any(|p| is_read(request, p)) {
            hierarchy = self.hierarchy_route(request).await?;
        }
        self.content_routes(request, hierarchy).await?;
        self.read_public(request, out, events, unlisted_own).await?;
        self.read_public_books(request, out, contacts).await
    }

    /// The calendars and address books in the public folders, as far as the caps go, and whether
    /// the caps cut the walk short with folders still unlooked at.
    pub(crate) async fn list_public(&mut self) -> Result<(Vec<PublicFolder>, bool), Asked> {
        self.send_cap = self.sends.saturating_add(MAX_REQUESTS);
        let walked = self.walk_public().await;
        self.send_cap = usize::MAX;
        walked
    }

    async fn walk_public(&mut self) -> Result<(Vec<PublicFolder>, bool), Asked> {
        let mut found: Vec<PublicFolder> = Vec::new();
        // (The whole path and name behind each listed row, kept so a label two rows share can be
        // rebuilt from enough of the path to tell them apart (#1270 review). The names stand
        // behind an `Arc` each: the walk hands a folder's whole path to every child it queues
        // and to every row that keeps one, and copies of the ancestors would multiply what the
        // server itself named — one long name held by two thousand queue entries is the server's
        // bytes times two thousand, not times one (#1270 review round 25).)
        let mut paths: Vec<(Vec<Arc<str>>, Arc<str>)> = Vec::new();
        let mut queue: VecDeque<(Option<FolderId>, Vec<Arc<str>>, usize)> = VecDeque::from([(None, Vec::new(), 0)]);
        let (mut looked_at, mut cut) = (0usize, false);
        while let Some((parent, path, depth)) = queue.pop_front() {
            // (Each page begins with the folder the one before ended with: when it begins with
            // another, the list moved in between, whatever the count says (CodeRabbit on #3243).)
            let mut so_far = crate::folder::ListedSoFar::default();
            // (The folders this parent's pages named: one named twice says the order moved
            // between the requests and whoever moved up was stepped over — the listing keeps the
            // one row and says it isn't the whole tree (#1270 review).)
            let mut named: std::collections::HashSet<String> = std::collections::HashSet::new();
            loop {
                // (Before every one request, the paging of one folder included: a server of pages
                // that list nothing to look at spends neither budget and would ask without end.)
                // (Counted by what was sent: a page asked again of a busy server counts again.)
                if self.sends >= self.send_cap || looked_at >= MAX_LOOKED_AT {
                    // (Work is still queued or a page is still open: what comes next waits for a
                    // later listing, and this one says so — an empty answer would otherwise read
                    // as a public-folder tree with nothing in it (#1365 review).)
                    distinct_labels(&mut found, &paths);
                    return Ok((found, true));
                }
                let offset = so_far.offset;
                let find = match &parent {
                    None => FindFolder::new(DistinguishedFolder::PublicFoldersRoot, false, offset, PAGE),
                    Some(id) => FindFolder::below(id, offset, PAGE),
                };
                let page = match self.ask(&find.element(), &|reply| find.answer(reply)).await {
                    Ok(page) => page,
                    // (The last request allowed brought no page: what was found stands — with
                    // its labels finalized like every other exit's, or the picker would show
                    // indistinguishable rows depending on how the last request ended (#1270
                    // review).)
                    Err(Asked::Bad | Asked::Code(_)) if self.sends >= self.send_cap => {
                        distinct_labels(&mut found, &paths);
                        return Ok((found, true));
                    }
                    // (A folder below the top that the owner may not look into is passed over.
                    // One that answered some pages and stops mid-way leaves what the pages after
                    // would have brought unseen: the listing isn't the whole tree, and says so
                    // (#1365 review).)
                    Err(Asked::Code(ResponseCode::AccessDenied | ResponseCode::FolderNotFound)) if parent.is_some() => {
                        if offset > 0 {
                            cut = true;
                        }
                        break;
                    }
                    Err(other) => return Err(other),
                };
                // (What the server listed, entries it wouldn't take included: that is what its
                // offset moves by, and whether the page moved at all — the kept ones can be none
                // of a page that went on.)
                let moved = page.listed;
                let again = so_far.begins_again(&page);
                // (A folder that couldn't be read, a count that isn't one, that isn't said with nothing
                // else either, that changes between the pages or that isn't where they end: the folders
                // found stay, the tree isn't whole (#1270 review).)
                cut |= page.holds_back(&mut so_far);
                for folder in page.folders.into_iter().skip(usize::from(again)) {
                    if !named.insert(folder.id.as_str().to_owned()) {
                        cut = true;
                        continue;
                    }
                    if looked_at >= MAX_LOOKED_AT {
                        // (The page held more entries than the budget took: what they were stays
                        // unseen, so this listing says it is not the whole tree.)
                        cut = true;
                        break;
                    }
                    looked_at = looked_at.saturating_add(1);
                    let shown: Arc<str> = Arc::from(clean_name(&folder.display_name));
                    let name = path_label(&path, shown.as_ref());
                    let mut below = path.clone();
                    below.push(shown.clone());
                    if let Some(kind) = kind_of(&folder.class)
                        && !found.iter().any(|have| have.id == folder.id.as_str())
                    {
                        // (An id that could never be kept as a pick takes no place in the
                        // listing from one that can (#1270 review).)
                        if found.len() < MAX_PUBLIC_LISTING && mailcraft_model::sync::ews_pick_ok(folder.id.as_str()) {
                            found.push(PublicFolder { id: folder.id.as_str().to_owned(), name, kind });
                            paths.push((path.clone(), shown));
                        } else {
                            // (A calendar or book the result cap won't take: the tree holds more
                            // than the listing shows, and says so (#1365 review).)
                            cut = true;
                        }
                    }
                    // (A server that doesn't say how many folders lie in one is asked.)
                    let has_more = folder.child_folder_count.is_none_or(|count| count > 0);
                    if has_more {
                        if depth.saturating_add(1) >= MAX_DEPTH {
                            // (Children the depth cap won't let the walk reach: an empty listing
                            // would otherwise read as a tree with nothing in it (#1365 review).)
                            cut = true;
                        } else if looked_at < MAX_LOOKED_AT {
                            queue.push_back((Some(folder.id), below, depth.saturating_add(1)));
                        } else {
                            // (Its children wait for a later listing even when this folder was the
                            // last in the queue — the walk was cut, whatever follows it here.)
                            cut = true;
                        }
                    }
                }
                if page.last || moved == 0 {
                    // (A page that listed nothing while the server doesn't report the end: the
                    // walk can't move past it, and what waits beyond stays unseen — the listing
                    // isn't the whole tree (#1270 review).)
                    if moved == 0 && !page.last {
                        cut = true;
                    }
                    break;
                }
                if looked_at >= MAX_LOOKED_AT {
                    // (The folder's pages go on and the budget won't have them.)
                    cut = true;
                    break;
                }
            }
        }
        distinct_labels(&mut found, &paths);
        Ok((found, cut))
    }

    /// The public calendars the owner picked, beside the account's own. Where the account's own
    /// list couldn't be read, they stand in one of theirs that never says it is whole.
    async fn read_public(
        &mut self,
        request: &EwsDirectoryRequest,
        out: &mut EwsDirectoryResult,
        events: &mut EventsRoom,
        // The account's own calendars the capped list left out, by their ids (#1270 review).
        unlisted_own: &[String],
    ) -> Result<(), Asked> {
        let mut late_cals = 0usize;
        // (Each picked calendar gets a share of the events left, so a full one can't leave the
        // later picks unread for good; what the others leave goes to those cut short.)
        let mut calendars_left = request.public.iter().take(MAX_PUBLIC_FOLDERS).filter(|p| p.kind == PublicFolderKind::Calendar).count();
        let mut cut_calendars: Vec<CutCalendar> = Vec::new();
        for picked in request.public.iter().take(MAX_PUBLIC_FOLDERS).filter(|p| p.kind == PublicFolderKind::Calendar) {
            self.route = self.routes.get(&picked.id).cloned();
            let Some(id) = FolderId::new(&picked.id) else { continue };
            let folder = shown_folder(id, picked);
            let name = folder.display_name.clone();
            // (The owner picked this calendar: its read-only descriptor doesn't wait for
            // the account's own list to come — a list of public calendars alone says what
            // it holds and never claims to be the account's whole (#1270 review).)
            if out.calendars.is_none() {
                out.calendars =
                    Some(mailcraft_model::remote::CalendarsDownload { account: request.account, email: request.email.clone(), ..Default::default() });
            }
            let Some(list) = out.calendars.as_mut() else { continue };
            // (A server that hands out one folder id twice - this pick's id standing for
            // one of the account's own calendars too, including one the capped list left
            // out: taking the pick would put a second descriptor under the own one's id,
            // and the engine, which keeps the own descriptor, would take the public
            // download for that calendar's - turning the owner's own calendar read-only
            // and dropping the appointments a public download of that id doesn't hold.
            // The pick is refused, the list says it isn't whole, and the calendar
            // inventory stays held (#1365 review, #1270 review).)
            if list.calendars.iter().any(|cal| cal.id == picked.id && cal.group != GROUP) || unlisted_own.iter().any(|own| own == &picked.id) {
                list.complete = false;
                out.errors.push("Couldn't read a calendar in the public folders: its id stands for one of the account's own calendars".to_owned());
                continue;
            }
            list.calendars.push(RemoteCalendar { id: picked.id.clone(), name, group: GROUP.to_owned(), rights: Rights::Read, ..Default::default() });
            // (A stretch of their own, around today: `public_from..public_to`.)
            // (Not said is (0, 0): the epoch and days before it are days like any other.)
            let (from, to) =
                if request.public_to > request.public_from { (request.public_from, request.public_to) } else { (request.from, request.to) };
            let to = to.max(from.saturating_add(1));
            // (The series expected in the stretch, as the account's own calendars are read:
            // a series the listing no longer holds is then asked about by id and, gone on
            // the server, taken away here — a complete window alone would keep its
            // occurrences turning up.)
            // (Only a public row's ask: an ordinary calendar answering to the same
            // server id keeps its own series, and this read must not ask them against
            // the public stretch (#1270 review).)
            let known: &[String] = request
                .series
                .iter()
                .find(|ask| ask.calendar == picked.id && mailcraft_model::is_public_group(&ask.group))
                .map(|ask| ask.series.as_slice())
                .unwrap_or_default();
            if events.spent() {
                // (The run holds as many events of picked calendars as one run may, and
                // the ones before took them: this one waits for the next run. The result says
                // so, and no download takes anything for gone (#1270 review).)
                out.public_unread = true;
                late_cals = late_cals.saturating_add(1);
                continue;
            }
            let mut share = events.share(calendars_left);
            calendars_left = calendars_left.saturating_sub(1);
            let short = || CutCalendar { folder: folder.clone(), calendar: picked.id.clone(), group: GROUP.to_owned(), from, to, plain: true };
            if share.spent() {
                cut_calendars.push(short());
                continue;
            }
            match self.read_events(&folder, &picked.id, from, to, true, known, &mut share).await {
                Ok(download) => {
                    events.take(&download.events);
                    if !download.complete && share.spent() {
                        cut_calendars.push(short());
                    }
                    out.events.push(EventsDownload { account: request.account, email: request.email.clone(), group: GROUP.to_owned(), ..download });
                }
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                // (Its events stay as they were: there is no download to say otherwise.
                // The list of the account's own calendars is none the less whole for it:
                // one the server no longer lists goes (#3184 review).)
                Err(_) => {
                    out.public_unread = true;
                    out.errors.push("Couldn't read a calendar in the public folders: it may be gone, or not shared with you any more".to_owned());
                }
            }
        }
        // (The owner picked them and sees nothing without this: calendars the event room left
        // for the next run are said, as a failed read is (#1270 review).)
        self.read_calendars_again(request, out, events, &cut_calendars).await?;
        // (One that got no read at all, or still only part of one, waits too.)
        let unread_cals =
            cut_calendars.iter().filter(|c| !out.events.iter().any(|d| d.group == GROUP && d.calendar == c.calendar && d.complete)).count();
        // (A download the reader left incomplete without hitting a limit — an item that came back
        // under another id, say — is no capacity wait and gets no retry: the calendar still isn't
        // whole, and the owner hears what the reader said rather than a limit that wasn't hit
        // (#1270 review).)
        let stalled_cals =
            out.events.iter().filter(|d| d.group == GROUP && !d.complete && !cut_calendars.iter().any(|c| c.calendar == d.calendar)).count();
        out.public_unread |= unread_cals > 0 || stalled_cals > 0;
        late_cals = late_cals.saturating_add(unread_cals);
        if late_cals > 0 {
            out.errors.push(format!(
                "Couldn't read {late_cals} calendar(s) in the public folders: the run already holds as many events as one run reads, and these wait for the next"
            ));
        }
        if stalled_cals > 0 {
            out.errors.push(format!(
                "Couldn't read {stalled_cals} calendar(s) in the public folders all the way: what stands here may be only part of them, and a later send and receive reads them again"
            ));
        }
        Ok(())
    }

    /// Read one picked public address book with `share` of `room`, which is charged what it took.
    async fn read_public_book(
        &mut self,
        request: &EwsDirectoryRequest,
        id: FolderId,
        picked: &PublicFolder,
        share: ContactsRoom,
        out: &mut EwsDirectoryResult,
        room: &mut ContactsRoom,
    ) -> Result<BookLeft, Asked> {
        let folder = shown_folder(id, picked);
        let book = RemoteContactFolder {
            id: picked.id.clone(),
            name: folder.display_name.clone(),
            parent: String::new(),
            owner: FolderOwner::Public,
            writable: false,
        };
        let mut left = share;
        self.route = self.routes.get(&picked.id).cloned();
        let answer = self.read_book_into(request, &folder, book, None, &[], &mut left, out).await;
        self.route = None;
        room.take(&share, &left);
        answer
    }

    /// The public address books the owner picked, whole, beside the account's own: read-only, and
    /// named by the folder's id under an owner of their own, so none stands for one of the account's.
    async fn read_public_books(&mut self, request: &EwsDirectoryRequest, out: &mut EwsDirectoryResult, room: &mut ContactsRoom) -> Result<(), Asked> {
        if !request.contacts {
            return Ok(());
        }
        // (Each has a share of the room left, so none is left unread for good. The ones that hold
        // least here go first: what they leave of theirs goes to the bigger ones after them.)
        let held = |id: &str| request.contact_held.iter().flatten().find(|b| b.public && b.book == id).map_or(0, |b| b.ids.len());
        let picked = request.public.iter().take(MAX_PUBLIC_FOLDERS).filter(|p| p.kind == PublicFolderKind::Contacts);
        let mut books: Vec<(usize, &PublicFolder)> = picked.enumerate().collect();
        books.sort_by_key(|(_, picked)| held(&picked.id));
        let count = books.len();
        let mut pending = Vec::new();
        let mut cut = std::collections::BTreeSet::new();
        let mut short = std::collections::BTreeSet::new();
        let mut stopped = None;
        // (Those the room cut before any contact came in, each with its download's place and the
        // share it had.)
        let mut empty = Vec::new();
        for (read, (at, picked)) in books.into_iter().enumerate() {
            let Some(id) = FolderId::new(&picked.id) else { continue };
            let share = room.share(count.saturating_sub(read));
            match self.read_public_book(request, id, picked, share, out, room).await {
                Ok(rest) => {
                    if rest.cut && out.contacts.last().is_some_and(|d| d.contacts.is_empty()) {
                        empty.push((out.contacts.len().saturating_sub(1), at, picked, share));
                    }
                    pending.extend(rest.pending.map(|(download, work)| (download, at, work)));
                    if rest.cut {
                        cut.insert(at);
                    } else if rest.short {
                        short.insert(at);
                    }
                }
                Err(Asked::Stop(stop)) => {
                    if std::mem::take(&mut self.stopped_with_hole) {
                        short.insert(at);
                    }
                    stopped = Some(stop);
                    break;
                }
                // (Its contacts stay as they were: there is no download to say otherwise.)
                Err(_) => {
                    out.errors
                        .push("Couldn't read an address book in the public folders: it may be gone, or not shared with you any more".to_owned());
                }
            }
        }
        // (One with a contact bigger than its share would get the same share at every run and hold
        // nothing for good: it is read again with all that the others left (CodeRabbit on #3243).)
        for (place, at, picked, share) in empty {
            if stopped.is_some() || !room.has_more_than(&share) {
                continue;
            }
            let Some(id) = FolderId::new(&picked.id) else { continue };
            let before = out.contacts.len();
            self.book_stood.clear();
            let answer = self.read_public_book(request, id, picked, room.share(1), out, room).await;
            // (What this read brought stands where the empty one did.)
            if out.contacts.len() > before {
                // (What the first read was told is gone stays said, also where this one was
                // stopped before it got so far (CodeRabbit on #3243).)
                // (Not one the server has answered with since, whether there was room for it or not.)
                let stood: std::collections::HashSet<String> = std::mem::take(&mut self.book_stood).into_iter().collect();
                let mut told = out.contacts.get_mut(place).map(|d| std::mem::take(&mut d.gone)).unwrap_or_default();
                told.retain(|id| !stood.contains(id));
                out.contacts.swap_remove(place);
                if let Some(again) = out.contacts.get_mut(place) {
                    again.gone.extend(told);
                    again.gone.sort();
                    again.gone.dedup();
                }
                pending.retain(|(download, ..)| *download != place);
                cut.remove(&at);
                short.remove(&at);
            }
            match answer {
                Ok(rest) => {
                    pending.extend(rest.pending.map(|(_, work)| (place, at, work)));
                    if rest.cut {
                        cut.insert(at);
                    } else if rest.short {
                        short.insert(at);
                    }
                }
                Err(Asked::Stop(stop)) => {
                    if std::mem::take(&mut self.stopped_with_hole) {
                        short.insert(at);
                    }
                    stopped = Some(stop);
                }
                // (What is said of it is why it couldn't be read now, not that it is too big.)
                Err(_) => {
                    cut.remove(&at);
                    out.errors
                        .push("Couldn't read an address book in the public folders: it may be gone, or not shared with you any more".to_owned());
                }
            }
        }
        // (A confirmation can bring a contact there is no room for too, so what was cut is said once
        // they are through, also when one of them or a book's read was stopped, CodeRabbit on
        // #3243. Nothing more is asked after a stop.)
        let confirmed = match stopped {
            Some(stop) => Err(Asked::Stop(stop)),
            None => {
                self.confirm_at_a_time = self.confirm_at_a_time.saturating_add(crate::run::CONFIRM_PUBLIC);
                self.confirm_books(request, true, count, pending, room, out, &mut cut, &mut short).await
            }
        };
        if !cut.is_empty() {
            let cut = cut.len();
            out.errors.push(format!(
                "Couldn't read {cut} address book(s) in the public folders whole: the contacts are more than one run reads, so some of them may be missing here"
            ));
        }
        // (Not for want of room: a contact the server wouldn't give, or a list that moved while it was
        // read (CodeRabbit on #3243).)
        let short = short.difference(&cut).count();
        if short > 0 {
            out.errors.push(format!(
                "Couldn't read {short} address book(s) in the public folders all the way: some of their contacts may be missing here, and a later send and receive reads them again"
            ));
        }
        confirmed
    }
}

#[cfg(test)]
#[path = "public_run_tests.rs"]
mod tests;
