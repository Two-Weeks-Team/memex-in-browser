import SwiftUI

protocol ConnectionsCoreClient: Sendable {
    func admin(_ request: Data, key: Data) async throws -> Data
}

extension CoreClient: ConnectionsCoreClient {}

@MainActor
final class ConnectionsModel: ObservableObject {
    struct Record: Identifiable, Decodable {
        let id: String
        let title: String
    }

    struct Client: Identifiable, Decodable {
        let id: String
        let name: String
        let destination: String
        let external: Bool
    }

    struct Preview: Identifiable, Decodable {
        let id: String
        let client: String
        let destination: String
        let tool: String
        let payloadSha256: String
    }

    struct PreviewDetail: Decodable {
        let type: String
        let id: String
        let payloadSha256: String
        let payloadText: String
    }

    struct Exposure: Identifiable, Decodable {
        let id: Int
        let client: String
        let tool: String
        let time: String
        let recordIds: [String]
        let outcome: String
    }

    struct Handoff: Decodable {
        let id: String
        let grantId: String
        let destination: String
        let question: String
        let payloadSha256: String
    }

    struct RevealedRecord: Decodable {
        let recordId: String
        let title: String?
        let body: String?
        let objective: String?
    }

    private struct Reply: Decodable {
        let type: String
        let clients: [Client]?
        let records: [Record]?
        let requests: [Preview]?
        let calls: [Exposure]?
        let token: String?
        let record: RevealedRecord?
    }

    @Published private(set) var clients: [Client] = []
    @Published private(set) var records: [Record] = []
    @Published private(set) var previews: [Preview] = []
    @Published private(set) var openedPreview: PreviewDetail?
    @Published private(set) var settingsAvailable = false
    @Published private(set) var exposures: [Exposure] = []
    @Published private(set) var token: String?
    @Published private(set) var issue: String?
    @Published private(set) var handoff: Handoff?
    @Published private(set) var revealed: RevealedRecord?
    @Published private(set) var message: String?

    private let client: any ConnectionsCoreClient
    private let adminKey: Data?
    private var polling = false

    init(client: any ConnectionsCoreClient, adminKey: Data?) {
        self.client = client
        self.adminKey = adminKey
    }

    private func request(_ request: [String: Any]) async throws -> Data {
        guard let adminKey else { throw CoreClient.ClientError.coreError("App capability unavailable") }
        let frame = try Frame.encode(request)
        return try await client.admin(frame, key: adminKey)
    }

    private func decode<T: Decodable>(_ type: T.Type, from data: Data) throws -> T {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return try decoder.decode(type, from: data)
    }

    private func send(_ request: [String: Any], expecting type: String) async throws -> Reply {
        let reply = try decode(Reply.self, from: await self.request(request))
        guard reply.type == type else { throw CoreClient.ClientError.coreError(reply.type) }
        return reply
    }

    @discardableResult
    func refresh() async -> Bool {
        do {
            let settings = try await send(["type": "mcp_settings"], expecting: "mcp_settings")
            let log = try await send(["type": "mcp_log"], expecting: "mcp_log")
            clients = settings.clients ?? []
            records = settings.records ?? []
            exposures = log.calls ?? []
            settingsAvailable = true
            issue = nil
            return true
        } catch {
            issue = "AI 연결 설정을 읽을 수 없어요."
            return false
        }
    }

    func pollPreviews() async {
        guard !polling else { return }
        polling = true
        defer { polling = false }
        guard let reply = try? await send(["type": "mcp_pending"], expecting: "mcp_pending") else { return }
        previews = reply.requests ?? []
        if let openedPreview, !previews.contains(where: { $0.id == openedPreview.id }) {
            self.openedPreview = nil
        }
    }

    func openPreview(_ preview: Preview) async {
        openedPreview = nil
        do {
            let data = try await request(["type": "mcp_pending_detail", "id": preview.id])
            let detail = try decode(PreviewDetail.self, from: data)
            guard detail.type == "mcp_pending_detail", detail.id == preview.id,
                  detail.payloadSha256 == preview.payloadSha256,
                  previews.contains(where: { $0.id == preview.id }) else { return }
            openedPreview = detail
        } catch {
            issue = "전송 내용이 바뀌었거나 만료됐어요."
        }
    }

