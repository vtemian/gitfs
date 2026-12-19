import Foundation
import FSKit

@main
struct ClientTest {
    static func main() throws {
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
        let items = Items(channel: channel)
        let folder = try items.root.child(FSFileName(string: "current"))
        let (current, stat) = try items.lookup(folder, in: items.root)
        precondition(stat.attributes(for: current).type == .directory)
        let source = try current.child(FSFileName(string: "file"))
        let (node, _) = try items.lookup(source, in: current)
        let before = try items.read(node, at: 0, length: 10)
        precondition(before == content)
        let payload = Data(repeating: 0x7f, count: 1024 * 1024 + 8)
        let written = try items.write(payload, to: node, at: 0)
        precondition(written == payload.count)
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
        try channel.finish()
    }
}
