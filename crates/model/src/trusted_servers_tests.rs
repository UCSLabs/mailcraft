// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A server the owner names (#2198): a mail filter that receives the mail before the account's own
//! server, whose verdict is believed above its own hop. Invented hosts and addresses.

use crate::auth_results::{Failed, dkim_passed, dkim_passed_by_own_server, failed_check, summary, vouched};
use crate::headers::{merge, split};
use crate::{Account, AccountKind, Address, MAX_TRUSTED_SERVERS, Mailbox, Message, Security, Server, TrustedServerProblem, clean_trusted_servers};

const NAMED: &str = "filter.gateway.example";

fn account(named: &[&str]) -> Account {
    Account {
        kind: AccountKind::Imap,
        email: "ada@mail.example".into(),
        incoming: Some(Server { host: "imap.mail.example".into(), port: 993, security: Security::Tls }),
        trusted_servers: named.iter().map(|s| s.to_string()).collect(),
        ..Account::default()
    }
}

fn h(name: &str, value: &str) -> (String, String) {
    (name.into(), value.into())
}

/// The account's server's hop, the mail coming from the filter.
fn own_hop() -> (String, String) {
    h(
        "Received",
        "from filter.gateway.example (relay.gateway.example [192.0.2.7]) by smtp.mail.example (Postfix) with ESMTPS id 1; Tue, 1 Dec 2026 10:00:02 +0000",
    )
}

/// The filter's hop, the mail coming from the sender.
fn filter_hop() -> (String, String) {
    h(
        "Received",
        "from out.sender.example (out.sender.example [198.51.100.9]) by filter.gateway.example (Postfix) with ESMTPS id 2; Tue, 1 Dec 2026 10:00:01 +0000",
    )
}

fn result(id: &str, verdict: &str) -> (String, String) {
    h("Authentication-Results", &format!("{id}; {verdict}"))
}

const SPF: &str = "spf=pass smtp.mailfrom=sender.example";
const DMARC: &str = "dmarc=pass header.from=sender.example";
const DKIM: &str = "dkim=pass header.d=sender.example header.b=abcd";
const DMARC_FAIL: &str = "dmarc=fail header.from=sender.example";

/// The filter's three headers, one per check, above the account server's own.
fn filters() -> Vec<(String, String)> {
    vec![result(NAMED, SPF), result(NAMED, DMARC), result(NAMED, DKIM), result("mx.mail.example", DMARC)]
}

fn message(lines: Vec<(String, String)>) -> Message {
    let (headers, header_block) = split(lines);
    Message {
        uid: 7,
        from: Address::new("Sender", "news@sender.example"),
        headers,
        header_block,
        hops_kept: true,
        results_ends_kept: true,
        results_hop_kept: true,
        ..Message::default()
    }
}

/// The reporter's order (the account server's hop on top of the filter's headers), and the other
/// way round (the filter's headers above both hops).
fn reported() -> [Message; 2] {
    let mut hop_first = vec![own_hop()];
    hop_first.extend(filters());
    hop_first.push(filter_hop());
    let mut results_first = filters();
    results_first.extend([own_hop(), filter_hop()]);
    [message(hop_first), message(results_first)]
}

fn pass(account: &Account, m: &Message) -> bool {
    vouched(Some(account), m)
}

#[test]
fn a_named_server_above_its_own_hop_vouches_and_only_then() {
    for m in reported() {
        assert!(!pass(&account(&[]), &m), "nothing named");
        assert_eq!(summary(Some(&account(&[])), &m), None);
        let named = account(&[NAMED]);
        assert!(pass(&named, &m));
        // The whole run is read: SPF is on top, DMARC below it.
        let found = summary(Some(&named), &m).unwrap();
        assert_eq!(
            (found.spf.as_deref(), found.dmarc.as_deref(), found.dkim_domain.as_deref()),
            (Some("pass"), Some("pass"), Some("sender.example"))
        );
        assert_eq!(dkim_passed(Some(&named), &m), [("sender.example".to_string(), Some("abcd".to_string()))]);
    }
}

#[test]
fn a_named_dkim_pass_not_read_whole_is_left_out_of_the_summary() {
    // The filter writes a complete `dkim=pass` clause, then a trailing clause long enough that the
    // value is not read whole (its tail past MAX_HEADER_CHARS is dropped). The summary must not show
    // that pass or its signer: `told` already drops a pass from a value not read whole, and the
    // separate signer lookup ([`dkim_passed`]) has to agree, for a named server as for the account's
    // own (#2198 review). SPF above it is whole. (The `dkim=pass` is its own clause, ended by `;`,
    // so `clauses` keeps it; a pass left in the truncated clause is dropped there regardless.)
    let named = account(&[NAMED]);
    let mut lines = filters();
    lines[2] = h("Authentication-Results", &format!("{NAMED}; {DKIM}; x={}", "y".repeat(4_000)));
    lines.extend([own_hop(), filter_hop()]);
    let m = message(lines);
    let found = summary(Some(&named), &m).unwrap();
    assert_eq!(found.spf.as_deref(), Some("pass"), "the whole SPF is still read");
    assert_eq!(found.dkim, None, "a dkim pass not read whole is not told");
    assert_eq!(found.dkim_domain, None, "nor its signer");
    // DMARC is withheld here too: a value not read whole under the filter's id might hide a
    // `dmarc=fail`, so `dmarc_failed` fails closed. That is separate from the dkim fix under test.
    assert_eq!(found.dmarc, None, "dmarc is withheld, fail-closed on the value not read whole");
}

