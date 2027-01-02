// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import uniffi.mailcraft_mobile.Core
import uniffi.mailcraft_mobile.CoreException
import uniffi.mailcraft_mobile.MailAccountOutcome
import uniffi.mailcraft_mobile.MailLookup
import uniffi.mailcraft_mobile.MailServer
import uniffi.mailcraft_mobile.MailServerRole
import uniffi.mailcraft_mobile.MailSetup
import uniffi.mailcraft_mobile.ServerSecurity
import uniffi.mailcraft_mobile.ServerTrouble

/**
 * A password while it is typed. It lives in the memory of a screen's state only: it says nothing of
 * itself, so that no log or error can hold it, and it is never put in a saved instance state.
 */
internal class Typed(val text: String = "") {
    override fun equals(other: Any?): Boolean = other is Typed && other.text == text

    override fun hashCode(): Int = 0

    override fun toString(): String = "Typed"
}

/** A mail server as the form has it; the port is as typed. */
internal data class ServerForm(val host: String, val port: String, val startTls: Boolean, val outside: Boolean = false)

/** The servers of an address, as the core found them and as the owner changed them. */
internal data class SetupForm(
    val username: String,
    val incoming: ServerForm,
    val outgoing: ServerForm,
    /** The provider's name when it is one the core knows, else empty. */
    val service: String = "",
    /** False for a guess at the usual names. */
    val found: Boolean = true,
    /** What the owner should know before typing the password; may be empty. */
    val note: String = "",
)

/** What looking for an address's servers came to. */
internal sealed interface LookupResult {
    class Servers(val setup: SetupForm) : LookupResult

    /** The address's mail is Microsoft's: it signs in on Microsoft's page. */
    data object Microsoft : LookupResult

    class Refused(val reason: String) : LookupResult
}

/** What adding an account with a password, or typing its password again, came to. */
internal sealed interface MailResult {
    class Ready(val account: ULong) : MailResult

    /** The [outgoing] server, or else the incoming one, asked at [port], said no or nothing. */
    class ServerFailed(val outgoing: Boolean, val port: Int, val trouble: Trouble, val reason: String) : MailResult

    /** Something that is about neither server, or that nothing is known of. */
    class Failed(val reason: String) : MailResult
}

/** What kind of trouble a mail server gave. */
internal enum class Trouble {
    NoAnswer,
    NameNotFound,
    ConnectionRefused,
    NotSecure,

    /** The user name or the password is wrong, says the server. */
    SignInRefused,

    /** The sign-in was turned away; the server didn't say that the password is wrong, which it may be. */
    SignInUnclear,
    Other,
    ;

    /** It is about who signs in, not about where the server is. */
    val ofSignIn: Boolean get() = this == SignInRefused || this == SignInUnclear

    companion object {
        fun of(trouble: ServerTrouble): Trouble = when (trouble) {
            ServerTrouble.NO_ANSWER -> NoAnswer
            ServerTrouble.NAME_NOT_FOUND -> NameNotFound
            ServerTrouble.CONNECTION_REFUSED -> ConnectionRefused
            ServerTrouble.NOT_SECURE -> NotSecure
            ServerTrouble.SIGN_IN_REFUSED -> SignInRefused
            ServerTrouble.SIGN_IN_UNCLEAR -> SignInUnclear
            ServerTrouble.OTHER -> Other
        }
    }
}

/** What is wrong with the form of a new account, and where on it that is shown. */
internal data class MailNotice(val text: String, val at: Place = Place.Page) {
    enum class Place {
        Page,
        Password,
        Incoming,
        Outgoing,
    }

    /** It is about the fields of one of the servers, which have to be there to be seen. */
    val atServer: Boolean get() = at == Place.Incoming || at == Place.Outgoing
}

/**
 * The accounts that wait for the owner to sign in or type their password ([needed]), what the mail
 * server of one of them said when it may not be the password ([said]), and the last rounds' problems,
 * all of them and by account ([problemsOf]).
 */
internal data class SyncState(
    val needed: Set<ULong>,
    val problems: List<String>,
    val said: Map<ULong, String> = emptyMap(),
    val problemsOf: Map<ULong, List<String>> = emptyMap(),
)

/** The password of an account typed again. */
internal data class PasswordForm(
    val account: AccountItem,
    val password: Typed = Typed(),
    val checking: Boolean = false,
    val notice: String? = null,
)

private const val LAST_PORT = 65535

/** A port as typed, or null when it isn't one. */
internal fun portOf(text: String): UShort? = text.trim().toIntOrNull()?.takeIf { it in 1..LAST_PORT }?.toUShort()

/** The servers for the core, or null while a port isn't one. */
internal fun SetupForm.toCore(email: String): MailSetup? {
    fun server(form: ServerForm): MailServer? = portOf(form.port)?.let {
        MailServer(form.host, it, if (form.startTls) ServerSecurity.START_TLS else ServerSecurity.TLS, form.outside)
    }
    val incoming = server(incoming) ?: return null
    val outgoing = server(outgoing) ?: return null
    return MailSetup(email, username, incoming, outgoing, service, found, note)
}

