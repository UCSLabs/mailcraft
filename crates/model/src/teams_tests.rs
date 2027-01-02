// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Teams meetings known by their links (#3038). Every body here is invented.

use crate::teams::{Unchecked, false_join, false_join_link, goes_to_join_link, is_join_link, join_link_in, names_teams, unchecked};
use crate::{Event, OnlineMeeting, OnlineProvider};

const JOIN: &str = "https://teams.microsoft.com/l/meetup-join/19%3ameeting_ZXhhbXBsZQ%40thread.v2/0?context=%7b%22Tid%22%3a%220000%22%7d";

/// A Teams block as an Exchange server writes a meeting's body as text, joining by `link`.
fn block(link: &str) -> String {
    format!(
        "Agenda: the quarterly figures.\r\n\r\n________________________________________________________________________________\r\n\
         Microsoft Teams meeting\r\nJoin on your computer, mobile app or room device\r\n\
         Click here to join the meeting<{link}>\r\nMeeting ID: 123 456 789 012\r\nPasscode: Ab3dE5\r\n\
         Download Teams<https://www.example.org/download> | Join on the web<https://www.example.org/web>\r\n\
         Learn More<https://aka.example.org/learn> | Meeting options<https://teams.microsoft.com/meetingOptions/?organizerId=1>\r\n\
         ________________________________________________________________________________\r\n"
    )
}

#[test]
fn a_teams_link_is_an_https_address_at_teams_on_a_meeting_path() {
    for good in [
        JOIN,
        "https://teams.live.com/meet/9876543210?p=AbCdEf",
        "https://teams.microsoft.com/meet/123456789?p=xyz",
        "https://TEAMS.Microsoft.com/L/Meetup-Join/19%3a1",
    ] {
        assert!(is_join_link(good), "{good}");
    }
    for bad in [
        "http://teams.microsoft.com/l/meetup-join/19%3a1",
        "https://teams.microsoft.com.evil.example/l/meetup-join/19%3a1",
        "https://evilteams.microsoft.com/l/meetup-join/19%3a1",
        "https://gov.teams.microsoft.example/l/meetup-join/19%3a1",
        "https://teams.microsoft.com:8443/l/meetup-join/19%3a1",
        "https://teams.microsoft.com@evil.example/l/meetup-join/19%3a1",
        "https://user@teams.microsoft.com/l/meetup-join/19%3a1",
        "https://teams.microsoft.com/meetingOptions/?organizerId=1",
        "https://teams.microsoft.com/",
        "https://teams.microsoft.com",
        "javascript:alert(1)//teams.microsoft.com/l/meetup-join/",
        "",
    ] {
        assert!(!is_join_link(bad), "{bad}");
    }
}

#[test]
fn an_exchange_meetings_body_holds_its_link_to_join_by() {
    assert_eq!(join_link_in(&block(JOIN)).as_deref(), Some(JOIN));
    // Through Safe Links, by that link as it is written.
    let safe = "https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fteams.microsoft.com%2Fl%2Fmeetup-join%2F19%253ameeting_ZXhhbXBsZQ%2540thread.v2%2F0&data=05";
    assert_eq!(join_link_in(&block(safe)).as_deref(), Some(safe));
    // A bare address in running text, and one at the end of a sentence.
    let said = "Join here: https://teams.live.com/meet/9876543210?p=AbCdEf.";
    assert_eq!(join_link_in(said).as_deref(), Some("https://teams.live.com/meet/9876543210?p=AbCdEf"));
    // Nothing that goes anywhere else, or is no meeting's.
    assert_eq!(join_link_in(&block("https://teams.microsoft.com.evil.example/l/meetup-join/19%3a1")), None);
    assert_eq!(join_link_in("Options: https://teams.microsoft.com/meetingOptions/?organizerId=1"), None);
    assert_eq!(join_link_in("Lunch at noon."), None);
    assert_eq!(join_link_in(""), None);
}

#[test]
fn a_copy_of_the_teams_block_whose_join_line_goes_elsewhere_is_found() {
    assert_eq!(false_join(&block("https://login.evil.example/teams/join")).as_deref(), Some("login.evil.example"));
    // Through Safe Links, where it really goes.
    let safe = "https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fevil.example%2Fjoin&data=05";
    assert_eq!(false_join(&block(safe)).as_deref(), Some("evil.example"));
    // The real block, through Safe Links or not, is not.
    assert_eq!(false_join(&block(JOIN)), None);
    let real = "https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fteams.microsoft.com%2Fl%2Fmeetup-join%2F19%253a1&data=05";
    assert_eq!(false_join(&block(real)), None);
    // A link that hides where it goes can't be judged.
    assert_eq!(false_join(&block("https://protect-eu.mimecast.com/s/AbCd")), None);
    // Another service's invitation that says "join the meeting" names no Teams.
    assert_eq!(false_join("Webinar\r\nClick here to join the meeting <https://meet.example.org/j/1>\r\n"), None);
    // A Teams meeting whose notes link to an agenda: no join line, nothing said.
    assert_eq!(false_join("Microsoft Teams meeting notes: https://docs.example.org/agenda"), None);
}

#[test]
fn a_join_link_of_a_message_that_names_teams_is_judged_by_where_it_goes() {
    let links = [("Download Teams", "https://www.example.org/download"), ("Click here to join the meeting", "https://evil.example/join")];
    assert_eq!(false_join_link(true, links).as_deref(), Some("evil.example"));
    assert_eq!(false_join_link(false, links), None);
    assert_eq!(false_join_link(true, [("Join the meeting now", JOIN)]), None);
    assert!(names_teams(&block(JOIN)) && !names_teams("Lunch at noon."));
}

