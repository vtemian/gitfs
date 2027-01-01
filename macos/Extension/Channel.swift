import Foundation

private struct Session: Decodable {
    let port: UInt16
    let key: Data
    let notifications: Data?
    let createHandle: Bool?
}

private struct Response<T: Decodable>: Decodable {
    let value: T?
    let error: Int32?
}

// The mount resource contains a single-use loopback endpoint. No Git URL,
// credentials, or session key appear in the system mount table.
final class Channel {
    let supportsCreateHandle: Bool
    private let socket: FileHandle
    private let notifications: FileHandle?
    private let lock = NSLock()
    private var closed = false

    init(directory: URL, watch: Bool = false) throws {
        let session = try JSONDecoder().decode(
            Session.self, from: Data(contentsOf: directory.appendingPathComponent("session")))
        supportsCreateHandle = session.createHandle == true
        notifications = try watch ? session.notifications.map { try Self.connect(session.port, $0) } : nil
        socket = try Self.connect(session.port, session.key)
    }

    private static func connect(_ port: UInt16, _ key: Data) throws -> FileHandle {
        guard key.count == 64, port > 0 else { throw POSIXError(.EINVAL) }
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { throw POSIXError(.ENOTCONN) }
        let socket = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        var one: Int32 = 1
        let size = socklen_t(MemoryLayout.size(ofValue: one))
        guard setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, size) == 0,
              setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &one, size) == 0 else {
            throw POSIXError(.EIO)
        }
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = port.bigEndian
        address.sin_addr.s_addr = INADDR_LOOPBACK.bigEndian
        let connected = withUnsafePointer(to: address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard connected == 0 else { throw POSIXError(.ECONNREFUSED) }
        try socket.write(contentsOf: key.prefix(32))
        guard try read(socket, 32) == key.suffix(32) else { throw POSIXError(.EACCES) }
        return socket
    }

    private static func read(_ socket: FileHandle, _ count: Int) throws -> Data {
        var result = Data()
        while result.count < count {
            guard let part = try socket.read(upToCount: count - result.count), !part.isEmpty
            else { throw POSIXError(.ENOTCONN) }
            result.append(part)
        }
        return result
    }

    private static func frame(_ socket: FileHandle) throws -> Data {
        let size = try read(socket, 4).reduce(0) { ($0 << 8) | Int($1) }
        guard size <= 16 * 1024 * 1024 else { throw POSIXError(.EMSGSIZE) }
        return try read(socket, size)
    }

    func observe(_ invalidate: @escaping ([Data]) -> Bool) {
        guard let notifications else { return }
        DispatchQueue.global().async {
            defer { try? notifications.close() }
            do {
                while true {
                    let paths = try JSONDecoder().decode([Data].self, from: Self.frame(notifications))
                    try notifications.write(contentsOf: Data([invalidate(paths) ? 1 : 0]))
                }
            } catch { return }
        }
    }

    func call<T: Decodable>(_ op: String, _ args: [String: Any] = [:]) throws -> T {
        var fields = args.mapValues { ($0 as? Data)?.base64EncodedString() as Any? ?? $0 }
        fields["op"] = op
        let body = try JSONSerialization.data(withJSONObject: fields, options: .withoutEscapingSlashes)
        guard body.count <= 2 * 1024 * 1024 else { throw POSIXError(.EMSGSIZE) }
        let response: Response<T> = try lock.withLock {
            guard !closed else { throw POSIXError(.ENOTCONN) }
            do {
                var prefix = UInt32(body.count).bigEndian
                try socket.write(contentsOf: withUnsafeBytes(of: &prefix) { Data($0) } + body)
                return try JSONDecoder().decode(Response<T>.self, from: Self.frame(socket))
            } catch {
                closed = true
                try? socket.close()
                throw POSIXError(.EIO)
            }
        }
        guard let value = response.value else {
            throw POSIXError(POSIXErrorCode(rawValue: response.error ?? EIO) ?? .EIO)
        }
        return value
    }

    func perform(_ op: String, _ args: [String: Any]) throws {
        let _: Bool = try call(op, args)
    }

    // A disconnect without the final frame keeps the checkout for recovery.
    func abort() {
        lock.withLock {
            guard !closed else { return }
            closed = true
            try? socket.close()
        }
    }

    func finish() throws {
        try lock.withLock {
            guard !closed else { return }
            closed = true
            defer { try? socket.close() }
            try socket.write(contentsOf: Data(count: 4))
        }
    }
}
