import AppKit
import OSLog
import SwiftUI

final class EditorActivation {
    private let log = Logger(subsystem: "org.massiveeq.MassiveEQ", category: "Editor")
    private weak var editor: NSWindow?
    private var pending: DispatchWorkItem?

    func attach(_ window: NSWindow) {
        editor = window
    }

    func open(_ requestWindow: @escaping () -> Void) {
        pending?.cancel()
        if bringForward() { return }
        // A menu item can be clicked before SwiftUI has attached the scene.
        // Let the scene register, then retry once in the active session.
        NSApp.activate()
        requestWindow()
        check(requestWindow, retry: true)
    }

    private func bringForward() -> Bool {
        guard let editor, editor.isVisible || editor.isMiniaturized else { return false }
        NSApp.activate()
        if editor.isMiniaturized { editor.deminiaturize(nil) }
        editor.makeKeyAndOrderFront(nil)
        return true
    }

    private func check(_ requestWindow: @escaping () -> Void, retry: Bool) {
        let task = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.pending = nil
            if self.bringForward() { return }
            if retry {
                requestWindow()
                self.check(requestWindow, retry: false)
            } else {
                self.log.error("Open MassiveEQ from the menu bar failed: the editor window did not appear.")
            }
        }
        pending = task
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(retry ? 300 : 700), execute: task)
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let model = AppModel(library: ProfileLibrary(directory:
        ProcessInfo.processInfo.environment["MASSIVEEQ_DATA_DIR"].map { URL(fileURLWithPath: $0) }
            ?? ProfileLibrary.defaultDirectory
    ))
    let editorActivation = EditorActivation()
    let updates = AppUpdates()
    private var control: ControlSocket?
    private var restartRequested = false

    func applicationDidFinishLaunching(_ notification: Notification) {
        updates.start()
        do {
            control = try ControlSocket { [model] in try model.command($0) }
            model.start()
        } catch {
            model.report(error)
            NSLog("MassiveEQ controls: %@", error.localizedDescription)
        }
    }

    func applicationDidBecomeActive(_ notification: Notification) {
        updates.checkInstalled()
    }

    func restartAfterUpdate() {
        restartRequested = true
        NSApp.terminate(nil)
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard model.dirty else { return .terminateNow }
        model.confirmLeaving { [weak self] proceed in
            DispatchQueue.main.async {
                if !proceed { self?.restartRequested = false }
                sender.reply(toApplicationShouldTerminate: proceed)
            }
        }
        return .terminateLater
    }

    func applicationWillTerminate(_ notification: Notification) {
        guard restartRequested else { return }
        do { try updates.relaunchAfterExit() }
        catch { NSLog("MassiveEQ restart: %@", error.localizedDescription) }
    }
}

struct MassiveEQApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @AppStorage("showMenuBarControls") private var showMenuBarControls = true

    var body: some Scene {
        Window("MassiveEQ", id: "editor") {
            Editor(model: delegate.model, updates: delegate.updates, restart: delegate.restartAfterUpdate)
                .background(EditorWindowClose(model: delegate.model, attached: delegate.editorActivation.attach))
                .toolbarBackground(Color.black, for: .windowToolbar)
                .toolbarBackground(.visible, for: .windowToolbar)
        }
        .defaultSize(width: 1150, height: 700)
        .commands {
            CommandGroup(after: .toolbar) {
                Toggle("Show MassiveEQ in Menu Bar", isOn: $showMenuBarControls)
            }
        }
        Settings {
            AccountPanel(model: delegate.model)
                .preferredColorScheme(.dark)
        }
        MenuBarExtra(isInserted: $showMenuBarControls) {
            QuickControls(model: delegate.model, editorActivation: delegate.editorActivation)
        } label: {
            Image(nsImage: menuBarMonogram)
                .accessibilityLabel("MassiveEQ")
        }
    }
}

private struct EditorWindowClose: NSViewRepresentable {
    let model: AppModel
    let attached: (NSWindow) -> Void

