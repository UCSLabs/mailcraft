// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The window's own commands (`ui.*`) and what an agent may do with each. They are registered in
//! `mailcraft-ui-egui`, which the engine doesn't know, and an MCP server without a window needs
//! their class too: so they are listed here. (An engine command says it where it is defined:
//! [`crate::CommandSpec::safe`], [`crate::CommandSpec::asks`], [`crate::CommandSpec::never`].)
//! One that is registered and not here is refused, and a test of the window's fails.

use super::rules::Rules;
use super::{Access, Class, FileUse};
use crate::agent_rules::Names;

/// A command of the window's, with its rules.
pub(super) struct WindowCommand {
    pub id: &'static str,
    pub rules: Rules,
}

/// As [`crate::CommandSpec::safe`].
const fn safe(id: &'static str) -> WindowCommand {
    classed(id, Access::Safe)
}

/// As [`crate::CommandSpec::asks`].
const fn asks(class: Class, id: &'static str) -> WindowCommand {
    classed(id, Access::Owner(class))
}

/// As [`crate::CommandSpec::never`].
const fn never(id: &'static str) -> WindowCommand {
    classed(id, Access::Never)
}

const fn classed(id: &'static str, access: Access) -> WindowCommand {
    WindowCommand { id, rules: Rules { access: Some(access), names: Names::Any, file: None, says: &[] } }
}

impl WindowCommand {
    /// As [`crate::CommandSpec::names_messages`].
    const fn names_messages(mut self) -> Self {
        self.rules.names = Names::Messages;
        self
    }
    /// As [`crate::CommandSpec::file`].
    const fn file(mut self, param: &'static str, used: FileUse) -> Self {
        self.rules.file = Some((param, used));
        self
    }
    /// As [`crate::CommandSpec::says`].
    const fn says(mut self, params: &'static [&'static str]) -> Self {
        self.rules.says = params;
        self
    }
}