#[test]
fn a_meetings_link_to_join_by_is_its_servers_else_its_descriptions_teams_link() {
    let description = block(JOIN);
    let exchange = Event { description: description.clone(), ..Default::default() };
    assert_eq!(exchange.link_to_join(), Some((OnlineProvider::Teams, JOIN.to_string())));
    assert!(exchange.is_online() && exchange.join_link().is_none());
    // The server's link comes first.
    let server = "https://meet.example.org/j/42";
    let graph = Event { description, online: Some(OnlineMeeting { provider: OnlineProvider::Other, join_url: server.into() }), ..Default::default() };
    assert_eq!(graph.link_to_join(), Some((OnlineProvider::Other, server.to_string())));
    // A fake block lights nothing up.
    let fake = Event { description: block("https://evil.example/join"), ..Default::default() };
    assert_eq!(fake.link_to_join(), None);
    assert!(!fake.is_online() && !Event::default().is_online());
}

/// A link that isn't known to be Teams (another service's, or one whose place is hidden) doesn't
/// speak for the meeting: a description that is a copy of a Teams invitation going elsewhere
/// turns its Join off. Only a real Teams link does, and one beside no such copy is joined.
#[test]
fn a_fake_teams_description_turns_off_a_link_that_is_not_teams() {
    let evil = "https://login.evil.example/join";
    let hidden = "https://protect-eu.mimecast.com/s/AbCd";
    let meeting = |provider: OnlineProvider, join_url: &str, description: &str| Event {
        description: description.into(),
        online: Some(OnlineMeeting { provider, join_url: join_url.into() }),
        ..Default::default()
    };
    for fake in [block(evil), format!("Microsoft Teams meeting\r\nJoin: {evil}\r\n")] {
        for (provider, link) in [(OnlineProvider::Other, "https://evil.example/room"), (OnlineProvider::Other, JOIN), (OnlineProvider::Teams, hidden)]
        {
            let event = meeting(provider, link, &fake);
            assert_eq!((event.link_to_join(), event.not_teams().as_deref()), (None, Some("login.evil.example")), "{link}");
        }
        for real in [JOIN, "https://gov.teams.microsoft.us/l/meetup-join/1", &safe(&[JOIN])] {
            let event = meeting(OnlineProvider::Teams, real, &fake);
            assert_eq!((event.link_to_join(), event.not_teams()), (Some((OnlineProvider::Teams, real.to_string())), None), "{real}");
        }
    }
    let zoom = "https://zoom.example.com/j/123456789?pwd=AbC";
    for text in [String::new(), format!("Join the meeting\r\n{zoom}\r\nMeeting ID: 123 456 789\r\n"), block(JOIN)] {
        let event = meeting(OnlineProvider::Other, zoom, &text);
        assert_eq!((event.link_to_join(), event.not_teams()), (Some((OnlineProvider::Other, zoom.to_string())), None), "{text}");
    }
    // Beside no fake, one that claims to be Teams and hides its place is no more known to be.
    for hidden in [hidden, "https://urldefense.com/v3/__https://teams.microsoft.com/l/meetup-join/1*2__;Kw!!abc!def$"] {
        for text in [String::new(), block(hidden), block(JOIN)] {
            let event = meeting(OnlineProvider::Teams, hidden, &text);
            assert_eq!((event.link_to_join(), event.not_teams()), (None, None), "{hidden}");
            assert_eq!(event.online.unwrap().hidden_link().as_deref(), Some(hidden));
        }
    }
    // One that can be read, or claims nothing, hides nothing.
    for (provider, link) in
        [(OnlineProvider::Teams, JOIN), (OnlineProvider::Teams, evil), (OnlineProvider::Other, hidden), (OnlineProvider::Teams, "")]
    {
        assert_eq!(meeting(provider, link, "").online.unwrap().hidden_link(), None, "{link}");
    }
}

/// A Safe Links address that stands for each of `targets`.
fn safe(targets: &[&str]) -> String {
    let query: Vec<String> =
        targets.iter().map(|t| format!("url={}", t.replace('%', "%25").replace(':', "%3A").replace('/', "%2F").replace('?', "%3F"))).collect();
    format!("https://eur01.safelinks.protection.outlook.com/?{}&data=05", query.join("&"))
}

/// A link through Safe Links is a Teams meeting's only when every link it stands for is one and
/// none is left out; a link through no rewriter is judged as it is written (#3038 review).
#[test]
fn a_link_goes_to_a_teams_meeting_only_when_all_of_it_does() {
    let teams = "https://teams.microsoft.com/meet/1";
    assert!(goes_to_join_link(teams) && goes_to_join_link(&safe(&[teams])));
    assert!(goes_to_join_link(&safe(&[teams, "https://teams.live.com/meet/2"])));
    // A port written into a link stays, whatever reading it as a link makes of it.
    let port = "https://teams.microsoft.com:443/meet/1";
    assert!(!goes_to_join_link(port));
    assert_eq!(join_link_in(&block(port)), None);
    // Through Safe Links, a link besides the meeting's, one past those read, or one hidden.
    assert!(!goes_to_join_link(&safe(&[teams, "https://evil.example/join"])));
    assert!(!goes_to_join_link(&safe(&[teams, teams, teams, teams, "https://evil.example/join"])));
    assert!(!goes_to_join_link(&safe(&[teams, "https://protect-eu.mimecast.com/s/AbCd"])));
    assert!(!goes_to_join_link(&safe(&[teams, "not-a-link"])));
    // A copy of the block whose join line names the meeting and somewhere else is warned about.
    assert_eq!(false_join(&block(&safe(&[teams, "https://evil.example/join"]))).as_deref(), Some("evil.example"));
    assert_eq!(false_join_link(true, [("Join the meeting", safe(&["https://evil.example/join", teams]).as_str())]).as_deref(), Some("evil.example"));
    assert_eq!(false_join(&block(&safe(&[teams]))), None);
}

