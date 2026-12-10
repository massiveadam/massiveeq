package io.github.massiveadam.massiveeq

import android.os.IBinder
import android.os.Process
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream

class EngineServiceTest {
    @Test
    fun callerCheckAllowsAppAndShizukuLifecycleOnly() {
        val appUid = 10250
        val otherAppUid = 10251
        val shellUid = Process.SHELL_UID
        val methodCodes = (1..8).map { IBinder.FIRST_CALL_TRANSACTION + it }

        // Matches the AIDL-generated destroy transaction code.
        assertEquals(IBinder.FIRST_CALL_TRANSACTION + 16777114, EngineService.DESTROY_TRANSACTION)

        // The app itself can invoke every IEngine transaction.
        for (code in methodCodes + EngineService.DESTROY_TRANSACTION) {
            assertTrue("app uid should be allowed for $code", EngineService.isCallerAllowed(appUid, code, appUid, shellUid))
        }

        // Another app is rejected for every transaction, including destroy.
        for (code in methodCodes + listOf(EngineService.DESTROY_TRANSACTION, IBinder.PING_TRANSACTION)) {
            assertFalse("other app uid must be rejected for $code", EngineService.isCallerAllowed(otherAppUid, code, appUid, shellUid))
        }

        // Shizuku (shell or root) may destroy or ping the user service, not invoke engine RPCs.
        assertTrue(EngineService.isCallerAllowed(shellUid, EngineService.DESTROY_TRANSACTION, appUid, shellUid))
        assertTrue(EngineService.isCallerAllowed(Process.ROOT_UID, EngineService.DESTROY_TRANSACTION, appUid, Process.ROOT_UID))
        assertTrue(EngineService.isCallerAllowed(shellUid, IBinder.PING_TRANSACTION, appUid, shellUid))
        assertTrue(EngineService.isCallerAllowed(shellUid, IBinder.INTERFACE_TRANSACTION, appUid, shellUid))
        for (code in methodCodes) {
            assertFalse("shell uid must not invoke engine method $code", EngineService.isCallerAllowed(shellUid, code, appUid, shellUid))
        }

        // Invalid resolved app uid fails closed.
        assertFalse(EngineService.isCallerAllowed(0, IBinder.FIRST_CALL_TRANSACTION + 1, 0, shellUid))
    }

    @Test
    fun assetNamesRejectTraversalAndControlCharacters() {
        assertTrue(EngineService.isSafeAssetName("ir.wav"))
        assertTrue(EngineService.isSafeAssetName("Room 48k (L).aiff"))

        assertFalse(EngineService.isSafeAssetName(""))
        assertFalse(EngineService.isSafeAssetName("."))
        assertFalse(EngineService.isSafeAssetName(".."))
        assertFalse(EngineService.isSafeAssetName("../ir.wav"))
        assertFalse(EngineService.isSafeAssetName("sub/ir.wav"))
        assertFalse(EngineService.isSafeAssetName("sub\\ir.wav"))
        assertFalse(EngineService.isSafeAssetName("ir.wav\u0000.txt"))
    }

    @Test
    fun copyBoundedEnforcesSizeLimit() {
        val payload = ByteArray(1024) { it.toByte() }
        val out = ByteArrayOutputStream()
        val copied = EngineService.copyBounded(ByteArrayInputStream(payload), out, 1024)
        assertEquals(1024L, copied)
        assertArrayEquals(payload, out.toByteArray())

        val tooBig = ByteArray(1025)
        assertThrows(IllegalStateException::class.java) {
            EngineService.copyBounded(ByteArrayInputStream(tooBig), ByteArrayOutputStream(), 1024)
        }
    }
}
