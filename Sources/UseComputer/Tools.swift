import AppKit

enum ToolContent {
    case text(String)
    case image(Data)
    var json: [String: Any] {
        switch self {
        case .text(let text): ["type": "text", "text": text]
        case .image(let data): ["type": "image", "mimeType": "image/jpeg", "data": data.base64EncodedString()]
        }
    }
}

/// Typed access to the arguments of a call. Models sometimes send numbers as strings.
struct Args {
    let raw: [String: Any]

    func number(_ key: String) throws -> Double {
        guard let value = optionalNumber(key) else { throw ToolError("Missing number: \(key)") }
        return value
    }
    func optionalNumber(_ key: String) -> Double? {
        let value = (raw[key] as? NSNumber)?.doubleValue ?? (raw[key] as? String).flatMap(Double.init)
        return value?.isFinite == true ? value : nil
    }
    func integer(_ key: String, default fallback: Int, in range: ClosedRange<Int>) -> Int {
        guard let value = optionalNumber(key) else { return fallback }
        return Int(min(max(value, Double(range.lowerBound)), Double(range.upperBound)))
    }
    func text(_ key: String) throws -> String {
        guard let value = raw[key] as? String, !value.isEmpty else { throw ToolError("Missing text: \(key)") }
        return value
    }
    func optionalText(_ key: String) -> String? { raw[key] as? String }
    func flag(_ key: String, default fallback: Bool = false) -> Bool { raw[key] as? Bool ?? fallback }
    func list(_ key: String) -> [String] { raw[key] as? [String] ?? [] }
}

struct Tool {
    let name: String
    let about: String
    let properties: [String: Any]
    var required: [String] = []
    var readOnly = false
    /// Tools that touch the screen, mouse or keyboard run one at a time, across all sessions.
    var exclusive = true
    let status: (Args) -> String?
    let run: @MainActor (Args) async throws -> [ToolContent]

    var json: [String: Any] {
        ["name": name, "description": about,
         "inputSchema": ["type": "object", "properties": properties, "required": required, "additionalProperties": false],
         "annotations": ["readOnlyHint": readOnly]]
    }
}

@MainActor final class Gate {
    private var busy = false
    private var queue: [CheckedContinuation<Void, Never>] = []
    func lock() async {
        guard busy else { busy = true; return }
        await withCheckedContinuation { queue.append($0) }
    }
    func unlock() {
        if queue.isEmpty { busy = false } else { queue.removeFirst().resume() }
    }
}

@MainActor final class Tools {
    let hub: Hub
    let store: PolicyStore
    let audit: Audit
    /// Set by the chat box. It steps out of the way while the agent clicks or types.
    var overlay: OverlayControl?
    private let gate = Gate()
    private var display = 0
    /// What each session last saw. A click is refused if another app has taken that spot since then.
    private var seen: [ObjectIdentifier: Apps.Sight] = [:]
    private var viewer: ObjectIdentifier?
    private(set) lazy var all: [Tool] = screenTools + inputTools + appTools + chatTools + noteTools
    private lazy var byName = Dictionary(uniqueKeysWithValues: all.map { ($0.name, $0) })

    init(hub: Hub, store: PolicyStore, audit: Audit) {
        self.hub = hub
        self.store = store
        self.audit = audit
    }

    // MARK: Entry point

    func call(_ name: String, _ raw: [String: Any], client: String, builtin: Bool,
              session: ObjectIdentifier) async -> (content: [ToolContent], isError: Bool) {
        store.reload()
        let started = Date()
        var content: [ToolContent] = []
        var failure: String?
        do {
            guard let tool = byName[name] else { throw ToolError("Unknown tool: \(name)") }
            content = try await perform(tool, Args(raw: raw), builtin: builtin, session: session)
        } catch {
            failure = hub.stopped ? Self.stoppedText : error.localizedDescription
            content = [.text(failure!)]
        }
        audit.write(["client": client, "tool": name, "args": Audit.redact(raw, keepText: store.policy.auditTypedText),
                     "ok": failure == nil, "error": failure ?? "", "ms": Int(Date().timeIntervalSince(started) * 1000)])
        if !builtin { content += hub.takeInbox().map { .text("New message from the user in the chat box: \($0)") } }
        return (content, failure != nil)
    }