/// A meeting's description whose Safe Links address names a Teams meeting and another place, or
/// one that can't be read, holds no link to join by: the meeting isn't online (#3038 review).
#[test]
fn a_descriptions_link_through_safe_links_joins_only_when_all_of_it_does() {
    let teams = "https://teams.microsoft.com/meet/1";
    for mixed in
        [safe(&[teams, "https://evil.example/join"]), safe(&[teams, "not-a-link"]), safe(&[teams, teams, teams, teams, "https://evil.example/join"])]
    {
        assert_eq!(join_link_in(&block(&mixed)), None, "{mixed}");
        let event = Event { description: block(&mixed), ..Default::default() };
        assert!(!event.is_online() && event.link_to_join().is_none(), "{mixed}");
    }
    // One that names only the one meeting joins, by itself; one that names two doesn't say which.
    let twice = safe(&[teams, "https://teams.microsoft.com/meet/1?p=AbC"]);
    assert_eq!(join_link_in(&block(&twice)).as_deref(), Some(twice.as_str()));
    assert!(Event { description: block(&twice), ..Default::default() }.is_online());
    let both = safe(&[teams, "https://teams.live.com/meet/2"]);
    assert!(goes_to_join_link(&both));
    assert_eq!(join_link_in(&block(&both)), None);
}

/// A join line through Safe Links that names Teams but leaves out a link it stands for (one past
/// those read, or one that can't be read) is warned about, by the Safe Links host; one that
/// hides where it goes whole is not judged (#3038 review).
#[test]
fn a_join_line_that_leaves_part_of_where_it_goes_out_is_warned_about() {
    let teams = "https://teams.microsoft.com/meet/1";
    let fifth = safe(&[teams, teams, teams, teams, "https://evil.example/join"]);
    assert_eq!(false_join(&block(&fifth)).as_deref(), Some("eur01.safelinks.protection.outlook.com"));
    assert_eq!(
        false_join_link(true, [("Click here to join the meeting", fifth.as_str())]).as_deref(),
        Some("eur01.safelinks.protection.outlook.com")
    );
    assert_eq!(false_join(&block(&safe(&[teams, "not-a-link"]))).as_deref(), Some("eur01.safelinks.protection.outlook.com"));
    // A known other place is named before the Safe Links host.
    assert_eq!(
        false_join(&block(&safe(&[teams, "https://evil.example/join", teams, teams, "https://more.example/"]))).as_deref(),
        Some("evil.example")
    );
    // Teams, all of it: nothing said.
    assert_eq!(false_join(&block(&safe(&[teams, "https://teams.live.com/meet/2"]))), None);
}

/// A meeting's path that dot segments take back out of is no meeting's: `/meet/../` is the root
/// of Teams (#3038 review).
#[test]
fn a_path_that_leaves_the_meeting_is_no_join_link() {
    for out in [
        "https://teams.microsoft.com/meet/../",
        "https://teams.microsoft.com/meet/%2e%2e/",
        "https://teams.live.com/l/meetup-join/../../meetingOptions/",
    ] {
        assert!(!is_join_link(out) && !goes_to_join_link(out), "{out}");
        assert_eq!(join_link_in(&block(out)), None, "{out}");
        assert_eq!(join_link_in(&block(&safe(&[out]))), None, "{out}");
    }
    // A dot segment that stays inside the meeting's path leaves a link to join by.
    assert!(is_join_link("https://teams.microsoft.com/meet/./123"));
}

#[test]
fn hostile_text_is_looked_through_within_bounds() {
    let long = format!("Microsoft Teams\njoin the meeting {}", "https://".repeat(200_000));
    assert_eq!(join_link_in(&long), None);
    let _ = false_join(&long);
    let wide = "é".repeat(200_000) + JOIN;
    assert_eq!(join_link_in(&wide), None);
    let lines = "join the meeting https://evil.example/\n".repeat(50_000) + "Microsoft Teams";
    let _ = false_join(&lines);
}

/// A link through Safe Links or URL Defense stands for a Teams meeting's only when what it names
/// is one as it is written too, as a link written straight in must be: `/other/../meet/1` is read
/// as `/meet/1`, but is no meeting's path as it is written (#3038 review).
#[test]
fn a_link_a_rewriter_stands_for_is_judged_as_it_is_written_too() {
    let into = "https://teams.microsoft.com/other/../meet/1";
    assert!(!is_join_link(into));
    let proofpoint = "https://urldefense.proofpoint.com/v2/url?u=https-3A__teams.microsoft.com_other_.._meet_1&d=DwMF".to_string();
    // (URL Defense's newer links carry it in their own path, whose dot segments go with it.)
    let newer = format!("https://urldefense.com/v3/__{into}__;!!AbCd$");
    let both = safe(&[&newer]);
    for wrapped in [safe(&[into]), safe(&["https://teams.live.com/meet/2", into]), proofpoint, newer, both] {
        assert!(!goes_to_join_link(&wrapped), "{wrapped}");
        assert_eq!(join_link_in(&block(&wrapped)), None, "{wrapped}");
        assert!(!Event { description: block(&wrapped), ..Default::default() }.is_online(), "{wrapped}");
    }
    // A dot segment that stays inside the meeting's path still joins, through Safe Links too.
    let inside = safe(&["https://teams.microsoft.com/meet/./123"]);
    assert!(goes_to_join_link(&inside));
    assert_eq!(join_link_in(&block(&inside)).as_deref(), Some(inside.as_str()));
}