    func add(name: String, destination: String, external: Bool, tools: Set<String>, records: Set<String>) async {
        do {
            token = try await send([
                "type": "mcp_grant", "client_name": name, "destination": destination,
                "delivery": external ? "external" : "local", "tools": tools.sorted(),
                "record_ids": records.sorted()
            ], expecting: "mcp_granted").token
            await refresh()
        } catch {
            issue = "AI 연결을 추가하지 못했어요."
        }
    }

    func revoke(_ target: Client) async {
        do {
            _ = try await send(["type": "mcp_revoke", "grant_id": target.id], expecting: "mcp_revoked")
            token = nil
            revealed = nil
            if handoff?.grantId == target.id { handoff = nil }
            await refresh()
        } catch {
            issue = "접근을 해제하지 못했어요."
        }
    }

    func decide(_ preview: Preview, approved: Bool) async {
        if approved {
            guard let openedPreview, openedPreview.id == preview.id,
                  openedPreview.payloadSha256 == preview.payloadSha256 else { return }
        }
        do {
            _ = try await send([
                "type": "mcp_decide", "id": preview.id, "decision": approved ? "approve" : "cancel",
                "destination": preview.destination, "payload_sha256": preview.payloadSha256
            ], expecting: "mcp_decided")
            await pollPreviews()
            await refresh()
        } catch {
            issue = "요청이 바뀌었거나 만료됐어요."
            await pollPreviews()
        }
    }

    func prepareHandoff(to id: String, question: String) async {
        do {
            let data = try await request(["type": "mcp_handoff_preview", "grant_id": id, "question": question])
            handoff = try decode(Handoff.self, from: data)
            message = nil
        } catch {
            issue = "질문과 전송 대상을 확인할 수 없어요."
        }
    }

    func submitHandoff(_ selected: Handoff, confirmed: Bool) async {
        guard handoff?.id == selected.id else {
            issue = "질문 미리보기가 바뀌었거나 만료됐어요."
            return
        }
        do {
            _ = try await send([
                "type": "mcp_handoff_decide", "id": selected.id, "grant_id": selected.grantId,
                "question": selected.question, "destination": selected.destination,
                "payload_sha256": selected.payloadSha256, "decision": confirmed ? "approve" : "cancel"
            ], expecting: confirmed ? "mcp_handoff_queued" : "mcp_handoff_cancelled")
            message = confirmed ? "선택한 클라이언트가 질문을 한 번 가져갈 수 있어요." : "질문 전송을 취소했어요."
        } catch {
            issue = "질문 미리보기가 바뀌었거나 만료됐어요."
        }
        if handoff?.id == selected.id { handoff = nil }
    }

    func reveal(_ id: String, in exposure: Exposure) async {
        do {
            revealed = try await send([
                "type": "mcp_log_open", "exposure_id": exposure.id, "record_id": id
            ], expecting: "mcp_log_record").record
        } catch {
            revealed = nil
            issue = "현재 접근 범위에서 이 기록을 열 수 없어요."
        }
    }
}

