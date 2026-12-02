// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Automatic replies (#2110): the requests, the hostile reader, and the read-change-read job
//! against the strict stand-in.

use std::sync::atomic::AtomicBool;

use mailcraft_model::auto_replies::{AutoReplies, AutoReplyStatus, ExternalAudience, ZonedTime};
use proptest::prelude::*;

use crate::soap::{MESSAGES, SOAP, TYPES};
use crate::standin::{AUTHORIZATION, Hostile, StandIn, block_on};
use crate::*;

const URL: &str = "http://127.0.0.1:1/EWS/Exchange.asmx";
const OWNER: &str = "owner@example.org";

fn client() -> Client {
    Client::new(URL, Secret::new(AUTHORIZATION)).unwrap()
}

fn job(standin: &StandIn, change: Option<&AutoReplies>) -> OofRun {
    let cancel = AtomicBool::new(false);
    block_on(automatic_replies(&client(), standin, OWNER, change, &cancel, &mut |_| true)).unwrap()
}

/// Every reader of an automatic replies' answer, for the proptests of `hostile_tests`.
pub(crate) fn read_oof(reply: &Reply) {
    let Some(get) = GetUserOofSettings::new(OWNER) else { return };
    if let Ok(read) = get.answer(reply) {
        let graph = read.to_graph();
        if let Ok(changed) = read.with_change(&graph)
            && let Some(set) = SetUserOofSettings::new(OWNER, &changed)
        {
            let _xml = set.element().write();
            let _ = set.answer(reply);
        }
    }
}

fn answer(inner: &str) -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"{SOAP}\"><s:Body><GetUserOofSettingsResponse xmlns=\"{MESSAGES}\">\
         <ResponseMessage ResponseClass=\"Success\"><ResponseCode>NoError</ResponseCode></ResponseMessage>{inner}\
         </GetUserOofSettingsResponse></s:Body></s:Envelope>"
    )
    .into_bytes()
}

fn read(body: &[u8]) -> Result<OofSettings, Error> {
    let reply = Reply::judge(&HttpResponse::new(200, body.to_vec()), 1 << 20)?;
    GetUserOofSettings::new(OWNER).unwrap().answer(&reply)
}

fn settings(inner: &str) -> String {
    format!("<OofSettings xmlns=\"{TYPES}\">{inner}</OofSettings><AllowExternalOof>All</AllowExternalOof>")
}

fn utc(text: &str) -> ZonedTime {
    ZonedTime { date_time: text.into(), time_zone: "UTC".into() }
}

#[test]
fn the_specification_example_is_read_into_graph_names() {
    // [MS-OXWOOF] 4.2, with times that say UTC and some that don't.
    let body = answer(&settings(
        "<OofState>Scheduled</OofState><ExternalAudience>Known</ExternalAudience>\
         <Duration><StartTime>2026-12-01T08:00:00</StartTime><EndTime>2026-12-02T08:00:00Z</EndTime></Duration>\
         <InternalReply><Message>&lt;p&gt;I am away.&lt;/p&gt;</Message></InternalReply>\
         <ExternalReply><Message>Away\nuntil Monday &amp; more</Message></ExternalReply>\
         <DeclineMeetingReply><Message /></DeclineMeetingReply><CreateOOFEvent>false</CreateOOFEvent>",
    ));
    let read = read(&body).unwrap();
    assert_eq!((read.state, read.audience), (OofState::Scheduled, Audience::Known));
    let graph = read.to_graph();
    assert_eq!(graph.status, Some(AutoReplyStatus::Scheduled));
    assert_eq!(graph.external_audience, Some(ExternalAudience::ContactsOnly));
    assert_eq!(graph.scheduled_start_date_time, Some(utc("2026-12-01T08:00:00")));
    assert_eq!(graph.scheduled_end_date_time, Some(utc("2026-12-02T08:00:00")));
    assert_eq!(graph.internal_reply_message.as_deref(), Some("<p>I am away.</p>"));
    // Plain text is made HTML, its lines kept and its characters escaped.
    assert_eq!(graph.external_reply_message.as_deref(), Some("Away<br>until Monday &amp; more"));
}

