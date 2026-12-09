import SwiftUI

enum Display {
    static let black = Color.black
    static let surface = Color(red: 11.0 / 255, green: 11.0 / 255, blue: 13.0 / 255)
    static let ink = Color(red: 242.0 / 255, green: 242.0 / 255, blue: 238.0 / 255)
    static let dim = Color(red: 138.0 / 255, green: 138.0 / 255, blue: 144.0 / 255)
    static let edge = Color(red: 52.0 / 255, green: 52.0 / 255, blue: 58.0 / 255)
    static let rule = Color(red: 35.0 / 255, green: 35.0 / 255, blue: 39.0 / 255)
    static let frequency = Color(red: 111.0 / 255, green: 130.0 / 255, blue: 1)
    static let gain = Color(red: 53.0 / 255, green: 224.0 / 255, blue: 143.0 / 255)
    static let transition = Animation.easeOut(duration: 0.14)
    static let red = Color(red: 1, green: 79.0 / 255, blue: 94.0 / 255)
}

struct InstrumentButton: ButtonStyle {
    var active = false
    var signal: Color = Display.ink
    var flat = false
    var caps = false
    var diameter: CGFloat?
    var inverted = false

    func makeBody(configuration: Configuration) -> some View {
        Surface(style: self, configuration: configuration)
    }

    private struct Surface: View {
        let style: InstrumentButton
        let configuration: Configuration
        @State private var hovering = false
        @Environment(\.isEnabled) private var enabled

        var body: some View {
            if style.diameter != nil {
                face(Circle())
            } else {
                face(RoundedRectangle(cornerRadius: 4))
            }
        }

        private func face<Outline: InsettableShape>(_ shape: Outline) -> some View {
            let pressed = configuration.isPressed
            let ink = style.inverted ? Display.black : style.active ? style.signal : Display.ink
            let fill = style.inverted ? Display.ink.opacity(pressed ? 0.68 : hovering ? 0.86 : 1)
                : style.signal.opacity(pressed ? 0.22 : hovering ? 0.13 : style.active ? 0.10 : 0)
            let border = style.flat && !hovering ? Color.clear : style.active ? style.signal : Display.edge
            return configuration.label
                .lineLimit(1)
                .font(.system(size: 11, weight: .medium))
                .tracking(style.caps ? 1 : 0)
                .padding(.horizontal, style.diameter == nil ? 9 : 0)
                .frame(width: style.diameter, height: style.diameter ?? 29)
                .foregroundStyle(ink)
                .background {
                    shape.fill(fill).overlay { shape.strokeBorder(border) }
                }
                .contentShape([.interaction, .focusEffect], shape)
                .opacity(enabled ? 1 : 0.38)
                .onHover { hovering = $0 && enabled }
                .animation(Display.transition, value: hovering)
                .animation(Display.transition, value: pressed)
                .animation(Display.transition, value: style.active)
                .animation(Display.transition, value: style.inverted)
        }
    }
}

extension View {
    func instrumentPanel() -> some View {
        background(RoundedRectangle(cornerRadius: 6).fill(Display.surface).strokeBorder(Display.edge).allowsHitTesting(false))
            .shadow(color: .black.opacity(0.65), radius: 12, y: 8)
    }
}

// The desktop wordmark is an orthogonal SVG path. Keep its source in the
// shared asset so the two editors render the same lettering.
struct MassiveWordmark: View {
    private static let mark: Path = {
        guard let url = Bundle.main.url(forResource: "wordmark", withExtension: "svg"),
              let svg = try? String(contentsOf: url, encoding: .utf8),
              let start = svg.range(of: " d=\""),
              let finish = svg[start.upperBound...].firstIndex(of: "\"") else { return Path() }

        let scanner = Scanner(string: String(svg[start.upperBound..<finish]))
        scanner.charactersToBeSkipped = .whitespacesAndNewlines
        var path = Path()
        var point = CGPoint.zero
        while let command = scanner.scanCharacter() {
            switch command {
            case "M":
                guard let x = scanner.scanDouble(), let y = scanner.scanDouble() else { return Path() }
                point = CGPoint(x: x, y: y)
                path.move(to: point)
            case "H":
                guard let x = scanner.scanDouble() else { return Path() }
                point.x = x
                path.addLine(to: point)
            case "V":
                guard let y = scanner.scanDouble() else { return Path() }
                point.y = y
                path.addLine(to: point)
            case "Z":
                path.closeSubpath()
            default: return Path()
            }
        }
        return path
    }()

