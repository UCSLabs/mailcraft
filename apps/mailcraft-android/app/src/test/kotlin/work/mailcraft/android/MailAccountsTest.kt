// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** An [AccountsApi] with no accounts that sign in with a password. */
internal abstract class NoMailApi : AccountsApi {
    override suspend fun findServers(email: String): LookupResult = LookupResult.Refused("")

    override suspend fun addMail(form: AddAccountState.Mail): MailResult = MailResult.Failed("")

    override suspend fun enterPassword(account: ULong, password: Typed): MailResult = MailResult.Failed("")

    override suspend fun syncState(): SyncState? = null
}

private val servers = SetupForm(
    username = "ada@example.org",
    incoming = ServerForm("imap.example.org", "993", startTls = false),
    outgoing = ServerForm("smtp.example.org", "587", startTls = true),
)

private class MailApi : AccountsApi {
    var found: LookupResult = LookupResult.Servers(servers)
    var result: MailResult = MailResult.Ready(9u)
    var gate: CompletableDeferred<Unit>? = null
    var needed: Set<ULong> = emptySet()
    var problems = emptyList<String>()
    var said = emptyMap<ULong, String>()
    val looked = mutableListOf<String>()
    val added = mutableListOf<AddAccountState.Mail>()
    val entered = mutableListOf<Pair<ULong, String>>()

    override suspend fun findServers(email: String): LookupResult {
        looked.add(email)
        gate?.await()
        return found
    }

    override suspend fun addMail(form: AddAccountState.Mail): MailResult {
        added.add(form)
        gate?.await()
        return result
    }

    override suspend fun enterPassword(account: ULong, password: Typed): MailResult {
        entered.add(account to password.text)
        gate?.await()
        return result
    }

    var meanwhile: () -> Unit = {}

    override suspend fun syncState() = SyncState(needed, problems, said).also { meanwhile() }

    override suspend fun signIn(email: String, keep: KeepChoice): SignInResult = SignInResult.Cancelled

    override suspend fun grant(account: ULong, permission: PermissionKind): GrantResult = GrantResult.Cancelled

    override suspend fun status(account: ULong, permission: PermissionKind) = PermissionStatus.Unknown

    override suspend fun remove(account: ULong) = true

    override fun approvalLink(email: String): String? = null

    override fun cancel() = Unit
}

/** Add Account for a mail account with a password; every address and server is invented. */
class MailAccountsTest {
    private val api = MailApi()
    private val post = AccountItem(9u, "Ada", "ada@example.org", emptyList(), microsoft = false, passwordSignIn = true)
    private val ready = mutableListOf<Triple<ULong, KeepChoice, Boolean>>()
    private val controller = AccountsController(
        api = api,
        scope = CoroutineScope(Dispatchers.Unconfined),
        texts = EnglishTexts,
        accounts = { listOf(post) },
        changed = {},
        copy = {},
        signedIn = { account, keep, added -> ready.add(Triple(account, keep, added)) },
    )
    private val actions = controller.actions()
    private val ui get() = controller.ui.value
    private val form get() = ui.add as AddAccountState.Mail

    private fun toServers() {
        actions.mail.onStart()
        actions.mail.onName("Ada")
        actions.mail.onEmail("ada@example.org")
        actions.mail.onNext()
    }

    @Test
    fun theAddressFindsTheServersAndThePasswordAddsTheAccount() {
        assertEquals(AddAccountState.Choice, ui.add)
        actions.mail.onStart()
        actions.mail.onEmail("ada@example.org")
        assertTrue("nothing is looked up while the address is typed", api.looked.isEmpty())
        actions.mail.onNext()
        assertEquals(listOf("ada@example.org"), api.looked)
        assertEquals(servers, form.setup)
        assertFalse(form.showServers)
        actions.mail.onPassword("a secret")
        actions.onKeepSpan(KeepSpan.Week1)
        actions.mail.onNext()
        assertEquals("a secret", api.added.single().password.text)
        assertEquals(AddAccountState.Done(9u), ui.add)
        assertEquals(listOf(Triple<ULong, KeepChoice, Boolean>(9u, KeepChoice(KeepSpan.Week1), true)), ready)
    }

    @Test
    fun theServersCanBeChangedAndAGuessShowsThemAtOnce() {
        api.found = LookupResult.Servers(servers.copy(found = false))
        toServers()
        assertTrue(form.showServers)
        actions.mail.onSetup { it.copy(incoming = it.incoming.copy(host = "mail.example.org", port = "0")) }
        actions.mail.onPassword("a secret")
        actions.mail.onNext()
        assertEquals("a port that isn't one is said at its server", MailNotice.Place.Incoming, form.notice?.at)
        assertTrue(api.added.isEmpty())
        actions.mail.onSetup { it.copy(incoming = it.incoming.copy(port = "143", startTls = true)) }
        assertNull(form.notice)
        actions.mail.onNext()
        assertEquals(ServerForm("mail.example.org", "143", startTls = true), api.added.single().setup?.incoming)
    }

