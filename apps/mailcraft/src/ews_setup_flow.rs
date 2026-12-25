// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The host's side of Add Account for an Exchange server account (#252, E7): the search through
//! the strict stand-in for Autodiscover, and the test of the account through the host's own
//! transport against a loopback server that answers with the strict stand-in for Exchange Web
//! Services behind Basic, NTLM or Kerberos alone. Nothing leaves the machine; every name, address
//! and fingerprint is invented.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mailcraft_ews::standin::block_on;
use mailcraft_ews::standin_autodiscover::{AutodiscoverStandIn, Route, settings};
use mailcraft_ews::{HttpExchange, HttpRequest, HttpResponse, Secret, TransportError};
use mailcraft_net::{CertificateFault, CertificateInfo, CertificateProblem};
use mailcraft_ui_egui::ews_setup::{EwsConsentReason, EwsOlderEncryption, EwsSetupEnd, EwsSetupEvent, EwsSetupFailure, EwsSetupJob};

use crate::ews_setup::{Probed, Who, World, setup_with};
use crate::ews_up_flow::{Mode, PASSWORD, USER, serve};

const ME: &str = "ada@example.org";
const EWS: &str = "https://mail.example.org/EWS/Exchange.asmx";
const INTERNAL: &str = "https://exch01.corp.example.org/EWS/Exchange.asmx";

/// The world of one test: Autodiscover's stand-in, what the DNS says, and how the account's test
/// goes: scripted, or the host's own transport at a loopback server that stands in for `EWS`.
struct Fake {
    autodiscover: AutodiscoverStandIn,
    exchangers: Vec<String>,
    srv: Option<Vec<(String, u16)>>,
    scripted: Mutex<std::collections::VecDeque<Probed>>,
    /// Where the account is really tested.
    loopback: Option<String>,
    /// What the test of the account was asked: the address, whether a password was in the job, and
    /// the fingerprint trusted.
    probes: Mutex<Vec<(String, bool, String)>>,
    /// What each of those was told of the owner's answer about older encryption, in order.
    older: Mutex<Vec<bool>>,
    lookups: Mutex<Vec<String>>,
}

impl Fake {
    fn new(autodiscover: AutodiscoverStandIn) -> Fake {
        Fake {
            autodiscover,
            exchangers: Vec::new(),
            srv: None,
            scripted: Mutex::new(Default::default()),
            loopback: None,
            probes: Mutex::new(Vec::new()),
            older: Mutex::new(Vec::new()),
            lookups: Mutex::new(Vec::new()),
        }
    }

    /// The next test of the account, or look, comes out as `probed`: each scripted answer is given
    /// once, in the order given.
    fn scripted(self, probed: Probed) -> Fake {
        self.scripted.lock().unwrap().push_back(probed);
        self
    }
}

impl World for Fake {
    fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        block_on(self.autodiscover.exchange(request)).unwrap()
    }

    fn mail_exchangers(&self, domain: &str) -> Vec<String> {
        self.lookups.lock().unwrap().push(domain.to_owned());
        self.exchangers.clone()
    }

    fn srv(&self, _name: &str) -> (Option<Vec<(String, u16)>>, Vec<String>) {
        (self.srv.clone(), Vec::new())
    }

    fn probe(&self, url: &str, who: &Who, trusted: &str, older_encryption: bool) -> Probed {
        self.probes.lock().unwrap().push((url.to_owned(), !who.password.is_empty(), trusted.to_owned()));
        self.older.lock().unwrap().push(older_encryption);
        if let Some(probed) = self.scripted.lock().unwrap().pop_front() {
            return probed;
        }
        match &self.loopback {
            Some(loopback) => crate::ews_setup::Real.probe(loopback, who, trusted, older_encryption),
            None => Probed::Failed(EwsSetupFailure::Unreachable),
        }
    }

    fn look(&self, url: &str, trusted: &str, older_encryption: bool) -> Probed {
        self.probes.lock().unwrap().push((url.to_owned(), false, trusted.to_owned()));
        self.older.lock().unwrap().push(older_encryption);
        self.scripted.lock().unwrap().pop_front().unwrap_or(Probed::Failed(EwsSetupFailure::Unreachable))
    }
}

fn info(fingerprint: &str) -> CertificateInfo {
    CertificateInfo {
        fingerprint: fingerprint.into(),
        subject: "mail.example.org".into(),
        issuer: "An Invented CA".into(),
        not_before: 1_700_000_000,
        not_after: 1_900_000_000,
    }
}

