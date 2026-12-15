package dev.cravenceiling.dwell.ui

import android.app.Activity
import android.content.ClipData
import android.content.ClipDescription
import android.os.Build
import android.os.PersistableBundle
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalAutofillManager
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalView
import androidx.core.view.WindowInsetsControllerCompat
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import dev.cravenceiling.dwell.SyncHistory
import dev.cravenceiling.dwell.SyncResult
import dev.cravenceiling.dwell.SyncState
import dev.cravenceiling.dwell.joinCode
import dev.cravenceiling.dwell.describe
import java.text.SimpleDateFormat
import java.util.Date
import kotlinx.coroutines.launch

class SyncActions(
    val back: () -> Unit,
    val create: () -> Unit,
    val join: (code: String) -> Unit,
    val syncNow: () -> Unit,
    val turnOff: () -> Unit,
    val relay: (serverUrl: String) -> Unit = {},
    val checkCode: (String) -> String,
    val scanCode: (onCode: (String) -> Unit, onError: (String) -> Unit) -> Unit = { _, _ -> },
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SyncScreen(state: SyncState, actions: SyncActions) {
    val view = LocalView.current
    DisposableEffect(view) {
        val window = (view.context as? Activity)?.window
        val controller = window?.let { WindowInsetsControllerCompat(it, view) }
        val lightStatus = controller?.isAppearanceLightStatusBars
        val lightNavigation = controller?.isAppearanceLightNavigationBars
        controller?.isAppearanceLightStatusBars = false
        controller?.isAppearanceLightNavigationBars = false
        onDispose {
            if (lightStatus != null) controller.isAppearanceLightStatusBars = lightStatus
            if (lightNavigation != null) controller.isAppearanceLightNavigationBars = lightNavigation
        }
    }
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Color(0xFFCC69FF), onPrimary = Color(0xFF240033),
            secondary = Color(0xFFFF9955), secondaryContainer = Color(0xFF562464),
            onSecondaryContainer = Color.White,
            background = Color(0xFF140E1C), surface = Color(0xFF140E1C),
            surfaceContainer = Color(0xFF291735), onSurface = Color(0xFFF9EDFF),
            onSurfaceVariant = Color(0xFFE8CEE9), outline = Color(0xFFAC70C5),
            error = Color(0xFFFF668A),
        ),
    ) {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text("Sync") },
                    navigationIcon = {
                        IconButton(onClick = actions.back) { Icon(Icons.AutoMirrored.Outlined.ArrowBack, contentDescription = "Back") }
                    },
                )
            },
        ) { padding ->
            Column(
                Modifier.padding(padding).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Text(
                    "Sync shows every device's screen time on every device. Devices with the same code sync over Wi-Fi. App names, domains, times and this phone's name are encrypted before they leave this phone. No server is needed.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                val config = state.config
                if (config == null) SetUp(state, actions) else Configured(config.serverUrl.orEmpty(), config.syncCode, state, actions)
                state.error?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium) }
            }
        }
    }
}

@Composable
private fun SetUp(state: SyncState, actions: SyncActions) {
    var code by rememberSaveable { mutableStateOf("") }
    var pendingCode by rememberSaveable { mutableStateOf<String?>(null) }
    var joinError by rememberSaveable { mutableStateOf<String?>(null) }
    val confirm: (String) -> Unit = { input ->
        runCatching { actions.checkCode(joinCode(input)) }.fold(
            onSuccess = { pendingCode = it; joinError = null },
            onFailure = { joinError = describe(it) },
        )
    }
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer)) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("First device", style = MaterialTheme.typography.titleMedium)
            Text("Create a sync code here, then enter it on your other devices.", style = MaterialTheme.typography.bodyMedium)
            Button(onClick = actions.create, enabled = !state.busy) { Text("Create sync code") }
            HorizontalDivider(Modifier.padding(vertical = 4.dp))
            Text("Already syncing elsewhere", style = MaterialTheme.typography.titleMedium)
            Text("Paste a sync code or Dwell join link from another device.", style = MaterialTheme.typography.bodyMedium)
            SyncCodeField(code, onValueChange = { code = it })
            FilledTonalButton(onClick = { confirm(code) }, enabled = code.isNotBlank() && !state.busy) {
                Text("Join")
            }
            OutlinedButton(onClick = { actions.scanCode(confirm, { joinError = it }) }, enabled = !state.busy) {
                Text("Scan QR code")
            }
            joinError?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        }
    }
    if (state.busy) CircularProgressIndicator()
    pendingCode?.let { candidate ->
        AlertDialog(
            onDismissRequest = { pendingCode = null },
            title = { Text("Join these devices?") },
            text = { Text("This phone will share its app names, domains, screen time and device name with devices using this code, and receive their screen time. Join only your own devices.") },
            confirmButton = {
                TextButton(onClick = { pendingCode = null; actions.join(candidate) }, enabled = !state.busy) { Text("Confirm join") }
            },
            dismissButton = { TextButton(onClick = { pendingCode = null }) { Text("Cancel") } },
        )
    }
}

