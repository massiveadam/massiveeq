package io.github.massiveadam.massiveeq;

/** Callbacks from the engine service to the app's controller. */
oneway interface IEngineListener {
    /** The real output the processed audio now plays on (AudioDeviceInfo fields). */
    void onRoute(int type, String productName, String address) = 1;
    /** The engine stopped on its own, with the reason. */
    void onStopped(String error) = 2;
}
