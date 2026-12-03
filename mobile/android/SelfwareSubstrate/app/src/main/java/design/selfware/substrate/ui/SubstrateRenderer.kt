package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.GraphicEq
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.MicroAppBundle
import design.selfware.substrate.bridge.UiChartPoint
import design.selfware.substrate.bridge.UiNode
import design.selfware.substrate.bridge.UiNodeKind
import kotlinx.coroutines.delay
import kotlin.math.max

private const val MAX_RENDER_DEPTH = 24

/**
 * Native Material 3 Jetpack Compose renderer for versioned declarative `MicroAppBundle` trees.
 * Renders all 15 `UiNodeKind` primitives natively (zero WebView / zero dynamic code execution)
 * and provides an atomic one-tap Undo / Rollback Version action.
 */
@Composable
fun SubstrateRenderer(
    bundle: MicroAppBundle,
    appState: Map<String, String>,
    onStateChanged: (String, String) -> Unit,
    onAction: (String, Map<String, String>) -> Unit,
    onVoicePrompt: (String) -> Unit,
    onRollback: (String) -> Unit,
    modifier: Modifier = Modifier
) {
    Column(
        modifier = modifier
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // Header banner with version badge & atomic rollback control
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(10.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text(
                        text = bundle.name,
                        style = MaterialTheme.typography.titleMedium,
                        color = SelfwareColors.TextPrimary,
                        fontWeight = FontWeight.SemiBold
                    )
                    HonestStatusBadge("v${bundle.version}", HonestStatusLevel.INFO)
                }
                if (bundle.summary.isNotEmpty()) {
                    Text(
                        text = bundle.summary,
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary
                    )
                }
                if (bundle.canRollback) {
                    val prevVersion = bundle.previousVersions.lastOrNull() ?: max(1, bundle.version - 1)
                    OutlinedButton(
                        onClick = { onRollback(bundle.appId) },
                        border = BorderStroke(1.dp, SelfwareColors.PhiAmber),
                        modifier = Modifier.semantics {
                            contentDescription = "Undo or rollback ${bundle.name} to version $prevVersion"
                        }
                    ) {
                        Icon(
                            imageVector = Icons.AutoMirrored.Filled.Undo,
                            contentDescription = null,
                            tint = SelfwareColors.PhiAmber
                        )
                        Spacer(Modifier.width(6.dp))
                        Text(
                            text = "Undo / Rollback to v$prevVersion",
                            color = SelfwareColors.PhiAmber,
                            fontFamily = FontFamily.Monospace,
                            fontSize = 12.sp
                        )
                    }
                }
            }
        }

        UiNodeRenderer(
            node = bundle.ui,
            depth = 0,
            appState = appState,
            onStateChanged = onStateChanged,
            onAction = onAction,
            onVoicePrompt = onVoicePrompt
        )
    }
}

