import SwiftUI

enum EditorFocus: Hashable { case graph, text }

struct GraphMenuLabel: View {
    let title: String

    var body: some View {
        HStack(spacing: 8) {
            Text(title).font(.system(size: 12, weight: .semibold))
            Image(systemName: "chevron.down").font(.system(size: 10, weight: .semibold))
        }
        .padding(.horizontal, 2)
        .fixedSize()
    }
}

struct EQGraph<Dock: View>: View {
    @ObservedObject var model: AppModel
    @Binding var selection: Int?
    var focus: FocusState<EditorFocus?>.Binding
    @Binding var showCurves: Bool
    @State private var hovered: Int?
    @State private var dragged: BandDrag?
    @State private var dragging = false
    @State private var movingTone = false

    private struct BandDrag {
        let index: Int
        let press: CGPoint
        let node: CGPoint
    }
    let dock: Dock

    private let frequencies: [Double] = [20, 50, 100, 200, 500, 1000, 2000, 5000, 10_000, 20_000]
    private let gains: [Double] = [-20, -10, 0, 10, 20]

    var body: some View {
        GeometryReader { geometry in
            let dockHeight: CGFloat = 49
            let dockInset: CGFloat = 16
            let plot = CGRect(x: 54, y: 52, width: max(1, geometry.size.width - 83),
                              height: max(1, geometry.size.height - 86))
            let dockBottom = geometry.size.height - plot.maxY + dockInset
            let dockTop = plot.maxY - dockInset - dockHeight
            let panelArea = CGRect(x: plot.minX, y: 47, width: plot.width,
                                   height: max(0, dockTop - 53))
            ZStack(alignment: .topLeading) {
                Canvas { context, _ in
                    let limit = model.outputFrequencyLimit ?? 20_000
                    let limitX = coordinate(limit, 0, plot).x
                    let playable = CGRect(x: plot.minX, y: plot.minY,
                                          width: limitX - plot.minX, height: plot.height)
                    if limit < 20_000 {
                        drawOutputLimit(limit, context: context, plot: plot, x: limitX)
                    }
                    grid(context, plot: plot)
                    if let overlay = visibleOverlay {
                        drawOverlay(overlay, context: context, plot: plot, playable: playable)
                    }
                    if let points = model.points {
                        let distinct = points.left.response.count != points.right.response.count
                            || zip(points.left.response, points.right.response).contains {
                                abs($0.gainDb - $1.gainDb) > 0.01
                            }
                        if distinct {
                            stroke(context, points.right.response.map { ($0.frequency, $0.gainDb) },
                                   plot: plot, color: Display.red, width: 1.35)
                        }
                        stroke(context, points.left.response.map { ($0.frequency, $0.gainDb) },
                               plot: plot, color: distinct ? Display.frequency : Display.ink, width: 1.65)
                    }
                }
                .accessibilityLabel("Frequency response, 20 Hz to 20 kHz")
                .accessibilityValue(outputLimitLabel ?? "")
                if let tone = model.listeningTone {
                    TimelineView(.animation(minimumInterval: 1.0 / 30, paused: tone.sweep == nil)) { _ in
                        let x = coordinate(tone.currentFrequency(limit: model.maxToneFrequency), 0, plot).x
                        Path { path in
                            path.move(to: CGPoint(x: x, y: plot.minY))
                            path.addLine(to: CGPoint(x: x, y: plot.maxY))
                        }.stroke(Display.red.opacity(0.85), style: StrokeStyle(lineWidth: 1, dash: [3, 5]))
                    }
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                }
                ForEach(Array(model.bands.enumerated()), id: \.offset) { index, band in
                    bandNode(band, index: index, plot: plot)
                }
                GraphPointer(area: plot.insetBy(dx: -12, dy: -10), cursor: { point in
                    if model.toneCursor { return .resizeLeftRight }
                    if dragging { return .closedHand }
                    return nearest(at: point, plot: plot) == nil ? .arrow : .openHand
                }, handle: { event, point in
                    handle(event, point: point, plot: plot)
                })
                .accessibilityHidden(true)
                graphHeader
                    .padding(.leading, plot.minX)
                    .padding(.trailing, 22)
                    .padding(.top, 10)
                if let selection, model.bands.indices.contains(selection) {
                    let point = coordinate(model.bands[selection].frequency, model.bands[selection].gainDb, plot)
                    PositionedBandPanel(node: point, in: panelArea) {
                        BandInspector(model: model, index: selection, maxWidth: panelArea.width) {
                            self.selection = nil
                        }
                    }
                    .id(selection)
                }
            }
            .frame(width: geometry.size.width, height: geometry.size.height)
            .overlay(alignment: .bottomLeading) {
                dock.padding(.leading, plot.minX + dockInset).padding(.bottom, dockBottom)
            }
            .coordinateSpace(name: "eq-plot")
            .focusable().focused(focus, equals: .graph)
            .onChange(of: model.toneCursor) {
                hovered = nil
                movingTone = false
                dragged = nil
                dragging = false
            }
            .onChange(of: model.documentVersion) {
                hovered = nil
                dragged = nil
                dragging = false
            }
            .onKeyPress(.escape) { selection = nil; return .handled }
            .onKeyPress(keys: [.delete, .deleteForward, .upArrow, .downArrow, .leftArrow, .rightArrow],
                        phases: [.down, .repeat]) { key in
                guard !model.toneCursor, let selection, model.bands.indices.contains(selection) else { return .ignored }
                if key.key == .delete || key.key == .deleteForward {
                    model.removeBand(selection)
                    self.selection = nil
                } else {
                    let fine = key.modifiers.contains(.shift)
                    model.editBand(selection) { band in
                        switch key.key {
                        case .upArrow: band.gainDb = min(24, band.gainDb + (fine ? 1 : 0.1))
                        case .downArrow: band.gainDb = max(-24, band.gainDb - (fine ? 1 : 0.1))
                        case .leftArrow, .rightArrow:
                            let direction = key.key == .leftArrow ? -1.0 : 1.0
                            if fine {
                                band.q = min(40, max(0.05, band.q * pow(1.05, direction)))
                                band.bandwidth = nil
                            } else { band.frequency = min(20_000, max(20, band.frequency * pow(1.01, direction))) }
                        default: break
                        }
                    }
                }
                return .handled
            }
            .focusEffectDisabled()
            .clipped()
        }
        .frame(minHeight: 290)
    }