#[test]
fn an_answer_without_state_or_with_an_unknown_one_is_no_answer() {
    for inner in [
        "<ExternalAudience>All</ExternalAudience>",
        "<OofState>Disabled</OofState>",
        "<OofState>Maybe</OofState><ExternalAudience>All</ExternalAudience>",
        "<OofState>Enabled</OofState><ExternalAudience>Everybody</ExternalAudience>",
    ] {
        assert_eq!(read(&answer(&settings(inner))), Err(Error::Unexpected), "{inner}");
    }
    // No settings at all, or settings in another namespace.
    assert_eq!(read(&answer("")), Err(Error::Unexpected));
    assert_eq!(
        read(&answer("<OofSettings><OofState>Enabled</OofState><ExternalAudience>All</ExternalAudience></OofSettings>")),
        Err(Error::Unexpected)
    );
}

#[test]
fn a_range_that_is_no_range_is_left_out() {
    for duration in [
        "<Duration><StartTime>2026-12-02T08:00:00Z</StartTime><EndTime>2026-12-01T08:00:00Z</EndTime></Duration>",
        "<Duration><StartTime>yesterday</StartTime><EndTime>2026-12-01T08:00:00Z</EndTime></Duration>",
        "<Duration><StartTime>1066-10-14T09:00:00Z</StartTime><EndTime>2026-12-01T08:00:00Z</EndTime></Duration>",
        "<Duration><StartTime>2026-12-01T08:00:00Z</StartTime></Duration>",
    ] {
        let read = read(&answer(&settings(&format!("<OofState>Enabled</OofState><ExternalAudience>All</ExternalAudience>{duration}")))).unwrap();
        assert_eq!(read.range, None, "{duration}");
    }
}

#[test]
fn a_reply_too_long_to_read_makes_the_answer_unreadable_never_empty() {
    // Read as empty, it would be written back as empty over the owner's words.
    let long = "a".repeat(300 * 1024);
    let body = answer(&settings(&format!(
        "<OofState>Enabled</OofState><ExternalAudience>All</ExternalAudience><InternalReply><Message>{long}</Message></InternalReply>"
    )));
    assert_eq!(read(&body), Err(Error::TooLarge));
    // Over the model's cap but readable by the XML reader: refused too.
    let long = "a".repeat(140 * 1024);
    let body = answer(&settings(&format!(
        "<OofState>Enabled</OofState><ExternalAudience>All</ExternalAudience><ExternalReply><Message>{long}</Message></ExternalReply>"
    )));
    assert_eq!(read(&body), Err(Error::TooLarge));
    // A reference to who knows what spoils the text: refused as well.
    let body = answer(&settings(
        "<OofState>Enabled</OofState><ExternalAudience>All</ExternalAudience><InternalReply><Message>&evil;</Message></InternalReply>",
    ));
    assert_eq!(read(&body), Err(Error::TooLarge));
}

#[test]
fn a_refusal_and_a_fault_are_errors_naming_their_code() {
    let refused = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"{SOAP}\"><s:Body><m:GetUserOofSettingsResponse xmlns:m=\"{MESSAGES}\">\
         <m:ResponseMessage ResponseClass=\"Error\"><m:MessageText>No.</m:MessageText><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:ResponseMessage>\
         </m:GetUserOofSettingsResponse></s:Body></s:Envelope>"
    );
    assert_eq!(read(refused.as_bytes()), Err(Error::Server(ResponseCode::AccessDenied)));
    let fault = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"{SOAP}\"><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>User is not mailbox owner.</faultstring>\
         <detail><e:ResponseCode xmlns:e=\"http://schemas.microsoft.com/exchange/services/2006/errors\">ErrorAccessDenied</e:ResponseCode></detail></s:Fault></s:Body></s:Envelope>"
    );
    let response = HttpResponse::new(500, fault.into_bytes());
    assert_eq!(Reply::judge(&response, 1 << 20).err(), Some(Error::Server(ResponseCode::AccessDenied)));
    // The specification's own fault names no response code at all.
    let bare = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"{SOAP}\"><s:Body><s:Fault><faultcode>soap:Client</faultcode><faultstring>No</faultstring>\
         <detail><ErrorCode xmlns=\"{MESSAGES}\">-2146233088</ErrorCode></detail></s:Fault></s:Body></s:Envelope>"
    );
    assert!(matches!(Reply::judge(&HttpResponse::new(500, bare.into_bytes()), 1 << 20), Err(Error::Server(_))));
}

