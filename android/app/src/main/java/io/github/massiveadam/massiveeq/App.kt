package io.github.massiveadam.massiveeq

import android.app.Application
import android.content.Intent

class App : Application() {
    lateinit var controller: Controller
        private set

    override fun onCreate() {
        super.onCreate()
        controller = Controller(this)
        // Systemwide EQ stays on across app restarts until the user turns it off.
        if (controller.state.value.enabled) {
            runCatching { startForegroundService(Intent(this, ControllerService::class.java)) }
        }
    }
}
