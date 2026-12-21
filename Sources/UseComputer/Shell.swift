import Foundation

enum Shell {
    static let outputLimit = 30_000

    /// Output goes to a file, so a background child that keeps the stream open cannot hang the call.
    static func run(_ command: String, cwd: String?, timeout: Double) async throws -> String {
        let log = FileManager.default.temporaryDirectory.appendingPathComponent("usecomputer-\(UUID().uuidString).log")
        FileManager.default.createFile(atPath: log.path, contents: nil, attributes: [.posixPermissions: 0o600])
        defer { try? FileManager.default.removeItem(at: log) }
        let handle = try FileHandle(forWritingTo: log)
        defer { try? handle.close() }

        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/zsh")
        process.arguments = ["-lc", command]
        process.currentDirectoryURL = URL(fileURLWithPath: NSString(string: cwd ?? "~").expandingTildeInPath)
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = handle
        process.standardError = handle
        try process.run()

        let deadline = Date().addingTimeInterval(timeout)
        while process.isRunning && Date() < deadline && !Task.isCancelled { await pause(0.05) }
        let finished = !process.isRunning
        if !finished { await kill(process) }
        let output = clip(String(decoding: (try? Data(contentsOf: log)) ?? Data(), as: UTF8.self))
        let ending = finished ? "exit \(process.terminationStatus)" : "stopped after \(Int(timeout)) s or by the user"
        return "\(ending)\n\(output)"
    }

    private static func kill(_ process: Process) async {
        let pid = process.processIdentifier
        let group = getpgid(pid)
        let target = group == pid && group != getpgrp() ? -pid : pid
        Darwin.kill(target, SIGTERM)
        await pause(0.5)
        if process.isRunning { Darwin.kill(target, SIGKILL) }
    }

    /// Keeps the start and the end; errors are usually at the end.
    static func clip(_ text: String, limit: Int = outputLimit) -> String {
        guard text.count > limit else { return text }
        let half = limit / 2
        return "\(text.prefix(half))\n[... \(text.count - 2 * half) characters left out ...]\n\(text.suffix(half))"
    }
}
