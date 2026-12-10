import SwiftUI

struct EditorPopover<Content: View>: View {
    let title: String
    let width: CGFloat
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 13) {
            Text(title).font(.system(size: 20, weight: .light))
            content
        }
        .font(.system(size: 13))
        .foregroundStyle(Display.ink)
        .padding(18)
        .frame(width: width, alignment: .leading)
        .background(Display.surface)
    }
}

struct EditorMenuSection<Content: View>: View {
    let caption: String
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            Rectangle().fill(Display.edge).frame(height: 1)
            Text(caption.uppercased()).font(.system(size: 10, design: .monospaced))
                .tracking(1).foregroundStyle(Display.dim)
            content
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct EditorMenuHelp: View {
    let text: String

    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text)
            .font(.system(size: 12))
            .lineSpacing(3)
            .foregroundStyle(Display.dim)
            .fixedSize(horizontal: false, vertical: true)
    }
}

struct EditorSegments<Value: Hashable>: View {
    let values: [Value]
    @Binding var selection: Value
    let title: (Value) -> String

    var body: some View {
        HStack(spacing: 5) {
            ForEach(values, id: \.self) { value in
                Button { selection = value } label: {
                    Text(title(value).uppercased()).frame(maxWidth: .infinity)
                }
                .buttonStyle(InstrumentButton(caps: true, inverted: value == selection))
                .accessibilityAddTraits(value == selection ? .isSelected : [])
            }
        }
    }
}

struct EditorMenuAction: ButtonStyle {
    var primary = false
    @State private var hovering = false
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        let filled = enabled && primary != hovering
        let ink = enabled ? (filled ? Display.black : Display.ink) : Display.dim
        let border = enabled && (primary || hovering) ? Display.ink : Display.edge
        configuration.label
            .textCase(.uppercase)
            .font(.system(size: 11, design: .monospaced))
            .tracking(1)
            .foregroundStyle(ink)
            .padding(.horizontal, 10)
            .frame(minHeight: 30)
            .background {
                Rectangle()
                    .fill(filled ? Display.ink : Display.surface)
                    .strokeBorder(border)
                    .opacity(configuration.isPressed ? 0.62 : 1)
            }
            .onHover { hovering = $0 && enabled }
            .animation(Display.transition, value: filled)
            .animation(Display.transition, value: configuration.isPressed)
    }
}

struct PickerFocus: ViewModifier {
    @FocusState private var focused: Bool
    @State private var keyboard = true

    func body(content: Content) -> some View {
        content
            .focused($focused)
            .focusEffectDisabled()
            .onChange(of: focused) { _, value in
                if value {
                    let event = NSApp.currentEvent?.type
                    keyboard = event != .leftMouseDown && event != .leftMouseUp && event != .rightMouseDown
                }
            }
            .overlay {
                if focused && keyboard {
                    RoundedRectangle(cornerRadius: 4).strokeBorder(Display.gain).allowsHitTesting(false)
                }
            }
    }
}
