// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A lookup of the organisation's people (#2886): the token it takes, what it brings back, and
//! nothing of what was typed or who was found in its `Debug` output.

use std::cell::{Cell, RefCell};

use mailcraft_model::sync::Tokens;
use mailcraft_model::{Address, OAuth, OAuthProvider};
use mailcraft_net::NetError;
use mailcraft_net::graph::People;
use mailcraft_net::oauth::GraphTokens;
use mailcraft_proto::ProtoError;

use crate::fetch::Access;
use crate::people_lookup::{PeopleLookup, Why, run_with, sent};

fn oauth() -> OAuth {
    OAuth { provider: OAuthProvider::Microsoft, client_id: "app-id".into(), ..Default::default() }
}

fn job(access: Access) -> PeopleLookup {
    PeopleLookup { account: 7, typed: "adalo".into(), access, most: 6 }
}

fn ada() -> Vec<Address> {
    vec![Address::new("Ada Lovelace", "ada@example.org")]
}

/// Ada, and no more of them.
fn only_ada() -> People {
    People { people: ada(), more: false }
}

fn never(_: &OAuth, _: &str) -> Result<GraphTokens, NetError> {
    Err(NetError::Config("not asked".into()))
}

fn renewing() -> Access {
    Access::Renew { oauth: Box::new(oauth()), refresh: "r1".into() }
}

#[test]
fn a_held_token_looks_the_name_up_without_a_renewal() {
    let asked = Cell::new(0);
    let find = |token: &str, typed: &str, most: usize| -> Result<People, NetError> {
        asked.set(asked.get() + 1);
        assert_eq!((token, typed, most), ("held", "adalo", 6));
        Ok(only_ada())
    };
    let found = run_with(job(Access::Held("held".into())), &never, &find);
    assert_eq!((found.account, found.typed.as_str(), asked.get()), (7, "adalo", 1));
    assert_eq!((found.people.clone(), found.more), (Ok(ada()), false));
    assert!(found.renewal.tokens.is_none());
    // Nothing of who was asked for, nor who was found, nor the token, in its `Debug` output.
    let shown = format!("{found:?} {:?}", job(Access::Held("held".into())));
    assert!(!shown.contains("adalo") && !shown.contains("ada@") && !shown.contains("Lovelace") && !shown.contains("held\""), "{shown}");
}

/// Whether there may be more is handed on as Graph's answer said it (#2886 review).
#[test]
fn an_answer_that_may_go_on_says_so() {
    let find = |_: &str, _: &str, _: usize| -> Result<People, NetError> { Ok(People { people: ada(), more: true }) };
    let found = run_with(job(Access::Held("held".into())), &never, &find);
    assert_eq!((found.people, found.more), (Ok(ada()), true));
}

#[test]
fn a_renewal_for_reading_people_brings_its_token_back() {
    let renew = |_: &OAuth, refresh: &str| -> Result<GraphTokens, NetError> {
        assert_eq!(refresh, "r1");
        let tokens = Tokens { access: "people-access".into(), refresh: "r2".into(), expires_at: 3600, ..Default::default() };
        Ok(GraphTokens { tokens, extras_missing: true, covers_favorites: false })
    };
    let find = |token: &str, _: &str, _: usize| -> Result<People, NetError> {
        assert_eq!(token, "people-access");
        Ok(only_ada())
    };
    let found = run_with(job(renewing()), &renew, &find);
    assert_eq!(found.people, Ok(ada()));
    assert_eq!(found.renewal.tokens.as_ref().map(|t| t.access.as_str()), Some("people-access"));
}

#[test]
fn no_consent_asks_nothing_of_graph_and_says_so() {
    let consent = |_: &OAuth, _: &str| -> Result<GraphTokens, NetError> { Err(NetError::ConsentNeeded("People.Read".into())) };
    let asked = Cell::new(0);
    let find = |_: &str, _: &str, _: usize| -> Result<People, NetError> {
        asked.set(asked.get() + 1);
        Ok(only_ada())
    };
    let found = run_with(job(renewing()), &consent, &find);
    assert!(found.people == Err(Why::NoToken) && found.renewal.consent_needed && asked.get() == 0 && !found.more);
}

/// Each failure is handed back as what kind it is, which is what the window goes by: a token
/// Graph doesn't take is dropped, and a busy Graph is left alone for as long as it asked, its
/// token kept (#2886 review: the wait was lost where the error became its text).
#[test]
fn a_failure_is_said_as_its_kind() {
    let kinds: [(NetError, Why); 7] = [
        (NetError::Busy { text: "Microsoft Graph is busy; try again in 120 seconds".into(), retry_after: Some(120) }, Why::Busy(Some(120))),
        (NetError::Busy { text: "Microsoft Graph is busy; try again later".into(), retry_after: None }, Why::Busy(None)),
        (NetError::Forbidden("this account may not look people up through Microsoft Graph".into()), Why::Forbidden),
        (NetError::Proto(ProtoError::Auth("Microsoft Graph didn't take the sign-in".into())), Why::TokenRefused),
        (NetError::Proto(ProtoError::Io("Microsoft Graph took too long to answer".into())), Why::Unreachable),
        (NetError::Proto(ProtoError::Rejected("Microsoft Graph answered with status 500".into())), Why::Unreadable),
        (NetError::Config("Microsoft Graph's answer isn't the JSON it should be".into()), Why::Unreadable),
    ];
    for (error, why) in kinds {
        let said = error.to_string();
        let error = Cell::new(Some(error));
        let find = |_: &str, _: &str, _: usize| -> Result<People, NetError> { Err(error.take().unwrap()) };
        let found = run_with(job(Access::Held("held".into())), &never, &find);
        assert_eq!(found.people, Err(why), "{said}");
        assert!(!found.more, "{said}");
    }
}

