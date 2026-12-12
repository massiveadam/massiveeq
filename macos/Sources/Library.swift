import Foundation

func bridgeCheck(_ error: UnsafeMutablePointer<CChar>?) throws {
    guard let error else { return }
    defer { meq_string_free(error) }
    throw AudioError(String(cString: error))
}

struct Profile: Decodable, Identifiable, Equatable {
    let id: String
    let name: String
    let text: String
    let manualTrimDb: Double
    let syncBase: String?
    let impulseLayout: ImpulseLayout?

    enum CodingKeys: String, CodingKey {
        case id, name, text, syncBase = "sync_base", manualTrimDb = "manual_trim_db", impulseLayout = "impulse_layout"
    }
}

enum ImpulseLayout: String, Decodable {
    case perChannel = "per-channel"
    case trueStereo = "true-stereo"
    case surround = "surround71"

    var title: String {
        switch self {
        case .perChannel: "Per channel"
        case .trueStereo: "True stereo"
        case .surround: "7.1 surround"
        }
    }
}

struct ImpulseResponse: Decodable {
    let channels: BandChannel
    let path: String
    var name: String { URL(fileURLWithPath: path).lastPathComponent }
}

struct ComparisonBank: Codable, Equatable {
    static let dry = "__bypass__"
    var profileIDs: [String]
    var activeID: String
    var enabled: Bool

    enum CodingKeys: String, CodingKey {
        case profileIDs = "profile_ids", activeID = "active_profile_id", enabled
    }
}

struct LibraryState: Decodable, Equatable {
    var profiles: [Profile] = []
    var assignments: [String: String] = [:]
    var bypassedDevices: [String] = []
    var globalBypass = false
    var comparisonSets: [String: ComparisonBank] = [:]

    enum CodingKeys: String, CodingKey {
        case profiles, assignments, bypassedDevices = "bypassed_devices"
        case globalBypass = "global_bypass", comparisonSets = "comparison_sets"
    }
}

struct ResponsePoint: Decodable {
    let frequency: Double
    let gainDb: Double
    enum CodingKeys: String, CodingKey { case frequency, gainDb = "gain_db" }
}

struct FrequencyResponse: Decodable {
    struct Channel: Decodable { let response: [ResponsePoint] }
    let left: Channel
    let right: Channel
    let matchGain: Double
    let safetyGain: Double
    let headroomLimited: Bool

    enum CodingKeys: String, CodingKey {
        case left, right
        case matchGain = "match_gain_db", safetyGain = "safety_attenuation_db"
        case headroomLimited = "headroom_limited"
    }
}

enum BandKind: String, Codable, CaseIterable {
    case Peaking, LowShelf, HighShelf, LowPass, HighPass, BandPass, Notch, AllPass

    var title: String {
        switch self {
        case .Peaking: "Peak"
        case .LowShelf: "Low shelf"
        case .HighShelf: "High shelf"
        case .LowPass: "Low pass"
        case .HighPass: "High pass"
        case .BandPass: "Band pass"
        case .Notch: "Notch"
        case .AllPass: "All pass"
        }
    }
}

enum BandChannel: String, Codable, CaseIterable {
    case All, Left, Right
    var title: String { self == .All ? "Both" : rawValue }
}

struct Band: Codable, Equatable {
    var enabled = true
    var kind = BandKind.Peaking
    var frequency = 1000.0
    var gainDb = 0.0
    var q = 1.0
    var bandwidth: Double?
    var channels = BandChannel.All

    enum CodingKeys: String, CodingKey {
        case enabled, kind, frequency, gainDb = "gain_db", q, bandwidth, channels
    }
}

struct ToneControls: Decodable, Equatable {
    var bass = 0.0
    var tilt = 0.0

    enum CodingKeys: String, CodingKey {
        case bass = "bass_db", tilt = "tilt_db_per_octave"
    }
}

struct ProfileDocument {
    var fields: [String: Any]
    var bands: [Band]
}

struct SerializedEdit: Decodable {
    let text: String
    let tone: ToneControls
}

private enum LibraryReply<Value: Decodable>: Decodable {
    case success(Value)
    case failure(String)

    private enum Key: String, CodingKey { case ok, error }

    init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: Key.self)
        if let error = try values.decodeIfPresent(String.self, forKey: .error) {
            self = .failure(error)
        } else {
            self = .success(try values.decode(Value.self, forKey: .ok))
        }
    }
}

final class DraftDirectory {
    let url: URL
    init(_ url: URL) { self.url = url }
    deinit { try? FileManager.default.removeItem(at: url) }
}

struct ProfileLibrary {
    let directory: URL
    var draftDirectory: DraftDirectory?

    static var defaultDirectory: URL {
        URL.applicationSupportDirectory.appending(path: "MassiveEQ", directoryHint: .isDirectory)
    }

    func profileDirectory(_ id: String) -> URL {
        directory.appending(path: "profiles", directoryHint: .isDirectory)
            .appending(path: id, directoryHint: .isDirectory)
    }