    private var visibleOverlay: CurveOverlay? { showCurves ? model.overlay : nil }

    private var outputLimitLabel: String? {
        guard let limit = model.outputFrequencyLimit, limit < 20_000 else { return nil }
        return "Output limit: \((limit / 1000).formatted()) kHz"
    }

    private var graphHeader: some View {
        HStack(spacing: 10) {
            CurveCommands(model: model, showingCurves: $showCurves)
            ImpulseResponseCommands(model: model)
            ScrollView(.horizontal) {
                HStack(spacing: 10) {
                    if let overlay = visibleOverlay {
                        if !overlay.measurementLeft.isEmpty {
                            key("MEASURED", color: Display.dim)
                            if overlay.correctedRight.isEmpty {
                                key("PREDICTED", color: Display.gain)
                            } else {
                                key("PREDICTED L", color: Display.frequency)
                                key("PREDICTED R", color: Display.red)
                            }
                        }
                        if !overlay.target.isEmpty {
                            key(model.curves.targetRange ? "TARGET RANGE" : "TARGET", color: Display.dim, dashed: true)
                        }
                    }
                }
            }
            .scrollIndicators(.hidden)
            .frame(height: 28)
            if let points = model.points {
                HStack(spacing: 9) {
                    readout("MATCH", points.matchGain, color: Display.gain)
                    readout("SAFETY", points.safetyGain, color: Display.ink)
                    if points.headroomLimited { Text("HEADROOM LIMITED").tracking(1).foregroundStyle(Display.red) }
                }
                .font(.system(size: 10).monospacedDigit())
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
            }
        }
    }

    private func readout(_ label: String, _ amount: Double, color: Color) -> some View {
        HStack(spacing: 4) {
            Text(label).tracking(1).foregroundStyle(Display.dim)
            Text(amount, format: .number.precision(.fractionLength(2)).sign(strategy: .always()))
                .foregroundStyle(color)
        }
    }

