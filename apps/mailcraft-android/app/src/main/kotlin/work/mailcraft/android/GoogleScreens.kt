// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:OptIn(ExperimentalLayoutApi::class)
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType

/** Whose account it is. Words only: no provider's mark is shown. */
@Composable
internal fun ProviderChoice(texts: Texts, chosen: SignInProvider, onChoose: (SignInProvider) -> Unit) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(ChipGap)) {
        FilterChip(selected = chosen == SignInProvider.Microsoft, onClick = { onChoose(SignInProvider.Microsoft) }, label = { Text(texts.t("Microsoft")) })
        FilterChip(selected = chosen == SignInProvider.Google, onClick = { onChoose(SignInProvider.Google) }, label = { Text(texts.t("Google")) })
    }
}

/** A Google account: a new one, or one the owner has that signs in again as itself. */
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
