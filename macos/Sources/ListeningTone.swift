import SwiftUI

struct ListeningTone: Codable, Equatable {
    enum Signal: String, Codable, CaseIterable {
        case sine, pink
        var title: String { self == .sine ? "Sine" : "Pink Noise" }
    }
    enum Band: String, Codable, CaseIterable {
        case full, octave, third
        var title: String {
            switch self {
            case .full: "Full"
            case .octave: "Octave"
            case .third: "⅓ Octave"
            }
        }
    }
    enum Ears: String, Codable, CaseIterable { case left, both, right }
    struct Sweep: Codable, Equatable {
        let start: Double
        let octavesPerSecond: Double
        let id: UInt32
        var startedAt = ProcessInfo.processInfo.systemUptime
        enum CodingKeys: String, CodingKey {
            case start, id, octavesPerSecond = "octaves_per_second"
        }
    }

    var signal = Signal.sine
    var band = Band.third
    var ears = Ears.both
    var frequency = 1000.0
    var levelDb = -36.0
    var sweep: Sweep?
    var maxLevel: Double { signal == .sine ? -12 : -22 }
    var canCorrect: Bool { signal == .sine || band != .full }
    var channel: BandChannel {
        switch ears {
        case .left: .Left
        case .both: .All
        case .right: .Right
        }
    }

    func currentFrequency(limit: Double) -> Double {
        guard let sweep else { return min(limit, frequency) }
        let elapsed = max(0, ProcessInfo.processInfo.systemUptime - sweep.startedAt)
        return min(limit, sweep.start * pow(2, elapsed * sweep.octavesPerSecond))
    }

    enum CodingKeys: String, CodingKey {
        case signal, band, ears, frequency, sweep, levelDb = "level_db"
    }
}

struct ToneCommands: View {
    @ObservedObject var model: AppModel
    @State private var showing = false
    @State private var settings = ListeningTone()
    @State private var sweepID: UInt32 = 0
    @State private var sweepSeconds = 30
    @State private var boostCapped = false

    private var tone: ListeningTone { model.listeningTone ?? settings }
    private var sweeping: Bool { tone.sweep != nil }
    private var toneFrequency: Double { tone.currentFrequency(limit: model.maxToneFrequency) }

    var body: some View {
        HStack(spacing: 0) {
            Button(action: togglePlayback) {
                Label("TONE GEN", systemImage: model.tonePlaying ? "stop.fill" : "speaker.wave.2")
                    .fixedSize()
            }
            .buttonStyle(InstrumentButton(active: model.tonePlaying, signal: Display.red, flat: true, caps: true))
            .disabled(!model.canStartTone && !model.tonePlaying)
            .accessibilityLabel(model.tonePlaying ? "Stop test tone" : "Play test tone")
            .help(model.tonePlaying ? "Stop tone" : "Play a test tone on this output")
            Rectangle().fill(Display.edge).frame(width: 1, height: 17)
            Button { showing.toggle() } label: {
                Image(systemName: "chevron.up").font(.system(size: 10, weight: .semibold))
            }
            .buttonStyle(InstrumentButton(active: showing, flat: true))
            .accessibilityLabel("Tone generator settings")
            .help("Sweep, signal, and corrections")
            .popover(isPresented: $showing, arrowEdge: .top) {
                EditorPopover(title: "Tone generator", width: 370) {
                    sweepControls
                    signalControls
                    levelControls
                    correctionControls
                }
            }
        }
        .background(RoundedRectangle(cornerRadius: 4).strokeBorder(Display.edge))
        .onChange(of: model.listeningTone) { previous, current in
            if current == nil, var previous {
                previous.frequency = previous.currentFrequency(limit: model.maxToneFrequency)
                previous.sweep = nil
                settings = previous
            }
        }
        .onChange(of: tone.frequency) { boostCapped = false }
    }

    private var sweepControls: some View {
        HStack(spacing: 6) {
            Button("Sweep", action: toggleSweep)
                .buttonStyle(InstrumentButton(active: sweeping, inverted: sweeping))
                .disabled(!model.canStartTone)
            Menu {
                ForEach([15, 30, 60], id: \.self) { seconds in
                    Button("\(seconds) s") {
                        sweepSeconds = seconds
                        if sweeping { startSweep() }
                    }
                }
            } label: { Text("\(sweepSeconds) s").monospacedDigit() }
                .menuStyle(.borderlessButton)
                .fixedSize()
                .accessibilityLabel("Sweep duration")
            Spacer(minLength: 4)
            Button("Tone cursor") {
                model.setToneCursor(!model.toneCursor)
                if model.toneCursor { showing = false }
            }
            .buttonStyle(InstrumentButton(active: model.toneCursor, inverted: model.toneCursor))
            .disabled(!model.tonePlaying || sweeping)
            .help("Drag on the graph to move the tone. Turn off to edit bands.")
        }
    }

