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

private final class ControlPeer {
    private let descriptor: Int32
    private let reader: DispatchSourceRead
    private var writer: DispatchSourceWrite?
    private var timeout: DispatchWorkItem?
    private var request = Data()
    private var response = Data()
    private var sent = 0
    private var finished = false
    private let command: ([String]) throws -> Data

    init(_ descriptor: Int32, command: @escaping ([String]) throws -> Data) {
        self.descriptor = descriptor
        self.command = command
        reader = DispatchSource.makeReadSource(fileDescriptor: descriptor, queue: .main)
        reader.setCancelHandler { close(descriptor) }
        reader.setEventHandler { self.receive() }
        let timeout = DispatchWorkItem { [weak self] in self?.finish() }
        self.timeout = timeout
        DispatchQueue.main.asyncAfter(deadline: .now() + .seconds(5), execute: timeout)
        reader.resume()
    }

    private func finish() {
        guard !finished else { return }
        finished = true
        timeout?.cancel()
        writer?.setEventHandler {}
        writer?.cancel()
        reader.setEventHandler {}
        reader.cancel()
    }

    private func receive() {
        var bytes = [UInt8](repeating: 0, count: 16_384)
        while true {
            let count = Darwin.read(descriptor, &bytes, bytes.count)
            if count < 0 && errno == EINTR { continue }
            if count < 0 && (errno == EAGAIN || errno == EWOULDBLOCK) { return }
            guard count > 0 else { return finish() }
            request.append(contentsOf: bytes.prefix(count))
            guard request.count <= maxMessageSize else { return finish() }
            if let end = request.firstIndex(of: 10) {
                do {
                    let arguments = try JSONDecoder().decode([String].self, from: Data(request[..<end]))
                    response = try command(arguments)
                } catch {
                    response = (try? JSONEncoder().encode(["error": error.localizedDescription])) ?? Data()
                }
                response.append(10)
                reader.setEventHandler {}
                let writer = DispatchSource.makeWriteSource(fileDescriptor: descriptor, queue: .main)
                self.writer = writer
                writer.setEventHandler { self.send() }
                writer.resume()
                return
            }
        }
    }

    private func send() {
        while sent < response.count {
            let count = response.withUnsafeBytes { bytes in
                Darwin.write(descriptor, bytes.baseAddress!.advanced(by: sent), bytes.count - sent)
            }
            if count < 0 && errno == EINTR { continue }
            if count < 0 && (errno == EAGAIN || errno == EWOULDBLOCK) { return }
            guard count > 0 else { return finish() }
            sent += count
        }
        finish()
    }
}

final class ControlSocket {
    private let listener: DispatchSourceRead
    private let lock: Int32
    private let socket: URL

    init(directory: URL? = nil, command: @escaping ([String]) throws -> Data) throws {
        let directory = try directory ?? socketDirectory()
        try FileManager.default.createDirectory(
            at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700]
        )
        let lockFile = directory.appending(path: "lock")
        let lock = open(lockFile.path, O_CREAT | O_RDWR | O_CLOEXEC | O_NOFOLLOW, 0o600)
        guard lock >= 0 else { throw AudioError("Could not open the MassiveEQ control lock.") }
        guard flock(lock, LOCK_EX | LOCK_NB) == 0 else {
            close(lock)
            throw AudioError("Another copy of MassiveEQ already owns the control socket.")
        }
        let socket = directory.appending(path: "control.sock")
        let descriptor = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
        guard descriptor >= 0 else {
            close(lock)
            throw AudioError("Could not create the MassiveEQ control socket.")
        }
        do {
            if FileManager.default.fileExists(atPath: socket.path) {
                try FileManager.default.removeItem(at: socket)
            }
            var address = sockaddr_un()
            address.sun_family = sa_family_t(AF_UNIX)
            address.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
            let path = Array(socket.path.utf8) + [0]
            guard path.count <= MemoryLayout.size(ofValue: address.sun_path) else {
                throw AudioError("The control socket path is too long.")
            }
            withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: path) }
            let bound = withUnsafePointer(to: &address) { address in
                address.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    Darwin.bind(descriptor, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
                }
            }
            guard bound == 0, Darwin.listen(descriptor, 16) == 0,
                  fcntl(descriptor, F_SETFL, O_NONBLOCK) == 0 else {
                throw AudioError("Could not listen on the MassiveEQ control socket.")
            }
        } catch {
            close(descriptor)
            close(lock)
            throw error
        }
        self.lock = lock
        self.socket = socket
        listener = DispatchSource.makeReadSource(fileDescriptor: descriptor, queue: .main)
        listener.setCancelHandler { close(descriptor) }
        listener.setEventHandler {
            while true {
                let peer = accept(descriptor, nil, nil)
                if peer < 0 && errno == EINTR { continue }
                guard peer >= 0 else { return }
                var uid: uid_t = 0
                var gid: gid_t = 0
                var noSignal: Int32 = 1
                guard getpeereid(peer, &uid, &gid) == 0, uid == getuid(),
                      fcntl(peer, F_SETFL, O_NONBLOCK) == 0,
                      setsockopt(peer, SOL_SOCKET, SO_NOSIGPIPE, &noSignal,
                                 socklen_t(MemoryLayout<Int32>.size)) == 0 else {
                    close(peer)
                    continue
                }
                _ = ControlPeer(peer, command: command)
            }
        }
        listener.resume()
    }

    deinit {
        listener.cancel()
        try? FileManager.default.removeItem(at: socket)
        close(lock)
    }

    static func send(_ arguments: [String], directory: URL? = nil) throws -> Data {
        let socket = try (directory ?? socketDirectory()).appending(path: "control.sock")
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