fn make_job(email: &str, username: &str, password: &str, url: &str) -> (EwsSetupJob, Sender<bool>) {
    let (tx, answers) = channel();
    let job = EwsSetupJob {
        email: email.into(),
        username: username.into(),
        password: password.into(),
        url: url.into(),
        trusted: String::new(),
        older_encryption: false,
        certificate_only: false,
        cloud_archive: false,
        cancel: Arc::new(AtomicBool::new(false)),
        answers,
    };
    (job, tx)
}

/// The Autodiscover stand-in's user: its `BASIC` is "standin" and "password".
fn standin_job(url: &str) -> (EwsSetupJob, Sender<bool>) {
    make_job(ME, "standin", "password", url)
}

/// Runs a job to its end on this thread; what it told, in order.
fn run(world: &Fake, job: &EwsSetupJob) -> Vec<EwsSetupEvent> {
    let mut told = Vec::new();
    setup_with(world, job, &mut |event| told.push(event));
    told
}

fn ended(told: &[EwsSetupEvent]) -> EwsSetupEnd {
    match told.last() {
        Some(EwsSetupEvent::Finished(end)) => end.clone(),
        other => panic!("not finished: {other:?}"),
    }
}

fn document() -> Route {
    Route::Document(settings(INTERNAL, EWS, "exch01.corp.example.org"))
}

/// A loopback server that stands in for the Exchange server, with the sign-in Autodiscover's
/// stand-in takes.
fn server(mode: Mode) -> crate::ews_up_flow::Server {
    let server = serve(mode);
    if mode == Mode::Basic {
        server.standin.state().authorization = Secret::basic("standin", "password").unwrap().expose().to_owned();
    }
    server
}

#[test]
fn the_server_is_found_from_the_address_and_the_account_is_tried_at_it() {
    let standin = AutodiscoverStandIn::new().route("autodiscover.example.org", document());
    let loopback = server(Mode::Basic);
    let mut world = Fake::new(standin);
    world.loopback = Some(loopback.url.clone());
    let (job, _) = standin_job("");
    let told = run(&world, &job);
    // The external address is tried first (Outlook Anywhere's, which any network reaches).
    assert_eq!(ended(&told), EwsSetupEnd::Works { url: EWS.into(), signed_in_with: "basic".into(), cloud_archive: false, older_encryption: false });
    assert_eq!(told.len(), 1, "no question was asked");
    assert_eq!(world.lookups.lock().unwrap().as_slice(), ["example.org"], "only the domain goes to the DNS");
    // The sign-in went to the owner's own domain only.
    assert_eq!(world.autodiscover.hosts_sent_credentials(), ["autodiscover.example.org"]);
    assert_eq!(world.probes.lock().unwrap().as_slice(), [(EWS.to_owned(), true, String::new())]);
}

#[test]
fn a_typed_server_skips_autodiscover_and_the_dns_altogether() {
    let loopback = server(Mode::Basic);
    let world = Fake::new(AutodiscoverStandIn::new());
    let (job, _) = standin_job(&loopback.url);
    let mut world = world;
    world.loopback = Some(loopback.url.clone());
    let told = run(&world, &job);
    assert!(matches!(ended(&told), EwsSetupEnd::Works { ref signed_in_with, .. } if signed_in_with == "basic"));
    assert!(world.autodiscover.state().seen.is_empty(), "nothing was asked of the domain");
    assert!(world.lookups.lock().unwrap().is_empty() && world.autodiscover.hosts_asked().is_empty());
}

#[test]
fn the_account_is_tried_through_the_hosts_own_transport_with_ntlm_basic_or_neither() {
    // NTLM: chosen from the server's offer, the password never sent in Basic.
    let ntlm = server(Mode::Ntlm);
    let world = Fake::new(AutodiscoverStandIn::new());
    let (job, _) = make_job(ME, USER, PASSWORD, &ntlm.url);
    let probed = crate::ews_setup::Real.probe(&ntlm.url, &Who { email: ME.into(), username: USER.into(), password: PASSWORD.into() }, "", false);
    assert_eq!(probed, Probed::Works("ntlm"));
    assert!(ntlm.schemes.lock().unwrap().iter().all(|s| s.is_empty() || s == "ntlm"));
    // A wrong password is a refusal, not a mystery.
    let probed = crate::ews_setup::Real.probe(&ntlm.url, &Who { email: ME.into(), username: USER.into(), password: "wrong".into() }, "", false);
    assert_eq!(probed, Probed::Failed(EwsSetupFailure::SignInRefused));
    let basic = server(Mode::Basic);
    let probed = crate::ews_setup::Real.probe(&basic.url, &Who { email: ME.into(), username: "standin".into(), password: "wrong".into() }, "", false);
    assert_eq!(probed, Probed::Failed(EwsSetupFailure::SignInRefused));
    // Kerberos alone is said to be unsupported, in words, and is no wrong password.
    let kerberos = server(Mode::Kerberos);
    let probed = crate::ews_setup::Real.probe(&kerberos.url, &Who { email: ME.into(), username: USER.into(), password: PASSWORD.into() }, "", false);
    assert_eq!(probed, Probed::Failed(EwsSetupFailure::SignInNotSupported));
    drop((world, job));
}

