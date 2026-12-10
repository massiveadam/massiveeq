import AppKit
import CryptoKit
import Darwin
import Foundation
import Security
import SwiftUI

struct MacVersion: Comparable, Sendable {
    let numbers: [Int]

    init?(_ text: String) {
        let fields = text.split(separator: ".", omittingEmptySubsequences: false)
        guard fields.count == 3 else { return nil }
        let numbers = fields.compactMap { Int($0) }
        guard numbers.count == 3, numbers.allSatisfy({ $0 >= 0 }),
              numbers.map(String.init).joined(separator: ".") == text else { return nil }
        self.numbers = numbers
    }

    static func < (lhs: Self, rhs: Self) -> Bool {
        lhs.numbers.lexicographicallyPrecedes(rhs.numbers)
    }
}

struct MacBuild: Comparable, Sendable {
    let version: MacVersion
    let number: Int

    static func < (lhs: Self, rhs: Self) -> Bool {
        if lhs.version != rhs.version { return lhs.version < rhs.version }
        return lhs.number < rhs.number
    }
}

private struct InstalledApp {
    let identifier: String
    let build: MacBuild

    init?(_ url: URL) {
        guard let data = try? Data(contentsOf: url.appending(path: "Contents/Info.plist")),
              let info = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
              let identifier = info["CFBundleIdentifier"] as? String,
              let text = info["CFBundleShortVersionString"] as? String, let version = MacVersion(text),
              let buildText = info["CFBundleVersion"] as? String, let number = Int(buildText), number > 0 else {
            return nil
        }
        self.identifier = identifier
        self.build = MacBuild(version: version, number: number)
    }
}

struct MacRelease: Sendable {
    let name: String
    let build: MacBuild
    let specificBuild: Bool
    let page: URL
    let download: URL
    let sha256: String

    private static let repository = "https://github.com/massiveadam/massiveeq/releases"
    private static let feed = URL(string: "https://api.github.com/repos/massiveadam/massiveeq/releases")!

    private struct Entry: Decodable {
        struct Asset: Decodable {
            let name: String
            let state: String
            let browserDownloadUrl: String
            let digest: String?
            let label: String?
        }

        let tagName: String
        let draft: Bool
        let assets: [Asset]
    }

    static func latest(in data: Data, newerThan running: MacBuild) throws -> MacRelease? {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let entries = try decoder.decode([Entry].self, from: data)
        return entries.compactMap { entry -> MacRelease? in
            // Stable releases (vX.Y.Z) and Mac-only previews (macos-vX.Y.Z) both
            // carry a Mac ZIP; the highest version wins.
            guard !entry.draft,
                  let prefix = ["macos-v", "v"].first(where: { entry.tagName.hasPrefix($0) }) else { return nil }
            let name = String(entry.tagName.dropFirst(prefix.count))
            guard let version = MacVersion(name) else { return nil }
            let filename = "MassiveEQ-macOS-\(name).zip"
            let address = "\(repository)/download/\(entry.tagName)/\(filename)"
            guard let asset = entry.assets.first(where: {
                $0.state == "uploaded" && $0.name == filename && $0.browserDownloadUrl == address
            }), let digest = asset.digest, digest.hasPrefix("sha256:") else { return nil }
            let sha256 = String(digest.dropFirst("sha256:".count)).lowercased()
            guard sha256.utf8.count == 64,
                  sha256.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else {
                return nil
            }
            let number = asset.label.flatMap { label -> Int? in
                guard label.hasPrefix("Build "), let number = Int(label.dropFirst(6)), number > 0 else { return nil }
                return number
            }
            let build = MacBuild(version: version, number: number ?? 0)
            guard build > running else { return nil }
            return MacRelease(name: name, build: build, specificBuild: number != nil,
                              page: URL(string: "\(repository)/tag/\(entry.tagName)")!,
                              download: URL(string: address)!, sha256: sha256)
        }.max { $0.build < $1.build }
    }

    static func check(newerThan running: MacBuild) async throws -> MacRelease? {
        var request = URLRequest(url: feed)
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        let (data, response) = try await session.data(for: request)
        try requireSuccess(response)
        return try latest(in: data, newerThan: running)
    }

    fileprivate static let session: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.httpShouldSetCookies = false
        config.urlCredentialStorage = nil
        config.httpAdditionalHeaders = ["User-Agent": "MassiveEQ"]
        config.timeoutIntervalForRequest = 20
        config.timeoutIntervalForResource = 180
        return URLSession(configuration: config)
    }()

    fileprivate static func requireSuccess(_ response: URLResponse) throws {
        guard let response = response as? HTTPURLResponse, response.statusCode == 200 else {
            throw UpdateError.failed("GitHub could not deliver the update. Try again in a moment.")
        }
    }
}

