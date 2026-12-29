import AppKit
import Foundation
import ServiceManagement

private final class AudioDriver {
    enum State: Equatable {
        case off, playing, retained(String), failed(String)
    }

    private let queue = DispatchQueue(label: "org.massiveeq.audio-control", qos: .userInitiated)
    private var session: AudioSession?
    private var startupCheck: DispatchWorkItem?
    private var sessionID: UUID?
    private var report: ((State) -> Void)?
    // The main thread cancels edits that have not reached the audio queue.
    private var pendingApply: DispatchWorkItem?
    private var pendingTone: DispatchWorkItem?

    func apply(
        output: OutputDevice?, profile: PlaybackPlan?, completion: @escaping (State) -> Void
    ) {
        pendingApply?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.report = completion
            let state: State
            if let output, let profile {
                do {
                    if self.session?.output != output { self.closeSession() }
                    if let session = self.session {
                        try session.update(profile)
                    } else {
                        let id = UUID()
                        self.session = try AudioSession(output: output, profile: profile, faultQueue: self.queue) { [weak self] in
                            self?.failSession(id, message: "Core Audio returned an unsupported buffer layout. Re-enable EQ to reconnect.")
                        }
                        self.sessionID = id
                        self.checkStartup(id)
                    }
                    state = .playing
                } catch {
                    if self.session != nil {
                        state = .retained(error.localizedDescription)
                    } else {
                        state = .failed(error.localizedDescription)
                    }
                }
            } else {
                self.closeSession()
                state = .off
            }
            DispatchQueue.main.async { completion(state) }
        }
        pendingApply = work
        queue.async(execute: work)
    }

    private func checkStartup(_ id: UUID) {
        let check = DispatchWorkItem { [weak self] in
            guard let self, let session = self.session, session.renderCycles == 0 else { return }
            self.failSession(id, message: "The audio tap did not deliver audio. Check System Audio Recording permission and re-enable EQ.")
        }
        startupCheck = check
        queue.asyncAfter(deadline: .now() + .seconds(10), execute: check)
    }

    private func failSession(_ id: UUID, message: String) {
        guard id == sessionID, let report else { return }
        closeSession()
        DispatchQueue.main.async { report(.failed(message)) }
    }

    private func closeSession() {
        startupCheck?.cancel()
        startupCheck = nil
        sessionID = nil
        session = nil
    }

    func setTone(_ tone: ListeningTone?, completion: @escaping (Result<Void, Error>) -> Void) {
        pendingTone?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            let result = Result {
                if let session = self.session { try session.setTone(tone) }
                else if tone != nil { throw AudioError("Start playback EQ before using the test tone.") }
            }
            DispatchQueue.main.async { completion(result) }
        }
        pendingTone = work
        queue.async(execute: work)
    }

    func stop() {
        pendingApply?.cancel()
        pendingApply = nil
        pendingTone?.cancel()
        pendingTone = nil
        queue.async {
            self.closeSession()
            self.report = nil
        }
    }
}

final class AppModel: ObservableObject {
    @Published private(set) var state = LibraryState()
    @Published private(set) var output: OutputDevice?
    @Published private(set) var outputs: [OutputDevice] = []
    @Published private(set) var selectedOutputKey: String?
    @Published private var deviceVolume: [String: Double] = [:]
    @Published private var guardedOutputs = Set(UserDefaults.standard.stringArray(forKey: "volumeGuardOutputs") ?? [])
    private let deviceMonitor = OutputMonitor()
    private var systemOutput: OutputDevice?
    private var activeOutputs: Set<AudioDeviceID>?
    private var watchesPlayback = false
    private var awaitingPlaybackActivity = false
    private var pendingOutputs: OutputSnapshot?
    private var resumeRoutes = false
    private var volumeVisible = false
    @Published private var blockedVolumes: [String: Double] = [:]
    var outputVolume: Double? { output.flatMap { deviceVolume[$0.key] } }
    var volumeGuardEnabled: Bool { output.map { guardedOutputs.contains($0.key) } ?? false }
    var lastBlockedVolume: Double? { output.flatMap { blockedVolumes[$0.key] } }
    @Published private(set) var selectedID: String?
    @Published private(set) var profileName = ""
    @Published private(set) var documentVersion = 0
    @Published private(set) var bands: [Band] = []
    @Published private(set) var points: FrequencyResponse?
    @Published private(set) var curves = CurveOverview()
    @Published private(set) var overlay: CurveOverlay?
    @Published private(set) var fitSummary: BassFit?
    @Published private(set) var fitting = false
    private var serializedText = ""
    private var pendingBands = false
    private(set) var editingText: String {
        get { flushBands(); return serializedText }
        set { pendingBands = false; serializedText = newValue }
    }
    @Published private(set) var tone = ToneControls()
    @Published private(set) var trim = 0.0
    @Published private var draftText = ""
    private(set) var textDraft: String {
        get { flushBands(); return draftText }
        set { pendingBands = false; draftText = newValue }
    }
    @Published private(set) var dirty = false
    private var savedCanonicalText = ""
    private var currentCanonicalText = ""
    private var invalidText = false
    var canSave: Bool { dirty && !invalidText }
    @Published private(set) var impulseLayout: ImpulseLayout?
    private var auxiliaryDraft: ProfileLibrary?
    private var selectingOutputAfterEdit = false
    @Published private(set) var message: String?
    private struct RouteStatus: Equatable {
        let text: String
        let playing: Bool
        var profileID: String?
        var error: String?
    }
    @Published private var routeStatus: [String: RouteStatus] = [:]
    var audioState: String { output.flatMap { routeStatus[$0.key]?.text } ?? "Bypassed" }
    var playing: Bool { output.flatMap { routeStatus[$0.key]?.playing } ?? false }
    @Published private(set) var tonePlaying = false
    @Published private(set) var listeningTone: ListeningTone?
    @Published private(set) var toneCursor = false
    private var toneRevision = 0
    private var sweepStop: DispatchWorkItem?
    private var toneRouteKey: String?
    private var toneRelease: DispatchWorkItem?
    @Published private(set) var hearingStartingSound = false
    private var startingSound: PlaybackSource?
    @Published private(set) var loginEnabled = SMAppService.mainApp.status == .enabled

    @Published private(set) var syncStatus = SyncStatus()
    @Published private(set) var pendingSignInEmail: String?
    @Published private(set) var accountBusy = false
    @Published private(set) var syncingLibrary = false
    @Published var accountError: String?

