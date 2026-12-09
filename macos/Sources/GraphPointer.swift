import SwiftUI

// AppKit supplies mouse, wheel and cursor events through one surface. The
// SwiftUI panel and dock sit above this view and keep their own gestures.
struct GraphPointer: NSViewRepresentable {
    enum Event {
        case hover, leave, press(Int), drag, release, secondary, scroll(CGFloat)
    }

    let area: CGRect
    let cursor: (CGPoint) -> NSCursor
    let handle: (Event, CGPoint) -> Void

    func makeNSView(context: Context) -> Surface { Surface() }

    func updateNSView(_ view: Surface, context: Context) {
        let areaChanged = view.area != area
        view.area = area
        view.cursor = cursor
        view.handle = handle
        if areaChanged { view.updateTrackingAreas() }
        view.updateCursor()
    }

    final class Surface: NSView {
        var area = CGRect.zero
        var cursor: ((CGPoint) -> NSCursor)?
        var handle: ((Event, CGPoint) -> Void)?
        private var tracking: NSTrackingArea?
        private var pointer: CGPoint?
        override var isFlipped: Bool { true }

        override func hitTest(_ point: NSPoint) -> NSView? {
            let local = convert(point, from: superview)
            return area.contains(local) ? super.hitTest(point) : nil
        }

        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            if let tracking { removeTrackingArea(tracking) }
            guard !area.isEmpty else { tracking = nil; return }
            let tracking = NSTrackingArea(rect: area, options: [.mouseEnteredAndExited, .mouseMoved, .cursorUpdate,
                                                                .activeInKeyWindow, .enabledDuringMouseDrag],
                                          owner: self, userInfo: nil)
            addTrackingArea(tracking)
            self.tracking = tracking
        }

        func updateCursor() {
            guard window?.isKeyWindow == true, let pointer, let next = cursor?(pointer),
                  NSCursor.current !== next else { return }
            next.set()
        }

        private func deliver(_ event: NSEvent, as kind: Event) {
            let local = convert(event.locationInWindow, from: nil)
            pointer = local
            handle?(kind, local)
            updateCursor()
        }

        override func mouseEntered(with event: NSEvent) { deliver(event, as: .hover) }
        override func mouseMoved(with event: NSEvent) { deliver(event, as: .hover) }
        override func cursorUpdate(with event: NSEvent) { deliver(event, as: .hover) }
        override func mouseExited(with event: NSEvent) {
            pointer = nil
            handle?(.leave, .zero)
            NSCursor.arrow.set()
        }
        override func mouseDown(with event: NSEvent) {
            deliver(event, as: event.modifierFlags.contains(.control) ? .secondary : .press(event.clickCount))
        }
        override func mouseDragged(with event: NSEvent) { deliver(event, as: .drag) }
        override func mouseUp(with event: NSEvent) { deliver(event, as: .release) }
        override func rightMouseDown(with event: NSEvent) { deliver(event, as: .secondary) }
        override func scrollWheel(with event: NSEvent) {
            let delta = event.hasPreciseScrollingDeltas ? event.scrollingDeltaY / 8 : event.scrollingDeltaY
            deliver(event, as: .scroll(delta))
        }
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if window == nil, pointer != nil {
                pointer = nil
                NSCursor.arrow.set()
            }
        }
    }
}
