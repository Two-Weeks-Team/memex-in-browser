import AppKit
import SwiftUI

@MainActor
final class ValidationModel: ObservableObject {
    struct Run: Identifiable, Decodable {
        let runId: String
        let objective: String
        let candidate: String
        let version: String
        let profile: String
        let state: String
        let startedAt: String
        let time: String
        let current: String?
        let checks: [String]
        let outcomes: [String: String]
        let elapsedMs: UInt64
        let activeMs: UInt64
        let limitMs: UInt64
        let acceptancePassed: Bool
        let events: [Event]?

        var id: String { runId }
    }

    struct Event: Identifiable, Decodable {
        struct Proposal: Decodable {
            let check: String
            let action: String
        }

        let sequence: UInt
        let kind: String
        let check: String?
        let observation: String?
        let expected: String?
        let observed: String?
        let evidence: String?
        let report: String?
        let proposal: Proposal?
        var id: UInt { sequence }
    }

    private struct Reply: Decodable {
        let type: String
        let runs: [Run]?
        let run: Run?
    }

    @Published private(set) var recent: [Run] = []
    @Published private(set) var current: Run?
    @Published private(set) var problem: String?
    @Published private(set) var stopping = false
    private let client: CoreClient
    private let adminKey: Data?
    private let home: URL

    init(client: CoreClient, adminKey: Data?, home: URL) {
        self.client = client
        self.adminKey = adminKey
        self.home = home
    }

    private func send(_ request: [String: Any], expecting type: String) async throws -> Reply {
        guard let adminKey else { throw CoreClient.ClientError.coreError("App capability unavailable") }
        let data = try await client.admin(Frame.encode(request), key: adminKey)
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let reply = try decoder.decode(Reply.self, from: data)
        guard reply.type == type else { throw CoreClient.ClientError.coreError(reply.type) }
        return reply
    }

    func refresh(selected: String?) async {
        do {
            recent = try await send(["type": "validation_recent"], expecting: "validation_recent").runs ?? []
            if let id = selected ?? recent.first?.id {
                current = try await send(["type": "validation_sync", "run_id": id], expecting: "validation_status").run
            } else {
                current = nil
            }
            if current?.state != "running" { stopping = false }
            problem = nil
        } catch {
            problem = "코어에 다시 연결하면 마지막 실행 기록을 불러옵니다."
        }
    }

    func stop(_ run: Run) async {
        do {
            _ = try await send(["type": "validation_stop", "run_id": run.id], expecting: "validation_stopping")
            stopping = true
        } catch {
            problem = "실행 중지 요청을 보낼 수 없었어요."
        }
    }

    func openEvidence(_ reference: String, in run: Run) {
        guard UUID(uuidString: run.id) != nil else { return }
        let root = home.appendingPathComponent("validation").appendingPathComponent(run.id)
            .standardizedFileURL.resolvingSymlinksInPath()
        let file = root.appendingPathComponent(reference).standardizedFileURL.resolvingSymlinksInPath()
        guard file.path.hasPrefix(root.path + "/"),
              ["json", "log", "txt"].contains(file.pathExtension),
              FileManager.default.fileExists(atPath: file.path) else { return }
        NSWorkspace.shared.open(file)
    }
}

struct ValidationView: View {
    @ObservedObject var model: ValidationModel
    @State private var selected: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if !model.recent.isEmpty {
                Picker("실행", selection: $selected) {
                    Text("최근 실행").tag(String?.none)
                    ForEach(model.recent) { run in
                        Text("\(run.objective) · \(run.startedAt)").tag(Optional(run.id))
                    }
                }
            }
            if let problem = model.problem {
                Text(problem).foregroundStyle(.secondary)
            }
            if let run = model.current {
                details(run)
            } else if model.problem == nil {
                Text("저장된 검증 실행이 없어요.")
            }
            Spacer(minLength: 0)
        }
        .padding(16)
        .frame(minWidth: 560, minHeight: 360)
        .task(id: selected) {
            while !Task.isCancelled {
                await model.refresh(selected: selected)
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    @ViewBuilder
    private func details(_ run: ValidationModel.Run) -> some View {
        Text(run.objective).font(.headline)
        Text("\(run.version) · \(run.candidate) · \(run.profile)").font(.caption).textSelection(.enabled)
        Text("실행 ID \(run.id)").font(.caption).textSelection(.enabled)
        Text("\(run.startedAt) → \(run.time)").font(.caption)
        Text("경과 \(duration(run.elapsedMs)) / \(duration(run.limitMs)) · 완료한 작업 시간 \(duration(run.activeMs))")
        Text("통과 \(run.outcomes.values.filter { $0 == "passed" }.count) · 실패 \(run.outcomes.values.filter { $0 == "failed" }.count) · 대기 \(run.checks.count - run.outcomes.count)")
        if run.state == "running" {
            HStack {
                Text(run.current ?? "다음 검사 준비 중")
                Spacer()
                Button(model.stopping ? "중지 요청됨" : "실행 중지") {
                    Task { await model.stop(run) }
                }.disabled(model.stopping)
            }
        } else {
            Text("종료 상태 \(run.state)")
        }
        ScrollView {
            VStack(alignment: .leading, spacing: 9) {
                ForEach((run.events ?? []).reversed()) { event in
                    if let summary = event.report {
                        Text(summary)
                        if let proposal = event.proposal {
                            Text(proposal.action).font(.callout).textSelection(.enabled)
                        }
                    } else if let observed = event.observed ?? event.observation {
                        GroupBox(event.check ?? "") {
                            VStack(alignment: .leading) {
                                if let expected = event.expected { Text(expected).foregroundStyle(.secondary) }
                                Text(observed)
                                if let evidence = event.evidence {
                                    Button("근거 열기") { model.openEvidence(evidence, in: run) }
                                }
                            }.frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func duration(_ ms: UInt64) -> String {
        "\(ms / 60_000)분 \((ms / 1000) % 60)초"
    }
}
