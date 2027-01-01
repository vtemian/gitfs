import Foundation
import FSKit

struct Metadata: Decodable {
    let mode, uid, gid, links: UInt32
    let inode, size, allocated: UInt64
    let access, modified, changed, created: [Int]

    var kind: FSItem.ItemType {
        switch mode & UInt32(S_IFMT) {
        case UInt32(S_IFDIR): return .directory
        case UInt32(S_IFLNK): return .symlink
        default: return .file
        }
    }

    func attributes(for node: Node) -> FSItem.Attributes {
        let result = FSItem.Attributes()
        result.fileID = node.number
        result.parentID = node.parent
        result.type = kind
        result.mode = mode & 0o7777
        result.uid = uid
        result.gid = gid
        result.linkCount = links
        result.size = size
        result.allocSize = allocated
        result.flags = 0
        result.accessTime = timespec(tv_sec: access[0], tv_nsec: access[1])
        result.modifyTime = timespec(tv_sec: modified[0], tv_nsec: modified[1])
        result.changeTime = timespec(tv_sec: changed[0], tv_nsec: changed[1])
        result.birthTime = timespec(tv_sec: created[0], tv_nsec: created[1])
        return result
    }
}

final class Node: FSItem {
    let number: FSItem.Identifier
    let inode: UInt64
    var parent: FSItem.Identifier
    var path: Data
    var handle: UInt64?
    var readMetadata: Metadata?
    var writing = false
    var detached = false

    init(number: FSItem.Identifier, parent: FSItem.Identifier, path: Data, inode: UInt64 = 0) {
        self.number = number
        self.inode = inode
        self.parent = parent
        self.path = path
    }

    func child(_ name: FSFileName) throws -> Data {
        guard !detached else { throw POSIXError(.ESTALE) }
        let bytes = name.data
        guard !bytes.isEmpty, !bytes.contains(0), !bytes.contains(47),
              bytes != Data(".".utf8), bytes != Data("..".utf8)
        else { throw POSIXError(.EINVAL) }
        return path + (number == .rootDirectory ? Data() : Data([47])) + bytes
    }
}

extension FSItem {
    func node() throws -> Node {
        guard let node = self as? Node else { throw POSIXError(.EINVAL) }
        return node
    }
}

// Access is serialized by the volume. IDs survive reclaim, but an unlinked
// path always gets a fresh ID even while the old descriptor is still open.
final class Items {
    let root = Node(number: .rootDirectory, parent: .parentOfRoot, path: Data([47]))
    private var next: UInt64 = 3
    private var identifiers: [Data: FSItem.Identifier] = [:]
    private var inodes: [UInt64: FSItem.Identifier] = [:]
    private var active: [Data: Node] = [:]
    // A rename or unlink can remove an open file from the path table.
    // Keep its handle until the last close or a forced unmount.
    private var opened: [UInt64: Node] = [:]
    let channel: Channel

    init(channel: Channel) {
        self.channel = channel
        active[root.path] = root
        identifiers[root.path] = root.number
    }

    func metadata(_ path: Data) throws -> Metadata {
        try channel.call("stat", ["path": path])
    }

    func isActive(_ node: Node) -> Bool { active[node.path] === node }

    func cached(_ paths: [Data]) -> [Node] {
        paths.compactMap { active[$0] }
    }

    func lookup(_ path: Data, in parent: Node, retain: Bool = true) throws -> (Node, Metadata) {
        let stat = try metadata(path)
        // Working files have a real inode. Share its identifier between
        // hard links, but keep their parent and name separate. Virtual
        // history entries have no backing inode and use their full path.
        let previous = stat.inode == 0 ? identifiers[path] : inodes[stat.inode]
        if let node = active[path] {
            if node.number == previous { return (node, stat) }
            if retain { forget(path) }
        }
        guard let id = previous ?? FSItem.Identifier(rawValue: next) else { throw POSIXError(.EOVERFLOW) }
        if previous == nil { next += 1 }
        if stat.inode != 0 { inodes[stat.inode] = id }
        identifiers[path] = id
        let node = Node(number: id, parent: parent.number, path: path, inode: stat.inode)
        if retain { active[path] = node }
        return (node, stat)
    }

