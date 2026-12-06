import Darwin
import Foundation
import XCTest

@testable import MemexInBrowserApp

/// A Unix socket that accepts connections and never answers, like a hung core.
private final class SilentServer {
    let path: String
    private let fd: Int32

    init() throws {
        path = "/tmp/mib-silent-\(getpid())-\(UInt32.random(in: 0...UInt32.max)).sock"
        unlink(path)
        fd = socket(AF_UNIX, SOCK_STREAM, 0)
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            path.utf8CString.withUnsafeBytes { src in buf.copyMemory(from: src) }
        }
        let size = socklen_t(MemoryLayout<sockaddr_un>.size)
        let ok = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, size) }
        }
        guard ok == 0, listen(fd, 4) == 0 else { throw NSError(domain: "SilentServer", code: Int(errno)) }
    }

    deinit {
        close(fd)
        unlink(path)
    }
}

final class CoreClientTests: XCTestCase {
    func testStatusTimesOutWhenCoreDoesNotAnswer() async throws {
        let server = try SilentServer()
        let client = CoreClient(socketPath: server.path, timeout: 0.5)
        let start = Date()
        do {
            _ = try await client.status()
            XCTFail("status() should throw")
        } catch {}
        XCTAssertLessThan(Date().timeIntervalSince(start), 3.0)
    }

    func testStatusFailsFastWhenNoSocket() async {
        let client = CoreClient(socketPath: "/tmp/mib-no-such-\(getpid()).sock", timeout: 0.5)
        let start = Date()
        do {
            _ = try await client.status()
            XCTFail("status() should throw")
        } catch {}
        XCTAssertLessThan(Date().timeIntervalSince(start), 3.0)
    }
}

private actor HandoffCore: ConnectionsCoreClient {
    struct Decision: Equatable {
        let id: String
        let destination: String
        let digest: String
    }

    private(set) var decisions: [Decision] = []

    func admin(_ request: Data, key: Data) async throws -> Data {
        let value = try XCTUnwrap(JSONSerialization.jsonObject(with: request.dropFirst(4)) as? [String: String])
        let id = try XCTUnwrap(value["grant_id"])
        if value["type"] == "mcp_handoff_preview" {
            return try JSONSerialization.data(withJSONObject: [
                "id": id, "grant_id": id, "destination": "Receiver \(id)",
                "payload_sha256": "digest for \(id)", "question": value["question"] ?? ""
            ])
        }
        decisions.append(Decision(
            id: try XCTUnwrap(value["id"]),
            destination: try XCTUnwrap(value["destination"]),
            digest: try XCTUnwrap(value["payload_sha256"])
        ))
        return Data(#"{"type":"mcp_handoff_queued"}"#.utf8)
    }
}

extension CoreClientTests {
    @MainActor
    func testClickCannotApproveHandoffThatReplacedTheDisplayedPreview() async throws {
        let core = HandoffCore()
        let model = ConnectionsModel(client: core, adminKey: Data(repeating: 1, count: 32))
        await model.prepareHandoff(to: "A", question: "First question")
        let displayed = try XCTUnwrap(model.handoff)
        await model.prepareHandoff(to: "B", question: "Second question")
        let replacement = try XCTUnwrap(model.handoff)

        await model.submitHandoff(displayed, confirmed: true)
        let decisionsAfterStaleClick = await core.decisions
        XCTAssertEqual(decisionsAfterStaleClick, [])
        XCTAssertEqual(model.handoff?.id, replacement.id)

        await model.submitHandoff(replacement, confirmed: true)
        let decisions = await core.decisions
        XCTAssertEqual(decisions, [.init(id: "B", destination: "Receiver B", digest: "digest for B")])
    }
}