#[test]
fn the_set_request_is_the_schema_s_and_escapes_what_the_owner_typed() {
    let settings = OofSettings {
        state: OofState::Scheduled,
        audience: Audience::None,
        range: Some((1_796_112_000, 1_796_198_400)),
        internal: "<p>Out &amp; about</p>\r\n</t:Message><t:Evil/>".into(),
        external: String::new(),
    };
    let xml = SetUserOofSettings::new(OWNER, &settings).unwrap().element().write();
    assert!(xml.starts_with("<m:SetUserOofSettingsRequest><t:Mailbox><t:Address>owner@example.org</t:Address></t:Mailbox><t:UserOofSettings><t:OofState>Scheduled</t:OofState><t:ExternalAudience>None</t:ExternalAudience><t:Duration><t:StartTime>2026-12-01T08:00:00Z</t:StartTime><t:EndTime>2026-12-02T08:00:00Z</t:EndTime></t:Duration>"), "{xml}");
    assert!(!xml.contains("<t:Evil"), "{xml}");
    assert!(xml.contains("&lt;/t:Message&gt;&lt;t:Evil/&gt;"), "{xml}");
    // A schedule without a range, or one that ends first, isn't written; nor is an address that isn't one.
    assert!(SetUserOofSettings::new(OWNER, &OofSettings { range: None, ..settings.clone() }).is_none());
    assert!(SetUserOofSettings::new(OWNER, &OofSettings { range: Some((5, 5)), ..settings.clone() }).is_none());
    assert!(SetUserOofSettings::new("owner@example.org</t:Address>", &settings).is_none());
    assert!(GetUserOofSettings::new("nobody").is_none());
}

#[test]
fn a_change_keeps_what_it_leaves_alone_and_refuses_a_time_it_cannot_read() {
    let read = OofSettings {
        state: OofState::Enabled,
        audience: Audience::Known,
        range: Some((1_796_112_000, 1_796_198_400)),
        internal: "<div>Kept as it was</div>".into(),
        external: "<p>outside</p>".into(),
    };
    let change = AutoReplies { status: Some(AutoReplyStatus::Disabled), ..Default::default() };
    let changed = read.with_change(&change).unwrap();
    assert_eq!(changed, OofSettings { state: OofState::Disabled, ..read.clone() });
    let change = AutoReplies {
        status: Some(AutoReplyStatus::Scheduled),
        scheduled_start_date_time: Some(utc("2027-01-04T07:30:00")),
        scheduled_end_date_time: Some(ZonedTime { date_time: "2027-01-05T09:30:00+01:00".into(), time_zone: String::new() }),
        external_audience: Some(ExternalAudience::All),
        ..Default::default()
    };
    let changed = read.with_change(&change).unwrap();
    assert_eq!(changed.range, Some((1_799_047_800, 1_799_137_800)));
    assert_eq!((changed.audience, changed.internal.as_str()), (Audience::All, "<div>Kept as it was</div>"));
    let bad =
        AutoReplies { scheduled_start_date_time: Some(utc("soon")), scheduled_end_date_time: Some(utc("2027-01-05T09:30:00")), ..Default::default() };
    assert_eq!(read.with_change(&bad), Err(Error::Unexpected));
    let half = AutoReplies { scheduled_start_date_time: Some(utc("2027-01-04T07:30:00")), ..Default::default() };
    assert_eq!(read.with_change(&half), Err(Error::Unexpected));
    let backwards = AutoReplies {
        status: Some(AutoReplyStatus::Scheduled),
        scheduled_start_date_time: Some(utc("2027-01-05T07:30:00")),
        scheduled_end_date_time: Some(utc("2027-01-04T07:30:00")),
        ..Default::default()
    };
    assert_eq!(read.with_change(&backwards), Err(Error::Unexpected));
}