pub(super) const WINDOW_COMMANDS: &[WindowCommand] = &[
    // The account's Exchange server asked again what else the mailbox takes mail at (a read of its own
    // server's address book); nothing is changed.
    safe("ui.readOrganisation"),
    safe("ui.tab"),
    safe("ui.showAttachmentMessage"),
    safe("ui.backstage"),
    safe("ui.collapseRibbon"),
    safe("ui.ribbonMode"),
    // Marks drawn over a message or a signature while it is edited. They are not part of it (#1278).
    safe("ui.showFormattingMarks"),
    safe("ui.dialog").says(&["name"]),
    safe("ui.closeDialog"),
    safe("ui.theme"),
    safe("ui.spelling"),
    // Ignore All: kept until MailCraft quits, never saved.
    safe("ui.dictionary.ignore"),
    safe("ui.highContrast"),
    safe("ui.animations"),
    safe("ui.accent"),
    safe("ui.darkStyle"),
    safe("ui.startView"),
    safe("ui.lightMessages"),
    safe("ui.lightCompose"),
    safe("ui.showBcc"),
    safe("ui.showCc"),
    safe("ui.showAllAccounts"),
    safe("ui.pinFavorites"),
    safe("ui.language"),
    safe("ui.interfaceSize"),
    safe("ui.focusSearch"),
    safe("ui.advancedSearch"),
    safe("ui.sync"),
    safe("ui.cancelSignIn"),
    safe("ui.cancelSync"),
    // Stops reading a mailbox in the background; the one open stays (#519).
    safe("ui.cancelOpen"),
    safe("ui.skipSync"),
    safe("ui.favorites"),
    safe("ui.copyAdminConsentLink"),
    safe("ui.approvalHelp"),
    safe("ui.copyAdminMessage"),
    safe("ui.toggleFolder"),
    safe("ui.openWindow"),
    safe("ui.eventWindow").says(&["do", "attendees"]),
    safe("ui.clearPictureCache"),
    safe("ui.selectAllInMessage"),
    // (Refused by the window itself unless the owner has the daily check on.)
    safe("ui.checkForUpdates"),
    safe("ui.toggleCalendarGroup"),
    safe("ui.findInvitation"),
    // Opens a form in the owner's window, filled in from a message; nothing is made until saved.
    safe("ui.dropOnModule"),
    asks(Class::Send, "ui.downloadPictures"),
    // Unsubscribes from a list: one click reaches its server, by mail writes to it.
    asks(Class::Send, "ui.unsubscribe").says(&["message"]),
    asks(Class::Send, "ui.unsubscribeMany").names_messages().says(&["mail"]),
    asks(Class::Send, "ui.retryPictures"),
    asks(Class::Send, "ui.joinMeeting"),
    asks(Class::Send, "ui.reportProblem").file("path", FileUse::Writes { ext: "txt" }),
    asks(Class::Delete, "ui.closeWindow"),
    // Mail to keep offline (#143): what is kept on this computer; the server keeps it all.
    asks(Class::Accounts, "ui.keepOffline"),
    asks(Class::Accounts, "ui.connectMicrosoft"),
    asks(Class::Accounts, "ui.automaticRepliesSignIn"),
    asks(Class::Accounts, "ui.connectFavorites"),
    asks(Class::Accounts, "ui.allowSharedSend").says(&["account"]),
    asks(Class::Accounts, "ui.allowSharedCalendars").says(&["account"]),
    asks(Class::Accounts, "ui.allowSync").says(&["account"]),
    asks(Class::Accounts, "ui.allowTasks").says(&["account"]),
    asks(Class::Accounts, "ui.allowRules").says(&["account"]),
    asks(Class::Accounts, "ui.allowAutomaticReplies").says(&["account"]),
    asks(Class::Accounts, "ui.checkCalendar"),
    asks(Class::Accounts, "ui.adminConsent"),
    asks(Class::Accounts, "ui.signInAgain"),
    asks(Class::Accounts, "ui.microsoftClientId"),
    asks(Class::Accounts, "ui.rememberSignIn"),
    asks(Class::Accounts, "ui.graphSwitch"),
    asks(Class::Accounts, "ui.switchToGraph").says(&["account", "answer"]),
    // The owner's yes to the servers of a mailbox opened from a file.
    asks(Class::Accounts, "ui.confirmServers"),
    // A message must not change the owner's custom dictionary, or read it back.
    asks(Class::Settings, "ui.dictionary.add"),
    asks(Class::Settings, "ui.dictionary.remove"),
    asks(Class::Settings, "ui.dictionary.list"),
    asks(Class::Settings, "ui.alwaysDownloadPictures"),
    asks(Class::Settings, "ui.downloadPicturesAutomatically"),
    asks(Class::Settings, "ui.downloadPicturesFromContacts"),
    asks(Class::Settings, "ui.keepPictures"),
    asks(Class::Settings, "ui.senderImages"),
    asks(Class::Settings, "ui.desktopAlerts"),
    asks(Class::Settings, "ui.privateTitles"),
    asks(Class::Settings, "ui.closeToTray"),
    asks(Class::Settings, "ui.dockBadge"),
    asks(Class::Settings, "ui.repliesInWindow"),
    asks(Class::Settings, "ui.attachmentPictures"),
    asks(Class::Settings, "ui.removeTrackingCodes"),
    asks(Class::Settings, "ui.swipeAction"),
    asks(Class::Settings, "ui.updateCheck"),
    asks(Class::Settings, "ui.updateInstall"),
    asks(Class::Settings, "ui.dismissUpdateNotice"),
    asks(Class::Settings, "ui.dismissSettingsNotice"),
    asks(Class::Settings, "ui.dismissKeptUnsavedNotice"),
    asks(Class::Settings, "ui.dismissSoftwareNotice"),
    // Pictures by plain http, where https didn't bring them: the owner's yes alone.
    never("ui.downloadPicturesUnencrypted"),
    // Every sign-in of the owner's Microsoft account, in every program: the owner's click alone.
    never("ui.endMicrosoftSessions"),
    never("ui.signatureFile"),
    never("ui.chooseSignatureFile"),
    // Whether the mailbox is encrypted on this computer, and its recovery key: the owner's alone.
    never("ui.encryptMailbox"),
    never("ui.decryptMailbox"),
    never("ui.encryptionLeftovers"),
    never("ui.showRecoveryKey"),
    // The owner's Dismiss and Snooze of an event's reminder (#2860), as `calendar.dismissReminder`.
    never("ui.dismissReminder"),
    never("ui.snoozeReminders"),
    // A search of the server goes only on the owner's own click (R6.2).
    never("ui.moreResultsOnServer"),
    // File pickers are the owner's; agents pass `data`.
    never("ui.open"),
    never("ui.import"),
    never("ui.attach"),
    // A message file the owner opened, kept or written out: the owner's own doing (#515), and its
    // files opened or saved (#3112).
    never("ui.moveWindowMessage"),
    never("ui.saveWindowMessage"),
    never("ui.openWindowAttachment"),
    never("ui.saveWindowAttachment"),
    never("ui.saveAllWindowAttachments"),
    // Anything an agent chooses onto the owner's clipboard.
    never("ui.copyLinkAddress"),
    never("ui.copySelection"),
    // The Calendar's Copy is the owner's own: it puts the set they selected on the window's own
    // clipboard, which is theirs, and an agent's place is never taken there — asked or granted.
    never("ui.calendarCopy"),
    // Cut also writes the owner's clipboard; no agent grant permits it.
    never("ui.calendarCut"),
    // Paste puts that clipboard where the owner picked, moving what was cut: the window's
    // clipboard is the owner's, so no agent grant reaches it either.
    never("ui.calendarPaste"),
    // A file from a message opened with another program: only ever the owner's own doing.
    never("ui.openPicture"),
    never("ui.openDraftAttachment"),
    never("ui.previewAttachment"),
    // Installing a new version, or going back to the one before: only the owner's click.
    never("ui.restartToUpdate"),
    never("ui.goBackVersion"),
    // The owner's own answer to whether the categories of an IMAP account go to its mail server
    // (#3355): an agent never gives it, asked or not.
    never("ui.categoriesOnServer"),
    // The owner's own answer to whether what is changed here goes to an account's calendar and
    // contacts servers (#209): an agent never gives it, asked or not.
    never("ui.davSend"),
    // Everything MailCraft keeps on this computer, gone (#177): only the owner's own click.
    never("ui.removeAllData"),
    // Another program (the file manager) started on the owner's screen, as for an attachment
    // (#460): only ever the owner's own click.
    never("ui.openDataFolder"),
    // The mailbox kept in the browser's storage, replaced or downloaded: only the owner's click.
    never("ui.replaceStoredMailbox"),
    never("ui.downloadStoredMailbox"),
    // The redacted log tail, and the clipboard overwritten with it.
    never("ui.copyDiagnostics"),
    // Only the owner may configure an OAuth registration; an agent has no route to its
    // installed-app registration value, even when granted account/settings commands.
    never("ui.googleClientId"),
    never("ui.googleClientSecret"),
    // The owner's own keys (#30 R12, R13): imported, removed and looked for in the window only,
    // through a file picker and a passphrase typed there; and a key marked Verified only by the
    // owner, in the dialog that shows its fingerprint (R6, R23).
    never("ui.importPrivateKey"),
    never("ui.removePrivateKey"),
    never("ui.refreshOwnKeys"),
    never("ui.importPublicKey"),
    never("ui.verifyKey"),
    never("ui.markKeyVerified"),
];