    private static let stoppedText = "The user pressed Stop. Do nothing more until they write again."

    private func perform(_ tool: Tool, _ args: Args, builtin: Bool, session: ObjectIdentifier) async throws -> [ToolContent] {
        if !builtin { hub.clearStaleStop() }
        try checkRunning()
        if !builtin { hub.touchExternal() }
        if tool.exclusive { await gate.lock() }
        defer { if tool.exclusive { gate.unlock() } }
        if tool.exclusive { viewer = session }
        try checkRunning()
        if let status = tool.status(args) { hub.setStatus(status) }
        defer { if tool.exclusive { hub.setStatus(nil) } }
        return try await tool.run(args)
    }

    func checkRunning() throws {
        if hub.stopped || Task.isCancelled { throw ToolError(Self.stoppedText) }
    }

    func forget(_ session: ObjectIdentifier) { seen[session] = nil }
    func look() { if let viewer { seen[viewer] = .now } }

    // MARK: Guards

    func requireControl() throws {
        guard AXIsProcessTrusted() else {
            throw ToolError("UseComputer has no Accessibility permission. The user must turn it on in System Settings, Privacy & Security, Accessibility.")
        }
        guard !Screen.isLocked else { throw ToolError("The Mac is locked. The user must unlock it.") }
    }

    func authorize(_ app: NSRunningApplication?, viewing: Bool = false) async throws {
        guard let app else { throw ToolError("No app is in front.") }
        try await authorize(id: app.bundleIdentifier ?? app.localizedName ?? "pid \(app.processIdentifier)",
                            name: app.localizedName ?? "?", viewing: viewing)
    }

    func authorize(id: String, name: String, viewing: Bool = false) async throws {
        switch store.appRule(id, viewing: viewing) {
        case .allow: return
        case .deny: throw ToolError("\(name) is blocked by policy. \(store.problem ?? "The user has to do this step.")")
        case .ask: break
        }
        let (title, detail) = Self.question(id, name)
        let answer = await hub.prompt(.approval, title, detail: detail,
                                      options: [Hub.Choice.session, Hub.Choice.always, Hub.Choice.deny], timeout: 180)
        try checkRunning()
        switch answer {
        case Hub.Choice.session: store.allowForSession(app: id)
        case Hub.Choice.always: try store.allowAlways(app: id)
        default: throw ToolError("The user did not allow \(name).")
        }
    }

    private static func question(_ id: String, _ name: String) -> (String, String) {
        if Policy.consent.contains(id) {
            return ("macOS izin penceresine basılsın mı?", "Claude ekrandaki izin penceresini senin yerine yanıtlayacak.")
        }
        if Policy.viewOnly.contains(id) { return ("\(name) açılsın mı?", "Açıp okuyabilir, kapatabilir. İçinde tıklayıp yazamaz.") }
        return ("\(name) kullanılsın mı?", Policy.terminals.contains(id)
            ? "Bu bir terminal. İzin verirsen buraya yazılan komutlar ayrıca sorulmaz." : "Uygulamada tıklayıp yazabilecek.")
    }

    // MARK: Screen helpers

    var frames: [ScreenFrame] { Screen.frames(maxEdge: store.policy.maxScreenshotEdge) }

    func frame() throws -> ScreenFrame {
        let frames = frames
        guard let first = frames.first else { throw ToolError("No display is connected.") }
        return frames.indices.contains(display) ? frames[display] : first
    }

    func snapshot(region: CGRect? = nil) async throws -> [ToolContent] {
        guard CGPreflightScreenCaptureAccess() else {
            throw ToolError("UseComputer has no Screen Recording permission. The user must turn it on in System Settings, Privacy & Security, Screen & System Audio Recording, and reopen UseComputer.")
        }
        guard !Screen.isLocked else { throw ToolError("The Mac is locked. The user must unlock it.") }
        let frame = try frame()
        // A zoomed picture does not show the rest of the screen, so it proves nothing about it.
        if region == nil { look() }
        let image = try await Screen.capture(frame, region: region, hidden: store.policy.hidden)
        let front = NSWorkspace.shared.frontmostApplication?.localizedName ?? "none"
        let zoomed = region == nil ? "" : " Zoomed view; clicks still use full-screenshot coordinates."
        return [.image(image), .text("Display \(display), \(frame.width)x\(frame.height). Front app: \(front).\(zoomed)")]
    }

