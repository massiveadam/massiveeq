import SwiftUI

struct ComparisonCommands: View {
    @ObservedObject var model: AppModel
    @State private var showing = false
    @State private var editing = false
    @State private var candidates: [String] = []

    private var bank: ComparisonBank? { model.comparison }

    var body: some View {
        Button("A/B") {
            if !showing {
                editing = bank?.enabled != true
                let first = model.assignedID ?? model.selectedID
                candidates = bank?.profileIDs ?? first.map { [$0, ComparisonBank.dry] } ?? []
            }
            showing.toggle()
        }
        .buttonStyle(InstrumentButton(active: showing || bank?.enabled == true || model.hearingStartingSound, caps: true))
        .disabled(model.output == nil)
        .accessibilityLabel("A/B comparison")
        .popover(isPresented: $showing, arrowEdge: .top) {
            EditorPopover(title: "A/B comparison", width: 360) {
                if model.canHearStartingSound {
                    Button(model.hearingStartingSound ? "Hear Current Edit" : "Hear Starting Sound") {
                        model.auditionStartingSound(!model.hearingStartingSound)
                    }
                    .buttonStyle(EditorMenuAction())
                }
                if let bank, bank.enabled, !editing {
                    activeBank(bank)
                } else {
                    setup
                }
                if let error = model.message {
                    Text(error).foregroundStyle(Display.red).fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    private var setup: some View {
        VStack(alignment: .leading, spacing: 9) {
            EditorMenuHelp("Choose 2–9 options to compare at matched volume.")
            candidate(ComparisonBank.dry, title: "Dry (no EQ)")
            ScrollView {
                VStack(alignment: .leading, spacing: 3) {
                    ForEach(model.state.profiles) { candidate($0.id, title: $0.name) }
                }
            }
            .frame(height: min(CGFloat(model.state.profiles.count) * 36, 220))
            Rectangle().fill(Display.edge).frame(height: 1)
            HStack(spacing: 8) {
                Text("\(candidates.count) selected").font(.system(size: 12))
                    .monospacedDigit().foregroundStyle(Display.dim)
                Spacer(minLength: 4)
                if bank?.enabled == true {
                    Button("Cancel") { editing = false }.buttonStyle(EditorMenuAction())
                }
                Button(bank?.enabled == true ? "Update Bank" : "Start Comparison") {
                    model.configureComparison(candidates)
                    if model.message == nil && model.comparison?.enabled == true { editing = false }
                }
                .buttonStyle(EditorMenuAction(primary: true))
                .disabled(candidates.count < 2)
            }
        }
    }

    private func activeBank(_ bank: ComparisonBank) -> some View {
        EditorMenuSection(caption: "Now comparing") {
            ScrollView {
                VStack(alignment: .leading, spacing: 3) {
                    ForEach(Array(bank.profileIDs.enumerated()), id: \.element) { index, id in
                        ComparisonRow(title: name(id), symbol: bank.activeID == id ? "checkmark.circle.fill" : "circle",
                                      selected: bank.activeID == id, shortcut: index + 1) {
                            model.selectComparison(id)
                        }
                        .keyboardShortcut(KeyEquivalent(Character(String(index + 1))), modifiers: .option)
                    }
                }
            }
            .frame(height: min(CGFloat(bank.profileIDs.count) * 36, 220))
            HStack(spacing: 8) {
                Button("Edit Bank") {
                    candidates = bank.profileIDs
                    editing = true
                }
                .buttonStyle(EditorMenuAction())
                Button("End Comparison") {
                    model.endComparison()
                    if model.comparison?.enabled != true { editing = true }
                }
                .buttonStyle(EditorMenuAction())
            }
        }
    }

    private func name(_ id: String) -> String {
        id == ComparisonBank.dry ? "Dry (no EQ)" : model.state.profiles.first { $0.id == id }?.name ?? id
    }

    private func candidate(_ id: String, title: String) -> some View {
        let selected = candidates.contains(id)
        return ComparisonRow(title: title, symbol: selected ? "checkmark.square.fill" : "square", selected: selected) {
            if selected { candidates.removeAll { $0 == id } }
            else if candidates.count < 9 { candidates.append(id) }
        }
        .disabled(!selected && candidates.count >= 9)
    }
}

private struct ComparisonRow: View {
    let title: String
    let symbol: String
    let selected: Bool
    var shortcut: Int?
    let action: () -> Void
    @State private var hovering = false
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Image(systemName: symbol)
                    .frame(width: 15)
                    .foregroundStyle(selected ? Display.gain : Display.dim)
                    .accessibilityHidden(true)
                Text(title).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                if let shortcut {
                    Text("⌥\(shortcut)").font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(Display.dim)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .frame(minHeight: 32)
            .background(Display.ink.opacity(hovering ? 0.13 : selected ? 0.07 : 0))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .opacity(enabled ? 1 : 0.45)
        .onHover { hovering = $0 && enabled }
        .accessibilityAddTraits(selected ? .isSelected : [])
        .help(title)
    }
}
