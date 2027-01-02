# MailCraft roadmap

Draft, 31 December 2026. Proposed for the maintainers to agree.

MailCraft is a mail, calendar, contacts and tasks program that aims for parity with Microsoft Outlook, then goes further
on speed, openness, privacy and agent control.

Every feature below comes from the current `ROADMAP.md`, `docs/gaps.md`, the parity documents, releases and issues. Each
one names its source. "Gap" means a row in `docs/gaps.md`, which stays the detailed list of shortfalls.

**Next:** leave beta, when every item of the beta checklist passes (`ROADMAP.md`, stage line).

## Features

### BETA-01 Run the public beta

**Outcome:** Anyone with a Microsoft account can use MailCraft for real mail, as a public beta.
**Status:** done. In public beta since 0.8.0.
**Depends on:** none.
**Source:** ROADMAP.md, "The beta checklist"; release v0.8.0.

- A public release is offered as a working beta.

### BETA-02 Leave beta

**Outcome:** MailCraft leaves beta once testers have used it on their own mail and nothing was lost.
**Status:** in progress. The beta run is under way; the roadmap last counted one tester short.
**Depends on:** MS-01, ALERT-01, SIGN-01, PLAT-01, SEC-02.
**Source:** ROADMAP.md, beta checklist B1 to B5, B7 and B8, and step R8; issue #11.

- At least 5 testers who are not authors use it on 14 working days, on at least 2 devices each.
- Windows x64, macOS and Linux x86_64 each have a tester.
- No data loss, and no crash that loses work.
- Testers confirm rich text mail, accounts in step with Outlook on the web, and large mailboxes.

### BETA-03 Stay quick with 200,000 messages

**Outcome:** A very large mailbox opens, saves and searches quickly on the reference machine.
**Status:** done. Met on the reference machine; testers' reports are part of BETA-02.
**Depends on:** none.
**Source:** ROADMAP.md, step R6 and checklist B8.

- Opens in under 3 seconds and saves in under 1 second.
- Uses under 1 GB of memory.
- Testers' own reports are counted under BETA-02.

### MS-01 Keep Microsoft accounts in step

**Outcome:** Mail, folders, drafts, sending and undo work through Microsoft Graph alone.
**Status:** in progress. Done but for R3.8, issue #19.
**Depends on:** none.
**Source:** ROADMAP.md, step R3 and checklist B7; issue #19.

- Folders, mail and changes stay in step both ways.
- No IMAP or SMTP connection is left for a Microsoft account (R3.8).

### MS-02 Shared and delegated calendars

**Outcome:** A person can read and change the shared mailboxes and calendars they have been given.
**Status:** in progress. Shared calendars work; delegated calendars with their permissions are still to come.
**Depends on:** MS-01.
**Source:** ROADMAP.md, "After beta" item 1; docs/gaps.md, gap 5; issues #70 and #2353.

- Shared mailboxes' calendars can be read, and changed where allowed.
- Calendars can be opened by address.
- Delegated calendars work with their permissions.

### EXCH-01 Exchange server accounts

**Outcome:** People on their organisation's own Exchange server have mail, calendars and contacts.
**Status:** in progress. Mail works; calendars and contacts are a preview; issue #2110 is open.
**Depends on:** none.
**Source:** docs/gaps.md, gap 5; ROADMAP.md, "Features", Servers; issues #252 and #2110.

- Mail, own calendars and contacts work beyond a preview.
- Automatic replies and server rules can be managed.
- Tried on real servers of each kind supported.

### IMAP-01 Two-way mail for IMAP accounts

**Outcome:** What a person does to mail here also happens on their mail server.
**Status:** in progress. Everyday changes go up; folder changes and drafts do not yet.
**Depends on:** none.
**Source:** docs/gaps.md, gap 1 and 2.

- Read marks, flags, moves, deletes and sent copies go up.
- Folder changes, drafts and copies go up too.
- More providers are tried live.

### IMAP-02 New mail at once on IMAP

**Outcome:** New mail in the Inbox shows within moments where the server can announce it.
**Status:** done. Done for the Inbox of accounts whose server offers IDLE.
**Depends on:** IMAP-01.
**Source:** ROADMAP.md, "After beta" item 8; issue #276.

- The Inbox of an account whose server offers IDLE is watched.

### GOOG-01 Sign in with Google on the desktop

**Outcome:** A person can add a Gmail or Google Workspace account with Google's own sign-in.
**Status:** done. Google verified the access in December 2026.
**Depends on:** none.
**Source:** docs/gaps.md, gap 3; issues #232 and #984.

- Google sign-in is offered to any Google address.
- An app password remains possible.

### DAV-01 Calendars and contacts beyond Microsoft