#[test]
fn an_address_that_nobody_answers_at_is_unreachable() {
    let world = Fake::new(AutodiscoverStandIn::new());
    let (job, _) = standin_job("");
    assert_eq!(ended(&run(&world, &job)), EwsSetupEnd::Failed(EwsSetupFailure::Unreachable));
    assert!(world.probes.lock().unwrap().is_empty());
}

#[test]
fn a_host_outside_the_domain_is_asked_about_and_gets_no_password_before_a_yes() {
    for yes in [true, false] {
        let standin = AutodiscoverStandIn::new()
            .route("example.org", Route::Redirect(302, "https://autodiscover.other.example/autodiscover/autodiscover.xml".into()))
            .route("autodiscover.other.example", document());
        let mut world = Fake::new(standin).scripted(Probed::Works("basic"));
        world.srv = None;
        let (job, answers) = standin_job("");
        let (events, seen): (Sender<EwsSetupEvent>, Receiver<EwsSetupEvent>) = channel();
        let (told, hosts_at_the_question) = std::thread::scope(|scope| {
            let world = &world;
            scope.spawn(move || setup_with(world, &job, &mut |event| events.send(event).unwrap()));
            let first = seen.recv_timeout(Duration::from_secs(10)).expect("the owner is asked");
            // The question is out and nothing is answered: what was sent where, so far.
            let credentials = world.autodiscover.hosts_sent_credentials();
            answers.send(yes).unwrap();
            let mut told = vec![first];
            while let Ok(event) = seen.recv_timeout(Duration::from_secs(10)) {
                let done = matches!(event, EwsSetupEvent::Finished(_));
                told.push(event);
                if done {
                    break;
                }
            }
            (told, credentials)
        });
        assert_eq!(told[0], EwsSetupEvent::Consent { host: "autodiscover.other.example".into(), reason: EwsConsentReason::Redirect });
        assert!(!hosts_at_the_question.iter().any(|host| host == "autodiscover.other.example"), "{hosts_at_the_question:?}");
        if yes {
            assert!(matches!(ended(&told), EwsSetupEnd::Works { .. }), "{told:?}");
        } else {
            assert!(!world.autodiscover.hosts_sent_credentials().iter().any(|host| host.ends_with("other.example")));
            assert!(matches!(ended(&told), EwsSetupEnd::Failed(_)), "{told:?}");
            assert!(world.probes.lock().unwrap().is_empty(), "no account test: nothing is sent to a host that was declined");
        }
    }
}

