# JMAP servers

> **Last reviewed:** 2026-12-27 · **Last updated:** 2026-12-27 · **Change:** major

A JMAP account reaches its server over HTTPS; [jmap.md](jmap.md) says what MailCraft does with
one. This page says what has been seen working on JMAP servers other than the in-process
stand-in, one server and version at a time, and what has not. Everything here was tried with
made-up mail; no real mailbox was used.

## Nextxch

**Seen:** `nextxch/server:1.4.4` in Docker on 127.0.0.1 with a throwaway account and mail
delivered over its SMTP port. Push was tried in the browser build (`trunk serve`, the account
named by a local `window.mailcraftJmap`); calendars were tried in the desktop app.

| What | Result | Notes |
|---|---|---|
| Push: event source | Works | Opens with the credential in the `Authorization` header and answers `200 text/event-stream`; the server's pings keep the stream open |
| Push: new mail | Works | A delivered message starts the account's Send/Receive within one to three seconds; after a restart the stream opens again and catches up |
| Push: `StateChange` | New mail only | Sends StateChange for new mail, not for changes made over JMAP; sends the current state as soon as a stream opens |
| Calendars: events | Work | Events at the right times: zones, whole days, floating events, and a series with one moved occurrence |
| Calendars: organizer | Works | Comes from `organizerCalendarAddress` |
| Calendars: invitations | Work | Answered by mail once each, through the server |

## Not yet tried

Stalwart, Fastmail, Cyrus, Apache James and other JMAP servers. On Nextxch: sending from
MailCraft, changes going up, contacts and search.

## Revision history

| Date | Change | Summary |
|---|---|---|
