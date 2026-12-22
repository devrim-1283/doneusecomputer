import Foundation

enum Rule: String, Codable { case allow, ask, deny }

/// What the agent may touch. The app enforces it; the model cannot change or skip it.
struct Policy: Codable, Equatable {
    var apps: [String: Rule] = [:]
    var defaultApp: Rule = .ask
    var shell: Rule = .ask
    /// macOS "X wants to access Y" dialogs. Password windows are separate and always closed to the agent.
    var permissionDialogs: Rule = .ask
    /// Skills run in a normal Claude Code session. Off means the chat box only uses apps.
    var skills = true
    /// Every chat in the box starts as a normal Claude Code session, with the user's MCP servers, skills and files.
    var fullAccess = false
    var startsFull: Bool { fullAccess && skills && shell != .deny }
    var auditTypedText = false
    var auditRetentionDays = 90
    var maxScreenshotEdge = 1440
    var agentModel = "opus"
    var claudePath: String?
    /// Installs Claude Code at the start if it is missing.
    var installClaude = true
    /// Where the agent keeps its own notes, and a vault it may read. See Notes.
    var notesFolder: String?
    var notesVault: String?

    /// Never controllable, whatever the policy files say. Password stores, password windows, and apps in which
    /// a click could approve the agent's own requests.
    static let sealed: Set<String> = [
        "com.donedynamics.usecomputer", "com.anthropic.claudefordesktop",
        "com.apple.SecurityAgent",
        "com.apple.loginwindow", "com.apple.LocalAuthentication.UIAgent",
        "com.apple.keychainaccess", "com.apple.Passwords",
        "com.1password.1password", "com.agilebits.onepassword7", "com.bitwarden.desktop",
        "com.dashlane.dashlanephonefinal", "org.keepassxc.keepassxc", "com.lastpass.LastPass",
    ]
    /// Sealed apps the agent may open, see, read and quit. Clicks and typing stay closed, because they could approve
    /// the agent's own requests.
    static let viewOnly: Set<String> = ["com.anthropic.claudefordesktop"]
    static let consent: Set<String> = ["com.apple.UserNotificationCenter", "com.apple.coreservices.uiagent"]
    /// Parts of the desktop itself. They hold no user content of their own.
    static let desktop: Set<String> = ["com.apple.dock", "com.apple.Spotlight", "com.apple.controlcenter",
                                       "com.apple.systemuiserver", "com.apple.WindowManager"]
    static let terminals: Set<String> = ["com.apple.Terminal", "com.googlecode.iterm2", "com.mitchellh.ghostty",
                                         "dev.warp.Warp-Stable", "net.kovidgoyal.kitty", "org.alacritty"]

    func rule(for bundleID: String) -> Rule {
        if Self.sealed.contains(bundleID) { return .deny }
        if Self.consent.contains(bundleID) { return permissionDialogs }
        if let rule = apps[bundleID] { return rule }
        return Self.desktop.contains(bundleID) ? .allow : defaultApp
    }

    func viewRule(for bundleID: String) -> Rule {
        Self.viewOnly.contains(bundleID) ? apps[bundleID] ?? defaultApp : rule(for: bundleID)
    }

    /// Apps left out of screenshots.
    var hidden: Set<String> {
        Self.sealed.filter { viewRule(for: $0) == .deny }.union(apps.filter { $0.value == .deny }.keys).union(permissionDialogs == .deny ? Self.consent : [])
    }

    /// Later layers win key by key; `apps` merges per app.
    static func merge(_ layers: [[String: Any]]) throws -> Policy {
        let encoded = try JSONEncoder().encode(Policy())
        var result = JSON.parse(encoded) ?? [:]
        for layer in layers {
            var apps = result["apps"] as? [String: Any] ?? [:]
            apps.merge(layer["apps"] as? [String: Any] ?? [:]) { $1 }
            result.merge(layer) { $1 }
            result["apps"] = apps
        }
        return try JSONDecoder().decode(Policy.self, from: JSONSerialization.data(withJSONObject: result))
    }
}

@MainActor final class PolicyStore {
    private(set) var policy = Policy()
    private(set) var problem: String?
    private var sessionApps: Set<String> = []
    private var sessionShell = false

    /// Reads the files again on every call, so an edited policy takes effect at once. A broken file must not open
    /// anything up: everything is denied until it is fixed.
    func reload() {
        do {
            policy = try Policy.merge([Self.read(Paths.policy), Self.read(Paths.managedPolicy)])
            problem = nil
        } catch {
            policy = Policy(defaultApp: .deny, shell: .deny)
            problem = "policy.json is not valid: \(error.localizedDescription)"
        }
    }

    private static func read(_ url: URL) throws -> [String: Any] {
        guard FileManager.default.fileExists(atPath: url.path) else { return [:] }
        guard let object = JSON.parse(try Data(contentsOf: url)) else { throw ToolError("\(url.path) is not a JSON object") }
        return object
    }

    func appRule(_ id: String, viewing: Bool = false) -> Rule {
        let rule = viewing ? policy.viewRule(for: id) : policy.rule(for: id)
        return rule == .ask && sessionApps.contains(id) ? .allow : rule
    }
    var shellRule: Rule { policy.shell == .ask && sessionShell ? .allow : policy.shell }

    func allowForSession(app id: String) { sessionApps.insert(id) }
    func allowShellForSession() { sessionShell = true }

    func allowAlways(app id: String) throws {
        guard !Policy.consent.contains(id) else { return try setPermissionDialogs(true) }
        try edit { file in
            var apps = file["apps"] as? [String: Any] ?? [:]
            apps[id] = Rule.allow.rawValue
            file["apps"] = apps
        }
    }

    /// "Work without asking": every app and command is allowed. A managed policy still wins, and sealed apps stay closed.
    var asksNothing: Bool { policy.defaultApp == .allow && policy.shell == .allow }
    func setAsksNothing(_ on: Bool) throws {
        let rule = (on ? Rule.allow : .ask).rawValue
        try edit { $0["defaultApp"] = rule; $0["shell"] = rule }
    }

    func setPermissionDialogs(_ on: Bool) throws {
        try edit { $0["permissionDialogs"] = (on ? Rule.allow : .ask).rawValue }
    }

    func setFullAccess(_ on: Bool) throws { try edit { $0["fullAccess"] = on } }

    func setModel(_ name: String) throws { try edit { $0["agentModel"] = name } }

    private func edit(_ change: (inout [String: Any]) -> Void) throws {
        var file = try Self.read(Paths.policy)
        change(&file)
        let data = try JSONSerialization.data(withJSONObject: file, options: [.prettyPrinted, .sortedKeys])
        try data.write(to: Paths.policy, options: .atomic)
        reload()
    }
}
