import Darwin
import Foundation
import Network

private let maxMessageSize = 1_048_576

private func socketDirectory() throws -> URL {
    let length = confstr(_CS_DARWIN_USER_TEMP_DIR, nil, 0)
    guard length > 1 else { throw AudioError("The user’s temporary directory is unavailable.") }
    var bytes = [CChar](repeating: 0, count: length)
    guard confstr(_CS_DARWIN_USER_TEMP_DIR, &bytes, length) == length else {
        throw AudioError("The user’s temporary directory is unavailable.")
    }
    return URL(fileURLWithPath: String(cString: bytes))
        .appending(path: "MassiveEQ", directoryHint: .isDirectory)
}

private func receiveLine(
    _ connection: NWConnection, buffer: Data = Data(), completion: @escaping (Result<Data, Error>) -> Void
) {
    connection.receive(minimumIncompleteLength: 1, maximumLength: 16_384) { data, _, finished, error in
        if let error { return completion(.failure(error)) }
        var message = buffer
        if let data { message.append(data) }
        if message.count > maxMessageSize {
            return completion(.failure(AudioError("The control message is too large.")))
        }
        if let end = message.firstIndex(of: 10) {
            return completion(.success(Data(message[..<end])))
        }
        if finished {
            return completion(.failure(AudioError("MassiveEQ closed the control connection.")))
        }
        receiveLine(connection, buffer: message, completion: completion)
    }
}

final class ControlSocket {
    private let listener: NWListener
    private let lock: Int32
    private let socket: URL

    init(command: @escaping ([String]) throws -> Data) throws {
        let directory = try socketDirectory()
        try FileManager.default.createDirectory(
            at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700]
        )
        let lockFile = directory.appending(path: "lock")
        let descriptor = open(lockFile.path, O_CREAT | O_RDWR | O_CLOEXEC | O_NOFOLLOW, 0o600)
        guard descriptor >= 0 else { throw AudioError("Could not open the MassiveEQ control lock.") }
        guard flock(descriptor, LOCK_EX | LOCK_NB) == 0 else {
            close(descriptor)
            throw AudioError("Another copy of MassiveEQ already owns the control socket.")
        }
        let socket = directory.appending(path: "control.sock")
        do {
            if FileManager.default.fileExists(atPath: socket.path) {
                try FileManager.default.removeItem(at: socket)
            }
            let parameters = NWParameters.tcp
            parameters.requiredLocalEndpoint = .unix(path: socket.path)
            listener = try NWListener(using: parameters)
        } catch {
            close(descriptor)
            throw error
        }
        self.lock = descriptor
        self.socket = socket
        listener.newConnectionHandler = { connection in
            connection.start(queue: .main)
            let timeout = DispatchWorkItem { connection.cancel() }
            DispatchQueue.main.asyncAfter(deadline: .now() + .seconds(5), execute: timeout)
            receiveLine(connection) { request in
                let response: Data
                do {
                    let arguments = try JSONDecoder().decode([String].self, from: request.get())
                    response = try command(arguments)
                } catch {
                    response = (try? JSONEncoder().encode(["error": error.localizedDescription])) ?? Data()
                }
                connection.send(content: response + Data([10]), completion: .contentProcessed { _ in
                    timeout.cancel()
                    connection.cancel()
                })
            }
        }
        listener.start(queue: .main)
    }

    deinit {
        listener.cancel()
        try? FileManager.default.removeItem(at: socket)
        close(lock)
    }

    static func send(_ arguments: [String]) throws -> Data {
        let socket = try socketDirectory().appending(path: "control.sock")
        let connection = NWConnection(to: .unix(path: socket.path), using: .tcp)
        let command = try JSONEncoder().encode(arguments) + Data([10])
        let completed = DispatchSemaphore(value: 0)
        let queue = DispatchQueue(label: "org.massiveeq.control-client")
        var result: Result<Data, Error>?
        connection.stateUpdateHandler = { state in
            guard result == nil else { return }
            switch state {
            case .ready:
                connection.send(content: command, completion: .contentProcessed { error in
                    if let error, result == nil {
                        result = .failure(error)
                        completed.signal()
                    }
                })
                receiveLine(connection) { response in
                    if result == nil {
                        result = response
                        completed.signal()
                    }
                }
            case .failed, .waiting:
                result = .failure(AudioError("Open MassiveEQ before running massiveeqctl."))
                completed.signal()
            default: break
            }
        }
        connection.start(queue: queue)
        defer {
            queue.sync { connection.stateUpdateHandler = nil }
            connection.cancel()
        }
        guard completed.wait(timeout: .now() + .seconds(5)) == .success else {
            throw AudioError("MassiveEQ did not answer the control request.")
        }
        return try queue.sync { try result?.get() ?? Data() }
    }
}
