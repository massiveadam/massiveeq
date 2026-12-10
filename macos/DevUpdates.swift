import AppKit
import Darwin
import Foundation
import Security

private let appID = "org.massiveeq.MassiveEQ"
private let appName = "MassiveEQ.app"
private let files = FileManager.default

private struct UpdateError: LocalizedError {
    let errorDescription: String?
    init(_ message: String) { errorDescription = message }
}

private struct Installation: Codable {
    let path: String
    var fingerprint: String
    let requirement: Data?
}

private struct Pending: Codable {
    let directory: UUID
    let fingerprint: String
    let build: String
}

private struct BundleIdentity {
    let requirement: Data
    let fingerprint: String
    let build: String
}

private final class UpdateStore {
    let root: URL
    private var config: URL { root.appending(path: "installation.json") }
    private var receipt: URL { root.appending(path: "pending.json") }
    private var counter: URL { root.appending(path: "build-number.json") }
    private var queue: URL { root.appending(path: "queue", directoryHint: .isDirectory) }
    private var previous: URL { root.appending(path: "Previous.app", directoryHint: .isDirectory) }

    init(root: URL) { self.root = root }

    func configure(app url: URL) throws {
        let app = url.standardizedFileURL.resolvingSymlinksInPath()
        guard app.lastPathComponent == appName,
              !app.path.hasPrefix("/private/var/folders/"),
              files.isWritableFile(atPath: app.deletingLastPathComponent().path) else {
            throw UpdateError("Choose a writable MassiveEQ.app outside App Translocation.")
        }
        let identity = try identify(app, verify: true)
        if files.fileExists(atPath: config.path) {
            let old: Installation = try read(config)
            if old.path != app.path, let pending = try readPending() { try finish(pending) }
        }
        try write(Installation(path: app.path, fingerprint: identity.fingerprint, requirement: identity.requirement), to: config)
    }

    func disable() throws {
        try remove(config)
        if let pending = try readPending() { try finish(pending) }
    }

    func nextBuildNumber() throws -> Int {
        guard files.fileExists(atPath: config.path) else { return 1 }
        let installed: Installation = try read(config)
        let current = try identify(URL(fileURLWithPath: installed.path), verify: false)
        let last: Int = try files.fileExists(atPath: counter.path) ? read(counter) : 0
        let pending = try readPending().flatMap { Int($0.build) } ?? 0
        let next = max(last, pending, Int(current.build) ?? 0) + 1
        try write(next, to: counter)
        return next
    }

    func stage(_ source: URL, whenEnabled: Bool = false) throws {
        if whenEnabled && !files.fileExists(atPath: config.path) { return }
        let installed: Installation = try read(config)
        let app = URL(fileURLWithPath: installed.path)
        let current = try identify(app, verify: false)
        guard let requirement = installed.requirement else {
            throw UpdateError("Re-enable development updates to confirm this app's signing identity.")
        }
        guard current.fingerprint == installed.fingerprint else {
            throw UpdateError("The installed copy changed. Re-enable development updates for that copy.")
        }
        let identity = try identify(source, verify: true, requirement: requirement)
        let earlier: Pending? = try readPending()
        if identity.fingerprint == current.fingerprint {
            print("The installed app already matches this build.")
            return
        }
        if let candidate = Int(identity.build),
           candidate < max(Int(current.build) ?? 0, earlier.flatMap({ Int($0.build) }) ?? 0) {
            let message = "Build \(identity.build) is older than the installed or staged build."
            if whenEnabled { print(message); return }
            throw UpdateError(message)
        }
        if let earlier, earlier.fingerprint == identity.fingerprint,
           (try? identify(stagedApp(earlier), verify: true, requirement: requirement).fingerprint) == identity.fingerprint {
            print("This build is already staged.")
            return
        }
        let staged = Pending(directory: UUID(), fingerprint: identity.fingerprint, build: identity.build)
        let folder = queue.appending(path: staged.directory.uuidString, directoryHint: .isDirectory)
        try files.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        do {
            let copy = folder.appending(path: appName)
            try files.copyItem(at: source, to: copy)
            guard try identify(copy, verify: true, requirement: requirement).fingerprint == staged.fingerprint else {
                throw UpdateError("The staged app signature changed while it was being copied.")
            }
            try write(staged, to: receipt)
        } catch {
            try? files.removeItem(at: folder)
            throw error
        }
        if let earlier { try? discard(earlier) }
        print("Staged MassiveEQ build \(staged.build). It will install after MassiveEQ quits.")
    }

