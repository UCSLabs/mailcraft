// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Send/Receive run of an account kept in step over IMAP and SMTP (#2804), over the network:
//! what it is told and what its answer says are [`mailcraft_host::imap`]'s.

use mailcraft_host::fetch::Renewal;
use mailcraft_host::imap::{Credential, ImapAnswer, ImapJob};
use mailcraft_model::secret::Secret;

/// Do the run over the network: the token is renewed first where it must be, and a token that is
/// somebody else's ends the run before anything goes.
pub fn run(job: ImapJob) -> ImapAnswer {
    run_renewing(job, &mailcraft_net::oauth::refresh)
}

/// [`run`], with how a token is renewed as `renew` (the tests' own, which asks nobody).
pub fn run_renewing(job: ImapJob, renew: crate::fetch::Renew) -> ImapAnswer {
    let ImapJob { mut request, credential, pieces, cancel } = job;
    let account = request.account.id;
    let signer = request.account.clone();
    let (_, renewal) = with_credential(&signer, credential, renew, |credential| {
        match credential {
            Signed::Password { incoming, outgoing } => {
                request.password = incoming;
                if signer.outgoing_own_sign_in {
                    request.smtp_username = Some(signer.outgoing_login().to_string());
                    request.smtp_password = outgoing;
                }
            }
            Signed::Token(token) => request.access_token = token,
        }
        mailcraft_net::sync_with_password_retry(&request, &cancel, &mut |piece| {
            // Nobody is listening any more (the mailbox closed): stop.
            if pieces.send(piece).is_err() {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
    });
    ImapAnswer { account, renewal }
}

/// A credential as a server is given it.
pub enum Signed {
    Password { incoming: Secret, outgoing: Option<Secret> },
    Token(Secret),
}

impl Signed {
    /// What the incoming server is given.
    pub fn secret(&self) -> &str {
        match self {
            Signed::Password { incoming, .. } => incoming,
            Signed::Token(token) => token,
        }
    }
}

/// Run `work` with `signer`'s `credential`: the password, or the access token, renewed first when
/// none is held. `None` as the answer when there is no token, or it is somebody else's (what the
/// renewal brought is handed back all the same, for the host to refuse).
pub fn with_credential<T>(
    signer: &mailcraft_model::Account,
    credential: Credential,
    renew: crate::fetch::Renew,
    work: impl FnOnce(Signed) -> T,
) -> (Option<T>, Renewal) {
    let access = match credential {
        Credential::Password { incoming, outgoing } => return (Some(work(Signed::Password { incoming, outgoing })), Renewal::default()),
        Credential::Token(access) => access,
    };
    let provider = signer.oauth.as_ref().map_or("the provider", |oauth| oauth.provider.label());
    let mut renewal = Renewal::default();
    let Some(token) = crate::fetch::token_of(access, renew, provider, &mut renewal) else { return (None, renewal) };
    if mailcraft_host::job_sign_in::foreign_sign_in(signer, renewal.tokens.as_ref()).is_some() {
        return (None, renewal);
    }
    (Some(work(Signed::Token(token.into()))), renewal)
}