    private func key(_ label: String, color: Color, dashed: Bool = false) -> some View {
        HStack(spacing: 5) {
            Canvas { context, size in
                let path = Path {
                    $0.move(to: CGPoint(x: 0, y: size.height / 2))
                    $0.addLine(to: CGPoint(x: size.width, y: size.height / 2))
                }
                context.stroke(path, with: .color(color),
                               style: StrokeStyle(lineWidth: 1.4, dash: dashed ? [1, 2] : []))
            }
            .frame(width: 12, height: 5)
            .accessibilityHidden(true)
            Text(label).font(.system(size: 10, weight: .medium)).tracking(1).foregroundStyle(Display.dim)
        }
        .fixedSize()
    }

    private func bandNode(_ band: Band, index: Int, plot: CGRect) -> some View {
        let active = selection == index
        let near = hovered == index && !model.toneCursor
        let diameter: CGFloat = near ? 19 : 16
        return ZStack {
            Circle()
                .fill(active ? Display.ink : Display.black)
                .strokeBorder(Display.ink, lineWidth: 1.15)
                .frame(width: diameter, height: diameter)
            if active || near {
                Circle().strokeBorder(Display.dim.opacity(near ? 0.55 : 1))
                    .frame(width: near ? 26 : 23, height: near ? 26 : 23)
            }
            Text(String(index + 1))
                .font(.system(size: 10, weight: .semibold).monospacedDigit())
                .foregroundStyle(active ? Display.black : Display.ink)
        }
        .frame(width: 28, height: 28)
        .opacity(band.enabled && !model.bandExceedsOutputLimit(band) ? 1 : 0.46)
        .animation(Display.transition, value: near)
        .position(coordinate(band.frequency, band.gainDb, plot))
        .accessibilityLabel("Band \(index + 1)")
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityAction { selection = index; focus.wrappedValue = .graph }
    }

    private func nearest(at point: CGPoint, plot: CGRect) -> Int? {
        var distance: CGFloat = 34 * 34
        var closest: Int?
        for (index, band) in model.bands.enumerated() {
            let node = coordinate(band.frequency, band.gainDb, plot)
            let dx = node.x - point.x
            let dy = node.y - point.y
            let squared = dx * dx + dy * dy
            if squared <= distance {
                distance = squared
                closest = index
            }
        }
        return closest
    }

    private func handle(_ event: GraphPointer.Event, point: CGPoint, plot: CGRect) {
        switch event {
        case .hover:
            let next = model.toneCursor ? nil : nearest(at: point, plot: plot)
            if hovered != next { hovered = next }
        case .leave:
            if hovered != nil { hovered = nil }
        case .press(let count):
            focus.wrappedValue = .graph
            if model.toneCursor {
                movingTone = true
                model.moveListeningTone(to: bandValues(at: point, plot: plot).frequency)
            } else if let index = nearest(at: point, plot: plot) {
                if count == 2 { remove(index) }
                else {
                    let band = model.bands[index]
                    selection = index
                    dragged = BandDrag(index: index, press: point, node: coordinate(band.frequency, band.gainDb, plot))
                }
            } else if count == 2 && plot.contains(point) {
                let values = bandValues(at: point, plot: plot)
                model.addBand(frequency: values.frequency, gain: values.gain)
                selection = model.bands.indices.last
            } else {
                selection = nil
            }
        case .drag:
            if movingTone && model.toneCursor {
                model.moveListeningTone(to: bandValues(at: point, plot: plot).frequency)
            } else if let dragged, model.bands.indices.contains(dragged.index) {
                if !dragging { dragging = true }
                let next = CGPoint(x: dragged.node.x + point.x - dragged.press.x,
                                   y: dragged.node.y + point.y - dragged.press.y)
                let values = bandValues(at: next, plot: plot)
                model.editBand(dragged.index) {
                    $0.frequency = values.frequency
                    $0.gainDb = values.gain
                }
            }
        case .release:
            if dragging { model.endEditGroup() }
            dragged = nil
            dragging = false
            movingTone = false
        case .secondary:
            if !model.toneCursor, let index = nearest(at: point, plot: plot) { remove(index) }
        case .scroll(let delta):
            if !model.toneCursor, delta != 0, let index = nearest(at: point, plot: plot) {
                model.editBand(index) {
                    $0.q = min(40, max(0.05, $0.q * pow(1.08, min(6, max(-6, delta)))))
                    $0.bandwidth = nil
                }
            }
        }
    }

