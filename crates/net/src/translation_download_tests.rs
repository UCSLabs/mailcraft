// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

#[test]
fn accepts_only_pinned_download_hosts_on_the_standard_https_port() {
    for (url, allowed) in [
        ("https://argos-net.com/v1/model.argosmodel", true),
        ("https://data.argosopentech.com:443/argospm/v1/model.argosmodel", true),
        ("https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/en.onnx", true),
        ("https://release-assets.githubusercontent.com/example?key=asset", true),
        ("https://argos-net.com:8443/v1/model.argosmodel", false),
        ("https://argos-net.com.example.org/v1/model.argosmodel", false),
        ("http://127.0.0.1/model.argosmodel", false),
    ] {
        assert_eq!(Url::parse(url).is_ok_and(|url| is_model_host(&url)), allowed, "{url}");
    }
}