/// A meeting is joined by its description's link exactly as it is written there: one through Safe
/// Links or URL Defense stays wrapped, so that what an organisation checks at the click is still
/// checked, and the link it stands for only says that it is a Teams meeting's (#3038 review).
#[test]
fn a_wrapped_link_is_joined_by_as_it_is_written() {
    let teams = "https://teams.microsoft.com/meet/1?p=AbC";
    let wrapped = [
        safe(&[teams]),
        "https://urldefense.proofpoint.com/v2/url?u=https-3A__teams.microsoft.com_meet_1&d=DwMF".to_string(),
        "https://urldefense.com/v3/__https://teams.microsoft.com/meet/1__;!!AbCd$".to_string(),
    ];
    for link in wrapped {
        assert_eq!(join_link_in(&block(&link)).as_deref(), Some(link.as_str()));
        let event = Event { description: block(&link), ..Default::default() };
        assert_eq!(event.link_to_join(), Some((OnlineProvider::Teams, link)));
    }
    // One too long to be kept as a link is passed over, never unwrapped: the meeting's next one
    // joins, and another meeting's makes it unclear which is meant.
    let long = format!("{}&pad={}", safe(&[teams]), "a".repeat(crate::MAX_JOIN_LINK));
    assert_eq!(join_link_in(&block(&long)), None);
    assert_eq!(join_link_in(&format!("{}{}", block(&long), block(teams))).as_deref(), Some(teams));
    assert_eq!(join_link_in(&format!("{}{}", block(&long), block(JOIN))), None);
}

/// A description whose Teams links go to different meetings (an earlier invitation quoted in it)
/// says nothing of which one it is: there is no link to join by, and it isn't called online. Links
/// that go to one meeting, however each is written or wrapped, still join, by the first (#3038
/// review).
#[test]
fn a_description_with_links_to_different_meetings_joins_none_of_them() {
    let other = "https://teams.microsoft.com/l/meetup-join/19%3ameeting_b3RoZXI%40thread.v2/0?context=%7b%7d";
    let short = "https://teams.microsoft.com/meet/123?p=AbC";
    let two = |first: &str, second: &str| format!("{}\r\nFrom: Rae Ito\r\n{}", block(first), block(second));
    for (first, second) in [
        (JOIN, other),
        (JOIN, safe(&[other]).as_str()),
        // The same thread, another message of it: another meeting of a channel.
        (JOIN, "https://teams.microsoft.com/l/meetup-join/19%3ameeting_ZXhhbXBsZQ%40thread.v2/1700000000000"),
        // A long and a short address can't be told to be one meeting, nor can two hosts'.
        (JOIN, short),
        (short, "https://teams.live.com/meet/123?p=AbC"),
        (short, "https://teams.microsoft.com/meet/124?p=AbC"),
    ] {
        for text in [two(first, second), two(second, first)] {
            assert_eq!(join_link_in(&text), None, "{second}");
            let event = Event { description: text.clone(), ..Default::default() };
            assert!(event.link_to_join().is_none() && !event.is_online(), "{second}");
            // The server's own link still joins.
            let server = Event { online: Some(OnlineMeeting { provider: OnlineProvider::Teams, join_url: other.into() }), ..event };
            assert_eq!(server.link_to_join(), Some((OnlineProvider::Teams, other.to_string())));
        }
    }
    for (first, second) in [
        (JOIN.to_string(), JOIN.to_string()),
        (safe(&["https://teams.microsoft.com/meet/123"]), short.to_string()),
        (short.to_string(), "HTTPS://Teams.Microsoft.com/meet/123/".to_string()),
        (JOIN.to_string(), "https://teams.microsoft.com/l/meetup-join/19:meeting_ZXhhbXBsZQ@thread.v2/0".to_string()),
    ] {
        assert_eq!(join_link_in(&two(&first, &second)), Some(first), "{second}");
    }
    // A copy of the block whose join line goes elsewhere is still found, wherever it stands.
    let evil = "https://login.evil.example/join";
    for text in [format!("{}{}", two(JOIN, other), block(evil)), format!("{}{}", block(evil), two(JOIN, other))] {
        assert_eq!(false_join(&text).as_deref(), Some("login.evil.example"));
    }
}

/// An address that the end of what is looked through cuts in two is not read at all: its start
/// is no link to join by, and names no host to warn about (#3038 review).
#[test]
fn an_address_cut_by_the_end_of_what_is_looked_through_is_not_read() {
    // How much of a text is looked through (`teams::MAX_SCAN`).
    const SCANNED: usize = 256 * 1024;
    let cut_at = |before: &str, link: &str, kept: usize| {
        let mut text = format!("Microsoft Teams\n{}\n{before} ", "filler ".repeat(1000));
        text.push_str(&" ".repeat(SCANNED - kept - text.len()));
        text.push_str(link);
        text.push_str("\nThe end.");
        text
    };
    // The first 60 bytes of the link are a meeting's link as they stand, but not the whole of it.
    let cut = cut_at("Click here to join the meeting", JOIN, 60);
    assert_eq!(join_link_in(&cut), None);
    assert!(!Event { description: cut.clone(), ..Default::default() }.is_online());
    // Nor is a host cut short named in a warning.
    assert_eq!(false_join(&cut_at("Click here to join the meeting", "https://teams.microsoft.com.evil.example/join", 17)), None);
    // Whole before the end, it is read; but what comes after isn't, and may go to another meeting.
    let read = cut_at("Click here to join the meeting", JOIN, JOIN.len() + 1);
    assert_eq!(join_link_in(&read), None);
    assert_eq!(join_link_in(read.get(..SCANNED).unwrap()).as_deref(), Some(JOIN));
}

