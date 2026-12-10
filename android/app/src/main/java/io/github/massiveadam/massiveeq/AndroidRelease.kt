package io.github.massiveadam.massiveeq

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

internal data class AndroidRelease(val major: Int, val minor: Int, val patch: Int) :
    Comparable<AndroidRelease> {
    override fun toString() = "$major.$minor.$patch"

    override fun compareTo(other: AndroidRelease) =
        compareValuesBy(this, other, AndroidRelease::major, AndroidRelease::minor, AndroidRelease::patch)

    /** The release page; the user downloads and installs the APK themselves. */
    val pageUrl: String
        get() = "https://github.com/massiveadam/massiveeq/releases/tag/android-v$this"

    companion object {
        private val versionPattern = Regex("""(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)""")

        fun parse(version: String): AndroidRelease? {
            val match = versionPattern.matchEntire(version) ?: return null
            val (major, minor, patch) = match.destructured
            return AndroidRelease(
                major.toIntOrNull() ?: return null,
                minor.toIntOrNull() ?: return null,
                patch.toIntOrNull() ?: return null,
            )
        }

        fun latestFromGitHub(response: String): AndroidRelease? =
            Json.parseToJsonElement(response).jsonArray.mapNotNull { entry ->
                val release = entry.jsonObject
                if (release["draft"]?.jsonPrimitive?.booleanOrNull != false) return@mapNotNull null
                val tag = release["tag_name"]?.jsonPrimitive?.content ?: return@mapNotNull null
                if (!tag.startsWith("android-v")) return@mapNotNull null
                val version = parse(tag.removePrefix("android-v")) ?: return@mapNotNull null
                val hasApk = release["assets"]?.jsonArray?.any { entry ->
                    val asset = entry.jsonObject
                    asset["name"]?.jsonPrimitive?.content == "MassiveEQ-$version.apk" &&
                        asset["state"]?.jsonPrimitive?.content == "uploaded"
                } == true
                version.takeIf { hasApk }
            }.maxOrNull()
    }
}
