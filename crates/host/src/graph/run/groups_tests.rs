// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The calendars of Microsoft 365 groups in a calendar job (#2353), played against the stand-in
//! for Microsoft Graph with renewals that ask nobody: a group's address is found to be one where a
//! person's is asked, and only then is a token for groups asked for; the group's calendar comes
//! with the list, with its id, and its events remind nobody; a known group is read at the group
//! and never at its address; without the permission it waits, said as such. A member with a token
//! that may change groups changes its events, which go up first (#2353); without that
//! token, or not a member, the calendar is read-only and its changes are denied. Nothing here
//! leaves this machine; every address is invented.

use std::cell::Cell;

use mailcraft_model::remote::{CalendarAsk, EventChangeKind, EventFields, EventOp, EventResult, EventTime, EventsUpload, OpenedWhy, opened_id};
use mailcraft_model::sync::Tokens;
use mailcraft_model::{Account, AccountKind, OAuth, OpenedCalendar, Rights};
use mailcraft_net::NetError;
use mailcraft_net::graph::standin::{Access, StandIn, TOKEN};
use mailcraft_net::oauth::GraphTokens;

use crate::graph::{GraphRequest, GraphResult, graph_in_with};

const OWNER: &str = "ada@example.org";
const TEAM: &str = "team@example.org";

fn granted() -> Result<GraphTokens, NetError> {
    let tokens = Tokens {
        access: TOKEN.into(),
        refresh: "ref-2".into(),
        expires_at: mailcraft_time::now() + 3_600,
        email: OWNER.into(),
        ..Default::default()
    };
    Ok(GraphTokens { tokens, extras_missing: false, covers_favorites: false })
}

fn not_consented() -> Result<GraphTokens, NetError> {
    Err(NetError::ConsentNeeded("AADSTS65001".into()))
}

fn stand_in() -> StandIn {
    let server = StandIn::start().unwrap();
    server.state().owner = OWNER.into();
    server
}

fn request(opened: Vec<OpenedCalendar>, directory: bool, asks: Vec<CalendarAsk>) -> GraphRequest {
    let account = Account { id: 4, kind: AccountKind::Microsoft, email: OWNER.into(), opened_calendars: opened, ..Default::default() };
    let now = mailcraft_time::now();
    GraphRequest {
        account,
        oauth: OAuth { client_id: "app".into(), ..Default::default() },
        refresh: "refresh".into(),
        access: TOKEN.into(),
        outbox: Vec::new(),
        directory,
        calendar: Some((now - 86_400, now + 7 * 86_400)),
        changes: None,
        asks,
        settings: false,
        favorites: false,
        favorites_scopes: false,
        mail: None,
        mail_pieces: None,
        cancel: Default::default(),
        signer: None,
        contacts: None,
    }
}

fn opened(address: &str, group: &str) -> OpenedCalendar {
    OpenedCalendar { address: address.into(), name: address.into(), ticked: true, group: group.into(), ..Default::default() }
}

/// What the stand-in was asked at `path` (joined with `/`, without the version).
fn asked_at(server: &StandIn, start: &str) -> usize {
    server.state().requests.iter().filter(|asked| asked.path.get(1..).is_some_and(|rest| rest.join("/").starts_with(start))).count()
}

fn group_calendar(result: &GraphResult) -> Option<mailcraft_model::remote::RemoteCalendar> {
    result.calendars.as_ref()?.calendars.iter().find(|calendar| calendar.id == opened_id(TEAM)).cloned()
}

#[test]
fn a_groups_address_opened_for_the_first_time_is_read_at_the_group_with_its_own_token() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    server.state().add_group_event(TEAM, "Sam: Off", mailcraft_time::now() + 3_600);
    let groups_asked = Cell::new(0);
    let renew_groups = |_: &OAuth, _: &str, write: bool| {
        groups_asked.set(groups_asked.get() + 1);
        assert!(write, "with the list, one that may change groups is asked for first");
        granted()
    };
    let result = graph_in_with(request(vec![opened(TEAM, "")], true, Vec::new()), "UTC", &|_, _| granted(), &renew_groups);
    assert_eq!(groups_asked.get(), 1, "a token for groups is asked for once");
    let calendar = group_calendar(&result).expect("the group's calendar is in the list");
    // A member, with a token that may change groups: hers to change (#2353).
    assert_eq!((calendar.rights, calendar.group_id.as_str(), calendar.name.as_str()), (Rights::Edit, id.as_str(), "Team"));
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert!(result.calendars.as_ref().unwrap().refused.is_empty(), "no refusal stays for it");
    let events: Vec<_> = result.more_events.iter().filter(|download| download.calendar == opened_id(TEAM)).flat_map(|d| d.events.iter()).collect();
    assert_eq!(events.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Sam: Off"]);
    assert!(events.iter().all(|event| event.reminder_minutes.is_none()));
    // Asked at the address once (that is how it is found to be a group's), then at the group.
    assert_eq!(asked_at(&server, &format!("users/{TEAM}")), 1);
    assert!(asked_at(&server, &format!("groups/{id}/calendar/calendarView")) >= 1);
}

