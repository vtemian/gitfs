import Foundation
import FSKit

@main
struct ClientTest {
    static func checkSearch(_ query: String, _ expected: [String]) throws {
        let cli = Process()
        cli.executableURL = URL(fileURLWithPath: ProcessInfo.processInfo.environment["GITFS_TEST_CLI"]!)
        cli.arguments = ["search", CommandLine.arguments[2], query]
        let pipe = Pipe()
        cli.standardOutput = pipe
        try cli.run()
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        cli.waitUntilExit()
        precondition(cli.terminationStatus == 0)
        let names = try JSONDecoder().decode([String].self, from: data)
        precondition(names == expected)
    }

    static func snapshots(_ channel: Channel) throws -> Set<Data> {
        let root = Data("/history".utf8)
        let days: [Data] = try channel.call("list", ["path": root])
        var paths = Set<Data>()
        for day in days {
            let folder = root + Data([47]) + day
            let versions: [Data] = try channel.call("list", ["path": folder])
            for version in versions { paths.insert(folder + Data([47]) + version) }
        }
        return paths
    }

    // Compare raw bytes. FSFileName(string:) keeps the precomposed scalar.
    static func checkAccented(_ channel: Channel, _ parent: Data, _ name: FSFileName) throws {
        // Snapshots are exact Git trees, including the directory placeholders.
        let list = { (path: Data) throws -> [Data] in
            let names: [Data] = try channel.call("list", ["path": path])
            return names.filter { $0 != Data(".keep".utf8) }
        }
        let names = try list(parent)
        precondition(names == [name.data, Data("plain".utf8)])
        let folder = parent + Data([47]) + name.data
        let files = try list(folder)
        precondition(files == [Data("file.txt".utf8)])
        let handle: UInt64 = try channel.call("open", ["path": folder + Data("/file.txt".utf8), "writable": false])
        let text: Data = try channel.call("read", ["handle": handle, "offset": 0, "length": 64])
        try channel.perform("close", ["handle": handle])
        precondition(text == Data("accented".utf8))
    }

