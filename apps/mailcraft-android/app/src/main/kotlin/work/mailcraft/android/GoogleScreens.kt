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

/** An account that was removed while Google kept its sign-in, and one ([over]) whose sign-in Google no longer takes. */
@Composable
internal fun GoogleNotices(texts: Texts, accessRemains: Boolean, over: AccountItem?, actions: AccountActions, onRestart: () -> Unit) {
    if (accessRemains) {
        NoticeCard(texts.t("The account is removed, but its sign-in could not be revoked at Google. In your Google Account, remove MailCraft under Third-party connections."))
        TextButton(onClick = actions.onDismissGoogleAccess) { Text(texts.t("OK")) }
    }
    if (over != null) {
        NoticeCard(
            texts.t("Google no longer lets MailCraft in for {address}. Nothing is sent or received until you sign in again.")
                .replace("{address}", over.email),
        )
        TextButton(onClick = { actions.onSignInAgain(over); onRestart() }) { Text(texts.t("Sign in again")) }
    }
}
