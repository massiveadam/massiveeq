package io.github.massiveadam.massiveeq

import android.content.Context
import android.content.pm.PackageInstaller
import android.os.Build
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import java.io.IOException
import java.net.URI
import javax.net.ssl.HttpsURLConnection
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal class ApkUpdates(context: Context) : ViewModel() {
    private val preferences = context.getSharedPreferences("apk_updates", Context.MODE_PRIVATE)
    private val source = installSource(context)
    private val installed = AndroidRelease.parse(BuildConfig.VERSION_NAME)
    val canCheck = !BuildConfig.DEBUG && installed != null && source != InstallSource.Managed

    var automatic by mutableStateOf(
        // Off until the user turns it on: F-Droid and other stores ship this same
        // APK, and an update check should never run unasked.
        canCheck && preferences.getBoolean("automatic", false),
    )
        private set

    var available by mutableStateOf(newerThanInstalled(preferences.getString("available", null)))
        private set

    private var dismissed by mutableStateOf(preferences.getString("dismissed", null))

    val prompt: AndroidRelease?
        get() = available?.takeIf { automatic && it.toString() != dismissed }

    enum class Status { Idle, Checking, Finished, Failed }

    var status by mutableStateOf(Status.Idle)
        private set

    fun appOpened() {
        val now = System.currentTimeMillis()
        val lastCheck = preferences.getLong("last_check", 0L)
        if (automatic && now - lastCheck !in 0L until CHECK_INTERVAL) checkNow()
    }

    fun setAutomaticChecks(enabled: Boolean) {
        if (!canCheck) return
        automatic = enabled
        preferences.edit().putBoolean("automatic", enabled).apply()
        if (enabled) appOpened()
    }

    fun dismiss(release: AndroidRelease) {
        dismissed = release.toString()
        preferences.edit().putString("dismissed", dismissed).apply()
    }

    fun checkNow() {
        if (!canCheck || status == Status.Checking) return
        status = Status.Checking
        preferences.edit().putLong("last_check", System.currentTimeMillis()).apply()
        viewModelScope.launch {
            try {
                val latest = withContext(Dispatchers.IO) { fetchLatestRelease() }
                available = latest.takeIf { installed != null && it > installed }
                preferences.edit().putString("available", available?.toString()).apply()
                status = Status.Finished
            } catch (_: IOException) {
                status = Status.Failed
            } catch (_: IllegalArgumentException) {
                status = Status.Failed
            }
        }
    }

    private fun newerThanInstalled(version: String?): AndroidRelease? =
        version?.let(AndroidRelease::parse)?.takeIf { installed != null && it > installed }

    private enum class InstallSource { File, Managed, Unknown }

    private companion object {
        const val CHECK_INTERVAL = 24 * 60 * 60 * 1000L
        const val RELEASES_API = "https://api.github.com/repos/massiveadam/massiveeq/releases"

        fun installSource(context: Context): InstallSource {
            val source = context.packageManager.getInstallSourceInfo(context.packageName)
            val installer = source.installingPackageName
            val owner = if (Build.VERSION.SDK_INT >= 34) source.updateOwnerPackageName else null
            if (source.packageSource == PackageInstaller.PACKAGE_SOURCE_STORE ||
                listOf(installer, owner, source.initiatingPackageName).any(::isManagedInstaller)
            ) return InstallSource.Managed

            return when (source.packageSource) {
                PackageInstaller.PACKAGE_SOURCE_LOCAL_FILE,
                PackageInstaller.PACKAGE_SOURCE_DOWNLOADED_FILE -> InstallSource.File
                else -> InstallSource.Unknown
            }
        }

        fun isManagedInstaller(packageName: String?): Boolean =
            packageName?.startsWith("org.fdroid.") == true || packageName in setOf(
                "com.android.vending", "com.aurora.store", "com.looker.droidify",
                "com.machiav3lli.fdroid", "dev.imranr.obtainium", "dev.imranr.obtainium.fdroid",
            )

        fun fetchLatestRelease(): AndroidRelease {
            val connection = URI("$RELEASES_API?per_page=100").toURL().openConnection() as HttpsURLConnection
            try {
                connection.connectTimeout = 5000
                connection.readTimeout = 10000
                connection.instanceFollowRedirects = false
                connection.setRequestProperty("Accept", "application/vnd.github+json")
                if (connection.responseCode != 200) throw IOException("GitHub releases: HTTP ${connection.responseCode}")
                return connection.inputStream.bufferedReader().use { AndroidRelease.latestFromGitHub(it.readText()) }
                    ?: throw IOException("No published Android APK in GitHub releases")
            } finally {
                connection.disconnect()
            }
        }
    }
}