#[test]
fn without_the_permission_to_read_groups_the_groups_calendar_waits_and_nothing_of_it_is_asked() {
    let server = stand_in();
    let _route = server.route();
    server.state().add_group(TEAM, "Team", true);
    let result = graph_in_with(request(vec![opened(TEAM, "")], true, Vec::new()), "UTC", &|_, _| granted(), &|_, _, _| not_consented());
    let refused = &result.calendars.as_ref().unwrap().refused;
    assert_eq!(refused.len(), 1);
    assert_eq!((refused[0].address.as_str(), refused[0].why), (TEAM, OpenedWhy::GroupPermission));
    assert!(group_calendar(&result).is_none());
    assert_eq!(asked_at(&server, "groups"), 0);
}

#[test]
fn a_known_group_is_read_at_the_group_and_never_at_its_address() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    server.state().add_group_event(TEAM, "Sam: Off", mailcraft_time::now() + 3_600);
    // (A job that isn't the list's: the ticked group's calendar is asked for by the mailbox.)
    let asks = vec![CalendarAsk { calendar: opened_id(TEAM), series: Vec::new() }];
    let people_asked = Cell::new(0);
    let renew_people = |_: &OAuth, _: &str| {
        people_asked.set(people_asked.get() + 1);
        granted()
    };
    let result = graph_in_with(request(vec![opened(TEAM, &id)], false, asks), "UTC", &renew_people, &|_, _, _| granted());
    assert_eq!(people_asked.get(), 0, "no token for other people's calendars: there are none");
    assert_eq!(asked_at(&server, "users"), 0, "never at the group's address");
    assert!(result.more_events.iter().any(|download| download.calendar == opened_id(TEAM) && !download.events.is_empty()));
}

#[test]
fn a_distribution_lists_address_stays_refused_as_a_group_without_a_calendar() {
    let server = stand_in();
    let _route = server.route();
    server.state().add_group("list@example.org", "List", false);
    let result = graph_in_with(request(vec![opened("list@example.org", "")], true, Vec::new()), "UTC", &|_, _| granted(), &|_, _, _| granted());
    let refused = &result.calendars.as_ref().unwrap().refused;
    assert_eq!(refused.iter().map(|r| r.why).collect::<Vec<_>>(), [OpenedWhy::IsGroup]);
    assert_eq!(asked_at(&server, "groups/"), 0, "no group's calendar is asked for");
}

#[test]
fn people_alone_ask_for_no_token_to_read_groups() {
    let server = stand_in();
    let _route = server.route();
    server.state().add_person("lee@example.org", "Lee", Access::Read);
    let never = |_: &OAuth, _: &str, _: bool| -> Result<GraphTokens, NetError> { panic!("no token to read groups is wanted") };
    let result = graph_in_with(request(vec![opened("lee@example.org", "")], true, Vec::new()), "UTC", &|_, _| granted(), &never);
    assert!(result.calendars.as_ref().unwrap().calendars.iter().any(|calendar| calendar.id == opened_id("lee@example.org")));
}

#[test]
fn a_known_group_that_isnt_ticked_asks_for_no_token_outside_the_list() {
    let server = stand_in();
    let _route = server.route();
    let never = |_: &OAuth, _: &str, _: bool| -> Result<GraphTokens, NetError> { panic!("no token to read groups is wanted") };
    graph_in_with(request(vec![opened(TEAM, "00000000-0000-4000-8000-000000000001")], false, Vec::new()), "UTC", &|_, _| granted(), &never);
}

