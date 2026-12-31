// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Microsoft 365 operated by 21Vianet (China): its sign-in, token, admin-consent and Graph
//! endpoints, scopes and identity tokens stay inside its own cloud, and its built-in worldwide
//! registration is never used there.

use mailcraft_charset::base64::URL_SAFE_NO_PAD;
use mailcraft_model::{Account, MicrosoftCloud, OAuth, OAuthProvider, Server};
use serde_json::{Value, json};

use super::*;
use crate::sync::token_may_go_to;

const TID: &str = "3a1c5e7b-9d2f-4a6c-8e0b-1d3f5a7c9e2b";
const CLIENT: &str = "11111111-2222-3333-4444-555555555555";
const NOW: i64 = 1_800_000_000;

fn china() -> OAuth {
    OAuth {
        provider: OAuthProvider::Microsoft,
        cloud: MicrosoftCloud::China,
        client_id: CLIENT.into(),
        tenant: "contoso.partner.onmschina.cn".into(),
        ..OAuth::default()
    }
}

fn token(claims: &Value) -> String {
    format!("{}.{}.sig", URL_SAFE_NO_PAD.encode(r#"{"typ":"JWT","alg":"RS256"}"#), URL_SAFE_NO_PAD.encode(claims.to_string()))
}

#[test]
fn a_china_cloud_sign_in_uses_china_addresses_and_scopes() {
    let oauth = china();
    for resource in [Resource::Mail, Resource::Graph, Resource::GraphMail, Resource::Smtp] {
        let endpoints = Endpoints::asking(&oauth, resource, false);
        assert!(
            endpoints.authorize.starts_with("https://login.partner.microsoftonline.cn/contoso.partner.onmschina.cn/oauth2/v2.0/authorize"),
            "{resource:?}: {}",
            endpoints.authorize
        );
        assert!(
            endpoints.token.starts_with("https://login.partner.microsoftonline.cn/contoso.partner.onmschina.cn/oauth2/v2.0/token"),
            "{resource:?}: {}",
            endpoints.token
        );
        assert!(!endpoints.scope.contains("graph.microsoft.com"), "{resource:?}: {}", endpoints.scope);
        assert!(!endpoints.scope.contains("outlook.office.com"), "{resource:?}: {}", endpoints.scope);
        assert!(!endpoints.consent.contains("graph.microsoft.com"), "{resource:?}: {}", endpoints.consent);
        assert!(!endpoints.fewer.contains("graph.microsoft.com"), "{resource:?}: {}", endpoints.fewer);
    }
    let mail = Endpoints::asking(&oauth, Resource::Mail, false);
    assert!(mail.scope.contains("https://partner.outlook.cn/IMAP.AccessAsUser.All"));
    assert!(mail.scope.contains("https://partner.outlook.cn/SMTP.Send"));
    let graph = Endpoints::asking(&oauth, Resource::GraphMail, false);
    assert!(graph.scope.contains("https://microsoftgraph.chinacloudapi.cn/Mail.ReadWrite"));
}

#[test]
fn a_china_cloud_admin_consent_uses_china_addresses_and_scopes() {
    let url = admin_consent_url(&china(), "").unwrap();
    assert!(url.starts_with("https://login.partner.microsoftonline.cn/organizations/v2.0/adminconsent?"), "{url}");
    assert!(!url.contains("graph.microsoft.com"), "{url}");
    assert!(url.contains("microsoftgraph.chinacloudapi.cn"), "{url}");
    assert!(url.contains("partner.outlook.cn"), "{url}");
}

#[test]
fn the_worldwide_built_in_client_id_is_refused_in_the_china_cloud() {
    let built_in = option_env!("MAILCRAFT_MS_CLIENT_ID").unwrap_or_default();
    if built_in.is_empty() {
        return;
    }
    let oauth = OAuth { client_id: built_in.into(), ..china() };
    let why = admin_consent_url(&oauth, "").unwrap_err().to_string();
    assert!(why.contains("portal.azure.cn"), "{why}");
    let global = OAuth { cloud: MicrosoftCloud::Global, client_id: built_in.into(), ..china() };
    assert!(admin_consent_url(&global, "").is_ok());
}

#[test]
fn an_identity_token_from_the_wrong_cloud_is_refused() {
    let expected = Expected { provider: OAuthProvider::Microsoft, cloud: MicrosoftCloud::China, client_id: CLIENT, issuer: "" };
    let claims = json!({
        "iss": format!("https://login.partner.microsoftonline.cn/{TID}/v2.0"),
        "aud": CLIENT,
        "tid": TID,
        "iat": NOW - 60,
        "exp": NOW + 3_540,
        "email": "ada@example.org",
    });
    let good = token(&claims);
    assert_eq!(vouched(&good, expected, NOW), Ok(()));

    // Microsoft's China cloud also issues tokens naming its older sign-in host as the issuer.
    let mut older = claims.clone();
    older["iss"] = json!(format!("https://login.chinacloudapi.cn/{TID}/v2.0"));
    assert_eq!(vouched(&token(&older), expected, NOW), Ok(()));

    let mut worldwide = claims.clone();
    worldwide["iss"] = json!(format!("https://login.microsoftonline.com/{TID}/v2.0"));
    assert!(vouched(&token(&worldwide), expected, NOW).is_err());
    let global_expected = Expected { cloud: MicrosoftCloud::Global, ..expected };
    assert_eq!(vouched(&token(&worldwide), global_expected, NOW), Ok(()));
    assert!(vouched(&good, global_expected, NOW).is_err());
    assert!(vouched(&token(&older), global_expected, NOW).is_err());
}

#[test]
fn extra_permissions_ask_the_china_cloud_too() {
    let oauth = china();
    for permission in [Permission::Tasks, Permission::SharedMail, Permission::SharedSend] {
        let endpoints = permission_endpoints(&oauth, permission);
        assert!(endpoints.scope.contains("microsoftgraph.chinacloudapi.cn"), "{permission:?}");
        assert!(!endpoints.scope.contains("graph.microsoft.com"), "{permission:?}");
    }
}

#[test]
fn a_china_cloud_token_never_goes_to_a_worldwide_mail_server() {
    let account = Account { oauth: Some(china()), ..Account::default() };
    let china_imap = Server { host: "partner.outlook.cn".into(), port: 993, security: mailcraft_model::Security::Tls };
    let china_smtp = Server { host: "smtp.partner.outlook.cn".into(), port: 587, security: mailcraft_model::Security::StartTls };
    let china_alt = Server { host: "smtp.office365.cn".into(), port: 587, security: mailcraft_model::Security::StartTls };
    assert!(token_may_go_to(&account, &china_imap, "").is_ok());
    assert!(token_may_go_to(&account, &china_smtp, "").is_ok());
    assert!(token_may_go_to(&account, &china_alt, "").is_ok());
    let global_imap = Server { host: "outlook.office365.com".into(), port: 993, security: mailcraft_model::Security::Tls };
    assert!(token_may_go_to(&account, &global_imap, "").is_err());

    let global_account = Account { oauth: Some(OAuth { cloud: MicrosoftCloud::Global, ..china() }), ..Account::default() };
    assert!(token_may_go_to(&global_account, &global_imap, "").is_ok());
    assert!(token_may_go_to(&global_account, &china_imap, "").is_err());
}
