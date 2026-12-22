import CoreGraphics
import Foundation
import Testing
@testable import UseComputer

@Suite struct ScreenTests {
    let frame = ScreenFrame(id: 1, bounds: CGRect(x: -1920, y: 100, width: 1920, height: 1080), maxEdge: 1440)

    @Test func mapsPixelsToGlobalPointsAndBack() throws {
        #expect(frame.width == 1440 && frame.height == 810)
        let point = try frame.point(x: 720, y: 405)
        #expect(point == CGPoint(x: -960, y: 640))
        #expect(frame.pixel(point) == (720, 405))
    }
    @Test func rejectsPointsOutsideThePicture() {
        #expect(throws: ToolError.self) { try frame.point(x: 1440, y: 10) }
        #expect(throws: ToolError.self) { try frame.point(x: 10, y: -1) }
    }
}

@Suite struct KeyTests {
    let layout: [Character: KeyStroke] = ["f": KeyStroke(code: 3, flags: []), "+": KeyStroke(code: 24, flags: .maskShift)]

    @Test func parsesShortcuts() throws {
        #expect(try Keys.parse("cmd+shift+F", layout: layout) == KeyStroke(code: 3, flags: [.maskCommand, .maskShift]))
        #expect(try Keys.parse("return", layout: layout) == KeyStroke(code: 36, flags: []))
        #expect(try Keys.parse("cmd++", layout: layout) == KeyStroke(code: 24, flags: [.maskCommand, .maskShift]))
        #expect(try Keys.parse("+", layout: layout) == KeyStroke(code: 24, flags: .maskShift))
    }
    @Test func rejectsUnknownKeys() {
        for bad in ["", "hyper+f", "cmd+", "hello"] { #expect(throws: ToolError.self) { try Keys.parse(bad, layout: layout) } }
    }
}

@Suite struct PolicyTests {
    @Test func managedLayerWins() throws {
        let policy = try Policy.merge([["shell": "allow", "apps": ["a": "allow", "b": "allow"]], ["shell": "deny", "apps": ["a": "deny"]]])
        #expect(policy.shell == .deny)
        #expect(policy.rule(for: "a") == .deny && policy.rule(for: "b") == .allow && policy.rule(for: "c") == .ask)
    }
    @Test func sealedAppsStayBlocked() throws {
        let policy = try Policy.merge([["apps": ["com.apple.Passwords": "allow"], "defaultApp": "allow"]])
        #expect(policy.rule(for: "com.apple.Passwords") == .deny)
    }
    @Test func claudeAppCanBeSeenButNotOperated() throws {
        let claude = "com.anthropic.claudefordesktop"
        let open = try Policy.merge([["defaultApp": "allow", "apps": [claude: "allow"]]])
        #expect(open.viewRule(for: claude) == .allow && open.rule(for: claude) == .deny && !open.hidden.contains(claude))
        #expect(open.viewRule(for: "com.apple.Passwords") == .deny)
        let managed = try Policy.merge([["defaultApp": "allow"], ["apps": [claude: "deny"]]])
        #expect(managed.viewRule(for: claude) == .deny && managed.hidden.contains(claude))
    }
    @Test func allowingEverythingKeepsSealedAndManagedLimits() throws {
        let open: [String: Any] = ["defaultApp": "allow", "shell": "allow"]
        let policy = try Policy.merge([open, ["shell": "ask"]])
        #expect(policy.rule(for: "any.app") == .allow && policy.shell == .ask)
        #expect(policy.rule(for: "com.apple.SecurityAgent") == .deny)
    }
    @Test func badValuesAreAnError() {
        #expect(throws: (any Error).self) { try Policy.merge([["shell": "maybe"]]) }
    }
}

@Suite struct TextTests {
    @Test func auditHidesTypedText() {
        let hidden = Audit.redact(["text": "gizli", "x": 1], keepText: false)
        #expect(hidden["text"] as? String == "<5 characters>" && hidden["x"] as? Int == 1)
        #expect(Audit.redact(["text": "a"], keepText: true)["text"] as? String == "a")
    }
    @Test func linesSurviveSplitChunks() {
        var buffer = LineBuffer()
        #expect(buffer.append(Data("ab".utf8)).isEmpty)
        #expect(buffer.append(Data("c\n\nd\ne".utf8)) == [Data("abc".utf8), Data("d".utf8)])
        #expect(buffer.append(Data("\n".utf8)) == [Data("e".utf8)])
    }
    @Test func longOutputKeepsBothEnds() {
        let text = Shell.clip("A" + String(repeating: "x", count: 100) + "Z", limit: 20)
        #expect(text.hasPrefix("A") && text.hasSuffix("Z") && text.contains("82 characters left out"))
    }
    @MainActor @Test func appNamesIgnoreCaseAccentsAndMarks() {
        #expect(Apps.key("\u{200E}WhatsApp.app") == Apps.key("whatsapp"))
        #expect(Apps.key("IŞIK") == Apps.key("ışık"))
    }
}

@Suite struct ShellTests {
    @Test func returnsOutputAndExitCode() async throws {
        #expect(try await Shell.run("echo hi; exit 3", cwd: nil, timeout: 10) == "exit 3\nhi\n")
    }
    @Test func timeoutKillsChildrenToo() async throws {
        let mark = "31.\(Int.random(in: 10000...99999))"
        let output = try await Shell.run("sleep \(mark); echo late", cwd: nil, timeout: 1)
        #expect(output.hasPrefix("stopped after"))
        #expect(try await Shell.run("pgrep -f 'sleep [3]\(mark.dropFirst())' || echo none", cwd: nil, timeout: 5).contains("none"))
    }
}

@MainActor @Suite struct HubTests {
    @Test func messageGoesToTheAgentWhenNobodyElseIsActive() {
        let hub = Hub()
        var sent: [String] = []
        hub.sendToAgent = { sent.append($0) }
        hub.userSent(" merhaba ")
        #expect(sent == ["merhaba"])
    }
    @Test func messageWaitsForAnActiveOutsideSession() {
        let hub = Hub()
        hub.sendToAgent = { _ in Issue.record("must not reach the built-in agent") }
        hub.touchExternal()
        hub.userSent("dur bekle")
        #expect(hub.takeInbox() == ["dur bekle"] && hub.takeInbox().isEmpty)
    }
    @Test func finishedOutsideSessionNoLongerReceives() {
        let hub = Hub()
        var sent = 0
        hub.sendToAgent = { _ in sent += 1 }
        hub.touchExternal()
        hub.finishExternal()
        hub.userSent("yeni iş")
        #expect(sent == 1)
    }
    @Test func typedTextAnswersAQuestionButNotAnApproval() async {
        let hub = Hub()
        hub.touchExternal()
        let approval = Task { await hub.prompt(.approval, "?", options: ["Reddet"], timeout: 5) }
        let question = Task { await hub.prompt(.question, "?", timeout: 5) }
        while hub.prompts.count < 2 { await Task.yield() }
        hub.userSent("evet")
        #expect(await question.value == "evet")
        #expect(hub.prompts.map(\.kind) == [.approval])
        hub.choose(hub.prompts[0], "Reddet")
        #expect(await approval.value == "Reddet")
    }
    @Test func stopReleasesEverythingUntilTheUserWrites() async {
        let hub = Hub()
        hub.touchExternal()
        let question = Task { await hub.prompt(.question, "?", timeout: 60) }
        while hub.prompts.isEmpty { await Task.yield() }
        hub.stop()
        #expect(await question.value == nil)
        #expect(hub.stopped)
        hub.userSent("devam")
        #expect(!hub.stopped)
    }
}

@Suite struct FocusTests {
    private func window(_ pid: pid_t, _ owner: String, _ x: CGFloat, _ width: CGFloat) -> Apps.Window {
        Apps.Window(pid: pid, owner: owner, title: "", bounds: CGRect(x: x, y: 0, width: width, height: 100), layer: 0)
    }
    @Test func looksThroughTheClearSystemWindow() {
        let screen = CGRect(x: 0, y: 0, width: 400, height: 100), point = CGPoint(x: 50, y: 50)
        let clear = Apps.Window(pid: 7, owner: "Notification Center", title: "", bounds: screen, layer: 21)
        let before = Apps.Sight(windows: [clear, window(1, "Editor", 0, 200)], front: 1, displays: [screen])
        let after = Apps.Sight(windows: [clear, window(2, "Chrome", 0, 100), window(1, "Editor", 0, 200)], front: 2, displays: [screen])
        #expect(before.owner(at: point) == 1 && after.owner(at: point) == 2 && after.layer(at: point) == 7)
    }
    @Test func seesThatAnotherAppCoveredThePoint() {
        let editor = window(1, "Editor", 0, 200), thief = window(2, "Chrome", 0, 100), bar = window(9, "Window Server", 300, 50)
        let before = Apps.Sight(windows: [editor, bar], front: 1), after = Apps.Sight(windows: [thief, editor, bar], front: 2)
        let covered = CGPoint(x: 50, y: 50), free = CGPoint(x: 150, y: 50), menuBar = CGPoint(x: 310, y: 50)
        #expect(before.owner(at: covered) == 1 && after.owner(at: covered) == 2)
        #expect(before.owner(at: free) == after.owner(at: free))
        #expect(before.owner(at: menuBar) == 1 && after.owner(at: menuBar) == 2)
        #expect(before.owner(at: CGPoint(x: 900, y: 50)) == nil)
    }
}

@Suite struct NotesTests {
    let vault = FileManager.default.temporaryDirectory.appendingPathComponent("vault-\(UUID().uuidString)")
    var notes: Notes { Notes(folder: vault.appendingPathComponent("memory/usecomputer"), vault: vault) }