struct ConnectionsView: View {
    @ObservedObject var model: ConnectionsModel
    @State private var name = ""
    @State private var destination = ""
    @State private var external = true
    @State private var tools: Set<String> = []
    @State private var selected: Set<String> = []
    @State private var question = ""
    @State private var handoffClient = ""
    private let options = ["search_memory", "get_page", "list_topics", "get_topic"]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                if let issue = model.issue {
                    Text(issue).foregroundStyle(.red)
                }
                if let message = model.message { Text(message) }
                ForEach(model.previews) { preview in
                    GroupBox("전송 확인") {
                        VStack(alignment: .leading, spacing: 8) {
                            Text("대상 \(preview.destination)")
                            Text(preview.tool).font(.caption)
                            let detail = model.openedPreview
                            if let detail, detail.id == preview.id {
                                ScrollView {
                                    Text(verbatim: detail.payloadText)
                                        .font(.system(.caption, design: .monospaced))
                                        .textSelection(.enabled)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }.frame(maxHeight: 180)
                            }
                            HStack {
                                Button("취소") { Task { await model.decide(preview, approved: false) } }
                                if detail?.id == preview.id {
                                    Button("이 내용 전송") { Task { await model.decide(preview, approved: true) } }
                                } else {
                                    Button("전송 내용 확인") { Task { await model.openPreview(preview) } }
                                }
                            }
                        }.frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                GroupBox("연결") {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(model.clients) { client in
                            HStack {
                                Text(client.name).fontWeight(.medium)
                                Text(client.destination).foregroundStyle(.secondary)
                                Spacer()
                                Button("접근 해제") { Task { await model.revoke(client) } }
                            }
                        }
                        if model.settingsAvailable && model.clients.isEmpty { Text("활성 연결이 없어요.") }
                    }.frame(maxWidth: .infinity, alignment: .leading)
                }
                if !model.clients.isEmpty {
                    GroupBox("질문 넘기기") {
                        VStack(alignment: .leading, spacing: 8) {
                            Picker("받는 클라이언트", selection: $handoffClient) {
                                Text("선택").tag("")
                                ForEach(model.clients) { client in
                                    Text(client.name).tag(client.id)
                                }
                            }
                            TextField("질문", text: $question)
                            Button("내용 확인") {
                                Task { await model.prepareHandoff(to: handoffClient, question: question) }
                            }.disabled(handoffClient.isEmpty || question.isEmpty)
                            if let handoff = model.handoff {
                                Text("대상 \(handoff.destination)")
                                Text(verbatim: handoff.question).textSelection(.enabled)
                                HStack {
                                    Button("질문 전송 취소") { Task { await model.submitHandoff(handoff, confirmed: false) } }
                                    Button("이 질문 넘기기") { Task { await model.submitHandoff(handoff, confirmed: true) } }
                                }
                            }
                        }.frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                GroupBox("연결 추가") {
                    VStack(alignment: .leading, spacing: 8) {
                        TextField("클라이언트 이름", text: $name)
                        TextField("모델이 실행되는 곳 또는 전송 대상", text: $destination)
                        Toggle("외부 AI로 전송할 때 매번 승인", isOn: $external)
                        if !external { Text("이 Mac 안에서만 모델이 실행되는 클라이언트에 사용하세요.") }
                        ForEach(options, id: \.self) { tool in
                            Toggle(tool, isOn: contains(tool, in: $tools))
                        }
                        ForEach(model.records) { record in
                            Toggle(record.title, isOn: contains(record.id, in: $selected))
                        }
                        Button("선택한 기록만 허용") {
                            Task { await model.add(name: name, destination: destination, external: external, tools: tools, records: selected) }
                        }
                        .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty
                                  || destination.trimmingCharacters(in: .whitespaces).isEmpty
                                  || tools.isEmpty || selected.isEmpty)
                        if let token = model.token {
                            Text("클라이언트 환경 변수 MIB_MCP_TOKEN")
                            Text(token).font(.system(.caption, design: .monospaced)).textSelection(.enabled)
                        }
                    }.frame(maxWidth: .infinity, alignment: .leading)
                }
                GroupBox("노출 기록") {
                    VStack(alignment: .leading, spacing: 7) {
                        ForEach(model.exposures.reversed()) { entry in
                            VStack(alignment: .leading, spacing: 2) {
                                Text("\(entry.client) · \(entry.tool) · \(entry.outcome)")
                                Text(entry.time).font(.caption).foregroundStyle(.secondary)
                                ForEach(entry.recordIds, id: \.self) { record in
                                    Button(record) { Task { await model.reveal(record, in: entry) } }
                                        .buttonStyle(.link)
                                }
                            }
                        }
                    }.frame(maxWidth: .infinity, alignment: .leading)
                }
                if let revealed = model.revealed {
                    GroupBox(revealed.title ?? revealed.objective ?? revealed.recordId) {
                        if let body = revealed.body {
                            Text(verbatim: body).textSelection(.enabled)
                        } else {
                            Text(revealed.recordId).textSelection(.enabled)
                        }
                    }
                }
            }.padding(16)
        }
        .frame(minWidth: 500, minHeight: 380)
        .task {
            while !Task.isCancelled {
                if await model.refresh() { break }
                try? await Task.sleep(for: .seconds(1))
            }
        }
    }

    private func contains(_ value: String, in values: Binding<Set<String>>) -> Binding<Bool> {
        Binding(get: { values.wrappedValue.contains(value) }, set: { included in
            if included { values.wrappedValue.insert(value) }
            else { values.wrappedValue.remove(value) }
        })
    }
}