**Outcome:** Accounts such as iCloud, Fastmail and Nextcloud have their calendars and contacts here.
**Status:** in progress. Two-way as a preview; issue #209 is open.
**Depends on:** none.
**Source:** ROADMAP.md, "After beta" item 9; docs/gaps.md, gap 5; issue #209.

- Calendars and contacts stay in step both ways.
- Web calendars can be subscribed to.
- It is no longer a preview.

### JMAP-01 JMAP accounts

**Outcome:** A JMAP account can be read, changed and sent from, on the desktop and in the browser.
**Status:** done. Reading, changes, sending and push are recorded as done.
**Depends on:** none.
**Source:** ROADMAP.md, "The browser build" item 2 and milestone M6; issues #226, #1014, #1074 and #1522.

- Mail is read, changes go up and mail is sent.
- New mail arrives by push where the server offers it.

### READ-01 Show designed mail faithfully

**Outcome:** Newsletters and designed mail look as their sender meant, with nothing run.
**Status:** in progress. The gap list calls it close, not exact.
**Depends on:** none.
**Source:** docs/gaps.md, gap 6; ROADMAP.md, milestone M2.

- Layout, colours, fonts and attached pictures are shown.
- Mixed right-to-left and left-to-right lines are right.
- The differences listed in gap 6 are closed.

### READ-02 Message list in columns

**Outcome:** A person can choose, size and sort columns in the message list.
**Status:** in progress. Columns shipped in v0.17.0; issue #344 is open.
**Depends on:** none.
**Source:** ROADMAP.md, parity theme 3; issue #344; release v0.17.0.

- Columns can be turned on, sized and sorted.
- Issue #344 is closed.

### READ-03 All accounts in one list

**Outcome:** A person with several accounts can read all their Inboxes together.
**Status:** done. All Accounts is in the folder pane.
**Depends on:** none.
**Source:** ROADMAP.md, "After beta" item 16; issue #625.

- Inboxes, Drafts, Sent, Deleted and Archives are combined.

### READ-04 Snooze a message

**Outcome:** A message leaves the Inbox and comes back at a chosen time.
**Status:** in progress. Shipped on desktop and in the browser in v0.20.0; JMAP server mail is left.
**Depends on:** none.
**Source:** ROADMAP.md, "After beta" item 6; docs/gaps.md, gap 17; issue #949.

- Snooze works in the window on every kind of account.
- JMAP server mail can be snoozed.

### READ-05 Clean up and find mail in bulk

**Outcome:** A person can clear or gather many messages with one command.
**Status:** planned. Listed as missing in gap 17.
**Depends on:** none.
**Source:** ROADMAP.md, parity themes 14 and 16, and "After beta" item 12; docs/gaps.md, gap 17.

- Search Folders.
- Sweep, Ignore and Clean Up Conversation.
- Action Shortcuts.

### READ-06 Focused Inbox

**Outcome:** Mail is split as Outlook splits it, and stays in step with Outlook.
**Status:** planned. Listed as missing in gap 17.
**Depends on:** MS-01.
**Source:** ROADMAP.md, "After beta" item 11; docs/gaps.md, gap 17.

- Focused and Other match what Outlook shows.

### READ-07 Take attachments out quickly

**Outcome:** An attachment can be dragged to another program, and looked at quickly on macOS.
**Status:** in progress. Dragging works on Windows only; Quick Look is not started in the record.
**Depends on:** none.
**Source:** ROADMAP.md, "After beta" item 16; issues #626 and #627.

- Attachments drag out on Windows, macOS and Linux.
- Quick Look works on macOS.

### RULE-01 Rules and automatic replies on the server

**Outcome:** Rules and out-of-office replies work while MailCraft is closed, on every server that allows it.
**Status:** in progress. Microsoft accounts have both; more conditions and other servers are left.
**Depends on:** none.
**Source:** ROADMAP.md, parity theme 6 and "After beta" item 11; docs/gaps.md, gap 17; issues #566 and #2110.

- Microsoft accounts have both.
- Forwarding and the other conditions and actions are covered.
- Servers that offer Sieve are covered.

### WRITE-01 Write and answer in rich text

**Outcome:** A person can write, reply and sign in rich text, with the original kept.
**Status:** done. Step R4 is recorded as done; testers' proof is part of BETA-02.
**Depends on:** none.
**Source:** ROADMAP.md, step R4; proof by testers is checklist B5.

- Replies keep the look of the original.
- Signatures can hold a logo.

### WRITE-02 Send later and undo a send

**Outcome:** A message can go at a chosen time, or be stopped just after Send.
**Status:** done. Both are recorded as there.
**Depends on:** none.
**Source:** ROADMAP.md, parity theme 8 and "Features", Writing mail; issue #950.

- A send time can be chosen.
- A wait before sending can be set.

### WRITE-03 Spelling and grammar