    init() throws {
        try FileManager.default.createDirectory(at: vault.appendingPathComponent("memory/usecomputer"), withIntermediateDirectories: true)
        try "Ayşe toplantıyı sever".write(to: vault.appendingPathComponent("Kişiler.md"), atomically: true, encoding: .utf8)
    }

    @Test func writesFindsAndIndexesANote() throws {
        let path = try notes.write(name: "WhatsApp Kısayolları", about: "Arama \"cmd+f\"", text: "Yeni sohbet: cmd+n", replace: false)
        #expect(path == "memory/usecomputer/whatsapp-kisayollari.md")
        #expect(try notes.read(path).contains("[[memory/usecomputer/MEMORY|usecomputer]]"))
        #expect(notes.search("WHATSAPP kisayol").first?.path == path)
        #expect(notes.overview().contains("whatsapp-kisayollari"))
    }
    @Test func readsTheVaultButNothingOutside() throws {
        #expect(notes.search("ayse").map(\.path) == ["Kişiler.md"])
        #expect(try notes.read("Kişiler").contains("toplantı"))
        try "x".write(to: vault.deletingLastPathComponent().appendingPathComponent("disarida.md"), atomically: true, encoding: .utf8)
        #expect(throws: ToolError.self) { try notes.read("../disarida.md") }
        #expect(throws: ToolError.self) { try notes.read("../../../../../etc/hosts") }
    }
    @Test func aBlockedFolderDoesNotHangTheCall() async throws {
        await #expect(throws: ToolError.self) { try await Notes.offMain(timeout: 0.1) { Thread.sleep(forTimeInterval: 0.5) } }
        #expect(try await Notes.offMain { 7 } == 7)
    }
    @Test func replacesOnlyWhenAsked() throws {
        _ = try notes.write(name: "a1", about: "ilk", text: "1", replace: false)
        #expect(throws: ToolError.self) { try notes.write(name: "a1", about: "x", text: "2", replace: false) }
        _ = try notes.write(name: "a1", about: "yeni", text: "2", replace: true)
        #expect(notes.overview() == "- [a1](a1.md): yeni")
    }
}

@Suite struct InstructionTests {
    @Test func externalTextFitsTheClientLimit() { #expect(Instructions.external.utf8.count <= 2048) }
}

@Suite struct PermissionDialogTests {
    @Test func dialogsFollowTheirOwnRuleButPasswordWindowsStayClosed() throws {
        let open = try Policy.merge([["permissionDialogs": "allow", "defaultApp": "allow"]])
        #expect(open.rule(for: "com.apple.UserNotificationCenter") == .allow)
        for id in ["com.apple.SecurityAgent", "com.apple.LocalAuthentication.UIAgent", "com.anthropic.claudefordesktop"] {
            #expect(open.rule(for: id) == .deny)
        }
        #expect(open.hidden.isSuperset(of: ["com.apple.SecurityAgent", "com.apple.LocalAuthentication.UIAgent"]))
        let quiet = try Policy.merge([["defaultApp": "allow"]])
        #expect(quiet.rule(for: "com.apple.UserNotificationCenter") == .ask)
        let managed = try Policy.merge([["permissionDialogs": "allow"], ["permissionDialogs": "deny"]])
        #expect(managed.rule(for: "com.apple.UserNotificationCenter") == .deny && managed.hidden.contains("com.apple.UserNotificationCenter"))
    }
}

@Suite struct ContextTests {
    @Test func readsClaudesOwnNumbers() {
        let assistant: [String: Any] = ["message": ["usage": ["input_tokens": 2, "cache_creation_input_tokens": 2897,
                                                              "cache_read_input_tokens": 649, "output_tokens": 4]]]
        #expect(ContextUse.used(in: assistant) == 3552)
        #expect(ContextUse.used(in: ["message": [:]]) == nil)
        let result: [String: Any] = ["modelUsage": ["opus": ["contextWindow": 1_000_000], "haiku": ["contextWindow": 200_000]]]
        #expect(ContextUse.window(in: result, model: "opus") == 1_000_000)
        #expect(ContextUse.window(in: result, model: nil) == nil)
    }
    @Test func writesThemShort() {
        #expect(ContextUse(used: 124_900, window: 1_000_000).long == "124 bin / 1 milyon token")
        #expect(ContextUse(used: 124_900, window: nil).long == "124 bin token")
        #expect(ContextUse(used: 170_000, window: 200_000).isNearlyFull)
        #expect(ContextUse.count(1_250_000) == "1,2 milyon")
    }
}

@Suite struct LimitTests {
    @Test func readsBothMessageForms() throws {
        let answer = try #require(JSON.parse(Data(#"{"response":{"response":{"rate_limits":{"five_hour":{"utilization":29,"resets_at":"2099-01-01T00:00:00+00:00"},"seven_day":{"utilization":79}}}}}"#.utf8)))
        let event = try #require(JSON.parse(Data(#"{"rate_limit_info":{"unifiedWindows":{"five_hour":{"utilization":0.29,"resetsAt":4070908800}}}}"#.utf8)))
        let first = try #require(Limits(answer)), second = try #require(Limits(event))
        #expect(first.fiveHours == second.fiveHours && first.week?.now() == 0.79 && second.week == nil)
        #expect(Limits(["response": ["subtype": "success"]]) == nil)
    }
    @Test func aWindowThatHasResetIsEmpty() {
        #expect(Limits.Window(share: 0.9, resets: Date(timeIntervalSince1970: 0)).now() == 0)
    }
}

@MainActor @Suite struct ChatBoxTests {
    @Test func comesBackAsTheUserHadIt() {
        let hub = Hub()
        hub.collapsed = true
        hub.agentSetBox(.hidden)
        hub.agentSetBox(.open)
        hub.agentSetBox(.hidden)
        hub.finishExternal()
        #expect(hub.box == .small)
        hub.agentSetBox(.hidden)
        hub.setBox(.open)
        hub.restoreBox()
        #expect(hub.box == .open)
    }
    @Test func opensForAQuestion() async {
        let hub = Hub()
        hub.agentSetBox(.hidden)
        _ = await hub.prompt(.question, "?", timeout: 0.05)
        #expect(hub.box == .open)
    }
}

@Suite struct CommandTests {
    let answer: [String: Any] = ["response": ["response": ["commands": [
        ["name": "gunaydin", "description": "Sabah brifingi (user)", "descriptionEnding": " (user)", "argumentHint": "[gün]"],
        ["name": "data:analyze", "description": "Answer data questions"],
        ["name": "clear", "description": "x", "builtin": true], ["name": "config", "description": "x", "builtin": true],
    ]]]]
    var commands: [SlashCommand] { SlashCommand.list(in: answer) ?? [] }

