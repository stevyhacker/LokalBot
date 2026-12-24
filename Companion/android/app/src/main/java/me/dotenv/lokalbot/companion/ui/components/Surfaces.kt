package me.dotenv.lokalbot.companion.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ButtonColors
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import me.dotenv.lokalbot.companion.ui.common.BackButton
import me.dotenv.lokalbot.companion.ui.common.IconButtonInset
import me.dotenv.lokalbot.companion.ui.theme.LokalBotTheme
import me.dotenv.lokalbot.companion.ui.theme.LokalBotTokens
import me.dotenv.lokalbot.companion.ui.theme.LokalBotType

val LocalBackToMore = staticCompositionLocalOf<(() -> Unit)?> { null }

fun Modifier.groupedSurface(
    tint: Color? = null,
    shape: Shape = RoundedCornerShape(LokalBotTokens.Radius.panel),
): Modifier = composed {
    val palette = LokalBotTheme.palette
    val contrast = LokalBotTheme.increasedContrast
    val stroke = when {
        contrast -> palette.textPrimary.copy(alpha = 0.5f)
        tint != null -> tint.copy(alpha = 0.28f)
        else -> palette.groupStroke
    }
    this
        .background(tint?.copy(alpha = 0.10f) ?: palette.groupFill, shape)
        .border(if (contrast) 2.dp else 1.dp, stroke, shape)
}

fun Modifier.chipChrome(compact: Boolean = false): Modifier = composed {
    this
        .background(LokalBotTheme.palette.chipFill, CircleShape)
        .padding(horizontal = if (compact) 8.dp else 10.dp, vertical = if (compact) 3.dp else 5.dp)
}

fun Modifier.rowSelection(selected: Boolean): Modifier = composed {
    if (selected) background(LokalBotTheme.palette.accentWash, RoundedCornerShape(LokalBotTokens.Radius.row)) else this
}

fun Modifier.readingWidth(): Modifier = widthIn(max = LokalBotTokens.Spacing.readingMaxWidth)

@Composable
fun WorkspaceSection(
    title: String,
    modifier: Modifier = Modifier,
    trailing: @Composable RowScope.() -> Unit = {},
    contentPadding: PaddingValues = PaddingValues(LokalBotTokens.Spacing.cardPadding),
    spacing: Dp = 8.dp,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(LokalBotTokens.Spacing.headerToContent)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(title, style = LokalBotType.section, modifier = Modifier.weight(1f).semantics { heading() })
            Row(Modifier.offset(x = IconButtonInset), content = trailing)
        }
        Column(
            Modifier.fillMaxWidth().groupedSurface().padding(contentPadding),
            verticalArrangement = Arrangement.spacedBy(spacing),
            content = content,
        )
    }
}

val RowsPadding = PaddingValues(vertical = 4.dp)
val MeetingRowsPadding = PaddingValues(4.dp)

@Composable
fun accentButtonColors(): ButtonColors =
    ButtonDefaults.buttonColors(containerColor = LokalBotTheme.palette.accentFill, contentColor = Color.White)

@Composable
fun LinkButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, icon: ImageVector? = null) {
    TextButton(onClick = onClick, modifier = modifier.offset(x = -LinkButtonInset), contentPadding = PaddingValues(horizontal = LinkButtonInset)) {
        if (icon != null) Icon(icon, contentDescription = null, modifier = Modifier.padding(end = 6.dp).size(16.dp))
        Text(text, style = LokalBotType.secondary.copy(fontWeight = FontWeight.Medium))
    }
}

private val LinkButtonInset = 10.dp

@Composable
fun SectionNote(text: String) {
    Text(text, style = LokalBotType.secondary, color = LokalBotTheme.supportingText, modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp))
}

@Composable
fun SectionHeader(text: String, modifier: Modifier = Modifier) {
    Text(
        text,
        style = LokalBotType.sectionHeader,
        color = LokalBotTheme.supportingText,
        modifier = modifier.semantics { heading() },
    )
}

@Composable
fun BrandChip(text: String, modifier: Modifier = Modifier, icon: ImageVector? = null, compact: Boolean = false, color: Color = LokalBotTheme.supportingText) {
    Row(modifier.chipChrome(compact), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
        if (icon != null) Icon(icon, contentDescription = null, tint = color, modifier = Modifier.size(if (compact) 12.dp else 14.dp))
        Text(text, style = if (compact) LokalBotType.caption else LokalBotType.timestamp, color = color, maxLines = 1)
    }
}

@Composable
fun StatusDot(color: Color, modifier: Modifier = Modifier, size: Dp = 8.dp) {
    Box(modifier.size(size).background(color, CircleShape))
}

@Composable
fun StatTile(icon: ImageVector, value: String, label: String, modifier: Modifier = Modifier) {
    Row(modifier.chipChrome(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
        Icon(icon, contentDescription = null, tint = LokalBotTheme.supportingText, modifier = Modifier.size(15.dp))
        Text(value, style = LokalBotType.timestamp.copy(fontWeight = FontWeight.SemiBold))
        Text(label, style = LokalBotType.secondary, color = LokalBotTheme.supportingText)
    }
}

@Composable
fun PageHeader(
    title: String,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    actions: @Composable RowScope.() -> Unit = {},
) {
    val backToMore = LocalBackToMore.current
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        if (backToMore != null) BackButton(backToMore)
        Column(Modifier.weight(1f)) {
            Text(title, style = LokalBotType.pageTitle, modifier = Modifier.semantics { heading() })
            if (subtitle != null) {
                Text(subtitle, style = LokalBotType.secondary, color = LokalBotTheme.supportingText)
            }
        }
        Row(Modifier.offset(x = IconButtonInset), content = actions)
    }
}

@Composable
fun EmptyState(
    title: String,
    message: String,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    actions: @Composable ColumnScope.() -> Unit = {},
) {
    Column(
        modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (icon != null) {
            Icon(icon, contentDescription = null, tint = LokalBotTheme.palette.accentText, modifier = Modifier.size(32.dp))
            Spacer(Modifier.size(4.dp))
        }
        Text(title, style = LokalBotType.columnTitle, textAlign = TextAlign.Center)
        Text(message, style = LokalBotType.secondary, color = LokalBotTheme.supportingText, textAlign = TextAlign.Center, modifier = Modifier.readingWidth())
        actions()
    }
}

@Composable
fun LoadingStateLabel(text: String, modifier: Modifier = Modifier) {
    Row(modifier, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp, color = LokalBotTheme.palette.accentText)
        Text(text, style = LokalBotType.secondary, color = LokalBotTheme.supportingText)
    }
}

@Composable
fun RowDivider(modifier: Modifier = Modifier) {
    HorizontalDivider(modifier, thickness = 1.dp, color = LokalBotTheme.palette.separator)
}