    static func main() async throws {
        let channel = try Channel(directory: URL(fileURLWithPath: CommandLine.arguments[1]))
        let root: [Data] = try channel.call("list", ["path": Data("/".utf8)])
        precondition(root == ["current", "history"].map { Data($0.utf8) })
        do {
            try channel.perform("unlink", ["path": Data("/history/file".utf8)])
            throw POSIXError(.EIO)
        } catch POSIXError.EROFS {}
        let handle: UInt64 = try channel.call("open", ["path": Data("/current/file".utf8), "writable": false])
        let content: Data = try channel.call("read", ["handle": handle, "offset": 0, "length": 1024])
        precondition(content == Data("original".utf8))
        try channel.perform("close", ["handle": handle])
        let initial = try snapshots(channel)
        precondition(initial.count == 1)
        let items = Items(channel: channel)
        let folder = try items.root.child(FSFileName(string: "current"))
        let (current, stat) = try items.lookup(folder, in: items.root)
        precondition(stat.attributes(for: current).type == .directory)
        // Simulate a checkout replacing a file between lookup and open.
        // The kernel can still hold the old item's length until revocation.
        let note = Data("/current/race.md".utf8)
        let replacement = Data("/current/new.md".utf8)
        for path in [note, replacement] {
            try channel.perform("create", ["path": path, "mode": 420])
        }
        let reader = GitVolume(id: FSVolume.Identifier(uuid: UUID()), channel: channel, readOnly: false)
        let (held, _) = try await reader.lookupItem(named: FSFileName(string: "race.md"), inDirectory: current)
        try await reader.openItem(held, modes: [.read])
        let (stale, _) = try items.lookup(note, in: current)
        let (next, _) = try items.lookup(replacement, in: current)
        let expected = Data("a longer replacement\n".utf8)
        _ = try items.write(expected, to: next, at: 0)
        try items.reclaim(next)
        try channel.perform("rename", ["path": replacement, "destination": note])
        let original = try await reader.attributes(FSItem.GetAttributesRequest(), of: held)
        precondition(original.size == 0)
        try await reader.closeItem(held, modes: [])
        let shorten = FSItem.SetAttributesRequest()
        shorten.size = 0
        do {
            _ = try await reader.setAttributes(shorten, on: held)
            throw POSIXError(.EIO)
        } catch POSIXError.ESTALE {}
        try await reader.reclaimItem(held)
        for writing in [false, true] {
            do {
                _ = try items.open(stale, writing: writing)
                throw POSIXError(.EIO)
            } catch POSIXError.ESTALE {}
        }
        let (fresh, _) = try items.lookup(note, in: current)
        let actual = try items.read(fresh, at: 0, length: 512)
        precondition(actual == expected && fresh !== stale)
        try items.reclaim(fresh)
        let (pinned, _) = try await reader.lookupItem(named: FSFileName(string: "race.md"), inDirectory: current)
        try await reader.openItem(pinned, modes: [.read])
        try channel.perform("unlink", ["path": note])
        let removed = try await reader.attributes(FSItem.GetAttributesRequest(), of: pinned)
        precondition(removed.size == expected.count && removed.linkCount == 0)
        try await reader.closeItem(pinned, modes: [])
        try await reader.reclaimItem(pinned)
        let source = try current.child(FSFileName(string: "file"))
        let (node, _) = try items.lookup(source, in: current)
        let before = try items.read(node, at: 0, length: 10)
        precondition(before == content)
        precondition(node.readMetadata?.inode == node.inode)
        let payload = Data(repeating: 0x7f, count: 1024 * 1024 + 8)
        let written = try items.write(payload, to: node, at: 0)
        precondition(written == payload.count)
        precondition(node.readMetadata == nil)
        let target = try current.child(FSFileName(string: "renamed"))
        try channel.perform("rename", ["path": source, "destination": target])
        items.move(source, to: target, parent: current)
        try items.flush()
        try items.reclaim(node)
        let (renamed, _) = try items.lookup(target, in: current)
        precondition(renamed.number == node.number)
        let after = try items.read(renamed, at: 0, length: payload.count + 8)
        precondition(after == payload)
        try items.close(renamed)
        let volume = GitVolume(id: FSVolume.Identifier(uuid: UUID()), channel: channel, readOnly: false)
        precondition(volume.volumeStatistics.totalBlocks > 0)
        let (dir, _) = try await volume.lookupItem(named: FSFileName(string: "current"), inDirectory: volume.root)
        let name = FSFileName(string: "notes.md")
        try checkSearch("hello", [])
        let attrs = FSItem.SetAttributesRequest()
        attrs.mode = 0o644
        let (file, _) = try await volume.createItem(named: name, type: .file, inDirectory: dir, attributes: attrs)
        try await volume.openItem(file, modes: [.write])
        let count = try await volume.write(contents: Data("hello".utf8), to: file, at: 0)
        precondition(count == 5)
        try checkSearch("hello", ["notes.md"])
        let truncate = FSItem.SetAttributesRequest()
        truncate.size = 3
        let result = try await volume.setAttributes(truncate, on: file)
        precondition(result.size == 3 && truncate.consumedAttributes.contains(.size))
        try checkSearch("hello", [])
        try checkSearch("hel", ["notes.md"])
        try await volume.closeItem(file, modes: [.read])
        let downgraded = try file.node()
        precondition(downgraded.readMetadata?.inode == downgraded.inode)
        try await volume.closeItem(file, modes: [])
        let moved = FSFileName(string: "memory.md")
        _ = try await volume.renameItem(file, inDirectory: dir, named: name, to: moved, inDirectory: dir, overItem: nil)
        let (same, _) = try await volume.lookupItem(named: moved, inDirectory: dir)
        precondition(file === same)
        let alias = FSFileName(string: "alias.md")
        _ = try await volume.createLink(to: file, named: alias, inDirectory: dir)
        try checkSearch("hel", ["alias.md", "memory.md"])
        let (linked, _) = try await volume.lookupItem(named: alias, inDirectory: dir)
        let info = try await volume.attributes(FSItem.GetAttributesRequest(), of: linked)
        precondition(info.fileID == result.fileID && info.linkCount == 2)
        try await volume.removeItem(linked, named: alias, fromDirectory: dir)
        try await volume.openItem(file, modes: [.read, .write])
        try await volume.removeItem(file, named: moved, fromDirectory: dir)
        try checkSearch("hel", [])
        try await volume.closeItem(file, modes: [.read])
        let detached = try await volume.attributes(FSItem.GetAttributesRequest(), of: file)
        precondition(detached.size == 3 && detached.linkCount == 0)
        try await volume.closeItem(file, modes: [])
        try await volume.reclaimItem(file)
        // presslabs/gitfs#185 failed to list a directory with an accented child.
        let accented = FSFileName(string: "gh\u{ed}")
        let spaced = FSFileName(string: "another gh\u{ed} folder")
        precondition(accented.data == Data([0x67, 0x68, 0xc3, 0xad]))
        let folders = FSItem.SetAttributesRequest()
        folders.mode = 0o755
        let (abc, _) = try await volume.createItem(
            named: FSFileName(string: "abc"), type: .directory, inDirectory: dir, attributes: folders)
        _ = try await volume.createItem(
            named: FSFileName(string: "plain"), type: .directory, inDirectory: abc, attributes: folders)
        let (nested, _) = try await volume.createItem(
            named: accented, type: .directory, inDirectory: abc, attributes: folders)
        let (text, _) = try await volume.createItem(
            named: FSFileName(string: "file.txt"), type: .file, inDirectory: nested, attributes: attrs)
        try await volume.openItem(text, modes: [.write])
        _ = try await volume.write(contents: Data("accented".utf8), to: text, at: 0)
        try await volume.closeItem(text, modes: [])
        let parent = Data("/current/abc".utf8)
        try checkAccented(channel, parent, accented)
        _ = try await volume.renameItem(
            nested, inDirectory: abc, named: accented, to: spaced, inDirectory: abc, overItem: nil)
        let (again, _) = try await volume.lookupItem(named: spaced, inDirectory: abc)
        precondition(again === nested)
        do {
            _ = try await volume.lookupItem(named: accented, inDirectory: abc)
            throw POSIXError(.EIO)
        } catch POSIXError.ENOENT {}
        try checkAccented(channel, parent, spaced)
        let (history, _) = try await volume.lookupItem(named: FSFileName(string: "history"), inDirectory: volume.root)
        do {
            _ = try await volume.createItem(named: name, type: .file, inDirectory: history, attributes: attrs)
            throw POSIXError(.EIO)
        } catch POSIXError.EROFS {}
        let ro = GitVolume(id: FSVolume.Identifier(uuid: UUID()), channel: channel, readOnly: true)
        let (readonly, _) = try await ro.lookupItem(named: FSFileName(string: "current"), inDirectory: ro.root)
        let (existing, _) = try await ro.lookupItem(named: FSFileName(string: "renamed"), inDirectory: readonly)
        do {
            try await ro.openItem(existing, modes: [.write])
            throw POSIXError(.EIO)
        } catch POSIXError.EROFS {}
        do {
            try await ro.removeItem(existing, named: FSFileName(string: "renamed"), fromDirectory: readonly)
            throw POSIXError(.EIO)
        } catch POSIXError.EROFS {}
        // Observe an automatic commit before unmount, then recover the
        // deleted name from the old snapshot and verify the final push.
        let deadline = ContinuousClock.now.advanced(by: .seconds(15))
        while try snapshots(channel) == initial {
            guard ContinuousClock.now < deadline else { throw POSIXError(.ETIMEDOUT) }
            try await Task.sleep(for: .milliseconds(50))
        }
        // The renamed folder must also be listed from its committed snapshot.
        var committed: Data?
        while committed == nil {
            guard ContinuousClock.now < deadline else { throw POSIXError(.ETIMEDOUT) }
            for snapshot in try snapshots(channel).subtracting(initial) {
                let folder = snapshot + Data("/abc".utf8)
                let names: [Data]? = try? channel.call("list", ["path": folder])
                if names?.contains(spaced.data) == true { committed = folder }
            }
            if committed == nil { try await Task.sleep(for: .milliseconds(50)) }
        }
        try checkAccented(channel, committed!, spaced)
        let oldPath = initial.first! + Data("/file".utf8)
        let old: UInt64 = try channel.call("open", ["path": oldPath, "writable": false])
        let oldData: Data = try channel.call("read", ["handle": old, "offset": 0, "length": 1024])
        try channel.perform("close", ["handle": old])
        precondition(oldData == content)
        // cp creates the missing destination with the read-only snapshot mode.
        let snapshot: Metadata = try channel.call("stat", ["path": oldPath])
        let copyAttrs = FSItem.SetAttributesRequest()
        copyAttrs.mode = snapshot.mode & 0o777
        precondition(copyAttrs.mode & 0o200 == 0)
        let (restored, _) = try await volume.createItem(
            named: FSFileName(string: "file"), type: .file, inDirectory: dir, attributes: copyAttrs)
        // Creation may remove permissions under the daemon's umask.
        let created = try await volume.attributes(FSItem.GetAttributesRequest(), of: restored)
        precondition(created.mode & ~copyAttrs.mode == 0)
        try await volume.openItem(restored, modes: [.write])
        let copied = try await volume.write(contents: oldData, to: restored, at: 0)
        precondition(copied == content.count)
        // cp reapplies the masked snapshot mode while the destination is open.
        let preserve = FSItem.SetAttributesRequest()
        preserve.mode = created.mode
        let infoAfterCopy = try await volume.setAttributes(preserve, on: restored)
        precondition(infoAfterCopy.mode == created.mode)
        // Closing the creator must also retire its write access.
        try await volume.closeItem(restored, modes: [])
        let writer = try restored.node()
        precondition(writer.handle == nil)
        if geteuid() != 0 {
            do {
                try await volume.openItem(restored, modes: [.write])
                throw POSIXError(.EIO)
            } catch POSIXError.EACCES {}
        }
        let writable = FSItem.SetAttributesRequest()
        writable.mode = created.mode | 0o200
        _ = try await volume.setAttributes(writable, on: restored)
        try await volume.openItem(restored, modes: [.write])
        let (scratch, _) = try await volume.createItem(
            named: name, type: .file, inDirectory: dir, attributes: attrs)
        try await volume.openItem(scratch, modes: [.write])
        try await volume.removeItem(scratch, named: name, fromDirectory: dir)
        // End the mount with two live writers. FSKit can send the final
        // reclaim after unmount, before deactivation and resource unload.
        let unlinked = try scratch.node()
        precondition(writer.handle != nil && unlinked.handle != nil && unlinked.detached)
        await volume.unmount()
        precondition(writer.handle == nil && unlinked.handle == nil)
        try await volume.reclaimItem(scratch)
        try await volume.reclaimItem(restored)
        try await volume.deactivate(options: [])
        try channel.finish()
        do {
            let _: [Data] = try channel.call("list", ["path": Data("/".utf8)])
            throw POSIXError(.EIO)
        } catch POSIXError.ENOTCONN {}
    }
}
