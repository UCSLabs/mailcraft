// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The public folders of an Exchange server account's organisation (#1263): the calendars and
//! address books in them, listed for the owner to pick from.
//!
//! The listing goes with the owner's own sign-in to the account's own server, as the rest of a run
//! does: the server answers only what the owner may see. Nothing is written.
//!
//! **The listing** walks the tree from `publicfoldersroot` one level at a time (`FindFolder`,
//! `Shallow`: a server need not allow a deep search of the public folders), within caps on the
//! folders looked at, the depth and the requests, and keeps the calendars and the address books
//! with the names of the folders they lie in. It is made only when the owner asks for it.
//!
//! Where discovery gave a route for the public folders (Autodiscover's `PublicFolderInformation`),
//! the requests carry it as routing headers (`X-AnchorMailbox`, `X-PublicFolderMailbox`); where
//! none was found they carry none, and an organisation's own Exchange Server sends such a request
//! on to the public folder mailbox that has the folder.

use std::borrow::Borrow;
use std::collections::VecDeque;
use std::sync::Arc;

use mailcraft_model::sync::{EwsDirectoryRequest, EwsDirectoryResult};
use mailcraft_model::{MAX_PUBLIC_LISTING, MAX_PUBLIC_NAME, PublicFolder, PublicFolderKind};

use crate::error::ResponseCode;
use crate::folder::{DistinguishedFolder, FindFolder, FolderId};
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

impl<E: HttpExchange> Run<'_, E> {
    /// The public folders' part of a directory run: the listing, when the owner asked for it.
    pub(crate) async fn public_folders(&mut self, request: &EwsDirectoryRequest, out: &mut EwsDirectoryResult) -> Result<(), Asked> {
        if !request.browse_public {
            return Ok(());
        }
        // (A refusal of theirs, once this run's sign-in was taken — by the account's own folders,
        // or by a page of the hierarchy itself — is theirs alone: it fails the listing, and neither
        // forgets the password nor stops the rest of the run. Whether it was taken is asked when
        // the refusal comes, so the hierarchy's own answers count; a run whose first request is
        // turned down has no such word, and that refusal stays the sign-in's (CodeRabbit on
        // #1270). What the transport noted of a sign-in it couldn't have before them stays.)
        let noted = self.exchange.sign_in_noted();
        self.exchange.isolate_sign_in(true);
        out.public_browsed = true;
        out.public_browse_token = request.browse_token;
        // (Where requests about the public folders go, when the server says.)
        let listed = match self.hierarchy_route(request).await {
            Ok(hierarchy) => {
                self.route.clone_from(&hierarchy);
                let listed = self.list_public().await;
                self.route = None;
                listed
            }
            Err(stop) => Err(stop),
        };
        self.exchange.isolate_sign_in(false);
        match listed {
            Err(Asked::Stop(crate::run::Stop::Auth)) if self.answered => {
                // (The transport's own word of a sign-in it couldn't have goes with the refusal:
                // the run's result must not say it, CodeRabbit on #1270.)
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
        Ok(())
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
            let mut offset = 0u32;
            // (The folders this parent's pages named: one named twice says the order moved
            // between the requests and whoever moved up was stepped over — the listing keeps the
            // one row and says it isn't the whole tree (#1270 review).)
            let mut named: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut reported: Option<u32> = None;
            // (Each later page is asked for from the last entry of the one before, so it leads
            // with exactly that one. Leading with another, or with none, means the listing shifted
            // between the two requests: with a folder gone and another made the counts still agree
            // and no id repeats, and whoever moved up would be stepped over (#3287 review).)
            let mut back_to: Option<String> = None;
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
                // (Entries the server put in the page that couldn't be read as folders: the walk
                // moves past them by `moved`, but a listing that didn't see everything it was
                // told is not the whole tree (#1270 review).)
                if page.folders.len() < moved {
                    cut = true;
                }
                // (A total the server said but that isn't a count: the page is no trustworthy
                // view of nothing, whatever it brought — an empty tree is told by a count of
                // zero, not by an unreadable one (#1270 review).)
                if page.total_invalid {
                    cut = true;
                }
                // (A page whose answer carried neither the folders nor a count: it says nothing
                // about the view, and its claim to end it must not leave the picker telling the
                // owner there is nothing to see — an empty tree is an empty container with a
                // count of zero (#1270 review round 28).)
                if page.payload_missing {
                    cut = true;
                }
                // (The count a parent reported first is the one every later page is held to: a
                // folder deleted between two requests moves the ones after it up, and the page
                // that stepped over one says a smaller count at its end — which agrees with the
                // offset it stopped at and would pass the terminal check. The folders found stay;
                // the tree isn't whole (#1270 review).)
                if let Some(total) = page.total {
                    match reported {
                        None => reported = Some(total),
                        Some(first) if first != total => cut = true,
                        Some(_) => {}
                    }
                }
                // (Only a page read in full says which entry it ends with.)
                let ends_with = page.folders.last().filter(|_| page.folders.len() == moved).map(|folder| folder.id.as_str().to_owned());
                let mut folders = page.folders;
                if let Some(anchor) = back_to.take() {
                    if folders.first().is_some_and(|first| first.id.as_str() == anchor) {
                        folders.remove(0);
                    } else {
                        cut = true;
                    }
                }
                for folder in folders {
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
                    // (A page that says the view holds more than it reached and that it ends it
                    // at once: the folders counted beyond its reach stay unseen — behind an
                    // unreadable page that brought nothing, or simply after the entries this
                    // page did bring. The tree is not whole either way; a terminal page that
                    // reached its total stays complete (#1270 review).)
                    // (And the other way: a count below the rows the walk reached contradicts the
                    // listing just as a larger one does — the server counted entries out of a
                    // view that in fact brought more. Empty with a count of zero is an empty tree
                    // (#1270 review).)
                    // (Held to the count this parent's pages reported, not to the last page's own
                    // words: a final page that says no total must not erase the one an earlier
                    // page gave, or the folders it left out pass as a whole tree
                    // (#1270 review round 20).)
                    if page.last && reported.is_some_and(|total| total != offset.saturating_add(u32::try_from(moved).unwrap_or(u32::MAX))) {
                        cut = true;
                    }
                    break;
                }
                if looked_at >= MAX_LOOKED_AT {
                    // (The folder's pages go on and the budget won't have them.)
                    cut = true;
                    break;
                }
                // (One entry back. A page of one can't step back without standing still, and a
                // page with entries nobody could read has no end to hold the next one to: those
                // step whole, and what follows them is unchecked.)
                let step = match ends_with.filter(|_| moved > 1) {
                    Some(anchor) => {
                        back_to = Some(anchor);
                        moved.saturating_sub(1)
                    }
                    None => {
                        cut = true;
                        moved
                    }
                };
                offset = offset.saturating_add(u32::try_from(step).unwrap_or(u32::MAX));
            }
        }
        distinct_labels(&mut found, &paths);
        Ok((found, cut))
    }
}
#[cfg(test)]
#[path = "public_run_tests.rs"]
mod tests;