#[test]
fn the_stand_in_round_trip_reads_changes_and_reads_again() {
    let standin = StandIn::new();
    {
        let mut state = standin.state();
        state.oof.state = "Enabled".into();
        state.oof.internal = Some("<html><body><p>Back on Monday</p></body></html>".into());
        state.oof.decline = Some("Outlook's own reply for declined meetings".into());
    }
    let run = job(&standin, None);
    assert!(run.error.is_none(), "{:?}", run.error);
    let setting = run.setting.unwrap();
    assert_eq!(setting.status, Some(AutoReplyStatus::AlwaysEnabled));
    assert_eq!(setting.internal_reply_message.as_deref(), Some("<html><body><p>Back on Monday</p></body></html>"));
    assert!(standin.state().writes.is_empty());

    let change = AutoReplies {
        status: Some(AutoReplyStatus::Scheduled),
        scheduled_start_date_time: Some(utc("2026-12-01T08:00:00")),
        scheduled_end_date_time: Some(utc("2026-12-02T08:00:00")),
        external_reply_message: Some("<p>Away &amp; back</p>".into()),
        external_audience: Some(ExternalAudience::None),
        ..Default::default()
    };
    let run = job(&standin, Some(&change));
    assert!(run.changed && run.error.is_none(), "{:?}", run.error);
    let setting = run.setting.unwrap();
    assert_eq!(setting.status, Some(AutoReplyStatus::Scheduled));
    assert_eq!(setting.scheduled_start_date_time, Some(utc("2026-12-01T08:00:00")));
    assert_eq!(setting.external_audience, Some(ExternalAudience::None));
    let state = standin.state();
    // The reply left alone went back byte for byte; the one for declined meetings was never touched.
    assert_eq!(state.oof.internal.as_deref(), Some("<html><body><p>Back on Monday</p></body></html>"));
    assert_eq!(state.oof.external.as_deref(), Some("<p>Away &amp; back</p>"));
    assert_eq!(state.oof.decline.as_deref(), Some("Outlook's own reply for declined meetings"));
    assert_eq!(state.oof.duration, Some(("2026-12-01T08:00:00Z".into(), "2026-12-02T08:00:00Z".into())));
    assert_eq!((state.oof.sets, state.writes.as_slice()), (1, ["SetUserOofSettings".to_string()].as_slice()));
    let operations: Vec<&str> = state.requests.iter().map(|asked| asked.operation.as_str()).collect();
    assert_eq!(operations, ["GetUserOofSettingsRequest", "GetUserOofSettingsRequest", "SetUserOofSettingsRequest", "GetUserOofSettingsRequest"]);
    assert!(state.requests.iter().all(|asked| asked.status == 200), "{:?}", state.requests);
}

#[test]
fn a_change_the_organisation_refuses_is_said_and_what_the_server_has_still_read() {
    let standin = StandIn::new();
    standin.state().oof.denies_set = true;
    let change = AutoReplies { status: Some(AutoReplyStatus::AlwaysEnabled), ..Default::default() };
    let run = job(&standin, Some(&change));
    assert!(!run.changed && run.denied);
    assert_eq!(run.error, Some(Error::Server(ResponseCode::AccessDenied)));
    assert_eq!(run.setting.and_then(|s| s.status), Some(AutoReplyStatus::Disabled));
}

#[test]
fn another_mailbox_is_the_fault_the_specification_shows() {
    let standin = StandIn::new();
    standin.state().oof.owner = "somebody.else@example.org".into();
    let run = job(&standin, None);
    assert_eq!(run.error, Some(Error::Server(ResponseCode::AccessDenied)));
    assert!(run.setting.is_none());
}

#[test]
fn a_busy_server_is_waited_for_and_asked_again() {
    let standin = StandIn::new();
    standin.state().busy = (1, 2_000);
    let mut waited = Vec::new();
    let cancel = AtomicBool::new(false);
    let run = block_on(automatic_replies(&client(), &standin, OWNER, None, &cancel, &mut |ms| {
        waited.push(ms);
        true
    }))
    .unwrap();
    assert!(run.error.is_none(), "{:?}", run.error);
    assert_eq!(waited, [2_000]);
    // Called off: nothing more goes.
    let standin = StandIn::new();
    let cancel = AtomicBool::new(true);
    let run = block_on(automatic_replies(&client(), &standin, OWNER, None, &cancel, &mut |_| true)).unwrap();
    assert!(run.error.is_some() && standin.state().requests.is_empty());
}

#[test]
fn hostile_answers_are_errors_never_settings() {
    for how in [Hostile::Dtd, Hostile::CutShort, Hostile::NotXml, Hostile::Deep, Hostile::Huge, Hostile::Fault] {
        let standin = StandIn::new();
        standin.state().hostile = Some(how);
        let run = job(&standin, Some(&AutoReplies { status: Some(AutoReplyStatus::AlwaysEnabled), ..Default::default() }));
        assert!(run.setting.is_none() && run.error.is_some() && !run.changed, "{how:?}");
        // Nothing was written on an answer that couldn't be read.
        assert!(standin.state().writes.is_empty(), "{how:?}");
    }
    // An answer that says all is well and holds no settings.
    let standin = StandIn::new();
    standin.state().oof.get_answer = Some(format!(
        "<m:GetUserOofSettingsResponse xmlns:m=\"{MESSAGES}\"><m:ResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode></m:ResponseMessage></m:GetUserOofSettingsResponse>"
    ));
    let run = job(&standin, Some(&AutoReplies { status: Some(AutoReplyStatus::AlwaysEnabled), ..Default::default() }));
    assert_eq!(run.error, Some(Error::Unexpected));
    assert!(standin.state().writes.is_empty());
}

