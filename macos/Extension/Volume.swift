import Foundation
import FSKit

private struct Space: Decodable {
    let blockSize: Int
    let blocks, free, available, files, freeFiles: UInt64
}

final class GitVolume: FSVolume, FSVolume.Operations, FSVolume.OpenCloseOperations, FSVolume.ReadWriteOperations {
    let maximumLinkCount = 32767
    let maximumNameLength = 255
    let maximumFileSizeInBits = 64
    let maximumXattrSize = 0
    let restrictsOwnershipChanges = true
    let truncatesLongNames = false

    private let lock = NSLock()
    private let items: Items
    var root: FSItem { items.root }
    private var channel: Channel { items.channel }

    private let readOnly: Bool

    private func requireWritable() throws {
        if readOnly { throw POSIXError(.EROFS) }
    }

    init(id: FSVolume.Identifier, channel: Channel, readOnly: Bool) {
        self.readOnly = readOnly
        items = Items(channel: channel)
        super.init(volumeID: id, volumeName: FSFileName(string: "GitFS"))
    }

    var supportedVolumeCapabilities: FSVolume.SupportedCapabilities {
        let c = FSVolume.SupportedCapabilities()
        c.caseFormat = .sensitive
        c.supportsSymbolicLinks = true
        c.supportsHardLinks = true
        c.supports64BitObjectIDs = true
        return c
    }

    var volumeStatistics: FSStatFSResult {
        let result = FSStatFSResult(fileSystemTypeName: "gitfs")
        guard let s: Space = try? channel.call("space") else { return result }
        result.blockSize = s.blockSize
        result.ioSize = 65536
        result.totalBlocks = s.blocks
        result.freeBlocks = s.free
        result.availableBlocks = s.available
        result.usedBlocks = s.blocks - s.free
        result.totalFiles = s.files
        result.freeFiles = s.freeFiles
        return result
    }

