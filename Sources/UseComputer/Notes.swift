import Foundation

/// Markdown notes the agent keeps between tasks. It writes only into its own folder. If a vault is set (an Obsidian
/// vault, for example), it can read every note there as well.
struct Notes {
    static let maxLength = 8000
    static let index = "MEMORY.md"
    let folder: URL
    let vault: URL?

    init(policy: Policy) {
        self.init(folder: policy.notesFolder.map(Self.expand) ?? Paths.home.appendingPathComponent("notes"),
                  vault: policy.notesVault.map(Self.expand))
    }
    init(folder: URL, vault: URL?) {
        self.folder = folder.resolvingSymlinksInPath()
        self.vault = vault?.resolvingSymlinksInPath()
    }
    private static func expand(_ path: String) -> URL { URL(fileURLWithPath: NSString(string: path).expandingTildeInPath) }

    private var root: URL { vault ?? folder }

    // MARK: Reading

    /// The list of its own notes, given to the built-in agent at the start.
    func overview() -> String {
        let text = (try? String(contentsOf: folder.appendingPathComponent(Self.index), encoding: .utf8)) ?? ""
        return String(text.split(separator: "\n").filter { $0.hasPrefix("- ") }.joined(separator: "\n").prefix(6000))
    }

    func read(_ path: String) throws -> String {
        let name = path.hasSuffix(".md") ? path : path + ".md"
        let candidates = [folder.appendingPathComponent(name), root.appendingPathComponent(name)]
        guard let file = candidates.map({ $0.resolvingSymlinksInPath() })
            .first(where: { isInside($0) && FileManager.default.fileExists(atPath: $0.path) })
        else { throw ToolError("No note at \(path). Use a path from notes_search.") }
        return Shell.clip(try String(contentsOf: file, encoding: .utf8))
    }

    private func isInside(_ file: URL) -> Bool {
        [root, folder].contains { file.path.hasPrefix($0.path + "/") } && !file.pathComponents.contains { $0.hasPrefix(".") }
    }

    /// Ranks notes by how many words they contain. A word in the file name counts more, and so does our own folder.
    // ponytail: reads every note per search. Fine for a few thousand notes; build an index if it gets slow.
    func search(_ query: String, limit: Int = 8) -> [(path: String, line: String)] {
        let words = Set(Self.fold(query).split { !$0.isLetter && !$0.isNumber }.map(String.init).filter { $0.count > 1 })
        guard !words.isEmpty else { return [] }
        let hits = files().compactMap { file -> (score: Int, path: String, line: String)? in
            guard let text = try? String(contentsOf: file, encoding: .utf8) else { return nil }
            return score(file, text, words).map { ($0, relative(file), Self.summary(text, words)) }
        }
        return hits.sorted { ($0.score, $1.path) > ($1.score, $0.path) }.prefix(limit).map { ($0.path, $0.line) }
    }

    private func score(_ file: URL, _ text: String, _ words: Set<String>) -> Int? {
        let name = Self.fold(file.lastPathComponent), body = Self.fold(text)
        let points = words.reduce(0) { $0 + (name.contains($1) ? 3 : 0) + (body.contains($1) ? 2 : 0) }
        guard points > 0 else { return nil }
        return points + (file.path.hasPrefix(folder.path) ? 2 : 0)
    }

    private func files() -> [URL] {
        let roots = folder.path.hasPrefix(root.path) ? [root] : [root, folder]
        return roots.flatMap { root -> [URL] in
            let walker = FileManager.default.enumerator(at: root, includingPropertiesForKeys: nil, options: [.skipsHiddenFiles])
            return (walker?.allObjects as? [URL] ?? []).filter { $0.pathExtension == "md" }.map { $0.resolvingSymlinksInPath() }
        }
    }

    private func relative(_ file: URL) -> String {
        file.path.hasPrefix(root.path + "/") ? String(file.path.dropFirst(root.path.count + 1)) : file.lastPathComponent
    }