    private func remove(_ index: Int) {
        model.removeBand(index)
        hovered = nil
        if let selection, selection >= index {
            self.selection = selection == index ? nil : selection - 1
        }
    }

    private func grid(_ context: GraphicsContext, plot: CGRect) {
        for frequency in frequencies {
            let x = coordinate(frequency, 0, plot).x
            let label = frequency == 20 ? "20 Hz" : frequency == 20_000 ? "20 kHz" : frequencyLabel(frequency)
            gridLine(context, CGPoint(x: x, y: plot.minY), CGPoint(x: x, y: plot.maxY))
            context.draw(Text(label).font(.system(size: 10).monospacedDigit()).foregroundStyle(Display.dim),
                         at: CGPoint(x: x, y: plot.maxY + 19),
                         anchor: frequency == 20 ? .leading : frequency == 20_000 ? .trailing : .center)
            for gain in gains {
                let point = coordinate(frequency, gain, plot)
                context.fill(Path(ellipseIn: CGRect(x: point.x - 0.8, y: point.y - 0.8, width: 1.6, height: 1.6)),
                             with: .color(Display.dim.opacity(0.65)))
            }
        }
        for gain in gains {
            let y = coordinate(20, gain, plot).y
            gridLine(context, CGPoint(x: plot.minX, y: y), CGPoint(x: plot.maxX, y: y), emphasized: gain == 0)
            let label = gain > 0 ? "+\(Int(gain))" : "\(Int(gain))"
            context.draw(Text(label).font(.system(size: 10).monospacedDigit()).foregroundStyle(Display.dim),
                         at: CGPoint(x: plot.minX - 10, y: y), anchor: .trailing)
        }
        context.draw(Text("dB").font(.system(size: 10)).foregroundStyle(Display.dim),
                     at: CGPoint(x: plot.minX - 10, y: 17), anchor: .trailing)
    }

    private func drawOutputLimit(_ limit: Double, context: GraphicsContext, plot: CGRect, x: CGFloat) {
        let unavailable = CGRect(x: x, y: plot.minY, width: plot.maxX - x, height: plot.height)
        context.fill(Path(unavailable), with: .color(Display.ink.opacity(0.065)))
        let boundary = Path {
            $0.move(to: CGPoint(x: x, y: plot.minY))
            $0.addLine(to: CGPoint(x: x, y: plot.maxY))
        }
        context.stroke(boundary, with: .color(Display.dim.opacity(0.6)), style: StrokeStyle(lineWidth: 1, dash: [3, 4]))
        let label = "\((limit / 1000).formatted()) kHz limit"
        context.draw(Text(label).font(.system(size: 10)).foregroundStyle(Display.dim),
                     at: CGPoint(x: plot.maxX - 6, y: plot.minY + 9), anchor: .topTrailing)
    }

    private func drawOverlay(_ overlay: CurveOverlay, context: GraphicsContext, plot: CGRect, playable: CGRect) {
        fill(context, overlay.placementOuter, color: Display.dim.opacity(0.09), plot: plot)
        fill(context, overlay.placementInner, color: Display.dim.opacity(0.13), plot: plot)
        if model.curves.targetRange {
            fill(context, overlay.target, color: Display.ink.opacity(0.05), plot: plot)
            stroke(context, overlay.target.map { ($0.frequency, $0.high) }, plot: plot,
                   color: Display.dim, dash: [1, 2])
        }
        stroke(context, overlay.target.map { ($0.frequency, $0.low) }, plot: plot,
               color: Display.dim, dash: model.curves.targetRange ? [1, 2] : [5, 3])
        stroke(context, overlay.measurementLeft.map { ($0.frequency, $0.low) }, plot: plot, color: Display.dim)
        stroke(context, overlay.measurementRight.map { ($0.frequency, $0.low) }, plot: plot,
               color: Display.dim.opacity(0.66))
        var available = context
        available.clip(to: Path(playable))
        stroke(available, overlay.correctedLeft.map { ($0.frequency, $0.low) }, plot: plot,
               color: overlay.correctedRight.isEmpty ? Display.gain : Display.frequency, width: 1.7)
        stroke(available, overlay.correctedRight.map { ($0.frequency, $0.low) }, plot: plot,
               color: Display.red, width: 1.7)
    }

