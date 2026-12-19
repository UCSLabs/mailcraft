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
//! **A folder picked** is read as one of the account's own is: its events in the stretch asked
//! for, or its contacts whole, beside the account's own, so that it is kept and removed with them.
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
use mailcraft_model::remote::{ContactsDownload, EventsDownload, RemoteCalendar};
use mailcraft_model::sync::{EwsDirectoryRequest, EwsDirectoryResult};
use mailcraft_model::{MAX_PUBLIC_FOLDERS, MAX_PUBLIC_LISTING, MAX_PUBLIC_NAME, PublicFolder, PublicFolderKind, Rights};

use crate::directory;
use crate::directory_run::{ContactsRoom, CutCalendar, EventsRoom};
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
/// How many pages of one folder's items are followed.
const MAX_PAGES: usize = 200;
/// How many times the leftover-room rounds are run over the books the room cut short. A round
/// that brings nothing new stops them; this only bounds the asking when a server keeps changing
/// what it lists.
const MAX_RETRY_ROUNDS: usize = 8;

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
    let flats: Vec<Vec<char>> = wholes.iter().map(|parts| parts.join(" / ").chars().collect()).collect();
    let mut groups: std::collections::HashMap<String, Vec<usize>> = Default::default();
    for (i, row) in found.iter().enumerate() {
        groups.entry(row.name.clone()).or_default().push(i);
    }
    for rows in groups.values() {
        if rows.len() < 2 {
            continue;
        }
        for (k, &i) in rows.iter().enumerate() {
            let own: &[char] = flats.get(i).map(Vec::as_slice).unwrap_or(&[]);
            // (Only a path the cap had to cut can lose its difference in the middle.)
            if own.len() <= MAX_PUBLIC_NAME {
                continue;
            }
            let mut keep = 0usize;
            for (j, &o) in rows.iter().enumerate() {
                if j == k {
                    continue;
                }
                let other: &[char] = flats.get(o).map(Vec::as_slice).unwrap_or(&[]);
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

/// A round that stopped mid-read still holds the server's word in the rows it did read: a
/// contact whose own row said the server has it no longer leaves the held copies with their room
/// and joins the removal words — whether or not an earlier read had named it gone already
/// (#1270 review round 29).
/// The first [`crate::directory_run::MAX_GONE_CONFIRMED`] of `candidates`, taken from a window
/// whose head stands at `step`, the book's own confirmation cursor: candidates that all stand
/// leave the cache never, so a fixed window would ask the same ones on every refresh while a
/// deleted one behind them waits unseen. Sliding by the window's own width would not be enough
/// either, nor by the confirmation budget: a read only puts to the server what its share of the
/// allowance still allows — earlier books and dead prefixes spend it — and a head that moves
/// more than the read worked skips candidates for good. So the cursor counts the individual
/// lookups this book actually made, one by one: the head stands where this book's confirmations
/// stopped working, and every candidate comes to it eventually, however little a single read
/// gets (#1270 review rounds 35–38). A clock would be no carrier — runs an hour apart over a
/// list whose length divides an hour would point at the same window every time; this book's own
/// reads move this one.
fn rotate_window(candidates: &[(String, String)], step: u64) -> Vec<(String, String)> {
    let n = candidates.len();
    if n == 0 {
        return Vec::new();
    }
    let take = n.min(crate::directory_run::MAX_GONE_CONFIRMED);
    let span = u64::try_from(n).unwrap_or(u64::MAX);
    let off = usize::try_from(step.rem_euclid(span)).unwrap_or(0);
    candidates.iter().cycle().skip(off).take(take).cloned().collect()
}

pub(crate) fn take_confirmed_gone(book: &mut ContactsDownload, confirmed: &[String], room: &mut ContactsRoom) {
    book.contacts.retain(|c| {
        let stays = !confirmed.iter().any(|g| g == &c.id);
        if !stays {
            room.free(c);
        }
        stays
    });
    for id in confirmed {
        if !book.gone.iter().any(|g| g == id) {
            book.gone.push(id.clone());
        }
    }
}

impl<E: HttpExchange> Run<'_, E> {
    /// The public folders' part of a directory run: the ones picked are read, then the listing is
    /// made when it was asked for.
    pub(crate) async fn public_folders(
        &mut self,
        request: &EwsDirectoryRequest,
        out: &mut EwsDirectoryResult,
        room: &mut ContactsRoom,
        events: &mut EventsRoom,
        unlisted_own: &[String],
    ) -> Result<bool, Asked> {
        // (Where requests about the public folders go, when the server says.)
        let hierarchy = if request.browse_public || !request.public.is_empty() { self.hierarchy_route(request).await? } else { None };
        // (The listing the owner asked for comes first: a picked folder that keeps ending the run
        // would otherwise leave it asked for and never made.)
        if request.browse_public {
            out.public_browsed = true;
            out.public_browse_token = request.browse_token;
            self.route.clone_from(&hierarchy);
            let listed = self.list_public().await;
            self.route = None;
            match listed {
                Ok((listing, cut)) => {
                    out.public_partial = cut;
                    out.public_listing = Some(listing);
                }
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => out.errors.push("Couldn't list the public folders: the server may have none, or not let this account see them".to_owned()),
            }
        }
        self.content_routes(request, hierarchy).await?;
        // (The picked books share the run's contact room with the account's own books.)
        let read = self.read_public(request, out, room, events, unlisted_own).await;
        self.route = None;
        self.routes.clear();
        read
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
                for folder in page.folders {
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
                if page.ended || moved == 0 {
                    // (A page that listed nothing while the server doesn't report the end: the
                    // walk can't move past it, and what waits beyond stays unseen — the listing
                    // isn't the whole tree (#1270 review).)
                    if moved == 0 && !page.ended {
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
                    if page.ended && reported.is_some_and(|total| total != offset.saturating_add(u32::try_from(moved).unwrap_or(u32::MAX))) {
                        cut = true;
                    }
                    break;
                }
                if looked_at >= MAX_LOOKED_AT {
                    // (The folder's pages go on and the budget won't have them.)
                    cut = true;
                    break;
                }
                offset = offset.saturating_add(u32::try_from(moved).unwrap_or(u32::MAX));
            }
        }
        distinct_labels(&mut found, &paths);
        Ok((found, cut))
    }

    /// The public calendars and address books the owner picked, beside the account's own: one
    /// whose own list couldn't be read this time waits for the next run, as there is no list to
    /// keep it in.
    async fn read_public(
        &mut self,
        request: &EwsDirectoryRequest,
        out: &mut EwsDirectoryResult,
        room: &mut ContactsRoom,
        events: &mut EventsRoom,
        // The account's own calendars the capped list left out, by their ids (#1270 review).
        unlisted_own: &[String],
    ) -> Result<bool, Asked> {
        // (Whether the calendars of the picked folders were left short here: said apart from the
        // books' troubles, which say nothing about the calendar inventory (#1365 review).)
        let mut cal_said = false;
        // (How many picked books still wait for their contacts: each gets a share of the run's
        // contact room, so a large one can't leave the later picks empty (#1270 review).)
        let mut books_left = request.public.iter().take(MAX_PUBLIC_FOLDERS).filter(|p| p.kind == PublicFolderKind::Contacts).count();
        // (Books the room cut short: rounds over just those, so capacity the other picks left
        // unused reaches them (#1270 review).)
        let mut filled: Vec<PublicFolder> = Vec::new();
        // (What the latest walk of each waiting book carried: when the rounds end with a book
        // still waiting and no listing pass ran, its by-id question is asked against these ids
        // (#1270 review round 35).)
        let mut last_seen: std::collections::HashMap<String, std::collections::HashSet<String>> = std::collections::HashMap::new();
        // (Books whose read failed outright: they are said as such, and must not also be
        // counted among the ones the room left short (#1270 review).)
        let mut unread: Vec<String> = Vec::new();
        let mut late_cals = 0usize;
        // (Each picked calendar gets a share of the events left, so a full one can't leave the
        // later picks unread for good; what the others leave goes to those cut short.)
        let mut calendars_left = request.public.iter().take(MAX_PUBLIC_FOLDERS).filter(|p| p.kind == PublicFolderKind::Calendar).count();
        let mut cut_calendars: Vec<CutCalendar> = Vec::new();
        for picked in request.public.iter().take(MAX_PUBLIC_FOLDERS) {
            self.route = self.routes.get(&picked.id).cloned();
            let Some(id) = FolderId::new(&picked.id) else { continue };
            let name = path_label::<String>(&[], &picked.name);
            let folder = FolderInfo {
                id,
                change_key: None,
                display_name: name.clone(),
                total_count: None,
                unread_count: None,
                child_folder_count: None,
                class: String::new(),
                rights: Rights::Read,
            };
            match picked.kind {
                PublicFolderKind::Calendar => {
                    // (The owner picked this calendar: its read-only descriptor doesn't wait for
                    // the account's own list to come — a list of public calendars alone says what
                    // it holds and never claims to be the account's whole (#1270 review).)
                    if out.calendars.is_none() {
                        out.calendars = Some(mailcraft_model::remote::CalendarsDownload {
                            account: request.account,
                            email: request.email.clone(),
                            ..Default::default()
                        });
                    }
                    let Some(list) = out.calendars.as_mut() else { continue };
                    // (One account's calendar list is capped; a public calendar past the last
                    // place in it waits for the next run. The list then says it isn't whole, so
                    // the one left out isn't taken for one the server removed — and its events,
                    // which would come without a calendar to keep them read-only, aren't asked
                    // for at all.)
                    if list.calendars.len() >= mailcraft_model::remote::MAX_REMOTE_CALENDARS {
                        list.complete = false;
                        // (The owner picked it and sees nothing without this: the skip is said,
                        // as a failed read is (#1365 review).)
                        out.errors.push(
                            "Couldn't read a calendar in the public folders: the account already has as many calendars as one run reads".to_owned(),
                        );
                        cal_said = true;
                        continue;
                    }
                    // (A server that hands out one folder id twice - this pick's id standing for
                    // one of the account's own calendars too, including one the capped list left
                    // out: taking the pick would put a second descriptor under the own one's id,
                    // and the engine, which keeps the own descriptor, would take the public
                    // download for that calendar's - turning the owner's own calendar read-only
                    // and dropping the appointments a public download of that id doesn't hold.
                    // The pick is refused, the list says it isn't whole, and the calendar
                    // inventory stays held (#1365 review, #1270 review).)
                    if list.calendars.iter().any(|cal| cal.id == picked.id && cal.group != GROUP) || unlisted_own.iter().any(|own| own == &picked.id)
                    {
                        list.complete = false;
                        out.errors
                            .push("Couldn't read a calendar in the public folders: its id stands for one of the account's own calendars".to_owned());
                        cal_said = true;
                        continue;
                    }
                    list.calendars.push(RemoteCalendar {
                        id: picked.id.clone(),
                        name,
                        group: GROUP.to_owned(),
                        rights: Rights::Read,
                        ..Default::default()
                    });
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
                        // (The run holds as many events as one run may, and the account's own
                        // calendars came first: this one waits for the next run. The list says it
                        // isn't whole, and no download takes anything for gone (#1270 review).)
                        list.complete = false;
                        late_cals = late_cals.saturating_add(1);
                        continue;
                    }
                    let mut share = events.share(calendars_left);
                    calendars_left = calendars_left.saturating_sub(1);
                    let short =
                        || CutCalendar { folder: folder.clone(), calendar: picked.id.clone(), group: GROUP.to_owned(), from, to, plain: true };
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
                            out.events.push(EventsDownload {
                                account: request.account,
                                email: request.email.clone(),
                                group: GROUP.to_owned(),
                                ..download
                            });
                        }
                        Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                        // (Its events stay as they were: there is no download to say otherwise.
                        // And the list isn't whole: one of the calendars it describes couldn't be
                        // read this time (#1365 review).)
                        Err(_) => {
                            list.complete = false;
                            out.errors
                                .push("Couldn't read a calendar in the public folders: it may be gone, or not shared with you any more".to_owned());
                            cal_said = true;
                        }
                    }
                }
                PublicFolderKind::Contacts => {
                    if !request.contacts {
                        continue;
                    }
                    // (How many picked books may take a place in the result: the engine counts the
                    // folders the mailbox holds and the mirrors it keeps, and says how many books
                    // the picks may fill. Reading more would have the mailbox refuse one when the
                    // result comes in — whichever one it reached last, the kept mirror possibly —
                    // and leave it stale on every run. The pick stays saved; the owner hears why
                    // it waits (#1270 review).)
                    if out
                        .contacts
                        .iter()
                        .filter(|d| d.account == request.account && d.folder.as_ref().is_some_and(|f| f.owner == FolderOwner::Public))
                        .count()
                        >= request.public_book_room.unwrap_or(usize::MAX)
                    {
                        out.errors.push(
                            "Couldn't read an address book in the public folders: the mailbox already holds as many address books as it can"
                                .to_owned(),
                        );
                        continue;
                    }
                    // (One account's lists of folders are capped; a public book past the last
                    // place in them waits for the next run, as the account's own would. The
                    // owner picked it and sees nothing without this: the skip is said, as the
                    // calendar list cap says its own (#1270 review).)
                    if out.contacts.iter().filter(|d| d.account == request.account).count() >= mailcraft_model::contact_sync::MAX_CONTACT_FOLDERS {
                        out.errors.push(
                            "Couldn't read an address book in the public folders: the account already has as many folders as one run reads"
                                .to_owned(),
                        );
                        continue;
                    }
                    // (Even when its contacts can't be read, the book itself is told: the
                    // folder keeps its name, and an empty list that isn't complete takes
                    // nothing away.)
                    let left = books_left;
                    books_left = books_left.saturating_sub(1);
                    // (What the server's own rows said about this book as its rows answered: a
                    // later request stopping the read takes the contacts it brought with it,
                    // but not this word — the held download goes into the result incomplete and
                    // naming those gone, and the stop still goes up (#1270 review round 30).)
                    let mut said_gone: Vec<String> = Vec::new();
                    // (What the fetch kept before a later request stopped it: those contacts ride
                    // into the published book — the first pass of the own books does the same,
                    // and a stopped public read must not lose its fetches either (#1270 review
                    // round 35).)
                    let mut stop_contacts: Vec<mailcraft_model::remote::RemoteContact> = Vec::new();
                    let (contacts, complete, retry, _listing, seen, _changed, gone) = match self
                        .read_public_contacts(
                            &folder,
                            room,
                            left,
                            &std::collections::HashMap::new(),
                            false,
                            &mut std::collections::HashSet::new(),
                            &mut said_gone,
                            &mut stop_contacts,
                        )
                        .await
                    {
                        Ok(read) => read,
                        Err(Asked::Stop(stop)) => {
                            out.contacts.push(ContactsDownload {
                                account: request.account,
                                email: request.email.clone(),
                                complete: false,
                                contacts: std::mem::take(&mut stop_contacts),
                                gone: said_gone,
                                folder: Some(RemoteContactFolder {
                                    id: picked.id.clone(),
                                    name,
                                    owner: FolderOwner::Public,
                                    writable: false,
                                    ..Default::default()
                                }),
                                read_at: request.read_at,
                                ..Default::default()
                            });
                            return Err(Asked::Stop(stop));
                        }
                        Err(_) => {
                            out.errors.push(
                                "Couldn't read an address book in the public folders: it may be gone, or not shared with you any more".to_owned(),
                            );
                            unread.push(picked.id.clone());
                            (Vec::new(), false, false, None, Default::default(), Vec::new(), Vec::new())
                        }
                    };
                    if retry {
                        // (Cut short by its share of the room: what the other picks leave unused
                        // goes to it at the run's end, over the contacts this read didn't keep
                        // (#1270 review).)
                        // (What this walk carried, kept for the book's by-id question should the
                        // rounds end with it still waiting (#1270 review round 35).)
                        last_seen.insert(picked.id.clone(), seen.clone());
                        filled.push(picked.clone());
                    }
                    out.contacts.push(ContactsDownload {
                        account: request.account,
                        email: request.email.clone(),
                        complete,
                        contacts,
                        // (What the server's own rows said is no longer there, named even when
                        // the book stands not whole (#1270 review round 21).)
                        gone,
                        folder: Some(RemoteContactFolder {
                            id: picked.id.clone(),
                            name,
                            owner: FolderOwner::Public,
                            writable: false,
                            ..Default::default()
                        }),
                        read_at: request.read_at,
                        ..Default::default()
                    });
                    // (A book that waits for no capacity retry never reaches the rounds or the
                    // listing pass: its contacts came whole out of the listing or not at all, and
                    // a cached contact the raw-id budget cut from that listing would stand
                    // unasked on every refresh. The by-id confirmation asks it here — the book
                    // stays not whole, so the listing still removes nothing (#1270 review
                    // round 34).)
                    if !complete && !retry {
                        // (The same fair share the rounds' and the final pass's books get: a
                        // first-pass book that can't reach its deletions by rows spends only
                        // its share of the allowance, never the later books' — and what its
                        // read didn't spend rides back to the run (#1270 review round 39).)
                        let left = u32::try_from(books_left.saturating_add(1)).unwrap_or(u32::MAX);
                        let remaining = self.confirm_at_a_time;
                        let share = if remaining == 0 { 0 } else { remaining.checked_div(left).unwrap_or(0).max(1) };
                        self.confirm_at_a_time = share;
                        let read = self.confirm_left_out(out, &picked.id, &seen, room, request.contact_held.as_deref()).await;
                        self.confirm_at_a_time = remaining.saturating_sub(share.saturating_sub(self.confirm_at_a_time));
                        read?;
                    }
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
        // under another id, say — is no capacity wait and gets no retry: the list still isn't
        // whole, and the owner hears what the reader said rather than a limit that wasn't hit
        // (#1270 review).)
        let stalled_cals =
            out.events.iter().filter(|d| d.group == GROUP && !d.complete && !cut_calendars.iter().any(|c| c.calendar == d.calendar)).count();
        if let Some(list) = &mut out.calendars
            && (unread_cals > 0 || stalled_cals > 0)
        {
            list.complete = false;
        }
        late_cals = late_cals.saturating_add(unread_cals);
        if late_cals > 0 {
            out.errors.push(format!(
                "Couldn't read {late_cals} calendar(s) in the public folders: the run already holds as many events as one run reads, and these wait for the next"
            ));
            cal_said = true;
        }
        if stalled_cals > 0 {
            out.errors.push(format!(
                "Couldn't read {stalled_cals} calendar(s) in the public folders all the way: what stands here may be only part of them, and a later send and receive reads them again"
            ));
            cal_said = true;
        }
        // (Rounds over the books whose share of the room ran out: capacity the other picks left
        // unused reaches them, each round listing its book again and keeping the contacts earlier
        // reads didn't bring — by who they are, since a server needn't list the same order twice.
        // A round shares what's left only among the books still waiting, and a book that comes
        // whole out of one frees its measure for the rest in the next; rounds end with the room,
        // when nobody waits, or when one brings nothing new to anybody and the waiting list
        // doesn't shrink — a book that came whole is progress even when it read nothing more,
        // since the next round shares what was its measure among the books that stay, and a
        // share of zero for one book is no reason to stop the others from taking theirs
        // (#1270 review).)
        let mut waiting = filled;
        let mut last_chance = false;
        // (The room spent before or between the retry rounds: a book that already holds contacts
        // still gets one listing-only pass — the listing costs no room, and a contact the server
        // deleted since the first read leaves the book, handing its room back to the rounds
        // below. One pass per run: a second listing of a stable book brings nothing new.)
        let mut reconciled = false;
        if room.spent() {
            self.reconcile_books(request.account, out, &waiting, room, request.contact_held.as_deref(), &mut last_seen).await?;
            reconciled = true;
        }
        for _round in 0..MAX_RETRY_ROUNDS {
            if waiting.is_empty() {
                break;
            }
            if room.spent() {
                if reconciled {
                    break;
                }
                // (The room spent while the rounds were running: a book whose turn never came
                // gets its one listing-only pass here too — a deletion hands room back and the
                // rounds go on with it (#1270 review).)
                self.reconcile_books(request.account, out, &waiting, room, request.contact_held.as_deref(), &mut last_seen).await?;
                reconciled = true;
                continue;
            }
            let waiting_before = waiting.len();
            let spare_before = room.spare();
            let mut again = waiting.len();
            let mut still = Vec::new();
            let mut brought = false;
            for (at, picked) in waiting.into_iter().enumerate() {
                if room.spent() {
                    still.push(picked);
                    continue;
                }
                // (How many books this round's allowance still has to serve, this one
                // included: the round's confirmation reads share it as every other pass
                // does (#1270 review round 39).)
                let round_left = u32::try_from(waiting_before.saturating_sub(at).max(1)).unwrap_or(u32::MAX);
                // (The book reads its share of what's left over just the books still waiting for
                // theirs — itself among them, so one truncated book can't take the whole of it
                // away from the next (#1270 review). In the last round every waiting book may
                // reach for the whole room: a share split among several can be smaller than one
                // contact, and a book that needs more than its share but less than the room
                // would then wait while the room stood by (#1270 review).)
                let left = if last_chance { 1 } else { again };
                again = again.saturating_sub(1);
                let Some(id) = FolderId::new(&picked.id) else { continue };
                let folder = FolderInfo {
                    id,
                    change_key: None,
                    display_name: path_label::<String>(&[], &picked.name),
                    total_count: None,
                    unread_count: None,
                    child_folder_count: None,
                    class: String::new(),
                    rights: Rights::Read,
                };
                // (Who the book has already: contacts every earlier read of this run kept, so no
                // round asks for anybody twice however the server orders its listing.)
                let seen: std::collections::HashMap<String, String> = out
                    .contacts
                    .iter()
                    .find(|d| d.account == request.account && d.folder.as_ref().is_some_and(|f| f.owner == FolderOwner::Public && f.id == picked.id))
                    .map(|d| d.contacts.iter().map(|c| (c.id.clone(), c.change_key.clone())).collect())
                    .unwrap_or_default();
                self.route = self.routes.get(&picked.id).cloned();
                // (What the walk lists before it fails is the server's word too: a later page's
                // failure says nothing about the pages before it. The failed round merges
                // nothing, yet its listing still contradicts a removal an earlier read left in
                // the book — the cached copy stands and a later run reads it again (#1270
                // review round 24).)
                let mut observed: std::collections::HashSet<String> = std::collections::HashSet::new();
                // (Every id this round's rows said the server no longer has, kept apart from the
                // read's answer: a listing may walk over such a contact, yet the row spoken
                // after it is the newer word — a stop of a later fetch must not take the
                // confirmation away from the removal it confirms (#1270 review round 27).)
                let mut confirmed_gone: Vec<String> = Vec::new();
                // (What this round's fetch kept before a later request stopped it: the round's
                // stop carries them into the book, as the first pass's does (#1270 review
                // round 35).)
                let mut stop_contacts: Vec<mailcraft_model::remote::RemoteContact> = Vec::new();
                let more = match self
                    .read_public_contacts(&folder, room, left, &seen, false, &mut observed, &mut confirmed_gone, &mut stop_contacts)
                    .await
                {
                    Ok(read) => read,
                    // (A stopped walk is the server's word about the pages it did list just as
                    // an ordinary failure is: this stop carries the partial results into the
                    // merge, and removals the listed pages contradict clear here too
                    // (#1270 review round 25).)
                    Err(Asked::Stop(stop)) => {
                        if let Some(book) = out.contacts.iter_mut().find(|d| {
                            d.account == request.account && d.folder.as_ref().is_some_and(|f| f.owner == FolderOwner::Public && f.id == picked.id)
                        }) {
                            book.gone.retain(|g| !observed.contains(g.as_str()) || confirmed_gone.iter().any(|c| c == g));
                            take_confirmed_gone(book, &confirmed_gone, room);
                            // (The fetches this round kept ride with the stop into the book: the
                            // merge is an incomplete read that carries them, not one that lost
                            // them with the answer (#1270 review round 35).)
                            book.contacts.extend(std::mem::take(&mut stop_contacts));
                        }
                        return Err(Asked::Stop(stop));
                    }
                    // (The earlier reads' contacts stand as they were; the book isn't whole.)
                    Err(_) => {
                        if let Some(book) = out.contacts.iter_mut().find(|d| {
                            d.account == request.account && d.folder.as_ref().is_some_and(|f| f.owner == FolderOwner::Public && f.id == picked.id)
                        }) {
                            book.gone.retain(|g| !observed.contains(g.as_str()) || confirmed_gone.iter().any(|c| c == g));
                            take_confirmed_gone(book, &confirmed_gone, room);
                        }
                        // (The book ends the run not whole and waiting for nothing, as when a
                        // round ends incomplete: the pages this walk did list say who stands,
                        // and the cached ids they left out get their by-id answer
                        // (#1270 review round 34) — on its share of the allowance, like every
                        // other confirmation read (#1270 review round 39).)
                        let remaining = self.confirm_at_a_time;
                        let share = if remaining == 0 { 0 } else { remaining.checked_div(round_left).unwrap_or(0).max(1) };
                        self.confirm_at_a_time = share;
                        let read = self.confirm_left_out(out, &picked.id, &observed, room, request.contact_held.as_deref()).await;
                        self.confirm_at_a_time = remaining.saturating_sub(share.saturating_sub(self.confirm_at_a_time));
                        read?;
                        continue;
                    }
                };
                let (contacts, complete, retry, listing, seen, changed, gone) = more;
                let mut waits = false;
                let mut left_incomplete = false;
                if let Some(book) = out
                    .contacts
                    .iter_mut()
                    .find(|d| d.account == request.account && d.folder.as_ref().is_some_and(|f| f.owner == FolderOwner::Public && f.id == picked.id))
                {
                    // (A listing that reached its end says what the book holds now: a contact
                    // deleted between the reads is gone from it, and mustn't survive inside a
                    // download that calls itself whole (#1270 review).)
                    if let Some(listing) = &listing {
                        book.contacts.retain(|c| {
                            let stays = listing.contains(c.id.as_str());
                            if !stays {
                                room.free(c);
                            }
                            stays
                        });
                    }
                    // (A contact a retry lists again — in a listing of any width or among the
                    // contacts it fetched — contradicts an earlier read's removal evidence: the
                    // row said the server no longer had it, the retry's listing now carries it,
                    // even if this round can't fetch its fields. A partial listing can't prove
                    // absence but still proves presence; an explicit removal word from this
                    // fetch, added below, takes precedence. Its cached copy stands unless a read
                    // confirms it missing once more, and the unreadable one keeps the book from
                    // calling itself whole (#1270 review rounds 22 and 23).)
                    book.gone.retain(|g| !seen.contains(g.as_str()) && !contacts.iter().any(|c| c.id == *g));
                    // (A contact the server's own row said it no longer has, even where a later
                    // batch left a hole: it leaves the held copies too — the merge lets no
                    // contact the download itself carries answer for its own removal
                    // (#1270 review round 21).)
                    if !gone.is_empty() {
                        book.contacts.retain(|c| {
                            let stays = !gone.iter().any(|g| g == &c.id);
                            if !stays {
                                room.free(c);
                            }
                            stays
                        });
                        for id in &gone {
                            if !book.gone.iter().any(|g| g == id) {
                                book.gone.push(id.clone());
                            }
                        }
                    }
                    // (A contact an earlier read kept comes again only when it has changed
                    // since, and then in place of the old one.)
                    // (Only contacts not here before are progress: reading one again is none.)
                    brought |= !contacts.is_empty();
                    book.contacts.extend(contacts);
                    // (The re-read's confirmations cross the error boundary with it: what the
                    // server's own rows already said before a later request stopped or failed
                    // stands on its own — the book loses exactly the copies it did lose and
                    // hands back their room, and the stop still goes up (#1270 review
                    // round 30).)
                    let mut reread_gone: Vec<String> = Vec::new();
                    let (again, reread_cut) = match self.reread_contacts(&mut book.contacts, &changed, room, &mut reread_gone).await {
                        Ok((again, cut, missing)) => {
                            // (A held contact the server's own row now says it no longer has
                            // leaves with its removal word — the re-read's answer for these ids
                            // stands even where the rest of it came out incomplete; a refused
                            // one keeps its copy and the book (#1270 review round 26).)
                            take_confirmed_gone(book, &missing, room);
                            (again, cut)
                        }
                        Err(Asked::Stop(stop)) => {
                            take_confirmed_gone(book, &reread_gone, room);
                            return Err(Asked::Stop(stop));
                        }
                        Err(_) => {
                            take_confirmed_gone(book, &reread_gone, room);
                            (false, false)
                        }
                    };
                    book.complete |= complete && again;
                    // (Only a read the room cut short is worth another round — the listing's
                    // own or a re-read's: a held contact that outgrew its place fits once
                    // another book hands its bytes back. One the server left a hole in — an
                    // entry without a usable id, an unreadable contact, an unverified boundary
                    // — would meet the same hole again (#1365 review, #1270 review).)
                    waits = !book.complete && (retry || reread_cut);
                    left_incomplete = !waits && !book.complete;
                }
                if left_incomplete {
                    // (A book that leaves the rounds not whole and waiting for no capacity —
                    // a junked or raw-budget listing is no capacity wait — would else end the
                    // run with its cached contacts unasked, as the first pass's books do
                    // (#1270 review round 34) — on its share of the allowance, like every
                    // other confirmation read (#1270 review round 39).)
                    let remaining = self.confirm_at_a_time;
                    let share = if remaining == 0 { 0 } else { remaining.checked_div(round_left).unwrap_or(0).max(1) };
                    self.confirm_at_a_time = share;
                    let read = self.confirm_left_out(out, &picked.id, &seen, room, request.contact_held.as_deref()).await;
                    self.confirm_at_a_time = remaining.saturating_sub(share.saturating_sub(self.confirm_at_a_time));
                    read?;
                }
                if waits {
                    // (What this round's walk carried: the book still waits, and if the rounds
                    // end without a listing pass this is its latest word on who stood
                    // (#1270 review round 35).)
                    last_seen.insert(picked.id.clone(), seen.clone());
                    still.push(picked);
                }
            }
            waiting = still;
            // (Room a replacement handed back is progress too: a smaller copy of a held contact
            // frees bytes another waiting book's contact fits, even when this round brought no
            // contact and lost no book (#1270 review).)
            brought |= room.spare() > spare_before;
            if !brought && waiting.len() == waiting_before {
                if last_chance {
                    // (Nothing new even with the whole room to reach for: the next round would
                    // ask the same of the same server. A book that came whole without reading
                    // anything more is progress — its measure is shared among the books that
                    // stay (#1270 review).)
                    break;
                }
                // (Shares split among the waiting books may have been smaller than any one
                // contact they hold back: one round left, and each book gets the whole room
                // for itself (#1270 review).)
                last_chance = true;
                continue;
            }
        }
        // (The room spent in the last round's own read: the rounds are over, and a book that
        // still waits for its turn never got a listing pass — a contact the server deleted
        // since this run listed the book would stand in it unseen. The same bounded listing
        // pass a spent room at a round's top gets, before the run reports on itself
        // (#1270 review).)
        if room.spent() && !reconciled {
            self.reconcile_books(request.account, out, &waiting, room, request.contact_held.as_deref(), &mut last_seen).await?;
        } else {
            // (A book the rounds gave up on without a listing pass — its remaining contact outgrew
            // even the whole room, while the room's bytes still stood above the smallest a contact
            // could be, so `spent()` never said so — got neither the listing pass's confirmations
            // nor a round's own: its cached contacts the walks left out would wait unasked on
            // every refresh. The same bounded by-id question the finished books get, against the
            // latest walk's observations; the book stays not whole, so absence still takes nothing
            // (#1270 review round 35).)
            // (Fair shares: a book confirmed before this one can't spend the later books'
            // individual lookups before they've had one — every waiting book keeps at least
            // one of the run's remaining allowance, and the run-wide cap stands. And what a
            // book's read spends, spends: even where its server answers nothing at all and the
            // read zeroes the allowance, only this book's share is gone — the later books'
            // lookups ride on (#1270 review round 38).)
            let books = waiting.len().max(1);
            for (at, picked) in waiting.iter().enumerate() {
                let left = u32::try_from(books.saturating_sub(at).max(1)).unwrap_or(u32::MAX);
                let remaining = self.confirm_at_a_time;
                let share = if remaining == 0 { 0 } else { remaining.checked_div(left).unwrap_or(0).max(1) };
                self.confirm_at_a_time = share;
                let walked = std::collections::HashSet::new();
                let seen = last_seen.get(&picked.id).unwrap_or(&walked);
                let read = self.confirm_left_out(out, &picked.id, seen, room, request.contact_held.as_deref()).await;
                self.confirm_at_a_time = remaining.saturating_sub(share.saturating_sub(self.confirm_at_a_time));
                read?;
            }
        }
        // (A picked book the run couldn't finish shows only part of itself, and the owner must
        // know it's a part: nothing of it is taken for gone, and the next run reads on. Only
        // what still waits is said — a retry that finished the book says nothing (#1270 review).)
        let partial = out
            .contacts
            .iter()
            .filter(|d| {
                d.account == request.account
                    && d.folder.as_ref().is_some_and(|f| f.owner == FolderOwner::Public && !unread.contains(&f.id))
                    && !d.complete
            })
            .count();
        if partial > 0 {
            out.errors.push(format!(
                "Couldn't read all of {partial} address book(s) in the public folders: only part of them is here, and nothing of the rest is taken for gone"
            ));
        }
        Ok(cal_said)
    }

    /// One listing-only pass over the waiting books that hold contacts: what a whole listing
    /// no longer names is gone from the server, leaves the book and hands its room back to the
    /// rounds below. A book that holds nothing can fetch nothing from a spent room and waits as
    /// it was; a pass that can't be read leaves the book standing for a later run
    /// (#1270 review). `contact_held`: what the mailbox cache holds per book — a book whose
    /// contacts all came from an earlier refresh has none in this run's downloads, yet its
    /// cached contacts still face a listing that left them out, and the by-id confirmation
    /// asks them too (#1270 review round 34). What each book's pass listed and asked joins the
    /// book's entry in `last_seen`, so a final confirmation of the still-waiting books doesn't
    /// ask the same ids a second time in the same run (#1270 review round 36).
    #[allow(clippy::too_many_arguments)]
    async fn reconcile_books(
        &mut self,
        account: mailcraft_model::Id,
        out: &mut EwsDirectoryResult,
        waiting: &[PublicFolder],
        room: &mut ContactsRoom,
        contact_held: Option<&[mailcraft_model::sync::BookHeld]>,
        last_seen: &mut std::collections::HashMap<String, std::collections::HashSet<String>>,
    ) -> Result<(), Asked> {
        // (Fair shares: a book reconciled before this one can't spend the later books'
        // individual lookups before they've had one — every book keeps at least one of the
        // run's remaining allowance, and the run-wide cap stands (#1270 review round 38).)
        let books = waiting.len().max(1);
        for (at, picked) in waiting.iter().enumerate() {
            let book =
                |d: &ContactsDownload| d.account == account && d.folder.as_ref().is_some_and(|f| f.owner == FolderOwner::Public && f.id == picked.id);
            // (What the mailbox cache holds in this book: candidates for the by-id
            // confirmation even when this run's download of the book is empty
            // (#1270 review round 34).)
            let held_book = contact_held.and_then(|books| books.iter().find(|b| b.book == picked.id && b.public));
            let held_ids: Vec<String> = held_book.map(|b| b.ids.clone()).unwrap_or_default();
            // (The book's own cursor steps with every read of this book alone: other runs —
            // the days on screen, the other accounts' books — can't pin the window over a
            // standing prefix, only this book's reads move it on (#1270 review round 37).
            // The confirmations this run already answered for this book count too: the
            // persisted cursor only moves when the engine applies the download's record, so
            // without them a later confirmation of the same book would ask its window a
            // second time and count the same positions twice (#1270 review round 39).)
            let walked_before = out.contacts.iter().find(|d| book(d)).map_or(0, |d| d.confirm_walked);
            let step = held_book.map_or(0, |b| b.cursor).saturating_add(u64::from(walked_before));
            if !out.contacts.iter().any(book) || (!out.contacts.iter().any(|d| book(d) && !d.contacts.is_empty()) && held_ids.is_empty()) {
                continue;
            }
            let Some(id) = FolderId::new(&picked.id) else { continue };
            let folder = FolderInfo {
                id,
                change_key: None,
                display_name: path_label::<String>(&[], &picked.name),
                total_count: None,
                unread_count: None,
                child_folder_count: None,
                class: String::new(),
                rights: Rights::Read,
            };
            let seen: std::collections::HashMap<String, String> = out
                .contacts
                .iter()
                .find(|d| book(d))
                .map(|d| d.contacts.iter().map(|c| (c.id.clone(), c.change_key.clone())).collect())
                .unwrap_or_default();
            self.route = self.routes.get(&picked.id).cloned();
            // (The same word on a failed walk: what its pages listed before the failure stands
            // on the server, and a removal an earlier read left settles on it (#1270 review
            // round 24).)
            let mut walked: std::collections::HashSet<String> = std::collections::HashSet::new();
            match self.read_public_contacts(&folder, room, 1, &seen, true, &mut walked, &mut Vec::new(), &mut Vec::new()).await {
                Ok((_, _, _, listing, observed, _, _)) => {
                    // (The newest walk's word replaces the entry an earlier pass left: an id
                    // this listing didn't name and no answer settled is a candidate again for
                    // the final confirmation — the older listing that carried it into the map
                    // describes a listing that is not this one (#1270 review round 38). What
                    // this pass settles by id joins below.)
                    last_seen.insert(picked.id.clone(), walked.clone());
                    // (The same positive word as in the retry rounds: a contact this listing
                    // carries contradicts an earlier read's removal evidence, whole walk or
                    // not — an engine merge of an earlier round may already have recorded the
                    // removal, and this pass is the server's newer word (#1270 review
                    // round 23).)
                    if let Some(held) = out.contacts.iter_mut().find(|d| book(d)) {
                        held.gone.retain(|g| !observed.contains(g.as_str()));
                    }
                    if listing.is_some() {
                        if let Some(held) = out.contacts.iter_mut().find(|d| book(d)) {
                            // (The deletion credit: a contact a whole listing no longer names is
                            // gone from the server, and its room is there for the rounds below.)
                            held.contacts.retain(|c| {
                                let stays = listing.as_ref().is_some_and(|listing| listing.contains(c.id.as_str()));
                                if !stays {
                                    room.free(c);
                                }
                                stays
                            });
                        }
                    } else {
                        // (A walk that reached its pages' end without a listing to vouch for -
                        // the raw-id budget spent most often, which every refresh hits the same
                        // way: absence still takes nothing, but the contacts this walk left out
                        // are asked for by their own ids, where each answer is that id's word.
                        // A "not found" takes the deletion one contact forward; the book stays
                        // not whole (#1270 review round 33).)
                        let mut candidates: Vec<(String, String)> = out
                            .contacts
                            .iter()
                            .find(|d| book(d))
                            .into_iter()
                            .flat_map(|d| d.contacts.iter())
                            .filter(|c| !walked.contains(c.id.as_str()))
                            .map(|c| (c.id.clone(), c.change_key.clone()))
                            .collect();
                        // (The mailbox cache's ids the walk left out too: a book whose contacts
                        // all came from an earlier refresh asks the same question of every one
                        // of them, not only of the copies this run happened to fetch
                        // (#1270 review round 34).)
                        for id in &held_ids {
                            if !walked.contains(id.as_str()) && !candidates.iter().any(|(c, _)| c == id) {
                                candidates.push((id.clone(), String::new()));
                            }
                        }
                        if !candidates.is_empty() {
                            let left = u32::try_from(books.saturating_sub(at).max(1)).unwrap_or(u32::MAX);
                            // (This book spends its share of the run's remaining allowance — and
                            // spends only that: even where its server answers nothing at all and
                            // the read zeroes the allowance, the later books' lookups ride on
                            // (#1270 review round 38).)
                            let remaining = self.confirm_at_a_time;
                            let share = if remaining == 0 { 0 } else { remaining.checked_div(left).unwrap_or(0).max(1) };
                            self.confirm_at_a_time = share;
                            // (The asked window rotates with the book's own cursor, as in
                            // `confirm_left_out`: a standing prefix doesn't spend every
                            // refresh's budget while a deletion behind it waits unseen
                            // (#1270 review round 35).)
                            let asked = rotate_window(&candidates, step);
                            let mut confirm_gone: Vec<String> = Vec::new();
                            let mut confirm_stood: Vec<String> = Vec::new();
                            // (Presence and absence only: an oversized live copy would else cut
                            // the batch before the later "not found"s are asked, or spend room
                            // this pass can't hold - the confirmation asks, it keeps nothing
                            // (#1270 review round 34).)
                            // (What this read answered — a position whose own batch row or
                            // single lookup came back — is the distance the book's window head
                            // moves for the next pass, and it travels back on the download's
                            // record; the allowance this read spent is not the measure, since
                            // a failed batch zeroes it over positions never asked
                            // (#1270 review rounds 38–39).)
                            let mut walked_now = 0u32;
                            let read = self
                                .read_contacts_whole_reporting(
                                    &asked,
                                    room,
                                    false,
                                    true,
                                    true,
                                    usize::MAX,
                                    usize::MAX,
                                    &mut confirm_gone,
                                    &mut confirm_stood,
                                    &mut Vec::new(),
                                    &mut walked_now,
                                )
                                .await;
                            let spent = share.saturating_sub(self.confirm_at_a_time);
                            // (What the read spent — its whole share even where the read then
                            // zeroed the allowance — comes off the run's remainder; the rest
                            // stands for the books behind this one.)
                            self.confirm_at_a_time = remaining.saturating_sub(spent);
                            // (Known to the final confirmation now where an answer settled an id:
                            // that pass asks this book from this knowledge and must not spend a
                            // second window on ids the server just answered. What stayed
                            // unsettled — an ambiguous negative whose lookup of its own the
                            // allowance couldn't afford — is no answer at all, and the final pass
                            // asks it as the candidate it still is (#1270 review rounds 36–37).)
                            let settled = last_seen.entry(picked.id.clone()).or_default();
                            for id in confirm_stood.iter().chain(confirm_gone.iter()) {
                                settled.insert(id.clone());
                            }
                            // (The confirmations the rows already gave cross the stop and the
                            // plain failure too, as everywhere else: a stopped pass that kept
                            // them in a buffer nobody reads left the engine removing nothing
                            // after the server had said it (#1270 review round 32).)
                            let stopped = match read {
                                Ok(_) => None,
                                Err(Asked::Stop(stop)) => Some(stop),
                                Err(_) => None,
                            };
                            if let Some(held) = out.contacts.iter_mut().find(|d| book(d)) {
                                held.confirm_walked = held.confirm_walked.saturating_add(walked_now);
                                // (And the standing word crosses too: a contact the server
                                // answered with a body cancels its own stale gone entry
                                // (#1270 review round 34).)
                                crate::directory_run::cancel_confirmed_stood(held, &confirm_stood);
                                take_confirmed_gone(held, &confirm_gone, room);
                            }
                            if let Some(stop) = stopped {
                                return Err(Asked::Stop(stop));
                            }
                        }
                    }
                    // (The listing's own word too: ids this walk listed are as known to the
                    // final confirmation as the ones it asked by id (#1270 review round 36).)
                    last_seen.entry(picked.id.clone()).or_default().extend(walked.iter().cloned());
                }
                // (A stop carries the partial results into the merge just as an ordinary
                // failure does: the pages listed before it are the server's word, and the
                // removals they contradict clear before the stop goes on
                // (#1270 review round 25).)
                Err(Asked::Stop(stop)) => {
                    if let Some(held) = out.contacts.iter_mut().find(|d| book(d)) {
                        held.gone.retain(|g| !walked.contains(g.as_str()));
                    }
                    return Err(Asked::Stop(stop));
                }
                // (The book stands as it was; a later run reads it again — yet the pages this
                // walk listed before the failure still say who stands, and a removal word they
                // contradict settles here.)
                Err(_) => {
                    if let Some(held) = out.contacts.iter_mut().find(|d| book(d)) {
                        held.gone.retain(|g| !walked.contains(g.as_str()));
                    }
                }
            }
        }
        Ok(())
    }

    /// The bounded by-id confirmation for a book whose listing couldn't vouch for itself and
    /// that waits for no capacity retry: every cached id the walk left out is asked by its own
    /// id, where each answer is that id's word — presence and absence only, no copies kept and
    /// no room spent, so one oversized live copy can neither cut the pass nor spend what the
    /// run can't hold. The book's gone words gain the "not found"s (with the download's copy of
    /// each going along with its room, so the merge hears the removal over the body the run
    /// fetched earlier) and lose what the server answered with a body; the book stays not whole,
    /// so its listing still removes nothing. A stop carries the confirmations into the book
    /// before going up (#1270 review round 34).
    /// More candidates than one run confirms: the asked window slides by the confirmation
    /// budget with `step`, this book's own cursor, so a long prefix of contacts that all stand
    /// — or that each need a lookup of their own the run's allowance can't reach — doesn't spend
    /// every refresh's budget from the window's head while the deleted one behind it waits
    /// unseen: the book's own reads walk the head along the candidates (#1270 review rounds
    /// 35–37). Candidates outside the window stay unverified: the book isn't whole and nothing
    /// outside the answers is taken for gone.
    #[allow(clippy::too_many_arguments)]
    async fn confirm_left_out(
        &mut self,
        out: &mut EwsDirectoryResult,
        picked_id: &str,
        walked: &std::collections::HashSet<String>,
        room: &mut ContactsRoom,
        contact_held: Option<&[mailcraft_model::sync::BookHeld]>,
    ) -> Result<(), Asked> {
        let Some(held) = out.contacts.iter_mut().find(|d| d.folder.as_ref().is_some_and(|f| f.owner == FolderOwner::Public && f.id == picked_id))
        else {
            return Ok(());
        };
        let held_book = contact_held
            // (Only the public book of this name: an ordinary folder can carry the same remote
            // id, and its cached contacts answer to its own read (#1270 review round 35).)
            .and_then(|books| books.iter().find(|b| b.book == picked_id && b.public));
        let candidates: Vec<(String, String)> = held_book
            .map(|b| b.ids.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|id| !walked.contains(id.as_str()))
            .map(|id| (id, String::new()))
            .collect();
        if candidates.is_empty() {
            return Ok(());
        }
        // (This book's own route, like every other read of it: the confirmations run book by
        // book, and a lookup sent over the route a previous book left behind can answer
        // "no such item" for contacts that stand on this book's mailbox (#1270 review round 36).)
        self.route = self.routes.get(picked_id).cloned();
        // (The book's own cursor steps with every read of this book alone, so other runs
        // between two of its own can't pin the window over a standing prefix (#1270 review
        // round 37). The confirmations this run already answered count with it: their
        // positions need no second window, and this run's later pass over the same book asks
        // behind them (#1270 review round 39).)
        let step = held_book.map_or(0, |b| b.cursor).saturating_add(u64::from(held.confirm_walked));
        let asked = rotate_window(&candidates, step);
        let mut confirm_gone: Vec<String> = Vec::new();
        let mut confirm_stood: Vec<String> = Vec::new();
        // (What this read answered — a position whose own batch row or single lookup came
        // back — is the distance the book's window head moves for the next pass: it travels
        // back on the download's record, whatever the answers say and whether or not a stop
        // follows. The allowance the read spent is not the measure — a failed batch zeroes it
        // over positions that were never asked (#1270 review rounds 38–39).)
        let mut walked_now = 0u32;
        let read = self
            .read_contacts_whole_reporting(
                &asked,
                room,
                false,
                true,
                true,
                usize::MAX,
                usize::MAX,
                &mut confirm_gone,
                &mut confirm_stood,
                &mut Vec::new(),
                &mut walked_now,
            )
            .await;
        held.confirm_walked = held.confirm_walked.saturating_add(walked_now);
        // (The answers the decoded rows already gave stand whatever came after them: they join
        // and clear the book's words before a stop or a failure goes up. A confirmed "not
        // there" also takes the download's own copy of that id out with its room: the engine
        // lets no contact the download carries answer for its own removal, so leaving a body
        // fetched before the deletion here would silently cancel the removal word (#1270 review
        // round 35).)
        take_confirmed_gone(held, &confirm_gone, room);
        crate::directory_run::cancel_confirmed_stood(held, &confirm_stood);
        if let Err(Asked::Stop(stop)) = read {
            return Err(Asked::Stop(stop));
        }
        Ok(())
    }

    /// The contacts of one public address book, and whether they are all of them: the ids are
    /// listed as the account's own are, and each comes whole with [`directory::GetContactItems`].
    /// `seen`: contacts of this book an earlier read of this run already kept — the listing
    /// steps over those, so a second pass brings whatever the first one left no matter what
    /// order the server lists in. The third answer says a second pass is worth it: the read was
    /// cut by the room, and neither the listing nor a read came back with a hole. The fourth is
    /// the whole listing as it stands now — every id the book listed, `seen` included — but only
    /// when the walk reached its end over a listing without junk; the merge of a second pass
    /// drops what a complete listing no longer holds (#1270 review). The fifth is every id the
    /// walk carried, partial listing included: what it names stands on the server, which a
    /// second pass may contradict an earlier read's removal word with (#1270 review round 23).
    /// `observed` grows as the walk goes: a later page's failure still leaves the caller every
    /// id the walk listed before it — a page that failed says nothing about the ones before it,
    /// and their word stands too (#1270 review round 24).
    /// `reconcile` reads the listing only: no contact is asked for and no share cut stops the
    /// walk, so a book that already holds contacts can learn what the server deleted since —
    /// the pass that hands room back when the run's room stands spent (#1270 review).
    /// The sixth answer carries the contacts to read again, and the seventh names every contact
    /// the server's own row said it no longer has, even when a later batch left a hole: the
    /// caller names those gone and keeps the contacts that stand (#1270 review round 21).
    /// `said_gone` grows as the rows answer: every id the server's own row said it no longer
    /// has, kept apart from the read's answer so a stop of a later fetch can't take the word
    /// away from a caller that carries partial results into the merge (#1270 review round 27).
    /// `stop_contacts`: when a request stops the fetch, the contacts it had kept move into it
    /// before the stop goes up — the caller publishes them with the book, as the own books'
    /// reads do (#1270 review round 35).
    #[allow(clippy::too_many_arguments)]
    async fn read_public_contacts(
        &mut self,
        folder: &FolderInfo,
        room: &mut ContactsRoom,
        books_left: usize,
        seen: &std::collections::HashMap<String, String>,
        reconcile: bool,
        observed: &mut std::collections::HashSet<String>,
        said_gone: &mut Vec<String>,
        stop_contacts: &mut Vec<mailcraft_model::remote::RemoteContact>,
    ) -> Result<
        (
            Vec<mailcraft_model::remote::RemoteContact>,
            bool,
            bool,
            Option<std::collections::HashSet<String>>,
            std::collections::HashSet<String>,
            Vec<(String, String)>,
            Vec<String>,
        ),
        Asked,
    > {
        // (This book's share of what the run may still keep: a book that fills its share is read
        // again at the run's end, over just the books that filled theirs, so capacity the other
        // picks left unused reaches it. Contacts beyond the run's whole room stay unread until
        // the owner picks fewer books — the book keeps saying it isn't whole (#1270 review).)
        let (cap_contacts, cap_bytes) = room.share(books_left);
        let mut changed: Vec<(String, String)> = Vec::new();
        let mut ids: Vec<(String, String)> = Vec::new();
        // (Every id the book listed, `seen` and share-cut ones included: what the listing holds
        // at its end is what the book holds now, which is what a second pass merges against.)
        let mut all_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut listed = false;
        // (An entry the server listed but gave no usable id for: it is in nobody's list, so the
        // book isn't whole and none of its contacts may be taken for gone.)
        let mut junk = false;
        // (Every row id the pages named, distribution lists included: a distribution list stands
        // in no contact list, so its reappearance is the shift `all_ids` can't see — a contact
        // moved up where the step ahead would step over it (#1270 review round 28).)
        let mut raw_named: std::collections::HashSet<String> = std::collections::HashSet::new();
        // (What is left of the raw rows' byte budget: past it the repeat check keeps no row and
        // the book's word is withheld ([`crate::directory_run::MAX_RAW_LISTING_BYTES`],
        // #1270 review round 32).)
        let mut raw_left = crate::directory_run::MAX_RAW_LISTING_BYTES;
        // (Whether any page said a total that isn't a count: the terminal page's good count
        // can't make up for it - the listing is not the evidence of what the book holds
        // (#1270 review).)
        let mut total_unreadable = false;
        // (The listing held more contacts than this book's share of the run's room may keep.)
        let mut over = false;
        // (A reconciliation listing longer than the id cap: no evidence of what the book holds.)
        let mut over_ids = false;
        let mut offset = 0u32;
        // (The count the first page that said one reported: every later page is held to it, and
        // a final page that says no total must not erase it — the contacts the walk never saw
        // would otherwise stand inside a book taken as whole (#1270 review round 20).)
        let mut reported: Option<u32> = None;
        // (Two pages that say different totals about one listing contradict each other as
        // surely as one page contradicting the walk: the server counts entries the walk was
        // never shown, and no terminal check may take this listing for the book's word
        // (#1270 review round 21).)
        let mut totals_clash = false;
        // (The entry a page ended with: each later page is asked for one entry back from where
        // the page before ended, so it must lead with exactly that entry. Leading with another
        // one — or with none — means the server's listing shifted between the two requests: an
        // item was deleted while the book was read and whoever moved up would be stepped over.
        // That rides `junk`: the book isn't whole and none of its contacts may be taken for
        // gone (#1270 review).)
        let mut back_to = Option::<String>::None;
        // (Whether the walk stopped at something it could get past next time — the room, the
        // book's share, the server ending the listing — rather than running out of pages.)
        let mut stopped_early = false;
        // (Where each entry this listing holds stands: false for `ids`, true for `changed`. One
        // lookup says whether an id is already held, however far the listing shifted, instead
        // of walking both lists for every entry (#1270 review).)
        let mut at: std::collections::HashMap<String, (bool, usize)> = std::collections::HashMap::new();
        // (Pages the server answered: a walk over more than one page asks them at separate
        // moments, and the listing may shift between them in ways the seam and the total can't
        // see — a deletion and an insertion that balance leave both checks silent. The book's
        // word about who stands is only good within one request (#1270 review round 39).)
        let mut pages = 0usize;
        for _ in 0..MAX_PAGES {
            if room.spent() && !reconcile {
                // (The run holds as many contacts as one run may: the rest of the list isn't asked
                // for. A reconciliation walk goes on: the listing itself costs no room, and it is
                // what shows the deletions that give room back (#1270 review).)
                stopped_early = true;
                break;
            }
            let find = directory::FindContacts::new(folder.id.as_str(), offset, 512);
            let page = self.ask(&find.element(), &|reply| find.answer(reply)).await?;
            pages = pages.saturating_add(1);
            let moved = page.listed;
            total_unreadable |= page.total_invalid;
            if let Some(total) = page.total {
                match reported {
                    None => reported = Some(total),
                    Some(first) if first != total => totals_clash = true,
                    Some(_) => {}
                }
            }
            junk |= page.contacts > page.ids.len();
            // (A page that carried neither an `Items` container nor a count lists nothing and
            // counts nothing: not the server's word that the book is empty. Told on every page,
            // not only the last: a middle page that split its payload into two containers shows
            // the stranger's entries the walk never read, and the walk goes on past it as if
            // ended — the contacts stand, but completeness and the deletion credit alike stay
            // withheld (#1270 review round 32, on every page round 34).)
            junk |= page.payload_missing;
            // (Against the raw first and last of each page: a distribution list ends one now
            // and then, and the step back re-lists it — the page after leads with it, not with
            // a contact, and only the raw ids tell a steady listing from a shifted one
            // (#1270 review).)
            junk |= back_to.as_ref().is_some_and(|last| page.first_listed.as_deref().is_none_or(|first| first != last));
            // (The id the page before ended with, kept for the row-by-row check below — `back_to`
            // goes on to carry this page's end for the next seam.)
            let seam = back_to.take();
            back_to = page.last_listed.clone();
            // (Repeats checked against the raw rows, distribution lists included: the one repeat
            // that isn't a shift is the entry the step back asked for again — the page's very
            // first row, under the id the page before ended with. A distribution list stands in
            // no contact list, so only here does its return show that the listing moved and a
            // contact moved up; the contacts named go on being read, but the book's word about
            // its deletions is withheld (#1270 review round 28).)
            for (row, raw) in page.raw.iter().enumerate() {
                let step_back = row == 0 && seam.as_deref() == Some(raw.as_str()) && page.first_listed.as_deref() == Some(raw.as_str());
                if raw_named.contains(raw) {
                    // (A row the walk already holds costs no byte of the budget — the seam's
                    // expected repeat least of all; only a repeat deeper in the page says the
                    // listing moved (#1270 review round 33).)
                    if !step_back {
                        junk = true;
                    }
                    continue;
                }
                if raw.len() > raw_left {
                    // (The budget is spent: the pages go on being read, but what the raw rows
                    // could say about the listing's steadiness is withheld (#1270 review
                    // round 32).)
                    junk = true;
                    continue;
                }
                raw_named.insert(raw.clone());
                raw_left = raw_left.saturating_sub(raw.len());
            }
            // (A list longer than one book read keeps is not retained to its end: what doesn't fit
            // waits, and the book isn't whole — the cap the account's own books use (#1365 review).)
            let mut rows = page.ids.into_iter().enumerate();
            while let Some((row, id)) = rows.next() {
                // (The only repeat that isn't a shift is the entry the step back asked for
                // again: the page's first, under the very id the page before ended with. Where
                // a distribution list stands at the seam the page's first contact is somebody
                // else — and its repeat means the listing moved, whoever it is (#1270 review).)
                let overlap = row == 0 && seam.as_deref() == Some(id.0.as_str());
                // (Every listed entry takes part in the shift check, held ones included: an id
                // a listing names twice says its order moved between the requests and somebody
                // moved up — even a held contact that needs no fetch (#1270 review).)
                let seen_before = !all_ids.insert(id.0.clone());
                observed.insert(id.0.clone());
                junk |= seen_before && !overlap;
                if reconcile {
                    // (Listing only: every id counts for what the book holds. A listing longer
                    // than the id cap is no evidence of it: the pass ends here, the earlier
                    // contacts stand, and nothing is taken for deleted (#1270 review).)
                    if all_ids.len() > mailcraft_model::remote::MAX_CONTACTS {
                        over_ids = true;
                        // (The rest of this decoded page counts as present all the same: the
                        // server named them in front of the walk, and the listing's cap says
                        // nothing about whether it stands — only about what the walk will
                        // vouch for (#1270 review round 25).)
                        for (_, rest) in rows.by_ref() {
                            all_ids.insert(rest.0.clone());
                            observed.insert(rest.0);
                        }
                        break;
                    }
                    continue;
                }
                // (An entry this listing already holds - the one the page before ended with,
                // which the step back asks for again, or one a shifted listing names from further
                // back: one entry per id, and the newer version's key stands, in its own place
                // and not in a slot a new contact could use (#1365 review).)
                if let Some(&(in_changed, place)) = at.get(id.0.as_str()) {
                    if let Some(prior) = if in_changed { changed.get_mut(place) } else { ids.get_mut(place) } {
                        prior.1.clone_from(&id.1);
                    }
                    continue;
                }
                if let Some(held) = seen.get(id.0.as_str()) {
                    // (Held already: read again only when it isn't known to be in this version,
                    // and in its own place, not in one a new contact needs.)
                    if (held.is_empty() || *held != id.1) && changed.len() < seen.len() {
                        at.insert(id.0.clone(), (true, changed.len()));
                        changed.push(id);
                    }
                    continue;
                }
                if ids.len() < mailcraft_model::remote::MAX_CONTACTS.min(cap_contacts) {
                    at.insert(id.0.clone(), (false, ids.len()));
                    ids.push(id);
                } else {
                    over = true;
                    // (The page was already decoded and the rest of its entries are the
                    // server's word that they stand, whatever the share could queue: an older
                    // removal word for one of them must not survive this listing unseen
                    // (#1270 review round 25).)
                    for (_, rest) in rows.by_ref() {
                        all_ids.insert(rest.0.clone());
                        observed.insert(rest.0);
                    }
                    break;
                }
            }
            if over || over_ids {
                // (Past this book's share, or past what a reconciliation listing may be trusted
                // for: the rest of the listing isn't asked for either.)
                stopped_early = true;
                break;
            }
            if page.last || moved == 0 {
                // (A page that lists nothing and doesn't end the listing: the walk can't
                // advance, and the server hasn't said the book is empty - a hole in the
                // listing. Relisting this run would meet the same page, so the book isn't
                // worth another round; an empty page that says it is the last stays whole
                // (#1365 review).)
                junk |= moved == 0 && !page.last;
                // (A terminal page counting a fuller listing than the walk reached, counting
                // the one entry back in: the server holds entries it didn't put in front of
                // the walk, so this page says nothing of what the book holds — the folder
                // walk's reason for the same page. The contacts stand, and nothing they were
                // in is refunded (#1270 review).)
                let reached = offset.saturating_add(u32::try_from(moved).unwrap_or(u32::MAX));
                let promises_more = reported.is_some_and(|total| total > reached);
                // (A terminal count smaller than the distinct contacts the walk was told of
                // contradicts it the same way a larger one does: the server counts entries out of
                // a listing that in fact brought more — somebody moved, and this page says
                // nothing of what the book holds. The floor counts the contacts, not the raw
                // rows: a server may count its listing without groups, and one re-listed at the
                // seam was seen twice, so rows would mislead. It counts every listed contact —
                // `at` only holds the ones to fetch, which leaves out the held ones of a retry
                // and is empty in a reconciliation. The contacts stand, and nothing they were in
                // is refunded (#1270 review).)
                // (A total the server said but that isn't a count says nothing either: the page's
                // contacts stand, and no deletion follows from it (#1270 review).)
                let counts_less =
                    total_unreadable || totals_clash || reported.is_some_and(|total| total < u32::try_from(all_ids.len()).unwrap_or(u32::MAX));
                listed = page.last && !promises_more && !counts_less;
                // (A clean end of the listing is a stop a later round might better; the
                // contradictory one isn't: the next walk meets the same contradiction where
                // this one stood, so it sends the book to no more rounds on its own account.
                // A fetch that ran out of room still sends it, from the room's own say-so
                // below (#1270 review).)
                stopped_early = !(promises_more || counts_less);
                break;
            }
            // (One entry back: the next page leads with this one's last, which is how a shift
            // between the two requests shows. A page of a single entry can't step one back
            // without standing still — it steps whole, and then the next page leads with its
            // neighbour, so there is nothing to check there (#1270 review).)
            let step = if moved <= 1 { moved } else { moved.saturating_sub(1) };
            if moved <= 1 {
                // (A page of a single entry steps whole: the page after it starts after that
                // entry with nothing to check it against — if the server deleted the entry
                // between the two requests, its neighbour moves up and the step ahead goes
                // over it. That boundary is unverified: the book isn't whole and none of its
                // contacts may be taken for gone (#1270 review).)
                back_to = None;
                junk = true;
            } else {
                // (An id-less group can end a page too: the step back asks for that entry, but
                // when the next page leads with it there is no id to recognise it by. That
                // boundary is as unverified as the one-entry page's (#1270 review).)
                junk |= page.last_listed.is_none();
            }
            offset = offset.saturating_add(u32::try_from(step).unwrap_or(u32::MAX));
        }
        let (contacts, whole, out_of_room, hole, missing) = if reconcile {
            // (Listing only: no contact is asked for — the pass is there to learn what the server
            // deleted since, and the book's own contacts stand as they were (#1270 review).)
            (Vec::new(), false, false, false, Vec::new())
        } else {
            // (The walk's fetch isn't a by-id window: its place on the listing is the offset it
            // walked, so the walked prefix it answers is nobody's cursor here.)
            self.read_contacts_whole_reporting(
                &ids,
                room,
                false,
                false,
                false,
                cap_contacts,
                cap_bytes,
                said_gone,
                &mut Vec::new(),
                stop_contacts,
                &mut 0u32,
            )
            .await?
        };
        // (Every id the listing named was fetched and every page said what it could: the book
        // holds everything it says it holds. A walk over more than one page still isn't the
        // book's word about the whole listing — between two page requests the listing can
        // shift, and a cached contact that moved across the seam is absent from this walk's
        // ids though it stands; the seam check only sees the entry at the seam and the total
        // only its number, and a deletion behind an insertion can leave both silent. The
        // contacts fetched stand, but no absence may take anything, and no further round could
        // answer what this walk already fetched (#1270 review round 39).)
        let fully = listed && whole && !junk;
        let complete = fully && pages <= 1;
        // (Anything short of whole that the server didn't leave a hole in was the room cutting
        // this book short — at its share, at the run's whole room, or between two batches: the
        // book is worth reading again when a later pick leaves its share unused, and the fetch
        // running out of room says so even when the listing ran to the page cap on a stable
        // walk (#1270 review). A listing or a read with a hole isn't — a second pass wouldn't
        // close that hole; nor a walk that ran out of pages and fetched every id it listed —
        // relisting now would walk the same pages again and find only ids it holds.)
        let retry = !complete && !fully && !junk && !hole && (stopped_early || out_of_room);
        // (The listing only says what the book holds when the walk saw it to the end over a
        // single request, and the server left no unreadable entry in it — the same ground
        // `complete` stands on.)
        // (A walk short of that still names every contact it carried: a partial listing can't
        // prove absence, but it can prove presence, and that word travels apart from the
        // complete inventory (#1270 review round 23).)
        let listing = (listed && !junk && pages <= 1).then(|| all_ids.clone());
        Ok((contacts, complete, retry, listing, all_ids, changed, missing))
    }
}

#[cfg(test)]
#[path = "public_run_tests.rs"]
mod tests;
