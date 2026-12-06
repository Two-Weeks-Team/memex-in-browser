import AppKit
import XCTest
@testable import MemexInBrowserApp

final class CoreProcessTests: XCTestCase {
    private var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("mib-proc-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: dir)
    }

    func testApplicationInstanceLockUsesTheCanonicalDataFolder() throws {
        let home = dir.appendingPathComponent("home")
        var primary = try HomeInstanceLock(home: home)
        XCTAssertNotNil(primary)
        let alias = dir.appendingPathComponent("alias")
        try FileManager.default.createSymbolicLink(at: alias, withDestinationURL: home)
        XCTAssertNil(try HomeInstanceLock(home: alias))
        let other = try HomeInstanceLock(home: dir.appendingPathComponent("other"))
        XCTAssertNotNil(other)
        primary = nil
        XCTAssertNotNil(try HomeInstanceLock(home: alias))
    }

    /// A stand-in for python that ignores its arguments and runs until terminated.
    private func fakeCore() throws -> URL {
        let url = dir.appendingPathComponent("python3")
        try "#!/bin/sh\nexec sleep 30\n".write(to: url, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        return url
    }

    /// A stand-in for a hung core: it ignores SIGTERM, and creates `<script>.ready` once the trap is set.
    private func stubbornPython() throws -> URL {
        let url = dir.appendingPathComponent("python3-stubborn")
        try "#!/bin/sh\ntrap '' TERM\n: > \"$0.ready\"\nwhile :; do sleep 0.1; done\n"
            .write(to: url, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        return url
    }

    /// Wait until the stubborn script has set its SIGTERM trap (a first exec can be slow on macOS).
    private func waitUntilStubborn(_ script: URL) throws {
        let ready = script.path + ".ready"
        let deadline = Date().addingTimeInterval(10)
        while !FileManager.default.fileExists(atPath: ready) {
            if Date() >= deadline { throw CocoaError(.executableLoad) }  // the stand-in never started
            Thread.sleep(forTimeInterval: 0.02)
        }
    }


    func testMemoryKeyReachesCoreThroughStandardInput() throws {
        let script = dir.appendingPathComponent("core-key")
        let body = """
        #!/bin/sh
        cat > "$MIB_HOME/payload"
        printf '%s\\n' "$@" > "$MIB_HOME/arguments"
        exec sleep 30
        """
        try body.write(to: script, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
        let key = Data(repeating: 49, count: 32)
        let core = CoreProcess(executable: script, home: dir, memoryKey: key)
        defer { core.stop() }
        try core.start()
        let argsFile = dir.appendingPathComponent("arguments")
        let deadline = Date().addingTimeInterval(3)
        while !FileManager.default.fileExists(atPath: argsFile.path), Date() < deadline {
            Thread.sleep(forTimeInterval: 0.01)
        }
        XCTAssertEqual(try Data(contentsOf: dir.appendingPathComponent("payload")), key)
        let args = try String(contentsOf: argsFile, encoding: .utf8)
        XCTAssertEqual(args.split(whereSeparator: \.isNewline).last, "--memory-key-stdin")
        XCTAssertFalse(args.contains(String(repeating: "1", count: 32)))
    }

    /// Quitting from outside the menu (AppleScript, logout, restart) must stop the core too.
    func testCoreStopsWhenAppWillTerminate() throws {
        let center = NotificationCenter()
        let core = CoreProcess(executable: try fakeCore(), home: dir)
        core.stopOnTermination(center: center)
        try core.start()
        XCTAssertTrue(core.isRunning)
        center.post(name: NSApplication.willTerminateNotification, object: nil)
        XCTAssertFalse(core.isRunning)
    }

    /// A core that does not exit on SIGTERM (hung) is killed after the timeout instead of blocking forever.
    func testStopKillsACoreThatDoesNotExit() throws {
        let script = try stubbornPython()
        let core = CoreProcess(executable: script, home: dir)
        try core.start()
        let pid = try XCTUnwrap(core.pid)
        try waitUntilStubborn(script)
        let t0 = Date()
        core.stop(timeout: 0.5)
        XCTAssertLessThan(Date().timeIntervalSince(t0), 3)
        XCTAssertFalse(core.isRunning)
        XCTAssertNotEqual(kill(pid, 0), 0)  // the process is gone
    }

    /// Restarting waits for the old core off the main thread, then starts a new one.
    func testRestartStartsANewCoreAfterTheOldOneExits() async throws {
        let script = try stubbornPython()
        let core = CoreProcess(executable: script, home: dir)
        try core.start()
        let old = try XCTUnwrap(core.pid)
        try waitUntilStubborn(script)
        let t0 = Date()
        try await core.restart(timeout: 0.5)
        XCTAssertGreaterThanOrEqual(Date().timeIntervalSince(t0), 0.45)  // it really had to kill the old core
        let new = try XCTUnwrap(core.pid)
        XCTAssertNotEqual(new, old)
        XCTAssertNotEqual(kill(old, 0), 0)
        XCTAssertTrue(core.isRunning)
        core.stop()
    }

    /// Start a stubborn core and begin stopping it on another thread; returns once that stop is under way.
    private func stopInBackground(_ core: CoreProcess, timeout: TimeInterval) async throws -> Task<Void, Never> {
        let task = Task.detached { core.stop(timeout: timeout) }
        let deadline = Date().addingTimeInterval(5)
        while core.pid != nil {  // the first stop has taken the process
            if Date() >= deadline { throw CocoaError(.executableLoad) }
            try await Task.sleep(for: .milliseconds(10))
        }
        return task
    }

    /// A second stop while the first is still waiting for the old core returns only once it is gone,
    /// and the core counts as running until then.
    func testOverlappingStopsWaitForTheFirst() async throws {
        let script = try stubbornPython()
        let core = CoreProcess(executable: script, home: dir)
        try core.start()
        let old = try XCTUnwrap(core.pid)
        try waitUntilStubborn(script)
        let first = try await stopInBackground(core, timeout: 1.0)
        XCTAssertTrue(core.isRunning)  // the old core is still alive
        core.stop(timeout: 0.1)
        XCTAssertNotEqual(kill(old, 0), 0, "the second stop returned while the old core was alive")
        XCTAssertFalse(core.isRunning)
        await first.value
    }

    /// start() during a stop waits for the old core to exit before it starts a new one.
    func testStartDuringAStopWaitsForTheOldCore() async throws {
        let script = try stubbornPython()
        let core = CoreProcess(executable: script, home: dir)
        try core.start()
        let old = try XCTUnwrap(core.pid)
        try waitUntilStubborn(script)
        let first = try await stopInBackground(core, timeout: 0.6)
        try core.start()
        XCTAssertNotEqual(kill(old, 0), 0, "a new core started while the old one was alive")
        let new = try XCTUnwrap(core.pid)
        XCTAssertNotEqual(new, old)
        await first.value
        XCTAssertTrue(core.isRunning)  // the first stop finished with the old core, not the new one
        core.stop()
    }
}