#[test]
fn a_giving_up_while_the_question_is_open_ends_the_job_quietly() {
    let standin = AutodiscoverStandIn::new()
        .route("example.org", Route::Redirect(302, "https://autodiscover.other.example/autodiscover/autodiscover.xml".into()))
        .route("autodiscover.other.example", document());
    let world = Fake::new(standin);
    let (job, _answers) = standin_job("");
    let told: Arc<Mutex<Vec<EwsSetupEvent>>> = Default::default();
    let cancel = job.cancel.clone();
    std::thread::scope(|scope| {
        let (world, told) = (&world, told.clone());
        let seen = told.clone();
        let handle = scope.spawn(move || setup_with(world, &job, &mut |event| told.lock().unwrap().push(event)));
        for _ in 0..1_000 {
            if !seen.lock().unwrap().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        cancel.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    });
    let told = told.lock().unwrap();
    assert_eq!(told.len(), 1, "the question, and no ending");
    assert!(matches!(told[0], EwsSetupEvent::Consent { .. }));
    assert!(world.probes.lock().unwrap().is_empty());
}

#[test]
fn a_mailbox_in_microsoft_365_stops_the_search_and_nothing_is_sent_to_anyone() {
    // By the domain's mail exchangers, before anything is asked.
    let mut world = Fake::new(AutodiscoverStandIn::new().route("autodiscover.example.org", document()));
    world.exchangers = vec!["example-org.mail.protection.outlook.com".into()];
    let (job, _) = standin_job("");
    let told = run(&world, &job);
    assert_eq!(ended(&told), EwsSetupEnd::ExchangeOnline);
    assert!(world.autodiscover.state().seen.is_empty(), "nothing was asked of the domain");
    assert!(world.probes.lock().unwrap().is_empty());
    // By Autodiscover's own redirect to Microsoft's host: asked nothing there.
    let standin = AutodiscoverStandIn::new()
        .route("example.org", Route::Redirect(302, "https://autodiscover.outlook.com/autodiscover/autodiscover.xml".into()))
        .route("autodiscover.outlook.com", document());
    let world = Fake::new(standin);
    let (job, _) = standin_job("");
    assert_eq!(ended(&run(&world, &job)), EwsSetupEnd::ExchangeOnline);
    assert!(!world.autodiscover.hosts_asked().iter().any(|host| host.ends_with("outlook.com")));
    assert!(world.probes.lock().unwrap().is_empty());
    // And by the address itself.
    let world = Fake::new(AutodiscoverStandIn::new());
    let (job, _) = job_for("ada@outlook.com");
    assert_eq!(ended(&run(&world, &job)), EwsSetupEnd::ExchangeOnline);
    assert!(world.autodiscover.state().seen.is_empty());
}

fn job_for(email: &str) -> (EwsSetupJob, Sender<bool>) {
    make_job(email, "standin", "password", "")
}

#[test]
fn nothing_is_found_and_the_reason_is_a_kind_not_a_server_s_words() {
    for (route, said) in [
        (Route::Status(404), EwsSetupFailure::NoAutodiscover),
        (Route::TlsFails, EwsSetupFailure::SecureConnection),
        (Route::Bytes(b"not xml <<<".to_vec()), EwsSetupFailure::Unreadable),
        (Route::Challenge("Basic realm=\"x\"".into()), EwsSetupFailure::SignInRefused),
    ] {
        let world = Fake::new(AutodiscoverStandIn::new().route("autodiscover.example.org", route));
        let (job, _) = standin_job("");
        let end = ended(&run(&world, &job));
        let EwsSetupEnd::Failed(failure) = end else { panic!("{end:?}") };
        // (A host that only says no is "no automatic setup"; what is more telling wins.)
        assert!(failure == said || failure == EwsSetupFailure::NoAutodiscover, "{said:?}: {failure:?}");
    }
    // A bad address can't be looked for.
    let world = Fake::new(AutodiscoverStandIn::new());
    let (job, _) = job_for("not an address");
    assert_eq!(ended(&run(&world, &job)), EwsSetupEnd::Failed(EwsSetupFailure::BadSettings));
    // A password that can't be sent (a control character) is said before any request.
    let (job, _) = make_job(ME, "standin", "pass\nword", "");
    assert_eq!(ended(&run(&world, &job)), EwsSetupEnd::Failed(EwsSetupFailure::BadSettings));
    assert!(world.autodiscover.state().seen.is_empty());
}

#[test]
fn a_certificate_the_system_does_not_trust_ends_the_test_with_the_question_and_nothing_else() {
    for (problem, changed) in
        [(CertificateProblem::NotTrusted(info(&"ab".repeat(32))), false), (CertificateProblem::Changed(info(&"cd".repeat(32))), true)]
    {
        let world = Fake::new(AutodiscoverStandIn::new()).scripted(Probed::Certificate(problem.clone()));
        let (job, _) = standin_job(EWS);
        let end = ended(&run(&world, &job));
        let EwsSetupEnd::Certificate(question) = end else { panic!("{end:?}") };
        assert_eq!((question.url.as_str(), question.changed), (EWS, changed));
        assert_eq!(question.fingerprint, problem.info().fingerprint);
        assert_eq!((question.subject.as_str(), question.issuer.as_str()), ("mail.example.org", "An Invented CA"));
        assert_eq!((question.not_before, question.not_after), (1_700_000_000, 1_900_000_000));
    }
}

#[test]
fn a_certificate_nobody_may_trust_is_told_in_words_and_never_offered() {
    for (fault, said) in [
        (CertificateFault::Expired, mailcraft_ui_egui::ews_setup::EwsCertificateFault::Expired),
        (CertificateFault::NotYetValid, mailcraft_ui_egui::ews_setup::EwsCertificateFault::NotYetValid),
        (CertificateFault::WrongName, mailcraft_ui_egui::ews_setup::EwsCertificateFault::WrongName),
    ] {
        let world =
            Fake::new(AutodiscoverStandIn::new()).scripted(Probed::Certificate(CertificateProblem::Unacceptable(fault, info(&"ab".repeat(32)))));
        let (job, _) = standin_job(EWS);
        assert_eq!(ended(&run(&world, &job)), EwsSetupEnd::Failed(EwsSetupFailure::Certificate(said)));
    }
}

#[test]
fn the_fingerprint_the_owner_agreed_to_goes_with_the_next_test_and_the_certificate_alone_can_be_looked_at() {
    let world = Fake::new(AutodiscoverStandIn::new()).scripted(Probed::Works("basic"));
    let (mut job, _) = standin_job(EWS);
    job.trusted = "ab".repeat(32);
    assert!(matches!(ended(&run(&world, &job)), EwsSetupEnd::Works { .. }));
    assert_eq!(world.probes.lock().unwrap().as_slice(), [(EWS.to_owned(), true, "ab".repeat(32))]);
    // A look at the certificate sends no password and signs nobody in.
    let world = Fake::new(AutodiscoverStandIn::new()).scripted(Probed::Certificate(CertificateProblem::Changed(info(&"cd".repeat(32)))));
    let (mut job, _) = make_job(ME, "", "", EWS);
    (job.certificate_only, job.trusted) = (true, "ab".repeat(32));
    let end = ended(&run(&world, &job));
    assert!(matches!(end, EwsSetupEnd::Certificate(ref q) if q.changed && q.fingerprint == "cd".repeat(32)));
    assert_eq!(world.probes.lock().unwrap().as_slice(), [(EWS.to_owned(), false, "ab".repeat(32))]);
    // Fine now.
    let world = Fake::new(AutodiscoverStandIn::new()).scripted(Probed::Works("basic"));
    assert_eq!(ended(&run(&world, &job)), EwsSetupEnd::CertificateFine);
}

#[test]
fn a_server_that_offers_only_older_encryption_ends_the_test_with_the_question_and_works_once_agreed() {
    let asked = |url: &str, cloud_archive: bool| EwsSetupEnd::OlderEncryption(EwsOlderEncryption { url: url.to_owned(), cloud_archive });
    // Not agreed: the test ends with the question for this server's address, and nothing else.
    let world = Fake::new(AutodiscoverStandIn::new()).scripted(Probed::OlderEncryption);
    let (job, _) = standin_job(EWS);
    assert_eq!(ended(&run(&world, &job)), asked(EWS, false));
    assert_eq!(world.older.lock().unwrap().as_slice(), [false]);
    // A look at the certificate alone finds it too.
    let world = Fake::new(AutodiscoverStandIn::new()).scripted(Probed::OlderEncryption);
    let (mut job, _) = make_job(ME, "", "", EWS);
    job.certificate_only = true;
    assert_eq!(ended(&run(&world, &job)), asked(EWS, false));
    // Agreed: the next test tries MailCraft's own encryption first, and the owner's yes goes with
    // its own requests only where the server offers nothing newer; the account keeps it.
    let world = Fake::new(AutodiscoverStandIn::new()).scripted(Probed::OlderEncryption).scripted(Probed::Works("basic"));
    let (mut job, _) = standin_job(EWS);
    job.older_encryption = true;
    assert!(matches!(ended(&run(&world, &job)), EwsSetupEnd::Works { older_encryption: true, .. }));
    assert_eq!(world.older.lock().unwrap().as_slice(), [false, true]);
    // Not agreed, and not needed: nothing of it goes with the requests.
    let world = Fake::new(AutodiscoverStandIn::new()).scripted(Probed::Works("basic"));
    let (job, _) = standin_job(EWS);
    assert!(matches!(ended(&run(&world, &job)), EwsSetupEnd::Works { older_encryption: false, .. }));
    assert_eq!(world.older.lock().unwrap().as_slice(), [false]);
    // And a look at a saved account's certificate, whose owner had agreed: no question again.
    let world = Fake::new(AutodiscoverStandIn::new()).scripted(Probed::Works("basic"));
    let (mut job, _) = make_job(ME, "", "", EWS);
    (job.certificate_only, job.older_encryption) = (true, true);
    assert_eq!(ended(&run(&world, &job)), EwsSetupEnd::CertificateFine);
    assert_eq!(world.older.lock().unwrap().as_slice(), [true]);
}

/// Runs a job to its end on a thread of its own, answering each question in turn from `yes`
/// (then no); what it told, in order, and the hosts that had been sent a sign-in when the first
/// question came.
fn answering(world: &Fake, job: EwsSetupJob, answers: Sender<bool>, yes: &[bool]) -> (Vec<EwsSetupEvent>, Vec<String>) {
    let (events, seen): (Sender<EwsSetupEvent>, Receiver<EwsSetupEvent>) = channel();
    std::thread::scope(|scope| {
        scope.spawn(move || setup_with(world, &job, &mut |event| events.send(event).unwrap()));
        let (mut told, mut at_first, mut at) = (Vec::new(), None, 0);
        while let Ok(event) = seen.recv_timeout(Duration::from_secs(10)) {
            let done = matches!(event, EwsSetupEvent::Finished(_));
            if matches!(event, EwsSetupEvent::Consent { .. }) {
                at_first.get_or_insert_with(|| world.autodiscover.hosts_sent_credentials());
                answers.send(yes.get(at).copied().unwrap_or(false)).unwrap();
                at += 1;
            }
            told.push(event);
            if done {
                break;
            }
        }
        (told, at_first.unwrap_or_default())
    })
}

/// The owner is asked about a host of the search that offers only older encryption before anything
/// is sent to it (#1881), and the yes is for that host and no other (#3109): the Exchange server
/// found through it is asked about by its own name before a password goes there with older
/// encryption. One question is enough when both are the same server.
#[test]
fn a_yes_to_a_search_hosts_older_encryption_is_no_yes_to_the_exchange_server_found_through_it() {
    let asked = || EwsSetupEvent::Consent { host: "autodiscover.example.org".into(), reason: EwsConsentReason::OlderEncryption };
    let standin = AutodiscoverStandIn::new().route("autodiscover.example.org", Route::OlderOnly(Box::new(document())));
    let world = Fake::new(standin).scripted(Probed::OlderEncryption);
    let (job, answers) = standin_job("");
    let (told, sent_before) = answering(&world, job, answers, &[true]);
    assert_eq!(told[0], asked());
    assert!(sent_before.is_empty(), "nothing went with a sign-in before the yes: {sent_before:?}");
    assert_eq!(ended(&told), EwsSetupEnd::OlderEncryption(EwsOlderEncryption { url: EWS.into(), cloud_archive: false }));
    assert!(world.older.lock().unwrap().iter().all(|older| !older), "the Exchange server was sent the sign-in with older encryption");
    assert_eq!(world.autodiscover.hosts_sent_credentials(), ["autodiscover.example.org"]);
    // The Exchange server is that same host: the yes is for it, and the account keeps it.
    let same = "https://autodiscover.example.org/EWS/Exchange.asmx";
    let standin = AutodiscoverStandIn::new()
        .route("autodiscover.example.org", Route::OlderOnly(Box::new(Route::Document(settings(same, same, "exch01.corp.example.org")))));
    let world = Fake::new(standin).scripted(Probed::OlderEncryption).scripted(Probed::Works("basic"));
    let (job, answers) = standin_job("");
    let (told, _) = answering(&world, job, answers, &[true]);
    assert_eq!((told.len(), &told[0]), (2, &asked()), "one question: {told:?}");
    assert!(matches!(ended(&told), EwsSetupEnd::Works { older_encryption: true, .. }), "{told:?}");
    assert_eq!(world.older.lock().unwrap().as_slice(), [false, true], "newer encryption first, then the owner's yes");
    // The Exchange server offers newer encryption: nothing more is asked, and the account keeps no yes.
    let standin = AutodiscoverStandIn::new().route("autodiscover.example.org", Route::OlderOnly(Box::new(document())));
    let world = Fake::new(standin).scripted(Probed::Works("basic"));
    let (job, answers) = standin_job("");
    let (told, _) = answering(&world, job, answers, &[true]);
    assert!(matches!(ended(&told), EwsSetupEnd::Works { older_encryption: false, .. }), "{told:?}");
    assert_eq!(world.older.lock().unwrap().as_slice(), [false]);
}

/// Every address the search found is tried with newer encryption before the owner is asked about
/// one that offers only older encryption (#3109); a password turned down is still tried nowhere else.
#[test]
fn an_address_that_works_with_newer_encryption_is_used_before_older_encryption_is_asked_about() {
    let search = |second: Probed| {
        let standin = AutodiscoverStandIn::new().route("autodiscover.example.org", document());
        let world = Fake::new(standin).scripted(Probed::OlderEncryption).scripted(second);
        let (job, _) = standin_job("");
        let end = ended(&run(&world, &job));
        assert_eq!(world.probes.lock().unwrap().iter().map(|p| p.0.clone()).collect::<Vec<_>>(), [EWS, INTERNAL]);
        assert!(world.older.lock().unwrap().iter().all(|older| !older));
        end
    };
    let works = search(Probed::Works("ntlm"));
    assert!(matches!(works, EwsSetupEnd::Works { ref url, older_encryption: false, .. } if url == INTERNAL), "{works:?}");
    assert_eq!(search(Probed::Failed(EwsSetupFailure::SignInRefused)), EwsSetupEnd::Failed(EwsSetupFailure::SignInRefused));
    // Neither says more than the first, which is asked about.
    let question = EwsSetupEnd::OlderEncryption(EwsOlderEncryption { url: EWS.into(), cloud_archive: false });
    for second in [Probed::OlderEncryption, Probed::Failed(EwsSetupFailure::Unreachable), Probed::Failed(EwsSetupFailure::NotExchange)] {
        assert_eq!(search(second), question);
    }
}

/// A no sends that host nothing: the next is asked about, and with none left the end says why.
/// The domain's web site isn't asked about when its Autodiscover host answers (#3109).
#[test]
fn a_no_to_a_search_host_s_older_encryption_sends_it_nothing() {
    let older = |host: &str| EwsSetupEvent::Consent { host: host.into(), reason: EwsConsentReason::OlderEncryption };
    let web_site = || Route::OlderOnly(Box::new(document()));
    let standin = AutodiscoverStandIn::new().route("example.org", web_site()).route("autodiscover.example.org", document());
    let world = Fake::new(standin).scripted(Probed::Works("basic"));
    let (job, answers) = standin_job("");
    let (told, _) = answering(&world, job, answers, &[false]);
    assert_eq!(told.len(), 1, "nothing is asked: {told:?}");
    assert!(matches!(ended(&told), EwsSetupEnd::Works { .. }), "{told:?}");
    assert_eq!(world.autodiscover.hosts_sent_credentials(), ["autodiscover.example.org"]);
    // Every host said no to: the end says why.
    let standin = AutodiscoverStandIn::new().route("example.org", web_site()).route("autodiscover.example.org", web_site());
    let world = Fake::new(standin);
    let (job, answers) = standin_job("");
    let (told, _) = answering(&world, job, answers, &[false, false]);
    assert_eq!(told[..2], [older("autodiscover.example.org"), older("example.org")]);
    assert_eq!(ended(&told), EwsSetupEnd::Failed(EwsSetupFailure::OlderEncryption));
    assert!(world.probes.lock().unwrap().is_empty() && world.autodiscover.hosts_sent_credentials().is_empty());
}

/// The online archive a search found kept in Exchange Online (#1818) holds through the question
/// of older encryption, as it does through the certificate's (#1881 review).
#[test]
fn the_cloud_archive_a_search_found_holds_through_the_older_encryption_question() {
    let world = Fake::new(AutodiscoverStandIn::new()).scripted(Probed::OlderEncryption);
    let (mut job, _) = standin_job(EWS);
    job.cloud_archive = true;
    assert_eq!(ended(&run(&world, &job)), EwsSetupEnd::OlderEncryption(EwsOlderEncryption { url: EWS.to_owned(), cloud_archive: true }));
}

#[test]
fn a_look_at_a_loopback_server_finds_nothing_to_ask() {
    let loopback = server(Mode::Basic);
    assert_eq!(crate::ews_setup::Real.look(&loopback.url, "", false), Probed::Works("basic"));
    assert!(matches!(crate::ews_setup::Real.look("not an address", "", false), Probed::Failed(EwsSetupFailure::BadSettings)));
    // A server that isn't there: no one answers.
    assert!(matches!(crate::ews_setup::Real.look("http://127.0.0.1:1/EWS/Exchange.asmx", "", false), Probed::Failed(_)));
}

#[test]
fn the_first_address_that_answers_decides_and_a_second_is_tried_only_when_nobody_answered_at_the_first() {
    let mut world = Fake::new(AutodiscoverStandIn::new().route("autodiscover.example.org", document()));
    // Both addresses are tried when the first isn't there: here neither is.
    let (job, _) = standin_job("");
    let end = ended(&run(&world, &job));
    assert_eq!(end, EwsSetupEnd::Failed(EwsSetupFailure::Unreachable));
    assert_eq!(world.probes.lock().unwrap().iter().map(|p| p.0.clone()).collect::<Vec<_>>(), [EWS, INTERNAL]);
    // A refusal of the password ends it at the first: the second would be asked with the same one.
    world =
        Fake::new(AutodiscoverStandIn::new().route("autodiscover.example.org", document())).scripted(Probed::Failed(EwsSetupFailure::SignInRefused));
    let (job, _) = standin_job("");
    assert_eq!(ended(&run(&world, &job)), EwsSetupEnd::Failed(EwsSetupFailure::SignInRefused));
    assert_eq!(world.probes.lock().unwrap().len(), 1);
}

#[test]
fn a_run_says_how_it_signed_in_for_file_info() {
    for (mode, want) in [(Mode::Ntlm, "ntlm"), (Mode::Basic, "basic")] {
        let server = serve(mode);
        let request =
            mailcraft_model::sync::EwsMailRequest { url: server.url.clone(), email: ME.into(), username: USER.into(), ..Default::default() };
        let mut pieces = Vec::new();
        crate::ews_runner::run_mail_with(&request, PASSWORD, &AtomicBool::new(false), &mut |piece| pieces.push(piece));
        let last = pieces.last().expect("the run ended");
        assert_eq!((last.partial, last.signed_in_with.as_str()), (false, want));
        assert!(last.check().is_ok(), "the piece is one the engine takes in");
    }
}

#[test]
fn a_typed_address_on_a_microsoft_host_is_handed_over_and_nothing_is_sent() {
    for url in [
        "https://outlook.office365.com/EWS/Exchange.asmx",
        "https://outlook.office.com/EWS/Exchange.asmx",
        "https://OUTLOOK.Office365.com./EWS/Exchange.asmx",
        "https://mail.outlook.com/EWS/Exchange.asmx",
    ] {
        let world = Fake::new(AutodiscoverStandIn::new());
        let (job, _) = make_job(ME, USER, PASSWORD, url);
        assert_eq!(ended(&run(&world, &job)), EwsSetupEnd::ExchangeOnline, "{url}");
        assert!(world.probes.lock().unwrap().is_empty(), "no sign-in went to {url}");
        assert!(world.autodiscover.state().seen.is_empty() && world.lookups.lock().unwrap().is_empty(), "{url}");
        // The certificate review, which signs nobody in, is no way round it either.
        let (mut job, _) = make_job(ME, USER, "", url);
        job.certificate_only = true;
        assert_eq!(ended(&run(&world, &job)), EwsSetupEnd::ExchangeOnline, "{url}");
    }
    // An organisation's own server that merely looks alike is its own.
    assert!(!crate::ews_setup::on_microsoft("https://outlook.abc.com/EWS/Exchange.asmx"));
    assert!(!crate::ews_setup::on_microsoft("https://evil-office365.com/EWS/Exchange.asmx"));
}

#[test]
fn a_run_for_an_account_on_a_microsoft_host_is_refused_before_any_request() {
    let request = mailcraft_model::sync::EwsMailRequest {
        url: "https://outlook.office365.com/EWS/Exchange.asmx".into(),
        email: ME.into(),
        ..Default::default()
    };
    let mut pieces = Vec::new();
    crate::ews_runner::run_mail_with(&request, PASSWORD, &AtomicBool::new(false), &mut |piece| pieces.push(piece));
    assert_eq!(pieces.len(), 1);
    assert!(pieces[0].errors.iter().any(|line| line.contains("Microsoft")), "{:?}", pieces[0].errors);
    assert!(crate::ews_runner::client("https://outlook.office365.com/EWS/Exchange.asmx", "ada", ME, PASSWORD).is_err());
}

/// A test made again at an address a search found, after the owner trusted its certificate, keeps
/// what that search found of the online archive (#1818 review): one kept in Exchange Online is
/// still told of, never dropped by the certificate's question. A typed address says nothing of it.
#[test]
fn the_cloud_archive_a_search_found_holds_through_the_certificate_question() {
    let world = Fake::new(AutodiscoverStandIn::new()).scripted(Probed::Works("basic"));
    let (mut job, _) = standin_job(EWS);
    (job.trusted, job.cloud_archive) = ("ab".repeat(32), true);
    assert_eq!(
        ended(&run(&world, &job)),
        EwsSetupEnd::Works { url: EWS.into(), signed_in_with: "basic".into(), cloud_archive: true, older_encryption: false }
    );
    // (A scripted answer is given once: a fresh world for the typed address.)
    let world = Fake::new(AutodiscoverStandIn::new()).scripted(Probed::Works("basic"));
    let (job, _) = standin_job(EWS);
    assert!(matches!(ended(&run(&world, &job)), EwsSetupEnd::Works { cloud_archive: false, .. }));
}
