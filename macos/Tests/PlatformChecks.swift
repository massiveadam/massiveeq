import Foundation
import Security

struct AudioError: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

@main struct Checks {
    static func main() throws {
        let directory = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let marker = URL(fileURLWithPath: CommandLine.arguments[2])
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: directory) }
        let credentials = SyncCredentials(directory: directory)
        defer { try? credentials.store(nil) }
        guard try credentials.load() == nil else { fatalError("test account must be unused") }
        try credentials.store("temporary-check-credential")
        guard try credentials.load() == "temporary-check-credential" else { fatalError("Keychain read") }
        try credentials.store("updated-check-credential")
        guard try credentials.load() == "updated-check-credential" else { fatalError("Keychain update") }
        try credentials.store(nil)
        guard try credentials.load() == nil else { fatalError("Keychain delete") }
        let state = directory.appending(path: "sync.json")
        try Data(#"{"server":"https://sync.massiveeq.org","token":"temporary-check-credential","device":"Mac","cursor":0,"profiles":{}}"#.utf8).write(to: state)
        func request(_ message: String) throws -> [String: Any] {
            guard let response = try SyncCredentials.request(directory: directory, json: message) else { fatalError("missing bridge result") }
            defer { meq_string_free(response) }
            let result = try JSONSerialization.jsonObject(with: Data(bytes: response, count: strlen(response))) as! [String: Any]
            guard result["error"] == nil else { fatalError("bridge request failed") }
            return result["ok"] as! [String: Any]
        }
        guard try request(#"{"op":"status"}"#)["signed_in"] as? Bool == true else { fatalError("migration status") }
        guard try credentials.load() == "temporary-check-credential" else { fatalError("migration credential") }
        guard !(try String(contentsOf: state, encoding: .utf8)).contains("temporary-check-credential") else { fatalError("migration metadata") }
        guard try request(#"{"op":"set_server","server":"https://example.org"}"#)["signed_in"] as? Bool == false,
              try credentials.load() == nil else { fatalError("server-change sign out") }
        let socketDirectory = directory.appending(path: "control")
        let server = try ControlSocket(directory: socketDirectory) { arguments in
            try JSONEncoder().encode(arguments)
        }
        var reply: Result<Data, Error>?
        DispatchQueue.global().async {
            let result = Result { try ControlSocket.send(["status"], directory: socketDirectory) }
            DispatchQueue.main.async { reply = result }
        }
        let deadline = Date().addingTimeInterval(10)
        while reply == nil && Date() < deadline {
            RunLoop.current.run(until: Date().addingTimeInterval(0.01))
        }
        guard let reply, try JSONDecoder().decode([String].self, from: reply.get()) == ["status"] else {
            fatalError("same-user control socket")
        }
        withExtendedLifetime(server) {}
        try Data("passed\n".utf8).write(to: marker)
        print("Keychain operations, token migration, and same-user control socket passed.")
    }
}