    var body: some View {
        Canvas { context, size in
            let transform = CGAffineTransform(scaleX: size.width / 3174, y: size.height / 815)
            context.fill(Self.mark.applying(transform), with: .color(Display.ink))
        }
        .frame(width: 75, height: 75 * 815 / 3174)
        .accessibilityLabel("MassiveEQ")
    }
}

struct InstrumentKnob: View {
    static let width: CGFloat = 57

    let caption: String
    @Binding var value: Double
    let range: ClosedRange<Double>
    let step: Double
    let tint: Color
    var logarithmic = false
    var format: FloatingPointFormatStyle<Double> = .number.precision(.fractionLength(1))

    @State private var dragStart: Double?
    @State private var hovering = false
    @FocusState private var focused: Bool

    private var bodyBrightness: Double {
        if dragStart != nil { return 0.22 }
        if focused { return 0.17 }
        return hovering ? 0.12 : 0.055
    }

    var body: some View {
        VStack(spacing: 3) {
            Canvas { context, size in
                let center = CGPoint(x: size.width / 2, y: size.height / 2)
                let radius = size.width / 2 - 2
                let angle = 135 + 270 * fraction(value)
                let width: CGFloat = 1.4
                func ring(_ end: Double) -> Path {
                    Path { path in
                        path.addArc(center: center, radius: radius, startAngle: .degrees(135),
                                    endAngle: .degrees(end), clockwise: false)
                    }
                }
                func point(_ radius: CGFloat) -> CGPoint {
                    CGPoint(x: center.x + cos(angle * .pi / 180) * radius,
                            y: center.y + sin(angle * .pi / 180) * radius)
                }
                context.stroke(ring(405), with: .color(Display.edge), lineWidth: width)
                context.stroke(ring(angle), with: .color(tint), lineWidth: width)
                let inner = CGRect(x: center.x - radius + 5, y: center.y - radius + 5,
                                   width: 2 * radius - 10, height: 2 * radius - 10)
                context.stroke(Path(ellipseIn: inner), with: .color(focused ? tint : Display.rule), lineWidth: 1)
                let tip = point(radius)
                context.fill(Path(ellipseIn: CGRect(x: tip.x - 2, y: tip.y - 2, width: 4, height: 4)),
                             with: .color(tint))
                let tick = Path { path in
                    path.move(to: point(radius - 8))
                    path.addLine(to: point(radius - 14))
                }
                context.stroke(tick, with: .color(Display.ink), lineWidth: 1)
            }
            .frame(width: 37, height: 35)
            .background {
                Circle().fill(Color(white: bodyBrightness)).padding(5)
                    .animation(Display.transition, value: bodyBrightness)
            }
            .contentShape(Rectangle())
            .onHover { inside in
                hovering = inside
                if inside { NSCursor.resizeUpDown.set() }
                else if dragStart == nil { NSCursor.arrow.set() }
            }
            .gesture(DragGesture(minimumDistance: 1).onChanged { drag in
                let start = dragStart ?? value
                dragStart = start
                NSCursor.resizeUpDown.set()
                let amount = min(1, max(0, fraction(start) - drag.translation.height / 135))
                let raw = logarithmic
                    ? range.lowerBound * pow(range.upperBound / range.lowerBound, amount)
                    : range.lowerBound + amount * (range.upperBound - range.lowerBound)
                commit((raw / step).rounded() * step)
            }.onEnded { _ in
                dragStart = nil
                (hovering ? NSCursor.resizeUpDown : NSCursor.arrow).set()
            })
            .accessibilityHidden(true)
            TextField(caption, value: Binding(get: { value }, set: commit), format: format)
                .textFieldStyle(.plain)
                .focused($focused)
                .multilineTextAlignment(.center)
                .font(.system(size: 12).monospacedDigit())
                .foregroundStyle(tint)
                .frame(width: Self.width)
                .accessibilityLabel(caption)
            Text(caption)
                .font(.system(size: 10, weight: .medium))
                .tracking(1)
                .foregroundStyle(Display.dim)
                .accessibilityHidden(true)
        }
    }

    private func fraction(_ value: Double) -> Double {
        let clamped = min(range.upperBound, max(range.lowerBound, value))
        return logarithmic
            ? log(clamped / range.lowerBound) / log(range.upperBound / range.lowerBound)
            : (clamped - range.lowerBound) / (range.upperBound - range.lowerBound)
    }

    private func commit(_ number: Double) {
        guard number.isFinite else { return }
        let next = min(range.upperBound, max(range.lowerBound, number))
        if value != next { value = next }
    }
}

func frequencyLabel(_ value: Double) -> String {
    value < 1000 ? value.formatted(.number.precision(.fractionLength(0)))
        : (value / 1000).formatted(.number.precision(.fractionLength(0...1))) + "k"
}
