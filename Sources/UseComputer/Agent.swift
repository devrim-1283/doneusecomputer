import Foundation

/// Runs Claude Code headless with only our tools, so the chat box works without any other app open.
/// The conversation stays in one process and keeps its context until the user starts a new chat.
@MainActor final class Agent {
    let token = UUID().uuidString
    private let hub: Hub
    private let store: PolicyStore
    private var process: Process?
    private var input: FileHandle?
    private var notes = ""
    private var model: String?
    private var window: Int?

    init(hub: Hub, store: PolicyStore) {
        self.hub = hub
        self.store = store
    }

    /// Keeps the list of notes ready for the next launch.
    func refreshNotes() {
        let source = Notes(policy: store.policy)
        Task { notes = (try? await Notes.offMain(timeout: 600) { source.overview() }) ?? "" }
    }

    func send(_ text: String) {
        do {
            if process?.isRunning != true { try launch() }
            hub.agentRunning = true
            try write(["type": "user", "message": ["role": "user", "content": text]])
        } catch {
            hub.agentRunning = false
            hub.post(.note, error.localizedDescription)
        }
    }

    /// Interrupts the turn but keeps the conversation. If Claude does not react, the process goes.
    func stop() {
        guard let process, process.isRunning, hub.agentRunning else { return }
        try? write(["type": "control_request", "request_id": UUID().uuidString, "request": ["subtype": "interrupt"]])
        Task {
            await pause(4)
            if hub.stopped, hub.agentRunning, self.process === process { reset() }
        }
    }

    func reset() {
        process?.terminationHandler = nil
        process?.terminate()
        process = nil
        input = nil
        window = nil
        hub.context = nil
        hub.agentRunning = false
    }

    // MARK: Plan limits

    /// Other sessions use up the same plan, so the numbers are read again every few minutes.
    func watchLimits() {
        Task {
            while !Task.isCancelled {
                refreshLimits()
                await pause(300)
            }
        }
    }

    /// Asks the running chat. Without one, a short-lived Claude answers; no message is sent, so it costs nothing.
    func refreshLimits() {
        if process?.isRunning == true { return (try? write(Limits.request)) ?? () }
        guard let path = try? claude() else { return }
        Task {
            guard let limits = await Self.askLimits(path) else { return }
            hub.limits = limits
        }
    }