    /// The note's description, else the first line with one of the words.
    private static func summary(_ text: String, _ words: Set<String>) -> String {
        let lines = text.split(separator: "\n").map(String.init)
        let line = lines.prefix(12).first { $0.hasPrefix("description:") }
            ?? lines.first { line in words.contains { fold(line).contains($0) } } ?? ""
        return String(line.prefix(240))
    }

    // MARK: Writing

    /// Refuses to replace a note unless told to, so a new note cannot silently erase an old one.
    func write(name: String, about: String, text: String, replace: Bool) throws -> String {
        let slug = Self.slug(name)
        guard !slug.isEmpty, slug != "memory" else { throw ToolError("The note needs a name with letters.") }
        guard text.count <= Self.maxLength else { throw ToolError("Too long. Keep a note under \(Self.maxLength) characters.") }
        let file = folder.appendingPathComponent(slug + ".md")
        guard replace || !FileManager.default.fileExists(atPath: file.path) else {
            throw ToolError("\(slug) exists. Read it, then write the merged text with replace: true.")
        }
        let line = about.split(whereSeparator: \.isNewline).joined(separator: " ")
        let quoted = line.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"")
        let links = text.contains("[[") ? "" : "\n\nİlgili: \(indexLink)"
        let note = "---\nname: \(slug)\ndescription: \"\(quoted)\"\nmetadata:\n  type: reference\n  source: usecomputer\n---\n\n\(text)\(links)\n"
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try note.write(to: file, atomically: true, encoding: .utf8)
        try updateIndex(slug, line)
        return relative(file)
    }

    private var indexLink: String {
        let path = relative(folder.appendingPathComponent(Self.index)).replacingOccurrences(of: ".md", with: "")
        return "[[\(path)|\(folder.lastPathComponent)]]"
    }

    private func updateIndex(_ slug: String, _ about: String) throws {
        let file = folder.appendingPathComponent(Self.index)
        let exists = FileManager.default.fileExists(atPath: file.path)
        let old = exists ? try String(contentsOf: file, encoding: .utf8) : "# usecomputer\n"
        var lines = old.components(separatedBy: "\n")
        while lines.last?.isEmpty == true { lines.removeLast() }
        let entry = "- [\(slug)](\(slug).md): \(about)"
        if let row = lines.firstIndex(where: { $0.contains("](\(slug).md)") }) { lines[row] = entry } else { lines.append(entry) }
        try (lines.joined(separator: "\n") + "\n").write(to: file, atomically: true, encoding: .utf8)
    }

    static func fold(_ text: String) -> String {
        text.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: Locale(identifier: "en_US"))
            .replacingOccurrences(of: "ı", with: "i")
    }
    static func slug(_ name: String) -> String {
        String(fold(name).split { !($0.isASCII && ($0.isLetter || $0.isNumber)) }.joined(separator: "-").prefix(60))
    }
}

extension Notes {
    /// File access can block for as long as macOS shows its "access your Documents folder" dialog. So it never runs on
    /// the main thread, where it would freeze the chat box and the Stop button.
    static func offMain<T: Sendable>(timeout: Double = 20, _ work: @escaping @Sendable () throws -> T) async throws -> T {
        try await withCheckedThrowingContinuation { continuation in
            let once = Once(continuation)
            DispatchQueue.global().async { once.finish(Result { try work() }) }
            DispatchQueue.global().asyncAfter(deadline: .now() + timeout) {
                once.finish(.failure(ToolError("The notes folder did not answer. macOS is probably asking the user for access to it. Go on without notes and tell the user.")))
            }
        }
    }

    private final class Once<T: Sendable>: @unchecked Sendable {
        private let lock = NSLock()
        private var continuation: CheckedContinuation<T, Error>?
        init(_ continuation: CheckedContinuation<T, Error>) { self.continuation = continuation }
        func finish(_ result: Result<T, Error>) {
            let waiting = lock.withLock { () -> CheckedContinuation<T, Error>? in
                defer { continuation = nil }
                return continuation
            }
            waiting?.resume(with: result)
        }
    }
}