    private func stroke(
        _ context: GraphicsContext, _ trace: [(Double, Double)], plot: CGRect, color: Color,
        width: CGFloat = 1, dash: [CGFloat] = []
    ) {
        let points = trace.filter { (20...20_000).contains($0.0) && $0.1.isFinite }
        guard let first = points.first else { return }
        var path = Path()
        path.move(to: coordinate(first.0, first.1, plot))
        for (f, gain) in points.dropFirst() { path.addLine(to: coordinate(f, gain, plot)) }
        context.stroke(path, with: .color(color), style: StrokeStyle(lineWidth: width, dash: dash))
    }

    private func fill(_ context: GraphicsContext, _ trace: [CurvePoint], color: Color, plot: CGRect) {
        guard let first = trace.first else { return }
        var path = Path()
        path.move(to: coordinate(first.frequency, first.high, plot))
        for point in trace.dropFirst() { path.addLine(to: coordinate(point.frequency, point.high, plot)) }
        for point in trace.reversed() { path.addLine(to: coordinate(point.frequency, point.low, plot)) }
        path.closeSubpath()
        context.fill(path, with: .color(color))
    }

    private func coordinate(_ frequency: Double, _ gain: Double, _ plot: CGRect) -> CGPoint {
        CGPoint(x: plot.minX + log10(max(20, min(20_000, frequency)) / 20) / 3 * plot.width,
                y: plot.minY + (20 - max(-20, min(20, gain))) / 40 * plot.height)
    }

    private func bandValues(at point: CGPoint, plot: CGRect) -> (frequency: Double, gain: Double) {
        let x = max(0, min(1, (point.x - plot.minX) / plot.width))
        let y = max(0, min(1, (point.y - plot.minY) / plot.height))
        return (20 * pow(10, Double(x) * 3), 20 - Double(y) * 40)
    }

    private func gridLine(_ context: GraphicsContext, _ from: CGPoint, _ to: CGPoint, emphasized: Bool = false) {
        let path = Path { $0.move(to: from); $0.addLine(to: to) }
        context.stroke(path, with: .color(emphasized ? Display.dim.opacity(0.57) : Display.rule), lineWidth: 0.75)
    }
}

private struct PositionedBandPanel<Panel: View>: View {
    enum Side: Equatable { case below, above, right, left }

    let node: CGPoint
    let area: CGRect
    let panel: Panel
    @State private var side: Side?
    @State private var pinned: CGPoint?
    @State private var dragOrigin: CGPoint?
    @State private var size = CGSize.zero

    init(node: CGPoint, in area: CGRect, @ViewBuilder panel: () -> Panel) {
        self.node = node
        self.area = area
        self.panel = panel()
    }

    var body: some View {
        let placement = Self.placement(node: node, size: size, area: area, previous: side)
        let fits = size.width > 0 && size.height > 0 && size.width <= area.width && size.height <= area.height
        let center = fits ? pinned.map(clamp) ?? placement.map { CGPoint(x: $0.frame.midX, y: $0.frame.midY) } : nil
        panel
            .fixedSize()
            .onGeometryChange(for: CGSize.self) { $0.size } action: { size = $0 }
            .background {
                Rectangle().fill(.clear).contentShape(Rectangle())
                    .gesture(DragGesture(minimumDistance: 3, coordinateSpace: .named("eq-plot"))
                        .onChanged { value in
                            guard let origin = dragOrigin ?? center else { return }
                            if dragOrigin == nil { dragOrigin = origin }
                            pinned = clamp(CGPoint(x: origin.x + value.translation.width,
                                                   y: origin.y + value.translation.height))
                        }
                        .onEnded { _ in dragOrigin = nil })
            }
            .instrumentPanel()
            .position(x: center?.x ?? area.midX, y: center?.y ?? area.midY)
            .opacity(center == nil ? 0 : 1)
            .allowsHitTesting(center != nil)
            .accessibilityHidden(center == nil)
            .onChange(of: fits ? placement?.side : nil, initial: true) { _, next in
                if let next, next != side { side = next }
            }
    }