@Composable
fun UiNodeRenderer(
    node: UiNode,
    depth: Int,
    appState: Map<String, String>,
    onStateChanged: (String, String) -> Unit,
    onAction: (String, Map<String, String>) -> Unit,
    onVoicePrompt: (String) -> Unit
) {
    if (depth > MAX_RENDER_DEPTH) {
        HonestStatusBadge("MAX TREE DEPTH EXCEEDED", HonestStatusLevel.BLOCKED)
        return
    }

    when (node.kind) {
        UiNodeKind.VStack -> {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy((node.spacing ?: 12f).dp)
            ) {
                node.children.forEach { child ->
                    UiNodeRenderer(child, depth + 1, appState, onStateChanged, onAction, onVoicePrompt)
                }
            }
        }

        UiNodeKind.HStack -> {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy((node.spacing ?: 10f).dp),
                verticalAlignment = Alignment.Top
            ) {
                node.children.forEach { child ->
                    Column(modifier = Modifier.weight(1f)) {
                        UiNodeRenderer(child, depth + 1, appState, onStateChanged, onAction, onVoicePrompt)
                    }
                }
            }
        }

        UiNodeKind.Card -> {
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    modifier = Modifier.padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    node.title?.takeIf { it.isNotEmpty() }?.let {
                        Text(
                            text = it,
                            style = MaterialTheme.typography.titleSmall,
                            color = SelfwareColors.TextPrimary,
                            fontWeight = FontWeight.SemiBold
                        )
                    }
                    node.text?.takeIf { it.isNotEmpty() }?.let {
                        Text(
                            text = it,
                            style = MaterialTheme.typography.bodyMedium,
                            color = SelfwareColors.TextSecondary
                        )
                    }
                    node.children.forEach { child ->
                        UiNodeRenderer(child, depth + 1, appState, onStateChanged, onAction, onVoicePrompt)
                    }
                }
            }
        }

        UiNodeKind.Text -> {
            Text(
                text = node.text ?: node.title.orEmpty(),
                style = MaterialTheme.typography.bodyMedium,
                color = SelfwareColors.TextPrimary,
                modifier = Modifier.fillMaxWidth()
            )
        }

        UiNodeKind.Markdown -> {
            val annotated = remember(node.text) { parseInlineMarkdown(node.text.orEmpty()) }
            Text(
                text = annotated,
                style = MaterialTheme.typography.bodyMedium,
                color = SelfwareColors.TextPrimary,
                modifier = Modifier.fillMaxWidth()
            )
        }

        UiNodeKind.Metric -> {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                    .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(10.dp))
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                node.title?.let {
                    Text(
                        text = it.uppercase(),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted
                    )
                }
                Row(verticalAlignment = Alignment.Bottom) {
                    Text(
                        text = node.value ?: "—",
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.Bold,
                        fontSize = 22.sp,
                        color = SelfwareColors.TextPrimary
                    )
                    node.unit?.takeIf { it.isNotEmpty() }?.let { u ->
                        Spacer(Modifier.width(6.dp))
                        Text(
                            text = u,
                            fontFamily = FontFamily.Monospace,
                            fontSize = 12.sp,
                            color = SelfwareColors.TextSecondary
                        )
                    }
                }
                node.delta?.takeIf { it.isNotEmpty() }?.let { d ->
                    Text(
                        text = d,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        color = if (d.startsWith("-")) SelfwareColors.StatusBlocked else SelfwareColors.StatusVerified
                    )
                }
            }
        }

        UiNodeKind.LineChart -> {
            SubstrateLineChart(
                title = node.title,
                unit = node.unit,
                points = node.points
            )
        }

        UiNodeKind.List -> {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                node.title?.takeIf { it.isNotEmpty() }?.let {
                    Text(
                        text = it,
                        style = MaterialTheme.typography.titleSmall,
                        color = SelfwareColors.TextPrimary,
                        fontWeight = FontWeight.SemiBold
                    )
                }
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.Panel, RoundedCornerShape(10.dp))
                        .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(10.dp))
                ) {
                    node.items.forEachIndexed { idx, item ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 12.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(item.title, color = SelfwareColors.TextPrimary, style = MaterialTheme.typography.bodyMedium)
                                item.subtitle?.takeIf { it.isNotEmpty() }?.let {
                                    Text(it, color = SelfwareColors.TextSecondary, style = MaterialTheme.typography.bodySmall)
                                }
                            }
                            item.badge?.takeIf { it.isNotEmpty() }?.let { badge ->
                                Spacer(Modifier.width(8.dp))
                                HonestStatusBadge(badge, HonestStatusLevel.INFO)
                            }
                        }
                        if (idx < node.items.lastIndex) {
                            HorizontalDivider(color = SelfwareColors.Hairline)
                        }
                    }
                }
            }
        }

        UiNodeKind.Table -> {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                node.title?.takeIf { it.isNotEmpty() }?.let {
                    Text(
                        text = it,
                        style = MaterialTheme.typography.titleSmall,
                        color = SelfwareColors.TextPrimary,
                        fontWeight = FontWeight.SemiBold
                    )
                }
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.Panel, RoundedCornerShape(10.dp))
                        .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(10.dp))
                        .horizontalScroll(rememberScrollState())
                        .padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    if (node.columns.isNotEmpty()) {
                        Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
                            node.columns.forEach { col ->
                                Text(
                                    text = col.uppercase(),
                                    fontFamily = FontFamily.Monospace,
                                    fontWeight = FontWeight.SemiBold,
                                    fontSize = 11.sp,
                                    color = SelfwareColors.TextSecondary,
                                    modifier = Modifier.width(108.dp)
                                )
                            }
                        }
                        HorizontalDivider(color = SelfwareColors.Hairline)
                    }
                    node.rows.forEach { row ->
                        Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
                            row.forEach { cell ->
                                Text(
                                    text = cell,
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 13.sp,
                                    color = SelfwareColors.TextPrimary,
                                    modifier = Modifier.width(108.dp)
                                )
                            }
                        }
                    }
                }
            }
        }

        UiNodeKind.Form -> {
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    modifier = Modifier.padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp)
                ) {
                    node.title?.takeIf { it.isNotEmpty() }?.let {
                        Text(it, style = MaterialTheme.typography.titleSmall, color = SelfwareColors.TextPrimary)
                    }
                    node.children.forEach { child ->
                        UiNodeRenderer(child, depth + 1, appState, onStateChanged, onAction, onVoicePrompt)
                    }
                    node.action?.takeIf { it.isNotEmpty() }?.let { action ->
                        Button(
                            onClick = { onAction(action, appState) },
                            colors = ButtonDefaults.buttonColors(containerColor = SelfwareColors.PhiAmber),
                            modifier = Modifier.fillMaxWidth()
                        ) {
                            Text(node.text ?: "Submit", fontWeight = FontWeight.SemiBold)
                        }
                    }
                }
            }
        }

        UiNodeKind.TextInput -> {
            val key = node.stateKey ?: node.id
            val currentValue = appState[key] ?: node.value.orEmpty()
            OutlinedTextField(
                value = currentValue,
                onValueChange = { onStateChanged(key, it) },
                label = { Text(node.title ?: node.placeholder ?: "Input") },
                placeholder = node.placeholder?.let { { Text(it) } },
                modifier = Modifier.fillMaxWidth(),
                singleLine = true
            )
        }

        UiNodeKind.Toggle -> {
            val key = node.stateKey ?: node.id
            val raw = (appState[key] ?: node.value ?: "false").lowercase()
            val checked = raw == "true" || raw == "1" || raw == "yes"
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween
            ) {
                Text(
                    text = node.title ?: node.text ?: "Toggle",
                    color = SelfwareColors.TextPrimary,
                    style = MaterialTheme.typography.bodyMedium
                )
                Switch(
                    checked = checked,
                    onCheckedChange = { next ->
                        onStateChanged(key, if (next) "true" else "false")
                        node.action?.let { act ->
                            onAction(act, appState + (key to if (next) "true" else "false"))
                        }
                    },
                    colors = SwitchDefaults.colors(checkedThumbColor = SelfwareColors.PhiAmber)
                )
            }
        }

        UiNodeKind.Button -> {
            Button(
                onClick = { onAction(node.action ?: node.id, appState) },
                colors = ButtonDefaults.buttonColors(containerColor = SelfwareColors.PhiAmber),
                modifier = Modifier.fillMaxWidth()
            ) {
                Text(node.title ?: node.text ?: "Run Action", fontWeight = FontWeight.SemiBold)
            }
        }

        UiNodeKind.Timer -> {
            SubstrateTimerWidget(
                title = node.title ?: "Timer",
                initialSeconds = max(1, node.durationSeconds ?: 60)
            )
        }

        UiNodeKind.VoicePromptButton -> {
            val prompt = node.prompt ?: node.text ?: node.title ?: "Edit this micro-app"
            OutlinedButton(
                onClick = { onVoicePrompt(prompt) },
                border = BorderStroke(1.dp, SelfwareColors.PhiAmber),
                shape = RoundedCornerShape(10.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .background(SelfwareColors.PhiAmber.copy(alpha = 0.14f), RoundedCornerShape(10.dp))
                    .semantics { contentDescription = "On-device voice prompt: $prompt" }
            ) {
                Icon(Icons.Default.GraphicEq, contentDescription = null, tint = SelfwareColors.PhiAmber)
                Spacer(Modifier.width(10.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = node.title ?: "Speak to Modify",
                        color = SelfwareColors.TextPrimary,
                        fontWeight = FontWeight.SemiBold
                    )
                    Text(
                        text = prompt,
                        color = SelfwareColors.TextSecondary,
                        style = MaterialTheme.typography.bodySmall
                    )
                }
            }
        }
    }
}