/** Masked, so accessibility services read bullets, until the user reveals it. */
@Composable
private fun SyncCodeField(code: String, onValueChange: (String) -> Unit) {
    var shown by rememberSaveable { mutableStateOf(false) }
    // The code is a shared secret, not an account password, so a password manager must not offer to save it.
    val autofill = LocalAutofillManager.current
    DisposableEffect(autofill) { onDispose { autofill?.cancel() } }
    OutlinedTextField(
        value = code,
        onValueChange = onValueChange,
        label = { Text("Sync code") },
        maxLines = 3,
        visualTransformation = if (shown) VisualTransformation.None else PasswordVisualTransformation(),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
        trailingIcon = {
            IconButton(onClick = { shown = !shown }) {
                Icon(
                    if (shown) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                    contentDescription = if (shown) "Hide sync code" else "Show sync code",
                )
            }
        },
        textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace),
        modifier = Modifier.fillMaxWidth(),
    )
}

@Composable
private fun Configured(serverUrl: String, code: String, state: SyncState, actions: SyncActions) {
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer)) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text("Sync code", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
            var shown by rememberSaveable { mutableStateOf(false) }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    if (shown) code else code.replace(Regex("[^-]"), "•"),
                    style = MaterialTheme.typography.titleMedium.copy(fontFamily = FontFamily.Monospace),
                    modifier = Modifier.weight(1f),
                )
                IconButton(onClick = { scope.launch { clipboard.setClipEntry(ClipEntry(sensitiveClip(code))) } }) {
                    Icon(Icons.Outlined.ContentCopy, contentDescription = "Copy sync code")
                }
            }
            TextButton(onClick = { shown = !shown }) { Text(if (shown) "Hide" else "Show") }
            Text(
                "Anyone with this code can read your synced screen time. Enter it only on your own devices.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
    Text("Devices", style = MaterialTheme.typography.titleMedium)
    if (state.peers.none { it.nearby }) {
        Text("No nearby devices", color = MaterialTheme.colorScheme.secondary)
        Text("Keep Dwell open on another device with the same code and connect to the same Wi-Fi.", style = MaterialTheme.typography.bodySmall)
    }
    state.peers.forEach { peer ->
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(peer.name, style = MaterialTheme.typography.titleSmall)
            val minutes = ((System.currentTimeMillis() - peer.lastSyncedMs).coerceAtLeast(0) / 60_000)
            val status = when {
                !peer.nearby -> "Last seen ${SimpleDateFormat("EEE", LocalConfiguration.current.locales[0]).format(Date(peer.lastSeenMs))}"
                peer.lastSyncedMs <= 0 -> "Nearby, waiting to sync"
                minutes == 0L -> "Nearby, synced just now"
                minutes < 60 -> "Nearby, synced $minutes min ago"
                minutes < 1440 -> "Nearby, synced ${minutes / 60} hr ago"
                else -> "Nearby, synced ${minutes / 1440} days ago"
            }
            Text(status, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.secondary)
        }
    }
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Button(onClick = actions.syncNow, enabled = !state.busy) { Text("Sync now") }
        if (state.busy) CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
    }
    SyncOutcome(state.history)
    var relayOpen by rememberSaveable { mutableStateOf(false) }
    TextButton(onClick = { relayOpen = !relayOpen }) { Text("Relay server (optional)") }
    if (relayOpen) {
        var relayUrl by rememberSaveable(serverUrl) { mutableStateOf(serverUrl) }
        Text("A relay syncs devices when they are on different networks. Leave the address empty for Wi-Fi sync only.", style = MaterialTheme.typography.bodySmall)
        OutlinedTextField(
            value = relayUrl, onValueChange = { relayUrl = it },
            label = { Text("Relay address") }, singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedButton(onClick = { actions.relay(relayUrl) }, enabled = !state.busy) { Text("Save relay") }
    }
    TextButton(onClick = actions.turnOff, enabled = !state.busy) { Text("Turn off sync on this device") }
}

@Composable
private fun SyncOutcome(history: SyncHistory) {
    history.lastGood?.let { Outcome(ok = true, it, "Last sync ${formatTimestamp(it.atMs)}") }
    history.failure?.let { Outcome(ok = false, it, "Last attempt ${formatTimestamp(it.atMs)}") }
}

@Composable
private fun Outcome(ok: Boolean, result: SyncResult, time: String) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Icon(
            if (ok) Icons.Outlined.CheckCircle else Icons.Outlined.ErrorOutline,
            contentDescription = if (ok) "Succeeded" else "Failed",
            tint = if (ok) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error,
            modifier = Modifier.size(20.dp),
        )
        Column(Modifier.padding(start = 12.dp)) {
            Text(result.message, style = MaterialTheme.typography.bodyMedium)
            result.lan?.let { Text("LAN: $it", style = MaterialTheme.typography.bodyMedium) }
            result.relay?.let { Text("Relay: $it", style = MaterialTheme.typography.bodyMedium) }
            result.peerErrors.forEach { Text("Nearby device: $it", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.secondary) }
            Text(time, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** Marked sensitive so the clipboard preview and keyboard suggestions don't show the code. */
private fun sensitiveClip(code: String) = ClipData.newPlainText("Dwell sync code", code).apply {
    val key = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        ClipDescription.EXTRA_IS_SENSITIVE
    } else {
        "android.content.extra.IS_SENSITIVE"
    }
    description.extras = PersistableBundle().apply { putBoolean(key, true) }
}
