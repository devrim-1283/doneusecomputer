import AppKit
import SwiftUI

struct ChatItem: Identifiable, Equatable {
    enum Role { case user, agent, note }
    let id = UUID()
    let role: Role
    let text: String
}

/// Something the agent waits for: an answer, an approval, or simply the next message.
struct Prompt: Identifiable {
    enum Kind { case question, approval, message }
    let id = UUID()
    let kind: Kind
    let title: String
    var detail = ""
    var options: [String] = []
    fileprivate let answer: (String?) -> Void
}

/// Shared state between the chat box, the MCP sessions and the built-in agent.
@MainActor final class Hub: ObservableObject {
    enum Choice {
        static let once = "Bir kez", session = "Bu oturumda", always = "Her zaman", deny = "Reddet"
    }
    /// An outside session (Claude Code, for example) counts as active this long after its last call.
    static let externalWindow: TimeInterval = 150

    @Published private(set) var items: [ChatItem] = []
    @Published private(set) var prompts: [Prompt] = []
    @Published private(set) var status: String?
    @Published private(set) var stopped = false
    @Published var agentRunning = false
    enum Box: String, CaseIterable { case open, small, hidden }
    @Published private(set) var box = Box.open
    /// How the user had the chat box before Claude moved it out of the way.
    private var userBox: Box?
    @Published var context: ContextUse?
    @Published var limits: Limits?

    private(set) var inbox: [String] = []
    private var lastExternalCall: Date?
    private var externalDone = false
    private var runningCalls: [UUID: Task<Void, Never>] = [:]

    var sendToAgent: (String) -> Void = { _ in }
    var stopAgent: () -> Void = {}
    var startNewChat: () -> Void = {}
    var refreshLimits: () -> Void = {}

    var needsUser: Bool { prompts.contains { $0.kind != .message } }
    var isWorking: Bool { !stopped && (agentRunning || externalActive) }
    var externalActive: Bool {
        guard let last = lastExternalCall, !externalDone else { return false }
        return !prompts.isEmpty || Date().timeIntervalSince(last) < Self.externalWindow
    }

    // MARK: Chat box

    var collapsed: Bool {
        get { box != .open }
        set { setBox(newValue ? .small : .open) }
    }
    func setBox(_ new: Box) { userBox = nil; box = new }

    /// Claude may move the box away while it works. It comes back when the work ends or Claude needs the user.
    func agentSetBox(_ new: Box) {
        userBox = userBox ?? box
        box = new
    }
    func restoreBox() {
        guard let before = userBox else { return }
        setBox(before)
    }

    // MARK: Messages

    func post(_ role: ChatItem.Role, _ text: String) {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        items.append(ChatItem(role: role, text: text))
        if items.count > 300 { items.removeFirst(items.count - 300) }
    }

    func userSent(_ raw: String) {
        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        post(.user, text)
        stopped = false
        if let waiting = prompts.first(where: { $0.kind != .approval }) { return resolve(waiting.id, text) }
        if agentRunning || !externalActive { return sendToAgent(text) }
        inbox.append(text)
        Task { await handOverIfUnread(text) }
    }

    /// An outside session may have ended without reading the message. Then the built-in agent takes it.
    private func handOverIfUnread(_ text: String) async {
        while inbox.contains(text) {
            await pause(3)
            guard !externalActive, let index = inbox.firstIndex(of: text) else { continue }
            inbox.remove(at: index)
            sendToAgent(text)
        }
    }

    func takeInbox() -> [String] {
        defer { inbox = [] }
        return inbox
    }

    // MARK: Waiting for the user

    func prompt(_ kind: Prompt.Kind, _ title: String, detail: String = "", options: [String] = [],
                timeout: Double) async -> String? {
        let box = PromptBox()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                guard !Task.isCancelled else { return continuation.resume(returning: nil) }
                let prompt = Prompt(kind: kind, title: title, detail: detail, options: options) {
                    continuation.resume(returning: $0)
                }
                box.id = prompt.id
                prompts.append(prompt)
                if kind == .message { restoreBox() } else { collapsed = false }
                Task { await pause(timeout); self.resolve(prompt.id, nil) }
            }
        } onCancel: {
            Task { @MainActor in if let id = box.id { self.resolve(id, nil) } }
        }
    }

    private final class PromptBox: @unchecked Sendable { @MainActor var id: UUID? }

    func resolve(_ id: UUID, _ answer: String?) {
        guard let index = prompts.firstIndex(where: { $0.id == id }) else { return }
        prompts.remove(at: index).answer(answer)
    }

    /// A button in the chat box was pressed.
    func choose(_ prompt: Prompt, _ option: String) {
        if prompt.kind == .question { post(.user, option) }
        resolve(prompt.id, option)
    }

    // MARK: Activity

    func track(_ id: UUID, _ task: Task<Void, Never>) { runningCalls[id] = task }
    func untrack(_ id: UUID) { runningCalls[id] = nil }

    func touchExternal() {
        lastExternalCall = Date()
        externalDone = false
    }
    func finishExternal() {
        externalDone = true
        status = nil
        restoreBox()
    }
    func setStatus(_ text: String?) { status = text }

    func stop() {
        guard !stopped, isWorking || !runningCalls.isEmpty else { return }
        stopped = true
        status = nil
        restoreBox()
        inbox = []
        runningCalls.values.forEach { $0.cancel() }
        prompts.forEach { resolve($0.id, nil) }
        stopAgent()
        post(.note, "Durduruldu. Devam etmek için yaz.")
    }

    /// A stop holds for the session it hit. An outside session that starts fresh much later is a new request.
    func clearStaleStop() {
        guard stopped, !agentRunning, let last = lastExternalCall,
              Date().timeIntervalSince(last) > Self.externalWindow else { return }
        stopped = false
    }

    func resetChat() {
        items = []
        inbox = []
    }
}
