import AppKit
import Foundation

private func hardwareProbe() throws -> String {
    let output = try OutputDevice.current()
    let profile = PlaybackPlan(sources: [
        PlaybackSource(text: "Filter 1: ON PK Fc 1000 Hz Gain -6 dB Q 2\n",
                       directory: NSTemporaryDirectory(), trim: 0),
    ], active: 0)
    let session = try AudioSession(output: output, profile: profile, captureOnly: true)
    let deadline = Date().addingTimeInterval(4)
    while Date() < deadline && session.renderCycles < 8 && !session.failed {
        RunLoop.current.run(until: Date().addingTimeInterval(0.05))
    }
    guard session.renderCycles >= 8 && !session.failed else {
        throw AudioError("Core Audio did not deliver stereo audio buffers. Check System Audio Recording permission.")
    }
    return "Processed \(session.renderCycles) Core Audio buffers at \(output.rate) Hz on \(output.name)."
}

private func checkRenderer(_ text: String, _ directory: String) throws -> Bool {
    let plan = PlaybackPlan(sources: [PlaybackSource(text: text, directory: directory, trim: -12)], active: 0)
    return meq_renderer_check(try plan.request())
}

private func librarySmokeTest() throws -> String {
    let temporary = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: temporary) }
    try FileManager.default.createDirectory(at: temporary, withIntermediateDirectories: true)
    let source = temporary.appending(path: "Smoke test.txt")
    try "Filter 1: ON PK Fc 1000 Hz Gain -9 dB Q 2\n".write(to: source, atomically: true, encoding: .utf8)
    let library = ProfileLibrary(directory: temporary.appending(path: "library"))
    let profile: Profile = try library.decode("import_file", ["path": source.path])
    let signedOut = try JSONDecoder().decode(SyncStatus.self, from: library.request("status", sync: true))
    guard !signedOut.signedIn, signedOut.server == "https://sync.massiveeq.org" else {
        throw AudioError("Profile Sync did not start in a signed-out state.")
    }
    let device = "coreaudio|self-test|default"
    let state: LibraryState = try library.decode("assign", ["device": device, "profile": profile.id])
    let resolved: AudioProfile = try library.decode("resolve", ["device": device])
    var document = try library.parse(profile.text, name: profile.name)
    document.bands[0].gainDb = -6
    let edited = try library.serialize(document)
    let response = try library.analyze(edited, trim: 0, rate: 48_000)
    let reloaded = try library.parse(edited, name: profile.name)
    guard state.assignments[device] == profile.id,
          resolved.canPlay, resolved.text == profile.text, reloaded.bands.first?.gainDb == -6,
          let profileDir = resolved.profileDir, try checkRenderer(edited, profileDir),
          response.left.response.count > 10 else {
        throw AudioError("The profile editor and audio session did not resolve the shared profile.")
    }
    let measurement = temporary.appending(path: "headphones.csv")
    let target = temporary.appending(path: "target.csv")
    let frequencies = [20, 30, 40, 50, 70, 100, 140, 220, 320, 450, 630, 890, 1250, 2500, 5000, 10000, 20000]
    let measured = frequencies.map { "\($0),80" }.joined(separator: "\n")
    let desired = frequencies.map { frequency in
        let gain = 7.0 / (1.0 + pow(Double(frequency) / 100.0, 2))
        return "\(frequency),\(gain - 1),\(gain + 1)"
    }.joined(separator: "\n")
    try measured.write(to: measurement, atomically: true, encoding: .utf8)
    try desired.write(to: target, atomically: true, encoding: .utf8)
    let _: CurveOverview = try library.decode("set_curve", [
        "id": profile.id, "kind": "measurement", "path": measurement.path,
    ])
    let right: MeasurementTake = try library.decode("read_measurement", ["path": measurement.path])
    var left = right
    left.ear = .left
    var take = right
    take.ear = .right
    let takes = MeasurementSet(takes: [left, take], output: .separate, alignTakes: false)
    let takesData = try JSONSerialization.jsonObject(with: JSONEncoder().encode(takes))
    let _: CurveOverview = try library.decode("set_measurement_takes", ["id": profile.id, "set": takesData])
    let overview: CurveOverview = try library.decode("set_curve", [
        "id": profile.id, "kind": "target", "path": target.path,
    ])
    let preview: ListeningPreview = try library.decode("listening_preview", [
        "id": profile.id, "text": edited, "sample_rate": 48_000, "trim_db": 0,
    ])
    let fit: BassFit = try library.decode("fit_bass", [
        "id": profile.id, "document": library.encode(document), "sample_rate": 48_000, "trim_db": 0,
    ])
    let stored: MeasurementSet = try library.decode("measurement_takes", ["id": profile.id])
    document.bands.append(contentsOf: fit.filters)
    let fittedText = try library.serialize(document)
    let saved: Profile = try library.decode("put", [
        "id": profile.id, "name": profile.name, "text": fittedText, "trim_db": 0,
    ])
    guard overview.measurement, overview.targetRange, overview.perEar,
          stored.takes.map(\.ear) == [.left, .right],
          !preview.overlay.correctedLeft.isEmpty, !preview.overlay.correctedRight.isEmpty,
          !preview.overlay.target.isEmpty, !fit.filters.isEmpty, fit.after < fit.before,
          saved.text == fittedText, try checkRenderer(fittedText, profileDir) else {
        throw AudioError("The measurement, target, or fitted profile did not reach the native editor and renderer.")
    }
    let impulse = temporary.appending(path: "true-stereo.wav")
    try writeSmokeImpulse(to: impulse, channels: 4)
    let options: [String: Any] = ["id": profile.id, "path": impulse.path, "channels": "Left"]
    let withImpulse: Profile = try library.decode("set_stereo_convolution", options)
    let surround = temporary.appending(path: "surround.wav")
    try writeSmokeImpulse(to: surround, channels: 14)
    var rejected = false
    do {
        let _: Profile = try library.decode("set_stereo_convolution", [
            "id": profile.id, "path": surround.path, "channels": "All",
        ])
    } catch let error as AudioError {
        rejected = error.message.contains("four-channel")
    }
    let withUnsupportedRejected: AudioProfile = try library.decode("resolve", ["device": device])
    let convolutionPreview: ListeningPreview = try library.decode("listening_preview", [
        "id": profile.id, "text": withImpulse.text, "sample_rate": 48_000, "trim_db": 0,
    ])
    let _: BassFit = try library.decode("fit_bass", [
        "id": profile.id, "document": library.encode(library.parse(withImpulse.text, name: profile.name)),
        "sample_rate": 48_000, "trim_db": 0,
    ])
    guard convolutionPreview.analysis.left.response.count > 10 else {
        throw AudioError("The impulse response did not reach the graph analysis.")
    }
    let removed: Profile = try library.decode("set_stereo_convolution", [
        "id": profile.id, "path": NSNull(), "channels": "All",
    ])
    guard withImpulse.impulseLayout == .trueStereo, withImpulse.text.contains("Convolution:"),
          try checkRenderer(withImpulse.text, profileDir), rejected,
          withUnsupportedRejected.text == withImpulse.text, removed.text == saved.text else {
        throw AudioError("Impulse response setup, render, validation, or removal failed.")
    }
    return "Verified measurement import, bass fitting, and impulse response playback through the native render callback."
}