internal fun MailSetup.toForm() =
    SetupForm(username, incoming.toForm(), outgoing.toForm(), service, found = found, note = note)

internal fun MailServer.toForm() = ServerForm(host, port.toString(), security == ServerSecurity.START_TLS, outside)

/** The accounts with a password, asked of the core: the part of [CoreAccounts] that is theirs. */
internal class CoreMailAccounts(private val core: Core) {
    suspend fun find(email: String): LookupResult = try {
        when (val found = core.findMailServers(email)) {
            is MailLookup.Servers -> LookupResult.Servers(found.setup.toForm())
            is MailLookup.Microsoft -> LookupResult.Microsoft
            is MailLookup.Refused -> LookupResult.Refused(found.reason)
        }
    } catch (_: CoreException) {
        LookupResult.Refused("")
    }

    suspend fun add(form: AddAccountState.Mail): MailResult {
        val setup = form.setup?.toCore(form.email) ?: return MailResult.Failed("")
        return asked { core.addMailAccount(setup, form.name, form.password.text, form.keep.toCore()) }
    }

    suspend fun enterPassword(account: ULong, password: Typed): MailResult =
        asked { core.enterPassword(account, password.text) }

    suspend fun syncState(): SyncState? = try {
        core.syncStatus().let { status ->
            val said = status.accounts.filter { it.passwordSaid.isNotEmpty() }.associate { it.account to it.passwordSaid }
            SyncState(status.needsSignIn.toSet(), status.messages, said, status.accounts.associate { it.account to it.messages })
        }
    } catch (_: CoreException) {
        null
    }

    private suspend fun asked(ask: suspend () -> MailAccountOutcome): MailResult = try {
        when (val outcome = ask()) {
            is MailAccountOutcome.Ready -> MailResult.Ready(outcome.account)
            is MailAccountOutcome.ServerFailed -> MailResult.ServerFailed(
                outcome.server == MailServerRole.OUTGOING,
                outcome.port.toInt(),
                Trouble.of(outcome.trouble),
                outcome.reason,
            )
            is MailAccountOutcome.Failed -> MailResult.Failed(outcome.reason)
        }
    } catch (_: CoreException) {
        MailResult.Failed("")
    }
}

/** Why a new account with a password wasn't added, beside the part of the form it is about; null when it was. */
internal fun mailNotice(texts: Texts, result: MailResult): MailNotice? = when (result) {
    is MailResult.Ready -> null
    is MailResult.Failed -> MailNotice(generalText(texts, result))
    is MailResult.ServerFailed -> when {
        // (The incoming server is the one a person thinks of as signing in to; the other is named.)
        result.trouble.ofSignIn -> MailNotice(serverText(texts, result, named = result.outgoing), MailNotice.Place.Password)
        result.outgoing -> MailNotice(serverText(texts, result), MailNotice.Place.Outgoing)
        else -> MailNotice(serverText(texts, result), MailNotice.Place.Incoming)
    }
}

/** Why the password of an account, typed again, wasn't taken: with no server's fields to show it at, the server is named. */
internal fun passwordNotice(texts: Texts, result: MailResult): String? = when (result) {
    is MailResult.Ready -> null
    is MailResult.Failed -> generalText(texts, result)
    is MailResult.ServerFailed -> serverText(texts, result, named = result.outgoing || !result.trouble.ofSignIn)
}

internal fun incomingName(texts: Texts): String = texts.t("Incoming (IMAP)")

internal fun outgoingName(texts: Texts): String = texts.t("Outgoing (SMTP)")

/** (The reason stands alone: it is about neither server, such as that the account is on the phone already.) */
private fun generalText(texts: Texts, result: MailResult.Failed): String =
    result.reason.ifBlank { texts.t("Couldn't sign in") + "\n" + texts.t("The reason isn't known") }

/** What a server did in a few words, and under them its reason where the words don't say it all. */
private fun serverText(texts: Texts, result: MailResult.ServerFailed, named: Boolean = false): String {
    val port = result.port.toString()
    val words = when (result.trouble) {
        Trouble.NoAnswer -> texts.t("No answer on port {port}").replace("{port}", port)
        Trouble.NameNotFound -> texts.t("Couldn't look up the server's name")
        Trouble.ConnectionRefused -> texts.t("Connection refused on port {port}").replace("{port}", port)
        Trouble.NotSecure -> texts.t("Secure connection failed")
        Trouble.SignInRefused -> texts.t("User name or password not accepted")
        Trouble.SignInUnclear, Trouble.Other -> texts.t("Couldn't sign in")
    }
    val whole = when (result.trouble) {
        Trouble.NoAnswer, Trouble.NameNotFound, Trouble.ConnectionRefused -> true
        Trouble.NotSecure, Trouble.SignInRefused, Trouble.SignInUnclear, Trouble.Other -> false
    }
    val name = if (result.outgoing) outgoingName(texts) else incomingName(texts)
    val line = if (named) texts.t("{server}: {problem}").replace("{server}", name).replace("{problem}", words) else words
    return if (whole || result.reason.isBlank()) line else line + "\n" + result.reason
}
