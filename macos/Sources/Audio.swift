import AudioToolbox
import CoreAudio
import Foundation

private let systemObject = AudioObjectID(kAudioObjectSystemObject)
private let unknown = AudioObjectID(kAudioObjectUnknown)
private let privateAggregatePrefix = "org.massiveeq.tap."

struct AudioError: LocalizedError {
    let message: String
    var errorDescription: String? { message }

    init(_ message: String) { self.message = message }

    init(_ action: String, status: OSStatus) {
        let code = UInt32(bitPattern: status)
        let bytes = (0..<4).map { UInt8(truncatingIfNeeded: code >> (8 * (3 - $0))) }
        let label = bytes.allSatisfy { (32...126).contains($0) }
            ? "'\(String(decoding: bytes, as: UTF8.self))'"
            : String(status)
        message = "\(action) failed (\(label))."
    }
}

private func check(_ status: OSStatus, _ action: String) throws {
    if status != noErr { throw AudioError(action, status: status) }
}

private func address(
    _ selector: AudioObjectPropertySelector,
    scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal
) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress(
        mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain
    )
}

private func property<T>(
    _ object: AudioObjectID, _ selector: AudioObjectPropertySelector,
    _ initial: T, scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal
) throws -> T {
    var property = address(selector, scope: scope)
    var result = initial
    var size = UInt32(MemoryLayout<T>.size)
    try withUnsafeMutablePointer(to: &result) { pointer in
        try check(AudioObjectGetPropertyData(object, &property, 0, nil, &size, pointer),
                  "Read Core Audio property")
    }
    return result
}

private func textProperty(_ object: AudioObjectID, _ selector: AudioObjectPropertySelector) throws -> String {
    guard let result = try property(object, selector, nil as CFString?) else {
        throw AudioError("Core Audio did not report the device name or identifier.")
    }
    return result as String
}

private func streamBuffers(_ device: AudioObjectID, scope: AudioObjectPropertyScope) throws -> [UInt32] {
    var property = address(kAudioDevicePropertyStreamConfiguration, scope: scope)
    var size: UInt32 = 0
    try check(AudioObjectGetPropertyDataSize(device, &property, 0, nil, &size), "Read audio layout size")
    guard size >= MemoryLayout<AudioBufferList>.size else { return [] }
    let memory = UnsafeMutableRawPointer.allocate(
        byteCount: Int(size), alignment: MemoryLayout<AudioBufferList>.alignment
    )
    defer { memory.deallocate() }
    try check(AudioObjectGetPropertyData(device, &property, 0, nil, &size, memory), "Read audio layout")
    return UnsafeMutableAudioBufferListPointer(memory.assumingMemoryBound(to: AudioBufferList.self))
        .map(\.mNumberChannels)
}

private func objectIDs(_ object: AudioObjectID, at selector: AudioObjectPropertyAddress) throws -> [AudioObjectID] {
    var selector = selector
    var size: UInt32 = 0
    try check(AudioObjectGetPropertyDataSize(object, &selector, 0, nil, &size), "Read audio object count")
    let stride = MemoryLayout<AudioObjectID>.stride
    var ids = [AudioObjectID](repeating: unknown, count: Int(size) / stride)
    try ids.withUnsafeMutableBytes { buffer in
        guard let pointer = buffer.baseAddress else { return }
        try check(AudioObjectGetPropertyData(object, &selector, 0, nil, &size, pointer), "Read audio objects")
    }
    return Array(ids.prefix(Int(size) / stride))
}

private func outputStreamIDs(_ device: AudioDeviceID) throws -> [AudioStreamID] {
    try objectIDs(device, at: address(kAudioDevicePropertyStreams, scope: kAudioDevicePropertyScopeOutput))
}

struct OutputDevice: Equatable {
    let object: AudioDeviceID
    let uid: String
    let name: String
    let rate: UInt32

    var key: String { "coreaudio|\(uid)|default" }

    static func current() throws -> OutputDevice {
        let object = try property(systemObject, kAudioHardwarePropertyDefaultOutputDevice, unknown)
        return try device(object)
    }

