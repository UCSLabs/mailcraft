// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Microsoft 365 operated by 21Vianet (China) is a separate cloud from the worldwide service:
//! its sign-in, Graph, mail scopes and mail servers never mix, while older mailbox files keep
//! working as worldwide accounts.

use crate::provider::{by_domain, by_mx, by_name};
use crate::{MicrosoftCloud, OAuth, OAuthProvider};

#[test]
fn the_worldwide_cloud_is_the_default_and_what_defaults_give() {
    assert_eq!(MicrosoftCloud::default(), MicrosoftCloud::Global);
    assert!(MicrosoftCloud::Global.is_global());
    assert!(!MicrosoftCloud::China.is_global());
    let global = OAuthProvider::Microsoft.defaults("contoso.com");
    assert_eq!(global.cloud, MicrosoftCloud::Global);
    assert_eq!(global.issuer, "https://login.microsoftonline.com/contoso.com/v2.0");
    assert_eq!(global.authorize, "https://login.microsoftonline.com/contoso.com/oauth2/v2.0/authorize");
    assert_eq!(global.token, "https://login.microsoftonline.com/contoso.com/oauth2/v2.0/token");
    assert_eq!(global.scopes, crate::oauth::MICROSOFT_MAIL_SCOPE);
}

#[test]
fn the_china_cloud_has_its_own_endpoints_scopes_and_hosts() {
    let china = OAuthProvider::Microsoft.defaults_for("contoso.partner.onmschina.cn", MicrosoftCloud::China);
    assert_eq!(china.cloud, MicrosoftCloud::China);
    assert_eq!(china.issuer, "https://login.partner.microsoftonline.cn/contoso.partner.onmschina.cn/v2.0");
    assert_eq!(china.authorize, "https://login.partner.microsoftonline.cn/contoso.partner.onmschina.cn/oauth2/v2.0/authorize");
    assert_eq!(china.token, "https://login.partner.microsoftonline.cn/contoso.partner.onmschina.cn/oauth2/v2.0/token");
    assert_eq!(china.scopes, crate::oauth::MICROSOFT_CHINA_MAIL_SCOPE);
    assert!(china.hosts.iter().all(|h| h.ends_with(".cn")));
    assert_eq!(MicrosoftCloud::China.graph(), "https://microsoftgraph.chinacloudapi.cn");
    assert_eq!(MicrosoftCloud::China.mail_resource(), "https://partner.outlook.cn");
    assert_eq!(MicrosoftCloud::China.login(), "https://login.partner.microsoftonline.cn");
    assert_eq!(MicrosoftCloud::China.issuers(), &["https://login.partner.microsoftonline.cn", "https://login.chinacloudapi.cn"]);
    assert_eq!(MicrosoftCloud::Global.issuers(), &["https://login.microsoftonline.com"]);
    // China's cloud has no personal accounts: an account with no tenant signs in for an organisation.
    let no_tenant = OAuthProvider::Microsoft.defaults_for("", MicrosoftCloud::China);
    assert!(no_tenant.authorize.starts_with("https://login.partner.microsoftonline.cn/organizations/"));
    let worldwide = OAuthProvider::Microsoft.defaults_for("", MicrosoftCloud::Global);
    assert!(worldwide.authorize.starts_with("https://login.microsoftonline.com/common/"));
}

#[test]
fn a_worldwide_scope_is_rewritten_for_the_china_cloud() {
    let global = "https://graph.microsoft.com/Mail.ReadWrite https://outlook.office.com/SMTP.Send offline_access";
    assert_eq!(MicrosoftCloud::Global.scope(global), global);
    assert_eq!(
        MicrosoftCloud::China.scope(global),
        "https://microsoftgraph.chinacloudapi.cn/Mail.ReadWrite https://partner.outlook.cn/SMTP.Send offline_access"
    );
}

#[test]
fn a_china_cloud_oauth_has_no_personal_accounts() {
    let oauth = OAuth { provider: OAuthProvider::Microsoft, cloud: MicrosoftCloud::China, ..OAuth::default() };
    assert!(!oauth.is_personal("someone@outlook.com"));
    assert!(!oauth.is_personal("someone@contoso.com"));
    assert_eq!(oauth.effective().cloud, MicrosoftCloud::China);
    let global = OAuth { provider: OAuthProvider::Microsoft, ..OAuth::default() };
    assert!(global.is_personal("someone@outlook.com"));
}

#[test]
fn an_old_mailbox_without_cloud_reads_as_worldwide_and_stays_worldwide() {
    let old = r#"{"provider":"microsoft","clientId":"my-app","tenant":"common"}"#;
    let oauth: OAuth = serde_json::from_str(old).unwrap();
    assert_eq!(oauth.cloud, MicrosoftCloud::Global);
    let written = serde_json::to_value(&oauth).unwrap();
    assert!(written.get("cloud").is_none(), "worldwide accounts need no new field: {written}");
    let china = OAuth { provider: OAuthProvider::Microsoft, cloud: MicrosoftCloud::China, ..oauth };
    let written = serde_json::to_value(&china).unwrap();
    assert_eq!(written["cloud"], "china");
    let back: OAuth = serde_json::from_value(written).unwrap();
    assert_eq!(back.cloud, MicrosoftCloud::China);
}

#[test]
fn the_china_cloud_preset_is_chosen_by_domain_mx_and_name() {
    let preset = by_domain("contoso.partner.onmschina.cn").unwrap();
    assert_eq!(preset.cloud, MicrosoftCloud::China);
    assert_eq!(preset.oauth, Some(OAuthProvider::Microsoft));
    assert_eq!(preset.incoming.host, "partner.outlook.cn");
    assert_eq!(preset.outgoing.host, "smtp.partner.outlook.cn");
    assert_eq!(by_mx("contoso.mail.protection.partner.outlook.cn").unwrap().cloud, MicrosoftCloud::China);
    assert_eq!(by_mx("mx.chinacloudapi.cn").unwrap().cloud, MicrosoftCloud::China);
    assert_eq!(by_name("Microsoft 365 China").unwrap().cloud, MicrosoftCloud::China);
    assert_eq!(by_name("Microsoft 365").unwrap().cloud, MicrosoftCloud::Global);
    assert_eq!(by_mx("contoso.mail.protection.outlook.com").unwrap().cloud, MicrosoftCloud::Global);
}