    @Test
    fun aRefusedPasswordIsSaidAndTheFormStaysToTryAgain() {
        toServers()
        actions.mail.onNext()
        assertEquals("no password, nothing asked", MailNotice("Type the password.", MailNotice.Place.Password), form.notice)
        assertTrue(api.added.isEmpty())
        api.result = MailResult.ServerFailed(outgoing = false, 993, Trouble.SignInRefused, "app password required")
        actions.mail.onPassword("everyday")
        actions.mail.onNext()
        assertEquals(MailNotice("User name or password not accepted\napp password required", MailNotice.Place.Password), form.notice)
        assertFalse("the servers are not what is wrong", form.showServers)
        assertFalse(form.busy)
        assertTrue(ready.isEmpty())
        api.result = MailResult.Ready(9u)
        actions.mail.onPassword("an app password")
        actions.mail.onNext()
        assertEquals(AddAccountState.Done(9u), ui.add)
    }

    @Test
    fun aServerThatFailsIsNamedAtItsFieldsWhichOpen() {
        toServers()
        actions.mail.onPassword("a secret")
        assertFalse(form.showServers)
        api.result = MailResult.ServerFailed(outgoing = true, 587, Trouble.NoAnswer, "the server took too long to answer")
        actions.mail.onNext()
        assertEquals(MailNotice("No answer on port 587", MailNotice.Place.Outgoing), form.notice)
        assertTrue(form.showServers)
        assertFalse(form.busy)
        actions.mail.onSetup { it.copy(outgoing = it.outgoing.copy(port = "465")) }
        assertNull("changed, so no longer said", form.notice)
    }

    @Test
    fun everyTroubleIsSaidInItsPlaceAndNoReasonIsLost() {
        fun at(trouble: Trouble, outgoing: Boolean = false) =
            mailNotice(EnglishTexts, MailResult.ServerFailed(outgoing, 143, trouble, "why"))
        assertEquals(MailNotice("Connection refused on port 143", MailNotice.Place.Incoming), at(Trouble.ConnectionRefused))
        assertEquals(MailNotice("Couldn't look up the server's name", MailNotice.Place.Outgoing), at(Trouble.NameNotFound, outgoing = true))
        assertEquals(MailNotice("Secure connection failed\nwhy", MailNotice.Place.Incoming), at(Trouble.NotSecure))
        assertEquals(MailNotice("Couldn't sign in\nwhy", MailNotice.Place.Outgoing), at(Trouble.Other, outgoing = true))
        // Turned away without a word about the password: not called wrong.
        assertEquals(MailNotice("Couldn't sign in\nwhy", MailNotice.Place.Password), at(Trouble.SignInUnclear))
        // The incoming server took the password that the outgoing one didn't.
        val outgoing = MailNotice("Outgoing (SMTP): User name or password not accepted\nwhy", MailNotice.Place.Password)
        assertEquals(outgoing, at(Trouble.SignInRefused, outgoing = true))
        // Nothing known of either server, and nobody is blamed.
        assertEquals(MailNotice("Couldn't sign in\nThe reason isn't known"), mailNotice(EnglishTexts, MailResult.Failed("")))
        assertEquals(MailNotice("Couldn't sign in\nfull"), mailNotice(EnglishTexts, MailResult.Failed("full")))
        // Typed again there are no fields to show it at, so the server is named.
        val again = passwordNotice(EnglishTexts, MailResult.ServerFailed(outgoing = false, 993, Trouble.NoAnswer, "why"))
        assertEquals("Incoming (IMAP): No answer on port 993", again)
    }

    @Test
    fun whileTheServersAreAskedNothingChangesAndLeavingCallsItOff() {
        toServers()
        actions.mail.onPassword("a secret")
        api.gate = CompletableDeferred()
        actions.mail.onNext()
        assertTrue(form.busy)
        actions.mail.onPassword("another")
        actions.onKeepSpan(KeepSpan.entries.first { it != form.keep.span })
        actions.onStorage(KeepChoice.STORAGE_STEPS.first { it != form.keep.storageMb })
        actions.mail.onNext()
        assertEquals("what is shown is what is checked", api.added.single().keep, form.keep)
        assertEquals("a secret", form.password.text)
        actions.onLeaveAdd()
        assertEquals(AddAccountState.Choice, ui.add)
        api.gate?.complete(Unit)
        assertEquals("the late answer opens nothing", AddAccountState.Choice, ui.add)
        assertTrue(ready.isEmpty())
    }

    @Test
    fun backGoesToTheAddressWithoutThePasswordThenToTheFirstPage() {
        toServers()
        actions.mail.onPassword("a secret")
        actions.onAddBack()
        assertEquals(AddAccountState.Mail(email = "ada@example.org", name = "Ada"), ui.add)
        actions.onAddBack()
        assertEquals(AddAccountState.Choice, ui.add)
    }

