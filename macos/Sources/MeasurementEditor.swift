import SwiftUI

struct CurveCommands: View {
    @ObservedObject var model: AppModel
    @Binding var showingCurves: Bool
    @State private var showPopover = false
    @State private var measurementDraft: MeasurementSet?

    var body: some View {
        Button { showPopover.toggle() } label: {
            GraphMenuLabel(title: "TARGET")
        }
        .buttonStyle(InstrumentButton(active: showPopover || loaded, caps: true))
        .background(Display.surface, in: RoundedRectangle(cornerRadius: 4))
        .accessibilityLabel("Target and measurement")
        .help("Load and compare target and measurement curves")
        .popover(isPresented: $showPopover, arrowEdge: .bottom) { curvePopover }
        .sheet(isPresented: Binding(get: { measurementDraft != nil }, set: {
            if !$0 { measurementDraft = nil }
        })) {
            if let draft = measurementDraft {
                MeasurementTakesEditor(model: model, set: draft) {
                    measurementDraft = nil
                }
            }
        }
    }

    private var loaded: Bool { model.curves.measurement || model.curves.target }

    private var curvePopover: some View {
        EditorPopover(title: "Target & measurement", width: 350) {
            EditorMenuSection(caption: "Target") {
                curveRow(.target, loaded: model.curves.target, name: model.curves.targetName)
                if model.curves.target {
                    Stepper(value: targetGain(bass: true), in: -12...12, step: 0.5) {
                        targetValue("Target bass", value: model.curves.bassDb)
                    }
                    Stepper(value: targetGain(bass: false), in: -12...12, step: 0.5) {
                        targetValue("Target treble", value: model.curves.trebleDb)
                    }
                }
            }
            EditorMenuSection(caption: "Measurement") {
                curveRow(.measurement, loaded: model.curves.measurement, name: model.curves.measurementName)
                HStack(spacing: 8) {
                    Button("Measurement takes…") {
                        model.perform {
                            measurementDraft = try model.measurementTakes()
                            showPopover = false
                        }
                    }.buttonStyle(EditorMenuAction())
                    if model.curves.measurement && !model.curves.usesTakes {
                        Button("Add placement…") { openCurveFile { model.setPlacement($0) } }
                            .buttonStyle(EditorMenuAction())
                    }
                }
                if model.curves.placements > 0 {
                    Button("Clear placements") { model.setPlacement(nil) }
                        .buttonStyle(EditorMenuAction())
                }
            }
            if loaded {
                EditorMenuSection(caption: "Graph") {
                    Toggle("Show on graph", isOn: $showingCurves).toggleStyle(.switch).controlSize(.small)
                    if !model.curves.context.isEmpty {
                        DisclosureGroup("Details") { EditorMenuHelp(model.curves.context).padding(.top, 5) }
                    }
                    if model.canFitBass {
                        Button(model.fitting ? "Fitting…" : "Fit bass to target") {
                            showingCurves = true
                            showPopover = false
                            model.fitBass()
                        }
                        .buttonStyle(EditorMenuAction(primary: true))
                        .disabled(model.fitting)
                        .help("Add up to four EQ bands below 1 kHz")
                    }
                }
            }
        }
    }

