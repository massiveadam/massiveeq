package io.github.massiveadam.massiveeq

import android.content.Context
import android.media.AudioDeviceInfo
import kotlinx.serialization.builtins.ListSerializer

/** Maps Android output devices to stable assignment keys and remembers them. */
object Outputs {
    fun from(type: Int, productName: String, address: String): Output {
        val name = productName.ifBlank { "Unknown output" }
        return when (type) {
            AudioDeviceInfo.TYPE_BUILTIN_SPEAKER,
            AudioDeviceInfo.TYPE_BUILTIN_SPEAKER_SAFE,
            -> Output("android:speaker", "Phone speaker", type)
            AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> Output("android:earpiece", "Earpiece", type)
            AudioDeviceInfo.TYPE_WIRED_HEADSET,
            AudioDeviceInfo.TYPE_WIRED_HEADPHONES,
            AudioDeviceInfo.TYPE_LINE_ANALOG,
            -> Output("android:wired", "Wired headphones", type)
            AudioDeviceInfo.TYPE_USB_DEVICE,
            AudioDeviceInfo.TYPE_USB_HEADSET,
            AudioDeviceInfo.TYPE_USB_ACCESSORY,
            -> Output("android:usb:$name", usbLabel(name), type)
            AudioDeviceInfo.TYPE_BLUETOOTH_A2DP,
            AudioDeviceInfo.TYPE_BLE_HEADSET,
            AudioDeviceInfo.TYPE_BLE_SPEAKER,
            AudioDeviceInfo.TYPE_BLE_BROADCAST,
            AudioDeviceInfo.TYPE_HEARING_AID,
            -> Output("android:bt:${address.ifBlank { name }}", name, type)
            AudioDeviceInfo.TYPE_HDMI,
            AudioDeviceInfo.TYPE_HDMI_ARC,
            AudioDeviceInfo.TYPE_HDMI_EARC,
            -> Output("android:hdmi:$name", name, type)
            else -> Output("android:type$type:$name", name, type)
        }
    }

    /**
     * Android names USB sound cards after their ALSA card, so a dongle reads
     * "USB-Audio - USB-C to 3.5mm Headphone Jack A". Drop the generic prefix
     * for display; the assignment key keeps the full name so saved
     * assignments still match.
     */
    internal fun usbLabel(name: String): String =
        name.replaceFirst(Regex("^USB-Audio\\s*-\\s*", RegexOption.IGNORE_CASE), "").ifBlank { name }

    private const val PREFS = "outputs"
    private const val KNOWN = "known"

    /** Every output seen so far, most recent first, for assigning profiles ahead of time. */
    fun known(context: Context): List<Output> {
        val raw = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KNOWN, null)
            ?: return emptyList()
        return runCatching { Library.json.decodeFromString(ListSerializer(Output.serializer()), raw) }
            .getOrDefault(emptyList())
    }

    fun remember(context: Context, output: Output) {
        val list = listOf(output) + known(context).filter { it.key != output.key }
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString(KNOWN, Library.json.encodeToString(ListSerializer(Output.serializer()), list.take(32)))
            .apply()
    }

    fun forget(context: Context, key: String) {
        val list = known(context).filter { it.key != key }
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString(KNOWN, Library.json.encodeToString(ListSerializer(Output.serializer()), list))
            .apply()
    }
}