    private func clamp(_ point: CGPoint) -> CGPoint {
        CGPoint(x: min(area.maxX - size.width / 2, max(area.minX + size.width / 2, point.x)),
                y: min(area.maxY - size.height / 2, max(area.minY + size.height / 2, point.y)))
    }

    static func placement(node: CGPoint, size: CGSize, area: CGRect, previous: Side?) -> (side: Side, frame: CGRect)? {
        guard size.width <= area.width, size.height <= area.height else { return nil }
        let gap: CGFloat = 16
        let preferred: [Side] = node.y < area.midY ? [.below, .above] : [.above, .below]
        let options = [previous].compactMap { $0 } + preferred + [.right, .left]
        let exclusion = CGRect(x: node.x - 12, y: node.y - 12, width: 24, height: 24)
        for side in options {
            let centerX = min(area.maxX - size.width / 2, max(area.minX + size.width / 2, node.x))
            let centerY = min(area.maxY - size.height / 2, max(area.minY + size.height / 2, node.y))
            let origin: CGPoint
            switch side {
            case .below: origin = CGPoint(x: centerX - size.width / 2, y: node.y + gap)
            case .above: origin = CGPoint(x: centerX - size.width / 2, y: node.y - gap - size.height)
            case .right: origin = CGPoint(x: node.x + gap, y: centerY - size.height / 2)
            case .left: origin = CGPoint(x: node.x - gap - size.width, y: centerY - size.height / 2)
            }
            let frame = CGRect(origin: origin, size: size)
            if area.contains(frame) && !frame.intersects(exclusion) { return (side, frame) }
        }
        return nil
    }
}

private struct BandStripLayout: Layout {
    let maxWidth: CGFloat
    private let spacing: CGFloat = 14
    private let rowSpacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let frames = frames(for: subviews)
        return CGSize(width: frames.map(\.maxX).max() ?? 0, height: frames.map(\.maxY).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (subview, frame) in zip(subviews, frames(for: subviews)) {
            subview.place(at: CGPoint(x: bounds.minX + frame.midX, y: bounds.minY + frame.midY),
                          anchor: .center, proposal: ProposedViewSize(frame.size))
        }
    }

    private func frames(for subviews: Subviews) -> [CGRect] {
        let sizes = subviews.map { $0.sizeThatFits(.unspecified) }
        let rowHeight = sizes.map(\.height).max() ?? 0
        var x: CGFloat = 0
        var y: CGFloat = 0
        return sizes.map { size in
            if x > 0 && x + size.width > maxWidth {
                x = 0
                y += rowHeight + rowSpacing
            }
            let frame = CGRect(x: x, y: y + (rowHeight - size.height) / 2,
                               width: size.width, height: size.height)
            x = frame.maxX + spacing
            return frame
        }
    }
}

private struct BandInspector: View {
    @ObservedObject var model: AppModel
    let index: Int
    let maxWidth: CGFloat
    let close: () -> Void

