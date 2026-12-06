import AppKit
import SwiftUI

@MainActor
final class AppModel: ObservableObject {
    @Published var line = "코어에 연결하는 중이에요."
    @Published var soulError: String?
    @Published var memoryError: String?
    @Published var reachable = false
    private var refreshing = false

    let home: URL
    let core: CoreProcess
    let connections: ConnectionsModel
    let validation: ValidationModel
    private let client: CoreClient
    private var timer: Timer?

    init() {
        let env = ProcessInfo.processInfo.environment
        home = Paths.home(environment: env)
        let adminKey = try? MemoryKeychain.randomKey()
        core = CoreProcess(executable: CoreProcess.coreURL(environment: env, executable: Bundle.main.executableURL),
                           home: home, memoryKey: try? MemoryKeychain.loadOrCreate(home: home), adminKey: adminKey)
        client = CoreClient(socketPath: Paths.socket(home: home).path)
        connections = ConnectionsModel(client: client, adminKey: adminKey)
        validation = ValidationModel(client: client, adminKey: adminKey, home: home)
        core.stopOnTermination()
        startCore()
        timer = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [weak self] _ in
            Task { @MainActor in await self?.refresh() }
        }
        Task { await refresh() }
    }

    func startCore() {
        do {
            try core.start()
        } catch {
            line = "코어를 시작하지 못했어요: \(error.localizedDescription)"
        }
    }

    func restartCore() {
        // Waiting for the old core happens off the main thread, so the menu stays responsive.
        Task {
            do {
                try await core.restart()
            } catch {
                line = "코어를 시작하지 못했어요: \(error.localizedDescription)"
            }
            try? await Task.sleep(for: .milliseconds(500))
            await refresh()
        }
    }

    func refresh() async {
        guard !refreshing else { return }  // at most one request in flight
        refreshing = true
        defer { refreshing = false }
        do {
            let st = try await client.status()
            line = StatusLine.text(for: st)
            soulError = StatusLine.error(for: st)
            memoryError = st.memoryAvailable == false ? "기억 저장소를 열 수 없어요. 키체인을 확인한 뒤 앱을 다시 열어 주세요." : nil
            reachable = true
            await connections.pollPreviews()
        } catch {
            reachable = false
            soulError = nil
            memoryError = nil
            line = "코어에 연결할 수 없어요."
            // The core died, or another app instance that owned it quit: start ours again.
            // If a core is already running elsewhere, ours exits with code 3 and nothing changes.
            if !core.isRunning { startCore() }
        }
    }

    func openSoul() {
        NSWorkspace.shared.open(Paths.soul(home: home))
    }

    func quit() {
        timer?.invalidate()
        NSApplication.shared.terminate(nil)  // willTerminate stops the core
    }
}

struct MenuContent: View {
    @ObservedObject var model: AppModel
    @ObservedObject var connections: ConnectionsModel
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Text(model.line)
        if let err = model.soulError {
            Text(err)
        }
        if let err = model.memoryError {
            Text(err)
        }
        Divider()
        Button(connections.previews.isEmpty ? "AI 연결" : "AI 연결 · 전송 확인 \(connections.previews.count)건") {
            openWindow(id: "connections")
            NSApp.activate()
        }
        Button("검증 실행") {
            openWindow(id: "validation")
            NSApp.activate()
        }
        Button("soul.md 열기") { model.openSoul() }
        Button("코어 다시 시작") { model.restartCore() }
        Divider()
        Button("종료") { model.quit() }
            .keyboardShortcut("q")
    }
}

struct MemexInBrowserApp: App {
    @StateObject private var model = AppModel()

    var body: some Scene {
        MenuBarExtra {
            MenuContent(model: model, connections: model.connections)
        } label: {
            Image(nsImage: MemexMenuBarIcon.image)
                .accessibilityLabel("Memex in Browser")
        }
        Window("AI 연결", id: "connections") {
            ConnectionsView(model: model.connections)
        }
        Window("검증 실행", id: "validation") {
            ValidationView(model: model.validation)
        }
    }
}