#[test]
fn a_named_result_from_the_accounts_own_domain_is_left_to_the_provider_rule() {
    // The owner names their own provider's domain. A result under that id, below their own server's
    // hop (so not above the intake hop), must not vouch through the named-server path: that is the
    // provider rule's, and this placement is one a sender could forge.
    let own = account(&["mail.example"]);
    let m = message(vec![own_hop(), result("mail.example", DMARC), h("Received", "from out.sender.example by mail.example with ESMTP id 9")]);
    assert!(!pass(&own, &m));
}

#[test]
fn a_sender_compauth_below_the_named_failure_does_not_clear_it() {
    // The filter writes its genuine DMARC failure; the sender appends a `compauth=pass` under the
    // same id directly below it. The failure run is unplaced (read without `above_named_hop`), so a
    // forged positive must only ever add a warning, never clear the filter's genuine failure.
    // `compauth` is Microsoft's alone, read only on an Exchange Online account's own placed verdict.
    let named = account(&[NAMED]);
    let forged = result(NAMED, "compauth=pass header.from=sender.example");
    let m = message(vec![result(NAMED, DMARC_FAIL), forged, own_hop(), filter_hop()]);
    assert_eq!(failed_check(Some(&named), &m), Some(Failed::Dmarc));
}

#[test]
fn a_sender_dmarc_pass_below_the_named_spf_failure_does_not_clear_it() {
    // The filter writes a genuine SPF failure (a domain with SPF but no DMARC); the sender appends
    // a forged `dmarc=pass` under the same id directly below. The run is unplaced, so the forged
    // positive must not stand in for the missing DMARC and suppress the SPF warning: that would let
    // a safe-listed spoof through to the Inbox (`mailbox::sort_junk`).
    let named = account(&[NAMED]);
    let spf_fail = result(NAMED, "spf=fail smtp.mailfrom=sender.example");
    let forged = result(NAMED, "dmarc=pass header.from=sender.example");
    let m = message(vec![spf_fail, forged, own_hop(), filter_hop()]);
    assert_eq!(failed_check(Some(&named), &m), Some(Failed::Spf));
}

#[test]
fn a_named_value_too_long_to_read_whole_keeps_its_failure() {
    // The filter's genuine `dmarc=fail` sits in a clause beyond the point where a header stops
    // being read whole (`clauses` caps the characters it reads). The run is unplaced, hostile
    // input, so a value cut short must not read as "no failure": fail closed and keep the warning,
    // as the vouching path already does for a value it cannot read whole. Otherwise a long header
    // would drop the failure from the reading-pane banner and let `sort_junk` move the mail.
    let named = account(&[NAMED]);
    // A comment on the first clause pushes the `dmarc=fail` clause past the read cap, so it is lost.
    let long = format!("spf=pass smtp.mailfrom=sender.example ({}); dmarc=fail header.from=sender.example", "a".repeat(4_000));
    let m = message(vec![result(NAMED, &long), own_hop(), filter_hop()]);
    assert_eq!(failed_check(Some(&named), &m), Some(Failed::Dmarc));
}

#[test]
fn a_named_value_too_long_to_read_whole_does_not_vouch() {
    // An aligned `dmarc=pass` is read whole in its own clause; a later clause runs past the read
    // cap, so the rest of the value, which may carry the filter's genuine `dmarc=fail`, is not read.
    // A value that cannot be read whole must not vouch on the pass it did read: `dmarc_failed` fails
    // closed, as the warning path does.
    let named = account(&[NAMED]);
    let long = format!("dmarc=pass header.from=sender.example; spf=pass smtp.mailfrom=sender.example {}", "a ".repeat(2_100));
    let m = message(vec![result(NAMED, &long), own_hop(), filter_hop()]);
    assert!(!pass(&named, &m));
    // The same placement with a short, whole `dmarc=pass` does vouch, so the placement is sound.
    assert!(pass(&named, &message(vec![result(NAMED, DMARC), own_hop(), filter_hop()])));
}

#[test]
fn a_named_compauth_pass_does_not_vouch() {
    // `compauth` is Microsoft's own composite verdict, read only on an Exchange Online account's
    // own placed block. A named non-Microsoft filter is believed on what it says of DMARC (the
    // setter so promises), so its `compauth=pass` must not confirm the sender on its own.
    let named = account(&[NAMED]);
    let compauth = result(NAMED, "compauth=pass header.from=sender.example");
    assert!(!pass(&named, &message(vec![compauth, own_hop(), filter_hop()])));
    // A `dmarc=pass` in that same placement does vouch: it is the verdict the owner delegated.
    assert!(pass(&named, &message(vec![result(NAMED, DMARC), own_hop(), filter_hop()])));
}

#[test]
fn the_filters_own_hop_below_its_results_must_be_a_plain_received_by() {
    let named = account(&[NAMED]);
    // Results on top, the account server's hop, then one hop below: the shape the filter reports in.
    let below = |hop: (String, String)| {
        let mut lines = filters();
        lines.extend([own_hop(), hop]);
        message(lines)
    };
    // A genuine `Received: … by filter.gateway.example` below the results vouches.
    assert!(pass(&named, &below(filter_hop())));
    // The named id reached only through a comment, only after an earlier `by`, or only on a line
    // too long to read whole is not a receiving hop: the mail does not vouch. (A sender who could
    // forge the results above could write a clean `by` line too, so reading these loosely as the
    // hop bought nothing and only let malformed input through.)
    let in_comment = h("Received", "from out.sender.example by relay.example (received by filter.gateway.example) with ESMTPS id 2");
    let earlier_by = h("Received", "from out.sender.example by relay.example by filter.gateway.example with ESMTPS id 2");
    let over_long = h("Received", &format!("from out.sender.example {}by filter.gateway.example id 2", "x ".repeat(2600)));
    for forged in [in_comment, earlier_by, over_long] {
        assert!(!pass(&named, &below(forged.clone())), "{}", forged.1);
    }
    // A genuine clean hop below such a line still vouches: `headers::split` keeps the hop and
    // `above_named_hop` finds it by the same reading, so the two never disagree.
    let mut coupled = filters();
    coupled.extend([own_hop(), h("Received", "from out.sender.example by relay.example (by filter.gateway.example) id 2"), filter_hop()]);
    assert!(pass(&named, &message(coupled)));
}