    private nonisolated static func askLimits(_ path: String) async -> Limits? {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .utility).async { continuation.resume(returning: readLimits(path)) }
        }
    }

    private nonisolated static func readLimits(_ path: String) -> Limits? {
        let process = Process(), stdin = Pipe(), stdout = Pipe()
        process.executableURL = URL(fileURLWithPath: path)
        process.arguments = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--tools", "",
                             "--strict-mcp-config", "--setting-sources", "", "--no-session-persistence"]
        process.currentDirectoryURL = Paths.home
        process.environment = ProcessInfo.processInfo.environment.filter { $0.key != "CLAUDECODE" }
        process.standardInput = stdin
        process.standardOutput = stdout
        process.standardError = FileHandle.nullDevice
        guard (try? process.run()) != nil else { return nil }
        defer { process.terminate() }
        DispatchQueue.global().asyncAfter(deadline: .now() + 30) { if process.isRunning { process.terminate() } }
        try? stdin.fileHandleForWriting.write(contentsOf: JSON.line(Limits.request))
        var buffer = LineBuffer()
        while case let chunk = stdout.fileHandleForReading.availableData, !chunk.isEmpty {
            for line in buffer.append(chunk) {
                if let limits = JSON.parse(line).flatMap(Limits.init) { return limits }
            }
        }
        return nil
    }

    private func write(_ message: [String: Any]) throws {
        try input?.write(contentsOf: JSON.line(message))
    }

    private func claude() throws -> String {
        let candidates = [store.policy.claudePath, NSHomeDirectory() + "/.local/bin/claude",
                          "/opt/homebrew/bin/claude", "/usr/local/bin/claude"].compactMap { $0 }
        guard let path = candidates.first(where: FileManager.default.isExecutableFile) else {
            throw ToolError("Claude Code bulunamadı. Kur ya da policy.json içinde claudePath yaz.")
        }
        return path
    }

    nonisolated static func arguments(executable: String, token: String, home: String, model: String, notes: String) -> [String] {
        let server: [String: Any] = ["command": executable, "args": ["mcp"],
                                     "env": ["USECOMPUTER_AGENT": token, "USECOMPUTER_HOME": home]]
        let config = String(decoding: JSON.line(["mcpServers": ["usecomputer": server]]), as: UTF8.self)
        return ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
                "--model", model, "--system-prompt", Instructions.builtin(notes: notes),
                "--tools", "", "--strict-mcp-config", "--mcp-config", config,
                "--allowedTools", "mcp__usecomputer", "--permission-mode", "dontAsk",
                "--setting-sources", "", "--disable-slash-commands", "--no-session-persistence"]
    }

    private func launch() throws {
        store.reload()
        let process = Process(), stdin = Pipe(), stdout = Pipe(), stderr = Pipe()
        process.executableURL = URL(fileURLWithPath: try claude())
        process.arguments = Self.arguments(executable: Bundle.main.executablePath ?? CommandLine.arguments[0], token: token,
                                           home: Paths.home.path, model: store.policy.agentModel,
                                           notes: notes)
        process.currentDirectoryURL = Paths.home
        process.environment = ProcessInfo.processInfo.environment.filter { $0.key != "CLAUDECODE" }
        process.standardInput = stdin
        process.standardOutput = stdout
        process.standardError = stderr
        read(stdout, process)
        let errors = Tail()
        stderr.fileHandleForReading.readabilityHandler = { errors.add($0.availableData) }
        process.terminationHandler = { ended in
            Task { @MainActor in self.ended(ended, errors.text) }
        }
        try process.run()
        self.process = process
        input = stdin.fileHandleForWriting
    }

    private final class Tail: @unchecked Sendable {
        private let lock = NSLock()
        private var data = Data()
        func add(_ chunk: Data) { lock.withLock { data = (data + chunk).suffix(600) } }
        var text: String { lock.withLock { String(decoding: data, as: UTF8.self) } }
    }

    private func read(_ pipe: Pipe, _ process: Process) {
        let fd = pipe.fileHandleForReading.fileDescriptor
        Thread.detachNewThread { [self] in
            var buffer = LineBuffer()
            withExtendedLifetime(pipe) {
                UnixSocket.readChunks(fd) { chunk in
                    for line in buffer.append(chunk) {
                        DispatchQueue.main.async { MainActor.assumeIsolated { self.received(line, from: process) } }
                    }
                }
            }
        }
    }

    private func ended(_ ended: Process, _ errors: String) {
        guard process === ended else { return }
        if hub.agentRunning { hub.post(.note, "Claude kapandı (\(ended.terminationStatus)). \(errors)") }
        reset()
    }

    private func received(_ line: Data, from source: Process) {
        guard process === source, let message = JSON.parse(line) else { return }
        switch message["type"] as? String {
        case "assistant":
            measure(message)
            showText(message)
        case "result": finished(message)
        case "rate_limit_event", "control_response": hub.limits = Limits(message) ?? hub.limits
        default: break
        }
    }

    private func measure(_ message: [String: Any]) {
        guard let used = ContextUse.used(in: message) else { return }
        model = (message["message"] as? [String: Any])?["model"] as? String
        hub.context = ContextUse(used: used, window: window)
    }

    private func showText(_ message: [String: Any]) {
        guard !hub.stopped else { return }
        let content = (message["message"] as? [String: Any])?["content"] as? [[String: Any]] ?? []
        content.compactMap { $0["text"] as? String }.forEach { hub.post(.agent, $0) }
    }

    private func finished(_ message: [String: Any]) {
        hub.agentRunning = false
        hub.setStatus(nil)
        hub.restoreBox()
        window = ContextUse.window(in: message, model: model) ?? window
        hub.context?.window = window
        refreshNotes()
        guard message["is_error"] as? Bool == true, !hub.stopped else { return }
        let text = message["result"] as? String ?? message["subtype"] as? String ?? "Bilinmeyen hata"
        if hub.items.last?.text != text { hub.post(.note, text) }
    }
}
