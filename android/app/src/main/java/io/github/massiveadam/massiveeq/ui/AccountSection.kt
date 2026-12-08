package io.github.massiveadam.massiveeq.ui

import android.text.format.DateUtils
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import io.github.massiveadam.massiveeq.Controller
import kotlinx.coroutines.launch

/** Optional account sync: sign in with an emailed code (docs/sync.md). */
@Composable
fun AccountSection(controller: Controller) {
    val status by controller.syncStatus.collectAsState()
    val syncing by controller.syncing.collectAsState()
    val scope = rememberCoroutineScope()
    var email by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    var codeSent by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var editingServer by remember { mutableStateOf(false) }
    var confirmDelete by remember { mutableStateOf(false) }

    fun run(action: suspend () -> String?) {
        busy = true
        message = null
        scope.launch {
            message = action()
            busy = false
        }
    }

    Section("ACCOUNT")
    Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (status.signedIn) {
            Text(status.email.orEmpty(), style = Type.value)
            Text(
                when {
                    syncing -> "SYNCING…"
                    status.lastError != null -> status.lastError!!.uppercase()
                    status.lastSync != null -> "SYNCED " + DateUtils.getRelativeTimeSpanString(status.lastSync!!).toString().uppercase()
                    else -> "NOT SYNCED YET"
                },
                style = Type.label.copy(color = if (status.lastError != null && !syncing) Palette.red else Palette.muted),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Pill("SYNC NOW", active = true, enabled = !syncing && !busy) { run { controller.syncNow() } }
                Pill("SIGN OUT", enabled = !busy) {
                    run {
                        codeSent = false
                        code = ""
                        controller.signOut()
                    }
                }
                Pill("DELETE ACCOUNT", enabled = !busy) { confirmDelete = true }
            }
            Text(
                "Profiles sync between every device signed in to this account. Which output plays which profile stays on each device.",
                style = Type.label,
            )
        } else {
            Text(
                "Sync profiles with MassiveEQ on your other phones and computers. Optional: without an account nothing leaves this phone.",
                style = Type.label,
            )
            Link("WHAT SYNC STORES: PRIVACY", Links.PRIVACY)
            OutlinedTextField(
                value = email,
                onValueChange = { email = it; codeSent = false },
                label = { Text("Email") },
                singleLine = true,
                enabled = !busy,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email, imeAction = ImeAction.Send),
                modifier = Modifier.fillMaxWidth(),
            )
            if (codeSent) {
                OutlinedTextField(
                    value = code,
                    onValueChange = { code = it.filter(Char::isDigit).take(6) },
                    label = { Text("6-digit code from the email") },
                    singleLine = true,
                    enabled = !busy,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword, imeAction = ImeAction.Done),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                if (!codeSent) {
                    Pill("SEND CODE", active = true, enabled = !busy && email.contains('@')) {
                        run {
                            controller.startSignIn(email.trim()).also { if (it == null) codeSent = true }
                        }
                    }
                } else {
                    Pill("SIGN IN", active = true, enabled = !busy && code.length == 6) {
                        run { controller.finishSignIn(email.trim(), code) }
                    }
                    Pill("NEW CODE", enabled = !busy) { run { controller.startSignIn(email.trim()) } }
                }
            }
        }
        message?.let { Text(it, style = Type.label.copy(color = Palette.red)) }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("SERVER  ${status.server.removePrefix("https://")}", style = Type.label, modifier = Modifier.weight(1f), maxLines = 1)
            Pill("CHANGE", enabled = !busy) { editingServer = true }
        }
    }

    if (editingServer) {
        NameDialog(
            title = "Sync server",
            initial = status.server,
            onDismiss = { editingServer = false },
        ) { server ->
            editingServer = false
            run { controller.setSyncServer(server) }
        }
    }
    if (confirmDelete) {
        AlertDialog(
            onDismissRequest = { confirmDelete = false },
            title = { Text("Delete your account?", style = Type.title) },
            text = {
                Text(
                    "This erases your synced profiles from the server and signs out every device. Profiles on your devices stay.",
                    style = Type.body,
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    confirmDelete = false
                    run { controller.deleteAccount() }
                }) { Text("Delete") }
            },
            dismissButton = { TextButton(onClick = { confirmDelete = false }) { Text("Cancel") } },
        )
    }
}