    // A copy can create a file with mode 0444. Only the descriptor returned
    // by O_CREAT can write the contents without changing those permissions.
    func createWithHandle(_ path: Data, mode: UInt32, in parent: Node) throws -> Node {
        let id: UInt64 = try channel.call("create", ["path": path, "mode": mode, "keep_open": true])
        do {
            let stat: Metadata = try channel.call("stat", ["path": path, "handle": id])
            let (node, _) = try lookup(path, in: parent)
            guard node.inode == stat.inode, node.handle == nil else { throw POSIXError(.ESTALE) }
            node.handle = id
            node.writing = true
            opened[id] = node
            return node
        } catch {
            try? channel.perform("close", ["handle": id])
            throw error
        }
    }

    func forget(_ path: Data) {
        active.removeValue(forKey: path)?.detached = true
        identifiers.removeValue(forKey: path)
    }

    func move(_ source: Data, to target: Data, parent: Node) {
        guard source != target else { return }
        forget(target)
        let prefix = source + Data([47])
        for (old, number) in identifiers where old == source || old.starts(with: prefix) {
            let new = target + old.dropFirst(source.count)
            identifiers.removeValue(forKey: old)
            identifiers[new] = number
            if let node = active.removeValue(forKey: old) {
                node.path = new
                if old == source { node.parent = parent.number }
                active[new] = node
            }
        }
    }

    func reclaim(_ node: Node) throws {
        if node === root { return }
        try close(node)
        if active[node.path] === node { active.removeValue(forKey: node.path) }
    }

    func open(_ node: Node, writing: Bool, stat: Metadata? = nil) throws -> UInt64 {
        if let handle = node.handle, !writing || node.writing { return handle }
        guard !node.detached else { throw POSIXError(.ESTALE) }
        // Lazy reads and writer downgrades can bypass openItem. Preserve the
        // logical LFS attributes for those readers as well.
        var attributes: Metadata?
        if !writing && node.inode != 0 {
            attributes = try stat ?? metadata(node.path)
        }
        // A checkout can replace this path before the kernel retires the old
        // item. Never serve replacement bytes through its cached file length.
        let id: UInt64 = try channel.call("open", [
            "path": node.path, "writable": writing, "inode": node.inode,
        ])
        let old = node.handle
        node.handle = id
        node.readMetadata = attributes
        node.writing = writing
        opened[id] = node
        if let old {
            opened.removeValue(forKey: old)
            try channel.perform("close", ["handle": old])
        }
        return id
    }

    func close(_ node: Node) throws {
        guard let handle = node.handle else { return }
        opened.removeValue(forKey: handle)
        node.handle = nil
        node.readMetadata = nil
        node.writing = false
        try channel.perform("close", ["handle": handle])
    }

    func flush() throws {
        for (handle, node) in opened where node.writing {
            try channel.perform("flush", ["handle": handle])
        }
    }

    func unmount() throws {
        defer {
            // A failed flush also ends this session. Reclaims after
            // unmount must never try to use the disconnected channel.
            for node in opened.values {
                node.handle = nil
                node.writing = false
            }
            opened.removeAll()
            active.removeAll()
            inodes.removeAll()
            identifiers.removeAll()
        }
        try flush()
        for node in Array(opened.values) { try close(node) }
        try channel.finish()
    }

    func read(_ node: Node, at offset: off_t, length: Int) throws -> Data {
        guard offset >= 0, length >= 0 else { throw POSIXError(.EINVAL) }
        let id = try open(node, writing: false)
        var data = Data()
        while data.count < length {
            let size = min(1024 * 1024, length - data.count)
            let part: Data = try channel.call("read", [
                "handle": id, "offset": UInt64(offset) + UInt64(data.count), "length": size,
            ])
            guard part.count <= size else { throw POSIXError(.EIO) }
            data.append(part)
            if part.count < size { break }
        }
        return data
    }

    func write(_ data: Data, to node: Node, at offset: off_t) throws -> Int {
        guard offset >= 0 else { throw POSIXError(.EINVAL) }
        let id = try open(node, writing: true)
        var written = 0
        while written < data.count {
            let part = data.dropFirst(written).prefix(1024 * 1024)
            let count: Int
            do {
                count = try channel.call("write", [
                    "handle": id, "offset": UInt64(offset) + UInt64(written), "data": part,
                ])
            } catch where written > 0 { break }
            guard count > 0, count <= part.count else { throw POSIXError(.EIO) }
            written += count
        }
        return written
    }
}
