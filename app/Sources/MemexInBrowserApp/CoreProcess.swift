import AppKit
import Foundation

enum CoreProcessError: LocalizedError {
    case previousCoreStillRunning

    var errorDescription: String? {
        "이전 코어가 아직 끝나지 않았어요."
    }
}

/// Starts and stops the bundled local core.
final class CoreProcess: @unchecked Sendable {
    static let alreadyRunningExitCode: Int32 = 3
    static let arguments = ["run"]

    private let executable: URL
    private let home: URL
    private let memoryKey: Data?
    private let adminKey: Data?
    private var process: Process?
    private var stopDone: DispatchGroup?  // set while a stop is under way; start() and a second stop wait on it
    private var dying: Process?  // an old core still alive after stop's last wait (SIGKILL normally ends it)
    private let lock = NSLock()
    private(set) var lastExitCode: Int32?
    private var terminationObserver: NSObjectProtocol?

    init(executable: URL, home: URL, memoryKey: Data? = nil, adminKey: Data? = nil) {
        self.executable = executable
        self.home = home
        self.memoryKey = memoryKey
        self.adminKey = adminKey
    }

    static func coreURL(environment: [String: String], executable: URL?) -> URL {
        if let path = environment["MIB_CORE"], !path.isEmpty { return URL(fileURLWithPath: path) }
        let appExecutable = executable ?? Bundle.main.executableURL ?? URL(fileURLWithPath: "/MemexInBrowserApp")
        return appExecutable.deletingLastPathComponent().appendingPathComponent("mib-core")
    }

    /// Exit code 3 means another core already serves this data folder: not an error.
    static func isFailure(exitCode: Int32) -> Bool {
        exitCode != 0 && exitCode != alreadyRunningExitCode
    }

    /// Starts the core unless it runs. A stop under way finishes first, so an old core and a new one
    /// never run at the same time.
    func start() throws {
        lock.lock()
        defer { lock.unlock() }
        while let g = stopDone {
            lock.unlock()
            g.wait()
            lock.lock()
        }
        if let d = dying {
            if d.isRunning { throw CoreProcessError.previousCoreStillRunning }
            dying = nil
        }
        if let p = process, p.isRunning { return }
        let p = Process()
        p.executableURL = executable
        let keyPipe = memoryKey.map { _ in Pipe() }
        p.arguments = Self.arguments + (keyPipe == nil ? [] : [
            adminKey == nil ? "--memory-key-stdin" : "--app-keys-stdin"
        ])
        var env = ProcessInfo.processInfo.environment
        env["MIB_HOME"] = home.path
        p.environment = env
        p.standardInput = keyPipe.map { $0 as Any } ?? FileHandle.nullDevice
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        p.terminationHandler = { [weak self] proc in
            self?.lock.lock()
            self?.lastExitCode = proc.terminationStatus
            self?.lock.unlock()
        }
        defer { try? keyPipe?.fileHandleForWriting.close() }
        try p.run()
        process = p
        if let key = memoryKey, let writer = keyPipe?.fileHandleForWriting {
            try writer.write(contentsOf: key)
            if let adminKey {
                try writer.write(contentsOf: adminKey)
            }
        }
    }

    var isRunning: Bool {
        lock.lock()
        defer { lock.unlock() }
        return stopDone != nil || (dying?.isRunning ?? false) || (process?.isRunning ?? false)
    }

    var pid: Int32? {
        lock.lock()
        defer { lock.unlock() }
        guard let p = process, p.isRunning else { return nil }
        return p.processIdentifier
    }

    /// Stop the core whenever the app quits, not only from the menu: AppleScript quit, logout and
    /// restart all post willTerminate.
    func stopOnTermination(center: NotificationCenter = .default) {
        terminationObserver = center.addObserver(forName: NSApplication.willTerminateNotification,
                                                 object: nil, queue: nil) { [weak self] _ in self?.stop() }
    }

    /// SIGTERM, then SIGKILL if the core has not exited after `timeout` seconds (a hung core, or one
    /// stopped with SIGSTOP, never handles SIGTERM). Returns once the process is gone or after a final
    /// 2 s wait; it never blocks without a limit. A stop called while another is under way waits for
    /// that one, so it too returns only when the old core is gone.
    func stop(timeout: TimeInterval = 3) {
        lock.lock()
        if let g = stopDone {
            lock.unlock()
            g.wait()
            return
        }
        let target = process ?? dying
        process = nil
        dying = nil
        guard let p = target else {
            lock.unlock()
            return
        }
        let done = DispatchGroup()
        done.enter()
        stopDone = done
        lock.unlock()
        var outlived = false
        if p.isRunning {
            p.terminate()
            if !Self.waitForExit(p, timeout: timeout) {
                kill(p.processIdentifier, SIGKILL)
                outlived = !Self.waitForExit(p, timeout: 2)
            }
        }
        lock.lock()
        stopDone = nil
        if outlived { dying = p }  // still counts as running; start() refuses until it is gone
        lock.unlock()
        done.leave()
    }

    /// Stop the old core off the calling thread, then start a new one once the old one is gone.
    func restart(timeout: TimeInterval = 3) async throws {
        await Task.detached { [self] in self.stop(timeout: timeout) }.value
        try start()
    }

    private static func waitForExit(_ p: Process, timeout: TimeInterval) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while p.isRunning {
            if Date() >= deadline { return false }
            usleep(20_000)
        }
        return true
    }
}