#[test]
fn a_header_the_named_server_did_not_write_is_not_read() {
    let named = account(&[NAMED]);
    // Below the filter's hop, after its honest SPF-only header.
    let below = message(vec![own_hop(), result(NAMED, SPF), filter_hop(), result(NAMED, DMARC)]);
    assert!(!pass(&named, &below));
    // Above a hop the sender wrote, below the filter's own.
    let forged_hop = message(vec![own_hop(), result(NAMED, SPF), filter_hop(), result(NAMED, DMARC), filter_hop()]);
    assert!(!pass(&named, &forged_hop));
    // The filter wrote nothing: everything under its name is below its hop.
    let nothing = message(vec![own_hop(), filter_hop(), result(NAMED, DMARC), filter_hop()]);
    assert!(!pass(&named, &nothing));
    // No hop of the filter's at all.
    assert!(!pass(&named, &message(vec![own_hop(), result(NAMED, DMARC)])));
    // The run ends at another id.
    let other = message(vec![result(NAMED, SPF), result("mx.mail.example", "spf=none"), result(NAMED, DMARC), own_hop(), filter_hop()]);
    assert!(!pass(&named, &other));
    // The topmost is another's.
    let under = message(vec![result("evil.example", SPF), result(NAMED, DMARC), own_hop(), filter_hop()]);
    assert!(!pass(&named, &under));
    // The hops of mail split before they were kept, or a run whose end may be lost.
    for lose in [|m: &mut Message| m.hops_kept = false, |m: &mut Message| m.results_ends_kept = false] {
        let [mut m, _] = reported();
        lose(&mut m);
        assert!(!pass(&named, &m));
    }
    // Mail that is on no server.
    let [mut file, _] = reported();
    file.uid = 0;
    assert!(!pass(&named, &file));
}

#[test]
fn only_the_exact_name_is_believed() {
    let [m, _] = reported();
    for name in ["gateway.example", "a.filter.gateway.example", "xfilter.gateway.example", "filter.gateway.example.evil.example", "filter.gateway"] {
        assert!(!pass(&account(&[name]), &m), "{name}");
    }
    assert!(pass(&account(&["FILTER.Gateway.Example."]), &m));
    // A hop by a lookalike is not the named server's.
    let lookalike = h("Received", "from a.example by filter.gateway.example.evil.example with ESMTP");
    assert!(!pass(&account(&[NAMED]), &message(vec![own_hop(), result(NAMED, DMARC), lookalike])));
}

#[test]
fn a_meeting_answer_separator_among_the_senders_lines_does_not_change_the_vouch() {
    // note_answer (engine::cmd::calendar::invitation) removes X-MailCraft-Meeting-Response when the
    // owner answers an invite; a sender's forged copy of it lies below the filter's hop, among the
    // sender's own lines, so removing it cannot join two of the filter's results, which stand above
    // that hop. The vouch is the same with the separator and without it (#2198 review): a join can
    // only touch the sender's region, never promote a result into the named run.
    let named = account(&[NAMED]);
    let sep = h("X-MailCraft-Meeting-Response", "accepted 0 0000000000000000");
    let forged = result(NAMED, "dmarc=pass header.from=sender.example");
    let top = result(NAMED, "spf=pass smtp.mailfrom=sender.example");
    let before = message(vec![top.clone(), own_hop(), filter_hop(), sep, forged.clone()]);
    let after = message(vec![top, own_hop(), filter_hop(), forged]);
    assert!(!pass(&named, &before), "spf alone, above the hop, does not vouch");
    assert_eq!(pass(&named, &before), pass(&named, &after), "removing a sender-region separator must not change the vouch");
}

#[test]
fn a_dmarc_failure_of_the_run_or_of_the_accounts_server_takes_the_vouching_away() {
    let named = account(&[NAMED]);
    let both = message(vec![own_hop(), result(NAMED, DMARC), result(NAMED, DMARC_FAIL), filter_hop()]);
    assert!(!pass(&named, &both));
    let own = message(vec![own_hop(), result(NAMED, DMARC), result("mx.mail.example", DMARC_FAIL), filter_hop()]);
    assert!(!pass(&named, &own));
    // A failure some other server claims says nothing.
    let other = message(vec![own_hop(), result(NAMED, DMARC), result("elsewhere.example", DMARC_FAIL), filter_hop()]);
    assert!(pass(&named, &other));
}

#[test]
fn a_failure_the_named_server_reports_is_warned_of() {
    // Read without the hop: a forged one can only add a warning.
    for lines in [vec![own_hop(), result(NAMED, SPF), result(NAMED, DMARC_FAIL), filter_hop()], vec![own_hop(), result(NAMED, DMARC_FAIL)]] {
        let m = message(lines);
        assert_eq!(failed_check(Some(&account(&[])), &m), None);
        assert_eq!(failed_check(Some(&account(&[NAMED])), &m), Some(Failed::Dmarc));
    }
}

