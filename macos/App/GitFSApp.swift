import AppKit
import FSKit

@main
struct GitFSApp {
    @MainActor static func main() async {
        let extensions = try? await FSClient.shared.installedExtensions
        let enabled = extensions?.contains { module in
            module.bundleIdentifier == "md.gitfs.app.filesystem" && module.isEnabled
        } == true
        if CommandLine.arguments.contains("--check-extension") {
            guard extensions != nil else { exit(EX_SOFTWARE) }
            exit(enabled ? EXIT_SUCCESS : EX_UNAVAILABLE)
        }
        let app = NSApplication.shared
        app.setActivationPolicy(.regular)
        let alert = NSAlert()
        if enabled {
            alert.messageText = "GitFS is ready"
            alert.informativeText = "Mount a repository in Terminal with gitfs REMOTE EMPTY_DIRECTORY."
            alert.addButton(withTitle: "Done")
        } else {
            alert.messageText = "Enable the GitFS file system"
            alert.informativeText = "In System Settings, open General → Login Items & Extensions → File System Extensions. Enable GitFS, then run the mount command in Terminal."
            alert.addButton(withTitle: "Open System Settings")
            alert.addButton(withTitle: "Later")
        }
        app.activate()
        if alert.runModal() == .alertFirstButtonReturn && !enabled {
            #if compiler(>=6.4)
            if #available(macOS 27, *), FSClient.shared.openFileSystemExtensionsSettings() { return }
            #endif
            if let url = URL(string: "x-apple.systempreferences:com.apple.LoginItems-Settings.extension") {
                NSWorkspace.shared.open(url)
            }
        }
    }
}