    func mount(options: FSTaskOptions) async throws {}
    func unmount() async {
        lock.withLock {
            do {
                try items.unmount()
            } catch {
                // FSKit has no error return for unmount. Signal the failure
                // to the CLI so it retains the checkout and reports its path.
                channel.abort()
            }
        }
    }
    func activate(options: FSTaskOptions) async throws -> FSItem { root }
    func deactivate(options: FSDeactivateOptions) async throws {}
    func synchronize(flags: FSSyncFlags) async throws { try lock.withLock { try items.flush() } }
    func reclaimItem(_ item: FSItem) async throws {
        try lock.withLock {
            #if compiler(>=6.4)
            if #available(macOS 27, *) {
                var result: Result<Void, Error>?
                _ = item.tryReclaim {
                    result = Result { try self.items.reclaim(item.node()) }
                }
                try result?.get()
                return
            }
            #endif
            try items.reclaim(item.node())
        }
    }

    func lookupItem(named name: FSFileName, inDirectory directory: FSItem) async throws -> (FSItem, FSFileName) {
        try lock.withLock {
            let parent = try directory.node()
            return (try items.lookup(parent.child(name), in: parent).0, name)
        }
    }

    func createItem(named name: FSFileName, type: FSItem.ItemType, inDirectory directory: FSItem,
                    attributes: FSItem.SetAttributesRequest) async throws -> (FSItem, FSFileName) {
        try lock.withLock {
            try requireWritable()
            let parent = try directory.node()
            let path = try parent.child(name)
            guard type == .file || type == .directory else { throw POSIXError(.ENOTSUP) }
            // With current_path=/, even the event log's mkdir would commit
            // a .keep file. Leave existing Git entries and subfolders visible.
            if (type == .directory && path == Data("/.fseventsd".utf8)) ||
                (type == .file && path == Data("/.fseventsd/fseventsd-uuid".utf8)) {
                throw POSIXError(.EPERM)
            }
            let mode = attributes.isValid(.mode) ? attributes.mode : (type == .file ? 0o644 : 0o755)
            if type == .file && mode & 0o600 != 0o600 && channel.supportsCreateHandle {
                let node = try items.createWithHandle(path, mode: mode, in: parent)
                attributes.consumedAttributes.insert(.mode)
                return (node, name)
            }
            try channel.perform(type == .file ? "create" : "mkdir", ["path": path, "mode": mode])
            if attributes.isValid(.mode) { attributes.consumedAttributes.insert(.mode) }
            return (try items.lookup(path, in: parent).0, name)
        }
    }

    func createSymbolicLink(named name: FSFileName, inDirectory directory: FSItem,
                            attributes: FSItem.SetAttributesRequest, linkContents: FSFileName) async throws -> (FSItem, FSFileName) {
        try lock.withLock {
            try requireWritable()
            let parent = try directory.node()
            let path = try parent.child(name)
            try channel.perform("symlink", ["path": path, "target": linkContents.data])
            return (try items.lookup(path, in: parent).0, name)
        }
    }

    func createLink(to item: FSItem, named name: FSFileName, inDirectory directory: FSItem) async throws -> FSFileName {
        try lock.withLock {
            try requireWritable()
            let node = try item.node()
            guard !node.detached else { throw POSIXError(.ESTALE) }
            try channel.perform("link", ["path": node.path, "destination": directory.node().child(name)])
            return name
        }
    }

    func readSymbolicLink(_ item: FSItem) async throws -> FSFileName {
        try lock.withLock {
            let node = try item.node()
            guard !node.detached else { throw POSIXError(.ESTALE) }
            return try FSFileName(data: channel.call("readlink", ["path": node.path]))
        }
    }

    func renameItem(_ item: FSItem, inDirectory source: FSItem, named name: FSFileName, to newName: FSFileName,
                    inDirectory target: FSItem, overItem existing: FSItem?) async throws -> FSFileName {
        try lock.withLock {
            try requireWritable()
            let old = try source.node().child(name)
            let parent = try target.node()
            let new = try parent.child(newName)
            try channel.perform("rename", ["path": old, "destination": new])
            items.move(old, to: new, parent: parent)
            return newName
        }
    }

    func removeItem(_ item: FSItem, named name: FSFileName, fromDirectory directory: FSItem) async throws {
        try lock.withLock {
            try requireWritable()
            let path = try directory.node().child(name)
            let op = try items.metadata(path).kind == .directory ? "rmdir" : "unlink"
            try channel.perform(op, ["path": path])
            items.forget(path)
        }
    }

    func attributes(_ request: FSItem.GetAttributesRequest, of item: FSItem) async throws -> FSItem.Attributes {
        try lock.withLock {
            let node = try item.node()
            if let handle = node.handle, node.inode != 0 {
                do {
                    let stat: Metadata = try channel.call("stat", ["path": node.path, "handle": handle])
                    return stat.attributes(for: node)
                } catch POSIXError.ESTALE {
                    // LFS readers hold an immutable object whose physical
                    // permissions and inode must not leak into the mount.
                    if let stat = node.readMetadata { return stat.attributes(for: node) }
                    throw POSIXError(.ESTALE)
                }
            }
            guard !node.detached else { throw POSIXError(.ESTALE) }
            let stat = try items.metadata(node.path)
            guard node.inode == 0 || node.inode == stat.inode else { throw POSIXError(.ESTALE) }
            return stat.attributes(for: node)
        }
    }

    func setAttributes(_ request: FSItem.SetAttributesRequest, on item: FSItem) async throws -> FSItem.Attributes {
        try lock.withLock {
            try requireWritable()
            let node = try item.node()
            guard !node.detached else { throw POSIXError(.ESTALE) }
            let path = node.path
            if request.isValid(.size), try items.metadata(path).kind == .file {
                var args: [String: Any] = ["path": path, "size": request.size, "inode": node.inode]
                if node.writing { args["handle"] = node.handle }
                try channel.perform("truncate", args)
                request.consumedAttributes.insert(.size)
            }
            if request.isValid(.mode) {
                try channel.perform("chmod", ["path": path, "mode": request.mode])
                request.consumedAttributes.insert(.mode)
            }
            if request.isValid(.uid) || request.isValid(.gid) {
                try channel.perform("chown", [
                    "path": path, "uid": request.isValid(.uid) ? request.uid : UInt32.max,
                    "gid": request.isValid(.gid) ? request.gid : UInt32.max,
                ])
                if request.isValid(.uid) { request.consumedAttributes.insert(.uid) }
                if request.isValid(.gid) { request.consumedAttributes.insert(.gid) }
            }
            if request.isValid(.accessTime) || request.isValid(.modifyTime) {
                let stat = try items.metadata(path)
                let at = request.accessTime
                let mt = request.modifyTime
                try channel.perform("times", [
                    "path": path,
                    "access": request.isValid(.accessTime) ? [at.tv_sec, at.tv_nsec] : stat.access,
                    "modified": request.isValid(.modifyTime) ? [mt.tv_sec, mt.tv_nsec] : stat.modified,
                ])
                if request.isValid(.accessTime) { request.consumedAttributes.insert(.accessTime) }
                if request.isValid(.modifyTime) { request.consumedAttributes.insert(.modifyTime) }
            }
            return try items.metadata(path).attributes(for: node)
        }
    }

    func enumerateDirectory(_ directory: FSItem, startingAt cookie: FSDirectoryCookie, verifier: FSDirectoryVerifier,
                            attributes: FSItem.GetAttributesRequest?, packer: FSDirectoryEntryPacker) async throws -> FSDirectoryVerifier {
        try lock.withLock {
            let dir = try directory.node()
            guard !dir.detached else { throw POSIXError(.ESTALE) }
            var entries: [Data] = try channel.call("list", ["path": dir.path])
            if attributes == nil { entries.insert(contentsOf: [Data([46]), Data([46, 46])], at: 0) }
            let version = UInt64(bitPattern: Int64(entries.hashValue)) | 1
            guard cookie.rawValue <= UInt64(entries.count),
                  verifier == .initial || verifier.rawValue == version else {
                throw NSError(domain: NSPOSIXErrorDomain, code: FSError.Code.invalidDirectoryCookie.rawValue)
            }
            for i in Int(cookie.rawValue)..<entries.count {
                let name = FSFileName(data: entries[i])
                let next = FSDirectoryCookie(rawValue: UInt64(i + 1))
                if attributes == nil && i < 2 {
                    let id = (i == 0 || dir === items.root) ? dir.number : dir.parent
                    if !packer.packEntry(name: name, itemType: .directory, itemID: id,
                                         nextCookie: next, attributes: nil) { break }
                    continue
                }
                do {
                    let (node, stat) = try items.lookup(dir.child(name), in: dir, retain: false)
                    let attrs = attributes == nil ? nil : stat.attributes(for: node)
                    if !packer.packEntry(name: name, itemType: stat.kind, itemID: node.number,
                                         nextCookie: next, attributes: attrs) { break }
                } catch POSIXError.ENOENT { continue }
            }
            return FSDirectoryVerifier(rawValue: version)
        }
    }

    func openItem(_ item: FSItem, modes: FSVolume.OpenModes) async throws {
        try lock.withLock {
            let node = try item.node()
            if modes.contains(.write) { try requireWritable() }
            let stat = try items.metadata(node.path)
            if stat.kind == .file {
                _ = try items.open(node, writing: modes.contains(.write), stat: stat)
            }
        }
    }

    func closeItem(_ item: FSItem, modes: FSVolume.OpenModes) async throws {
        try lock.withLock {
            let node = try item.node()
            if modes.isEmpty || (!node.detached && node.writing && !modes.contains(.write)) {
                try items.close(node)
                if modes.contains(.read) { _ = try items.open(node, writing: false) }
            }
        }
    }

    func read(from item: FSItem, at offset: off_t, length: Int, into buffer: FSMutableFileDataBuffer) async throws -> Int {
        try lock.withLock {
            let data = try items.read(item.node(), at: offset, length: length)
            return try buffer.withUnsafeMutableBytes { raw in
                guard data.count <= raw.count else { throw POSIXError(.EIO) }
                if data.count < raw.count {
                    raw[data.count...].initializeMemory(as: UInt8.self, repeating: 0)
                }
                return data.copyBytes(to: raw)
            }
        }
    }

    func write(contents: Data, to item: FSItem, at offset: off_t) async throws -> Int {
        try requireWritable()
        return try lock.withLock { try items.write(contents, to: item.node(), at: offset) }
    }
}