enum UpdateError: LocalizedError {
    case manualInstall
    case failed(String)

    var errorDescription: String? {
        switch self {
        case .manualInstall: return "MassiveEQ cannot write to its installation folder."
        case .failed(let message): return message
        }
    }

    static func needsManualInstall(_ error: Error) -> Bool {
        if case UpdateError.manualInstall = error { return true }
        let error = error as NSError
        if error.domain == NSPOSIXErrorDomain {
            return [EACCES, EPERM, EROFS, ENOTSUP, EXDEV].contains(Int32(error.code))
        }
        if error.domain == NSCocoaErrorDomain, error.code == NSFileWriteNoPermissionError { return true }
        if let cause = error.userInfo[NSUnderlyingErrorKey] as? Error { return needsManualInstall(cause) }
        return false
    }
}

struct MacUpdateSignature: Sendable {
    // kSecCodeSignatureAdhoc from Security/CSCommon.h.
    private static let adHocFlag: UInt32 = 0x0002
    private static let releaseRequirement = """
        identifier "org.massiveeq.MassiveEQ" and certificate leaf = H"e9601e3ccc9cbc926f3eb643632c8071ae2acfe4"
        """
    private let requirement: Data
    private let adHoc: Bool

    init?(_ url: URL) {
        guard let code = Self.code(at: url), let requirement = Self.requirement(of: code) else { return nil }
        var info: CFDictionary?
        guard SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              let flags = (info as? [String: Any])?[kSecCodeInfoFlags as String] as? NSNumber else { return nil }
        self.requirement = requirement
        adHoc = flags.uint32Value & Self.adHocFlag != 0
    }

    func accepts(_ url: URL) -> Bool {
        guard let code = Self.code(at: url) else { return false }
        var pinned: SecRequirement?
        guard SecRequirementCreateWithString(Self.releaseRequirement as CFString, SecCSFlags(), &pinned) == errSecSuccess,
              let pinned,
              SecStaticCodeCheckValidity(code, SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckNestedCode | kSecCSCheckAllArchitectures),
                                         pinned) == errSecSuccess else { return false }
        // An ad hoc build has no certificate to compare. Its only upgrade
        // path is to the pinned release identity.
        if adHoc {
            var expected: CFData?
            guard SecRequirementCopyData(pinned, SecCSFlags(), &expected) == errSecSuccess,
                  let expected else { return false }
            return Self.requirement(of: code) == (expected as Data)
        }
        return Self.requirement(of: code) == requirement
    }

    private static func code(at url: URL) -> SecStaticCode? {
        var code: SecStaticCode?
        guard SecStaticCodeCreateWithPath(url as CFURL, SecCSFlags(), &code) == errSecSuccess else { return nil }
        return code
    }

    private static func requirement(of code: SecStaticCode) -> Data? {
        var requirement: SecRequirement?
        var data: CFData?
        guard SecCodeCopyDesignatedRequirement(code, SecCSFlags(), &requirement) == errSecSuccess,
              let requirement, SecRequirementCopyData(requirement, SecCSFlags(), &data) == errSecSuccess else {
            return nil
        }
        return data as Data?
    }
}

enum MacUpdateInstaller {
    static func install(_ release: MacRelease, at app: URL, bundleID: String,
                        signature: MacUpdateSignature) async throws {
        let files = FileManager.default
        let parent = app.deletingLastPathComponent()
        guard files.isWritableFile(atPath: parent.path) else { throw UpdateError.manualInstall }
        let (archive, response) = try await MacRelease.session.download(from: release.download)
        defer { try? files.removeItem(at: archive) }
        try MacRelease.requireSuccess(response)
        try installArchive(archive, release: release, at: app, bundleID: bundleID, signature: signature)
    }

