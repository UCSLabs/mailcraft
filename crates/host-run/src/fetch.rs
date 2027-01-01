// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Messages of a Microsoft account fetched whole, the run ([`run`]; what it is told is
//! [`mailcraft_host::fetch`]'s), and how a job of an account's mail gets its token ([`with_access`]).

use mailcraft_host::fetch::{Access, GraphFetchJob, Renewal};
use mailcraft_model::sync::{GraphFetchResult, Tokens};

/// Fetch the messages the job names.
pub fn run(job: GraphFetchJob) -> GraphFetchResult {
    mailcraft_net::graph::fetch_messages(&job.access, &job.request, &job.cancel)
}

/// Run `work` with a Graph token for the account's mail: the one held, or one renewed from the
/// refresh token with what a Graph mail run asks for (`Mail.ReadWrite` and the rest). `None` as
/// the answer when no token could be had (the renewal says why).
pub fn with_access<T>(access: Access, work: impl FnOnce(&str) -> T) -> (Option<T>, Renewal) {
    with_access_renewing(access, &mailcraft_net::oauth::refresh_graph_mail, work)
}

/// [`with_access`], with how a token is renewed as `renew` (the tests' own, which asks nobody).
pub fn with_access_renewing<T>(
    access: Access,
    renew: &dyn Fn(&mailcraft_model::OAuth, &str) -> Result<mailcraft_net::oauth::GraphTokens, mailcraft_net::NetError>,
    work: impl FnOnce(&str) -> T,
) -> (Option<T>, Renewal) {
    let mut renewal = Renewal::default();
    let renew = |oauth: &mailcraft_model::OAuth, refresh: &str| renew(oauth, refresh).map(|got| got.tokens);
    match token_of(access, &renew, "Microsoft", &mut renewal) {
        Some(token) => (Some(work(&token)), renewal),
        None => (None, renewal),
    }
}

/// How an access token is had from a refresh token.
pub type Renew<'a> = &'a dyn Fn(&mailcraft_model::OAuth, &str) -> Result<Tokens, mailcraft_net::NetError>;

/// The token `access` stands for: the one held, or one renewed with `renew`, whose tokens (or why
/// none came, `provider` being who was asked) go into `renewal`.
pub(crate) fn token_of(access: Access, renew: Renew, provider: &str, renewal: &mut Renewal) -> Option<String> {
    let token = match access {
        Access::Held(token) => token,
        Access::Renew { oauth, refresh } => match renew(&oauth, &refresh) {
            Ok(tokens) => {
                let token = tokens.access.to_string();
                renewal.tokens = Some(tokens);
                token
            }
            Err(e) if e.is_consent_needed() => {
                log::info!("sign-in: it doesn't cover the mail; the owner's permission is needed");
                renewal.consent_needed = true;
                return None;
            }
            Err(e) if e.is_refused_sign_in() => {
                log::info!("sign-in: refused when a token was asked for");
                renewal.sign_in_refused = true;
                return None;
            }
            Err(e) => {
                log::warn!("sign-in: it couldn't be renewed: {e}");
                renewal.offline = e.is_unreachable();
                renewal.error = Some(format!("Couldn't reach {provider} for the mail: {e}"));
                return None;
            }
        },
    };
    if token.is_empty() {
        renewal.error = Some(format!("{provider} gave no token for the mail."));
        return None;
    }
    Some(token)
}