**Outcome:** Mistakes are marked while writing, with nothing sent away for it.
**Status:** in progress. Spelling is done; grammar is open.
**Depends on:** none.
**Source:** ROADMAP.md, parity theme 11 and "After beta" item 15; docs/gaps.md, gap 7; issues #954 and #1797.

- Spelling works offline on every platform.
- Grammar is checked on the computer.

### WRITE-04 Warn before a risky send and report phishing

**Outcome:** A person is warned before mail goes to the wrong people, and can report a bad message.
**Status:** in progress. Warnings are done; Report Phishing is missing.
**Depends on:** none.
**Source:** ROADMAP.md, "After beta" item 5; docs/gaps.md, gap 17; issues #508 and #509.

- Lookalike and outside recipients are asked about.
- Report Phishing is there.

### WRITE-05 Answer receipts

**Outcome:** A person can answer a read receipt, and see the receipts that come in.
**Status:** planned. Asking for receipts works; answering is missing.
**Depends on:** none.
**Source:** ROADMAP.md, "After beta" item 13; docs/gaps.md, gap 17.

- A read receipt can be answered on request.
- Incoming receipts are shown as such.

### SAFE-01 Signed and encrypted mail

**Outcome:** A person can sign, encrypt and check mail with S/MIME and OpenPGP.
**Status:** in progress. Issue #30 is closed; the rest is in gap 16.
**Depends on:** none.
**Source:** ROADMAP.md, "After beta" item 7; docs/gaps.md, gap 16; issue #30.

- Signatures are checked where a message is read.
- Mail can be signed and encrypted when sent, and opened when encrypted.
- What is left in gap 16 is closed.

### SAFE-02 Keep the local mailbox encrypted

**Outcome:** A person can encrypt the mailbox on their computer and keep a recovery key.
**Status:** done. Shipped in v0.19.0, off unless turned on.
**Depends on:** none.
**Source:** Release v0.19.0; pull request #3159.

- Encryption can be turned on.
- A recovery key is given.

### SEC-02 Meet the CASA and DASA security floor

**Outcome:** Every applicable requirement of the two public security standards is met.
**Status:** in progress. CASA assessment passed at AL1; the project's own table still has open rows.
**Depends on:** PLAT-01.
**Source:** ROADMAP.md, checklist B11; docs/gaps.md, gap 20; docs/casa-requirements.md.

- Every applicable CASA requirement passes.
- Every applicable DASA requirement passes.

### CAL-01 Calendar and meetings

**Outcome:** A person can run their calendar, send invitations and answer them.
**Status:** in progress. Done for Microsoft 365; thinner elsewhere.
**Depends on:** none.
**Source:** ROADMAP.md, checklist B6 and milestone M4; docs/gaps.md, gap 9 and 10; docs/calendar-parity.md.

- Microsoft 365 invitations, updates and answers work.
- Accounts without a server calendar can send invitations.
- Proven in the beta run.

### CAL-02 Find rooms and times over several days

**Outcome:** A person can find a free room and a time that suits everyone over several days.
**Status:** planned. Find a Time covers one day today.
**Depends on:** CAL-01.
**Source:** ROADMAP.md, "After beta" item 14; docs/gaps.md, gap 9; docs/calendar-parity.md.

- Rooms can be found.
- Find a Time covers several days and can pick a time.

### CAL-03 Schedule view

**Outcome:** Several people or calendars can be seen as rows.
**Status:** planned. docs/calendar-parity.md marks it Later.
**Depends on:** CAL-01.
**Source:** ROADMAP.md, parity theme 12; docs/calendar-parity.md.

- People or calendars are shown as rows on one timeline.

### ALERT-01 Reminders and new mail alerts

**Outcome:** Reminders and new mail come up as system notifications while MailCraft runs.
**Status:** in progress. Built and seen on Linux and macOS; the roadmap has no Windows report.
**Depends on:** none.
**Source:** ROADMAP.md, checklist B6 and step R7; docs/gaps.md, gap 11; issue #25.

- Seen working on Windows, macOS and Linux.

### PEOPLE-01 Contact groups and the directory

**Outcome:** A person can write to a group, and find colleagues while addressing.
**Status:** in progress. An Exchange server's address list is searched; contact groups are missing.
**Depends on:** none.
**Source:** ROADMAP.md, parity theme 13 and "After beta" item 10; docs/gaps.md, gap 17.

- Contact groups can be made and used.
- The organisation's directory is searched while addressing.

### TASK-01 Tasks in step with Microsoft To Do

**Outcome:** Tasks are the same here and in Microsoft To Do, and easy to see.
**Status:** in progress. Tasks are in step; My Day, repeats with To Do and the To-Do Bar are left.
**Depends on:** MS-01.
**Source:** ROADMAP.md, parity theme 4 and "After beta" item 10; docs/gaps.md, gap 17; issues #248 and #3122.