/// Only addresses that may be a Teams meeting's count towards how many are looked at, so that a
/// second meeting's is found after any number of others; a description with more than that, or
/// longer than is looked through, isn't known whole, and no meeting is picked from it (#3038
/// review).
#[test]
fn a_description_that_is_not_read_whole_joins_no_meeting() {
    let (one, two) = ("https://teams.microsoft.com/meet/1", "https://teams.microsoft.com/meet/2");
    let others = "https://www.example.org/teams.html?from=teams.\n".repeat(400);
    let said = |text: &str| {
        let event = Event { description: text.to_string(), ..Default::default() };
        assert_eq!(event.is_online(), event.link_to_join().is_some());
        event.link_to_join().map(|(_, link)| link)
    };
    assert_eq!(said(&format!("{one}\n{others}")).as_deref(), Some(one));
    assert_eq!(said(&format!("{others}{one}\n")).as_deref(), Some(one));
    for (first, second) in [(one, two), (two, one), (one, safe(&[two]).as_str())] {
        assert_eq!(said(&format!("{first}\n{others}{second}\n")), None, "{second}");
    }
    // As many of one meeting's links as are looked at join it; one more, and the rest is unread.
    assert_eq!(said(&format!("{one}\n").repeat(200)).as_deref(), Some(one));
    assert_eq!(said(&format!("{}{others}", format!("{one}\n").repeat(200))).as_deref(), Some(one));
    assert_eq!(said(&format!("{one}\n").repeat(201)), None);
    // Past the length that is looked through; the server's own link still joins.
    let long = format!("{one}\n{}{two}\n", "filler ".repeat(40_000));
    assert_eq!(said(&long), None);
    let server =
        Event { description: long, online: Some(OnlineMeeting { provider: OnlineProvider::Teams, join_url: two.into() }), ..Default::default() };
    assert_eq!(server.link_to_join(), Some((OnlineProvider::Teams, two.to_string())));
}

/// The Teams block of an invitation as it is written today, its text made up: a short address to
/// join by, written twice, and further down a long one for the same meeting, between rules, the
/// one inside the block shorter than those around it.
fn todays_block(short: &str, long: &str) -> String {
    let rule = "_".repeat(80);
    let inner = "_".repeat(32);
    format!(
        "{rule}\r\n\r\nMicrosoft Teams meeting \r\n\r\nJoin: {short} <{short}>  \r\n\r\nMeeting ID: 111 222 333 \r\n\r\nPasscode: aB3 \r\n\r\n\
         {inner}\r\n\r\nNeed help? <https://aka.example.org/help>  | System reference <{long}>  \r\n\r\n\
         For organizers: Meeting options <https://teams.microsoft.com/meetingOptions/?organizerId=1>  \r\n\r\n{rule}\r\n"
    )
}

/// Today's Teams block names its meeting twice, by a short address and by a long one: that is one
/// meeting, joined by the first of them as it is written, through Safe Links or not. Only a pair
/// in one block is: apart, or two of a kind, they may be two meetings (#3038 review).
#[test]
fn a_short_and_a_long_address_in_one_teams_block_are_one_meeting() {
    let short = "https://teams.microsoft.com/meet/111222333?p=AbC";
    let other = "https://teams.microsoft.com/meet/444555666?p=AbC";
    let long = "https://teams.microsoft.com/l/meetup-join/19%3ameeting_b3RoZXI%40thread.v2/0?context=%7b%7d";
    let (safe_short, safe_long) = (safe(&[short]), safe(&[JOIN]));
    for (first, second) in [(short, JOIN), (safe_short.as_str(), safe_long.as_str()), (safe_short.as_str(), JOIN), (JOIN, short)] {
        let text = format!("Agenda: the quarterly figures.\r\n{}", todays_block(first, second));
        assert_eq!(join_link_in(&text).as_deref(), Some(first), "{first}");
        // The same meeting's link above the block, and the block once more (an update's reply).
        assert_eq!(join_link_in(&format!("Join the Meeting <{first}>\r\n{text}")).as_deref(), Some(first));
        assert_eq!(join_link_in(&format!("{text}From: Rae Ito\r\n> {}", text.replace("\r\n", "\r\n> "))).as_deref(), Some(first));
        assert_eq!(false_join(&text), None);
        // A second block, for another meeting.
        for (another, more) in [(other, JOIN), (short, long), (other, long)] {
            assert_eq!(join_link_in(&format!("{text}From: Rae Ito\r\n{}", todays_block(another, more))), None, "{another} {more}");
        }
        assert_eq!(join_link_in(&format!("{text}{}", block(long))), None);
    }
    // Named in another language, the block is one too.
    for named in ["Microsoft Teams-Besprechung", "R\u{e9}union Microsoft Teams", "Microsoft Teams"] {
        let text = todays_block(short, JOIN).replace("Microsoft Teams meeting", named);
        assert_eq!(join_link_in(&text).as_deref(), Some(short), "{named}");
    }
    let bare = |between: &str| format!("Join: {short}\r\n{between}Reference: {JOIN}\r\n");
    let rule = "_".repeat(80);
    for apart in [
        // In no Teams block at all, or named in running text only.
        bare(""),
        format!("On Monday we meet on Microsoft Teams, as we do in every other week.\r\n{}", bare("")),
        // One after the block's end, in another block, or far below.
        format!("Microsoft Teams meeting\r\n{}", bare(&format!("{rule}\r\n"))),
        format!("Microsoft Teams meeting\r\n{}", bare("Microsoft Teams meeting\r\n")),
        format!("Microsoft Teams meeting\r\n{}", bare(&"A line of the agenda.\r\n".repeat(200))),
        // Two of a kind in one block, and two hosts'.
        todays_block(short, other),
        todays_block(JOIN, long),
        todays_block("https://teams.live.com/meet/111222333", JOIN),
        // A short address that names no meeting.
        todays_block("https://teams.microsoft.com/meet/", JOIN),
    ] {
        assert_eq!(join_link_in(&apart), None, "{apart}");
    }
}