    func makeNSView(context: Context) -> WindowView {
        WindowView(model: model, attached: attached)
    }

    func updateNSView(_ view: WindowView, context: Context) {}

    final class WindowView: NSView {
        private let gate: CloseGate
        private let attached: (NSWindow) -> Void

        init(model: AppModel, attached: @escaping (NSWindow) -> Void) {
            gate = CloseGate(model: model)
            self.attached = attached
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            attached(window)
            guard window.delegate !== gate else { return }
            gate.previous = window.delegate
            window.delegate = gate
        }
    }

    final class CloseGate: NSObject, NSWindowDelegate {
        weak var previous: NSWindowDelegate?
        weak var model: AppModel?

        init(model: AppModel) { self.model = model }

        override func responds(to selector: Selector!) -> Bool {
            super.responds(to: selector) || previous?.responds(to: selector) == true
        }

        override func forwardingTarget(for selector: Selector!) -> Any? {
            if previous?.responds(to: selector) == true { return previous }
            return super.forwardingTarget(for: selector)
        }

        func windowShouldClose(_ sender: NSWindow) -> Bool {
            guard let model, model.dirty else { return previous?.windowShouldClose?(sender) ?? true }
            model.confirmLeaving(in: sender) { [weak self, weak sender] proceed in
                guard proceed, let sender, self?.previous?.windowShouldClose?(sender) != false else { return }
                sender.close()
            }
            return false
        }
    }
}

private struct QuickControls: View {
    @ObservedObject var model: AppModel
    let editorActivation: EditorActivation
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Text(model.output?.name ?? "No audio output")
        Button(model.state.globalBypass || model.audioState == "Audio unavailable" ? "Enable EQ" : "Bypass EQ",
               action: model.toggleEngine)
        Menu("Output profile") {
            Button("None") { model.assign(nil) }
            ForEach(model.state.profiles) { profile in
                Button {
                    model.assign(profile.id)
                } label: {
                    if model.assignedID == profile.id { Label(profile.name, systemImage: "checkmark") }
                    else { Text(profile.name) }
                }
            }
        }
        .disabled(model.output == nil)
        Divider()
        Button("Open MassiveEQ") {
            editorActivation.open { openWindow(id: "editor") }
        }
        SettingsLink { Text("Account and Sync…") }
        Toggle("Open at Login", isOn: Binding(
            get: { model.loginEnabled }, set: model.setLogin
        ))
        Button("Quit MassiveEQ") { NSApp.terminate(nil) }
            .keyboardShortcut("q")
    }
}

/// The pixel "M" from the wordmark, as a template image so the menu bar
/// tints it for light, dark and highlighted states.
private let menuBarMonogram: NSImage = {
    // crates/massiveeq/assets/monogram.svg, a 444×815 outline.
    let outline: [(CGFloat, CGFloat)] = [
        (0, 0), (74, 0), (74, 123), (135, 123), (135, 309), (197, 309), (197, 556),
        (248, 556), (248, 309), (310, 309), (310, 123), (372, 123), (372, 0), (444, 0),
        (444, 815), (372, 815), (372, 319), (321, 319), (321, 567), (259, 567),
        (259, 752), (186, 752), (186, 567), (125, 567), (125, 319), (74, 319),
        (74, 815), (0, 815),
    ]
    let height: CGFloat = 15
    let scale = height / 815
    let image = NSImage(size: NSSize(width: (444 * scale).rounded(.up), height: height),
                        flipped: true) { _ in
        let path = NSBezierPath()
        for (index, point) in outline.enumerated() {
            let scaled = NSPoint(x: point.0 * scale, y: point.1 * scale)
            if index == 0 { path.move(to: scaled) } else { path.line(to: scaled) }
        }
        path.close()
        NSColor.black.setFill()
        path.fill()
        return true
    }
    image.isTemplate = true
    image.accessibilityDescription = "MassiveEQ"
    return image
}()
