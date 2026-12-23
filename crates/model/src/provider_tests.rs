// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whose the Autodiscover a domain's DNS names is.

use proptest::prelude::*;

use super::*;

fn of(hosts: &[&str]) -> Autodiscover {
    by_autodiscover(&hosts.iter().map(|host| host.to_string()).collect::<Vec<_>>())
}

#[test]
fn a_hoster_s_or_the_organisation_s_own_autodiscover_is_an_exchange_server() {
    assert_eq!(of(&["autodiscover.de2.hoster.example"]), Autodiscover::Exchange);
    assert_eq!(of(&["Autodiscover.Example.ORG."]), Autodiscover::Exchange);
    assert_eq!(of(&["cpanelemaildiscovery.cpanel.net", "mail.example.org"]), Autodiscover::Exchange);
}

#[test]
fn microsoft_s_is_microsoft_365_whatever_else_is_named() {
    assert_eq!(of(&["autodiscover.outlook.com"]), Autodiscover::Microsoft);
    assert_eq!(of(&["autodiscover.example.org", "autodiscover.outlook.com."]), Autodiscover::Microsoft);
    // A look-alike is somebody else's.
    assert_eq!(of(&["autodiscover.evil-outlook.com"]), Autodiscover::Exchange);
}

#[test]
fn imap_autodiscover_and_nothing_are_nothing() {
    assert_eq!(of(&[]), Autodiscover::Nothing);
    assert_eq!(of(&["cpanelemaildiscovery.cpanel.net"]), Autodiscover::Nothing);
    assert_eq!(of(&["", " ", "localhost", "not a host", "user@example.org"]), Autodiscover::Nothing);
    // `cpanel.net` itself only, not a name that ends the same way.
    assert_eq!(of(&["autodiscover.notcpanel.net"]), Autodiscover::Exchange);
}

proptest! {
    #[test]
    fn any_hosts_never_panic(hosts in proptest::collection::vec(".{0,80}", 0..40)) {
        let _ = by_autodiscover(&hosts);
    }
}

#[test]
fn icloud_and_fastmail_have_dav_hosts_and_nobody_else_does() {
    let icloud = dav_by_domain("ICloud.com").unwrap();
    assert_eq!((icloud.caldav, icloud.carddav), ("https://caldav.icloud.com/", "https://contacts.icloud.com/"));
    assert_eq!(dav_by_domain("me.com"), Some(icloud));
    assert_eq!(dav_by_imap_host("imap.mail.me.com"), Some(icloud));
    let fastmail = dav_by_domain("fastmail.com").unwrap();
    assert_eq!((fastmail.caldav, fastmail.carddav), ("https://caldav.fastmail.com/", "https://carddav.fastmail.com/"));
    assert_eq!(dav_by_imap_host("imap.fastmail.com."), Some(fastmail));
    for other in ["gmail.com", "example.org", "evilicloud.com", "", "icloud.com.example.org"] {
        assert_eq!(dav_by_domain(other), None, "{other}");
    }
    assert_eq!(dav_by_imap_host("imap.example.org"), None);
}

#[test]
fn a_provider_s_password_goes_to_its_own_dav_hosts_only() {
    let icloud = dav_by_domain("icloud.com").unwrap();
    for host in ["caldav.icloud.com", "contacts.icloud.com", "p07-caldav.icloud.com", "P123-contacts.icloud.com", "p7-caldav.icloud.com."] {
        assert!(icloud.trusts(host), "{host}");
    }
    for host in [
        "icloud.com",
        "www.icloud.com",
        "p-caldav.icloud.com",
        "pxx-caldav.icloud.com",
        "p07-caldav.icloud.com.evil.example",
        "caldav.fastmail.com",
        "p07-carddav.icloud.com",
        "evil-p07-caldav.icloud.com",
    ] {
        assert!(!icloud.trusts(host), "{host}");
    }
    let fastmail = dav_by_domain("fastmail.com").unwrap();
    assert!(fastmail.trusts("caldav.fastmail.com") && fastmail.trusts("carddav.fastmail.com"));
    assert!(!fastmail.trusts("p07-caldav.fastmail.com") && !fastmail.trusts("caldav.icloud.com") && !fastmail.trusts("imap.fastmail.com"));
}

