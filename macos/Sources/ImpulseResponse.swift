import SwiftUI

struct ImpulseResponseCommands: View {
    @ObservedObject var model: AppModel
    @State private var showing = false
    @State private var error: String?

    var body: some View {
        Button {
            error = nil
            showing.toggle()
        } label: {
            GraphMenuLabel(title: "IR")
        }
        .buttonStyle(InstrumentButton(active: showing || model.hasImpulseResponse, caps: true))
        .background(Display.surface, in: RoundedRectangle(cornerRadius: 4))
        .accessibilityLabel("Impulse response")
        .help("Load an impulse response")
        .popover(isPresented: $showing, arrowEdge: .bottom) {
            EditorPopover(title: "Impulse response", width: 330) {
                EditorMenuSection(caption: "File") {
                    if let current = model.impulseResponses.first {
                        Text(current.name).lineLimit(2).textSelection(.enabled)
                        if model.impulseResponses.count > 1 {
                            EditorMenuHelp("+ \(model.impulseResponses.count - 1) more in this profile")
                        }
                        if let layout = model.impulseLayout {
                            EditorMenuHelp(layout == .surround ? "This impulse response requires 7.1 input." : layout.title)
                        }
                    } else {
                        Text("No file loaded").foregroundStyle(Display.dim)
                        EditorMenuHelp("Mono, stereo, or four-channel true stereo. Up to 10 seconds.")
                    }
                    HStack(spacing: 8) {
                        Button(model.hasImpulseResponse ? "Replace file…" : "Choose file…", action: choose)
                            .buttonStyle(EditorMenuAction(primary: true))
                        if model.hasImpulseResponse {
                            Button("Clear") { update(with: nil) }.buttonStyle(EditorMenuAction())
                        }
                    }
                }
                if let current = model.impulseResponses.first {
                    EditorMenuSection(caption: "Output channels") {
                        if model.impulseResponses.count == 1 && model.impulseLayout == .perChannel {
                            EditorSegments(values: BandChannel.allCases, selection: Binding(
                                get: { model.impulseResponses.first?.channels ?? current.channels },
                                set: model.setImpulseResponseChannels
                            ), title: \.title)
                        } else {
                            Text(model.impulseResponses.count == 1 ? current.channels.title : "Set in profile text")
                        }
                    }
                }
                if let error { Text(error).foregroundStyle(Display.red).fixedSize(horizontal: false, vertical: true) }
            }
        }
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        if panel.runModal() == .OK, let source = panel.url { update(with: source) }
    }

    private func update(with source: URL?) {
        do {
            try model.setImpulseResponse(source, channels: model.impulseResponses.first?.channels ?? .All)
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
    }
}
