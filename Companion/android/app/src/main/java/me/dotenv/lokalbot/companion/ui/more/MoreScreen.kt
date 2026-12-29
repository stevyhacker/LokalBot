package me.dotenv.lokalbot.companion.ui.more

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import me.dotenv.lokalbot.companion.R
import me.dotenv.lokalbot.companion.data.CompanionRepository
import me.dotenv.lokalbot.companion.ui.LocalAppNavigator
import me.dotenv.lokalbot.companion.ui.common.CenteredColumn
import me.dotenv.lokalbot.companion.ui.common.pageContentPadding
import me.dotenv.lokalbot.companion.ui.components.PageHeader
import me.dotenv.lokalbot.companion.ui.components.RowDivider
import me.dotenv.lokalbot.companion.ui.components.SyncPill
import me.dotenv.lokalbot.companion.ui.components.groupedSurface
import me.dotenv.lokalbot.companion.ui.navigation.Destination
import me.dotenv.lokalbot.companion.ui.theme.LokalBotTheme
import me.dotenv.lokalbot.companion.ui.theme.LokalBotTokens
import me.dotenv.lokalbot.companion.ui.theme.LokalBotType

@Composable
fun MoreScreen(repository: CompanionRepository) {
    val navigator = LocalAppNavigator.current
    val sync by repository.syncState.collectAsStateWithLifecycle()
    LazyColumn(Modifier.fillMaxSize(), contentPadding = pageContentPadding()) {
        item(key = "more") {
            CenteredColumn(LokalBotTokens.Spacing.readingMaxWidth) {
                Column(verticalArrangement = Arrangement.spacedBy(LokalBotTokens.Spacing.sectionSpacing)) {
                    PageHeader(stringResource(R.string.nav_more))
                    DestinationGroup(listOf(Destination.Timeline, Destination.People, Destination.Projects), navigator::go)
                    DestinationGroup(listOf(Destination.Settings), navigator::go)
                    SyncPill(sync, repository.isSample, repository.now())
                }
            }
        }
    }
}

@Composable
private fun DestinationGroup(destinations: List<Destination>, onOpen: (Destination) -> Unit) {
    val shape = RoundedCornerShape(LokalBotTokens.Radius.panel)
    Column(Modifier.fillMaxWidth().clip(shape).groupedSurface(shape = shape)) {
        destinations.forEachIndexed { index, destination ->
            if (index > 0) RowDivider(Modifier.padding(start = 52.dp))
            Row(
                Modifier
                    .fillMaxWidth()
                    .clickable(role = Role.Button) { onOpen(destination) }
                    .heightIn(min = 56.dp)
                    .padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                Icon(destination.icon, contentDescription = null, tint = LokalBotTheme.palette.accentText)
                Text(stringResource(destination.label), style = LokalBotType.body, modifier = Modifier.weight(1f))
                Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, contentDescription = null, tint = LokalBotTheme.supportingText)
            }
        }
    }
}
