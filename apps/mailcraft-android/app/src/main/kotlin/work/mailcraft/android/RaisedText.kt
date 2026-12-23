// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
package work.mailcraft.android

import androidx.compose.ui.text.style.BaselineShift
import uniffi.mailcraft_mobile.SpanView

/** How much of its size the phone's own font (Roboto) takes above the baseline. */
internal const val ASCENT = 0.928f

private const val HUNDREDTHS = 100f

/** Whether a span is text on the line, which a superscript beside it is raised from. */
internal fun onLine(span: SpanView): Boolean = span.rise.toInt() == 0 && span.text.isNotBlank()

/**
 * Superscript and subscript: a shift up, or below 0 down; null for text on its line. The core counts in
 * the size of the text on the line ([beside]). Compose shifts a text before it gives it a size of its own,
 * so it counts in the ascent of the paragraph's text ([base]), whatever size the raised text has.
 */
internal fun shiftOf(span: SpanView, beside: Int, base: Int): BaselineShift? =
    span.rise.toInt().takeIf { it != 0 }?.let { BaselineShift(it / HUNDREDTHS * beside / (base * ASCENT)) }
