package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.HexColor
import design.selfware.substrate.bridge.MascotExpressionState
import design.selfware.substrate.bridge.MascotScreenContext
import design.selfware.substrate.bridge.PersonaCopyContext
import design.selfware.substrate.bridge.PersonaCopyOutput
import design.selfware.substrate.bridge.PersonaId
import design.selfware.substrate.bridge.PersonaProfile
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwarePersonaFallback
import design.selfware.substrate.bridge.SelfwareSubstrateClient

/**
 * Pure-Kotlin persona copy, system pre-prompt, and voice acknowledgment resolver
 * backed by M1's Rust/JNI bridge (`SelfwareSubstrateClient` / `SelfwareCoreJni`) with safe
 * fallback when the native `.so` is absent in host JVM unit tests.
 */
object PhiPersonaVoiceBridge {

    private val multiDotAbbreviationRegex = Regex(
        "(^|[\\s(\\[\"'\u2014/])((?:[A-Za-z]\\.)+[A-Za-z])\\.(?=\\s+\\S)"
    )

    private val standardAbbreviationRegex = Regex(
        "(^|[\\s(\\[\"'\u2014/])(dr|mr|mrs|ms|mx|prof|st|sr|jr|vs|rev|gen|col|sgt|lt|capt|hon|pres|gov|etc|approx|est|fig|no|vol|dept|inc|ltd|co)\\.(?=\\s+\\S)",
        RegexOption.IGNORE_CASE
    )

    private val sentenceBreakRegex = Regex("(?:\\s*[.!?]+)+\\s+")

    /**
     * Resolves contextual persona copy through the stateless `handle = 0L` JNI/fallback path
     * (`sw_mobile_render_persona_copy_json(NULL, ...)` in Rust FFI), avoiding
     * [SelfwareSubstrateClient]'s `ReentrantLock` so synchronous Compose/Main-thread calls never
     * contend with `Dispatchers.IO` inference.
     *
     * [client] is retained only for API compatibility and is intentionally never locked here.
     */
    fun resolveCopy(
        context: PersonaCopyContext,
        activePersona: PersonaId,
        @Suppress("UNUSED_PARAMETER") client: SelfwareSubstrateClient? = null
    ): PersonaCopyOutput {
        val effectiveCtx = if (context.personaId == null) {
            context.copy(personaId = activePersona)
        } else {
            context
        }
        return SelfwareCoreJni.renderPersonaCopyOrFallback(
            handle = 0L,
            context = effectiveCtx,
            activePersona = activePersona
        )
    }

    fun resolveSystemPrePrompt(
        personaId: PersonaId,
        profiles: List<PersonaProfile> = SelfwarePersonaFallback.profiles
    ): String {
        val matched = profiles.firstOrNull { it.id == personaId }
        return matched?.systemPrePrompt?.takeIf { it.isNotBlank() }
            ?: SelfwarePersonaFallback.profile(personaId).systemPrePrompt
    }

    fun resolveToneHint(
        personaId: PersonaId,
        profiles: List<PersonaProfile> = SelfwarePersonaFallback.profiles
    ): String {
        val matched = profiles.firstOrNull { it.id == personaId }
        return matched?.builderSpeakToneHint?.takeIf { it.isNotBlank() }
            ?: SelfwarePersonaFallback.profile(personaId).builderSpeakToneHint
    }

    fun renderSpeculativeAcknowledgment(
        personaId: PersonaId,
        instruction: String,
        activeAppTitle: String? = null,
        @Suppress("UNUSED_PARAMETER") client: SelfwareSubstrateClient? = null
    ): String {
        val ctx = PersonaCopyContext(
            personaId = personaId,
            screen = MascotScreenContext.MICRO_APP,
            state = MascotExpressionState.THINKING,
            activeAppTitle = activeAppTitle,
            userTranscript = instruction
        )
        return resolveCopy(ctx, personaId).voiceAck
    }

    /**
     * Coalesces internal sentence boundaries and multi-punctuation runs (`. `, `? `, `! `, `... `,
     * `?! `, `!! `) into pause-friendly em-dash clauses while preserving standard abbreviations and
     * decimal/version dots (`Dr.`, `e.g.`, `v2.0`) so
     * `VoiceGuideManager.shapeReplyForMode(..., BackgroundProgress(24))` speaks the complete
     * acknowledgment without splitting abbreviations or dropping trailing confirmation text.
     */
    fun formatSpeakableAcknowledgment(ack: String): String {
        val normalized = ack.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ")
        if (normalized.isEmpty()) return ""
        val abbrevSafe = normalized
            .replace(multiDotAbbreviationRegex, "$1$2")
            .replace(standardAbbreviationRegex, "$1$2")

        val sb = StringBuilder(abbrevSafe.length + 16)
        var cursor = 0
        while (cursor < abbrevSafe.length) {
            val match = sentenceBreakRegex.find(abbrevSafe, cursor) ?: break
            val afterIdx = match.range.last + 1
            if (afterIdx >= abbrevSafe.length) break
            sb.append(abbrevSafe, cursor, match.range.first)
            val nextToken = abbrevSafe.substring(afterIdx).takeWhile { !it.isWhitespace() }
            if (nextToken == "\u2014" || nextToken == "-" || nextToken == "--") {
                sb.append(' ')
                cursor = afterIdx
            } else {
                val formattedNext = lowercaseContinuationIfNonAcronym(nextToken)
                sb.append(" \u2014 ")
                sb.append(formattedNext[0])
                cursor = afterIdx + 1
            }
        }
        if (cursor < abbrevSafe.length) {
            sb.append(abbrevSafe, cursor, abbrevSafe.length)
        }
        return sb.toString()
    }