/// Today's block says "Join:" and an address where the older one said to join the meeting: a copy
/// whose line goes elsewhere is warned about, and only inside such a block (#3038 review).
#[test]
fn a_copy_of_todays_teams_block_whose_join_line_goes_elsewhere_is_found() {
    let short = "https://teams.microsoft.com/meet/111222333?p=AbC";
    let evil = "https://evil.example/x";
    for (link, host) in [
        (evil.to_string(), "evil.example"),
        (safe(&[evil]), "evil.example"),
        (safe(&[short, evil]), "evil.example"),
        // What is shown is Teams', what is behind it isn't.
        (format!("{short} <{evil}>"), "evil.example"),
        ("https://teams.microsoft.com.evil.example/meet/1".to_string(), "teams.microsoft.com.evil.example"),
    ] {
        let text = todays_block(&link, JOIN);
        assert_eq!(false_join(&text).as_deref(), Some(host), "{link}");
        // Quoted, in capitals, and with a space before the colon.
        assert_eq!(false_join(&text.replace("\r\n", "\r\n> ").replace("Join:", "JOIN :")).as_deref(), Some(host), "{link}");
        assert_eq!(join_link_in(&text), None, "{link}");
    }
    assert_eq!(false_join(&format!("Microsoft Teams meeting\r\nJoin: {evil}")).as_deref(), Some("evil.example"));
    assert_eq!(false_join(&format!("Microsoft Teams Need help? <https://aka.example.org/help>\r\nJoin: {evil}")).as_deref(), Some("evil.example"));
    // An address written without its https://.
    for (bare, host) in [
        ("evil.example/x", "evil.example"),
        ("www.evil.example", "www.evil.example"),
        ("teams.microsoft.com.evil.example/meet/1", "teams.microsoft.com.evil.example"),
    ] {
        assert_eq!(false_join(&format!("Microsoft Teams meeting\r\nJoin: {bare} \r\n")).as_deref(), Some(host), "{bare}");
    }
    for said in ["teams.microsoft.com/meet/1", "at 10.30am, a.m./p.m. as you like", "10.30/11.00", "now.Thanks", "and/or listen", "", "/", "."] {
        assert_eq!(false_join(&format!("Microsoft Teams meeting\r\nJoin: {said}\r\n")), None, "{said}");
    }
    // Real ones, through a rewriter that hides where a link goes too.
    for link in [short.to_string(), safe(&[short]), "https://protect-eu.mimecast.com/s/AbCd".to_string()] {
        assert_eq!(false_join(&todays_block(&link, JOIN)), None, "{link}");
    }
    let rule = "_".repeat(80);
    for other in [
        // Another service's invitation, and text that only speaks of Teams.
        "Join: https://meet.example.org/j/42".to_string(),
        "Microsoft Teams is down again, so we use the other one today.\r\nJoin: https://meet.example.org/j/42".to_string(),
        "Not on Microsoft Teams this time\r\nJoin: https://meet.example.org/j/42".to_string(),
        // After the block's end, and in a line that only holds the word.
        format!("{}\r\nJoin: https://meet.example.org/j/42", todays_block(short, JOIN)),
        format!("Microsoft Teams meeting\r\nJoin: {short}\r\n{rule}\r\nJoin: https://meet.example.org/j/42"),
        format!("Microsoft Teams meeting\r\nJoin: {short}\r\nTo join: see https://www.example.org/how"),
        format!("Microsoft Teams meeting\r\nJoin: {short}\r\nJoining instructions: https://www.example.org/how"),
    ] {
        assert_eq!(false_join(&other), None, "{other}");
    }
}

