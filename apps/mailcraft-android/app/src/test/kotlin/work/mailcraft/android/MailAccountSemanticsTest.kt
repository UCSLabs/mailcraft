// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:OptIn(InternalComposeUiApi::class)
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.Composable
import androidx.compose.ui.InternalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import app.cash.paparazzi.DeviceConfig
import app.cash.paparazzi.Paparazzi
import com.android.ide.common.rendering.api.SessionParams
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

/** What a password manager, the keyboard and a screen reader are told of the password pages. */
class MailAccountSemanticsTest {
    @get:Rule
    val paparazzi = Paparazzi(
        deviceConfig = DeviceConfig.PIXEL_5,
        renderingMode = SessionParams.RenderingMode.NORMAL,
        snapshotHandler = noPictures(),
    )

    private val servers = ServerForm("mail.example.org", "993", startTls = false)
    private val setup = SetupForm("ada@example.org", servers, servers)

    /** Every node of [content], as it is once laid out. */
    private fun nodes(read: (List<SemanticsNode>) -> Unit, content: @Composable () -> Unit) = paparazzi.snapshot {
        MailCraftTheme {
            val view = LocalView.current
            Box(
                Modifier.onGloballyPositioned {
                    val root = (view as? RootForTest)?.semanticsOwner?.unmergedRootSemanticsNode
                    if (root != null) read(all(root))
                },
            ) { Column { content() } }
        }
    }

    private fun all(node: SemanticsNode): List<SemanticsNode> = listOf(node) + node.children.flatMap { all(it) }

    private fun said(nodes: List<SemanticsNode>): List<String> = nodes
        .filter { it.config.getOrNull(SemanticsProperties.LiveRegion) == LiveRegionMode.Polite }
        .flatMap { it.config.getOrNull(SemanticsProperties.Text).orEmpty().map { text -> text.text } }

    private fun passwordField(nodes: List<SemanticsNode>) =
        nodes.firstOrNull { it.config.getOrNull(SemanticsProperties.ContentType) == ContentType.Password }

    @Test
    fun thePasswordOfANewAccount() {
        var signedIn = 0
        var spoken = emptyList<String>()
        val actions = AccountActions(mail = MailActions(onNext = { signedIn++ }))
        val state = AddAccountState.Mail("ada@example.org", "Ada", setup, Typed("invented"), busy = true, notice = MailNotice("Refused.", MailNotice.Place.Password))
        nodes({ all ->
            spoken = said(all)
            if (signedIn == 0) passwordField(all)?.config?.getOrNull(SemanticsActions.OnImeAction)?.action?.invoke()
        }) { MailAccountForm(EnglishTexts, state, actions) }
        assertEquals("the keyboard's Done signs in", 1, signedIn)
        assertTrue("$spoken", "Refused." in spoken && "Signing in to your mail servers…" in spoken)
    }

    /** What is read of a slider while its nodes are there: its name, its value in words, its steps, whether it is off. */
    private data class SliderSaid(val name: String?, val value: String?, val steps: Int?, val off: Boolean)

    private fun sliders(nodes: List<SemanticsNode>) = nodes.filter { it.config.getOrNull(SemanticsActions.SetProgress) != null }

    private fun read(node: SemanticsNode) = SliderSaid(
        node.config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString(),
        node.config.getOrNull(SemanticsProperties.StateDescription),
        node.config.getOrNull(SemanticsProperties.ProgressBarRangeInfo)?.steps,
        node.config.getOrNull(SemanticsProperties.Disabled) != null,
    )

    @Test
    fun whatThePhoneKeepsIsTwoSlidersWithANameAndAValueInWords() {
        for (busy in listOf(false, true)) {
            var said = emptyList<SliderSaid>()
            var texts = emptyList<String>()
            var least = 0
            nodes({ all ->
                said = sliders(all).map(::read)
                least = sliders(all).minOfOrNull { it.size.height } ?: 0
                texts = all.flatMap { it.config.getOrNull(SemanticsProperties.Text).orEmpty().map { text -> text.text } }
            }) {
                KeepOnPhone(EnglishTexts, KeepChoice(KeepSpan.Months12, 2048L), AccountActions(), enabled = !busy)
            }
            val between = 2
            val expected = listOf(
                SliderSaid("Mail on this phone, Keep", "12 months", KeepSpan.entries.size - between, busy),
                SliderSaid("Mail on this phone, Space", "2 GB", KeepChoice.STORAGE_STEPS.size - between, busy),
            )
            assertEquals(expected, said)
            assertEquals("name and value are said once, by the slider", listOf("Mail on this phone"), texts)
            assertTrue("$least pixels high", least >= TOUCH_DP * DeviceConfig.PIXEL_5.density.dpiValue / DP_PER_INCH)
        }
    }

    @Test
    fun aSliderChoosesTheSameStepsAsBefore() {
        val spans = mutableListOf<KeepSpan>()
        val spaces = mutableListOf<Long>()
        var asked = false
        val actions = AccountActions(onKeepSpan = spans::add, onStorage = spaces::add)
        nodes({ all ->
            val (keep, space) = sliders(all).takeIf { it.size == 2 && !asked } ?: return@nodes
            asked = true
            fun set(node: SemanticsNode, to: Int) = node.config.getOrNull(SemanticsActions.SetProgress)?.action?.invoke(to.toFloat())
            KeepSpan.entries.forEach { set(keep, it.ordinal) }
            KeepChoice.STORAGE_STEPS.indices.forEach { set(space, it) }
        }) { KeepOnPhone(EnglishTexts, KeepChoice(), actions) }
        val start = KeepChoice()
        assertEquals(KeepSpan.entries - start.span, spans)
        assertEquals(KeepChoice.STORAGE_STEPS - start.storageMb, spaces)
    }

    @Test
    fun theServerThatFailedSaysSoAtItsFields() {
        val wrong = "No answer on port 587"
        val state = AddAccountState.Mail(
            "ada@example.org", "Ada", setup, Typed("invented"), showServers = true, notice = MailNotice(wrong, MailNotice.Place.Outgoing),
        )
        var fields = emptyList<Pair<String, String?>>()
        var spoken = emptyList<String>()
        nodes({ all ->
            spoken = said(all)
            fields = all.filter { it.config.getOrNull(SemanticsActions.SetText) != null }.map { field ->
                field.config.getOrNull(SemanticsProperties.EditableText)?.text.orEmpty() to field.config.getOrNull(SemanticsProperties.Error)
            }
        }) { MailAccountForm(EnglishTexts, state, AccountActions()) }
        assertEquals("said once, by itself", listOf(wrong), spoken)
        // (The password, the user name, then each server and its port.)
        assertEquals(listOf(null, null, null, null, wrong, wrong), fields.map { it.second })
    }

    @Test
    fun thePasswordTypedAgain() {
        var signedIn = 0
        var spoken = emptyList<String>()
        val account = AccountItem(9u, "Ada", "ada@example.org", emptyList(), microsoft = false, passwordSignIn = true)
        nodes({ all ->
            spoken = said(all)
            if (signedIn == 0) passwordField(all)?.config?.getOrNull(SemanticsActions.OnImeAction)?.action?.invoke()
        }) { PasswordCard(EnglishTexts, PasswordForm(account, notice = "Refused."), MailActions(onPasswordNext = { signedIn++ })) }
        assertEquals(1, signedIn)
        assertEquals(listOf("Refused."), spoken)
    }
}

private const val TOUCH_DP = 48
private const val DP_PER_INCH = 160