thread_local! {
    static LOGGED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// A logger that keeps what this thread logs, for a test to read.
struct Kept;

impl log::Log for Kept {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        LOGGED.with(|logged| logged.borrow_mut().push(record.args().to_string()));
    }
    fn flush(&self) {}
}

/// What this thread logs while `work` runs.
fn logged(work: impl FnOnce()) -> Vec<String> {
    static KEPT: Kept = Kept;
    if log::set_logger(&KEPT).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
    LOGGED.with(|logged| logged.borrow_mut().clear());
    work();
    LOGGED.with(|logged| logged.borrow().clone())
}

/// A lookup that fails logs what kind of failure it was, so that it can be told why the
/// suggestions stopped, and never the error's own text: it is a server's or the system's words,
/// and only a refusal's is cleared of the name that was typed (#2886 review). The errors here
/// repeat the name, as none is known to today: the log line may not depend on that.
#[test]
fn a_failed_lookup_logs_its_kind_and_nothing_that_was_typed() {
    let errors: [(NetError, &str); 4] = [
        (NetError::Proto(ProtoError::Io("no answer from /v1.0/me/people?$search=\"adalo\"".into())), "it couldn't be reached"),
        (NetError::Proto(ProtoError::Rejected("status 400: adalo".into())), "its answer couldn't be read"),
        (NetError::Forbidden("adalo may not be looked up".into()), "the account may not look people up"),
        (NetError::Busy { text: "busy with adalo".into(), retry_after: Some(5) }, "it is busy"),
    ];
    for (error, kind) in errors {
        let error = Cell::new(Some(error));
        let find = |_: &str, _: &str, _: usize| -> Result<People, NetError> { Err(error.take().unwrap()) };
        let lines = logged(|| drop(run_with(job(Access::Held("held".into())), &never, &find)));
        assert!(lines.iter().any(|line| line.contains("didn't look the name up") && line.ends_with(kind)), "{kind}: {lines:?}");
        for line in &lines {
            assert!(!line.contains("adalo") && !line.contains("held"), "{line}");
        }
    }
}

/// A token that couldn't be had says, and logs, that it was for looking people up: it used to
/// say "for the mail", the mail job's words (#2886 review).
#[test]
fn a_token_that_couldnt_be_had_is_said_to_be_for_looking_people_up() {
    let find = |_: &str, _: &str, _: usize| -> Result<People, NetError> { Ok(only_ada()) };
    let unreachable = |_: &OAuth, _: &str| -> Result<GraphTokens, NetError> { Err(NetError::Proto(ProtoError::Io("no answer".into()))) };
    let found = run_with(job(renewing()), &unreachable, &find);
    assert_eq!(found.people, Err(Why::NoToken));
    let said = found.renewal.error.clone().unwrap_or_default();
    assert!(found.renewal.offline && said.starts_with("Couldn't reach Microsoft for looking people up: "), "{said}");
    let empty = |_: &OAuth, _: &str| -> Result<GraphTokens, NetError> {
        Ok(GraphTokens { tokens: Tokens::default(), extras_missing: true, covers_favorites: false })
    };
    let found = run_with(job(renewing()), &empty, &find);
    assert_eq!(found.renewal.error.as_deref(), Some("Microsoft gave no token for looking people up."));
    let consent = |_: &OAuth, _: &str| -> Result<GraphTokens, NetError> { Err(NetError::ConsentNeeded("People.Read".into())) };
    let lines = logged(|| drop(run_with(job(renewing()), &consent, &find)));
    assert_eq!(lines, ["sign-in: it doesn't cover looking people up; the owner's permission is needed"]);
    // The mail's own jobs say what they said.
    let (none, renewal) = crate::fetch::with_access_renewing(renewing(), &unreachable, |_| ());
    assert!(none.is_none() && renewal.error.is_some_and(|said| said.starts_with("Couldn't reach Microsoft for the mail: ")));
    let lines = logged(|| drop(crate::fetch::with_access_renewing(renewing(), &consent, |_| ())));
    assert_eq!(lines, ["sign-in: it doesn't cover the mail; the owner's permission is needed"]);
}

/// What a lookup sends is what `mailcraft_net` makes of what was typed: the window counts on it.
#[test]
fn what_is_sent_is_the_net_crates_own() {
    assert_eq!(sent("  \"An").as_deref(), Some("An"));
    assert_eq!(sent("a\\b\"c").as_deref(), Some("abc"));
    assert_eq!(sent(" \"\" "), None);
    assert_eq!(sent(&"a".repeat(500)).map(|s| s.chars().count()), Some(mailcraft_net::graph::MAX_TYPED));
}