    static func installArchive(_ archive: URL, release: MacRelease, at app: URL, bundleID: String,
                               signature: MacUpdateSignature) throws {
        guard try checksum(archive) == release.sha256 else {
            throw UpdateError.failed("The download did not match the published checksum. Try downloading it again.")
        }
        let files = FileManager.default
        let parent = app.deletingLastPathComponent()
        let staging = parent.appending(path: ".MassiveEQ-update-\(UUID().uuidString)", directoryHint: .isDirectory)
        try files.createDirectory(at: staging, withIntermediateDirectories: false,
                                  attributes: [.posixPermissions: 0o700])
        var removeStaging = true
        defer { if removeStaging { try? files.removeItem(at: staging) } }
        _ = try run("/usr/bin/ditto", ["-x", "-k", archive.path, staging.path])
        let candidate = staging.appending(path: "MassiveEQ.app", directoryHint: .isDirectory)
        let attributes = try candidate.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
        guard attributes.isDirectory == true, attributes.isSymbolicLink == false,
              let replacement = InstalledApp(candidate), replacement.identifier == bundleID,
              replacement.build.version == release.build.version,
              !release.specificBuild || replacement.build == release.build else {
            throw UpdateError.failed("The download does not contain the expected MassiveEQ version.")
        }
        guard signature.accepts(candidate) else {
            throw UpdateError.failed("The download was not signed with the MassiveEQ release certificate.")
        }
        guard let installed = InstalledApp(app), installed.identifier == bundleID else {
            throw UpdateError.failed("MassiveEQ could not locate the installed app.")
        }
        if installed.build >= replacement.build { return }
        // Both paths are on the same volume. The installed name always resolves
        // to a complete bundle, even if the app exits during the exchange.
        guard renameatx_np(AT_FDCWD, candidate.path, AT_FDCWD, app.path, UInt32(RENAME_SWAP)) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        guard signature.accepts(app) else {
            guard renameatx_np(AT_FDCWD, candidate.path, AT_FDCWD, app.path, UInt32(RENAME_SWAP)) == 0 else {
                removeStaging = false
                throw UpdateError.failed("The installed update failed verification. The previous app is saved at \(candidate.path).")
            }
            throw UpdateError.failed("The installed update failed verification. The previous app was restored.")
        }
    }

    private static func checksum(_ archive: URL) throws -> String {
        let file = try FileHandle(forReadingFrom: archive)
        defer { try? file.close() }
        var hash = SHA256()
        while let data = try file.read(upToCount: 1_048_576), !data.isEmpty { hash.update(data: data) }
        return hash.finalize().map { String(format: "%02x", Int($0)) }.joined()
    }

    private static func run(_ path: String, _ arguments: [String]) throws -> String {
        let process = Process()
        let output = Pipe()
        process.executableURL = URL(fileURLWithPath: path)
        process.arguments = arguments
        process.standardOutput = output
        process.standardError = output
        try process.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else {
            throw UpdateError.failed("The downloaded app failed verification. Try downloading it again.")
        }
        return String(decoding: data, as: UTF8.self)
    }
}

struct BrewInstall {
    let executable: String

    static func containing(_ app: URL) -> BrewInstall? {
        let path = app.resolvingSymlinksInPath().path
        let files = FileManager.default
        for prefix in ["/opt/homebrew", "/usr/local"] {
            let executable = "\(prefix)/bin/brew"
            let room = "\(prefix)/Caskroom/massiveeq"
            guard files.isExecutableFile(atPath: executable), files.fileExists(atPath: "\(room)/.metadata") else {
                continue
            }
            let config = URL(fileURLWithPath: "\(room)/.metadata/config.json")
            let data = try? Data(contentsOf: config)
            let settings = data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
            let appdir = ["explicit", "env", "default"].lazy.compactMap {
                (settings?[$0] as? [String: Any])?["appdir"] as? String
            }.first ?? "/Applications"
            let target = URL(fileURLWithPath: appdir).appending(path: "MassiveEQ.app").resolvingSymlinksInPath()
            if path == target.path || path.hasPrefix(room + "/") {
                return BrewInstall(executable: executable)
            }
        }
        return nil
    }

    func openUpgrade() throws {
        let files = FileManager.default
        let directory = files.temporaryDirectory.appending(path: "massiveeq-brew-\(UUID().uuidString)")
        try files.createDirectory(at: directory, withIntermediateDirectories: false,
                                  attributes: [.posixPermissions: 0o700])
        let script = directory.appending(path: "Update MassiveEQ.command")
        do {
            // The brew path is selected from fixed install prefixes above.
            try """
                #!/bin/bash
                /bin/rm -f -- "$0"
                /bin/rmdir -- "$(/usr/bin/dirname -- "$0")"
                if "\(executable)" upgrade --cask massiveadam/massiveeq/massiveeq; then
                    printf '\\nClick RESTART in MassiveEQ after the update finishes.\\n'
                else
                    printf '\\nHomebrew could not finish the update. Review its output above.\\n'
                fi
                read -rp 'Press Enter to close. ' _
                """.write(to: script, atomically: false, encoding: .utf8)
            try files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: script.path)
            let terminal = Process()
            terminal.executableURL = URL(fileURLWithPath: "/usr/bin/open")
            terminal.arguments = ["-b", "com.apple.Terminal", script.path]
            try terminal.run()
        } catch {
            try? files.removeItem(at: directory)
            throw error
        }
    }
}