    // Returns a status change for the agent log. The queue remains intact on
    // failure so the same update can be retried after its blocker is resolved.
    func apply() throws -> String? {
        guard files.fileExists(atPath: config.path), let pending = try readPending() else { return nil }
        var installed: Installation = try read(config)
        let app = URL(fileURLWithPath: installed.path)
        guard let requirement = installed.requirement else {
            throw UpdateError("Re-enable development updates to confirm this app's signing identity.")
        }
        let current = try identify(app, verify: true, requirement: requirement)
        if current.fingerprint == pending.fingerprint {
            installed.fingerprint = pending.fingerprint
            try write(installed, to: config)
            try finish(pending)
            return "MassiveEQ build \(pending.build) is installed."
        }
        guard current.fingerprint == installed.fingerprint else {
            throw UpdateError("The installed copy was replaced outside development updates. Re-enable updates for that copy.")
        }
        if running(app) { return nil }

        let staged = stagedApp(pending)
        guard try identify(staged, verify: true, requirement: requirement).fingerprint == pending.fingerprint else {
            throw UpdateError("The staged app signature does not match the update record.")
        }

        // Place the replacement on the destination volume before the exchange.
        // macOS keeps the old bundle intact if the atomic exchange fails.
        let work = app.deletingLastPathComponent()
            .appending(path: ".massiveeq-install-\(UUID().uuidString)", directoryHint: .isDirectory)
        try files.createDirectory(at: work, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        var removeWork = true
        defer { if removeWork { try? files.removeItem(at: work) } }
        let replacement = work.appending(path: appName)
        try files.copyItem(at: staged, to: replacement)
        guard try identify(replacement, verify: true, requirement: requirement).fingerprint == pending.fingerprint else {
            throw UpdateError("The replacement app signature does not match the staged copy.")
        }
        if running(app) { return nil }
        guard try identify(app, verify: false).fingerprint == current.fingerprint else {
            throw UpdateError("MassiveEQ changed while the updater was preparing the replacement.")
        }
        try preserve(app)
        if running(app) { return nil }

        guard renameatx_np(AT_FDCWD, app.path, AT_FDCWD, replacement.path, UInt32(RENAME_SWAP)) == 0 else {
            throw UpdateError("Could not install the update: \(String(cString: strerror(errno))).")
        }
        do {
            guard try identify(app, verify: true, requirement: requirement).fingerprint == pending.fingerprint else {
                throw UpdateError("The installed app signature changed.")
            }
        } catch {
            guard renameatx_np(AT_FDCWD, app.path, AT_FDCWD, replacement.path, UInt32(RENAME_SWAP)) == 0 else {
                removeWork = false
                throw UpdateError("The installed update failed verification. The previous app is saved at \(replacement.path).")
            }
            throw error
        }
        installed.fingerprint = pending.fingerprint
        try write(installed, to: config)
        try finish(pending)
        return "Installed MassiveEQ build \(pending.build)."
    }

    func status() throws {
        guard files.fileExists(atPath: config.path) else {
            print("MassiveEQ development updates are disabled.")
            return
        }
        let installed: Installation = try read(config)
        let app = URL(fileURLWithPath: installed.path)
        let current = try identify(app, verify: false)
        print("Managed app: \(app.path)")
        print("Installed build: \(current.build) [\(current.fingerprint.prefix(12))]")
        for launched in NSRunningApplication.runningApplications(withBundleIdentifier: appID) {
            guard !launched.isTerminated, let url = launched.bundleURL else { continue }
            let location = url.standardizedFileURL.resolvingSymlinksInPath()
            let marker = location.path == app.path ? "" : " (outside the update path)"
            print("Running app: \(location.path)\(marker)")
        }
        if let pending = try readPending() {
            let waiting = running(app) ? "waiting for MassiveEQ to quit" : "ready to install"
            print("Staged build: \(pending.build) [\(pending.fingerprint.prefix(12))], \(waiting)")
        } else {
            print("No pending update.")
        }
        if files.fileExists(atPath: previous.path) {
            print("Previous app: \(previous.path)")
        }
    }

    func locked<T>(_ action: () throws -> T) throws -> T {
        try files.createDirectory(at: root, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let info = try files.attributesOfItem(atPath: root.path)
        let permissions = (info[.posixPermissions] as? NSNumber)?.intValue ?? 0o777
        guard (info[.ownerAccountID] as? NSNumber)?.uint32Value == getuid(),
              permissions & 0o077 == 0 else {
            throw UpdateError("The development update directory must belong to this user and be private.")
        }
        let lock = open(root.appending(path: "lock").path, O_CREAT | O_RDWR | O_CLOEXEC | O_NOFOLLOW, 0o600)
        guard lock >= 0 else { throw UpdateError("Could not open the update lock.") }
        defer { close(lock) }
        guard flock(lock, LOCK_EX) == 0 else { throw UpdateError("Could not lock the update queue.") }
        return try action()
    }

    private func identify(_ app: URL, verify: Bool, requirement expected: Data? = nil) throws -> BundleIdentity {
        let plist = app.appending(path: "Contents/Info.plist")
        guard app.pathExtension == "app",
              let data = try? Data(contentsOf: plist),
              let metadata = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
              metadata["CFBundleIdentifier"] as? String == appID,
              metadata["CFBundleExecutable"] as? String == "MassiveEQ",
              let build = metadata["CFBundleVersion"] as? String else {
            throw UpdateError("Expected a MassiveEQ app bundle at \(app.path).")
        }

        var staticCode: SecStaticCode?
        let flags = SecCSFlags(rawValue: 0)
        guard SecStaticCodeCreateWithPath(app as CFURL, flags, &staticCode) == errSecSuccess,
              let staticCode else { throw UpdateError("The app has no readable code signature.") }
        var designated: SecRequirement?
        var requirementData: CFData?
        guard SecCodeCopyDesignatedRequirement(staticCode, flags, &designated) == errSecSuccess,
              let designated,
              SecRequirementCopyData(designated, flags, &requirementData) == errSecSuccess,
              let requirementData else { throw UpdateError("Could not read the app signing requirement.") }
        var pinned: SecRequirement?
        if let expected {
            guard (requirementData as Data) == expected,
                  SecRequirementCreateWithData(expected as CFData, flags, &pinned) == errSecSuccess else {
                throw UpdateError("The app does not match the configured signing identity.")
            }
        }
        if verify || expected != nil {
            let validation = SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckNestedCode | kSecCSCheckAllArchitectures)
            guard SecStaticCodeCheckValidity(staticCode, validation, pinned) == errSecSuccess else {
                throw UpdateError("The app failed strict code signature verification.")
            }
        }
        var info: CFDictionary?
        guard SecCodeCopySigningInformation(staticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              let fingerprint = (info as? [String: Any])?[kSecCodeInfoUnique as String] as? Data,
              !fingerprint.isEmpty else { throw UpdateError("Could not read the app signature fingerprint.") }
        return BundleIdentity(requirement: requirementData as Data, fingerprint: fingerprint.map { String(format: "%02x", $0) }.joined(), build: build)
    }

    private func running(_ app: URL) -> Bool {
        NSRunningApplication.runningApplications(withBundleIdentifier: appID).contains { process in
            !process.isTerminated
                && process.bundleURL?.standardizedFileURL.resolvingSymlinksInPath().path == app.path
        }
    }

    private func preserve(_ app: URL) throws {
        let backup = root.appending(path: "Previous-\(UUID().uuidString).app")
        defer { try? remove(backup) }
        try files.copyItem(at: app, to: backup)
        if files.fileExists(atPath: previous.path) {
            guard renameatx_np(AT_FDCWD, previous.path, AT_FDCWD, backup.path, UInt32(RENAME_SWAP)) == 0 else {
                throw UpdateError("Could not replace the previous-build backup.")
            }
        } else {
            try files.moveItem(at: backup, to: previous)
        }
    }

    private func readPending() throws -> Pending? {
        try files.fileExists(atPath: receipt.path) ? read(receipt) : nil
    }

    private func finish(_ pending: Pending) throws {
        try remove(receipt)
        try? discard(pending)
    }

    private func stagedApp(_ pending: Pending) -> URL {
        queue.appending(path: pending.directory.uuidString).appending(path: appName)
    }

    private func discard(_ pending: Pending) throws {
        try remove(queue.appending(path: pending.directory.uuidString))
    }

    private func remove(_ url: URL) throws {
        if files.fileExists(atPath: url.path) { try files.removeItem(at: url) }
    }

    private func read<T: Decodable>(_ url: URL) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(contentsOf: url))
    }

