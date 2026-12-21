import Foundation

/// One JSON line per tool call, one file per day.
@MainActor final class Audit {
    private let folder: URL
    init(folder: URL = Paths.audit) { self.folder = folder }

    /// Message bodies and typed text stay out unless the policy asks for them. Commands stay in: they are what an
    /// audit is for.
    nonisolated static func redact(_ args: [String: Any], keepText: Bool) -> [String: Any] {
        guard !keepText else { return args }
        var result = args
        for key in ["text", "question"] {
            if let text = args[key] as? String { result[key] = "<\(text.count) characters>" }
        }
        return result
    }

    func write(_ entry: [String: Any]) {
        var entry = entry
        entry["time"] = ISO8601DateFormatter().string(from: Date())
        let file = folder.appendingPathComponent("\(Self.day(Date())).jsonl")
        if !FileManager.default.fileExists(atPath: file.path) {
            FileManager.default.createFile(atPath: file.path, contents: nil, attributes: [.posixPermissions: 0o600])
        }
        guard let handle = try? FileHandle(forWritingTo: file) else {
            return NSLog("UseComputer: audit log is not writable at %@", file.path)
        }
        defer { try? handle.close() }
        _ = try? handle.seekToEnd()
        try? handle.write(contentsOf: JSON.line(entry))
    }

    func purge(olderThan days: Int) {
        let limit = Self.day(Date().addingTimeInterval(-Double(days) * 86400))
        let files = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
        for file in files where file.pathExtension == "jsonl" && file.deletingPathExtension().lastPathComponent < limit {
            try? FileManager.default.removeItem(at: file)
        }
    }

    nonisolated static func day(_ date: Date) -> String {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US_POSIX")
        format.dateFormat = "yyyy-MM-dd"
        return format.string(from: date)
    }
}