#if compiler(>=6.4)
// Git can replace a file behind the mount, and search reads the checkout
// directly even while a writer is open. Keep both paths on the same bytes.
@available(macOS 27, *)
extension GitVolume: FSVolume.DataCacheHandler {
    func invalidate(_ paths: [Data]) -> Bool {
        // A data-only invalidation leaves old lengths and negative lookups
        // cached on macOS 27.0. Retire changed vnodes and their parents,
        // except the permanent volume root. FSKit can reenter during revoke.
        let nodes = lock.withLock { items.cached(paths) }
        for node in nodes where node !== root {
            if let error = setCacheState(for: node, cacheMode: .none, coherencyType: .noCache,
                                         action: .revoke),
               lock.withLock({ items.isActive(node) }) {
                NSLog("GitFS cache update failed: %@", error.localizedDescription)
                return false
            }
        }
        return true
    }

    func open(_ item: FSItem, modes: FSVolume.OpenModes, cacheMode: FSVolume.DataCacheMode,
              context: FSContext) async throws -> FSOpenItemResult {
        try await openItem(item, modes: modes)
        return FSOpenItemResult(grantedCoherency: .noCache)
    }

    func upgrade(_ item: FSItem, cacheMode: FSVolume.DataCacheMode,
                 context: FSContext) async throws -> FSUpgradeItemResult {
        FSUpgradeItemResult(grantedCoherency: .noCache)
    }

    func close(_ item: FSItem, context: FSContext) async {
        do {
            try await closeItem(item, modes: [])
        } catch {
            channel.abort()
        }
    }
}
#endif

// ENOTSUP tells macOS to store attributes in AppleDouble files, which would
// commit ._ sidecars alongside the user's files.
extension GitVolume: FSVolume.XattrOperations {
    func xattr(named name: FSFileName, of item: FSItem) async throws -> Data { throw POSIXError(.ENOATTR) }
    func xattrs(of item: FSItem) async throws -> [FSFileName] { [] }
    func setXattr(named name: FSFileName, to data: Data?, on item: FSItem, policy: FSVolume.SetXattrPolicy) async throws {
        try requireWritable()
        throw POSIXError(policy == .delete || policy == .mustReplace ? .ENOATTR : .EPERM)
    }
}