    private func write<T: Encodable>(_ value: T, to url: URL) throws {
        try JSONEncoder().encode(value).write(to: url, options: [.atomic])
    }
}

private func runAgent(_ store: UpdateStore) {
    var lastError: String?
    let poll = {
        do {
            if let status = try store.locked({ try store.apply() }) { NSLog("%@", status) }
            lastError = nil
        } catch {
            let message = error.localizedDescription
            if lastError != message { NSLog("MassiveEQ update: %@", message) }
            lastError = message
        }
    }
    let workspace = NSWorkspace.shared.notificationCenter
    let observer = workspace.addObserver(forName: NSWorkspace.didTerminateApplicationNotification,
                                         object: nil, queue: .main) { _ in poll() }
    let timer = Timer.scheduledTimer(withTimeInterval: 5, repeats: true) { _ in poll() }
    poll()
    RunLoop.main.run()
    timer.invalidate()
    workspace.removeObserver(observer)
}

private func run() throws {
    let arguments = Array(CommandLine.arguments.dropFirst())
    guard arguments.count >= 2 else { throw UpdateError("Expected a state directory and a command.") }
    let root = URL(fileURLWithPath: arguments[0], isDirectory: true)
    let store = UpdateStore(root: root)
    let command = arguments[1]
    if command == "agent", arguments.count == 2 {
        runAgent(store)
        return
    }
    try store.locked {
        switch (command, arguments.count) {
        case ("enable", 3): try store.configure(app: URL(fileURLWithPath: arguments[2], isDirectory: true))
        case ("next-build-number", 2): print(try store.nextBuildNumber())
        case ("stage", 3): try store.stage(URL(fileURLWithPath: arguments[2], isDirectory: true))
        case ("stage-if-enabled", 3):
            try store.stage(URL(fileURLWithPath: arguments[2], isDirectory: true), whenEnabled: true)
        case ("apply", 2): if let status = try store.apply() { print(status) }
        case ("status", 2): try store.status()
        case ("disable", 2): try store.disable()
        default: throw UpdateError("Unknown development update command.")
        }
    }
}

do { try run() }
catch {
    FileHandle.standardError.write(Data((error.localizedDescription + "\n").utf8))
    exit(1)
}
