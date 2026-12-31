// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Every Graph request goes to the Graph root of the cloud its account belongs to, and a job on
//! one thread never leaves its cloud behind for the next job.

use mailcraft_model::MicrosoftCloud;

use super::*;

#[test]
fn graph_requests_follow_the_accounts_cloud_and_restore_it_afterward() {
    assert_eq!(graph_base(), "https://graph.microsoft.com");
    let china = with_cloud(MicrosoftCloud::China, graph_base);
    assert_eq!(china, "https://microsoftgraph.chinacloudapi.cn");
    with_cloud(MicrosoftCloud::China, || {
        assert_eq!(graph_base(), "https://microsoftgraph.chinacloudapi.cn");
        assert_eq!(with_cloud(MicrosoftCloud::Global, graph_base), "https://graph.microsoft.com");
        assert_eq!(graph_base(), "https://microsoftgraph.chinacloudapi.cn");
    });
    assert_eq!(graph_base(), "https://graph.microsoft.com");
}
