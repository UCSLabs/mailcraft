// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's record ([`crate::own_record`]) as a file in the file storage of their calendar and
//! contacts server (WebDAV, RFC 4918), through the same origins, challenges and caps as a read of
//! their calendars ([`super::Run::call`]).
//!
//! **Where.** No standard says where a server keeps a person's files, so only a layout that is
//! known is used: Stalwart's, where who signed in is `…/pal/<name>/` and their files are in
//! `…/file/<name>/` on the same server. The server itself is asked who signed in
//! (`current-user-principal`, RFC 5397), so that it is never the storage of somebody whose calendar
//! is shared with the owner; and the folder must be there and be a plain one.
//!
//! **Writing** is always conditional: over exactly the file that was read (`If-Match`), or only
//! where there is none (`If-None-Match: *`).

use mailcraft_dav::http::HttpExchange;
use mailcraft_dav::request::{Kind, RequestError};
use mailcraft_dav::status::{self, Verdict};
use mailcraft_model::own_record::{MAX_BYTES, OwnRecordAsk, OwnRecordDone, OwnRecordProblem as Problem};
use mailcraft_model::{DavProblem, DavServer, dav_down::valid_entity_tag};

use super::{Fail, Limits, Passwords, Run};
use crate::own_record::{Found, Shelf, Written};

/// The name of the record's file.
pub(crate) const SETTINGS: &str = "mailcraft-settings.json";

pub(crate) struct FileShelf<'a> {
    run: Run<'a>,
    site: usize,
    url: String,
}

/// What a request that brought no answer to go by means for the record.
fn problem_of(fail: &Fail) -> Problem {
    match fail {
        Fail::Stop(DavProblem::WrongPassword) => Problem::WrongPassword,
        Fail::TooLarge => Problem::TooLarge,
        Fail::Stop(_) | Fail::Skip => Problem::NotNow,
    }
}

/// The folder of the files of whoever's principal is at `path`, by the layout that is known.
fn files_of(path: &str) -> Option<String> {
    let (front, name) = path.trim_end_matches('/').rsplit_once('/')?;
    let front = front.strip_suffix("/pal")?;
    (!name.is_empty()).then(|| format!("{front}/file/{name}/"))
}

impl<'a> FileShelf<'a> {
    /// The place for the file `name` on the server `ask` names, or what to say when there is none.
    pub(crate) fn find(name: &str, ask: &OwnRecordAsk, passwords: Passwords<'a>, x: &'a dyn HttpExchange) -> Result<Self, OwnRecordDone> {
        let now = i64::try_from(ask.now / 1_000).unwrap_or(0);
        let limits = Limits { requests: 60, patience: std::time::Duration::from_secs(90), ..Limits::default() };
        let mut run = Run::new(&ask.username, Kind::Calendar, passwords, x, now, &limits);
        let mut problem = Problem::NoStorage;
        for home in ask.homes.iter().take(2 * DavServer::MAX_HOMES) {
            if DavServer::check_home(home).is_err() || !run.add_site(home) {
                continue;
            }
            let Some(site) = run.site_of(home) else { continue };
            match run.files(site, home) {
                Ok(Some(folder)) => return Ok(FileShelf { url: format!("{folder}{name}"), run, site }),
                Ok(None) => {}
                // (Another server of the account's may have it, but no password goes round.)
                Err(fail) => problem = if matches!(fail, Fail::TooLarge) { Problem::NotNow } else { problem_of(&fail) },
            }
            if problem == Problem::WrongPassword {
                break;
            }
        }
        Err(OwnRecordDone { record: None, problem, wait: run.wait })
    }

    /// How long the server asked to be left alone, in seconds.
    pub(crate) fn wait(&self) -> u64 {
        self.run.wait
    }
}

impl Run<'_> {
    /// The folder of the files of whoever signs in to the server `home` is on; nothing when it keeps
    /// none.
    fn files(&mut self, site: usize, home: &str) -> Result<Option<String>, Fail> {
        let Some(entry) = self.about(site, home)? else { return Ok(None) };
        let origin = self.sites.get(site).ok_or(Fail::Skip)?.origin.clone();
        let folder = entry.principal.and_then(|principal| origin.path(&principal).ok()).and_then(|path| files_of(&path));
        let Some(folder) = folder.and_then(|folder| origin.resolve(&origin.base(), &folder).ok()) else { return Ok(None) };
        let there = self.about(site, &folder)?;
        Ok(there.filter(|e| e.typed && e.is_collection && !e.is_calendar && !e.is_addressbook).map(|_| folder))
    }

    /// What the server says of `url` and of who signed in; nothing when it has nothing there.
    fn about(&mut self, site: usize, url: &str) -> Result<Option<mailcraft_dav::answer::Entry>, Fail> {
        let response = self.call(site, url, &|ep, url| ep.propfind_principal(url))?;
        match status::classify(&response, self.now) {
            Verdict::Multistatus => Ok(self.multistatus(site, &response, url)?.entries.into_iter().find(|e| e.is_base && !e.is_gone())),
            // (Its own error, which may pass. Any other refusal is its answer.)
            _ if response.status() >= 500 => Err(Fail::Skip),
            _ => Ok(None),
        }
    }
}

impl Shelf for FileShelf<'_> {
    fn read(&mut self) -> Result<Option<Found>, Problem> {
        let response = self.run.call(self.site, &self.url, &|ep, url| ep.get_file(url, MAX_BYTES)).map_err(|fail| problem_of(&fail))?;
        // (What another address answers isn't the file, and nor is it proof that there is none.)
        if self.run.redirected {
            return Err(Problem::NotNow);
        }
        match status::classify(&response, self.run.now) {
            Verdict::Done if response.status() == 200 => {
                // (Without a tag that names exactly this version, and a weak one doesn't (RFC 9110
                // §13.1.1), nothing could be written over it.)
                let version =
                    response.header("etag").filter(|etag| valid_entity_tag(etag) && !etag.starts_with("W/")).ok_or(Problem::NoStorage)?.to_string();
                Ok(Some(Found { body: response.body().to_vec(), version }))
            }
            Verdict::Gone => Ok(None),
            Verdict::Forbidden => Err(Problem::NoStorage),
            _ => Err(Problem::NotNow),
        }
    }

    fn write(&mut self, body: &[u8], over: Option<&str>) -> Result<Written, Problem> {
        let url = self.url.clone();
        let build = |ep: &mailcraft_dav::request::Endpoint, target: &str| {
            // (Never sent on to another place.)
            if target != url {
                return Err(RequestError::Invalid);
            }
            ep.put_file(target, over, body)
        };
        let response = self.run.call(self.site, &url, &build).map_err(|fail| problem_of(&fail))?;
        match status::classify(&response, self.run.now) {
            Verdict::Done => Ok(Written::Done),
            Verdict::PreconditionFailed => Ok(Written::Changed),
            // (409: the folder isn't there after all, RFC 4918 §9.7.1.)
            Verdict::Gone | Verdict::Other(409) => Err(Problem::NoStorage),
            // (Not now, by the server's own word: it may be in a moment.)
            Verdict::Other(408 | 423 | 425) => Err(Problem::NotNow),
            Verdict::Forbidden | Verdict::InsufficientStorage | Verdict::PreconditionRequired => Err(Problem::Refused),
            Verdict::Other(code) if (400..500).contains(&code) => Err(Problem::Refused),
            _ => Err(Problem::NotNow),
        }
    }
}