    static func connected() throws -> [OutputDevice] {
        let devices = try objectIDs(systemObject, at: address(kAudioHardwarePropertyDevices))
        return devices.compactMap { object in
            guard let uid = try? textProperty(object, kAudioDevicePropertyDeviceUID),
                  !uid.hasPrefix(privateAggregatePrefix),
                  let buffers = try? streamBuffers(object, scope: kAudioObjectPropertyScopeOutput),
                  [[1], [2], [1, 1]].contains(buffers) else { return nil }
            return try? device(object, uid: uid)
        }.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    fileprivate var volumeAddress: AudioObjectPropertyAddress? {
        for selector in [kAudioHardwareServiceDeviceProperty_VirtualMainVolume, kAudioDevicePropertyVolumeScalar] {
            var candidate = address(selector, scope: kAudioObjectPropertyScopeOutput)
            var settable: DarwinBoolean = false
            if AudioObjectIsPropertySettable(object, &candidate, &settable) == noErr, settable.boolValue {
                return candidate
            }
        }
        return nil
    }

    func volume() -> Double? {
        guard let selector = volumeAddress,
              let value = try? property(object, selector.mSelector, Float32(0), scope: selector.mScope),
              value.isFinite else { return nil }
        return Double(value)
    }

    func setVolume(_ value: Double) throws {
        guard value.isFinite, var selector = volumeAddress else {
            throw AudioError("This device does not expose a software volume control.")
        }
        var level = Float32(min(1, max(0, value)))
        try check(AudioObjectSetPropertyData(object, &selector, 0, nil, 4, &level), "Set output volume")
    }

    private static func device(_ object: AudioDeviceID, uid: String? = nil) throws -> OutputDevice {
        guard object != unknown else { throw AudioError("Connect an audio output to use MassiveEQ.") }
        let rate = try property(object, kAudioDevicePropertyNominalSampleRate, Float64(0))
        guard rate.isFinite, (8_000...384_000).contains(rate) else {
            throw AudioError("This output has an unsupported sample rate.")
        }
        return try OutputDevice(
            object: object,
            uid: uid ?? textProperty(object, kAudioDevicePropertyDeviceUID),
            name: textProperty(object, kAudioObjectPropertyName),
            rate: UInt32(rate.rounded())
        )
    }
}

struct OutputSnapshot: Equatable {
    let devices: [OutputDevice]
    let system: OutputDevice?
    let volume: [String: Double]
    // nil means Core Audio could not reliably report process activity.
    let watchesPlayback: Bool
    let activeOutputs: Set<AudioObjectID>?
}

// Register and read device properties on the same queue. A stalled HAL call
// can delay a device update without holding the editor or the control socket.
final class OutputMonitor {
    private struct Listener {
        let object: AudioObjectID
        let property: AudioObjectPropertyAddress
        let block: AudioObjectPropertyListenerBlock
    }

    private let queue = DispatchQueue(label: "org.massiveeq.devices", qos: .userInitiated)
    private var systemListeners: [Listener] = []
    private var deviceListeners: [AudioObjectID: [Listener]] = [:]
    private var volumeListeners: [AudioObjectID: [Listener]] = [:]
    private var processListListener: Listener?
    private var processListeners: [AudioObjectID: [Listener]] = [:]
    private var watchesPlayback = false
    private var activeOutputs: Set<AudioObjectID>?
    private var pendingActivity: DispatchWorkItem?
    private var devices: [OutputDevice] = []
    private var system: OutputDevice?
    private var levels: [String: Double] = [:]
    private var guarded: Set<String> = []
    private var visibleVolume: String?
    private var pendingRefresh: DispatchWorkItem?
    private var lastSnapshot: OutputSnapshot?
    private var onUpdate: ((OutputSnapshot) -> Void)?
    private var onJump: ((String, Double) -> Void)?

    func start(updated: @escaping (OutputSnapshot) -> Void, jumped: @escaping (String, Double) -> Void) {
        queue.async {
            self.onUpdate = updated
            self.onJump = jumped
            self.installSystemListeners()
            self.refresh()
        }
    }

    func refreshAfterWake() {
        queue.async {
            self.remove(self.systemListeners)
            self.systemListeners.removeAll()
            self.clearPlaybackListeners()
            for listeners in self.deviceListeners.values { self.remove(listeners) }
            for listeners in self.volumeListeners.values { self.remove(listeners) }
            self.deviceListeners.removeAll()
            self.volumeListeners.removeAll()
            self.levels.removeAll()
            self.lastSnapshot = nil
            self.installSystemListeners()
            self.installPlaybackListener()
            self.refresh()
        }
    }