@Composable
private fun SubstrateLineChart(
    title: String?,
    unit: String?,
    points: List<UiChartPoint>
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(12.dp),
        modifier = Modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = title ?: "Line Chart",
                    style = MaterialTheme.typography.titleSmall,
                    color = SelfwareColors.TextPrimary,
                    fontWeight = FontWeight.SemiBold
                )
                points.lastOrNull()?.let { last ->
                    Text(
                        text = String.format("%.1f %s", last.value, unit.orEmpty()).trim(),
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.SemiBold,
                        fontSize = 12.sp,
                        color = SelfwareColors.PhiAmber
                    )
                }
            }

            if (points.size < 2) {
                Text(
                    text = "Need at least 2 points to plot series.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextMuted
                )
            } else {
                val minVal = points.minOf { it.value }
                val maxVal = points.maxOf { it.value }
                val span = max(maxVal - minVal, 1e-6)

                Canvas(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(150.dp)
                ) {
                    val inset = 12.dp.toPx()
                    val plotHeight = size.height - inset * 2
                    val dash = PathEffect.dashPathEffect(floatArrayOf(8f, 8f), 0f)

                    for (step in 0..3) {
                        val y = inset + plotHeight * step / 3f
                        drawLine(
                            color = SelfwareColors.Hairline,
                            start = Offset(0f, y),
                            end = Offset(size.width, y),
                            strokeWidth = 1.dp.toPx(),
                            pathEffect = dash
                        )
                    }

                    val linePath = Path()
                    val coords = points.mapIndexed { idx, pt ->
                        val x = size.width * idx / max(points.lastIndex, 1).toFloat()
                        val norm = ((pt.value - minVal) / span).toFloat()
                        val y = (size.height - inset) - norm * plotHeight
                        Offset(x, y)
                    }

                    coords.forEachIndexed { idx, offset ->
                        if (idx == 0) linePath.moveTo(offset.x, offset.y) else linePath.lineTo(offset.x, offset.y)
                    }

                    drawPath(
                        path = linePath,
                        color = SelfwareColors.PhiAmber,
                        style = Stroke(width = 2.5.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
                    )

                    coords.forEach { offset ->
                        drawCircle(color = SelfwareColors.PhiGold, radius = 3.5.dp.toPx(), center = offset)
                    }
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text(points.first().label, fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = SelfwareColors.TextMuted)
                    Text(
                        text = String.format("Min %.1f · Max %.1f", minVal, maxVal),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted
                    )
                    Text(points.last().label, fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = SelfwareColors.TextMuted)
                }
            }
        }
    }
}