#[test]
fn infomaniak_s_dav_server_is_found_from_its_mail_server_only() {
    let infomaniak = dav_by_imap_host("Mail.Infomaniak.com.").unwrap();
    assert_eq!(
        (infomaniak.service, infomaniak.caldav, infomaniak.carddav),
        ("Infomaniak", "https://sync.infomaniak.com/", "https://sync.infomaniak.com/")
    );
    // Infomaniak hosts the owner's own domain: nothing is known from an address's domain.
    for domain in ["infomaniak.com", "infomaniak.ch", "sync.infomaniak.com", "mail.infomaniak.com"] {
        assert_eq!(dav_by_domain(domain), None, "{domain}");
    }
    // Only Infomaniak's own mail server, never a look-alike or a name under it.
    for host in
        ["mail.infomaniak.com.evil.example", "evilmail.infomaniak.com", "x.mail.infomaniak.com", "mail.infomaniak.ch", "imap.infomaniak.com", ""]
    {
        assert_eq!(dav_by_imap_host(host), None, "{host}");
    }
}

/// The hosts a preset names are exactly its two addresses' hosts: not a numbered one, not a
/// look-alike.
#[test]
fn a_preset_names_its_own_hosts_exactly() {
    let infomaniak = dav_by_imap_host("mail.infomaniak.com").unwrap();
    assert!(infomaniak.names("sync.infomaniak.com"));
    for host in ["SYNC.infomaniak.com", "sync.infomaniak.com.", "sync.infomaniak.com.example.net", "evil-sync.infomaniak.com", "infomaniak.com", ""] {
        assert!(!infomaniak.names(host), "{host}");
    }
    let icloud = dav_by_imap_host("imap.mail.me.com").unwrap();
    assert!(icloud.names("caldav.icloud.com") && icloud.names("contacts.icloud.com"));
    assert!(icloud.trusts("p07-caldav.icloud.com") && !icloud.names("p07-caldav.icloud.com"));
}

#[test]
fn an_infomaniak_password_goes_to_sync_infomaniak_com_only() {
    let infomaniak = dav_by_imap_host("mail.infomaniak.com").unwrap();
    assert!(infomaniak.trusts("sync.infomaniak.com") && infomaniak.trusts("SYNC.infomaniak.com."));
    for host in [
        "infomaniak.com",
        "mail.infomaniak.com",
        "p07-sync.infomaniak.com",
        "sync.infomaniak.com.evil.example",
        "evil-sync.infomaniak.com",
        "sync.infomaniak.ch",
        "caldav.icloud.com",
    ] {
        assert!(!infomaniak.trusts(host), "{host}");
    }
    // And no other provider's preset sends a password there.
    for other in [dav_by_domain("icloud.com").unwrap(), dav_by_domain("fastmail.com").unwrap()] {
        assert!(!other.trusts("sync.infomaniak.com"), "{}", other.service);
    }
}

#[test]
fn infomaniak_by_name_is_its_one_mail_server() {
    let infomaniak = by_name(" Infomaniak ").unwrap();
    assert_eq!((infomaniak.service, infomaniak.oauth, infomaniak.note), ("Infomaniak", None, ""));
    assert_eq!(infomaniak.incoming, Server { host: "mail.infomaniak.com".into(), port: 993, security: Security::Tls, trusted: String::new() });
    assert_eq!(infomaniak.outgoing, Server { host: "mail.infomaniak.com".into(), port: 587, security: Security::StartTls, trusted: String::new() });
    // Its own name is no address domain anybody has mail at.
    assert_eq!(by_domain("infomaniak.com"), None);
    assert_eq!(by_mx("mta-gw.infomaniak.ch"), None);
}

