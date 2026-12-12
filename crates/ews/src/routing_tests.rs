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
    assert_eq!(read_replicas(&reply, 1).unwrap(), [None]);
    assert!(read_replicas(&reply, 2).is_err());
}
