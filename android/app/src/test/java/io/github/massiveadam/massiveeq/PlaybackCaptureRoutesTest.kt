package io.github.massiveadam.massiveeq

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PlaybackCaptureRoutesTest {
    @Test
    fun tracksMustUseTheRecordersOwnSecondaryOutput() {
        val sessions = PlaybackCaptureRoutes.read(dump, RECORD_SESSION, OWN_UID)
        assertEquals(
            listOf(
                PlaybackCaptureRoutes.PlayerSession(201, 10123, "MEDIA", true, 13),
                PlaybackCaptureRoutes.PlayerSession(202, 10124, "MEDIA", false, 13),
                PlaybackCaptureRoutes.PlayerSession(203, 10125, "GAME", false, 13),
            ),
            sessions,
        )
    }

    @Test
    fun aSharedSessionCanContainBothCapturedAndUncapturedTracks() {
        val shared = dump.replace("Session ID: 203; uid 10125", "Session ID: 201; uid 10123")
        val sessions = checkNotNull(PlaybackCaptureRoutes.read(shared, RECORD_SESSION, OWN_UID))
        assertEquals(listOf(true, false), sessions.filter { it.id == 201 }.map { it.captured })
    }

    @Test
    fun sharedSessionsRetainTheirSeparateOutputThreads() {
        val duplicate = """
              2. Port ID: 6; I/O handle: 16; IOProfile name:second output; Latency: 30
                 Devices: {AUDIO_DEVICE_OUT_BLUETOOTH_A2DP, @:}
               - AudioTrack clients (1):
                  1. Port ID: 110; Session ID: 201; uid 10123; State: Active
                     Attributes: { Content type: AUDIO_CONTENT_TYPE_MUSIC Usage: AUDIO_USAGE_MEDIA Flags: 0x800 Tags: }
                   DAP Secondary Outputs: 801,
             Inputs (2):
        """.trimIndent().prependIndent(" ")
        val shared = dump.replace(" Inputs (2):", duplicate)
        val sessions = checkNotNull(PlaybackCaptureRoutes.read(shared, RECORD_SESSION, OWN_UID))
        assertEquals(listOf(13, 16), sessions.filter { it.id == 201 }.map { it.outputHandle })
    }

    @Test
    fun missingRecorderOrOutputMakesTheDumpUnusable() {
        assertNull(PlaybackCaptureRoutes.read(dump, 999, OWN_UID))
        assertNull(PlaybackCaptureRoutes.read(dump, RECORD_SESSION, 999))
        assertNull(PlaybackCaptureRoutes.read(dump.replace("- output: 801", "- output: 0"), RECORD_SESSION, OWN_UID))
        assertNull(PlaybackCaptureRoutes.read("Permission denied", RECORD_SESSION, OWN_UID))
    }

    companion object {
        private const val OWN_UID = 10999
        private const val RECORD_SESSION = 351
        private val dump = """
            AudioPolicyManager:
             Outputs (2):
              1. Port ID: 5; I/O handle: 13; IOProfile name:primary output; Latency: 30
                 Devices: {AUDIO_DEVICE_OUT_SPEAKER, @:}
               - AudioTrack clients (5):
                  1. Port ID: 100; Session ID: 201; uid 10123; State: Active
                     AUDIO_FORMAT_PCM_16_BIT; 48000; Channel mask: 0x3
                     Attributes: { Content type: AUDIO_CONTENT_TYPE_MUSIC Usage: AUDIO_USAGE_MEDIA Flags: 0x800 Tags: }
                     DAP Primary Mix: 0x0
                   DAP Secondary Outputs: 801, 701,
                  2. Port ID: 101; Session ID: 202; uid 10124; State: Active
                     Attributes: { Content type: AUDIO_CONTENT_TYPE_MUSIC Usage: AUDIO_USAGE_MEDIA Flags: 0x1c00 Tags: }
                     DAP Primary Mix: 0x0
                  3. Port ID: 102; Session ID: 203; uid 10125; State: Active
                     Attributes: { Content type: AUDIO_CONTENT_TYPE_MUSIC Usage: AUDIO_USAGE_GAME Flags: 0x800 Tags: }
                   DAP Secondary Outputs: 701,
                  4. Port ID: 103; Session ID: 204; uid 10999; State: Active
                     Attributes: { Content type: AUDIO_CONTENT_TYPE_MUSIC Usage: AUDIO_USAGE_MEDIA Flags: 0x1c00 Tags: }
                  5. Port ID: 105; Session ID: 205; uid 10123; State: Inactive
                     Attributes: { Content type: AUDIO_CONTENT_TYPE_MUSIC Usage: AUDIO_USAGE_MEDIA Flags: 0x800 Tags: }
               - AudioTrack active (stream) clients (1):
                  id 1: Port ID: 100; Session ID: 201; uid 10123; State: Active
                        Attributes: { Content type: AUDIO_CONTENT_TYPE_MUSIC Usage: AUDIO_USAGE_MEDIA Flags: 0x800 Tags: }
                      DAP Secondary Outputs: 801, 701,
             Inputs (2):
               1. Port ID: 307; 0x0000 (AUDIO_INPUT_FLAG_NONE); I/O handle: 63
                  Devices: AUDIO_DEVICE_IN_REMOTE_SUBMIX, @:capture-other:mixp:0
                  AudioRecord Clients (1):
                   1. Port ID: 308; Session ID: 350; uid 12000; State: Active
               2. Port ID: 310; 0x0000 (AUDIO_INPUT_FLAG_NONE); I/O handle: 64
                  Devices: AUDIO_DEVICE_IN_REMOTE_SUBMIX, @:capture-own:mixp:0
                  AudioRecord Clients (1):
                   1. Port ID: 311; Session ID: 351; uid 10999; State: Active
             Audio Policy Mix:
              Audio Policy Mix 1 (0x1):
               - device address: capture-other:mixp:0
               - output: 701
              Audio Policy Mix 2 (0x2):
               - device address: capture-own:mixp:0
               - output: 801
        """.trimIndent()
    }
}