#[test]
fn only_an_imap_account_not_at_microsoft_takes_a_name() {
    let [m, _] = reported();
    let imap_at_microsoft =
        Account { incoming: Some(Server { host: "outlook.office365.com".into(), port: 993, security: Security::Tls }), ..account(&[NAMED]) };
    let of = |kind: AccountKind| Account { kind, ..account(&[NAMED]) };
    for a in [of(AccountKind::Exchange), of(AccountKind::Microsoft), of(AccountKind::Local), imap_at_microsoft] {
        assert!(!a.takes_trusted_servers());
        assert!(a.trusted_servers().is_empty());
        assert!(!pass(&a, &m));
    }
}

#[test]
fn only_names_are_kept_and_at_most_a_few() {
    let list = |names: &[&str]| clean_trusted_servers(&names.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(list(&[" ESV.Example. ", "", "esv.example"]).unwrap(), ["esv.example"]);
    for bad in
        ["ada@esv.example", "localhost", "esv example", "-esv.example", "esv..example", "esv.ex\u{e4}mple", &format!("{}.example", "a".repeat(64))]
    {
        assert!(matches!(list(&[bad]), Err(TrustedServerProblem::NotAName(_))), "{bad:?}");
    }
    let many: Vec<String> = (0..=MAX_TRUSTED_SERVERS).map(|n| format!("s{n}.example")).collect();
    assert_eq!(clean_trusted_servers(&many), Err(TrustedServerProblem::TooMany));
    assert_eq!(clean_trusted_servers(&many[1..]).unwrap().len(), MAX_TRUSTED_SERVERS);
    // A file is anybody's to write: what is used is held to the same.
    let mut file = account(&[]);
    file.trusted_servers = [vec!["ada@esv.example".into()], many].concat();
    assert_eq!(file.trusted_servers().len(), MAX_TRUSTED_SERVERS);
    assert!(!file.trusted_servers().iter().any(|s| s.contains('@')));
}

#[test]
fn the_list_is_saved_with_its_account_and_clamped_when_read() {
    let mut mb = Mailbox::default();
    let id = mb.add_account(account(&[]));
    assert!(!serde_json::to_string(&mb).unwrap().contains("trustedServers"));
    mb.account_mut(id).unwrap().trusted_servers = vec!["ESV.Example.".into(), "not a name".into()];
    let json = serde_json::to_string(&mb).unwrap();
    assert!(json.contains(r#""trustedServers":["ESV.Example.","not a name"]"#), "{json}");
    let mut read: Mailbox = serde_json::from_str(&json).unwrap();
    read.repair();
    assert_eq!(read.account(id).unwrap().trusted_servers, ["esv.example"]);
    // What isn't a list is none, never a mailbox that can't be read.
    let junk = json.replace(r#""trustedServers":["#, r#""trustedServers":"no","x":["#);
    let read: Mailbox = serde_json::from_str(&junk).unwrap();
    assert!(read.account(id).unwrap().trusted_servers.is_empty());
}

#[test]
fn the_named_servers_hop_stays_on_the_message() {
    // Below the account server's own result, where only the named server's hop keeps it.
    let [_, m] = reported();
    assert!(m.headers.contains(&filter_hop()), "{:?}", m.headers);
    // So does every hop above the results, whoever's it is.
    let alias = alias_hop();
    let kept = message(vec![own_hop(), alias.clone(), result(NAMED, DMARC), filter_hop()]);
    assert!(kept.headers.contains(&alias), "{:?}", kept.headers);
}

fn hop(from: &str, by: &str) -> (String, String) {
    h("Received", &format!("from {from} (x [198.51.100.9]) by {by} (Postfix) with ESMTPS id 2"))
}

fn alias_hop() -> (String, String) {
    hop("out.sender.example", "mx1.gateway.example")
}

fn forged_hop() -> (String, String) {
    h("Received", "from mail.sender.example by filter.gateway.example with ESMTPS id 3")
}

/// As the released version split it: the account server's hop, the line that ends the results and
/// the results on the message, the named server's real hop in the block.
fn split_before(real: (String, String)) -> Message {
    let headers = vec![own_hop(), result(NAMED, DMARC), forged_hop()];
    let block = crate::HeaderBlock::of(&[crate::HeaderLine { at: 1, name: real.0, value: real.1 }]);
    Message { headers, header_block: block, results_hop_kept: false, ..message(Vec::new()) }
}

#[test]
fn mail_stored_before_is_not_placed_by_the_hops_left_on_it() {
    let named = account(&[NAMED]);
    let mut old = split_before(hop("out.sender.example", NAMED));
    assert!(!pass(&named, &old));
    old.lift_working();
    assert!(!pass(&named, &old));
    old.split_headers();
    assert!(!pass(&named, &old));
    // Nor is honest mail stored then: it is confirmed once it is fetched again.
    let [mut honest, _] = reported();
    honest.results_hop_kept = false;
    assert!(!pass(&named, &honest));
}

#[test]
fn a_hop_hidden_by_its_senders_greeting_still_counts() {
    let named = account(&[NAMED]);
    let long = format!("from {} by {NAMED} with ESMTP", "a".repeat(5_000));
    for real in [hop("by", NAMED), hop("x(", NAMED), h("Received", &long), h("Received", &format!("from a by (b) {NAMED}."))] {
        // The named server wrote no result.
        let none = message(vec![own_hop(), real.clone(), result(NAMED, DMARC), forged_hop()]);
        assert!(!pass(&named, &none), "{real:?}");
        // It wrote its own below its hop, and the sender's joins the run.
        let joined = message(vec![own_hop(), real.clone(), result(NAMED, SPF), result(NAMED, DMARC), forged_hop()]);
        assert!(!pass(&named, &joined), "{real:?}");
    }
}

#[test]
fn a_name_dressed_up_is_not_the_named_servers() {
    let named = account(&[NAMED]);
    for id in ["x@filter.gateway.example", "filter.gate(x)way.example", "filter.gateway.example(x)", "(x) filter.gateway.example"] {
        let m = message(vec![own_hop(), result(id, DMARC), filter_hop()]);
        assert!(!pass(&named, &m), "{id}");
        assert_eq!(summary(Some(&named), &m), None, "{id}");
        // Nor does it carry on a run.
        let run = message(vec![own_hop(), result(NAMED, SPF), result(id, DMARC), filter_hop()]);
        assert!(!pass(&named, &run), "{id}");
    }
    for id in ["FILTER.gateway.example.", "filter.gateway.example 1"] {
        assert!(pass(&named, &message(vec![own_hop(), result(id, DMARC), filter_hop()])), "{id}");
    }
}

#[test]
fn a_verdict_or_failure_under_the_named_id_counts_wherever_it_stands() {
    let named = account(&[NAMED]);
    let spam = h("X-Spam-Status", "No");
    let signed = message(vec![own_hop(), result(NAMED, DKIM), spam.clone(), filter_hop()]);
    assert!(pass(&named, &signed));
    for later in [DMARC_FAIL, "dmarc=none header.from=sender.example"] {
        let m = message(vec![own_hop(), result(NAMED, DKIM), spam.clone(), result(NAMED, later), filter_hop()]);
        assert!(!pass(&named, &m), "{later}");
    }
    let m = message(vec![own_hop(), result(NAMED, DMARC), spam, result(NAMED, DMARC_FAIL), filter_hop()]);
    assert!(!pass(&named, &m));
}

/// As for the account's own server, a pass counts beside a clause that judged nothing.
#[test]
fn a_run_with_a_pass_and_a_none_vouches() {
    let m = message(vec![own_hop(), result(NAMED, "dmarc=none header.from=other.example"), result(NAMED, DMARC), filter_hop()]);
    assert!(pass(&account(&[NAMED]), &m));
}

#[test]
fn a_named_server_of_the_accounts_own_domain_gets_no_way_past_its_place() {
    let named = account(&["mx.mail.example"]);
    let intake = h("Received", "from a.sender.example by mx.hoster.example with ESMTPS id 1");
    let forged = h("Received", "from b.sender.example by mx.mail.example with ESMTPS id 2");
    let m = message(vec![intake, result("mx.mail.example", DMARC), forged]);
    assert!(!pass(&named, &m));
}

/// Lines a sender wrote under the named server's id: a result, and a hop that would place it.
fn forged() -> [(String, String); 2] {
    [result(NAMED, DMARC), forged_hop()]
}

/// The account server's hop, `above` it wrote or the filter did, and what the sender wrote below.
fn over_forged(above: Vec<(String, String)>) -> Message {
    message([vec![own_hop()], above, forged().to_vec()].concat())
}

#[test]
fn the_named_servers_hop_counts_whatever_name_it_is_written_under() {
    let named = account(&[NAMED]);
    for by in [
        "filter.gateway.example[192.0.2.8]",
        "filter.gateway.example:25",
        "filter.gateway.example,",
        "<filter.gateway.example>",
        "\"filter.gateway.example\"",
        "mx_1.gateway.example",
        "filter",
        "localhost",
        "[192.0.2.8]",
        "192.0.2.8",
        "node7.cloudhost.example",
        "mx1.gateway.example",
        "mx.mail.example",
        "mail.example",
        "(c) filter.gateway.example",
    ] {
        let real = hop("out.sender.example", by);
        assert!(!pass(&named, &over_forged(vec![real.clone()])), "{by}");
        // It counts on the message as it is kept, not only as it came.
        assert!(over_forged(vec![real.clone()]).headers.contains(&real), "{by}");
    }
    for real in
        ["from a.example ([198.51.100.9]) by=filter.gateway.example", "from x( ([198.51.100.9]) by (c) filter.gateway.example", "(nothing read here)"]
    {
        assert!(!pass(&named, &over_forged(vec![h("Received", real)])), "{real}");
    }
}

#[test]
fn a_result_padded_past_what_is_read_names_nobody() {
    let named = account(&[NAMED]);
    let own = account(&["mx.mail.example"]);
    let hoster = h("Received", "from a.sender.example by mx.hoster.example with ESMTPS id 1");
    for lead in ["\u{b}", "\u{a0}", ""] {
        for spaces in [3_900, 3_985, 3_999] {
            let padded = |id: &str| h("Authentication-Results", &format!("{lead}{}{id}; x=y", " ".repeat(spaces)));
            assert!(!pass(&named, &over_forged(vec![filter_hop(), padded(NAMED)])), "{lead:?} {spaces}");
            // Nor does it hide that the header below is of the account's own domain.
            let lines = vec![hoster.clone(), padded("mx.mail.example"), result("mx.mail.example", DMARC), hop("b.example", "mx.mail.example")];
            assert!(!pass(&own, &message(lines)), "{lead:?} {spaces}");
        }
    }
    // Where the filter's place is right too, a name dressed up so is not its.
    for id in ["\u{a0}filter.gateway.example", "\u{b}filter.gateway.example", "filter.gateway.example..."] {
        assert!(!pass(&named, &message(vec![own_hop(), result(id, DMARC), filter_hop()])), "{id:?}");
    }
}

#[test]
fn another_named_server_does_not_vouch_past_the_one_the_mail_came_through() {
    let two = account(&[NAMED, "scan.other.example"]);
    let other = [result("scan.other.example", DMARC), hop("q.example", "scan.other.example")];
    // The filter wrote no result; or one under its hop, further down than the sender's.
    assert!(!pass(&two, &message([vec![own_hop(), filter_hop()], other.to_vec()].concat())));
    let failed = message(vec![own_hop(), other[0].clone(), other[1].clone(), result(NAMED, DMARC_FAIL)]);
    assert!(!pass(&two, &failed));
    // Named alone, that server's own verdict stands.
    let honest = message([vec![own_hop()], other.to_vec()].concat());
    assert!(pass(&two, &honest));
}

/// A result of the named server's, over its hop, under the lines `above`.
fn under(above: &[&(String, String)]) -> Message {
    message([above.iter().map(|line| (*line).clone()).collect(), vec![result(NAMED, DMARC), filter_hop()]].concat())
}

#[test]
fn one_hop_of_the_accounts_server_and_its_store_may_stand_above_the_results() {
    let named = account(&[NAMED]);
    let own = own_hop();
    let store = h("Received", "from smtp.mail.example by store.mail.example with LMTP id 9");
    for above in [&[][..], &[&own], &[&store], &[&store, &own], &[&store, &store, &own]] {
        assert!(pass(&named, &under(above)), "{above:?}");
    }
    // Any other hop can't be told from the named server's own.
    let relay = h("Received", "from smtp.mail.example (smtp.mail.example [192.0.2.3]) by mx.mail.example with ESMTP id 8");
    let hoster = h("Received", "from filter.gateway.example by mx.hoster.example with ESMTPS id 1");
    let localhost = h("Received", "from localhost (localhost [127.0.0.1]) by localhost (scanner) with ESMTP id 7");
    let edge = h("Received", "from a.example by db5eur01.mail.protection.outlook.com with Microsoft SMTP Server id 1");
    for above in [&[&relay, &own][..], &[&hoster], &[&store, &hoster], &[&own, &localhost], &[&localhost, &own], &[&edge]] {
        assert!(!pass(&named, &under(above)), "{above:?}");
    }
    let stores: Vec<_> = std::iter::repeat_n(&store, 9).collect();
    assert!(!pass(&named, &under(&stores)));
    // An address is no domain that another could be under; a name that has none above it is itself.
    let at = |host: &str| Account { incoming: Some(Server { host: host.into(), port: 993, security: Security::Tls }), ..account(&[NAMED]) };
    for host in ["10.0.0.5", "010.0.0.5", "10.0.5"] {
        assert!(!pass(&at(host), &under(&[&h("Received", "from a.example by 20.0.0.5 with ESMTP id 1")])), "{host}");
    }
    assert!(pass(&at("mail.example"), &under(&[&h("Received", "from a.example by mail.example with ESMTP id 1")])));
    assert!(!pass(&at("mail.example"), &under(&[&h("Received", "from a.example by other.example with ESMTP id 1")])));
}

#[test]
fn a_hop_to_a_store_below_the_accounts_own_is_another_servers() {
    let named = account(&[NAMED]);
    let store = h("Received", "from smtp.mail.example by store.mail.example with LMTP id 9");
    for by in [NAMED, "localhost", "mx1.gateway.example"] {
        let real = h("Received", &format!("from out.sender.example ([198.51.100.9]) by {by} with LMTP id 2; Tue, 1 Dec 2026 10:00:01 +0000"));
        assert!(!pass(&named, &over_forged(vec![real.clone()])), "{by}");
        assert!(!pass(&named, &message([vec![store.clone(), own_hop(), real], forged().to_vec()].concat())), "{by}");
    }
}

#[test]
fn a_filter_handing_mail_to_the_store_is_not_taken_for_the_accounts_server() {
    let named = account(&[NAMED, "scan.other.example"]);
    let store = h("Received", "from filter.gateway.example ([192.0.2.7]) by store.mail.example with LMTP id 9");
    for by in ["localhost", "[192.0.2.8]", "filter", "node7.cloudhost.example", NAMED] {
        let real = hop("out.sender.example", by);
        assert!(!pass(&named, &message([vec![store.clone(), real.clone()], forged().to_vec()].concat())), "{by}");
        let other = [result("scan.other.example", DMARC), hop("q.example", "scan.other.example")];
        assert!(!pass(&named, &message([vec![store.clone(), real], other.to_vec()].concat())), "{by}");
    }
}

#[test]
fn a_greeting_with_the_accounts_host_in_it_does_not_make_a_hop_the_accounts() {
    let named = account(&[NAMED]);
    for real in [
        "from x by mx.mail.example with SMTP ([198.51.100.9]) by localhost with ESMTP id 2",
        "from by mx.mail.example ([198.51.100.9]) by localhost with ESMTP id 2",
        "from x (by mx.mail.example [198.51.100.9]) by localhost with ESMTP id 2",
        &format!("from x by mx.mail.example with SMTP {}", "a".repeat(5_000)),
    ] {
        // (With no hop of the account's server above it, it would stand for that one.)
        assert!(!pass(&named, &message([vec![h("Received", real)], forged().to_vec()].concat())), "{real}");
    }
}

#[test]
fn a_pass_that_does_not_count_is_not_told() {
    let named = account(&[NAMED]);
    let m = message(vec![own_hop(), result(NAMED, DMARC), h("X-S", "1"), result(NAMED, DMARC_FAIL), filter_hop()]);
    assert!(!pass(&named, &m));
    assert_eq!(summary(Some(&named), &m).and_then(|found| found.dmarc), None);
    // The server's own words for the rest stay.
    let m = message(vec![own_hop(), result(NAMED, SPF), result(NAMED, DMARC), result(NAMED, DMARC_FAIL), filter_hop()]);
    let found = summary(Some(&named), &m).unwrap();
    assert_eq!((found.spf.as_deref(), found.dmarc.as_deref()), (Some("pass"), None));
}

/// #2323 / the merge review: an organisation whose own servers add Received hops above the named
/// filter's results (an Exchange-style setup, the filter in another domain, internal relays above
/// it) is not covered. `above_named_hop` lets only one hop of the account's own server stand above
/// the run, so a second relay of the organisation's leaves the mail unconfirmed rather than widen
/// the trust to a placement a sender could also reach from outside. The filter's genuine failure
/// is still warned of, read without its hop.
#[test]
fn a_named_filter_below_the_organisations_internal_hops_is_left_unconfirmed() {
    let named = account(&[NAMED]);
    let relay = |n: u8| {
        h(
            "Received",
            &format!(
                "from exch-{n}.it.mail.example (exch-{n}.it.mail.example [203.0.113.{n}]) by exch-{m}.it.mail.example (Exchange) with ESMTPS id 1{n}",
                m = n + 1
            ),
        )
    };
    // Two internal relays of the organisation stand above the filter's results.
    let m = message(vec![own_hop(), relay(2), relay(3), result(NAMED, DMARC), filter_hop()]);
    assert!(!pass(&named, &m), "internal relays above the run leave it unplaced");
    // One already breaks it: only the account's own single intake hop may stand there.
    let one = message(vec![own_hop(), relay(2), result(NAMED, DMARC), filter_hop()]);
    assert!(!pass(&named, &one));
    // The same run with nothing but the account's own hop above it does vouch, so the run is sound.
    assert!(pass(&named, &message(vec![own_hop(), result(NAMED, DMARC), filter_hop()])));
    // A failure the filter reports is still warned of, read without its hop.
    let failed = message(vec![own_hop(), relay(2), result(NAMED, DMARC_FAIL), filter_hop()]);
    assert_eq!(failed_check(Some(&named), &failed), Some(Failed::Dmarc));
}

/// #3005: `vouched`, `summary` and `failed_check` take a `Receiver` so the whole organisation is
/// known. The named path threads it through unchanged: a receiver built from the mailbox gives the
/// same verdict as the account alone, and the organisation's other domains (which bear only on an
/// Exchange Online account's own composite verdict, read with `!named`) never change what a named
/// non-Microsoft filter vouches for.
#[test]
fn the_named_path_reads_a_receiver_as_it_reads_the_account() {
    let named = Account { id: 1, ..account(&[NAMED]) };
    let mut mailbox = Mailbox::default();
    mailbox.accounts = vec![named.clone()];
    mailbox.organisation_domains = vec!["other.example".into()];
    for m in reported() {
        assert_eq!(vouched(Some(&named), &m), vouched(mailbox.receiver(1), &m));
        assert!(vouched(mailbox.receiver(1), &m), "the receiver vouches as the account does");
        assert_eq!(summary(Some(&named), &m).and_then(|s| s.dmarc), summary(mailbox.receiver(1), &m).and_then(|s| s.dmarc));
        assert_eq!(failed_check(Some(&named), &m), failed_check(mailbox.receiver(1), &m));
    }
    // A genuine failure reads the same through either.
    let failed = message(vec![own_hop(), result(NAMED, DMARC_FAIL), filter_hop()]);
    assert_eq!(failed_check(mailbox.receiver(1), &failed), Some(Failed::Dmarc));
}

/// #3289 review, gap 1: a message some of whose header lines were left out as it was read
/// (`headers_cut`) never vouches through a named server either. The missing line may be the named
/// server's hop or its word that the sender failed. `own_results` already blocks this for the
/// account's own server; `named_run` must do the same for a vouching read, while a failure the run
/// reports is still warned of so that padding a message takes no warning away.
#[test]
fn a_named_run_does_not_vouch_on_a_message_with_header_lines_left_out() {
    let named = account(&[NAMED]);
    let whole = message(vec![own_hop(), result(NAMED, DMARC), filter_hop()]);
    assert!(pass(&named, &whole), "the well-placed run vouches when read whole");
    let cut = Message { headers_cut: true, ..whole.clone() };
    assert!(!pass(&named, &cut), "cut, it does not vouch");
    assert_eq!(summary(Some(&named), &cut).and_then(|found| found.dmarc), None);
    // A failure the run reports is still read, cut or not.
    let failed = Message { headers_cut: true, ..message(vec![own_hop(), result(NAMED, DMARC_FAIL), filter_hop()]) };
    assert_eq!(failed_check(Some(&named), &failed), Some(Failed::Dmarc));
}

/// #3289 review, gap 2 (malard's third point in the cut branch): a named run whose top header has a
/// DMARC pass and a lower one an SPF failure must read the same cut and uncut. The per-header
/// `.min()` path for cut mail drops a lower SPF failure under a top DMARC verdict only for the
/// account's own placed block; on an unplaced named run the failure must stand, as the ordinary
/// path keeps it with `dmarc_said && !named`, or padding a message would take the warning away.
#[test]
fn a_named_spf_failure_under_a_dmarc_pass_reads_the_same_cut_and_uncut() {
    let named = account(&[NAMED]);
    let spf_fail = "spf=fail smtp.mailfrom=sender.example";
    let m = message(vec![own_hop(), result(NAMED, DMARC), result(NAMED, spf_fail), filter_hop()]);
    let cut = Message { headers_cut: true, ..m.clone() };
    assert_eq!(failed_check(Some(&named), &cut), failed_check(Some(&named), &m), "cut and uncut agree");
    assert_eq!(failed_check(Some(&named), &cut), Some(Failed::Spf));
}

/// The account's own server's hop as it takes the mail in from the sender (not from the filter).
fn own_intake() -> (String, String) {
    h(
        "Received",
        "from out.sender.example (out.sender.example [198.51.100.9]) by imap.mail.example (Postfix) with ESMTPS id 3; Tue, 1 Dec 2026 10:00:00 +0000",
    )
}

/// malard's first point (#3289 review): with a filter also named, the account's own server writing
/// more than one header above its intake hop is still read exactly as on main
/// (`above_intake_with_id_of`). The named feature takes over only when the own server's word is not
/// the topmost, so naming a filter must not change this reading.
#[test]
fn the_accounts_own_two_headers_above_intake_read_as_on_main_with_a_filter_named() {
    let own = "mx.mail.example";
    let m = message(vec![result(own, SPF), result(own, DKIM), own_intake()]);
    assert_eq!(summary(Some(&account(&[NAMED])), &m), summary(Some(&account(&[])), &m), "a named filter changes nothing here");
    let found = summary(Some(&account(&[NAMED])), &m).unwrap();
    assert_eq!((found.spf.as_deref(), found.dkim_domain.as_deref()), (Some("pass"), Some("sender.example")));
}

/// malard's second point (#3289 review): one-click unsubscribe reads only the account's own
/// server's block (`dkim_passed_by_own_server`), never a named server's. With the own server's two
/// headers above its intake it finds the signature in the second; when only the named server
/// reports the signature it finds nothing, though the general `dkim_passed` (which the named
/// feature feeds) does see it.
#[test]
fn own_server_dkim_is_read_for_unsubscribe_but_a_named_servers_is_not() {
    let named = account(&[NAMED]);
    let own = "mx.mail.example";
    let own_block = message(vec![result(own, SPF), result(own, DKIM), own_intake()]);
    assert_eq!(dkim_passed_by_own_server(Some(&named), &own_block), [("sender.example".to_string(), Some("abcd".to_string()))]);
    let named_only = message(vec![own_hop(), result(NAMED, DKIM), filter_hop()]);
    assert!(dkim_passed_by_own_server(Some(&named), &named_only).is_empty(), "unsubscribe never trusts a named server's signature");
    assert_eq!(dkim_passed(Some(&named), &named_only), [("sender.example".to_string(), Some("abcd".to_string()))]);
}

/// A delivery (store) hop, into the mailbox store over LMTP: `is_delivery_hop` counts these above
/// the result, up to `MAX_DELIVERY_HOPS`.
fn sender_hop(i: usize) -> (String, String) {
    h(
        "Received",
        &format!(
            "from relay{i}.spammer.example (relay{i}.spammer.example [203.0.113.{ip}]) by hop{i}.spammer.example with ESMTP id {i}; Tue, 1 Dec 2026 10:00:00 +0000",
            ip = i + 1
        ),
    )
}

#[test]
fn many_hops_above_a_result_are_capped_and_still_round_trip_and_are_not_believed() {
    // The real attack: the account's own hop on top (the intake rule keeps it and any store hops
    // before it), then a long run of ordinary sender hops the intake rule does not keep. split
    // keeps at most MAX_DELIVERY_HOPS + 2 of the hops above the topmost result; the rest go to the
    // block and come back through merge (#3289 review: a sender could once put many hops on the
    // working headers, held in memory for the whole mailbox and written to the mailbox file). The
    // same message without the sender hops vouches, so the refusal is those hops above the result.
    let named = account(&[NAMED]);
    let cap = crate::auth_results::MAX_DELIVERY_HOPS + 2;
    let senders = 30;
    // Positive control: the account's own hop alone above the result still vouches.
    let mut base = vec![own_hop()];
    base.extend(filters());
    base.push(filter_hop());
    assert!(pass(&named, &message(base)), "the account's own hop above the result vouches");
    // The attack: a long run of ordinary sender hops stacked above that own hop.
    let mut lines = vec![own_hop()];
    lines.extend((0..senders).map(sender_hop));
    lines.extend(filters());
    lines.push(filter_hop());
    let (working, block) = split(lines.clone());
    assert_eq!(merge(&working, &block.lines()), lines, "round-trips");
    let at_result = working.iter().position(|(n, _)| n.eq_ignore_ascii_case("Authentication-Results")).unwrap();
    let above = working[..at_result].iter().filter(|(n, _)| n.eq_ignore_ascii_case("Received")).count();
    assert_eq!(above, cap, "kept only the cap above the result");
    assert!(senders + 1 > cap, "the rest went to the block");
    assert!(!pass(&named, &message(lines)), "sender hops above the result: not believed");
}

#[test]
fn the_cap_keeps_the_boundary_that_was_believed_before() {
    // The placement believes a result with at most MAX_DELIVERY_HOPS store hops and one of the
    // account's own above it; the cap (two more) keeps every one of them, so that boundary still
    // vouches. One more store hop, which the placement refuses, is not believed (#3289 review).
    let named = account(&[NAMED]);
    let store = h("Received", "from smtp.mail.example by store.mail.example with LMTP id 9");
    let mut lines: Vec<(String, String)> = std::iter::repeat_n(store.clone(), crate::auth_results::MAX_DELIVERY_HOPS).collect();
    lines.push(own_hop());
    lines.extend(filters());
    lines.push(filter_hop());
    let m = message(lines.clone());
    assert!(pass(&named, &m), "MAX_DELIVERY_HOPS store hops plus one own above the result still vouches");
    let at_result = m.headers.iter().position(|(n, _)| n.eq_ignore_ascii_case("Authentication-Results")).unwrap();
    let above = m.headers[..at_result].iter().filter(|(n, _)| n.eq_ignore_ascii_case("Received")).count();
    assert_eq!(above, crate::auth_results::MAX_DELIVERY_HOPS + 1, "all the believable hops above are kept");
    // One more store hop above the result: the placement refuses it, so the message is not believed.
    let mut one_more = vec![store];
    one_more.extend(lines);
    assert!(!pass(&named, &message(one_more)), "one more store hop above the result is not believed");
}