    private fun lowercaseContinuationIfNonAcronym(token: String): String {
        if (token.isEmpty()) return token
        val first = token[0]
        if (!first.isUpperCase()) return token
        val headLetters = token.takeWhile { it.isLetter() }
        // Preserve "I" / "I'm" / "I've" and multi-letter uppercase acronyms like "BLE", "CSV", "JSON".
        if (headLetters == "I" || (headLetters.length >= 2 && headLetters.all { it.isUpperCase() })) {
            return token
        }
        return first.lowercaseChar() + token.substring(1)
    }

    fun resolveAccentColor(
        output: PersonaCopyOutput,
        isDark: Boolean,
        fallback: Color
    ): Color {
        val hex = if (isDark) output.accentDarkHex else output.accentLightHex
        return Color(HexColor.parseArgb(hex, fallback.toArgb().toLong()))
    }

    fun resolveProfileAccentColor(
        profile: PersonaProfile,
        isDark: Boolean,
        fallback: Color
    ): Color {
        val hex = if (isDark) profile.accentDarkHex else profile.accentLightHex
        return Color(HexColor.parseArgb(hex, fallback.toArgb().toLong()))
    }
}

/**
 * Reusable 1-tap 3-persona chip bar (`Phi · Elaine`, `Neon`, `Sable`) and bounded
 * under-mascot contextual micro-copy strip styled with Architectural Light + Dark tokens.
 */
@Composable
fun PhiPersonaCaption(
    selectedPersona: PersonaId,
    copyOutput: PersonaCopyOutput,
    onSelectPersona: (PersonaId) -> Unit,
    modifier: Modifier = Modifier,
    profiles: List<PersonaProfile> = SelfwarePersonaFallback.profiles,
    showPersonaPicker: Boolean = true,
    compact: Boolean = false,
    showToneTagline: Boolean = false,
    showCaptionCard: Boolean = true
) {
    val palette = LocalSelfwarePalette.current
    val isDark = palette.isDark
    val personaAccent = PhiPersonaVoiceBridge.resolveAccentColor(
        output = copyOutput,
        isDark = isDark,
        fallback = palette.accent
    )
    val activeProfile = profiles.firstOrNull { it.id == selectedPersona }
        ?: SelfwarePersonaFallback.profile(selectedPersona)

    Column(
        modifier = modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        if (showPersonaPicker) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("persona_picker_row"),
                horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
                verticalAlignment = Alignment.CenterVertically
            ) {
                profiles.forEach { profile ->
                    val isSelected = profile.id == selectedPersona
                    val chipAccent = PhiPersonaVoiceBridge.resolveProfileAccentColor(
                        profile = profile,
                        isDark = isDark,
                        fallback = palette.accent
                    )
                    val chipTextColor = if (isSelected) {
                        if (isDark) {
                            chipAccent
                        } else {
                            when (profile.id) {
                                PersonaId.ELAINE_FOX -> Color(0xFF1D4ED8)
                                PersonaId.NEON -> Color(0xFF047857)
                                PersonaId.SABLE -> palette.textSecondary
                            }
                        }
                    } else {
                        palette.textSecondary
                    }
                    val fillColor = if (isSelected) {
                        chipAccent.copy(alpha = if (isDark) 0.16f else 0.10f)
                    } else {
                        palette.panelAlt
                    }
                    val borderStroke = if (isSelected) {
                        BorderStroke(1.2.dp, chipAccent.copy(alpha = 0.65f))
                    } else {
                        BorderStroke(1.dp, palette.hairline)
                    }

                    val chipWeight = if (profile.displayName.length > 7) 1.42f else 0.88f
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterHorizontally),
                        modifier = Modifier
                            .weight(chipWeight)
                            .heightIn(min = 48.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .background(fillColor, RoundedCornerShape(12.dp))
                            .border(borderStroke, RoundedCornerShape(12.dp))
                            .clickable { onSelectPersona(profile.id) }
                            .padding(horizontal = 6.dp, vertical = 6.dp)
                            .testTag("persona_chip_${profile.id.wireValue}")
                            .semantics(mergeDescendants = true) {
                                selected = isSelected
                                role = Role.Tab
                                contentDescription = "${profile.displayName} persona: ${profile.tagline}"
                            }
                    ) {
                        Box(
                            modifier = Modifier
                                .size(6.dp)
                                .clip(CircleShape)
                                .background(if (isSelected) chipAccent else palette.textMuted.copy(alpha = 0.45f))
                        )
                        Text(
                            text = profile.displayName,
                            color = chipTextColor,
                            fontFamily = FontFamily.Monospace,
                            fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Medium,
                            fontSize = 10.sp,
                            maxLines = 2,
                            softWrap = true,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }
            }
        }

        if (showCaptionCard) {
            Surface(
                color = palette.panelAlt.copy(alpha = if (compact) 0.92f else 0.80f),
                shape = RoundedCornerShape(10.dp),
                border = BorderStroke(1.dp, personaAccent.copy(alpha = 0.35f)),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(
                            horizontal = if (compact) 10.dp else 12.dp,
                            vertical = if (compact) 6.dp else 8.dp
                        )
                ) {
                    Text(
                        text = if (compact) copyOutput.compactHint else copyOutput.caption,
                        color = if (compact) palette.textPrimary else palette.textSecondary,
                        style = MaterialTheme.typography.bodySmall,
                        fontSize = if (compact) 11.sp else 12.sp,
                        textAlign = TextAlign.Center,
                        maxLines = if (compact) 1 else 3,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.testTag("phi_persona_caption")
                    )
                    if (showToneTagline && !compact) {
                        Text(
                            text = activeProfile.tagline,
                            color = palette.textMuted,
                            fontFamily = FontFamily.Monospace,
                            fontSize = 10.sp,
                            textAlign = TextAlign.Center,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }
            }
        }
    }
}
