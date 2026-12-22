import Foundation

let appVersion = "0.2.0"

struct ToolError: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

enum Paths {
    /// USECOMPUTER_HOME moves all state elsewhere, for tests.
    static let home: URL = {
        if let custom = ProcessInfo.processInfo.environment["USECOMPUTER_HOME"] { return URL(fileURLWithPath: custom) }
        return FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("UseComputer")
    }()
    static var socket: String { home.appendingPathComponent("mcp.sock").path }
    static var policy: URL { home.appendingPathComponent("policy.json") }
    static var audit: URL { home.appendingPathComponent("audit") }
    /// Installed by an administrator (MDM). Its values win over the user's file.
    static let managedPolicy = URL(fileURLWithPath: "/Library/Application Support/UseComputer/policy.json")

    static func prepare() throws {
        try FileManager.default.createDirectory(at: audit, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: home.path)
    }
}

enum JSON {
    static func parse(_ data: Data) -> [String: Any]? {
        (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    }
    static func line(_ object: [String: Any]) -> Data {
        let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes])
        return (data ?? Data("{}".utf8)) + Data("\n".utf8)
    }
}

/// Splits a byte stream into lines.
struct LineBuffer {
    private var data = Data()
    mutating func append(_ chunk: Data) -> [Data] {
        data.append(chunk)
        var lines: [Data] = []
        while let end = data.firstIndex(of: 10) {
            lines.append(Data(data[data.startIndex..<end]))
            data = Data(data[data.index(after: end)...])
        }
        return lines.filter { !$0.isEmpty }
    }
}

func pause(_ seconds: Double) async {
    try? await Task.sleep(nanoseconds: UInt64(max(0, seconds) * 1_000_000_000))
}
