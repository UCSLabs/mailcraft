// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType

/** A Google account, in words only (no provider's mark is shown): a new one, or one the owner has that signs in again as itself. */
@Composable
internal fun GoogleForm(texts: Texts, state: AddAccountState.Form, actions: AccountActions) {
    Text(texts.t("Google account"), style = MaterialTheme.typography.titleMedium)
    Text(
        texts.t("Gmail and Google Workspace. You sign in on Google's own page in your browser, so MailCraft never sees your password."),
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    if (state.again != null) {
        Text(state.again.email, style = MaterialTheme.typography.bodyLarge)
        Text(texts.t("Choose this address on Google's page. Your mail on this phone stays."), style = MaterialTheme.typography.bodyMedium)
    } else {
        OutlinedTextField(
            value = state.email,
            onValueChange = actions.onEmail,
            modifier = Modifier.fillMaxWidth(),
            label = { Text(texts.t("Email address (optional)")) },
            supportingText = { Text(texts.t("Only used to fill in Google's page for you.")) },
            singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email),
        )
        KeepOnPhone(texts, state.keep, actions)
    }
    state.notice?.let { NoticeCard(it.text(texts, SignInProvider.Google)) }
    Button(onClick = actions.onSignIn, modifier = Modifier.fillMaxWidth()) { Text(texts.t("Sign in with Google")) }
}

/**
 * What there is to say of Google's sign-ins: access that may stand there though nothing here uses it, the
 * accounts Google no longer lets in ([AccountsUi.googleNeeded]), and those whose address was changed there.
 */
@Composable
internal fun GoogleNotices(texts: Texts, ui: AccountsUi, accounts: List<AccountItem>, actions: AccountActions, onRestart: () -> Unit) {
    if (ui.googleAccessRemains) {
        NoticeCard(texts.t("Google may still give MailCraft access to your account. If you use MailCraft with it nowhere else, remove MailCraft in your Google Account under Third-party connections."))
        TextButton(onClick = actions.onDismissGoogleAccess) { Text(texts.t("OK")) }
    }
    val (renamed, over) = accounts.filter { it.id in ui.googleNeeded }.partition { it.id in ui.googleRenamed }
    if (renamed.isNotEmpty()) {
        NoticeCard(
            texts.t("Google now has another address for {address}, so nothing is sent or received. Remove the account and add it again.")
                .replace("{address}", renamed.joinToString { it.email }),
        )
    }
    if (over.isNotEmpty()) {
        NoticeCard(
            texts.t("Google no longer lets MailCraft in for {address}. Nothing is sent or received until you sign in again.")
                .replace("{address}", over.joinToString { it.email }),
        )
        over.forEach { account ->
            TextButton(onClick = { actions.onSignInAgain(account); onRestart() }) { Text(signInAgainTo(texts, account)) }
        }
    }
}

/** Sign in again, naming the account it is for. */
internal fun signInAgainTo(texts: Texts, account: AccountItem): String =
    texts.t("Sign in again to {address}").replace("{address}", account.email)
