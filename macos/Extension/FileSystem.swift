import CryptoKit
import Foundation
import FSKit

@main
struct GitFSExtension: UnaryFileSystemExtension {
    let fileSystem = GitFileSystem()
}

final class GitFileSystem: FSUnaryFileSystem, FSUnaryFileSystemOperations {
    private var connection: Channel?

    private func identifier(_ url: URL) -> FSContainerIdentifier {
        // Probe and load can occur in different extension processes.
        let digest = SHA256.hash(data: Data(url.standardizedFileURL.path.utf8))
        return FSContainerIdentifier(uuid: digest.withUnsafeBytes {
            UUID(uuid: $0.loadUnaligned(as: uuid_t.self))
        })
    }

    func probeResource(resource: FSResource) async throws -> FSProbeResult {
        guard let url = (resource as? FSPathURLResource)?.url,
              url.lastPathComponent.hasPrefix("gitfs-") else { return .notRecognized }
        return .usable(name: "GitFS", containerID: identifier(url))
    }

    func loadResource(resource: FSResource, options: FSTaskOptions) async throws -> FSVolume {
        guard let path = resource as? FSPathURLResource else { throw POSIXError(.EINVAL) }
        let url = path.url
        guard !options.taskOptions.contains("-f") else { throw POSIXError(.ENOTSUP) }
        guard url.startAccessingSecurityScopedResource() else { throw POSIXError(.EACCES) }
        defer { url.stopAccessingSecurityScopedResource() }
        var watch = false
        #if compiler(>=6.4)
        if #available(macOS 27, *) { watch = true }
        #endif
        let channel = try Channel(directory: url, watch: watch)
        connection = channel
        containerStatus = .ready
        // The resource only supplies the session file. Its access mode doesn't
        // govern writes to the checkout, which go through the Rust process.
        let readOnly = options.taskOptions.contains("--rdonly")
        let volume = GitVolume(id: identifier(url).volumeIdentifier, channel: channel, readOnly: readOnly)
        #if compiler(>=6.4)
        if #available(macOS 27, *) {
            channel.observe { [weak volume] paths in volume?.invalidate(paths) ?? true }
        }
        #endif
        return volume
    }

    func unloadResource(resource: FSResource, options: FSTaskOptions) async throws {
        defer { connection = nil }
        try connection?.finish()
    }
}