#[test]
fn a_refused_token_for_groups_leaves_the_jobs_own_and_the_group_waits_unread() {
    let server = stand_in();
    let _route = server.route();
    server.state().add_group(TEAM, "Team", true);
    let other = || granted().map(|got| GraphTokens { tokens: Tokens { access: "not-the-stand-ins".into(), ..got.tokens }, ..got });
    let result = graph_in_with(request(vec![opened(TEAM, "")], true, Vec::new()), "UTC", &|_, _| granted(), &|_, _, _| other());
    assert!(!result.token_refused, "the job's own token stands");
    let refused = &result.calendars.as_ref().unwrap().refused;
    assert_eq!(refused.iter().map(|r| r.why).collect::<Vec<_>>(), [OpenedWhy::Unreachable], "not said to be a group without a calendar");
}

#[test]
fn the_groups_renewed_refresh_token_goes_back_without_their_access_token() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    let asks = vec![CalendarAsk { calendar: opened_id(TEAM), series: Vec::new() }];
    let renewed = || granted().map(|got| GraphTokens { tokens: Tokens { refresh: "ref-groups".into(), ..got.tokens }, ..got });
    // A job that used the token it was handed: the groups' refresh token alone comes back.
    let result = graph_in_with(request(vec![opened(TEAM, &id)], false, asks.clone()), "UTC", &|_, _| granted(), &|_, _, _| renewed());
    let tokens = result.tokens.expect("the newest refresh token comes back");
    assert_eq!((tokens.refresh.as_str(), tokens.access.as_str()), ("ref-groups", ""), "never the groups' access token as the job's");
    // A job that got tokens of its own keeps them, with the groups' newer refresh token.
    let own = || granted().map(|got| GraphTokens { tokens: Tokens { expires_at: 7, ..got.tokens }, ..got });
    let people = opened("lee@example.org", "");
    server.state().add_person("lee@example.org", "Lee", Access::Read);
    let result = graph_in_with(request(vec![people, opened(TEAM, &id)], true, asks), "UTC", &|_, _| own(), &|_, _, _| renewed());
    let tokens = result.tokens.expect("the job's own tokens");
    assert_eq!((tokens.refresh.as_str(), tokens.expires_at), ("ref-groups", 7));
}

#[test]
fn an_address_found_to_be_a_groups_is_not_said_to_have_no_calendar_when_it_was_never_looked_up() {
    let mut request = request(Vec::new(), true, Vec::new());
    let ask = super::groups::GroupsAsk::take(&mut request, "UTC");
    let refused = vec![mailcraft_model::remote::OpenedRefusal { address: TEAM.into(), why: OpenedWhy::IsGroup }];
    let mut out = GraphResult {
        calendars: Some(mailcraft_model::remote::CalendarsDownload { refused, ..Default::default() }),
        token_refused: true,
        ..Default::default()
    };
    let never = |_: &OAuth, _: &str, _: bool| -> Result<GraphTokens, NetError> { panic!("no token to read groups is wanted") };
    assert!(super::groups::read_groups(&mut out, ask, &never).is_none());
    let refused = &out.calendars.unwrap().refused;
    assert_eq!(refused.iter().map(|r| r.why).collect::<Vec<_>>(), [OpenedWhy::Unreachable]);
}

#[test]
fn an_opened_groups_calendar_comes_down_before_the_accounts_own_when_they_fill_the_cap() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    server.state().add_group_event(TEAM, "Sam: Off", mailcraft_time::now() + 3_600);
    // As many calendars of the account's own as may come down in one job, each with an event.
    for n in 0..20 {
        let calendar = server.state().add_calendar(&format!("Rota {n}"), true, false);
        server.state().add_event(&calendar, "Shift", mailcraft_time::now() + 7_200);
    }
    let result = graph_in_with(request(vec![opened(TEAM, &id)], true, Vec::new()), "UTC", &|_, _| granted(), &|_, _, _| granted());
    assert!(result.more_events.iter().any(|download| download.calendar == opened_id(TEAM) && !download.events.is_empty()));
    assert_eq!(result.more_events.len(), 20, "within the same cap");
    // Room is kept before the account's own come down: no more than the cap are fetched at all.
    let fetched: std::collections::HashSet<String> = server
        .state()
        .requests
        .iter()
        .filter(|asked| asked.path.last().is_some_and(|last| last == "calendarView") && asked.path.join("/") != "v1.0/me/calendarView")
        .map(|asked| asked.path.join("/"))
        .collect();
    assert_eq!(fetched.len(), 20, "{fetched:?}");
}

