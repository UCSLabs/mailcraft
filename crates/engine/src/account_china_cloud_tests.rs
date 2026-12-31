// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Microsoft 365 operated by 21Vianet (China) through the account commands: presets, saving the
//! cloud, rejecting a cloud where it doesn't belong, and not injecting the worldwide built-in
//! application id into a China cloud sign-in.

use mailcraft_model::{MicrosoftCloud, OAuth, OAuthProvider};
use serde_json::json;

use crate::Session;
use crate::sync_driver::credentials::{ClientIds, effective_oauth};

#[test]
fn a_china_cloud_preset_names_the_cloud_servers_and_oauth() {
    let mut s = Session::empty();
    let preset = s.run("account.preset", &json!({"email": "alice@contoso.partner.onmschina.cn"})).unwrap();
    assert_eq!(preset["cloud"], "china");
    assert_eq!(preset["auth"], "oauth2");
    assert_eq!(preset["provider"], "microsoft");
    assert_eq!(preset["incoming"]["host"], "partner.outlook.cn");
    assert_eq!(preset["outgoing"]["host"], "smtp.partner.outlook.cn");
    let worldwide = s.run("account.preset", &json!({"email": "alice@contoso.com", "provider": "microsoft"})).unwrap();
    assert!(worldwide.get("cloud").is_none(), "worldwide presets stay unchanged: {worldwide}");
}

#[test]
fn account_add_and_edit_keep_the_cloud_and_refuse_wrong_ones() {
    let mut s = Session::empty();
    let id = s
        .run(
            "account.add",
            &json!({
                "email": "alice@contoso.partner.onmschina.cn",
                "auth": "oauth2",
                "provider": "microsoft",
                "cloud": "china",
                "clientId": " china-app-id ",
                "incoming": {"host": "partner.outlook.cn", "port": 993},
                "outgoing": {"host": "smtp.partner.outlook.cn", "port": 587},
            }),
        )
        .unwrap()["id"]
        .clone();
    let account = s.mailbox.account(id.as_u64().unwrap()).unwrap();
    let oauth = account.oauth.as_ref().unwrap();
    assert_eq!(oauth.cloud, MicrosoftCloud::China);
    assert_eq!(oauth.client_id, "china-app-id");

    assert!(s.run("account.edit", &json!({"id": id, "cloud": "nowhere"})).is_err());
    assert!(s.run("account.edit", &json!({"id": id, "cloud": "global", "provider": "google"})).is_err());
    s.run("account.edit", &json!({"id": id, "cloud": "global"})).unwrap();
    let account = s.mailbox.account(id.as_u64().unwrap()).unwrap();
    assert_eq!(account.oauth.as_ref().unwrap().cloud, MicrosoftCloud::Global);
}

#[test]
fn the_worldwide_built_in_client_id_is_not_injected_into_the_china_cloud() {
    let ids = ClientIds { microsoft_chosen: "", microsoft_built_in: "6e83816e-f26c-455a-9253-494b784e61fa", google_chosen: "", google_built_in: "" };
    let china = OAuth { provider: OAuthProvider::Microsoft, cloud: MicrosoftCloud::China, ..OAuth::default() };
    assert!(effective_oauth(china.clone(), &ids).client_id.is_empty());
    let ids_chosen = ClientIds { microsoft_chosen: "china-app-id", ..ids };
    assert_eq!(effective_oauth(china, &ids_chosen).client_id, "china-app-id");
    let global = OAuth { provider: OAuthProvider::Microsoft, cloud: MicrosoftCloud::Global, ..OAuth::default() };
    assert_eq!(effective_oauth(global, &ids).client_id, ids.microsoft_built_in);
}