    private var signalControls: some View {
        EditorMenuSection(caption: "Signal") {
            choices(ListeningTone.Signal.allCases, title: { $0.title }, selected: tone.signal) { value in
                update {
                    $0.signal = value
                    if value == .pink { $0.sweep = nil }
                }
            }
            if tone.signal == .pink {
                choices(ListeningTone.Band.allCases, title: { $0.title }, selected: tone.band) { value in
                    update { $0.band = value }
                }
            }
            choices(ListeningTone.Ears.allCases, title: { $0.rawValue.capitalized }, selected: tone.ears) { value in
                update { $0.ears = value }
            }
        }
    }

    private func choices<Value: Hashable>(
        _ values: [Value], title: @escaping (Value) -> String, selected: Value, action: @escaping (Value) -> Void
    ) -> some View {
        EditorSegments(values: values, selection: Binding(get: { selected }, set: action), title: title)
    }

    private var levelControls: some View {
        EditorMenuSection(caption: "Frequency and level") {
            TimelineView(.animation(minimumInterval: 1.0 / 30, paused: !sweeping)) { _ in
                HStack(alignment: .firstTextBaseline) {
                    Text(toneFrequency.formatted(.number.precision(.fractionLength(0))) + " Hz")
                        .foregroundStyle(Display.frequency)
                    Spacer()
                    Text("\(Int(tone.levelDb)) dBFS")
                }
                .font(.system(size: 20, weight: .light)).monospacedDigit()
                Slider(value: Binding(
                    get: { log(toneFrequency / 20) / log(model.maxToneFrequency / 20) },
                    set: { position in update { $0.frequency = (20 * pow(model.maxToneFrequency / 20, position)).rounded() } }
                ), in: 0...1, step: 0.001)
                .accessibilityLabel("Tone frequency")
                .disabled(sweeping)
            }
            Slider(value: Binding(get: { tone.levelDb }, set: { value in update { $0.levelDb = value } }),
                   in: -60...tone.maxLevel, step: 1)
                .accessibilityLabel("Tone level")
        }
    }

    private var correctionControls: some View {
        EditorMenuSection(caption: "Adjust at tone frequency") {
            HStack(spacing: 6) {
                ForEach([-3, -1, 1, 3], id: \.self) { delta in
                    Button(delta.formatted(.number.sign(strategy: .always())) + " dB") {
                        boostCapped = model.applyToneCorrection(tone, at: toneFrequency, delta: Double(delta))
                    }
                    .buttonStyle(EditorMenuAction())
                }
            }
            .disabled(!tone.canCorrect || sweeping || !model.canApplyToneCorrection)
            if boostCapped { EditorMenuHelp("By-ear boost limit reached at this frequency.") }
            else if !tone.canCorrect { EditorMenuHelp("Choose sine or a noise band to place a correction.") }
            if let error = model.message {
                Text(error).foregroundStyle(Display.red).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func togglePlayback() {
        if model.tonePlaying {
            model.setListeningTone(nil)
        } else {
            showing = false
            model.setListeningTone(settings)
        }
    }

    private func update(_ edit: (inout ListeningTone) -> Void) {
        var next = tone
        next.frequency = toneFrequency
        edit(&next)
        next.levelDb = min(next.levelDb, next.maxLevel)
        settings = next
        settings.sweep = nil
        if model.tonePlaying { model.setListeningTone(next) }
    }

    private func toggleSweep() {
        if sweeping {
            update { $0.sweep = nil }
        } else {
            startSweep()
        }
    }

    private func startSweep() {
        var next = tone
        next.signal = .sine
        next.frequency = toneFrequency >= model.maxToneFrequency ? 20 : toneFrequency
        sweepID &+= 1
        next.sweep = ListeningTone.Sweep(start: next.frequency,
                                        octavesPerSecond: log2(1000) / Double(sweepSeconds), id: sweepID)
        model.setListeningTone(next)
    }
}
