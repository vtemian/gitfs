import Foundation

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
        try channel.finish()
    }
}