/// A change of the group's calendar, made here: an appointment an hour from now.
fn new_event(title: &str) -> EventOp {
    let start = mailcraft_time::now() + 3_600;
    EventOp {
        kind: EventChangeKind::Create,
        event: 9,
        token: "0f3c1d2e-aaaa-4bbb-8ccc-000000000009".into(),
        calendar: opened_id(TEAM),
        fields: EventFields { title: Some(title.into()), time: Some(EventTime { start, end: start + 3_600, all_day: false }), ..Default::default() },
        ..Default::default()
    }
}

fn with_changes(mut ask: GraphRequest, ops: Vec<EventOp>) -> GraphRequest {
    ask.changes = Some(EventsUpload { account: 4, email: OWNER.into(), ops, ..Default::default() });
    ask
}

#[test]
fn a_change_to_a_groups_calendar_goes_up_at_the_group_before_it_comes_down() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    let asks = vec![CalendarAsk { calendar: opened_id(TEAM), series: Vec::new() }];
    let ask = with_changes(request(vec![opened(TEAM, &id)], false, asks), vec![new_event("Rota")]);
    let result = graph_in_with(ask, "UTC", &|_, _| granted(), &|_, _, write| if write { granted() } else { not_consented() });
    let outcomes = &result.uploaded.as_ref().expect("the change was answered").outcomes;
    assert_eq!(outcomes.iter().map(|o| o.result).collect::<Vec<_>>(), [EventResult::Done], "{outcomes:?}");
    let posted: Vec<String> = server.state().requests.iter().filter(|a| a.method == "POST").map(|a| a.path.join("/")).collect();
    // Whether the owner is in the group, asked before anything is written to it.
    assert_eq!(posted, ["v1.0/me/checkMemberGroups".to_string(), format!("v1.0/groups/{id}/events")]);
    // What came down is what the group has after it.
    let events: Vec<_> = result.more_events.iter().filter(|download| download.calendar == opened_id(TEAM)).flat_map(|d| d.events.iter()).collect();
    assert_eq!(events.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Rota"]);
}

#[test]
fn without_the_permission_to_change_groups_the_calendar_is_read_only_and_its_changes_are_refused() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    let asked = std::cell::RefCell::new(Vec::new());
    let renew_groups = |_: &OAuth, _: &str, write: bool| {
        asked.borrow_mut().push(write);
        if write { not_consented() } else { granted() }
    };
    let ask = with_changes(request(vec![opened(TEAM, &id)], true, Vec::new()), vec![new_event("Rota")]);
    let result = graph_in_with(ask, "UTC", &|_, _| granted(), &renew_groups);
    assert_eq!(*asked.borrow(), [true, false], "to change, then to read");
    assert_eq!(group_calendar(&result).map(|calendar| calendar.rights), Some(Rights::Read));
    // Refused, not denied: no sign-in of the owner's own can put it right.
    let outcomes = &result.uploaded.as_ref().expect("the change was answered").outcomes;
    assert_eq!(outcomes.iter().map(|o| o.result).collect::<Vec<_>>(), [EventResult::Refused]);
    assert!(outcomes[0].error.contains("Group.ReadWrite.All"), "{}", outcomes[0].error);
    assert!(server.state().requests.iter().all(|a| a.method == "GET"), "nothing was written");
    assert_eq!(asked_at(&server, "me/checkMemberGroups"), 0, "membership tells nothing without the permission");
    assert!(result.errors.is_empty(), "a refusal of consent is no passing failure: {:?}", result.errors);
    // Nor reading groups allowed: the change is still answered, never left waiting.
    let ask = with_changes(request(vec![opened(TEAM, &id)], false, Vec::new()), vec![new_event("Rota")]);
    let result = graph_in_with(ask, "UTC", &|_, _| granted(), &|_, _, _| not_consented());
    assert_eq!(result.uploaded.map(|u| u.outcomes.iter().map(|o| o.result).collect::<Vec<_>>()), Some(vec![EventResult::Refused]));
}

#[test]
fn a_groups_calendar_is_read_only_to_somebody_who_isnt_a_member() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    if let Some(group) = server.state().person(TEAM) {
        group.member = false;
    }
    let result = graph_in_with(request(vec![opened(TEAM, &id)], true, Vec::new()), "UTC", &|_, _| granted(), &|_, _, _| granted());
    assert_eq!(group_calendar(&result).map(|calendar| calendar.rights), Some(Rights::Read));
    assert_eq!(asked_at(&server, "me/checkMemberGroups"), 1);
    // And a change to it is refused without being sent.
    let ask = with_changes(request(vec![opened(TEAM, &id)], false, Vec::new()), vec![new_event("Rota")]);
    let result = graph_in_with(ask, "UTC", &|_, _| granted(), &|_, _, _| granted());
    assert_eq!(result.uploaded.map(|u| u.outcomes.iter().map(|o| o.result).collect::<Vec<_>>()), Some(vec![EventResult::Refused]));
    assert_eq!(asked_at(&server, &format!("groups/{id}/events")), 0);
}