private func writeSmokeImpulse(to destination: URL, channels: UInt16) throws {
    var wave = Data()
    func append<T: FixedWidthInteger>(_ value: T) {
        var littleEndian = value.littleEndian
        withUnsafeBytes(of: &littleEndian) { wave.append(contentsOf: $0) }
    }
    let rate: UInt32 = 48_000
    let samples: UInt32 = 64 * UInt32(channels) * 2
    wave.append(contentsOf: "RIFF".utf8)
    append(UInt32(36) + samples)
    wave.append(contentsOf: "WAVEfmt ".utf8)
    append(UInt32(16))
    append(UInt16(1))
    append(channels)
    append(rate)
    append(rate * UInt32(channels) * 2)
    append(channels * 2)
    append(UInt16(16))
    wave.append(contentsOf: "data".utf8)
    append(samples)
    for frame in 0..<64 {
        for channel in 0..<Int(channels) {
            append(Int16(frame == 0 && (channel == 0 || channel == 3) ? 16_384 : 0))
        }
    }
    try wave.write(to: destination)
}

private func sendCommand(_ arguments: [String]) throws -> String {
    let response = try ControlSocket.send(arguments)
    if let failure = try? JSONDecoder().decode([String: String].self, from: response),
       let error = failure["error"] { throw AudioError(error) }
    return String(decoding: response, as: UTF8.self)
}

private func statusSnapshot() -> String {
    do { return try sendCommand(["status"]) }
    catch {
        let state: [String: Any] = [
            "schema_version": 1, "online": false, "state": "unavailable", "global_bypass": false,
            "outputs": [], "profiles": [], "error": error.localizedDescription,
        ]
        let json = (try? JSONSerialization.data(withJSONObject: state, options: [.sortedKeys])) ?? Data()
        return String(decoding: json, as: UTF8.self)
    }
}

let invokedAsCLI = URL(fileURLWithPath: CommandLine.arguments[0]).lastPathComponent == "massiveeqctl"
let arguments = (invokedAsCLI ? ["--ctl"] : []) + CommandLine.arguments.dropFirst()
if let command = arguments.first, ["--ctl", "--self-test", "--audio-probe"].contains(command) {
    do {
        let message: String
        switch command {
        case "--ctl":
            let command = Array(arguments.dropFirst())
            if command == ["status", "--watch"] {
                var previous: String?
                while true {
                    let status = statusSnapshot()
                    if status != previous {
                        print(status)
                        fflush(stdout)
                        previous = status
                    }
                    Thread.sleep(forTimeInterval: 0.5)
                }
            }
            if command == ["status"] {
                message = statusSnapshot()
            } else {
                _ = try sendCommand(command)
                message = ""
            }
        case "--audio-probe": message = try hardwareProbe()
        default: message = try librarySmokeTest()
        }
        if command == "--audio-probe", arguments.count == 2 {
            try (message + "\n").write(toFile: arguments[1], atomically: true, encoding: .utf8)
        }
        if !message.isEmpty { print(message) }
    } catch {
        let message = error.localizedDescription + "\n"
        if command == "--audio-probe", arguments.count == 2 {
            try? message.write(toFile: arguments[1], atomically: true, encoding: .utf8)
        }
        FileHandle.standardError.write(Data(message.utf8))
        exit(1)
    }
} else {
    MassiveEQApp.main()
}
