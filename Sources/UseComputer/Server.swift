import Foundation

/// Speaks MCP (JSON-RPC, one message per line) with every connected bridge.
@MainActor final class Server {
    static let versions = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"]
    private let tools: Tools
    private let agentToken: String
    init(tools: Tools, agentToken: String) {
        self.tools = tools
        self.agentToken = agentToken
    }

    func start() throws {
        let fd = try UnixSocket.listen(Paths.socket)
        Thread.detachNewThread { [self] in
            while true {
                let client = accept(fd, nil, nil)
                if client < 0 { if errno == EINTR { continue } else { return } }
                guard UnixSocket.isSameUser(client) else { close(client); continue }
                serve(client)
            }
        }
    }

    private nonisolated func serve(_ fd: Int32) {
        let connection = Connection(fd: fd)
        Thread.detachNewThread { [self] in
            var buffer = LineBuffer()
            UnixSocket.readChunks(fd) { chunk in
                for line in buffer.append(chunk) {
                    DispatchQueue.main.async { MainActor.assumeIsolated { self.receive(line, connection) } }
                }
            }
            DispatchQueue.main.async { MainActor.assumeIsolated { self.ended(connection) } }
        }
    }

    /// A closed outside session reads no more messages, so the built-in agent takes over at once.
    private func ended(_ connection: Connection) {
        connection.end()
        tools.forget(ObjectIdentifier(connection))
        if !connection.builtin && connection.client != "unknown" { tools.hub.finishExternal() }
    }

    func receive(_ line: Data, _ connection: Connection) {
        guard let message = JSON.parse(line) else {
            return connection.send(["id": NSNull(), "error": ["code": -32700, "message": "Parse error"]])
        }
        if let token = message["hello"] as? String { connection.builtin = token == agentToken; return }
        guard let method = message["method"] as? String else { return }
        let params = message["params"] as? [String: Any] ?? [:]
        guard let id = message["id"] else { return notified(method, params, connection) }
        switch method {
        case "initialize": connection.send(["id": id, "result": initialize(params, connection)])
        case "ping": connection.send(["id": id, "result": [String: Any]()])
        case "tools/list": connection.send(["id": id, "result": ["tools": tools.all.map(\.json)]])
        case "tools/call": call(id, params, connection)
        default: connection.send(["id": id, "error": ["code": -32601, "message": "Unknown method: \(method)"]])
        }
    }

    private func initialize(_ params: [String: Any], _ connection: Connection) -> [String: Any] {
        let info = params["clientInfo"] as? [String: Any]
        connection.client = connection.builtin ? "built-in agent" : info?["name"] as? String ?? "unknown"
        let asked = params["protocolVersion"] as? String ?? ""
        return ["protocolVersion": Self.versions.contains(asked) ? asked : Self.versions[1],
                "capabilities": ["tools": [String: Any]()],
                "serverInfo": ["name": "usecomputer", "version": appVersion],
                "instructions": Instructions.external]
    }

    private func notified(_ method: String, _ params: [String: Any], _ connection: Connection) {
        guard method == "notifications/cancelled", let id = params["requestId"] else { return }
        connection.calls["\(id)"]?.cancel()
    }

    private func call(_ id: Any, _ params: [String: Any], _ connection: Connection) {
        let key = "\(id)", callID = UUID()
        let task = Task {
            let result = await tools.call(params["name"] as? String ?? "", params["arguments"] as? [String: Any] ?? [:],
                                          client: connection.client, builtin: connection.builtin,
                                          session: ObjectIdentifier(connection))
            connection.calls[key] = nil
            tools.hub.untrack(callID)
            connection.send(["id": id, "result": ["content": result.content.map(\.json), "isError": result.isError]])
        }
        connection.calls[key] = task
        tools.hub.track(callID, task)
    }
}

@MainActor final class Connection {
    private let fd: Int32
    private let writer = DispatchQueue(label: "usecomputer.writer")
    private var open = true
    var client = "unknown"
    var builtin = false
    var calls: [String: Task<Void, Never>] = [:]

    nonisolated init(fd: Int32) { self.fd = fd }

    func send(_ body: [String: Any]) {
        guard open else { return }
        let line = JSON.line(body.merging(["jsonrpc": "2.0"]) { $1 })
        writer.async { [fd] in _ = UnixSocket.writeAll(fd, line) }
    }

    func end() {
        open = false
        calls.values.forEach { $0.cancel() }
        writer.async { [fd] in close(fd) }
    }
}