#[test]
fn a_job_with_changes_to_its_own_calendar_and_a_groups_sends_each_where_it_belongs() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    let own = EventOp { calendar: String::new(), token: "0f3c1d2e-aaaa-4bbb-8ccc-000000000019".into(), event: 8, ..new_event("Dentist") };
    // A job that brings nothing down: the changes go up all the same.
    let ask = with_changes(GraphRequest { calendar: None, ..request(vec![opened(TEAM, &id)], false, Vec::new()) }, vec![own, new_event("Rota")]);
    let result = graph_in_with(ask, "UTC", &|_, _| granted(), &|_, _, _| granted());
    let outcomes = &result.uploaded.as_ref().expect("both were answered").outcomes;
    let done: Vec<(u64, EventResult)> = outcomes.iter().map(|o| (o.op.event, o.result)).collect();
    assert_eq!(done, [(8, EventResult::Done), (9, EventResult::Done)], "{outcomes:?}");
    assert_eq!(asked_at(&server, &format!("groups/{id}/events")), 1);
    assert_eq!(asked_at(&server, "me/events"), 1);
}

#[test]
fn a_change_to_a_groups_calendar_waits_when_membership_couldnt_be_asked() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    server.state().fail_next.push(("POST".into(), 503, "ServiceUnavailable".into()));
    let ask = with_changes(request(vec![opened(TEAM, &id)], false, Vec::new()), vec![new_event("Rota")]);
    let result = graph_in_with(ask, "UTC", &|_, _| granted(), &|_, _, _| granted());
    assert!(result.errors.is_empty(), "said once, by the change held: {:?}", result.errors);
    assert_eq!(result.uploaded.map(|u| u.outcomes.iter().map(|o| o.result).collect::<Vec<_>>()), Some(vec![EventResult::Failed]));
    assert_eq!(asked_at(&server, &format!("groups/{id}/events")), 0);
}

#[test]
fn a_token_to_change_groups_that_cant_be_had_now_leaves_reading_and_the_changes_wait() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    let renew_groups = |_: &OAuth, _: &str, write: bool| if write { Err(NetError::Config("no answer".into())) } else { granted() };
    let ask = with_changes(request(vec![opened(TEAM, &id)], true, Vec::new()), vec![new_event("Rota")]);
    let result = graph_in_with(ask, "UTC", &|_, _| granted(), &renew_groups);
    assert_eq!(group_calendar(&result).map(|calendar| calendar.rights), Some(Rights::Read), "read, and not to be changed now");
    assert!(result.errors.iter().any(|e| e.contains("change groups' calendars just now")), "{:?}", result.errors);
    assert!(result.uploaded.is_none_or(|u| u.outcomes.is_empty()), "the change is neither sent nor answered");
    assert!(server.state().requests.iter().all(|a| a.method == "GET"));
}

#[test]
fn a_token_to_change_groups_that_cant_be_had_now_and_none_to_read_them_leaves_the_changes_waiting() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    let renew_groups = |_: &OAuth, _: &str, write: bool| if write { Err(NetError::Config("no answer".into())) } else { not_consented() };
    let ask = with_changes(request(vec![opened(TEAM, &id)], true, Vec::new()), vec![new_event("Rota")]);
    let result = graph_in_with(ask, "UTC", &|_, _| granted(), &renew_groups);
    // No reading groups allowed says nothing of whether changing them is: tried again later.
    let refused = &result.calendars.as_ref().unwrap().refused;
    assert_eq!(refused.iter().map(|r| r.why).collect::<Vec<_>>(), [OpenedWhy::Unreachable]);
    assert!(result.uploaded.is_none_or(|u| u.outcomes.is_empty()), "the change is neither sent nor answered");
}

