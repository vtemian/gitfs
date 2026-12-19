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
    var parent: FSItem.Identifier
    var path: Data
    var handle: UInt64?
    var writing = false
    var detached = false

    init(number: FSItem.Identifier, parent: FSItem.Identifier, path: Data) {
        self.number = number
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
    let channel: Channel

    init(channel: Channel) {
        self.channel = channel
        active[root.path] = root
        identifiers[root.path] = root.number
    }

    func metadata(_ path: Data) throws -> Metadata {
        try channel.call("stat", ["path": path])
    }

    func lookup(_ path: Data, in parent: Node, retain: Bool = true) throws -> (Node, Metadata) {
        let stat = try metadata(path)
        // Working files have a real inode. Share its identifier between
        // hard links, but keep their parent and name separate. Virtual
        // history entries have no backing inode and use their full path.
        let previous = stat.inode == 0 ? identifiers[path] : inodes[stat.inode]
        if let node = active[path] {
            if node.number == previous { return (node, stat) }
            forget(path)
        }
        guard let id = previous ?? FSItem.Identifier(rawValue: next) else { throw POSIXError(.EOVERFLOW) }
        if previous == nil { next += 1 }
        if stat.inode != 0 { inodes[stat.inode] = id }
        identifiers[path] = id
        let node = Node(number: id, parent: parent.number, path: path)
        if retain { active[path] = node }
        return (node, stat)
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

    func open(_ node: Node, writing: Bool) throws -> UInt64 {
        if let handle = node.handle, !writing || node.writing { return handle }
        guard !node.detached else { throw POSIXError(.ESTALE) }
        let id: UInt64 = try channel.call("open", ["path": node.path, "writable": writing])
        let old = node.handle
        node.handle = id
        node.writing = writing
        if let old { try channel.perform("close", ["handle": old]) }
        return id
    }

    func close(_ node: Node) throws {
        guard let handle = node.handle else { return }
        node.handle = nil
        node.writing = false
        try channel.perform("close", ["handle": handle])
    }

    func flush() throws {
        for node in active.values where node.writing {
            if let handle = node.handle { try channel.perform("flush", ["handle": handle]) }
        }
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