    private func curveRow(_ kind: CurveKind, loaded: Bool, name: String?) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(curveStatus(kind, loaded: loaded, name: name))
                .lineLimit(1)
                .foregroundStyle(loaded ? Display.ink : Display.dim)
            HStack(spacing: 8) {
                Button(loaded ? "Replace…" : "Choose file…") {
                    openCurveFile { url in
                        model.setCurve(kind, url: url)
                        if model.message == nil { showingCurves = true }
                    }
                }
                .buttonStyle(EditorMenuAction(primary: true))
                .accessibilityLabel(loaded ? "Replace \(kind.rawValue)" : "Import \(kind.rawValue)")
                if loaded {
                    Button("Clear") { model.setCurve(kind, url: nil) }
                        .buttonStyle(EditorMenuAction())
                        .accessibilityLabel("Clear \(kind.rawValue)")
                }
            }
        }
    }

    private func curveStatus(_ kind: CurveKind, loaded: Bool, name: String?) -> String {
        guard loaded else { return "None loaded" }
        if let name { return name }
        if kind == .target { return model.curves.targetRange ? "Target range" : "Target line" }
        if model.curves.perEar { return "Left and right" }
        return model.curves.placements > 0 ? "\(model.curves.placements + 1) placements" : "Loaded"
    }

    private func targetGain(bass: Bool) -> Binding<Double> {
        Binding {
            bass ? model.curves.bassDb : model.curves.trebleDb
        } set: { value in
            model.adjustTarget(
                bass: bass ? value : model.curves.bassDb,
                treble: bass ? model.curves.trebleDb : value
            )
        }
    }

    private func targetValue(_ description: String, value: Double) -> some View {
        HStack {
            Text(description)
            Spacer()
            Text(value, format: .number.precision(.fractionLength(1)).sign(strategy: .always()))
                .monospacedDigit()
            Text("dB").foregroundStyle(.secondary)
        }
    }

    private func openCurveFile(_ action: (URL) -> Void) {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = false
        if panel.runModal() == .OK, let file = panel.url { action(file) }
    }
}

private struct MeasurementTakesEditor: View {
    @ObservedObject var model: AppModel
    @State var set: MeasurementSet
    let close: () -> Void
    @State private var error: String?

    var body: some View {
        EditorPopover(title: "Measurement takes", width: 500) {
            EditorMenuSection(caption: "Files") {
                if set.takes.isEmpty {
                    EditorMenuHelp("Add measurement files, then assign each take to the ear it measures.")
                } else {
                    takeList
                }
            }
            if !set.takes.isEmpty {
                EditorMenuSection(caption: "Plot") {
                    EditorSegments(values: MeasurementOutput.allCases, selection: $set.output, title: \.title)
                    Toggle("Level-match takes", isOn: $set.alignTakes)
                        .toggleStyle(.switch).controlSize(.small)
                }
            }
            if let error {
                Text(error).foregroundStyle(Display.red)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: 8) {
                Button("Add Files…", action: addFiles)
                    .buttonStyle(EditorMenuAction(primary: set.takes.isEmpty))
                Spacer()
                Button("Cancel", action: close)
                    .buttonStyle(EditorMenuAction())
                    .keyboardShortcut(.cancelAction)
                if !set.takes.isEmpty {
                    Button("Use Measurements", action: save)
                        .buttonStyle(EditorMenuAction(primary: true))
                        .keyboardShortcut(.defaultAction)
                }
            }
        }
        .presentationBackground(Display.surface)
    }

    private var takeList: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 5) {
                ForEach($set.takes) { $take in
                    HStack(spacing: 8) {
                        Text(take.name)
                            .lineLimit(1)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .help(take.name)
                        EditorSegments(values: MeasurementEar.allCases, selection: $take.ear, title: \.title)
                            .frame(width: 170)
                            .accessibilityElement(children: .contain)
                            .accessibilityLabel("Ear for \(take.name)")
                        Button {
                            set.takes.removeAll { $0.id == take.id }
                        } label: { Image(systemName: "minus") }
                            .buttonStyle(InstrumentButton())
                            .help("Remove \(take.name)")
                            .accessibilityLabel("Remove \(take.name)")
                    }
                }
            }
        }
        .frame(height: min(CGFloat(set.takes.count) * 34, 210))
    }

    private func addFiles() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = true
        guard panel.runModal() == .OK else { return }
        do {
            set.takes.append(contentsOf: try model.readMeasurements(panel.urls))
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
    }

    private func save() {
        model.setMeasurementTakes(set)
        if let message = model.message { error = message }
        else { close() }
    }
}
