// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a server says about where public folder requests go is held to what a header field may
//! carry.

use super::*;

#[test]
fn only_an_address_like_word_becomes_a_header_value() {
    assert_eq!(header_value(" pf@example.org ").as_deref(), Some("pf@example.org"));
    for hostile in ["", "no-at-sign", "a@b\r\nX-Evil: 1", "a b@example.org", "a@example.org\0", "ä@example.org"] {
        assert_eq!(header_value(hostile), None, "{hostile:?}");
    }
    assert_eq!(header_value(&format!("{}@example.org", "a".repeat(400))), None);
}

#[test]
fn a_replica_list_names_its_mailbox_by_a_guid_or_not_at_all() {
    let list = b"1EC2A236-ED93-4F88-B9C6-33E63FA4AA44\0";
    assert_eq!(guid(list).as_deref(), Some("1ec2a236-ed93-4f88-b9c6-33e63fa4aa44"));
    assert_eq!(guid(b"1ec2a236"), None);
    assert_eq!(guid(b"1ec2a236_ed93_4f88_b9c6_33e63fa4aa44"), None);
    assert_eq!(guid(&[0xff; 40]), None);
}

#[test]
fn settings_an_answer_doesnt_give_whole_make_no_route() {
    let answer = |settings: &str| format!("<a><UserSettings>{settings}</UserSettings></a>");
    let one = |name: &str, value: &str| format!("<UserSetting><Name>{name}</Name><Value>{value}</Value></UserSetting>");
    let both = one("PublicFolderInformation", "tree@example.org") + &one("InternalRpcClientServer", "box@example.org");
    assert!(hierarchy_of(answer(&both).as_bytes()).is_some());
    assert_eq!(hierarchy_of(answer(&one("PublicFolderInformation", "tree@example.org")).as_bytes()), None);
    assert_eq!(hierarchy_of(b"not xml <"), None);
}

#[test]
fn a_replica_reply_of_another_length_than_asked_says_nothing_of_any_folder() {
    let one =
        "<m:GetFolderResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Folders/></m:GetFolderResponseMessage>";
    let xml = format!(
        "<s:Envelope xmlns:s=\"{SOAP}\" xmlns:m=\"{MESSAGES}\" xmlns:t=\"{TYPES}\"><s:Body><m:GetFolderResponse><m:ResponseMessages>{one}\
         </m:ResponseMessages></m:GetFolderResponse></s:Body></s:Envelope>"
    );
    let reply = Reply::parse(xml.as_bytes()).unwrap();
    let one_asked = [FolderId::new("pf-a").unwrap()];
    assert_eq!(read_replicas(&reply, &one_asked).unwrap(), [None]);
    let two_asked = [FolderId::new("pf-a").unwrap(), FolderId::new("pf-b").unwrap()];
    assert!(read_replicas(&reply, &two_asked).is_err());
}

/// Two folders asked, both answered — in the asked order, and swapped. Each answer's own folder
/// id decides whose mailbox it names: an out-of-order server must not hand B's mailbox to A
/// (#1270 review).
#[test]
fn a_replica_answer_only_routes_the_folder_it_names() {
    let value = "MWVjMmEyMzYtZWQ5My00Zjg4LWI5YzYtMzNlNjNmYTRhYTQ0";
    let message = |id: &str| {
        format!(
            "<m:GetFolderResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>\
             <m:Folders><t:ContactsFolder><t:FolderId Id=\"{id}\" ChangeKey=\"AQ==\"/>\
             <t:ExtendedProperty><t:Value>{value}</t:Value></t:ExtendedProperty></t:ContactsFolder></m:Folders>\
             </m:GetFolderResponseMessage>"
        )
    };
    let envelope = |messages: String| {
        format!(
            "<s:Envelope xmlns:s=\"{SOAP}\" xmlns:m=\"{MESSAGES}\" xmlns:t=\"{TYPES}\"><s:Body><m:GetFolderResponse>\
             <m:ResponseMessages>{messages}</m:ResponseMessages></m:GetFolderResponse></s:Body></s:Envelope>"
        )
    };
    let asked = [FolderId::new("pf-a").unwrap(), FolderId::new("pf-b").unwrap()];
    let guid = Some("1ec2a236-ed93-4f88-b9c6-33e63fa4aa44".to_string());
    let in_order = Reply::parse(envelope(message("pf-a") + &message("pf-b")).as_bytes()).unwrap();
    assert_eq!(read_replicas(&in_order, &asked).unwrap(), [guid.clone(), guid.clone()], "in-order answers keep both routes");
    let swapped = Reply::parse(envelope(message("pf-b") + &message("pf-a")).as_bytes()).unwrap();
    assert_eq!(read_replicas(&swapped, &asked).unwrap(), [None, None], "an answer never names the folder its place would give it");
    let unknown = Reply::parse(envelope(message("pf-c") + &message("pf-b")).as_bytes()).unwrap();
    assert_eq!(read_replicas(&unknown, &asked).unwrap(), [None, guid.clone()], "the folder that was named keeps its route, the other waits unrouted");
    // (EWS ids are case-sensitive: an answer naming the asked id in another case names some
    // other folder, and that mailbox must not route this one (#1270 review).)
    let other_case = Reply::parse(envelope(message("PF-A") + &message("pf-b")).as_bytes()).unwrap();
    assert_eq!(read_replicas(&other_case, &asked).unwrap(), [None, guid], "an id differing only in case is not the id that was asked");
}

/// Exchange allows `!` (and the rest of what an SMTP address may hold) in a public folder mailbox
/// alias: such an address is a route the server supplied, not noise to drop — both the folder
/// tree's route and a content mailbox's address come through this check (#1270 review).
#[test]
fn an_smtp_alias_with_an_exclamation_still_routes() {
    assert_eq!(header_value("pf!west@example.org").as_deref(), Some("pf!west@example.org"));
    let answer = |settings: &str| format!("<a><UserSettings>{settings}</UserSettings></a>");
    let one = |name: &str, value: &str| format!("<UserSetting><Name>{name}</Name><Value>{value}</Value></UserSetting>");
    let both = one("PublicFolderInformation", "pf!west@example.org") + &one("InternalRpcClientServer", "box!west@example.org");
    assert!(hierarchy_of(answer(&both).as_bytes()).is_some(), "the folder tree keeps the route the server gave");
    let content = "<a:AutodiscoverResponse><Response><User><AutoDiscoverSMTPAddress>pf!west@example.org</AutoDiscoverSMTPAddress></User></Response></a:AutodiscoverResponse>";
    assert_eq!(content_address(content.as_bytes()).as_deref(), Some("pf!west@example.org"), "a content mailbox keeps its address");
}