@Composable
private fun SubstrateTimerWidget(
    title: String,
    initialSeconds: Int
) {
    var remaining by remember(initialSeconds) { mutableIntStateOf(initialSeconds) }
    var running by remember { mutableStateOf(false) }

    LaunchedEffect(running, remaining) {
        if (running && remaining > 0) {
            delay(1000L)
            remaining -= 1
            if (remaining == 0) running = false
        }
    }

    val formatted = String.format("%02d:%02d", remaining / 60, remaining % 60)

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(SelfwareColors.Panel, RoundedCornerShape(10.dp))
            .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(10.dp))
            .padding(12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween
    ) {
        Column {
            Text(title, fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = SelfwareColors.TextSecondary)
            Text(
                text = formatted,
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.Bold,
                fontSize = 26.sp,
                color = if (remaining == 0) SelfwareColors.StatusVerified else SelfwareColors.TextPrimary
            )
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(
                onClick = {
                    if (remaining == 0) remaining = initialSeconds
                    running = !running
                },
                colors = ButtonDefaults.buttonColors(containerColor = SelfwareColors.PhiAmber)
            ) {
                Text(if (running) "Pause" else "Start")
            }
            OutlinedButton(
                onClick = {
                    running = false
                    remaining = initialSeconds
                }
            ) {
                Text("Reset")
            }
        }
    }
}

/** Lightweight inline markdown formatter supporting **bold**, *italic*, and `code` spans safely. */
private fun parseInlineMarkdown(source: String) = buildAnnotatedString {
    var idx = 0
    while (idx < source.length) {
        when {
            source.startsWith("**", idx) -> {
                val end = source.indexOf("**", idx + 2)
                if (end > idx + 2) {
                    withStyle(SpanStyle(fontWeight = FontWeight.Bold)) {
                        append(source.substring(idx + 2, end))
                    }
                    idx = end + 2
                } else {
                    append(source[idx++])
                }
            }
            source[idx] == '`' -> {
                val end = source.indexOf('`', idx + 1)
                if (end > idx + 1) {
                    withStyle(SpanStyle(fontFamily = FontFamily.Monospace, color = SelfwareColors.PhiGold)) {
                        append(source.substring(idx + 1, end))
                    }
                    idx = end + 1
                } else {
                    append(source[idx++])
                }
            }
            source[idx] == '*' -> {
                val end = source.indexOf('*', idx + 1)
                if (end > idx + 1) {
                    withStyle(SpanStyle(fontStyle = FontStyle.Italic)) {
                        append(source.substring(idx + 1, end))
                    }
                    idx = end + 1
                } else {
                    append(source[idx++])
                }
            }
            else -> append(source[idx++])
        }
    }
}