    var body: some View {
        if model.bands.indices.contains(index) {
            let band = model.bands[index]
            BandStripLayout(maxWidth: maxWidth - 20) {
                filterTypes(band.kind)
                HStack(spacing: 14) {
                    let wholeNumber = FloatingPointFormatStyle<Double>.number.grouping(.never)
                        .precision(.fractionLength(0))
                    let decibels = FloatingPointFormatStyle<Double>.number.precision(.fractionLength(1))
                        .sign(strategy: .always())
                    let quality = FloatingPointFormatStyle<Double>.number.precision(.fractionLength(2))
                    InstrumentKnob(caption: "FREQ", value: binding(\.frequency, 1000), range: 20...20_000,
                                   step: 1, tint: Display.frequency, logarithmic: true, format: wholeNumber,
                                   inlineReadout: .init(width: 80) { value in
                                       value < 1000 ? value.formatted(wholeNumber) + " Hz"
                                           : (value / 1000).formatted(quality) + " kHz"
                                   })
                    InstrumentKnob(caption: "GAIN", value: binding(\.gainDb, 0), range: -24...24,
                                   step: 0.1, tint: Display.gain, format: decibels,
                                   inlineReadout: .init(width: 69) { $0.formatted(decibels) + " dB" })
                    InstrumentKnob(caption: "Q", value: binding(\.q, 1), range: 0.1...30,
                                   step: 0.01, tint: Display.red, logarithmic: true, format: quality,
                                   inlineReadout: .init(width: 44) { $0.formatted(quality) })
                }
                bandActions(band)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .buttonStyle(InstrumentButton())
        }
    }

    private func filterTypes(_ selected: BandKind) -> some View {
        let common: [BandKind] = [.LowShelf, .Peaking, .HighShelf]
        return HStack(spacing: 0) {
            ForEach(common, id: \.self) { kind in
                Button { binding(\.kind, .Peaking).wrappedValue = kind } label: {
                    BandGlyph(kind: kind).stroke(lineWidth: 1.6).frame(width: 22, height: 12)
                }
                .buttonStyle(BandSegment(selected: selected == kind, width: 34))
                .accessibilityLabel(kind.title)
                .accessibilityAddTraits(selected == kind ? .isSelected : [])
                .help(kind.title)
                segmentDivider
            }
            Menu {
                ForEach(BandKind.allCases, id: \.self) { kind in
                    Button(kind.title) { binding(\.kind, .Peaking).wrappedValue = kind }
                }
            } label: {
                if common.contains(selected) {
                    Image(systemName: "chevron.down").font(.system(size: 9)).frame(width: 22)
                } else {
                    BandGlyph(kind: selected).stroke(lineWidth: 1.6).frame(width: 22, height: 12)
                }
            }
            .menuStyle(.borderlessButton)
            .tint(common.contains(selected) ? Display.dim : Display.ink)
            .menuIndicator(.hidden)
            .frame(width: 32, height: 28)
            .accessibilityLabel("Filter type")
        }
        .segmentOutline()
    }

    private func bandActions(_ band: Band) -> some View {
        HStack(spacing: 6) {
            HStack(spacing: 0) {
                ForEach([BandChannel.Left, .All, .Right], id: \.self) { channel in
                    Button { binding(\.channels, .All).wrappedValue = channel } label: {
                        Text(channel == .All ? "L+R" : channel == .Left ? "L" : "R")
                            .font(.system(size: 10, weight: .semibold)).tracking(0.6)
                    }
                    .buttonStyle(BandSegment(selected: band.channels == channel, width: channel == .All ? 32 : 28))
                    .accessibilityLabel(channel.title)
                    .accessibilityAddTraits(band.channels == channel ? .isSelected : [])
                    .help(channel.title)
                    if channel != .Right { segmentDivider }
                }
            }
            .segmentOutline()
            Button { model.editBand(index) { $0.enabled.toggle() } } label: { Image(systemName: "power") }
                .buttonStyle(InstrumentButton(active: band.enabled, signal: Display.gain))
                .accessibilityLabel(band.enabled ? "Disable band" : "Enable band")
            Button {
                model.removeBand(index)
                close()
            } label: { Image(systemName: "xmark").frame(minWidth: 10) }
            .accessibilityLabel("Remove band")
        }
    }

    private var segmentDivider: some View {
        Rectangle().fill(Display.edge).frame(width: 1, height: 28)
    }

    private func binding<T>(_ field: WritableKeyPath<Band, T>, _ fallback: T) -> Binding<T> {
        Binding {
            model.bands.indices.contains(index) ? model.bands[index][keyPath: field] : fallback
        } set: { value in
            model.editBand(index) {
                $0[keyPath: field] = value
                if field == \Band.q { $0.bandwidth = nil }
            }
        }
    }
}

private struct BandSegment: ButtonStyle {
    let selected: Bool
    let width: CGFloat

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .frame(width: width, height: 28)
            .foregroundStyle(selected ? Display.black : Display.dim)
            .background(selected ? Display.ink : Display.ink.opacity(configuration.isPressed ? 0.13 : 0))
            .contentShape(Rectangle())
    }
}

private extension View {
    func segmentOutline() -> some View {
        let outline = RoundedRectangle(cornerRadius: 4)
        return clipShape(outline).overlay { outline.strokeBorder(Display.edge).allowsHitTesting(false) }
    }
}
