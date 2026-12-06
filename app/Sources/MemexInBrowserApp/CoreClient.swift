import Foundation
import Network

struct CoreStatus: Decodable, Sendable {
    struct Profile: Decodable, Sendable {
        let profileId: String
        let profileName: String
        let connected: Bool
    }

    let profiles: [Profile]
    let soulName: String
    let soulVersion: String
    let soulError: String?
    let memoryAvailable: Bool?
    let version: String

    var connectedCount: Int { profiles.filter(\.connected).count }

    static func decode(_ data: Data) throws -> CoreStatus {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return try decoder.decode(CoreStatus.self, from: data)
    }
}

enum StatusLine {
    static func text(for s: CoreStatus) -> String { "연결된 프로필 \(s.connectedCount)개 · 소울: \(s.soulName)" }
    static func error(for s: CoreStatus) -> String? { s.soulError }
}

/// Asks the running core for its status over the Unix socket (Network.framework, NWEndpoint.unix).
final class CoreClient: Sendable {
    enum ClientError: Error { case closed, badFrame, coreError(String), timeout }

    let socketPath: String
    /// Seconds before a request to a core that does not answer is given up.
    let timeout: TimeInterval

    init(socketPath: String, timeout: TimeInterval = 3) {
        self.socketPath = socketPath
        self.timeout = timeout
    }

    func status() async throws -> CoreStatus {
        let hello = try Frame.encode(["type": "hello", "client": "cli", "protocol": 1])
        let ask = try Frame.encode(["type": "status"])
        let body = try await exchange(send: hello + ask, until: "status")
        return try CoreStatus.decode(body)
    }

    func admin(_ request: Data, key: Data) async throws -> Data {
        let token = key.map { String(format: "%02x", $0) }.joined()
        let hello = try Frame.encode(["type": "hello", "client": "mcp_admin", "protocol": 1, "token": token])
        return try await exchange(send: hello + request, until: nil)
    }

    private func exchange(send payload: Data, until type: String?) async throws -> Data {
        let conn = NWConnection(to: .unix(path: socketPath), using: .tcp)
        let queue = DispatchQueue(label: "mib.core-client")
        defer { conn.cancel() }
        // Cancelling completes any pending start or receive with an error, so a hung core cannot block us.
        queue.asyncAfter(deadline: .now() + timeout) { conn.cancel() }
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Void, Error>) in
            let once = Once()
            conn.stateUpdateHandler = { state in
                switch state {
                case .ready: once.run { cont.resume() }
                case .failed(let e), .waiting(let e): once.run { cont.resume(throwing: e) }
                case .cancelled: once.run { cont.resume(throwing: ClientError.closed) }
                default: break
                }
            }
            conn.start(queue: queue)
        }
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Void, Error>) in
            conn.send(content: payload, completion: .contentProcessed { err in
                if let err { cont.resume(throwing: err) } else { cont.resume() }
            })
        }
        while true {
            let header = try await receive(conn, exactly: 4)
            guard let n = Frame.decodeLength(header), n <= Frame.maxLength else { throw ClientError.badFrame }
            let body = try await receive(conn, exactly: Int(n))
            let obj = try JSONSerialization.jsonObject(with: body) as? [String: Any]
            if obj?["type"] as? String == "error" {
                throw ClientError.coreError(obj?["message"] as? String ?? "error")
            }
            if type == nil || obj?["type"] as? String == type { return body }
        }
    }

    private func receive(_ conn: NWConnection, exactly n: Int) async throws -> Data {
        var out = Data()
        while out.count < n {
            let chunk: Data = try await withCheckedThrowingContinuation { cont in
                conn.receive(minimumIncompleteLength: 1, maximumLength: n - out.count) { data, _, done, err in
                    if let err { cont.resume(throwing: err) }
                    else if let data, !data.isEmpty { cont.resume(returning: data) }
                    else if done { cont.resume(throwing: ClientError.closed) }
                    else { cont.resume(returning: Data()) }
                }
            }
            out.append(chunk)
        }
        return out
    }
}

/// Runs a closure at most once; NWConnection may report several states.
private final class Once: @unchecked Sendable {
    private let lock = NSLock()
    private var done = false

    func run(_ body: () -> Void) {
        lock.lock()
        defer { lock.unlock() }
        guard !done else { return }
        done = true
        body()
    }
}