#[test]
fn a_change_to_a_groups_calendar_that_graph_is_too_busy_for_leaves_the_next_groups_unsent() {
    const CREW: &str = "crew@example.org";
    let server = stand_in();
    let _route = server.route();
    let team = server.state().add_group(TEAM, "Team", true);
    let crew = server.state().add_group(CREW, "Crew", true);
    server.state().fail_next.push((format!("POST /v1.0/groups/{team}/events"), 503, "ServiceUnavailable".into()));
    let other = EventOp { calendar: opened_id(CREW), token: "0f3c1d2e-aaaa-4bbb-8ccc-000000000029".into(), event: 7, ..new_event("Drill") };
    let opened_both = vec![opened(TEAM, &team), opened(CREW, &crew)];
    let ask = with_changes(GraphRequest { calendar: None, ..request(opened_both, false, Vec::new()) }, vec![new_event("Rota"), other]);
    let result = graph_in_with(ask, "UTC", &|_, _| granted(), &|_, _, _| granted());
    let outcomes = &result.uploaded.as_ref().expect("the first was answered").outcomes;
    let said: Vec<(u64, EventResult)> = outcomes.iter().map(|o| (o.op.event, o.result)).collect();
    assert_eq!(said, [(9, EventResult::Failed)], "{outcomes:?}");
    assert_eq!(asked_at(&server, &format!("groups/{crew}/events")), 0, "the next group's change waits");
}

#[test]
fn an_answer_queued_for_a_groups_calendar_is_refused_and_never_sent() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    let answer = EventOp {
        kind: EventChangeKind::Respond,
        event: 7,
        remote: "e-planning".into(),
        response: mailcraft_model::Response::Accepted,
        calendar: opened_id(TEAM),
        ..Default::default()
    };
    let ask = with_changes(request(vec![opened(TEAM, &id)], false, Vec::new()), vec![answer, new_event("Rota")]);
    let result = graph_in_with(ask, "UTC", &|_, _| granted(), &|_, _, _| granted());
    let outcomes = &result.uploaded.as_ref().expect("both were answered").outcomes;
    let done: Vec<(u64, EventResult)> = outcomes.iter().map(|o| (o.op.event, o.result)).collect();
    assert_eq!(done, [(7, EventResult::Refused), (9, EventResult::Done)], "{outcomes:?}");
    assert!(outcomes[0].error.contains("takes no answers"), "{}", outcomes[0].error);
    let answered = ["accept", "tentativelyAccept", "decline"];
    let sent: Vec<String> =
        server.state().requests.iter().map(|a| a.path.join("/")).filter(|path| answered.iter().any(|a| path.ends_with(a))).collect();
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn a_membership_that_couldnt_be_asked_in_a_job_with_the_list_says_so() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    server.state().fail_next.push(("POST /v1.0/me/checkMemberGroups".into(), 503, "ServiceUnavailable".into()));
    let result = graph_in_with(request(vec![opened(TEAM, &id)], true, Vec::new()), "UTC", &|_, _| granted(), &|_, _, _| granted());
    assert_eq!(group_calendar(&result).map(|calendar| calendar.rights), Some(Rights::Read), "read only for now");
    assert!(result.errors.iter().any(|e| e.contains("member of the group couldn't be asked")), "{:?}", result.errors);
}

#[test]
fn a_groups_calendar_is_asked_nothing_more_after_graph_asks_for_a_pause() {
    let server = stand_in();
    let _route = server.route();
    let id = server.state().add_group(TEAM, "Team", true);
    server.state().fail_next.push((format!("POST /v1.0/groups/{id}/events"), 429, "TooManyRequests".into()));
    let ask = with_changes(request(vec![opened(TEAM, &id)], true, Vec::new()), vec![new_event("Rota")]);
    let result = graph_in_with(ask, "UTC", &|_, _| granted(), &|_, _, _| granted());
    let outcomes = &result.uploaded.as_ref().expect("the change was answered").outcomes;
    assert_eq!(outcomes.iter().map(|o| o.result).collect::<Vec<_>>(), [EventResult::Failed], "{outcomes:?}");
    let asked: Vec<String> = server.state().requests.iter().map(|a| format!("{} {}", a.method, a.path.join("/"))).collect();
    let paused = asked.iter().position(|a| *a == format!("POST v1.0/groups/{id}/events")).expect("the change went up");
    let after: Vec<&String> = asked.iter().skip(paused + 1).filter(|a| a.contains("/groups/")).collect();
    assert!(after.is_empty(), "nothing of the group after the pause: {after:?}");
    // Still on the list, read at the next job.
    assert!(group_calendar(&result).is_none());
    let refused = &result.calendars.as_ref().expect("the list came").refused;
    assert_eq!(refused.iter().map(|r| (r.address.as_str(), r.why)).collect::<Vec<_>>(), [(TEAM, OpenedWhy::Unreachable)]);
}
