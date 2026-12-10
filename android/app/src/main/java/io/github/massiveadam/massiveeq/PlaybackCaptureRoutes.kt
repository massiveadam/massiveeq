package io.github.massiveadam.massiveeq

/**
 * Associates a recorder with its actual remote-submix output in AudioPolicy's
 * diagnostic dump. Use the platform's secondary-output assignment as proof of
 * capture. An eligible usage or a nonzero signal alone says nothing about
 * which player the capture mix receives.
 */
internal object PlaybackCaptureRoutes {
    data class PlayerSession(
        val id: Int,
        val uid: Int,
        val usage: String,
        val captured: Boolean,
        val outputHandle: Int?,
    )

    private val client = Regex("""Port ID: \d+; Session ID: (\d+); uid (\d+); State: (\w+)""")
    private val playbackOutput = Regex("""^\d+\. Port ID: \d+; I/O handle: (\d+); IOProfile name:""")
    private val usage = Regex("""\bUsage: AUDIO_USAGE_(\w+)""")
    private val inputAddress = Regex("""^Devices:.*\bAUDIO_DEVICE_IN_REMOTE_SUBMIX, @:([^\s}]+)""")
    private val mixAddress = Regex("""^- device address: (\S+)""")
    private val mixOutput = Regex("""^- output: (\d+)""")

    /** Null means the dump could not confirm the recorder's route. */
    fun read(dump: String, recordSession: Int, ourUid: Int): List<PlayerSession>? {
        val outputs = dump.substringAfter("\n Outputs (", "").substringBefore("\n Inputs (")
        val inputs = dump.substringAfter("\n Inputs (", "").substringBefore("\n Audio Policy Mix")
        val mixes = dump.substringAfter("\n Audio Policy Mix", "")
        if (outputs.isEmpty() || inputs.isEmpty() || mixes.isEmpty()) return null

        var address: String? = null
        var recordAddress: String? = null
        for (raw in inputs.lineSequence()) {
            val line = raw.trim()
            if (line.startsWith("Devices:")) address = inputAddress.find(line)?.groupValues?.get(1)
            val match = client.find(line) ?: continue
            if (match.groupValues[1].toIntOrNull() == recordSession &&
                match.groupValues[2].toIntOrNull() == ourUid && match.groupValues[3] == "Active"
            ) {
                recordAddress = address
                break
            }
        }
        if (recordAddress == null) return null

        var belongsToRecorder = false
        val output = mixes.lineSequence().mapNotNull { raw ->
            val line = raw.trim()
            if (line.startsWith("Audio Policy Mix")) belongsToRecorder = false
            mixAddress.find(line)?.let { belongsToRecorder = it.groupValues[1] == recordAddress }
            if (belongsToRecorder) mixOutput.find(line)?.groupValues?.get(1)?.toIntOrNull() else null
        }.firstOrNull { it > 0 } ?: return null

        // The dump prints each active track both in the complete client list and
        // in the active list. Deduplicate those rows, retaining other tracks that
        // share an audio session so the caller can reject a partially captured session.
        val result = linkedSetOf<PlayerSession>()
        var outputHandle: Int? = null
        var track: MatchResult? = null
        var trackUsage: String? = null
        var secondary = false
        fun save() {
            val row = track ?: return
            val id = row.groupValues[1].toIntOrNull() ?: return
            val uid = row.groupValues[2].toIntOrNull() ?: return
            if (id > 0 && uid != ourUid && row.groupValues[3] == "Active") {
                result += PlayerSession(id, uid, trackUsage ?: "", secondary, outputHandle)
            }
        }
        for (raw in outputs.lineSequence()) {
            val line = raw.trim()
            val nextOutput = playbackOutput.find(line)
            val next = client.find(line)
            if (nextOutput != null) {
                save()
                track = null
                outputHandle = nextOutput.groupValues[1].toIntOrNull()
            } else if (next != null) {
                save()
                track = next
                trackUsage = null
                secondary = false
            } else if (line.startsWith("Attributes:")) {
                trackUsage = usage.find(line)?.groupValues?.get(1)
            } else if (line.startsWith("DAP Secondary Outputs:")) {
                secondary = line.substringAfter(':').split(',').any { it.trim().toIntOrNull() == output }
            }
        }
        save()
        return result.toList()
    }
}
