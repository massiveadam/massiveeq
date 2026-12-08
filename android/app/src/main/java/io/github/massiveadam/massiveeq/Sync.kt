package io.github.massiveadam.massiveeq

import android.content.Context
import android.os.Build
import android.provider.Settings
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import java.io.File

@Serializable
data class SyncStatus(
    @SerialName("signed_in") val signedIn: Boolean = false,
    val email: String? = null,
    val server: String = "",
    @SerialName("last_sync") val lastSync: Long? = null,
    @SerialName("last_error") val lastError: String? = null,
)

@Serializable
data class SyncReport(val pulled: Int = 0, val pushed: Int = 0, val conflicts: Int = 0)

@Serializable
data class SyncResult(val report: SyncReport, val changed: Boolean, val status: SyncStatus)

/**
 * Optional account sync (docs/sync.md). Every call does file and network
 * work: run it on the controller thread, which owns the library.
 */
class Sync(private val context: Context) {
    private val dataDir = File(context.filesDir, "data").absolutePath
    private val configDir = File(context.filesDir, "config").absolutePath

    val deviceName: String
        get() = Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME)
            ?.takeIf { it.isNotBlank() } ?: Build.MODEL

    fun status(): SyncStatus = call("status")
    fun setServer(server: String): SyncStatus = call("set_server") { put("server", server) }
    fun startSignIn(email: String) { callRaw("start_sign_in") { put("email", email) } }
    fun finishSignIn(email: String, code: String): SyncStatus = call("finish_sign_in") {
        put("email", email)
        put("code", code)
        put("device", deviceName)
    }
    fun sync(): SyncResult = call("sync") { put("device", deviceName) }
    fun signOut(): SyncStatus = call("sign_out")
    fun deleteAccount(): SyncStatus = call("delete_account")

    private inline fun <reified T> call(op: String, noinline body: kotlinx.serialization.json.JsonObjectBuilder.() -> Unit = {}): T =
        Library.json.decodeFromJsonElement(callRaw(op, body))

    private fun callRaw(op: String, body: kotlinx.serialization.json.JsonObjectBuilder.() -> Unit = {}): JsonElement {
        val request = buildJsonObject {
            put("op", op)
            body()
        }
        val response = Library.json.parseToJsonElement(Native.sync(dataDir, configDir, request.toString())).jsonObject
        response["error"]?.let { throw LibraryException(it.jsonPrimitive.content) }
        return response["ok"] ?: throw LibraryException("empty response")
    }
}