    func watchPlayback(_ enabled: Bool) {
        queue.async {
            guard enabled != self.watchesPlayback else { return }
            self.watchesPlayback = enabled
            if enabled { self.installPlaybackListener() }
            else { self.clearPlaybackListeners() }
            self.refreshPlayback()
        }
    }

    func watchVolume(visible: String?, guarded: Set<String>) {
        queue.async {
            guard self.visibleVolume != visible || self.guarded != guarded else { return }
            self.visibleVolume = visible
            self.guarded = guarded
            self.updateVolumeListeners()
            self.publish()
        }
    }

    private func listen(_ object: AudioObjectID, at property: AudioObjectPropertyAddress,
                        changed: @escaping () -> Void) -> Listener? {
        var property = property
        let block: AudioObjectPropertyListenerBlock = { _, _ in changed() }
        guard AudioObjectAddPropertyListenerBlock(object, &property, queue, block) == noErr else { return nil }
        return Listener(object: object, property: property, block: block)
    }

    private func remove(_ listeners: [Listener]) {
        for listener in listeners {
            var property = listener.property
            AudioObjectRemovePropertyListenerBlock(listener.object, &property, queue, listener.block)
        }
    }

    private func installSystemListeners() {
        systemListeners = [
            kAudioHardwarePropertyDevices,
            kAudioHardwarePropertyDefaultOutputDevice,
        ].compactMap { selector in
            listen(systemObject, at: address(selector)) { [weak self] in self?.requestRefresh() }
        }
        if let restart = listen(systemObject, at: address(kAudioHardwarePropertyServiceRestarted), changed: { [weak self] in
            self?.refreshAfterWake()
        }) {
            systemListeners.append(restart)
        }
    }

    private func installPlaybackListener() {
        guard watchesPlayback, processListListener == nil else { return }
        processListListener = listen(systemObject, at: address(kAudioHardwarePropertyProcessObjectList)) { [weak self] in
            self?.requestPlaybackRefresh()
        }
    }

    private func clearPlaybackListeners() {
        pendingActivity?.cancel()
        pendingActivity = nil
        if let processListListener { remove([processListListener]) }
        processListListener = nil
        for listeners in processListeners.values { remove(listeners) }
        processListeners.removeAll()
        activeOutputs = nil
    }

    private func requestPlaybackRefresh() {
        guard pendingActivity == nil else { return }
        let task = DispatchWorkItem { [weak self] in
            self?.pendingActivity = nil
            self?.refreshPlayback()
        }
        pendingActivity = task
        queue.asyncAfter(deadline: .now() + .milliseconds(25), execute: task)
    }

    private func refreshPlayback() {
        activeOutputs = readPlayback()
        publish()
    }

    private func readPlayback() -> Set<AudioObjectID>? {
        guard processListListener != nil,
              let list = try? objectIDs(systemObject, at: address(kAudioHardwarePropertyProcessObjectList)) else {
            return nil
        }
        let processes = Set(list.filter { process in
            (try? property(process, kAudioProcessPropertyPID, pid_t(0))) != getpid()
        })
        for process in processListeners.keys.filter({ !processes.contains($0) }) {
            remove(processListeners.removeValue(forKey: process) ?? [])
        }
        let properties = [
            address(kAudioProcessPropertyIsRunningOutput),
            address(kAudioProcessPropertyDevices, scope: kAudioObjectPropertyScopeOutput),
        ]
        for process in processes where processListeners[process] == nil {
            let listeners = properties.compactMap {
                listen(process, at: $0) { [weak self] in self?.requestPlaybackRefresh() }
            }
            if listeners.count == properties.count { processListeners[process] = listeners }
            else { remove(listeners) }
        }
        guard processListeners.count == processes.count else { return nil }

        var active: Set<AudioObjectID> = []
        for process in processes {
            guard let running = try? property(process, kAudioProcessPropertyIsRunningOutput, UInt32(0)) else {
                return nil
            }
            if running == 0 { continue }
            guard let outputs = try? objectIDs(process, at: properties[1]) else { return nil }
            active.formUnion(outputs)
        }
        return active
    }