/// Every server a built-in preset names is one whose certificate the system always trusts: the
/// owner is never offered to trust another for it, and no pin reaches it (#1413). An app-password
/// account at Yahoo or iCloud hands its password over just as a Google one would.
#[test]
fn every_preset_server_is_a_major_providers() {
    let mut presets: Vec<Preset> = Vec::new();
    for domain in [
        "gmail.com",
        "googlemail.com",
        "icloud.com",
        "me.com",
        "mac.com",
        "fastmail.com",
        "fastmail.fm",
        "aol.com",
        "zoho.com",
        "zohomail.com",
        "gmx.com",
        "gmx.us",
        "gmx.net",
        "gmx.de",
        "gmx.at",
        "gmx.ch",
        "mail.com",
        "ymail.com",
        "rocketmail.com",
        "yahoo.com",
        "yahoo.co.uk",
        "yahoo.fr",
        "outlook.com",
        "hotmail.co.uk",
        "live.com.au",
        "msn.com",
    ] {
        presets.push(by_domain(domain).unwrap_or_else(|| panic!("{domain} has a preset")));
    }
    for name in ["microsoft", "outlook", "google", "yahoo", "icloud", "fastmail", "aol", "zoho", "infomaniak"] {
        presets.push(by_name(name).unwrap_or_else(|| panic!("{name} has a preset")));
    }
    for mx in [
        "example-org.mail.protection.outlook.com",
        "example.olc.protection.outlook.com",
        "mx1.pamx1.hotmail.com",
        "example.mx.microsoft",
        "aspmx.l.google.com",
        "mta5.am0.yahoodns.net",
        "mx01.mail.icloud.com",
        "in1-smtp.messagingengine.com",
        "mx.zoho.com",
        "mx00.ionos.co.uk",
        "mx00.1and1.co.uk",
        "mx00.ionos.de",
        "mx00.kundenserver.de",
        "mx00.ionos.es",
        "mx00.1and1.es",
        "mx00.ionos.fr",
        "mx00.1and1.fr",
        "mx00.ionos.it",
        "mx00.servercliente.it",
        "mx00.ionos.mx",
        "mx00.ionos.com",
        "mx00.1and1.com",
        "mx00.perfora.net",
    ] {
        presets.push(by_mx(mx).unwrap_or_else(|| panic!("{mx} has a preset")));
    }
    // And every name written in the lookups themselves, read from their source, so a new arm in
    // `by_domain`, `by_name` or `by_mx` is walked without being listed above.
    let source = include_str!("provider.rs");
    let body = |start: &str| -> Vec<&str> {
        let from = source.find(start).unwrap_or_else(|| panic!("{start} is in provider.rs"));
        let rest = &source[from..];
        let body = &rest[..rest.find("\n}\n").unwrap_or(rest.len())];
        body.split('"').skip(1).step_by(2).collect()
    };
    let mut walked = 0;
    for literal in body("pub fn by_domain") {
        presets.extend(by_domain(literal));
        walked += usize::from(by_domain(literal).is_some());
    }
    for literal in body("pub fn by_name") {
        presets.extend(by_name(literal));
        walked += usize::from(by_name(literal).is_some());
    }
    for literal in body("pub fn by_mx") {
        let host = format!("mx.{literal}");
        presets.extend(by_mx(&host));
        walked += usize::from(by_mx(&host).is_some());
    }
    assert!(walked > 40, "the lookups' names were found in the source ({walked})");
    for preset in presets {
        for host in [&preset.incoming.host, &preset.outgoing.host] {
            assert!(crate::is_major_provider_host(host), "{} {host}: a certificate could be trusted for it", preset.service);
        }
    }
    // A server of the owner's own, a bridge, and a look-alike stay theirs to trust.
    for host in ["127.0.0.1", "mail.example.org", "imap.mail.yahoo.com.evil.example", "notyahoo.com", "gmail.com.example", "webmail.com"] {
        assert!(!crate::is_major_provider_host(host), "{host}");
    }
}

#[test]
fn web_de_has_a_preset_of_its_own() {
    let tls = Security::Tls;
    for domain in ["web.de", "WEB.DE", " web.de "] {
        let p = by_domain(domain).unwrap();
        assert_eq!((p.service, p.oauth), ("WEB.DE", None), "{domain}");
        assert_eq!(p.incoming, server("imap.web.de", 993, tls), "{domain}");
        assert_eq!(p.outgoing, server("smtp.web.de", 587, Security::StartTls), "{domain}");
    }
    // Someone else's domain that merely ends like it is not WEB.DE's.
    for domain in ["evilweb.de", "web.de.example", "xweb.de"] {
        assert_eq!(by_domain(domain), None, "{domain}");
    }
}