    /// Most actions return a fresh screenshot, which saves the model a round trip.
    func result(_ text: String, _ args: Args) async throws -> [ToolContent] {
        try checkRunning()
        guard args.flag("screenshot", default: true) else { return [.text(text)] }
        await pause(0.6)
        try checkRunning()
        return try await [.text(text)] + snapshot()
    }

    /// Checks who owns the pixel, moves the chat box aside, and runs the pointer action.
    func pointer(_ points: [CGPoint], _ action: () async -> Void) async throws {
        try requireControl()
        try requireSameOwner(points)
        for point in points { try await authorize(Apps.owner(at: point, in: .now)) }
        try checkRunning()
        try requireSameOwner(points)
        overlay?.passThrough(true)
        await pause(0.05)
        points.last.map { overlay?.mark($0) }
        await action()
        overlay?.passThrough(false)
    }

    private func requireSameOwner(_ points: [CGPoint]) throws {
        guard let before = viewer.flatMap({ seen[$0] }) else { throw ToolError("Take a screenshot first.") }
        let now = Apps.Sight.now
        guard points.allSatisfy({ before.owner(at: $0) == now.owner(at: $0) }) else {
            throw ToolError("Another app has moved to that spot since your last screenshot, so nothing was clicked. Take a new one.")
        }
    }

    // MARK: Keyboard helpers

    /// Runs before every keystroke batch: right app, no password field, and the user is not writing in the chat box.
    /// The model names the app it means, because another app can come to the front at any time.
    func keyboard(for name: String) async throws -> NSRunningApplication {
        try requireControl()
        try await overlay?.yieldKeyboard()
        try await returnToFront(name)
        let app = try requireFront(name)
        try await authorize(app)
        try await overlay?.yieldKeyboard()
        _ = try requireFront(name)
        guard !Input.isSecureField else {
            throw ToolError("A password field is active in \(Input.secureOwner), so typing is off. Wait a little and try again. If it stays, ask the user to finish or leave that field.")
        }
        return app
    }

    /// The user may work in another window meanwhile. If the app was in front when the model last looked, it comes back
    /// once the user's hands are still, so the model does not have to start over.
    private func returnToFront(_ name: String) async throws {
        guard let front = NSWorkspace.shared.frontmostApplication, !Apps.matches(front, name),
              let app = Apps.running(name), let url = app.bundleURL,
              viewer.flatMap({ seen[$0]?.front }) == app.processIdentifier else { return }
        try await authorize(app)
        let limit = Date().addingTimeInterval(20)
        while Input.idleSeconds < 1.5 {
            try checkRunning()
            guard Date() < limit else { throw ToolError("The user is busy in \(front.localizedName ?? "another app"), so nothing was typed. Try again later or ask with chat_ask.") }
            await pause(0.2)
        }
        _ = try await Apps.open(url, document: nil)
    }

    private func requireFront(_ name: String) throws -> NSRunningApplication {
        let app = NSWorkspace.shared.frontmostApplication
        guard let app, Apps.matches(app, name) else {
            throw ToolError("\(app?.localizedName ?? "No app") is in front, not \(name), so nothing was typed. Bring \(name) back with app_open and check where the cursor is.")
        }
        return app
    }

    func typeText(_ text: String, into name: String) async throws {
        let app = try await keyboard(for: name)
        for (index, character) in text.enumerated() {
            try checkRunning()
            guard NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier, !Input.isSecureField else {
                throw ToolError("The focus changed after \(index) characters, so typing stopped. Take a screenshot.")
            }
            if overlay?.hasKeyboard == true { try await overlay?.yieldKeyboard() }
            await Input.type(character)
        }
    }

    func select(display index: Int) throws {
        guard frames.indices.contains(index) else { throw ToolError("There are \(frames.count) displays, numbered from 0.") }
        display = index
    }
}

/// What the tools need from the chat box window.
@MainActor protocol OverlayControl: AnyObject {
    var hasKeyboard: Bool { get }
    func passThrough(_ on: Bool)
    func mark(_ point: CGPoint)
    func yieldKeyboard() async throws
}
