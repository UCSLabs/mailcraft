// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The mapping of a setup transport's failures: an answer refused for its weight says its own
//! name instead of joining the failures of no known kind — the truth the runner's transport has
//! said since #1947, said at account setup too (#1783).

use super::*;

#[test]
fn an_answer_refused_for_its_weight_says_so_when_adding_an_account() {
    let said = |why: &str| NetError::Proto(mailcraft_proto::ProtoError::Protocol(why.into()));
    assert_eq!(transport_failure(said("the server's answer is longer than 64 KB")), TransportError::BodyTooLarge);
    assert_eq!(transport_failure(said("the server's answer is garbled")), TransportError::Other);
}

#[test]
fn a_search_host_that_offers_only_older_encryption_says_so_for_the_owner_to_be_asked() {
    // Taken as no server at all, the lowest reason, it lost to any other host's answer (the
    // domain's own web site saying 404), and setup ended with "no automatic setup"; now the
    // owner can be asked about it (#1881).
    let older = NetError::OlderEncryption { host: "autodiscover.example.org".into() };
    assert_eq!(transport_failure(older), TransportError::OlderEncryption);
}

/// A request of the search uses older encryption only where the owner agreed to it for that host;
/// anywhere else the owner could be asked, so a host that offers nothing else is told apart from a
/// secure connection that failed (#1881). Never `Never`: that would hide such a host from the question.
#[test]
fn a_search_request_goes_with_older_encryption_only_where_the_owner_agreed() {
    let request =
        HttpRequest::new(mailcraft_ews::Method::Post, "https://autodiscover.example.org/autodiscover/autodiscover.xml", &[], Vec::new()).unwrap();
    assert_eq!(older_encryption_of(&request), OlderEncryption::Ask);
    assert_eq!(older_encryption_of(&request.with_older_encryption()), OlderEncryption::Agreed);
}
