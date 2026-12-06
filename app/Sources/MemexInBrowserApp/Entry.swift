import AppKit
import Darwin
import Foundation
import SwiftUI

final class HomeInstanceLock {
    private let descriptor: Int32

    init?(home: URL) throws {
        let home = home.standardizedFileURL.resolvingSymlinksInPath()
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        let path = home.appendingPathComponent("app-instance.lock").path
        let descriptor = open(path, O_CREAT | O_WRONLY | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard descriptor >= 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
        var info = stat()
        guard fstat(descriptor, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_uid == geteuid() else {
            close(descriptor)
            throw POSIXError(.EINVAL)
        }
        guard flock(descriptor, LOCK_EX | LOCK_NB) == 0 else {
            let failure = errno
            close(descriptor)
            if failure == EWOULDBLOCK { return nil }
            throw POSIXError(POSIXErrorCode(rawValue: failure) ?? .EIO)
        }
        self.descriptor = descriptor
    }

    deinit { close(descriptor) }
}

@main
enum MemexEntry {
    @MainActor
    static func main() {
        let args = CommandLine.arguments
        if args.dropFirst().first == "--delete-memory-key" {
            guard args.count == 3, args[2].hasPrefix("/") else {
                exit(2)
            }
            do {
                try MemoryKeychain.remove(home: URL(fileURLWithPath: args[2]))
            } catch {
                FileHandle.standardError.write(Data("Could not remove the Memex Keychain item.\n".utf8))
                exit(1)
            }
            return
        }
        do {
            let home = Paths.home()
            guard let instance = try HomeInstanceLock(home: home) else { return }
            withExtendedLifetime(instance) {
                if args.dropFirst().first == "--qa-background" {
                    let parent = home.deletingLastPathComponent()
                    let bundle = Bundle.main.bundleURL.resolvingSymlinksInPath()
                    guard bundle.path.hasPrefix(parent.path + "/"),
                          (try? parent.appendingPathComponent(".memex-validation")
                            .resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true else {
                        exit(2)
                    }
                    let app = NSApplication.shared
                    app.setActivationPolicy(.prohibited)
                    let model = AppModel()
                    withExtendedLifetime(model) { app.run() }
                } else {
                    MemexInBrowserApp.main()
                }
            }
        } catch {
            FileHandle.standardError.write(Data("Could not lock the Memex application data folder.\n".utf8))
            exit(1)
        }
    }
}
