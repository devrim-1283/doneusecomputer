import Foundation

/// Makes a new Mac ready: installs Claude Code if it is missing, connects this app to it and offers the sign-in.
@MainActor struct Setup {
    let hub: Hub
    let policy: Policy

    /// Anthropic's own installer, for this user only. It checks the checksum of what it downloads.
    private static let install = "set -o pipefail; curl -fsSL https://claude.ai/install.sh | bash"
    private static let signIn = "Giriş yap"

    func run() async {
        // A copy with its own state (tests, a second instance) must not change the user's Claude Code.
        guard ProcessInfo.processInfo.environment["USECOMPUTER_HOME"] == nil else { return }
        guard !Self.isTemporary(Bundle.main.bundlePath) else {
            return hub.post(.note, "UseComputer'ı Uygulamalar klasörüne sürükle ve oradan aç. Buradan açılınca verdiğin izinler kalıcı olmaz.")
        }
        do {
            let claude = try await claudeInstalled()
            try await connect(claude)
            await offerSignIn(claude)
        } catch { hub.post(.note, error.localizedDescription) }
    }

    /// Inside a disk image, or in the random folder macOS uses for a downloaded app that was not moved yet.
    nonisolated static func isTemporary(_ path: String) -> Bool {
        path.hasPrefix("/Volumes/") || path.contains("/AppTranslocation/")
    }

    nonisolated static func findClaude(_ custom: String?) throws -> String {
        let usual = [custom, NSHomeDirectory() + "/.local/bin/claude", "/opt/homebrew/bin/claude", "/usr/local/bin/claude"]
        guard let path = usual.compactMap({ $0 }).first(where: FileManager.default.isExecutableFile) else {
            throw ToolError("Claude Code bulunamadı. Kur ya da policy.json içinde claudePath yaz.")
        }
        return path
    }

    private func claudeInstalled() async throws -> String {
        if let path = try? Self.findClaude(policy.claudePath) { return path }
        guard policy.installClaude else { return try Self.findClaude(policy.claudePath) }
        hub.post(.note, "Claude Code bu bilgisayarda yok, kuruluyor. Birkaç dakika sürebilir.")
        let output = try await Shell.run(Self.install, cwd: nil, timeout: 1800)
        guard let path = try? Self.findClaude(policy.claudePath) else {
            throw ToolError("Claude Code kurulamadı. İnternet bağlantını denetleyip UseComputer'ı yeniden aç.\n\(Shell.clip(output, limit: 600))")
        }
        hub.post(.note, "Claude Code kuruldu.")
        return path
    }

    /// Adds the MCP entry once for each place this app runs from. Someone who removes the entry does not get it back.
    private func connect(_ claude: String) async throws {
        let program = Bundle.main.executablePath ?? CommandLine.arguments[0]
        let mark = Paths.home.appendingPathComponent("connected.txt")
        guard (try? String(contentsOf: mark, encoding: .utf8)) != program else { return }
        _ = try await call(claude, "mcp remove --scope user usecomputer")
        let output = try await call(claude, "mcp add --scope user usecomputer -- \(Self.quoted(program)) mcp")
        guard output.hasPrefix("exit 0\n") else {
            throw ToolError("UseComputer, Claude Code'a bağlanamadı. \(Shell.clip(output, limit: 600))")
        }
        try program.write(to: mark, atomically: true, encoding: .utf8)
        hub.post(.note, "UseComputer, Claude Code'a bağlandı. Açık oturumlar yeniden başlayınca görür.")
    }

    private func offerSignIn(_ claude: String) async {
        guard await isSignedOut(claude) else { return }
        let answer = await hub.prompt(.approval, "Claude hesabına giriş yapılsın mı? Tarayıcı açılır.", options: [Self.signIn, "Sonra"], timeout: 86_400)
        guard answer == Self.signIn else { return }
        _ = try? await call(claude, "auth login", timeout: 900)
        hub.post(.note, await isSignedOut(claude) ? "Giriş tamamlanmadı. Terminalde `claude auth login` yazarak da girebilirsin."
                                                  : "Giriş yapıldı. Ne yapayım?")
    }

    /// False if Claude Code gives no clear answer, so nobody is asked without reason.
    private func isSignedOut(_ claude: String) async -> Bool {
        Self.saysSignedOut((try? await call(claude, "auth status")) ?? "")
    }
    nonisolated static func saysSignedOut(_ output: String) -> Bool {
        guard let start = output.firstIndex(of: "{") else { return false }
        return JSON.parse(Data(output[start...].utf8))?["loggedIn"] as? Bool == false
    }

    private func call(_ claude: String, _ arguments: String, timeout: Double = 60) async throws -> String {
        try await Shell.run("unset CLAUDECODE; \(Self.quoted(claude)) \(arguments)", cwd: nil, timeout: timeout)
    }
    nonisolated static func quoted(_ text: String) -> String { "'" + text.replacingOccurrences(of: "'", with: "'\\''") + "'" }
}