    private let accountQueue = DispatchQueue(label: "org.massiveeq.account", qos: .utility)
    private var syncTask: DispatchWorkItem?
    private var syncDeadline: Date?
    // Same schedule as Linux and Android: every 45 minutes, backing off from
    // 5 minutes up to 6 hours after failures. Local edits sync within seconds.
    private static let syncInterval: TimeInterval = 45 * 60
    private static let syncFirstBackoff: TimeInterval = 5 * 60
    private static let syncMaxBackoff: TimeInterval = 6 * 60 * 60
    private var syncBackoff = AppModel.syncFirstBackoff
    private var quickProfiles = Data("[]".utf8)
    private let library: ProfileLibrary
    private var drivers: [String: AudioDriver] = [:]
    private struct Route: Equatable {
        let output: OutputDevice
        let playback: PlaybackPlan
        let profileID: String?
    }
    private var routeRequests: [String: Route] = [:]
    private var routeTokens: [String: UUID] = [:]
    private var document: ProfileDocument?
    private var started = false
    private var observers: [NSObjectProtocol] = []
    private var preview: DispatchWorkItem?
    private struct Edit {
        let text: String
        let trim: Double
        let name: String
        let layout: ImpulseLayout?
    }
    @Published private var undoEdits: [Edit] = []
    @Published private var redoEdits: [Edit] = []
    private var editGroup: String?
    private var lastEdit = Date.distantPast
    private var originalSource: PlaybackSource?
    private let analysisQueue = DispatchQueue(label: "org.massiveeq.listening", qos: .userInitiated)
    private var curvePreview: DispatchWorkItem?
    private var curveRevision = 0
    private var fitToken: UUID?
    private var beforeFit: ProfileDocument?
    private var sleeping = false

    init(library: ProfileLibrary = ProfileLibrary(directory: ProfileLibrary.defaultDirectory)) {
        self.library = library
    }

