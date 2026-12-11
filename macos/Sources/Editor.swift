import SwiftUI

struct Editor: View {
    @ObservedObject var model: AppModel
    var updates: AppUpdates?
    var restart: () -> Void = {}
    @State private var bandIndex: Int?
    @AppStorage("showListeningCurves") private var showCurves = true
    @State private var showText = false
    @State private var rename = false
    @State private var name = ""
    @State private var confirmDelete = false
    @State private var showVolume = false
    @State private var showOutput = false
    @State private var showAccount = false
    @FocusState private var focus: EditorFocus?
    private let textToggleDiameter: CGFloat = 36

    var body: some View {
        GeometryReader { geometry in
            let compact = geometry.size.width < 820
            let showRate = geometry.size.width >= 1040
            let inactiveBands = model.inactiveBandCount
            VStack(spacing: 0) {
                header(compact: compact, showRate: showRate)
                divider
                if let message = model.message {
                    Label(message, systemImage: "exclamationmark.circle")
                        .font(.system(size: 13))
                        .foregroundStyle(Display.red)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(8)
                }
                if inactiveBands > 0 {
                    let notice = "\(inactiveBands) \(inactiveBands == 1 ? "band" : "bands") inactive on this output"
                    let detail = showText ? model.outputFrequencyLimit.map { " (\(($0 / 1000).formatted()) kHz limit)" } : nil
                    Text(notice + (detail ?? "") + ".")
                        .font(.system(size: 12))
                        .foregroundStyle(Display.dim)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 22)
                        .padding(.top, 8)
                }
                if model.selected != nil {
                    if showText {
                        textEditor
                        playbackDock(compact: compact)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, 22)
                            .padding(.bottom, 10)
                    } else {
                        EQGraph(model: model, selection: $bandIndex, focus: $focus, showCurves: $showCurves,
                                dock: playbackDock(compact: compact))
                    }
                    divider
                    footer(width: geometry.size.width)
                } else {
                    VStack(spacing: 12) {
                        Text("Choose an EQ profile").font(.system(size: 15, weight: .semibold))
                        HStack {
                            Button("New profile", action: model.create)
                            Button("Import…", action: importProfile)
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        }
        .disabled(model.syncingLibrary)
        .background(Display.black)
        .foregroundStyle(Display.ink)
        .preferredColorScheme(.dark)
        .tint(Display.gain)
        .buttonStyle(InstrumentButton())
        .frame(minWidth: 720, minHeight: 450)
        .onDisappear { model.setListeningTone(nil) }
        .onChange(of: showText) { _, visible in
            if visible { model.setListeningTone(nil) }
            DispatchQueue.main.async { focus = visible ? .text : .graph }
        }
        .onChange(of: model.documentVersion) {
            bandIndex = nil
        }
        .onChange(of: model.fitSummary?.filters.count) { _, count in
            if let count, count > 0 { bandIndex = model.bands.count - count }
        }
        .alert("Rename profile", isPresented: $rename) {
            TextField("Name", text: $name)
            Button("Cancel", role: .cancel) {}
            Button("Rename") { model.renameSelected(name) }
        }
        .confirmationDialog("Delete this profile?", isPresented: $confirmDelete, titleVisibility: .visible) {
            Button("Delete profile", role: .destructive, action: model.removeSelected)
        }
    }

    private var divider: some View { Rectangle().fill(Display.rule).frame(height: 1) }

    private func header(compact: Bool, showRate: Bool) -> some View {
        HStack(spacing: 9) {
            MassiveWordmark().padding(.leading, 3).padding(.trailing, 11)
            presetPicker(maxWidth: compact || showRate ? 179 : 136)
            if !compact || model.selected == nil {
                outputGroup(inDock: false, pickerWidth: showRate ? 151 : 126)
            }
            if !showText {
                Button(action: model.undoEdit) { Image(systemName: "arrow.uturn.backward") }
                    .help("Undo EQ Edit").keyboardShortcut("z").disabled(!model.canUndo)
                Button(action: model.redoEdit) { Image(systemName: "arrow.uturn.forward") }
                    .help("Redo EQ Edit").keyboardShortcut("z", modifiers: [.command, .shift])
                    .disabled(!model.canRedo)
            }
            if showRate, let rate = model.output?.rate {
                HStack(spacing: 4) {
                    Text("RATE").tracking(1).foregroundStyle(Display.dim)
                    Text(Double(rate) / 1000, format: .number.precision(.fractionLength(1)))
                        .foregroundStyle(Display.frequency)
                    Text("kHz").foregroundStyle(Display.dim)
                }
                .font(.system(size: 10).monospacedDigit())
            }
            Spacer(minLength: 5)
            if model.dirty {
                Button("Save", action: model.saveChanges).keyboardShortcut("s").disabled(!model.canSave)
            }
            if let updates { AppUpdateButton(updates: updates, restart: restart) }
            Button("SYNC") { showAccount.toggle() }
                .buttonStyle(InstrumentButton(active: showAccount || model.syncStatus.signedIn,
                                              signal: model.syncStatus.signedIn ? Display.gain : Display.ink, caps: true))
                .accessibilityLabel("Account and sync")
                .help("Sync profiles with your other devices")
                .popover(isPresented: $showAccount, arrowEdge: .bottom) {
                    AccountPanel(model: model)
                }
            Button(action: model.toggleEngine) {
                Image(systemName: "power")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(model.state.globalBypass ? Display.dim : Display.gain)
            }
            .buttonStyle(InstrumentButton(active: !model.state.globalBypass, signal: Display.gain, diameter: 30))
            .accessibilityLabel(model.state.globalBypass ? "Enable EQ" : "Bypass EQ")
            .help(model.state.globalBypass ? "Enable EQ" : "Bypass EQ")
        }
        .padding(.leading, 22)
        .padding(.trailing, 10)
        .frame(height: 60)
    }

    private func presetPicker(maxWidth: CGFloat) -> some View {
        menu {
            ForEach(model.state.profiles) { profile in
                Button { model.select(profile.id) } label: {
                    if profile.id == model.selectedID { Label(profile.name, systemImage: "checkmark") }
                    else { Text(profile.name) }
                }
            }
            Divider()
            Button("New profile", action: model.create)
            Button("Import…", action: importProfile)
            if model.selected != nil {
                if model.dirty { Button("Revert to Saved", action: model.revertChanges) }
                Button("Rename…", action: startRename)
                Button("Delete…", role: .destructive) { confirmDelete = true }
            }
        } label: {
            HStack(spacing: 5) {
                menuLabel(model.selected == nil ? "Profiles" : model.profileName)
                if model.dirty { Text("•").foregroundStyle(Display.gain) }
            }
            .padding(.horizontal, 9)
            .frame(minWidth: 100, maxWidth: maxWidth, minHeight: 29)
            .background(RoundedRectangle(cornerRadius: 4).strokeBorder(Display.edge))
        }
        .accessibilityLabel("EQ profiles")
        .help("Choose which EQ profile to edit")
    }

    private func outputGroup(inDock: Bool, pickerWidth: CGFloat) -> some View {
        HStack(spacing: 0) {
            outputPicker(inDock: inDock, maxWidth: pickerWidth)
            if let selected = model.selected, model.output != nil {
                Rectangle().fill(Display.edge).frame(width: 1, height: 17)
                Button(model.assignedID == selected.id ? "Unassign" : "Apply") {
                    model.assign(model.assignedID == selected.id ? nil : selected.id)
                }
                .buttonStyle(InstrumentButton(flat: true))
                .help(model.assignedID == selected.id ? "Unassign from this output" : "Apply the current profile to this output")
            }
        }
        .fixedSize()
        .background(RoundedRectangle(cornerRadius: 4).strokeBorder(Display.edge))
    }

    private func outputPicker(inDock: Bool, maxWidth: CGFloat) -> some View {
        Button { showOutput.toggle() } label: {
            HStack(spacing: 7) {
                if !inDock || !model.dirty {
                    Circle()
                        .fill(model.selectedProfileIsAudible ? Display.gain : Display.dim)
                        .frame(width: 7, height: 7)
                }
                menuLabel(model.output?.name ?? "No audio output")
            }
            .frame(maxWidth: maxWidth)
        }
        .buttonStyle(InstrumentButton(active: showOutput, flat: true))
        .modifier(PickerFocus())
        .accessibilityLabel("Output device")
        .accessibilityValue(model.outputStatus)
        .help(model.outputStatus)
        .popover(isPresented: $showOutput, arrowEdge: inDock ? .top : .bottom) {
            EditorPopover(title: "Output device", width: 300) {
                EditorMenuHelp(model.outputStatus)
                Rectangle().fill(Display.edge).frame(height: 1)
                VStack(alignment: .leading, spacing: 5) {
                    outputItem("Follow System Output", selected: model.selectedOutputKey == nil) {
                        model.selectOutput(nil)
                    }
                    ForEach(model.outputs, id: \.key) { device in
                        outputItem(device.name, selected: model.selectedOutputKey == device.key) {
                            model.selectOutput(device.key)
                        }
                    }
                }
            }
        }
    }

    private func outputItem(_ title: String, selected: Bool, action: @escaping () -> Void) -> some View {
        Button {
            showOutput = false
            DispatchQueue.main.async(execute: action)
        } label: {
            HStack(spacing: 8) {
                Image(systemName: "checkmark").opacity(selected ? 1 : 0)
                Text(title).lineLimit(1)
                Spacer(minLength: 0)
            }
        }
        .buttonStyle(InstrumentButton(flat: true))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func footer(width: CGFloat) -> some View {
        let inset: CGFloat = 22
        let spacing: CGFloat = 14
        let chipInset: CGFloat = 10
        let knobSpacing: CGFloat = 2
        let controlsWidth = InstrumentKnob.width * 3 + knobSpacing * 2 + textToggleDiameter
        let chipArea = width - 2 * inset - 2 * spacing - chipInset - controlsWidth
        return VStack(alignment: .leading, spacing: 6) {
            if let fit = model.fitSummary {
                HStack(spacing: 9) {
                    if fit.filters.isEmpty {
                        Text("Bass already within \(fit.before, specifier: "%.1f") dB")
                    } else {
                        Text("Bass error \(fit.before, specifier: "%.1f") → \(fit.after, specifier: "%.1f") dB")
                        Button("Undo fit", action: model.undoBassFit)
                    }
                }
                .font(.system(size: 11).monospacedDigit())
                .foregroundStyle(Display.dim)
            }
            HStack(alignment: .center, spacing: spacing) {
                bandChips(availableWidth: chipArea).padding(.trailing, chipInset)
                macros(spacing: knobSpacing)
                editingTools
            }
        }
        .padding(.top, 16)
        .padding(.horizontal, inset)
        .padding(.bottom, 18)
    }

    private func playbackDock(compact: Bool) -> some View {
        HStack(spacing: 6) {
            filters
            ToneCommands(model: model)
            volume
            ComparisonCommands(model: model)
            if compact {
                outputGroup(inDock: true, pickerWidth: 126)
            }
        }
        .padding(10)
        .fixedSize()
        .instrumentPanel()
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Playback controls")
    }

    private var filters: some View {
        let available = model.hasActiveProfile && !model.state.globalBypass
        let enabled = available && !model.deviceBypassed
        return Button {
            model.setOutputFilters(model.deviceBypassed)
        } label: {
            Label(enabled ? "FILTERS ON" : "FILTERS OFF", systemImage: "power").fixedSize()
        }
        .buttonStyle(InstrumentButton(active: enabled, signal: Display.gain, caps: true))
        .disabled(!available)
        .accessibilityLabel("Output filters")
        .accessibilityValue(enabled ? "On" : "Off")
        .help(enabled ? "Bypass filters on this output" : "Enable filters on this output")
    }

    private var volume: some View {
        Button("VOLUME") { showVolume.toggle() }
            .buttonStyle(InstrumentButton(active: showVolume || model.volumeGuardEnabled, caps: true))
            .popover(isPresented: $showVolume, arrowEdge: .top) {
                EditorPopover(title: "Volume", width: 295) {
                    EditorMenuSection(caption: "Output level") {
                        if let value = model.outputVolume {
                            Slider(value: Binding(get: { model.outputVolume ?? value }, set: model.changeOutputVolume),
                                   in: 0...1) {
                                Text("\(Int(value * 100))%").monospacedDigit()
                            }
                        } else {
                            EditorMenuHelp("This output’s volume is controlled by the device.")
                        }
                    }
                    if model.outputVolume != nil {
                        EditorMenuSection(caption: "Protection") {
                            Toggle("Block volume jumps", isOn: Binding(
                                get: { model.volumeGuardEnabled }, set: model.setVolumeGuard))
                                .toggleStyle(.switch).controlSize(.small)
                            EditorMenuHelp("Restore the previous level after a sudden increase.")
                            if let blocked = model.lastBlockedVolume {
                                EditorMenuHelp("Blocked increase to \(Int(blocked * 100))%.")
                            }
                        }
                    }
                }
                .onAppear { model.setVolumeVisible(true) }
                .onDisappear { model.setVolumeVisible(false) }
            }
    }

    private func bandChips(availableWidth: CGFloat) -> some View {
        let width: CGFloat = 100
        let gap: CGFloat = 8
        let maxRows = 3
        let columns = max(1, Int((availableWidth + gap) / (width + gap)))
        // Chips plus + wrap onto more rows and scroll past three, like desktop.
        // When they overflow, show half of the next row so the scroll is visible.
        let overflows = (model.bands.count + columns) / columns > maxRows
        let rows = min(maxRows, (model.bands.count + columns) / columns)
        let chip: CGFloat = 29
        let height = CGFloat(rows) * chip + CGFloat(rows - 1) * gap + (overflows ? gap + chip / 2 : 0)
        return ScrollViewReader { proxy in ScrollView(.vertical) {
            LazyVGrid(columns: Array(repeating: GridItem(.fixed(width), spacing: gap), count: columns),
                      alignment: .leading, spacing: gap) {
                ForEach(Array(model.bands.enumerated()), id: \.offset) { index, band in
                    Button {
                        showText = false
                        bandIndex = bandIndex == index ? nil : index
                    } label: {
                        HStack(spacing: 4) {
                            BandGlyph(kind: band.kind).stroke(lineWidth: 1.3)
                                .frame(width: 16, height: 9)
                                .foregroundStyle(band.enabled ? Display.ink : Display.dim)
                            Text(String(index + 1)).foregroundStyle(Display.ink)
                                .frame(width: 16, alignment: .trailing)
                            Text(frequencyLabel(band.frequency)).foregroundStyle(Display.dim)
                                .frame(width: 40, alignment: .trailing)
                        }
                        .monospacedDigit()
                        .frame(width: width - 18)
                    }
                    .buttonStyle(InstrumentButton(active: index == bandIndex))
                    .id(index)
                    .opacity(model.bandExceedsOutputLimit(band) ? 0.6 : 1)
                    .accessibilityLabel("Band \(index + 1), \(band.frequency.formatted()) Hz")
                    .accessibilityHint(model.bandExceedsOutputLimit(band) ? "Above this output’s frequency limit" : "")
                }
                Button {
                    showText = false
                    model.addBand()
                    bandIndex = model.bands.indices.last
                } label: { Image(systemName: "plus").frame(width: width - 18) }
                .accessibilityLabel("Add band")
                .help("Add band")
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .scrollIndicators(overflows ? .visible : .hidden)
        .onAppear { if let bandIndex { proxy.scrollTo(bandIndex) } }
        .onChange(of: bandIndex) { _, index in
            // Keep the chip being edited (or a new band's) in view.
            if let index { withAnimation { proxy.scrollTo(index) } }
        } }
        .frame(width: max(0, availableWidth), height: height)
    }

    private func macros(spacing: CGFloat) -> some View {
        HStack(spacing: spacing) {
            InstrumentKnob(caption: "BASS", value: Binding(get: { model.tone.bass },
                set: { model.setTone(bass: true, value: $0) }), range: -12...12, step: 0.1,
                tint: Display.frequency, format: .number.precision(.fractionLength(1)).sign(strategy: .always()))
            InstrumentKnob(caption: "TILT", value: Binding(get: { model.tone.tilt },
                set: { model.setTone(bass: false, value: $0) }), range: -1.5...1.5, step: 0.01,
                tint: Display.gain, format: .number.precision(.fractionLength(2)).sign(strategy: .always()))
            InstrumentKnob(caption: "OUTPUT", value: Binding(get: { model.trim }, set: model.setTrim),
                range: -24...24, step: 0.1, tint: Display.ink,
                format: .number.precision(.fractionLength(1)).sign(strategy: .always()))
        }
        .fixedSize()
    }

    private var editingTools: some View {
        Button {
            showText.toggle()
        } label: {
            Image(systemName: showText ? "waveform.path" : "doc.text")
                .font(.system(size: 15, weight: .medium))
        }
        .buttonStyle(InstrumentButton(diameter: textToggleDiameter, inverted: showText))
        .accessibilityLabel(showText ? "Show frequency graph" : "Show profile text")
        .help(showText ? "Show frequency graph" : "Show profile text")
        .keyboardShortcut("e")
        .fixedSize()
    }

    private var textEditor: some View {
        VStack(spacing: 0) {
            TextEditor(text: Binding(get: { model.textDraft }, set: model.replaceText))
                .font(.system(size: 13, design: .monospaced))
                .focused($focus, equals: .text)
                .scrollContentBackground(.hidden)
                .accessibilityLabel("Equalizer APO text")
                .padding(10)
            divider
            HStack {
                Button("Export…", action: exportProfile)
                Spacer()
            }
            .padding(9)
        }
    }

    private func menu<Content: View, Title: View>(
        @ViewBuilder content: () -> Content, @ViewBuilder label: () -> Title
    ) -> some View {
        Menu(content: content, label: label)
            .menuIndicator(.hidden)
            .menuStyle(.borderlessButton)
            .tint(Display.ink)
            .fixedSize(horizontal: true, vertical: false)
            .modifier(PickerFocus())
    }

    private func menuLabel(_ text: String) -> some View {
        HStack(spacing: 6) {
            Text(text).lineLimit(1).truncationMode(.tail)
            Image(systemName: "chevron.down").font(.system(size: 10, weight: .semibold))
        }
        .foregroundStyle(Display.ink)
        .font(.system(size: 12))
    }

    private func startRename() {
        if model.selected != nil {
            name = model.profileName
            rename = true
        }
    }

    private func importProfile() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = false
        if panel.runModal() == .OK, let url = panel.url { model.importFile(url) }
    }

    private func exportProfile() {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = (model.selected?.name ?? "MassiveEQ") + ".txt"
        if panel.runModal() == .OK, let url = panel.url {
            model.perform { try model.textDraft.write(to: url, atomically: true, encoding: .utf8) }
        }
    }
}

struct BandGlyph: Shape {
    let kind: BandKind

    func path(in rect: CGRect) -> Path {
        let shapes: [BandKind: [Double]] = [
            .Peaking: [0.72, 0.72, 0.67, 0.18, 0.18, 0.67, 0.72, 0.72],
            .LowShelf: [0.25, 0.25, 0.25, 0.40, 0.65, 0.75, 0.75, 0.75],
            .HighShelf: [0.75, 0.75, 0.75, 0.65, 0.40, 0.25, 0.25, 0.25],
            .LowPass: [0.25, 0.25, 0.25, 0.27, 0.35, 0.55, 0.75, 0.95],
            .HighPass: [0.95, 0.75, 0.55, 0.35, 0.27, 0.25, 0.25, 0.25],
            .BandPass: [0.95, 0.85, 0.60, 0.20, 0.20, 0.60, 0.85, 0.95],
            .Notch: [0.25, 0.25, 0.29, 0.90, 0.90, 0.29, 0.25, 0.25],
        ]
        let samples = shapes[kind] ?? [0.5, 0.5]
        return Path { path in
            for (index, point) in samples.enumerated() {
                let point = CGPoint(x: rect.minX + rect.width * Double(index) / Double(samples.count - 1),
                                    y: rect.minY + rect.height * point)
                if index == 0 { path.move(to: point) }
                else { path.addLine(to: point) }
            }
        }
    }
}
