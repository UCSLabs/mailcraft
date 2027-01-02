// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
package work.mailcraft.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

private val TouchTarget = 48.dp
private val SliderGap = 12.dp

/** The shortest slider that a finger can set to each of its steps; with less room it gets a line of its own. */
private val LeastSlider = 128.dp

/** A slider over [steps], its values in words. [said] is its name for a screen reader, which passes the heading by. */
private class StepChoice(
    val name: String,
    val said: String,
    val steps: List<String>,
    val chosen: Int,
    val onChoose: (Int) -> Unit,
)

/** What the phone keeps of the new account's mail: the defaults chosen, so the owner can just go on. */
@Composable
internal fun KeepOnPhone(texts: Texts, keep: KeepChoice, actions: AccountActions, enabled: Boolean = true) {
    val heading = texts.t("Mail on this phone")
    Text(heading, style = MaterialTheme.typography.titleSmall)
    val choices = listOf(
        StepChoice(
            texts.t("Keep"),
            "$heading, ${texts.t("Keep")}",
            KeepSpan.entries.map { it.label(texts) },
            keep.span.ordinal,
        ) { step ->
            KeepSpan.entries.getOrNull(step)?.let(actions.onKeepSpan)
        },
        StepChoice(
            texts.t("Space"),
            "$heading, ${texts.t("Space")}",
            KeepChoice.STORAGE_STEPS.map { KeepChoice.storageLabel(texts, it) },
            KeepChoice.STORAGE_STEPS.indexOfLast { it <= keep.storageMb }.coerceAtLeast(0),
        ) { step ->
            KeepChoice.STORAGE_STEPS.getOrNull(step)?.let(actions.onStorage)
        },
    )
    // (The columns are as wide as their longest text, so that the sliders line up and hold still.)
    val names = widest(choices.map { it.name })
    val values = widest(choices.flatMap { it.steps })
    BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
        val oneLine = maxWidth - names - values - SliderGap * 2 >= LeastSlider
        Column {
            choices.forEach { choice ->
                if (oneLine) {
                    Row(
                        modifier = Modifier.fillMaxWidth().heightIn(min = TouchTarget),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(SliderGap),
                    ) {
                        StepText(choice.name, Modifier.width(names))
                        StepSlider(choice, enabled, Modifier.weight(1f))
                        StepText(choice.steps.getOrElse(choice.chosen) { "" }, Modifier.width(values), value = true)
                    }
                } else {
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                        StepText(choice.name)
                        StepText(choice.steps.getOrElse(choice.chosen) { "" }, value = true)
                    }
                    StepSlider(choice, enabled, Modifier.fillMaxWidth())
                }
            }
        }
    }
}

/** The name or the value beside a slider. (The slider says both itself, so a screen reader passes these by.) */
@Composable
private fun StepText(text: String, modifier: Modifier = Modifier, value: Boolean = false) {
    Text(
        text,
        modifier = modifier.clearAndSetSemantics {},
        style = MaterialTheme.typography.bodyLarge,
        fontWeight = if (value) FontWeight.SemiBold else null,
        textAlign = if (value) TextAlign.End else null,
    )
}

@Composable
private fun StepSlider(choice: StepChoice, enabled: Boolean, modifier: Modifier) {
    val last = choice.steps.lastIndex
    Slider(
        value = choice.chosen.toFloat(),
        onValueChange = { at ->
            val step = at.roundToInt()
            if (step != choice.chosen) choice.onChoose(step)
        },
        // (Merged here, so that what a screen reader is given is the whole height, not the shorter thumb's.)
        modifier = modifier.heightIn(min = TouchTarget).semantics(mergeDescendants = true) {
            contentDescription = choice.said
            stateDescription = choice.steps.getOrElse(choice.chosen) { "" }
        },
        enabled = enabled,
        valueRange = 0f..last.toFloat(),
        steps = (last - 1).coerceAtLeast(0),
    )
}

/** The width of the longest of [texts] as [StepText] writes them. */
@Composable
private fun widest(texts: List<String>): Dp {
    val measurer = rememberTextMeasurer()
    val style = MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.SemiBold)
    val pixels = texts.maxOfOrNull { measurer.measure(it, style, maxLines = 1).size.width } ?: 0
    // (One more, for what rounding takes.)
    return with(LocalDensity.current) { (pixels + 1).toDp() }
}