    func start() {
        guard !started else { return }
        started = true
        perform {
            try reload()
            try openProfile(assignedID ?? state.profiles.first?.id)
            try applyAudio()
        }
        accountRequest("status")
        deviceMonitor.start(updated: { [weak self] in self?.updateDevices($0) }, jumped: { [weak self] key, level in
            guard let self, self.guardedOutputs.contains(key), self.blockedVolumes[key] != level else { return }
            self.blockedVolumes[key] = level
        })
        watchVolume()
        let workspace = NSWorkspace.shared.notificationCenter
        observers = [
            workspace.addObserver(forName: NSWorkspace.willSleepNotification, object: nil, queue: .main) {
                [weak self] _ in
                self?.setListeningTone(nil)
                self?.sleeping = true
                self?.cancelScheduledSync()
                self?.stopRoutes()
            },
            workspace.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) {
                [weak self] _ in
                self?.sleeping = false
                self?.resumeRoutes = true
                self?.deviceMonitor.refreshAfterWake()
                self?.scheduleSync(after: 0)
            },
            NotificationCenter.default.addObserver(
                forName: NSApplication.willTerminateNotification, object: nil, queue: .main
            ) { [weak self] _ in
                self?.stopRoutes()
                self?.retireDraft()
            },
        ]
    }

    deinit {
        syncTask?.cancel()
        for observer in observers {
            NSWorkspace.shared.notificationCenter.removeObserver(observer)
            NotificationCenter.default.removeObserver(observer)
        }
    }

    var selected: Profile? { state.profiles.first { $0.id == selectedID } }
    var assignedID: String? { output.flatMap { state.assignments[$0.key] } }
    var comparison: ComparisonBank? { output.flatMap { state.comparisonSets[$0.key] } }
    private var activeBank: ComparisonBank? { comparison.flatMap { $0.enabled ? $0 : nil } }
    private var selectedIsPlaying: Bool {
        guard let selectedID else { return false }
        return state.assignments.values.contains(selectedID)
            || state.comparisonSets.values.contains { $0.enabled && $0.profileIDs.contains(selectedID) }
    }
    var hasActiveProfile: Bool { assignedID != nil || activeBank != nil }
    var canStartTone: Bool {
        output != nil && hasActiveProfile && !state.globalBypass && !deviceBypassed
            && activeBank?.activeID != ComparisonBank.dry && !syncingLibrary && !sleeping
    }
    var maxToneFrequency: Double { min(20_000, floor(Double(output?.rate ?? 48_000) * 0.499)) }
    var canApplyToneCorrection: Bool { selected != nil && !invalidText && !syncingLibrary }
    var canHearStartingSound: Bool {
        guard let originalSource else { return false }
        return (originalSource.text != editingText || originalSource.trim != trim)
            && selectedID == assignedID && activeBank == nil && !deviceBypassed && !state.globalBypass
    }
    var deviceBypassed: Bool { output.map { state.bypassedDevices.contains($0.key) } ?? true }
    var outputFrequencyLimit: Double? { output.map { Double($0.rate) / 2 } }
    var inactiveBandCount: Int { bands.count { $0.enabled && bandExceedsOutputLimit($0) } }

    func bandExceedsOutputLimit(_ band: Band) -> Bool {
        outputFrequencyLimit.map { band.frequency >= $0 } ?? false
    }

    var selectedProfileIsAudible: Bool {
        guard let output, let selectedID, !state.globalBypass, !deviceBypassed else { return false }
        return routeStatus[output.key]?.profileID == selectedID
    }

    var outputStatus: String {
        guard let output else { return "No audio output" }
        if let route = routeStatus[output.key] {
            return route.error.map { route.text + ": " + $0 } ?? route.text
        }
        if state.globalBypass { return "Engine bypassed" }
        return hasActiveProfile ? audioState : "No profile assigned"
    }

    func confirmLeaving(in parent: NSWindow? = nil, _ completion: @escaping (Bool) -> Void) {
        guard dirty else { completion(true); return }
        guard !confirmingLeave else { completion(false); return }
        confirmingLeave = true
        let alert = NSAlert()
        alert.messageText = "Save changes to \(selected?.name ?? "this profile")?"
        alert.informativeText = invalidText
            ? "Correct the profile text before saving, or discard the changes."
            : "Save your edits to keep them in this profile."
        alert.addButton(withTitle: "Save").isEnabled = !invalidText
        alert.addButton(withTitle: "Discard").hasDestructiveAction = true
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
        let finish: (NSApplication.ModalResponse) -> Void = { [weak self] response in
            guard let self else { completion(false); return }
            self.confirmingLeave = false
            do {
                switch response {
                case .alertFirstButtonReturn: try self.save()
                case .alertSecondButtonReturn: try self.discard()
                default: completion(false); return
                }
                completion(true)
            } catch {
                self.report(error)
                completion(false)
            }
        }
        if let window = parent ?? NSApp.keyWindow ?? NSApp.mainWindow, window.attachedSheet == nil {
            alert.beginSheetModal(for: window, completionHandler: finish)
        } else {
            DispatchQueue.main.async { finish(alert.runModal()) }
        }
    }

    private var confirmingLeave = false

    private func changeProfile(_ change: @escaping () throws -> Void) {
        confirmLeaving { [weak self] proceed in
            guard let self, proceed else { return }
            self.perform {
                try change()
                try self.applyAudio()
            }
        }
    }

    func select(_ id: String?) {
        guard id != selectedID else { return }
        changeProfile { [weak self] in try self?.openProfile(id) }
    }

    func create() {
        changeProfile { [weak self] in
            guard let self else { return }
            let profile: Profile = try self.library.decode("create", ["name": "New profile"])
            try self.reload()
            try self.openProfile(profile.id)
            self.scheduleSync(after: 3)
        }
    }

    func importFile(_ url: URL) {
        changeProfile { [weak self] in
            guard let self else { return }
            let profile: Profile = try self.library.decode("import_file", ["path": url.path])
            try self.reload()
            try self.openProfile(profile.id)
            self.scheduleSync(after: 3)
        }
    }

    func removeSelected() {
        guard let selected else { return }
        changeProfile { [weak self] in
            guard let self else { return }
            try self.updateLibrary("delete", ["id": selected.id])
            try self.openProfile(self.assignedID ?? self.state.profiles.first?.id)
            self.scheduleSync(after: 3)
        }
    }

    func renameSelected(_ name: String) {
        let clean = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty, selected != nil, profileName != clean else { return }
        perform {
            recordEdit(group: nil)
            profileName = clean
            updateDirty()
        }
    }

    func saveChanges() {
        perform {
            try save()
            try followDeferredOutput()
        }
    }

    func revertChanges() {
        perform {
            try discard()
            try followDeferredOutput()
        }
    }

    func assign(_ id: String?) {
        guard let output else { return }
        perform { try setAssignment(output.key, id) }
    }

    func toggleEngine() {
        perform { try setEngine(enabled: state.globalBypass || audioState == "Audio unavailable") }
    }

    func setOutputFilters(_ enabled: Bool) {
        guard let output else { return }
        perform { try setFilters(output.key, enabled: enabled) }
    }

    func setLogin(_ enabled: Bool) {
        perform {
            if enabled { try SMAppService.mainApp.register() }
            else { try SMAppService.mainApp.unregister() }
            loginEnabled = SMAppService.mainApp.status == .enabled
        }
    }

    func addBand(frequency: Double = 1000, gain: Double = 0) {
        updateBands(group: nil) { $0.append(Band(frequency: frequency, gainDb: gain)) }
    }

    func editBand(_ index: Int, _ body: (inout Band) -> Void) {
        updateBands(group: "band-\(index)") { bands in
            guard bands.indices.contains(index) else { return }
            body(&bands[index])
        }
    }

    func removeBand(_ index: Int) {
        updateBands(group: nil) { bands in
            if bands.indices.contains(index) { bands.remove(at: index) }
        }
    }

    func replaceText(_ text: String) {
        guard let selected, text != textDraft, !syncingLibrary else { return }
        recordEdit(group: "text")
        perform { try openText(text, named: selected.name, trim: trim) }
    }

    private func openText(_ text: String, named name: String, trim: Double) throws {
        textDraft = text
        let document = try library.parse(text, name: name)
        if let diagnostics = document.fields["diagnostics"] as? [[String: Any]],
           let error = diagnostics.first(where: { $0["level"] as? String == "Error" }) {
            invalidText = true
            updateDirty()
            throw AudioError(error["message"] as? String ?? "This EQ text is invalid.")
        }
        try installEdit(document, text: text, trim: trim)
    }

    func setTone(bass: Bool, value: Double) {
        guard !invalidText, let document else { return }
        perform {
            let edited = try library.document(from: library.request(bass ? "set_bass" : "set_tilt", [
                "document": library.encode(document), "value": value,
            ]))
            recordEdit(group: bass ? "bass" : "tilt")
            try useDocument(edited)
        }
    }

    func setTrim(_ value: Double) {
        guard selected != nil, !invalidText, value.isFinite else { return }
        perform {
            let clamped = min(24, max(-24, value))
            guard clamped != trim else { return }
            recordEdit(group: "trim")
            trim = clamped
            updateDirty()
            updateAnalysis()
            if selectedIsPlaying { try applyAudio() }
        }
    }

    var impulseResponses: [ImpulseResponse] {
        guard let filters = document?.fields["convolutions"],
              let data = try? JSONSerialization.data(withJSONObject: filters) else { return [] }
        return (try? JSONDecoder().decode([ImpulseResponse].self, from: data)) ?? []
    }

    func setImpulseResponse(_ source: URL?, channels: BandChannel) throws {
        guard !syncingLibrary else { throw AudioError("Profile sync is in progress.") }
        guard let selected else { return }
        guard !invalidText else { throw AudioError("Correct the profile text before editing the impulse response.") }
        let scratch = try draft(for: selected.id)
        let _: Profile = try scratch.decode("put", [
            "id": selected.id, "name": profileName, "text": editingText, "trim_db": trim,
        ])
        let profile: Profile = try scratch.decode("set_stereo_convolution", [
            "id": selected.id, "path": source?.path as Any? ?? NSNull(), "channels": channels.rawValue,
        ])
        recordEdit(group: nil)
        let updated = try library.parse(profile.text, name: profile.name)
        try installEdit(updated, text: profile.text, trim: trim)
        impulseLayout = profile.impulseLayout
    }

    func setImpulseResponseChannels(_ channels: BandChannel) {
        guard !invalidText, impulseLayout == .perChannel, var document,
              var responses = document.fields["convolutions"] as? [[String: Any]], responses.count == 1,
              responses[0]["channels"] as? String != channels.rawValue else { return }
        perform {
            recordEdit(group: nil)
            responses[0]["channels"] = channels.rawValue
            document.fields["convolutions"] = responses
            try useDocument(document)
        }
    }

    var canFitBass: Bool {
        !invalidText && curves.measurement && curves.target
    }

    var hasImpulseResponse: Bool {
        !(document?.fields["convolutions"] as? [Any] ?? []).isEmpty
    }

    func setCurve(_ kind: CurveKind, url: URL?) {
        modifyCurves("set_curve", ["kind": kind.rawValue, "path": url?.path as Any? ?? NSNull()])
    }

    func setPlacement(_ url: URL?) {
        modifyCurves("placement", ["path": url?.path as Any? ?? NSNull()])
    }

    func adjustTarget(bass: Double, treble: Double) {
        modifyCurves("set_target_adjustment", ["adjustment": ["bass_db": bass, "treble_db": treble]])
    }

    func measurementTakes() throws -> MeasurementSet {
        guard let id = selectedID else { throw AudioError("Select a profile first.") }
        return try editingLibrary.decode("measurement_takes", ["id": id])
    }

    func readMeasurements(_ files: [URL]) throws -> [MeasurementTake] {
        try files.map { try library.decode("read_measurement", ["path": $0.path]) }
    }

    func setMeasurementTakes(_ set: MeasurementSet) {
        perform {
            guard let id = selectedID else { return }
            let encoded = try JSONSerialization.jsonObject(with: JSONEncoder().encode(set))
            try replaceCurves(with: draft(for: id).decode("set_measurement_takes", ["id": id, "set": encoded]))
        }
    }

    func fitBass() {
        guard canFitBass, let selected, let document, !fitting else { return }
        perform {
            let fields = try library.encode(document)
            let library = self.editingLibrary
            let rate = output?.rate ?? 48_000
            let trim = self.trim
            let token = UUID()
            fitToken = token
            fitting = true
            analysisQueue.async { [weak self] in
                let result = Result<BassFit, Error> {
                    try library.decode("fit_bass", [
                        "id": selected.id, "document": fields, "sample_rate": rate,
                        "trim_db": trim,
                    ])
                }
                DispatchQueue.main.async {
                    guard let self, self.fitToken == token else { return }
                    self.fitting = false
                    self.fitToken = nil
                    self.perform {
                        let fit = try result.get()
                        if !fit.filters.isEmpty {
                            var fitted = document
                            fitted.bands.append(contentsOf: fit.filters)
                            self.recordEdit(group: nil)
                            try self.useDocument(fitted)
                            self.beforeFit = document
                        }
                        self.fitSummary = fit
                    }
                }
            }
        }
    }

    func undoBassFit() {
        guard let beforeFit else { return }
        perform {
            recordEdit(group: nil)
            try useDocument(beforeFit)
            clearFit()
        }
    }

    var canUndo: Bool { !undoEdits.isEmpty }
    var canRedo: Bool { !redoEdits.isEmpty }

    func undoEdit() { restoreEdit(undo: true) }
    func redoEdit() { restoreEdit(undo: false) }
    func endEditGroup() { editGroup = nil }

    private func snapshot() -> Edit {
        Edit(text: textDraft, trim: trim, name: profileName, layout: impulseLayout)
    }

    private func recordEdit(group: String?) {
        let now = Date()
        if group == nil || group != editGroup || now.timeIntervalSince(lastEdit) > 0.45 {
            undoEdits.append(snapshot())
            if undoEdits.count > 150 { undoEdits.removeFirst() }
        }
        editGroup = group
        lastEdit = now
        if !redoEdits.isEmpty { redoEdits.removeAll() }
    }

    private func restoreEdit(undo: Bool) {
        perform {
            guard let selected, let edit = undo ? undoEdits.last : redoEdits.last else { return }
            let from = snapshot()
            if undo {
                undoEdits.removeLast()
                redoEdits.append(from)
            } else {
                redoEdits.removeLast()
                undoEdits.append(from)
            }
            endEditGroup()
            profileName = edit.name
            impulseLayout = edit.layout
            try openText(edit.text, named: selected.name, trim: edit.trim)
        }
    }

    private func useDocument(_ document: ProfileDocument) throws {
        try installEdit(document, trim: trim)
    }

    private func installEdit(_ document: ProfileDocument, text: String? = nil, trim: Double) throws {
        let serialized = try library.serializeEdit(document)
        let text = text ?? serialized.text
        preview?.cancel()
        preview = nil
        clearFit()
        self.document = document
        bands = document.bands
        if tone != serialized.tone { tone = serialized.tone }
        self.trim = trim
        editingText = text
        textDraft = text
        invalidText = false
        currentCanonicalText = serialized.text
        updateDirty()
        updateAnalysis()
        if selectedIsPlaying { try applyAudio() }
    }

    private var editingLibrary: ProfileLibrary { auxiliaryDraft ?? library }
    private var curvesEdited = false

    private func draft(for id: String) throws -> ProfileLibrary {
        if let auxiliaryDraft { return auxiliaryDraft }
        let scratch = try library.makeDraft(for: id)
        auxiliaryDraft = scratch
        return scratch
    }

    private func retireDraft() {
        auxiliaryDraft = nil
        curvesEdited = false
    }

    private func updateDirty() {
        let changed = selected.map {
            profileName != $0.name || abs(trim - $0.manualTrimDb) > 1e-9
                || pendingBands || invalidText || currentCanonicalText != savedCanonicalText || curvesEdited
        } ?? false
        let becameClean = dirty && !changed
        if dirty != changed { dirty = changed }
        if becameClean {
            scheduleSync(after: 3)
            if selectingOutputAfterEdit {
                DispatchQueue.main.async { [weak self] in
                    guard let self, !self.dirty else { return }
                    self.perform { try self.followDeferredOutput() }
                }
            }
        }
    }

    private func clearFit() {
        fitToken = nil
        if fitting { fitting = false }
        beforeFit = nil
        if fitSummary != nil { fitSummary = nil }
    }

    private func modifyCurves(_ operation: String, _ fields: [String: Any]) {
        perform {
            guard let id = selectedID else { return }
            var fields = fields
            fields["id"] = id
            try replaceCurves(with: draft(for: id).decode(operation, fields))
        }
    }

    private func replaceCurves(with overview: CurveOverview) throws {
        clearFit()
        curves = overview
        if let id = selectedID, let auxiliaryDraft {
            let saved = library.profileDirectory(id).appending(path: "curves").path
            let draft = auxiliaryDraft.profileDirectory(id).appending(path: "curves").path
            curvesEdited = !FileManager.default.contentsEqual(atPath: saved, andPath: draft)
        }
        updateDirty()
        overlay = nil
        updateAnalysis()
    }

    // Text consumers (including undo and export) can run before the debounce.
    private func flushBands() {
        guard pendingBands, let document else { return }
        pendingBands = false
        perform {
            let serialized = try library.serializeEdit(document)
            if tone != serialized.tone { tone = serialized.tone }
            textDraft = serialized.text
            editingText = serialized.text
            currentCanonicalText = serialized.text
            updateDirty()
        }
    }

    private func updateBands(group: String?, _ body: (inout [Band]) -> Void) {
        guard !syncingLibrary, !invalidText, var document else { return }
        body(&document.bands)
        guard bands != document.bands else { return }
        recordEdit(group: group)
        clearFit()
        do {
            self.document = document
            bands = document.bands
            pendingBands = true
            updateDirty()
            curvePreview?.cancel()
            curveRevision += 1
            preview?.cancel()
            let pending = DispatchWorkItem { [weak self] in
                self?.perform {
                    guard let self else { return }
                    self.flushBands()
                    self.updateAnalysis()
                    if self.selectedIsPlaying { try self.applyAudio() }
                }
            }
            preview = pending
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(55), execute: pending)
        }
    }

    private func save() throws {
        flushBands()
        guard dirty, let selected else { return }
        guard !invalidText else { throw AudioError("Correct the profile text before saving.") }
        let fields: [String: Any] = [
            "id": selected.id, "name": profileName, "text": editingText, "trim_db": trim,
        ]
        let saved: Profile = try editingLibrary.decode("put", fields)
        if let auxiliaryDraft {
            let _: Profile = try library.decode("commit_draft", [
                "id": selected.id, "directory": auxiliaryDraft.directory.path,
            ])
            retireDraft()
        }
        savedCanonicalText = currentCanonicalText
        try reload()
        profileName = saved.name
        impulseLayout = saved.impulseLayout
        updateAnalysis()
        if selectedIsPlaying { try applyAudio() }
        updateDirty()
        scheduleSync(after: 3)
    }

    private func discard() throws {
        guard dirty else { return }
        try openProfile(selectedID)
        try applyAudio()
        scheduleSync(after: 3)
    }

    private func followDeferredOutput() throws {
        guard selectingOutputAfterEdit else { return }
        selectingOutputAfterEdit = false
        if let assignedID, assignedID != selectedID {
            try openProfile(assignedID)
            try applyAudio()
        }
    }

    private func reload() throws { try updateLibrary("list") }

    private func updateLibrary(_ operation: String, _ fields: [String: Any] = [:]) throws {
        let loaded: LibraryState = try library.decode(operation, fields)
        if loaded.profiles != state.profiles {
            quickProfiles = try library.request("quick_profiles")
        }
        if loaded != state { state = loaded }
    }

    private func openProfile(_ id: String?) throws {
        preview?.cancel()
        preview = nil
        let profile = state.profiles.first { $0.id == id }
        let parsed = try profile.map { try library.parse($0.text, name: $0.name) }
        let serialized = try parsed.map(library.serializeEdit)
        let canonical = serialized?.text ?? ""
        let controls = serialized?.tone ?? ToneControls()
        let overview: CurveOverview = try profile.map { try library.decode("curves", ["id": $0.id]) }
            ?? CurveOverview()
        retireDraft()
        clearFit()
        undoEdits.removeAll()
        redoEdits.removeAll()
        endEditGroup()
        curves = overview
        overlay = nil
        selectedID = profile?.id
        profileName = profile?.name ?? ""
        impulseLayout = profile?.impulseLayout
        documentVersion += 1
        document = parsed
        bands = parsed?.bands ?? []
        tone = controls
        trim = profile?.manualTrimDb ?? 0
        editingText = profile?.text ?? ""
        textDraft = editingText
        savedCanonicalText = canonical
        currentCanonicalText = canonical
        invalidText = false
        dirty = false
        startingSound = nil
        originalSource = try profile.map { try playbackSource($0.id, draft: false) }
        hearingStartingSound = false
        updateAnalysis()
    }

    private func updateAnalysis() {
        curvePreview?.cancel()
        curveRevision += 1
        guard let selected else { points = nil; overlay = nil; return }
        let rate = output?.rate ?? 48_000
        let library = self.editingLibrary
        let text = editingText
        let trim = self.trim
        let needsOverlay = curves.measurement || curves.target || hasImpulseResponse

        let revision = curveRevision
        let work = DispatchWorkItem { [weak self] in
            let result = Result<(FrequencyResponse, CurveOverlay?), Error> {
                guard needsOverlay else {
                    return (try library.analyze(text, trim: trim, rate: rate), nil)
                }
                let preview: ListeningPreview = try library.decode("listening_preview", [
                    "id": selected.id, "text": text, "sample_rate": rate, "trim_db": trim,
                ])
                return (preview.analysis, preview.overlay)
            }
            DispatchQueue.main.async {
                guard let self, self.curveRevision == revision else { return }
                self.curvePreview = nil
                do {
                    let (response, overlay) = try result.get()
                    self.points = response
                    if overlay != nil || self.overlay != nil { self.overlay = overlay }
                } catch {
                    self.report(error)
                }
            }
        }
        curvePreview = work
        analysisQueue.async(execute: work)
    }

    func selectOutput(_ key: String?) {
        guard !syncingLibrary, selectedOutputKey != key else { return }
        let target = outputs.first { $0.key == key } ?? systemOutput ?? outputs.first
        let changesProfile = target.flatMap { state.assignments[$0.key] }.map { $0 != selectedID } ?? false
        let select = { [weak self] in
            guard let self else { return }
            self.selectedOutputKey = key
            self.updateOutputSelection(force: true)
        }
        if changesProfile { confirmLeaving { if $0 { select() } } }
        else { select() }
    }

    private func updateDevices(_ snapshot: OutputSnapshot) {
        if sleeping || syncingLibrary {
            pendingOutputs = snapshot
            return
        }
        pendingOutputs = nil
        let changed = snapshot.devices != outputs
        var activityChanged = false
        if snapshot.watchesPlayback == watchesPlayback {
            activityChanged = awaitingPlaybackActivity || snapshot.activeOutputs != activeOutputs
            activeOutputs = snapshot.activeOutputs
            awaitingPlaybackActivity = false
        }
        if snapshot.volume != deviceVolume { deviceVolume = snapshot.volume }
        systemOutput = snapshot.system
        if changed { outputs = snapshot.devices }
        let restart = resumeRoutes
        resumeRoutes = false
        updateOutputSelection(force: false, routesChanged: changed || restart || activityChanged)
    }

    private func updateOutputSelection(force: Bool, routesChanged: Bool = false) {
        let selected = outputs.first { $0.key == selectedOutputKey } ?? systemOutput ?? outputs.first
        let changed = selected != output
        guard force || changed || routesChanged else { return }
        if changed { setListeningTone(nil) }
        if changed {
            output = selected
            watchVolume()
        }
        perform {
            if (changed || force) && !dirty {
                selectingOutputAfterEdit = false
                let id = assignedID ?? selectedID ?? state.profiles.first?.id
                if id != selectedID { try openProfile(id) }
                else if changed { updateAnalysis() }
            } else if changed {
                selectingOutputAfterEdit = assignedID.map { $0 != selectedID } ?? false
                updateAnalysis()
            }
            try applyAudio()
        }
    }

    func changeOutputVolume(_ value: Double) {
        guard let output else { return }
        deviceMonitor.setVolume(value, on: output) { [weak self] result in
            if case .failure(let error) = result { self?.report(error) }
        }
    }

    func setVolumeGuard(_ enabled: Bool) {
        guard let output, deviceVolume[output.key] != nil, enabled != volumeGuardEnabled else { return }
        if enabled { guardedOutputs.insert(output.key) }
        else { guardedOutputs.remove(output.key); blockedVolumes[output.key] = nil }
        UserDefaults.standard.set(guardedOutputs.sorted(), forKey: "volumeGuardOutputs")
        watchVolume()
    }

    func setVolumeVisible(_ visible: Bool) {
        guard volumeVisible != visible else { return }
        volumeVisible = visible
        watchVolume()
    }

    private func watchVolume() {
        deviceMonitor.watchVolume(visible: volumeVisible ? output?.key : nil, guarded: guardedOutputs)
    }

    private func playbackSource(_ id: String, draft: Bool) throws -> PlaybackSource {
        guard let profile = state.profiles.first(where: { $0.id == id }) else {
            throw AudioError("The requested profile is unavailable.")
        }
        let editing = draft && dirty && selectedID == id
        return PlaybackSource(
            text: editing ? editingText : profile.text,
            directory: (editing ? editingLibrary : library).profileDirectory(id).path,
            trim: editing ? trim : profile.manualTrimDb,
            syncBase: profile.syncBase,
            draftDirectory: editing ? auxiliaryDraft?.draftDirectory : nil
        )
    }

    private func bankPlayback(_ bank: ComparisonBank, bypassed: Bool) throws -> PlaybackPlan {
        let ids = bank.profileIDs.filter { $0 != ComparisonBank.dry }
        let sources = try ids.map { try playbackSource($0, draft: true) }
        return PlaybackPlan(sources: sources, active: bypassed ? nil : ids.firstIndex(of: bank.activeID),
                            matched: true)
    }

    private func plannedRoute(_ device: OutputDevice) throws -> PlaybackPlan? {
        guard !sleeping, !state.globalBypass else { return nil }
        let bypassed = state.bypassedDevices.contains(device.key)
        if let bank = state.comparisonSets[device.key], bank.enabled {
            return try bankPlayback(bank, bypassed: bypassed)
        }
        guard let id = state.assignments[device.key] else { return nil }
        let source = try playbackSource(id, draft: true)
        if device.key == output?.key, let startingSound, canHearStartingSound {
            return PlaybackPlan(sources: [source, startingSound],
                                active: hearingStartingSound ? 1 : 0, matched: true)
        }
        return PlaybackPlan(sources: [source], active: bypassed ? nil : 0)
    }

    private func updateRouteStatus(_ status: RouteStatus?, for key: String) {
        if routeStatus[key] != status { routeStatus[key] = status }
    }

    private func stopRoutes() {
        for driver in drivers.values { driver.stop() }
        drivers.removeAll()
        routeRequests.removeAll()
        routeTokens.removeAll()
        if !routeStatus.isEmpty { routeStatus.removeAll() }
    }

    private func applyAudio() throws {
        let watch = !state.globalBypass && (!state.assignments.isEmpty || state.comparisonSets.values.contains { $0.enabled })
        if watch != watchesPlayback {
            watchesPlayback = watch
            awaitingPlaybackActivity = watch
            activeOutputs = nil
            deviceMonitor.watchPlayback(watch)
        }
        let connected = Set(outputs.map(\.key))
        for key in drivers.keys.filter({ !connected.contains($0) }) {
            drivers.removeValue(forKey: key)?.stop()
            routeTokens[key] = nil
            routeRequests[key] = nil
            updateRouteStatus(nil, for: key)
        }
        for device in outputs {
            let key = device.key
            let playback = try plannedRoute(device)
            if playback?.active == nil && key == output?.key && tonePlaying { setListeningTone(nil) }
            let shouldRun = toneRouteKey == key
                || (!awaitingPlaybackActivity && activeOutputs?.contains(device.object) != false)
            guard let playback, shouldRun else {
                drivers.removeValue(forKey: key)?.stop()
                routeTokens[key] = nil
                routeRequests[key] = nil
                let status = playback.map { _ in RouteStatus(text: "Waiting for playback", playing: false) }
                updateRouteStatus(status, for: key)
                continue
            }
            let bank = state.comparisonSets[key]
            let audibleID = playback.active == nil ? nil
                : bank?.enabled == true ? bank?.activeID : state.assignments[key]
            let route = Route(output: device, playback: playback, profileID: audibleID)
            guard route != routeRequests[key] else { continue }
            routeRequests[key] = route
            let driver = drivers[key] ?? AudioDriver()
            drivers[key] = driver
            let token = UUID()
            routeTokens[key] = token
            if routeStatus[key]?.playing != true {
                updateRouteStatus(RouteStatus(text: "Starting EQ…", playing: false), for: key)
            }
            driver.apply(output: device, profile: playback) { [weak self] result in
                guard let self, self.routeTokens[key] == token else { return }
                switch result {
                case .off:
                    self.updateRouteStatus(nil, for: key)
                case .playing:
                    self.updateRouteStatus(RouteStatus(
                        text: playback.active == nil ? "Level-matched dry playback" : "EQ active",
                        playing: true, profileID: route.profileID
                    ), for: key)
                case .retained(let error):
                    if var retained = self.routeStatus[key] {
                        retained.error = error
                        self.updateRouteStatus(retained, for: key)
                    }
                    self.routeRequests[key] = nil
                    if key == self.output?.key { self.message = error }
                case .failed(let error):
                    self.updateRouteStatus(RouteStatus(text: "Audio unavailable", playing: false, error: error), for: key)
                    self.routeRequests[key] = nil
                    if key == self.output?.key {
                        if self.toneRouteKey == key {
                            self.toneRevision += 1
                            self.sweepStop?.cancel()
                            self.toneRelease?.cancel()
                            self.toneRouteKey = nil
                            self.tonePlaying = false
                            self.listeningTone = nil
                            self.toneCursor = false
                        }
                        self.message = error
                    }
                }
            }
        }
    }

    func configureComparison(_ ids: [String]) {
        perform {
            guard let first = ids.first else { return }
            let active = comparison.flatMap { ids.contains($0.activeID) ? $0.activeID : nil } ?? first
            try setComparison(ComparisonBank(profileIDs: ids, activeID: active, enabled: true))
        }
    }

    func selectComparison(_ id: String) {
        perform {
            guard let output else { return }
            try selectComparisonCandidate(id, on: output)
        }
    }

    func endComparison() {
        perform {
            guard var bank = comparison else { return }
            bank.enabled = false
            try setComparison(bank)
        }
    }

    func auditionStartingSound(_ enabled: Bool) {
        perform {
            guard canHearStartingSound, let assignedID, let output, let originalSource else { return }
            let startingSound = originalSource
            let current = try playbackSource(assignedID, draft: true)
            try PlaybackPlan(sources: [current, startingSound], active: 0, matched: true).validate(rate: output.rate)
            self.startingSound = startingSound
            hearingStartingSound = enabled
            try applyAudio()
        }
    }

    private func selectComparisonCandidate(_ id: String, on device: OutputDevice) throws {
        guard var bank = state.comparisonSets[device.key], bank.profileIDs.contains(id) else {
            throw AudioError("The requested candidate is not in the comparison bank.")
        }
        bank.activeID = id
        bank.enabled = true
        try setComparison(bank, on: device)
    }

    private func setComparison(_ bank: ComparisonBank, on device: OutputDevice? = nil) throws {
        guard let device = device ?? output else { return }
        if bank.enabled {
            try bankPlayback(bank, bypassed: false).validate(rate: device.rate)
        }
        let data = try JSONEncoder().encode(bank)
        try updateLibrary("set_comparison", [
            "device": device.key, "bank": JSONSerialization.jsonObject(with: data),
        ])
        try applyAudio()
    }

    private func setEngine(enabled: Bool) throws {
        try updateLibrary("set_global_bypass", ["bypassed": !enabled])
        try applyAudio()
    }

    private func setFilters(_ device: String, enabled: Bool) throws {
        try updateLibrary("set_bypass", ["device": device, "bypassed": !enabled])
        try applyAudio()
    }

    private func setAssignment(_ device: String, _ id: String?) throws {
        try updateLibrary("assign", ["device": device, "profile": id as Any? ?? NSNull()])
        try applyAudio()
    }

    func setListeningTone(_ requested: ListeningTone?) {
        var tone = requested
        if let frequency = tone?.frequency { tone?.frequency = min(maxToneFrequency, max(20, frequency)) }
        guard tone == nil || canStartTone else { return }
        guard tone != listeningTone else { return }
        sweepStop?.cancel()
        sweepStop = nil
        toneRelease?.cancel()
        toneRelease = nil
        toneRevision += 1
        let request = toneRevision
        let key: String?
        if let tone {
            key = output?.key
            let startsRoute = key != toneRouteKey || key.flatMap { drivers[$0] } == nil
            toneRouteKey = key
            let startsCursor = !tonePlaying && tone.sweep == nil
            listeningTone = tone
            if tone.sweep != nil { setToneCursor(false) }
            else if startsCursor { setToneCursor(true) }
            if !tonePlaying { tonePlaying = true }
            if startsRoute {
                do { try applyAudio() }
                catch { finishTone(); report(error); return }
            }
        } else {
            key = toneRouteKey
            if tonePlaying { tonePlaying = false }
            if listeningTone != nil { listeningTone = nil }
            setToneCursor(false)
        }
        guard let key, let driver = drivers[key] else { finishTone(); return }
        driver.setTone(tone) { [weak self] result in
            guard let self, self.toneRevision == request else { return }
            switch result {
            case .failure(let error):
                self.finishTone()
                self.report(error)
            case .success:
                if tone == nil {
                    // Give the generator its normal fade before closing an idle route.
                    let release = DispatchWorkItem { [weak self] in self?.finishTone() }
                    self.toneRelease = release
                    DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(150), execute: release)
                } else if let sweep = tone?.sweep {
                    let duration = log2(self.maxToneFrequency / sweep.start) / sweep.octavesPerSecond
                    let elapsed = ProcessInfo.processInfo.systemUptime - sweep.startedAt
                    let stop = DispatchWorkItem { [weak self] in self?.setListeningTone(nil) }
                    self.sweepStop = stop
                    DispatchQueue.main.asyncAfter(deadline: .now() + max(0.1, duration - elapsed), execute: stop)
                }
            }
        }
    }

    func setToneCursor(_ enabled: Bool) {
        let active = enabled && listeningTone?.sweep == nil && listeningTone != nil
        if toneCursor != active { toneCursor = active }
    }

    func moveListeningTone(to frequency: Double) {
        guard toneCursor, var tone = listeningTone else { return }
        let next = min(maxToneFrequency, max(20, frequency.rounded()))
        guard tone.frequency != next else { return }
        tone.frequency = next
        setListeningTone(tone)
    }

    func applyToneCorrection(_ tone: ListeningTone, at frequency: Double, delta: Double) -> Bool {
        guard canApplyToneCorrection, tone.canCorrect, let document else { return false }
        var capped = false
        perform {
            let result = try library.request("tone_correction", [
                "document": library.encode(document), "frequency": frequency,
                "channels": tone.channel.rawValue, "octave": tone.signal == .pink && tone.band == .octave,
                "delta_db": delta,
            ])
            guard let response = try JSONSerialization.jsonObject(with: result) as? [String: Any] else {
                throw AudioError("The tone correction could not be read.")
            }
            capped = response["capped"] as? Bool ?? false
            if let adjusted = response["document"] as? [String: Any] {
                let edited = try library.document(from: JSONSerialization.data(withJSONObject: adjusted))
                recordEdit(group: nil)
                try useDocument(edited)
            }
        }
        return capped
    }

    private func finishTone() {
        if tonePlaying { tonePlaying = false }
        if listeningTone != nil { listeningTone = nil }
        setToneCursor(false)
        guard toneRouteKey != nil else { return }
        toneRouteKey = nil
        toneRelease = nil
        do { try applyAudio() }
        catch { report(error) }
    }

    var syncDeviceName: String { Host.current().localizedName ?? "Mac" }

    func sendSignInCode(to email: String) {
        accountRequest("start_sign_in", ["email": email]) { [weak self] in
            self?.pendingSignInEmail = email
        }
    }

    func clearSignInCode() {
        pendingSignInEmail = nil
        accountError = nil
    }

    func verifySignInCode(_ code: String) {
        guard let email = pendingSignInEmail else { return }
        accountRequest("finish_sign_in", ["email": email, "code": code, "device": syncDeviceName]) { [weak self] in
            self?.clearSignInCode()
            self?.syncProfiles()
        }
    }

    private func cancelScheduledSync() {
        syncTask?.cancel()
        syncTask = nil
        syncDeadline = nil
    }

    private func scheduleSync(after delay: TimeInterval) {
        guard started, syncStatus.signedIn, !sleeping else { cancelScheduledSync(); return }
        let deadline = Date().addingTimeInterval(delay)
        if let syncDeadline, syncDeadline <= deadline { return }
        cancelScheduledSync()
        syncDeadline = deadline
        let task = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.syncTask = nil
            self.syncDeadline = nil
            if self.dirty { return }
            if self.accountBusy || self.fitting {
                self.scheduleSync(after: 60)
            } else {
                self.syncProfiles()
            }
        }
        syncTask = task
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: task)
    }

    func syncProfiles() {
        guard syncStatus.signedIn, !accountBusy, !fitting else { return }
        guard !dirty else {
            accountError = "Save or discard the current edits before syncing."
            return
        }
        accountRequest("sync", ["device": syncDeviceName])
    }

    func accountRequest(_ operation: String, _ fields: [String: Any] = [:], completed: (() -> Void)? = nil) {
        guard !accountBusy else { return }
        let sync = operation == "sync"
        guard !sync || !dirty else { return }
        let library = self.library
        accountBusy = true
        if sync {
            syncingLibrary = true
            cancelScheduledSync()
            curvePreview?.cancel()
            curveRevision += 1
        }
        accountError = nil
        accountQueue.async { [weak self] in
            let result = Result { () -> Bool in
                let response = try library.request(operation, fields, sync: true)
                return sync ? try JSONDecoder().decode(SyncResult.self, from: response).changed : false
            }
            let status = try? JSONDecoder().decode(
                SyncStatus.self, from: library.request("status", sync: true)
            )
            DispatchQueue.main.async {
                guard let self else { return }
                self.accountBusy = false
                if sync { self.syncingLibrary = false }
                if let status, self.syncStatus != status { self.syncStatus = status }
                if sync {
                    if case .success = result {
                        self.syncBackoff = AppModel.syncFirstBackoff
                        self.scheduleSync(after: AppModel.syncInterval)
                    } else {
                        self.scheduleSync(after: self.syncBackoff)
                        self.syncBackoff = min(self.syncBackoff * 2, AppModel.syncMaxBackoff)
                    }
                    self.perform {
                        if (try? result.get()) == false {
                            self.updateAnalysis()
                            return
                        }
                        try self.reload()
                        let id = self.selectedID.flatMap { old in
                            self.state.profiles.contains { $0.id == old } ? old : nil
                        }
                        try self.openProfile(id ?? self.assignedID ?? self.state.profiles.first?.id)
                        try self.applyAudio()
                    }
                }
                if let pending = self.pendingOutputs { self.updateDevices(pending) }
                if operation == "status" { self.scheduleSync(after: 0) }
                if !self.syncStatus.signedIn { self.cancelScheduledSync() }
                switch result {
                case .success: completed?()
                case .failure(let error): self.accountError = error.localizedDescription
                }
            }
        }
    }

    func report(_ error: Error) {
        message = error.localizedDescription
    }

    func perform(_ action: () throws -> Void) {
        guard !syncingLibrary else { return }
        do {
            if message != nil { message = nil }
            try action()
        } catch {
            message = error.localizedDescription
        }
    }

    func command(_ arguments: [String]) throws -> Data {
        if syncingLibrary && arguments != ["status"] {
            throw AudioError("Profile sync is in progress. Try again when it finishes.")
        }
        switch arguments.first {
        case "status" where arguments.count == 1:
            return try status()
        case "engine" where arguments.count == 2:
            try setEngine(enabled: try onOff(arguments[1]))
        case "filters" where arguments.count == 3:
            try setFilters(arguments[1], enabled: try onOff(arguments[2]))
        case "assign" where arguments.count == 3:
            try setAssignment(arguments[1], arguments[2])
        case "unassign" where arguments.count == 2:
            try setAssignment(arguments[1], nil)
        case "compare" where arguments.count == 3:
            guard let device = outputs.first(where: { $0.key == arguments[1] }) else {
                throw AudioError("The requested output is disconnected.")
            }
            try selectComparisonCandidate(arguments[2], on: device)
        case "set-filter" where arguments.count == 6:
            try setFilter(arguments)
        default:
            throw AudioError("""
                Usage:
                  massiveeqctl status [--watch]
                  massiveeqctl engine <on|off>
                  massiveeqctl filters <device-key> <on|off>
                  massiveeqctl assign <device-key> <profile-id>
                  massiveeqctl unassign <device-key>
                  massiveeqctl compare <device-key> <profile-id>
                  massiveeqctl set-filter <profile-id> <index> <frequency-hz> <gain-db> <q>
                """)
        }
        return Data("{\"ok\":true}".utf8)
    }

    private func status() throws -> Data {
        let outputFields: [[String: Any]] = try outputs.map { device in
            let comparison: Any = try state.comparisonSets[device.key].map {
                try JSONSerialization.jsonObject(with: JSONEncoder().encode($0))
            } ?? NSNull()
            return [
                "key": device.key, "node_name": device.uid, "description": device.name, "connected": true,
                "sample_rate": device.rate, "assigned_profile_id": state.assignments[device.key] as Any? ?? NSNull(),
                "bypassed": state.bypassedDevices.contains(device.key), "comparison": comparison,
            ]
        }
        let profiles = try JSONSerialization.jsonObject(with: quickProfiles)
        let active = routeStatus.values.contains { $0.playing }
        let failure = routeStatus.values.first { $0.error != nil }?.error
        let failed = failure != nil && !active
        let status = failed ? "unavailable" : state.globalBypass ? "engine_off" : active ? "active" : "idle"
        return try JSONSerialization.data(withJSONObject: [
            "schema_version": 1, "online": true, "state": status, "global_bypass": state.globalBypass,
            "outputs": outputFields, "profiles": profiles,
            "error": (failed ? failure : nil) as Any? ?? NSNull(),
        ], options: [.sortedKeys])
    }

    private func setFilter(_ arguments: [String]) throws {
        guard let index = Int(arguments[2]), index >= 0,
              let frequency = Double(arguments[3]), (20...20_000).contains(frequency),
              let gain = Double(arguments[4]), (-60...60).contains(gain),
              let q = Double(arguments[5]), (0.01...1000).contains(q) else {
            throw AudioError("Use a nonnegative filter index, 20 to 20,000 Hz, −60 to 60 dB, and Q from 0.01 to 1,000.")
        }
        if selectedID == arguments[1], dirty {
            throw AudioError("Save or discard the open profile's edits before changing it from the command line.")
        }
        guard let profile = state.profiles.first(where: { $0.id == arguments[1] }) else {
            throw AudioError("The requested profile was not found.")
        }
        var document = try library.parse(profile.text, name: profile.name)
        guard document.bands.indices.contains(index) else { throw AudioError("The filter index was not found.") }
        document.bands[index].frequency = frequency
        document.bands[index].gainDb = gain
        document.bands[index].q = q
        document.bands[index].bandwidth = nil
        let _: Profile = try library.decode("put", [
            "id": profile.id, "name": profile.name, "text": library.serialize(document),
            "trim_db": profile.manualTrimDb,
        ])
        try reload()
        if selectedID == profile.id { try openProfile(profile.id) }
        // The profile can be playing on an output other than the default one;
        // outputs whose route is unchanged are left alone.
        try applyAudio()
    }

    private func onOff(_ value: String) throws -> Bool {
        switch value {
        case "on": true
        case "off": false
        default: throw AudioError("Use 'on' or 'off'.")
        }
    }
}