    private func requestRefresh() {
        guard pendingRefresh == nil else { return }
        let task = DispatchWorkItem { [weak self] in
            self?.pendingRefresh = nil
            self?.refresh()
        }
        pendingRefresh = task
        queue.asyncAfter(deadline: .now() + .milliseconds(30), execute: task)
    }

    private func refresh() {
        system = try? OutputDevice.current()
        var connected = (try? OutputDevice.connected()) ?? devices
        if let system, !connected.contains(system) { connected.append(system) }
        devices = connected
        let objects = Set(devices.map(\.object))
        for object in deviceListeners.keys.filter({ !objects.contains($0) }) {
            remove(deviceListeners.removeValue(forKey: object) ?? [])
        }
        for object in objects where deviceListeners[object] == nil {
            let properties = [
                address(kAudioDevicePropertyNominalSampleRate),
                address(kAudioObjectPropertyName),
                address(kAudioDevicePropertyStreamConfiguration, scope: kAudioObjectPropertyScopeOutput),
            ]
            deviceListeners[object] = properties.compactMap {
                listen(object, at: $0) { [weak self] in self?.requestRefresh() }
            }
        }
        updateVolumeListeners()
        refreshPlayback()
    }

    private func updateVolumeListeners() {
        let watched = devices.filter { $0.key == visibleVolume || guarded.contains($0.key) }
        let objects = Set(watched.map(\.object))
        for object in volumeListeners.keys.filter({ !objects.contains($0) }) {
            remove(volumeListeners.removeValue(forKey: object) ?? [])
        }
        let keys = Set(watched.map(\.key))
        levels = levels.filter { keys.contains($0.key) }
        for device in watched where volumeListeners[device.object] == nil {
            levels[device.key] = device.volume()
            guard let volume = device.volumeAddress else { continue }
            // The virtual main control can reflect changes on the underlying
            // left/right controls without sending a virtual-main notification.
            var properties = [volume]
            for element in [UInt32(0), 1, 2] {
                var scalar = address(kAudioDevicePropertyVolumeScalar, scope: kAudioObjectPropertyScopeOutput)
                scalar.mElement = element
                if volume.mSelector == scalar.mSelector && volume.mElement == element { continue }
                if AudioObjectHasProperty(device.object, &scalar) { properties.append(scalar) }
            }
            volumeListeners[device.object] = properties.compactMap {
                listen(device.object, at: $0) { [weak self] in self?.volumeChanged(device.object) }
            }
        }
    }

    private func volumeChanged(_ object: AudioObjectID) {
        guard volumeListeners[object] != nil, let device = devices.first(where: { $0.object == object }) else { return }
        guard let next = device.volume() else {
            levels[device.key] = nil
            publish()
            return
        }
        if guarded.contains(device.key), let previous = levels[device.key],
           meq_is_volume_jump(previous, next), (try? device.setVolume(previous)) != nil {
            levels[device.key] = device.volume() ?? previous
            if let onJump { DispatchQueue.main.async { onJump(device.key, next) } }
        } else {
            levels[device.key] = next
        }
        publish()
    }

    private func publish() {
        let snapshot = OutputSnapshot(devices: devices, system: system, volume: levels,
                                      watchesPlayback: watchesPlayback, activeOutputs: activeOutputs)
        guard snapshot != lastSnapshot else { return }
        lastSnapshot = snapshot
        if let onUpdate { DispatchQueue.main.async { onUpdate(snapshot) } }
    }

    func setVolume(_ value: Double, on device: OutputDevice, completion: @escaping (Result<Void, Error>) -> Void) {
        queue.async {
            let result = Result {
                try device.setVolume(value)
                self.levels[device.key] = device.volume() ?? value
                self.publish()
            }
            DispatchQueue.main.async { completion(result) }
        }
    }

    deinit {
        clearPlaybackListeners()
        remove(systemListeners)
        for listeners in deviceListeners.values { remove(listeners) }
        for listeners in volumeListeners.values { remove(listeners) }
    }
}

struct AudioProfile: Decodable, Equatable {
    let engineOff: Bool
    let profileID: String?
    let text: String?
    let profileDir: String?
    let trimDb: Double?
    let bypassed: Bool?

    enum CodingKeys: String, CodingKey {
        case engineOff = "engine_off", profileID = "profile_id", profileDir = "profile_dir"
        case trimDb = "trim_db", text, bypassed
    }