    func makeDraft(for id: String) throws -> ProfileLibrary {
        let files = FileManager.default
        let directory = DraftDirectory(files.temporaryDirectory.appending(path: "MassiveEQ-\(UUID())"))
        let scratch = ProfileLibrary(directory: directory.url, draftDirectory: directory)
        try files.createDirectory(at: scratch.profileDirectory(id).deletingLastPathComponent(),
                                  withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        try files.copyItem(at: self.directory.appending(path: "state.json"),
                           to: scratch.directory.appending(path: "state.json"))
        try files.copyItem(at: profileDirectory(id), to: scratch.profileDirectory(id))
        return scratch
    }

    private func bridgeResponse(_ operation: String, _ arguments: [String: Any], sync: Bool) throws -> Data {
        var message = arguments
        message["op"] = operation
        let data = try JSONSerialization.data(withJSONObject: message)
        let json = String(decoding: data, as: UTF8.self)
        guard let result = sync ? try SyncCredentials.request(directory: directory, json: json)
                                : meq_library(directory.path, json) else {
            throw AudioError("The profile library returned no response.")
        }
        defer { meq_string_free(result) }
        return Data(bytes: result, count: strlen(result))
    }

    func request(_ operation: String, _ arguments: [String: Any] = [:], sync: Bool = false) throws -> Data {
        let response = try bridgeResponse(operation, arguments, sync: sync)
        guard let envelope = try JSONSerialization.jsonObject(with: response) as? [String: Any] else {
            throw AudioError("The profile library returned an invalid response.")
        }
        if let error = envelope["error"] as? String { throw AudioError(error) }
        guard let value = envelope["ok"] else { throw AudioError("The profile library returned no data.") }
        return try JSONSerialization.data(withJSONObject: value, options: [.fragmentsAllowed])
    }

    func decode<T: Decodable>(_ operation: String, _ arguments: [String: Any] = [:]) throws -> T {
        let response = try bridgeResponse(operation, arguments, sync: false)
        switch try JSONDecoder().decode(LibraryReply<T>.self, from: response) {
        case .success(let value): return value
        case .failure(let error): throw AudioError(error)
        }
    }

    func parse(_ text: String, name: String) throws -> ProfileDocument {
        try document(from: request("parse", ["name": name, "text": text]))
    }

    func document(from response: Data) throws -> ProfileDocument {
        guard let fields = try JSONSerialization.jsonObject(with: response) as? [String: Any],
              let filters = fields["filters"] else { throw AudioError("The profile could not be opened.") }
        let bands = try JSONDecoder().decode([Band].self, from: JSONSerialization.data(withJSONObject: filters))
        return ProfileDocument(fields: fields, bands: bands)
    }

    func encode(_ document: ProfileDocument) throws -> [String: Any] {
        var fields = document.fields
        let filters = try JSONEncoder().encode(document.bands)
        fields["filters"] = try JSONSerialization.jsonObject(with: filters)
        return fields
    }

    func serialize(_ document: ProfileDocument) throws -> String {
        try decode("serialize", ["document": encode(document)])
    }

    func serializeEdit(_ document: ProfileDocument) throws -> SerializedEdit {
        try decode("serialize_edit", ["document": encode(document)])
    }

    func analyze(_ text: String, trim: Double, rate: UInt32) throws -> FrequencyResponse {
        try decode("analyze", [
            "text": text, "sample_rate": rate, "trim_db": trim, "preview": true,
        ])
    }
}

enum CurveKind: String, CaseIterable {
    case measurement, target
    var title: String { rawValue.capitalized }
}

struct CurveOverview: Decodable {
    var measurement = false
    var target = false
    var targetRange = false
    var perEar = false
    var usesTakes = false
    var placements = 0
    var measurementName: String?
    var targetName: String?
    var context = ""
    var bassDb = 0.0
    var trebleDb = 0.0

    enum CodingKeys: String, CodingKey {
        case measurement, target, placements, context
        case targetRange = "target_range", perEar = "per_ear", usesTakes = "uses_takes"
        case measurementName = "measurement_name", targetName = "target_name"
        case bassDb = "bass_db", trebleDb = "treble_db"
    }
}

struct CurvePoint: Codable {
    let frequency: Double
    let low: Double
    let high: Double
}

struct CurveOverlay: Decodable {
    let target: [CurvePoint]
    let measurementLeft: [CurvePoint]
    let measurementRight: [CurvePoint]
    let correctedLeft: [CurvePoint]
    let correctedRight: [CurvePoint]
    let placementOuter: [CurvePoint]
    let placementInner: [CurvePoint]

    enum CodingKeys: String, CodingKey {
        case target, measurementLeft = "measurement_left", measurementRight = "measurement_right"
        case correctedLeft = "corrected_left", correctedRight = "corrected_right"
        case placementOuter = "placement_outer", placementInner = "placement_inner"
    }
}

struct ListeningPreview: Decodable {
    let analysis: FrequencyResponse
    let overlay: CurveOverlay
}

struct BassFit: Decodable {
    let filters: [Band]
    let before: Double
    let after: Double

    enum CodingKeys: String, CodingKey {
        case filters, before = "rms_before_db", after = "rms_after_db"
    }
}

enum MeasurementEar: String, Codable, CaseIterable {
    case left, right, both
    var title: String { rawValue.capitalized }
}

enum MeasurementOutput: String, Codable, CaseIterable {
    case separate, merged
    var title: String { self == .separate ? "Separate ears" : "Merge left and right" }
}

struct MeasurementTake: Codable, Identifiable {
    var id = UUID()
    var name: String
    var ear: MeasurementEar
    let points: [CurvePoint]

    enum CodingKeys: String, CodingKey { case name, ear, points }
}

struct MeasurementSet: Codable {
    var takes: [MeasurementTake]
    var output: MeasurementOutput
    var alignTakes: Bool

    enum CodingKeys: String, CodingKey { case takes, output, alignTakes = "align_takes" }
}