    @Test
    fun anAddressMicrosoftHasGoesToMicrosoftsForm() {
        api.found = LookupResult.Microsoft
        toServers()
        assertEquals(AddAccountState.Form("ada@example.org", Notice.UseMicrosoft), ui.add)
    }

    @Test
    fun aRefusedPasswordOfAnAccountIsAskedForAgain() {
        controller.signInNeeded(9u)
        assertEquals(setOf<ULong>(9u), ui.passwordsNeeded)
        assertTrue("no permission of Microsoft's is shown for it", ui.statuses.isEmpty())
        actions.onShown(listOf(post))
        assertTrue(ui.statuses.isEmpty())
        actions.mail.onAskPassword(post)
        api.result = MailResult.ServerFailed(outgoing = false, 993, Trouble.SignInRefused, "")
        actions.mail.onNewPassword("wrong")
        actions.mail.onPasswordNext()
        assertEquals("User name or password not accepted", ui.password?.notice)
        assertEquals(setOf<ULong>(9u), ui.passwordsNeeded)
        api.result = MailResult.Ready(9u)
        actions.mail.onNewPassword("right")
        actions.mail.onPasswordNext()
        assertNull(ui.password)
        assertTrue(ui.passwordsNeeded.isEmpty())
        assertEquals(listOf<Pair<ULong, String>>(9uL to "wrong", 9uL to "right"), api.entered)
        assertEquals(listOf(Triple<ULong, KeepChoice, Boolean>(9u, KeepChoice(), false)), ready)
    }

    @Test
    fun aPasswordThatWasForgottenWithNoWindowIsAskedForWhenOneOpens() {
        var window = emptyList<AccountItem>()
        val background = AccountsController(api, CoroutineScope(Dispatchers.Unconfined), EnglishTexts, { window }, {}, {})
        background.signInNeeded(9u)
        assertTrue("not taken for a Microsoft account", background.ui.value.statuses.isEmpty())
        api.needed = setOf(4u, 9u)
        window = listOf(post)
        background.accountsShown(window)
        assertEquals(setOf<ULong>(9u), background.ui.value.passwordsNeeded)
        api.needed = emptySet()
        api.problems = listOf("Couldn't check for new mail: the server is busy")
        background.accountsShown(window)
        assertTrue(background.ui.value.passwordsNeeded.isEmpty())
        assertEquals("a sign-in that says nothing of the password is told", api.problems, background.ui.value.syncProblems)
    }

    @Test
    fun anAnswerOlderThanTheNewsOfAPasswordDoesNotReplaceIt() {
        val hears = AccountsController(api, CoroutineScope(Dispatchers.Unconfined), EnglishTexts, { listOf(post) }, {}, {})
        api.meanwhile = { hears.signInNeeded(9u) }
        hears.accountsShown(listOf(post))
        assertEquals(setOf<ULong>(9u), hears.ui.value.passwordsNeeded)
    }

    @Test
    fun aServerThatDoesNotSayWhyIsQuotedAndTriedAgainOnTheOwnersWord() {
        val asked = mutableListOf<ULong>()
        val again = AccountsController(api, CoroutineScope(Dispatchers.Unconfined), EnglishTexts, { listOf(post) }, {}, {}, tryAgain = asked::add)
        api.needed = setOf(9u)
        api.said = mapOf<ULong, String>(9uL to "LOGIN failed.")
        again.accountsShown(listOf(post))
        assertEquals(setOf<ULong>(9u), again.ui.value.passwordsNeeded)
        assertEquals("LOGIN failed.", again.ui.value.passwordSaid[9u])
        assertNull("nothing opens by itself", again.ui.value.password)
        again.actions().mail.onTryAgain(post)
        assertEquals(listOf<ULong>(9u), asked)
    }

    @Test
    fun anAccountAddedJustBeforeCancelIsShownAsAdded() {
        toServers()
        actions.mail.onPassword("a secret")
        api.gate = CompletableDeferred()
        actions.mail.onNext()
        actions.mail.onStop()
        assertFalse(form.busy)
        controller.accountsShown(emptyList())
        assertFalse(form.busy)
        controller.accountsShown(listOf(post))
        assertEquals(AddAccountState.Done(9u), ui.add)
        assertEquals(listOf(Triple<ULong, KeepChoice, Boolean>(9u, KeepChoice(), true)), ready)
        controller.accountsShown(listOf(post))
        assertEquals("once", 1, ready.size)
    }

    @Test
    fun aPasswordIsInNothingThatIsWrittenOut() {
        toServers()
        actions.mail.onPassword("a secret")
        actions.mail.onAskPassword(post)
        actions.mail.onNewPassword("a secret")
        assertFalse(ui.toString().contains("a secret"))
        assertFalse(Typed("a secret").hashCode() == "a secret".hashCode())
    }

    @Test
    fun aPortIsANumberThatCanBeOne() {
        assertEquals(993u.toUShort(), portOf(" 993 "))
        listOf("", "0", "65536", "-1", "9a", "99999999999").forEach { assertNull(it, portOf(it)) }
    }
}