    var canPlay: Bool { !engineOff && bypassed != true && text != nil && profileDir != nil }
}

struct PlaybackSource: Encodable, Equatable {
    let text: String
    let directory: String
    let trim: Double
    // A queued compile may still be reading an impulse from a discarded draft.
    var syncBase: String?
    var draftDirectory: DraftDirectory?

    enum CodingKeys: String, CodingKey { case text, directory, trim }

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.text == rhs.text && lhs.directory == rhs.directory && lhs.trim == rhs.trim && lhs.syncBase == rhs.syncBase
    }
}

struct PlaybackPlan: Encodable, Equatable {
    let sources: [PlaybackSource]
    let active: Int?
    var matched = false

    func request() throws -> String {
        String(decoding: try JSONEncoder().encode(self), as: UTF8.self)
    }

    func validate(rate: UInt32) throws {
        try bridgeCheck(meq_engine_validate(request(), rate, 512))
    }
}

final class AudioSession {
    private var tap = unknown
    private var aggregate = unknown
    private var ioProc: AudioDeviceIOProcID?
    private var started = false
    private var control: OpaquePointer?
    private var renderer: OpaquePointer?
    private(set) var profile: PlaybackPlan
    let output: OutputDevice

    init(output: OutputDevice, profile: PlaybackPlan, captureOnly: Bool = false,
         faultQueue: DispatchQueue? = nil, onFault: (() -> Void)? = nil) throws {
        self.output = output
        self.profile = profile
        do { try start(captureOnly: captureOnly, faultQueue: faultQueue, onFault: onFault) }
        catch {
            stop()
            throw error
        }
    }

    deinit { stop() }

    var failed: Bool { renderer.map(meq_renderer_failed) ?? false }
    var renderCycles: UInt32 { renderer.map(meq_renderer_cycles) ?? 0 }

    // Called on the control thread. Rust publishes the replacement for a
    // crossfade while Core Audio continues using the active processor.
    func update(_ replacement: PlaybackPlan) throws {
        guard replacement != profile else { return }
        guard let control else {
            throw AudioError("Select a profile before starting EQ.")
        }
        try bridgeCheck(meq_engine_update(control, replacement.request()))
        profile = replacement
    }

    func setTone(_ tone: ListeningTone?) throws {
        guard let control else { throw AudioError("Start playback EQ before using the test tone.") }
        let settings = String(decoding: try JSONEncoder().encode(tone), as: UTF8.self)
        try bridgeCheck(meq_engine_tone(control, settings, profile.request()))
    }