- Tasks stay in step both ways.
- My Day, flagged mail and repeating tasks stay in step.
- The To-Do Bar is there.

### FILE-01 Import an Outlook .pst file

**Outcome:** A person leaving Outlook can bring their archive.
**Status:** done. Import works, with a report.
**Depends on:** none.
**Source:** ROADMAP.md, "After beta" item 3; issue #815.

- Mail, contacts, calendar, tasks and notes come in, with a report.

### FILE-02 Open .msg, .ost and .olm files

**Outcome:** A person can open the other files Outlook saves.
**Status:** planned. Listed as missing in gap 12.
**Depends on:** none.
**Source:** ROADMAP.md, parity theme 15; docs/gaps.md, gap 12; docs/file-format-parity.md.

- .msg files import.
- .ost and .olm files import.

### PRINT-01 Print mail, calendars and contacts

**Outcome:** What is in view prints well on every system.
**Status:** in progress. Printing shipped; preview and other calendar styles are left.
**Depends on:** none.
**Source:** ROADMAP.md, parity theme 1 and "After beta" item 4; docs/gaps.md, gap 15.

- Print and Save as PDF work.
- A print preview and the other calendar styles are there.

### LANG-01 MailCraft in more languages

**Outcome:** People can use MailCraft in their own language, checked by a native speaker.
**Status:** in progress. English is complete; the others are previews.
**Depends on:** none.
**Source:** ROADMAP.md, "After beta" item 15; docs/gaps.md, gap 14; docs/translating.md.

- Preview languages are reviewed by native speakers.
- Right-to-left layout is right.

### LOOK-01 Colour schemes of your own

**Outcome:** A person can load a whole palette from a file, with text kept readable.
**Status:** planned. Only accents and high contrast today.
**Depends on:** none.
**Source:** ROADMAP.md, "After beta" item 17; docs/gaps.md, gap 17.

- A light, dark or high contrast palette loads from a file.
- Contrast is checked.

### SIGN-01 Remember sign-ins on every system

**Outcome:** A person signs in once, and it lasts over a restart.
**Status:** in progress. Seen on Windows; other systems still to be seen.
**Depends on:** none.
**Source:** ROADMAP.md, step R5 and checklist B9; docs/gaps.md, gap 4.

- Seen across a restart on Windows, macOS, GNOME and KDE.

### PLAT-01 Signed builds that update themselves

**Outcome:** People can install and update without a warning from their system.
**Status:** in progress. Windows is signed since v0.17.0; macOS is not.
**Depends on:** none.
**Source:** ROADMAP.md, checklist B10 and step R7; docs/gaps.md, gap 18.

- Windows and macOS builds are signed.
- The Microsoft registration is publisher verified.
- macOS copies update themselves.

### AGENT-01 Control by scripts and AI agents

**Outcome:** Every action can be run by a script or an agent, within what the owner allows.
**Status:** done. The roadmap gives it 100% and no hours left.
**Depends on:** none.
**Source:** ROADMAP.md, "Features", Agents; docs/mcp.md; docs/control-protocol.md.

- Every action has a documented command.
- The command line, control channel and MCP server reach them.

### AND-01 Android app

**Outcome:** MailCraft runs on a phone or tablet.
**Status:** in progress. Reading, writing, notifications and both kinds of account are built, and v0.20.0 has an Android file to install.
**Depends on:** MS-01, IMAP-01.
**Source:** ROADMAP.md, "After beta" item 2; docs/gaps.md, gap 19; issue #2804; docs/android.md.

- Microsoft and IMAP accounts work, with mail kept on the device.
- What gap 19 lists as missing is closed.
- It is in a release.

### WEB-01 Review the browser build

**Outcome:** People know what works in the browser, and in which browsers.
**Status:** planned. The roadmap says it has not yet been reviewed in use.
**Depends on:** none.
**Source:** ROADMAP.md, "The browser build" item 1.

- It is run in the main browsers.
- What works and what is missing is listed.

### WEB-02 Microsoft accounts in the browser

**Outcome:** A person can use a Microsoft account in the browser build.
**Status:** planned. Not started in the record.
**Depends on:** WEB-01, MS-01.
**Source:** ROADMAP.md, "The browser build" item 3.

- A Microsoft account works through Microsoft Graph.

### WEB-03 Gmail accounts in the browser

**Outcome:** A person can use Gmail or Google Workspace in the browser build.
**Status:** planned. Issue #233 is open.
**Depends on:** WEB-01, GOOG-01.
**Source:** ROADMAP.md, "The browser build" item 4; issue #233.

- Google sign-in works in the browser.
- Mail is read, changed and sent.
