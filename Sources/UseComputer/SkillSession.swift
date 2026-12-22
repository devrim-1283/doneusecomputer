import Foundation

/// Skills need more than the screen: files, commands, connectors, hooks. So a skill moves the chat into a normal
/// Claude Code session with the user's own settings. It stays there until a new chat starts.
extension Agent {
    enum Profile { case screen, full }

    /// Permission requests come to us (`stdio`) and the policy or the user answers them.
    nonisolated static func fullArguments(server: String, model: String, earlier: String) -> [String] {
        ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-hook-events",
         "--model", model, "--append-system-prompt", Instructions.skill(earlier: earlier),
         "--mcp-config", server, "--allowedTools", "mcp__usecomputer",
         "--permission-mode", "manual", "--permission-prompt-tool", "stdio"]
    }

    func start(_ command: SlashCommand, _ line: String) {
        store.reload()
        if let problem = Self.obstacle(command, store.policy, chatting: isChatting) { return hub.post(.note, problem) }
        hub.post(.command, line)
        audit.write(["client": "chat box", "tool": "/\(command.name)", "ok": true])
        if command.kind == .skill, profile == .screen || !isChatting {
            earlier = hub.transcript
            reset()
            profile = .full
        }
        hub.setStatus(command.kind == .skill ? "\(command.name) çalışıyor" : "Sohbeti özetliyor")
        send(line)
    }

    nonisolated static func obstacle(_ command: SlashCommand, _ policy: Policy, chatting: Bool) -> String? {
        switch command.kind {
        case .newChat: nil
        case .compact: chatting ? nil : "Özetlenecek bir sohbet yok."
        // A skill can run commands, so a policy that forbids commands forbids skills too.
        case .skill: policy.skills && policy.shell != .deny ? nil : "Skill'ler kurallarla kapatılmış."
        }
    }

    // MARK: Permission requests

    nonisolated static func rule(for request: [String: Any], _ policy: Policy, allowed: Set<String>) -> Rule {
        if policy.shell == .deny || !policy.skills { return .deny }
        // A hook or a safety check that asks wants a person, whatever the policy says.
        if ["hook", "safetyCheck"].contains(request["decision_reason_type"] as? String) { return .ask }
        if request["requires_user_interaction"] as? Bool == true { return .ask }
        return policy.shell == .allow || allowed.contains(request["tool_name"] as? String ?? "") ? .allow : .ask
    }

    func answerRequest(_ message: [String: Any]) {
        guard let id = message["request_id"] as? String, let request = message["request"] as? [String: Any],
              request["subtype"] as? String == "can_use_tool" else { return }
        let source = process
        Task {
            let answer = await decide(request)
            guard source === process else { return }
            try? write(["type": "control_response",
                        "response": ["subtype": "success", "request_id": id, "response": answer]])
        }
    }

    private func decide(_ request: [String: Any]) async -> [String: Any] {
        let tool = request["tool_name"] as? String ?? "?", input = request["input"] as? [String: Any] ?? [:]
        if tool == "AskUserQuestion" { return await askQuestions(input) }
        store.reload()
        var granted = false
        switch Self.rule(for: request, store.policy, allowed: allowedTools) {
        case .allow: granted = true
        case .deny: break
        case .ask: granted = await approve(tool, input)
        }
        audit.write(["client": "skill", "tool": tool, "ok": granted])
        return granted ? ["behavior": "allow", "updatedInput": input] : Self.refusal
    }

    nonisolated private static var refusal: [String: Any] {
        ["behavior": "deny", "message": "The user or the policy did not allow this. Do not look for a way around it."]
    }

    private func approve(_ tool: String, _ input: [String: Any]) async -> Bool {
        let detail = input["command"] as? String ?? input["file_path"] as? String
            ?? (input.isEmpty ? "" : String(decoding: JSON.line(input), as: UTF8.self))
        let answer = await hub.prompt(.approval, "\(Self.label(tool)) kullanılsın mı?", detail: Shell.clip(detail, limit: 2000),
                                      options: [Hub.Choice.once, Hub.Choice.session, Hub.Choice.deny], timeout: 1800)
        if answer == Hub.Choice.session { allowedTools.insert(tool) }
        return answer == Hub.Choice.once || answer == Hub.Choice.session
    }

    private func askQuestions(_ input: [String: Any]) async -> [String: Any] {
        var answers: [String: String] = [:]
        for item in input["questions"] as? [[String: Any]] ?? [] {
            guard let question = item["question"] as? String else { continue }
            let options = (item["options"] as? [[String: Any]] ?? []).compactMap { $0["label"] as? String }
            hub.post(.agent, question)
            guard let answer = await hub.prompt(.question, question, options: options, timeout: 1800) else { return Self.refusal }
            answers[question] = answer
        }
        return ["behavior": "allow", "updatedInput": input.merging(["answers": answers]) { $1 }]
    }

    // MARK: What the session is doing

    /// Shows skills and the current tool. Our own tools report their status themselves.
    func showTools(_ content: [[String: Any]]) {
        for call in content where call["type"] as? String == "tool_use" {
            guard let name = call["name"] as? String, !name.hasPrefix("mcp__usecomputer") else { continue }
            if name == "Skill", let skill = (call["input"] as? [String: Any])?["skill"] as? String {
                hub.post(.activity, "Skill: \(skill)")
            }
            hub.setStatus(Self.status(name))
        }
    }

    func showSystem(_ message: [String: Any]) {
        let task = message["task_id"] as? String
        switch message["subtype"] as? String {
        case "task_started": task.map { _ = hub.background.insert($0) }
        case "task_notification": task.map { _ = hub.background.remove($0) }
        case "compact_boundary": hub.post(.note, "Sohbet özetlendi.")
        default: if hub.hooks.add(message) { hub.showHooks() }
        }
    }

    nonisolated static func label(_ tool: String) -> String {
        guard tool.hasPrefix("mcp__") else { return tool }
        return tool.dropFirst(5).replacingOccurrences(of: "__", with: ", ")
    }

    private nonisolated static let statuses = [
        "Bash": "Komut çalıştırıyor", "Read": "Dosya okuyor", "Grep": "Dosyalarda arıyor", "Glob": "Dosyalarda arıyor",
        "Write": "Dosya yazıyor", "Edit": "Dosya yazıyor", "Agent": "Alt ajan çalıştırıyor", "WebSearch": "Web'de arıyor",
        "WebFetch": "Sayfa okuyor", "Skill": "Skill açıyor",
    ]
    nonisolated static func status(_ tool: String) -> String { statuses[tool] ?? "\(label(tool)) kullanıyor" }
}
