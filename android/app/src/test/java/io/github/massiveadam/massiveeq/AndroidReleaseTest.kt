package io.github.massiveadam.massiveeq

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AndroidReleaseTest {
    private fun release(tag: String, apk: String? = null, draft: Boolean = false, state: String = "uploaded") =
        """{"tag_name":"$tag","draft":$draft,"prerelease":true,"assets":[${
            apk?.let { """{"name":"$it","state":"$state"}""" } ?: ""
        }]}"""

    private fun latest(vararg releases: String) = AndroidRelease.latestFromGitHub("[${releases.joinToString(",")}]")

    @Test
    fun picksTheHighestPublishedAndroidPrerelease() {
        val found = latest(
            release("v9.9.9", "MassiveEQ-macOS-9.9.9.zip"),
            release("macos-v9.9.9", "MassiveEQ-macOS-9.9.9.zip"),
            release("android-v0.1.9", "MassiveEQ-0.1.9.apk"),
            release("android-v0.1.10", "MassiveEQ-0.1.10.apk"),
        )
        assertEquals("0.1.10", found.toString())
        assertEquals("https://github.com/massiveadam/massiveeq/releases/tag/android-v0.1.10", found!!.pageUrl)
    }

    @Test
    fun skipsDraftsAndReleasesWithoutAFinishedApk() {
        assertNull(
            latest(
                release("android-v0.2.0", "MassiveEQ-0.2.0.apk", draft = true),
                release("android-v0.2.1", "MassiveEQ-0.2.1.apk", state = "starter"),
                release("android-v0.2.2", "MassiveEQ-0.2.1.apk"),
                release("android-v0.2.3"),
            ),
        )
    }

    @Test
    fun rejectsMalformedVersions() {
        for (bad in listOf("0.1", "0.1.8.1", "01.2.3", "0.1.8-beta", "v0.1.8", "", "1.2.x")) {
            assertNull(bad, AndroidRelease.parse(bad))
        }
        assertTrue(AndroidRelease.parse("0.1.10")!! > AndroidRelease.parse("0.1.9")!!)
    }

    @Test(expected = IllegalArgumentException::class)
    fun failsOnResponsesThatAreNotAReleaseList() {
        AndroidRelease.latestFromGitHub("""{"message":"rate limited"}""")
    }
}