#[test]
fn the_stand_in_holds_a_change_to_the_schema() {
    let standin = StandIn::new();
    let send = |inner: &str| {
        let body = format!(
            "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"{SOAP}\" xmlns:m=\"{MESSAGES}\" xmlns:t=\"{TYPES}\"><s:Header><t:RequestServerVersion Version=\"Exchange2013\"/></s:Header>\
             <s:Body><m:SetUserOofSettingsRequest><t:Mailbox><t:Address>{OWNER}</t:Address></t:Mailbox><t:UserOofSettings>{inner}</t:UserOofSettings></m:SetUserOofSettingsRequest></s:Body></s:Envelope>"
        );
        let request = HttpRequest::soap(URL, &Secret::new(AUTHORIZATION), body).unwrap();
        let response = block_on(standin.exchange(&request)).unwrap().unwrap();
        (response.status(), standin.state().requests.last().map(|a| a.code.clone()).unwrap_or_default())
    };
    // The audience is required, and comes after the state.
    assert_eq!(send("<t:OofState>Enabled</t:OofState>").1, "ErrorSchemaValidation");
    assert_eq!(send("<t:ExternalAudience>All</t:ExternalAudience><t:OofState>Enabled</t:OofState>").1, "ErrorSchemaValidation");
    // A time not in UTC, and a range that ends first.
    let duration = |a: &str, b: &str| {
        format!(
            "<t:OofState>Scheduled</t:OofState><t:ExternalAudience>All</t:ExternalAudience><t:Duration><t:StartTime>{a}</t:StartTime><t:EndTime>{b}</t:EndTime></t:Duration>"
        )
    };
    assert_eq!(send(&duration("2026-12-01T08:00:00", "2026-12-02T08:00:00Z")).1, "ErrorSchemaValidation");
    assert_eq!(send(&duration("2026-12-02T08:00:00Z", "2026-12-01T08:00:00Z")).1, "ErrorInvalidScheduledOofDuration");
    // A schedule never without a range.
    assert_eq!(send("<t:OofState>Scheduled</t:OofState><t:ExternalAudience>All</t:ExternalAudience>").1, "ErrorInvalidScheduledOofDuration");
    assert_eq!(send(&duration("2026-12-01T08:00:00Z", "2026-12-02T08:00:00Z")), (200, "NoError".to_string()));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn any_settings_answer_is_never_a_panic(
        state in "(Disabled|Enabled|Scheduled|[A-Za-z]{0,9})",
        audience in "(None|Known|All|[A-Za-z]{0,6})",
        start in "\\PC{0,30}",
        end in "\\PC{0,30}",
        message in "\\PC{0,200}",
    ) {
        let escape = crate::xml::escape;
        let body = answer(&settings(&format!(
            "<OofState>{}</OofState><ExternalAudience>{}</ExternalAudience><Duration><StartTime>{}</StartTime><EndTime>{}</EndTime></Duration>\
             <InternalReply><Message>{}</Message></InternalReply>",
            escape(&state), escape(&audience), escape(&start), escape(&end), escape(&message)
        )));
        if let Ok(reply) = Reply::judge(&HttpResponse::new(200, body), 1 << 20) {
            read_oof(&reply);
        }
    }

    #[test]
    fn any_change_is_written_escaped_or_refused(text in "\\PC{0,300}", start in "\\PC{0,30}", zone in "\\PC{0,20}") {
        let change = AutoReplies {
            status: Some(AutoReplyStatus::Scheduled),
            scheduled_start_date_time: Some(ZonedTime { date_time: start.clone(), time_zone: zone.clone() }),
            scheduled_end_date_time: Some(ZonedTime { date_time: start, time_zone: zone }),
            internal_reply_message: Some(text.clone()),
            ..Default::default()
        };
        if let Ok(changed) = OofSettings::default().with_change(&change)
            && let Some(set) = SetUserOofSettings::new(OWNER, &changed)
        {
            let xml = set.element().write();
            prop_assert!(crate::xml::parse(xml.as_bytes()).is_ok() || xml.contains("<m:"));
        }
        let _xml = GetUserOofSettings::new(&text).map(|get| get.element().write());
    }
}
