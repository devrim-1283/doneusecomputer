import Foundation

/// A "/name" the user can write in the chat box: a few of our own, and every skill Claude Code knows.
struct SlashCommand: Identifiable, Equatable {
    enum Kind { case newChat, compact, skill }
    let name: String
    let about: String
    var hint = ""
    let kind: Kind
    var id: String { name }

    static let local = [
        SlashCommand(name: "new", about: "Yeni sohbet başlatır", kind: .newChat),
        SlashCommand(name: "clear", about: "Sohbeti ve hafızasını temizler", kind: .newChat),
        SlashCommand(name: "compact", about: "Uzayan sohbeti özetleyip yer açar", kind: .compact),
    ]

    static let request: [String: Any] = ["type": "control_request", "request_id": "commands", "request": ["subtype": "initialize"]]

    /// Reads Claude Code's answer to `request`. Its built-in commands are for a terminal and are left out.
    static func list(in message: [String: Any]) -> [SlashCommand]? {
        let answer = (message["response"] as? [String: Any])?["response"] as? [String: Any]
        guard let raw = answer?["commands"] as? [[String: Any]] else { return nil }
        let own = Set(local.map(\.name))
        let skills = raw.compactMap(skill).filter { !own.contains($0.name) }
        // The user's own skills first, then those of plugins ("plugin:skill").
        return local + skills.filter { !$0.name.contains(":") }.sorted { $0.name < $1.name }
            + skills.filter { $0.name.contains(":") }.sorted { $0.name < $1.name }
    }

    private static func skill(_ raw: [String: Any]) -> SlashCommand? {
        guard let name = raw["name"] as? String, raw["builtin"] as? Bool != true else { return nil }
        var about = raw["description"] as? String ?? ""
        if let ending = raw["descriptionEnding"] as? String, about.hasSuffix(ending) { about.removeLast(ending.count) }
        return SlashCommand(name: name, about: about, hint: raw["argumentHint"] as? String ?? "", kind: .skill)
    }

    // MARK: Reading what the user wrote

    enum Reading: Equatable {
        case text
        case unknown(String)
        case command(SlashCommand, arguments: String)
    }

    /// "/Users/me/file" is a path and stays ordinary text.
    static func read(_ text: String, in commands: [SlashCommand]) -> Reading {
        guard let token = token(in: text) else { return .text }
        let wanted = key(token)
        guard let command = commands.first(where: { key($0.name) == wanted }) else { return .unknown(token) }
        let arguments = text.dropFirst(token.count + 1).trimmingCharacters(in: .whitespacesAndNewlines)
        return .command(command, arguments: arguments)
    }

    /// The name after the slash, without the slash.
    static func token(in text: String) -> String? {
        guard text.hasPrefix("/") else { return nil }
        let token = String(text.dropFirst().prefix { !$0.isWhitespace })
        let fits = token.allSatisfy { $0.isLetter || $0.isNumber || "-_:.".contains($0) }
        return fits && !token.isEmpty ? token : nil
    }

    /// What to offer while the user writes. A skill's bare name ("günaydın") is offered too, but never run by itself.
    static func suggestions(for text: String, in commands: [SlashCommand]) -> [SlashCommand] {
        if text == "/" { return commands }
        guard let token = token(in: text) else {
            let bare = key(text.trimmingCharacters(in: .whitespacesAndNewlines))
            return bare.count < 3 ? [] : commands.filter { $0.kind == .skill && key($0.name) == bare }
        }
        guard !text.contains(where: \.isWhitespace) else { return [] }
        let wanted = key(token)
        let starts = commands.filter { command in
            key(command.name).hasPrefix(wanted) || command.name.split(separator: ":").contains { key(String($0)).hasPrefix(wanted) }
        }
        return starts + commands.filter { key($0.name).contains(wanted) && !starts.contains($0) }
    }

    private static func key(_ name: String) -> String {
        name.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: Locale(identifier: "en_US"))
            .replacingOccurrences(of: "ı", with: "i")
    }
}

/// The hooks of one turn, shown as a single line that counts up.
struct HookCount: Equatable {
    private(set) var events: [(name: String, count: Int)] = []
    private(set) var failures = 0

    static func == (a: HookCount, b: HookCount) -> Bool { a.text == b.text }

    /// Returns false for messages that are not about hooks.
    mutating func add(_ message: [String: Any]) -> Bool {
        switch message["subtype"] as? String {
        case "hook_started":
            let name = message["hook_event"] as? String ?? "?"
            if let index = events.firstIndex(where: { $0.name == name }) { events[index].count += 1 } else { events.append((name, 1)) }
            return true
        case "hook_response":
            if message["outcome"] as? String == "error" { failures += 1 }
            return true
        default: return false
        }
    }

    var text: String {
        let list = events.map { "\($0.name) \($0.count)" }.joined(separator: ", ")
        return "Hook: \(list)" + (failures > 0 ? ", \(failures) hata" : "")
    }
}