    @Test func listsSkillsWithoutTerminalCommands() {
        #expect(commands.map(\.name) == ["new", "clear", "compact", "gunaydin", "data:analyze"])
        #expect(commands[3].about == "Sabah brifingi" && commands[3].hint == "[gün]")
        #expect(SlashCommand.list(in: ["type": "result"]) == nil)
    }
    @Test func readsCommandsButLeavesPathsAlone() {
        #expect(SlashCommand.read("/Günaydın 3", in: commands) == .command(commands[3], arguments: "3"))
        #expect(SlashCommand.read("/yok", in: commands) == .unknown("yok"))
        for text in ["/Users/devrim/a.txt dosyasını aç", "günaydın", "/", "/ merhaba"] {
            #expect(SlashCommand.read(text, in: commands) == .text)
        }
    }
    @Test func suggestsWhileWriting() {
        #expect(SlashCommand.suggestions(for: "/", in: commands).count == 5)
        #expect(SlashCommand.suggestions(for: "/gün", in: commands).map(\.name) == ["gunaydin"])
        #expect(SlashCommand.suggestions(for: "/ana", in: commands).map(\.name) == ["data:analyze"])
        #expect(SlashCommand.suggestions(for: "Günaydın", in: commands).map(\.name) == ["gunaydin"])
        #expect(SlashCommand.suggestions(for: "/gunaydin 3", in: commands).isEmpty)
        #expect(SlashCommand.suggestions(for: "günaydın nasılsın", in: commands).isEmpty)
    }
    @Test func countsHooksInOneLine() {
        var hooks = HookCount()
        let started: [String: Any] = ["subtype": "hook_started", "hook_event": "Stop"]
        #expect(hooks.add(started) && hooks.add(started) && hooks.add(["subtype": "hook_response", "outcome": "error"]))
        #expect(!hooks.add(["subtype": "init"]) && hooks.text == "Hook: Stop 2, 1 hata")
    }
    @MainActor @Test func routesCommandsAndText() {
        let hub = Hub()
        var log: [String] = []
        hub.commands = commands
        hub.sendToAgent = { log.append("text \($0)") }
        hub.startCommand = { log.append("\($0.name)|\($1)") }
        hub.startNewChat = { log.append("new") }
        ["/new", "/clear", "/günaydın 3", "/yok", "selam"].forEach(hub.userSent)
        #expect(log == ["new", "new", "gunaydin|/gunaydin 3", "text selam"])
        hub.agentRunning = true
        hub.userSent("/gunaydin")
        #expect(log.count == 4 && hub.items.last?.role == .note)
    }
    @MainActor @Test func hooksShareOneRowPerTurn() {
        let hub = Hub()
        for _ in 0..<3 { _ = hub.hooks.add(["subtype": "hook_started", "hook_event": "Stop"]); hub.showHooks() }
        #expect(hub.items.map(\.text) == ["Hook: Stop 3"])
        hub.hooks = HookCount()
        _ = hub.hooks.add(["subtype": "hook_started", "hook_event": "Stop"]); hub.showHooks()
        #expect(hub.items.count == 2)
    }
}

@Suite struct SkillPolicyTests {
    @Test func policyDecidesAndHooksStillAsk() throws {
        let open = try Policy.merge([["shell": "allow"]]), careful = Policy()
        let bash: [String: Any] = ["tool_name": "Bash"]
        #expect(Agent.rule(for: bash, open, allowed: []) == .allow && Agent.rule(for: bash, careful, allowed: []) == .ask)
        #expect(Agent.rule(for: bash, careful, allowed: ["Bash"]) == .allow)
        for extra in [["decision_reason_type": "hook"], ["decision_reason_type": "safetyCheck"], ["requires_user_interaction": true]] as [[String: Any]] {
            #expect(Agent.rule(for: bash.merging(extra) { $1 }, open, allowed: ["Bash"]) == .ask)
        }
    }
    @Test func fullAccessNeedsSkillsAndCommands() throws {
        #expect(try Policy.merge([["fullAccess": true]]).startsFull && !Policy().startsFull)
        for layer in [["shell": "deny"], ["skills": false]] as [[String: Any]] {
            #expect(try !Policy.merge([["fullAccess": true], layer]).startsFull)
        }
    }
    @Test func closedByPolicy() throws {
        let skill = SlashCommand(name: "a", about: "", kind: .skill)
        #expect(Agent.obstacle(skill, Policy(), chatting: false) == nil)
        for layer in [["shell": "deny"], ["skills": false]] as [[String: Any]] {
            let policy = try Policy.merge([["shell": "allow", "skills": true], layer])
            #expect(Agent.obstacle(skill, policy, chatting: true) != nil)
            #expect(Agent.rule(for: ["tool_name": "Read"], policy, allowed: ["Read"]) == .deny)
        }
    }
}

struct SetupTests {
    @Test func signInIsOfferedOnlyWhenClear() {
        #expect(Setup.saysSignedOut("exit 1\n{\"loggedIn\": false}"))
        #expect(!Setup.saysSignedOut("exit 0\n{\"loggedIn\": true}") && !Setup.saysSignedOut("exit 127\ncommand not found"))
    }
    @Test func temporaryPlacesAreNotConnected() {
        #expect(Setup.isTemporary("/Volumes/UseComputer 0.3.0/UseComputer.app"))
        #expect(Setup.isTemporary("/private/var/folders/x/T/AppTranslocation/1/d/UseComputer.app"))
        #expect(!Setup.isTemporary("/Applications/UseComputer.app"))
    }
    @Test func pathsAreQuoted() { #expect(Setup.quoted("/a b/it's") == "'/a b/it'\\''s'") }
}