@MainActor
final class AppUpdates: ObservableObject {
    enum State {
        case hidden, available(MacRelease), installing, restart
    }

    @Published private(set) var state = State.hidden
    @Published var error: String?
    private let app = Bundle.main.bundleURL.resolvingSymlinksInPath()
    private let running: InstalledApp?
    private let signature: MacUpdateSignature?
    private var checks: Task<Void, Never>?
    private var folderWatch: DispatchSourceFileSystemObject?

    init() {
        running = InstalledApp(app)
        signature = MacUpdateSignature(app)
    }

    func start() {
        guard checks == nil, let running else { return }
        let descriptor = open(app.deletingLastPathComponent().path, O_EVTONLY)
        if descriptor >= 0 {
            let watch = DispatchSource.makeFileSystemObjectSource(fileDescriptor: descriptor, eventMask: .write,
                                                                  queue: .main)
            watch.setEventHandler { [weak self] in self?.checkInstalled() }
            watch.setCancelHandler { close(descriptor) }
            watch.resume()
            folderWatch = watch
        }
        checks = Task { [weak self] in
            while !Task.isCancelled {
                guard self != nil else { return }
                await self?.checkRelease(newerThan: running.build)
                do { try await Task.sleep(for: .seconds(86_400)) } catch { return }
            }
        }
    }

    private func checkRelease(newerThan build: MacBuild) async {
        checkInstalled()
        if case .restart = state { return }
        guard let release = try? await MacRelease.check(newerThan: build) else { return }
        switch state {
        case .hidden, .available: state = .available(release)
        case .installing, .restart: break
        }
    }

    func checkInstalled() {
        guard let running, let installed = InstalledApp(app),
              installed.identifier == running.identifier, installed.build > running.build else { return }
        if case .restart = state { return }
        state = .restart
    }

    func update() {
        guard case .available(let release) = state, let running else { return }
        if let brew = BrewInstall.containing(app) {
            do { try brew.openUpgrade() } catch {
                self.error = "Open Terminal and run brew upgrade --cask massiveadam/massiveeq/massiveeq."
            }
            return
        }
        guard let signature else {
            NSWorkspace.shared.open(release.page)
            return
        }
        state = .installing
        Task {
            do {
                try await MacUpdateInstaller.install(release, at: app, bundleID: running.identifier,
                                                     signature: signature)
                state = .restart
            } catch {
                if case .installing = state { state = .available(release) }
                if UpdateError.needsManualInstall(error) {
                    NSWorkspace.shared.open(release.page)
                } else {
                    self.error = error.localizedDescription
                }
            }
        }
    }

    func relaunchAfterExit() throws {
        let helper = Process()
        helper.executableURL = URL(fileURLWithPath: "/bin/sh")
        helper.arguments = ["-c", """
            while /bin/kill -0 "$1" 2>/dev/null; do /bin/sleep 0.1; done
            shift
            exec /usr/bin/open -n "$@"
            """, "massiveeq-restart", String(ProcessInfo.processInfo.processIdentifier)]
        if let dataPath = ProcessInfo.processInfo.environment["MASSIVEEQ_DATA_DIR"] {
            helper.arguments?.append(contentsOf: ["--env", "MASSIVEEQ_DATA_DIR=\(dataPath)"])
        }
        helper.arguments?.append(app.path)
        try helper.run()
    }
}

struct AppUpdateButton: View {
    @ObservedObject var updates: AppUpdates
    let restart: () -> Void

    var body: some View {
        Group {
            switch updates.state {
            case .hidden:
                EmptyView()
            case .available(let release):
                Button("UPDATE", action: updates.update)
                    .help("Update MassiveEQ to \(release.name)")
            case .installing:
                Button("UPDATING…") {}.disabled(true)
            case .restart:
                Button("RESTART", action: restart)
                    .help("Relaunch MassiveEQ to finish updating")
            }
        }
        .buttonStyle(InstrumentButton(active: true, caps: true))
        .alert("MassiveEQ update", isPresented: Binding(
            get: { updates.error != nil }, set: { if !$0 { updates.error = nil } }
        )) {
            Button("OK", role: .cancel) { updates.error = nil }
        } message: {
            Text(updates.error ?? "")
        }
    }
}