/// A link that claims to be Teams and isn't joins nothing: a server's (or a file's) that is named
/// a Teams meeting's, and a description's Teams block whose join line goes elsewhere, though a
/// real link stands beside it (#3038 review).
#[test]
fn a_link_that_claims_to_be_teams_and_is_not_joins_nothing() {
    let evil = "https://login.evil.example/join";
    let online = |provider: OnlineProvider, join_url: &str| Some(OnlineMeeting { provider, join_url: join_url.into() });
    for fake in [evil, "https://teams.microsoft.com.evil.example/l/meetup-join/1", &safe(&[evil]), &safe(&[JOIN, evil])] {
        let event = Event { online: online(OnlineProvider::Teams, fake), description: block(JOIN), ..Default::default() };
        assert_eq!(event.link_to_join(), None, "{fake}");
        // Named another service's, it claims nothing.
        let other = Event { online: online(OnlineProvider::Other, fake), ..event };
        assert_eq!(other.link_to_join(), Some((OnlineProvider::Other, fake.to_string())), "{fake}");
    }
    for described in [block(evil), format!("{}{}", block(JOIN), block(evil)), format!("{}{}", todays_block(evil, JOIN), block(JOIN))] {
        let event = Event { description: described, ..Default::default() };
        assert_eq!(event.link_to_join(), None);
        assert!(!event.is_online());
        // The server's own link, which is Teams, still joins.
        let server = Event { online: online(OnlineProvider::Teams, JOIN), ..event };
        assert_eq!(server.link_to_join(), Some((OnlineProvider::Teams, JOIN.to_string())));
    }
    // A server's Teams link of another of Microsoft's clouds, and one that is no meeting's address:
    // neither is known to go elsewhere, and both can be read.
    for real in [
        "https://gov.teams.microsoft.us/l/meetup-join/1",
        "https://dod.teams.microsoft.us/l/meetup-join/1",
        "https://teams.microsoftonline.cn/l/meetup-join/1",
        "https://teams.cloud.microsoft/meet/1",
        "https://teams.microsoft.com/v2/?meetingjoin=true",
    ] {
        let event = Event { online: online(OnlineProvider::Teams, real), ..Default::default() };
        assert_eq!(event.link_to_join(), Some((OnlineProvider::Teams, real.to_string())), "{real}");
        assert_eq!(false_join(&block(real)), None, "{real}");
    }
    // One a rewriter hides isn't known to either, and isn't joined by.
    let hidden = "https://protect-eu.mimecast.com/s/AbCd";
    assert_eq!(Event { online: online(OnlineProvider::Teams, hidden), ..Default::default() }.link_to_join(), None);
    assert_eq!(false_join(&block(hidden)), None);
    assert_eq!(join_link_in(&block("https://gov.teams.microsoft.us/l/meetup-join/1")), None, "only the two hosts are joined from a description");
}

/// A text too long to be looked through whole for a false invitation says so when what is left of
/// it holds a web link, or what was read names Teams; not for a long text with neither, nor for
/// one read to its end.
#[test]
fn a_text_not_looked_through_whole_says_what_was_left() {
    let filler = "The figures of the quarter, line after line of them.\r\n".repeat(6_000);
    assert!(filler.len() > 300_000);
    let fake = block("https://login.evil.example/join");
    for (name, text, left) in [
        ("a fake after filler", format!("{filler}{fake}"), Some(Unchecked::Link)),
        ("a real one after filler", format!("{filler}{}", block(JOIN)), Some(Unchecked::Link)),
        ("a link far down", format!("{filler}See https://www.example.org/report for the rest."), Some(Unchecked::Link)),
        ("a link without its scheme", format!("{filler}See WWW.example.org for the rest."), Some(Unchecked::Link)),
        ("a long report", filler.clone(), None),
        ("Teams named early", format!("We meet on Microsoft Teams.\r\n{filler}"), Some(Unchecked::Text)),
        ("Teams named far down only", format!("{filler}We meet on Microsoft Teams."), None),
        ("a link early", format!("See https://www.example.org/report\r\n{filler}"), None),
        ("no link, though it looks like one", format!("{filler}http:// xhttps://a awww.b www. ://c mailto:rae@example.org"), None),
        ("read whole", block(JOIN), None),
        ("a short report", "See https://www.example.org/report".to_string(), None),
        ("nothing", String::new(), None),
        // As much as is looked through, and blank lines after it.
        ("blank below", format!("{}Microsoft Teams{}", "x ".repeat(120_000), " \r\n".repeat(40_000)), None),
        // More lines than are looked at, though few bytes.
        ("many lines", format!("{}https://www.example.org/", "a\r\n".repeat(25_000)), Some(Unchecked::Link)),
        // Any number of links on a line are looked at.
        ("a crowded join line", format!("Microsoft Teams meeting\r\nJoin: {}", format!("{JOIN} ").repeat(201)), None),
    ] {
        assert_eq!(unchecked(&text), left, "{name}");
    }
    // Past what is looked through for a link, there may be one: it is said that not all was read.
    let endless = "x ".repeat(9 * 1024 * 1024);
    assert_eq!(unchecked(&endless), Some(Unchecked::Text));
    assert_eq!(unchecked(&format!("{filler}https://www.example.org/ {endless}")), Some(Unchecked::Link));
    // An address cut by the end of what is read counts as left, and text of any kind is taken.
    let cut = format!("{}https://www.example.org/{}", "x ".repeat(131_060), "y".repeat(200));
    assert_eq!(unchecked(&cut), Some(Unchecked::Link));
    assert_eq!(unchecked(&"\u{1f600}".repeat(5 * 1024 * 1024)), Some(Unchecked::Text));
}