    private func start(captureOnly: Bool, faultQueue: DispatchQueue?, onFault: (() -> Void)?) throws {
        let physicalInputs = try streamBuffers(output.object, scope: kAudioObjectPropertyScopeInput)
        let outputBuffers = try streamBuffers(output.object, scope: kAudioObjectPropertyScopeOutput)
        guard [[1], [2], [1, 1]].contains(outputBuffers) else {
            throw AudioError("Select a mono or stereo output in Sound settings.")
        }

        var pid = ProcessInfo.processInfo.processIdentifier
        var ownProcess = unknown
        var size = UInt32(MemoryLayout<AudioObjectID>.size)
        var selector = address(kAudioHardwarePropertyTranslatePIDToProcessObject)
        try check(AudioObjectGetPropertyData(
            systemObject, &selector, UInt32(MemoryLayout<pid_t>.size), &pid, &size, &ownProcess
        ), "Exclude MassiveEQ from the system audio tap")
        guard ownProcess != unknown else {
            throw AudioError("Core Audio did not identify the MassiveEQ process.")
        }

        let description = CATapDescription(stereoGlobalTapButExcludeProcesses: [ownProcess])
        description.name = "MassiveEQ"
        description.isPrivate = true
        description.deviceUID = output.uid
        description.stream = 0
        description.muteBehavior = captureOnly ? .unmuted : .mutedWhenTapped
        try check(AudioHardwareCreateProcessTap(description, &tap), "Create system audio tap")
        let tapUID = try textProperty(tap, kAudioTapPropertyUID)
        let format = try property(tap, kAudioTapPropertyFormat, AudioStreamBasicDescription())
        guard isFloatPCM(format), format.mChannelsPerFrame == 2 else {
            throw AudioError("The system audio tap did not provide stereo float audio.")
        }

        let specification: [String: Any] = [
            kAudioAggregateDeviceNameKey: "MassiveEQ",
            kAudioAggregateDeviceUIDKey: privateAggregatePrefix + UUID().uuidString,
            kAudioAggregateDeviceIsPrivateKey: true,
            kAudioAggregateDeviceMainSubDeviceKey: output.uid,
            kAudioAggregateDeviceSubDeviceListKey: [[kAudioSubDeviceUIDKey: output.uid]],
            kAudioAggregateDeviceTapListKey: [[
                kAudioSubTapUIDKey: tapUID,
                kAudioSubTapDriftCompensationKey: true,
            ]],
        ]
        try check(AudioHardwareCreateAggregateDevice(specification as CFDictionary, &aggregate),
                  "Connect tap to the output")
        let rate = try property(aggregate, kAudioDevicePropertyNominalSampleRate, Float64(0))
        guard rate.isFinite, (8_000...384_000).contains(rate) else {
            throw AudioError("The audio device did not report a supported sample rate.")
        }

        let inputBuffers = try streamBuffers(aggregate, scope: kAudioObjectPropertyScopeInput)
        let tapBuffers = Array(inputBuffers.dropFirst(physicalInputs.count))
        guard inputBuffers.starts(with: physicalInputs), [[2], [1, 1]].contains(tapBuffers),
              try streamBuffers(aggregate, scope: kAudioObjectPropertyScopeOutput) == outputBuffers else {
            throw AudioError("Core Audio returned an unexpected input or output layout.")
        }
        for stream in try outputStreamIDs(aggregate) {
            let format = try property(stream, kAudioStreamPropertyVirtualFormat, AudioStreamBasicDescription())
            guard isFloatPCM(format) else { throw AudioError("This output does not accept float audio.") }
        }

        let frames = try property(aggregate, kAudioDevicePropertyBufferFrameSize, UInt32(0))
        // The DSP capacity exceeds the current period. A device change causes
        // the control thread to rebuild the session at the new rate.
        let capacity = max(512, frames * 2)
        var audio: OpaquePointer?
        try bridgeCheck(meq_engine_create(
            profile.request(), UInt32(rate.rounded()), capacity, &control, &audio
        ))
        guard let audio else { throw AudioError("Could not create the EQ processor.") }
        guard let renderer = meq_renderer_create(audio, UInt32(physicalInputs.count), capacity) else {
            meq_engine_audio_free(audio)
            throw AudioError("Could not allocate the Core Audio buffers.")
        }
        self.renderer = renderer
        if let faultQueue, let onFault { meq_renderer_notify_fault(renderer, faultQueue, onFault) }
        try check(meq_renderer_register(aggregate, renderer, captureOnly, &ioProc),
                  "Register the Core Audio callback")
        guard let ioProc else { throw AudioError("Core Audio did not register a render callback.") }
        try check(meq_renderer_select_tap_inputs(
            aggregate, ioProc, UInt32(physicalInputs.count), UInt32(tapBuffers.count)
        ), "Select the system audio streams")
        try check(AudioDeviceStart(aggregate, ioProc), "Start system audio")
        started = true
    }

    private func stop() {
        let stopped = !started || AudioDeviceStop(aggregate, ioProc) == noErr
        let detached = ioProc.map { AudioDeviceDestroyIOProcID(aggregate, $0) == noErr } ?? true
        let destroyed = aggregate == unknown || AudioHardwareDestroyAggregateDevice(aggregate) == noErr
        if tap != unknown { _ = AudioHardwareDestroyProcessTap(tap) }
        // Retain callback storage if Core Audio could still be using it.
        if let renderer, stopped || detached || destroyed { meq_renderer_free(renderer) }
        meq_engine_control_free(control)
        renderer = nil
        control = nil
        started = false
        ioProc = nil
        aggregate = unknown
        tap = unknown
    }
}

private func isFloatPCM(_ format: AudioStreamBasicDescription) -> Bool {
    format.mFormatID == kAudioFormatLinearPCM
        && (format.mFormatFlags & kAudioFormatFlagIsFloat) != 0
        && (format.mFormatFlags & kAudioFormatFlagIsBigEndian) == 0
        && format.mBitsPerChannel == 32
}