/// A copy of a Teams invitation is found by its words as they are seen: characters that draw
/// nothing, however many, and blanks of any kind between the words change nothing (#3038 review).
#[test]
fn a_copy_whose_words_hide_characters_is_found_all_the_same() {
    let evil = "https://login.evil.example/join";
    let long = todays_block("https://teams.microsoft.com/meet/111222333", JOIN);
    let padding = "\u{200b}".repeat(crate::confusables::MAX_READ + 1);
    let padded = format!("Micro{padding}soft Teams");
    for (from, to) in [
        ("Microsoft Teams", "Micro\u{200b}soft Teams"),
        ("Microsoft Teams", "Microsoft\u{a0}Teams"),
        ("Microsoft Teams", "M\u{ad}icrosoft \u{2060}\u{a0} Te\u{feff}ams"),
        ("Microsoft Teams", padded.as_str()),
        ("join the meeting", "join\u{a0}the\u{2003}meeting"),
        ("join the meeting", "jo\u{200d}in the   meet\u{200b}ing"),
    ] {
        assert_eq!(false_join(&block(evil).replace(from, to)).as_deref(), Some("login.evil.example"), "{from}");
        // The real invitation, written the same way, isn't.
        assert_eq!(false_join(&block(JOIN).replace(from, to)), None, "{from}");
    }
    for (from, to) in [
        ("Microsoft Teams", "Micro\u{200b}soft\u{a0}Teams"),
        ("Join:", "Jo\u{200b}in:"),
        ("Join:", "\u{200b}Join\u{a0}\u{ad}:"),
        // Lines that show nothing are blank ones: they don't use up the block's.
        ("Join:", &format!("{}Join:", "\u{200b}\u{2800}\r\n".repeat(60))),
    ] {
        let fake = todays_block(evil, JOIN).replace(from, to);
        assert_eq!(false_join(&fake).as_deref(), Some("login.evil.example"), "{from}");
        assert_eq!(false_join(&long.replace(from, to)), None, "{from}");
    }
    let hidden = [("Click here to jo\u{200b}in\u{a0}the meeting", evil)];
    assert_eq!(false_join_link(true, hidden).as_deref(), Some("login.evil.example"));
    assert!(names_teams("Micro\u{200b}soft\u{a0}Teams meeting"));
    // Words on two lines are not read together.
    assert!(!names_teams("We use Microsoft\r\nTeams of four play at noon."));
}

/// However many real links stand before it, the one a join line hides among them is found: links
/// that go to Teams don't use up how many are looked at (#3038 review).
#[test]
fn a_false_link_among_many_real_ones_is_found() {
    let evil = "https://login.evil.example/join";
    let (plain, wrapped) = (format!("{JOIN} "), format!("{} ", safe(&[JOIN])));
    for real in [plain.repeat(300), wrapped.repeat(300)] {
        let old = format!("Microsoft Teams meeting\r\nClick here to join the meeting {real}{evil}\r\n");
        let new = format!("Microsoft Teams meeting\r\nJoin: {real}{evil}\r\n");
        for text in [old, new] {
            assert_eq!(false_join(&text).as_deref(), Some("login.evil.example"));
            assert_eq!(false_join(&text.replace(evil, JOIN)), None);
        }
    }
    let mut links = vec![("Our news", "https://www.example.org/news"); 300];
    links.extend(vec![("Join the meeting", JOIN); 300]);
    assert_eq!(false_join_link(true, links.clone()), None);
    links.push(("Join the meeting", evil));
    assert_eq!(false_join_link(true, links).as_deref(), Some("login.evil.example"));
}

/// A rewritten link is judged by every value of the parameter that names where it goes, its name
/// written with escapes or not: which of them the service follows isn't known here (#3038 review).
#[test]
fn a_rewritten_link_is_judged_by_every_value_it_names() {
    let teams = "https-3A__teams.microsoft.com_meet_1";
    let evil = "https-3A__login.evil.example_join";
    let defense = |query: &str| format!("https://urldefense.proofpoint.com/v2/url?{query}&d=DwMF");
    let links = |query: &str| format!("https://eur01.safelinks.protection.outlook.com/?{query}&data=05");
    let (safe_teams, safe_evil) = ("https%3A%2F%2Fteams.microsoft.com%2Fmeet%2F1", "https%3A%2F%2Flogin.evil.example%2Fjoin");
    for bad in [
        defense(&format!("u={teams}&u={evil}")),
        defense(&format!("u={evil}&u={teams}")),
        defense(&format!("u={teams}&%75={evil}")),
        defense(&format!("%55={evil}")),
        links(&format!("url={safe_teams}&%75rl={safe_evil}")),
        links(&format!("url={safe_teams}&u%52%4C={safe_evil}")),
        // One rewriter round the other.
        safe(&[&defense(&format!("u={teams}&u={evil}"))]).replace("&u=", "%26u=").replace("&d=", "%26d="),
    ] {
        assert!(!goes_to_join_link(&bad), "{bad}");
        assert_eq!(join_link_in(&block(&bad)), None, "{bad}");
        assert_eq!(false_join(&block(&bad)).as_deref(), Some("login.evil.example"), "{bad}");
    }
    // More of them than are read, or one that can't be: not known whole, so said by the service's host.
    for (part, host) in [
        (defense(&format!("{}u={evil}", format!("u={teams}&").repeat(4))), "urldefense.proofpoint.com"),
        (defense(&format!("u={teams}&u=nowhere")), "urldefense.proofpoint.com"),
        (links(&format!("url={safe_teams}&%75rl=nowhere")), "eur01.safelinks.protection.outlook.com"),
    ] {
        assert!(!goes_to_join_link(&part), "{part}");
        assert_eq!(false_join(&block(&part)).as_deref(), Some(host), "{part}");
    }
    // Written with an escape, or twice, and Teams all of it: a meeting's.
    for good in [defense(&format!("%75={teams}")), defense(&format!("u={teams}&u={teams}")), links(&format!("%75rl={safe_teams}"))] {
        assert_eq!(join_link_in(&block(&good)).as_deref(), Some(good.as_str()), "{good}");
        assert_eq!(false_join(&block(&good)), None, "{good}");
    }
}
