import AppKit
import ServiceManagement

/// The two macOS permissions the app needs. Only the user can turn them on.
@MainActor final class Permissions: ObservableObject {
    @Published private(set) var control = AXIsProcessTrusted()
    @Published private(set) var screen = CGPreflightScreenCaptureAccess()
    var complete: Bool { control && screen }

    func refresh() {
        if control != AXIsProcessTrusted() { control.toggle() }
        if screen != CGPreflightScreenCaptureAccess() { screen.toggle() }
    }

    func askControl() {
        AXIsProcessTrustedWithOptions(["AXTrustedCheckOptionPrompt": true] as CFDictionary)
        openSettings("Privacy_Accessibility")
    }
    func askScreen() {
        CGRequestScreenCaptureAccess()
        openSettings("Privacy_ScreenCapture")
    }
    private func openSettings(_ pane: String) {
        NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.preference.security?\(pane)")!)
    }

    /// Screen Recording takes effect only in a new process.
    func relaunch() {
        let task = Process()
        task.executableURL = URL(fileURLWithPath: "/bin/sh")
        task.arguments = ["-c", "sleep 1; /usr/bin/open \"$0\"", Bundle.main.bundlePath]
        try? task.run()
        NSApp.terminate(nil)
    }
}

@MainActor final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuDelegate {
    private let hub = Hub()
    private let store = PolicyStore()
    private let audit = Audit()
    private let permissions = Permissions()
    private lazy var agent = Agent(hub: hub, store: store, audit: audit)
    private lazy var tools = Tools(hub: hub, store: store, audit: audit)
    private lazy var server = Server(tools: tools, agentToken: agent.token)
    private var overlay: Overlay?
    private var statusItem: NSStatusItem?
    private let menu = NSMenu()
    private var monitors: [Any?] = []

    func applicationDidFinishLaunching(_ notification: Notification) {
        signal(SIGPIPE, SIG_IGN)
        do {
            try Paths.prepare()
            store.reload()
            audit.purge(olderThan: store.policy.auditRetentionDays)
            try server.start()
        } catch {
            NSLog("UseComputer: %@", error.localizedDescription)
            return NSApp.terminate(nil)
        }
        hub.sendToAgent = { [agent] in agent.send($0) }
        agent.refreshNotes()
        hub.stopAgent = { [agent] in agent.stop() }
        hub.refreshLimits = { [agent] in agent.refreshLimits() }
        agent.watchLimits()
        hub.startCommand = { [agent] in agent.start($0, $1) }
        hub.refreshCommands = { [agent] in agent.refreshCommands() }
        Task { [agent, hub, store] in
            await Setup(hub: hub, policy: store.policy).run()
            agent.refreshCommands()
            agent.refreshLimits()
        }
        hub.startNewChat = { [weak self] in self?.newChat() }
        overlay = Overlay(hub: hub, permissions: permissions) { [menu] in
            // The same menu as in the menu bar, where a notch or many icons can hide it.
            DispatchQueue.main.async { menu.popUp(positioning: nil, at: NSEvent.mouseLocation, in: nil) }
        }
        tools.overlay = overlay
        if let problem = store.problem { hub.post(.note, "Kurallar okunamadı, her şey kapalı. \(problem)") }
        buildMenus()
        watchEscape()
        Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [permissions, hub] _ in
            MainActor.assumeIsolated {
                permissions.refresh()
                hub.objectWillChange.send()
            }
        }
    }

    func applicationWillTerminate(_ notification: Notification) { agent.reset() }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        overlay?.show()
        return false
    }

    // MARK: Emergency stop

    /// Physical Esc stops the agent from any app. Esc sent by the agent itself carries our signature.
    private func watchEscape() {
        let handle: (NSEvent) -> Void = { [hub] event in
            guard event.keyCode == 53,
                  event.cgEvent?.getIntegerValueField(.eventSourceUserData) != Input.signature else { return }
            MainActor.assumeIsolated { hub.stop() }
        }
        monitors = [NSEvent.addGlobalMonitorForEvents(matching: .keyDown, handler: handle),
                    NSEvent.addLocalMonitorForEvents(matching: .keyDown) { handle($0); return $0 }]
    }

    // MARK: Menus

    private func buildMenus() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.image = NSImage(systemSymbolName: "cursorarrow.click.2", accessibilityDescription: "UseComputer")
        menu.delegate = self
        item.menu = menu
        statusItem = item

        // A menu-less app gets no Cmd+C, Cmd+V or Cmd+A in its text fields.
        let edit = NSMenu(title: "Düzen")
        for (title, action, key) in [("Geri Al", Selector(("undo:")), "z"), ("Kes", #selector(NSText.cut), "x"),
                                     ("Kopyala", #selector(NSText.copy(_:)), "c"), ("Yapıştır", #selector(NSText.paste), "v"),
                                     ("Tümünü Seç", #selector(NSText.selectAll), "a")] {
            edit.addItem(withTitle: title, action: action, keyEquivalent: key)
        }
        let main = NSMenu(), holder = NSMenuItem()
        holder.submenu = edit
        main.addItem(NSMenuItem())
        main.addItem(holder)
        NSApp.mainMenu = main
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        add(menu, overlay?.isVisible == true ? "Sohbeti gizle" : "Sohbeti göster", #selector(toggleChat))
        add(menu, "Yeni sohbet", #selector(newChat))
        menu.addItem(.separator())
        store.reload()
        add(menu, "Sormadan çalış", #selector(toggleAsking)).state = store.asksNothing ? .on : .off
        add(menu, "Her şeye eriş (MCP, skill, dosya)", #selector(toggleFullAccess)).state = store.policy.fullAccess ? .on : .off
        add(menu, "İzin pencerelerine bas", #selector(togglePermissionDialogs)).state = store.policy.permissionDialogs == .allow ? .on : .off
        addModels(menu)
        menu.addItem(.separator())
        add(menu, "Not defterini aç", #selector(openNotes))
        add(menu, "Kurallar dosyasını aç", #selector(openPolicy))
        add(menu, "Denetim kaydını göster", #selector(openAudit))
        add(menu, "Oturum açılınca başlat", #selector(toggleLogin)).state = SMAppService.mainApp.status == .enabled ? .on : .off
        menu.addItem(.separator())
        add(menu, "UseComputer'dan çık", #selector(quit))
    }

    @discardableResult private func add(_ menu: NSMenu, _ title: String, _ action: Selector) -> NSMenuItem {
        let item = menu.addItem(withTitle: title, action: action, keyEquivalent: "")
        item.target = self
        return item
    }

    private func addModels(_ menu: NSMenu) {
        let models = NSMenu()
        for (title, name) in [("Opus, en akıllı", "opus"), ("Sonnet, dengeli", "sonnet"), ("Haiku, en hızlı", "haiku")] {
            let item = add(models, title, #selector(chooseModel))
            item.representedObject = name
            item.state = store.policy.agentModel == name ? .on : .off
        }
        menu.addItem(withTitle: "Kutudaki Claude", action: nil, keyEquivalent: "").submenu = models
    }
    @objc private func togglePermissionDialogs() {
        do { try store.setPermissionDialogs(store.policy.permissionDialogs != .allow) } catch {
            hub.post(.note, "Ayar değişmedi: \(error.localizedDescription)")
        }
    }
    @objc private func chooseModel(_ item: NSMenuItem) {
        guard let name = item.representedObject as? String, name != store.policy.agentModel else { return }
        do { try store.setModel(name) } catch { return hub.post(.note, "Ayar değişmedi: \(error.localizedDescription)") }
        agent.reset()
        hub.post(.note, "Model değişti. Claude önceki konuşmayı hatırlamaz.")
    }
    @objc private func openNotes() {
        let folder = Notes(policy: store.policy).folder
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        NSWorkspace.shared.open(folder)
    }
    @objc private func toggleChat() { overlay?.toggle() }
    @objc private func newChat() {
        hub.stop()
        agent.reset()
        hub.resetChat()
        overlay?.show()
    }
    @objc private func toggleAsking() {
        do { try store.setAsksNothing(!store.asksNothing) } catch {
            hub.post(.note, "Ayar değişmedi: \(error.localizedDescription)")
        }
    }
    @objc private func toggleFullAccess() {
        do { try store.setFullAccess(!store.policy.fullAccess) } catch {
            return hub.post(.note, "Ayar değişmedi: \(error.localizedDescription)")
        }
        hub.post(.note, "Bu ayar yeni sohbette başlar.")
    }
    @objc private func openPolicy() {
        if !FileManager.default.fileExists(atPath: Paths.policy.path) {
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
            try? encoder.encode(Policy()).write(to: Paths.policy)
        }
        NSWorkspace.shared.open(Paths.policy)
    }
    @objc private func openAudit() { NSWorkspace.shared.open(Paths.audit) }
    @objc private func toggleLogin() {
        let service = SMAppService.mainApp
        do { try service.status == .enabled ? service.unregister() : service.register() } catch {
            hub.post(.note, "Ayar değişmedi: \(error.localizedDescription)")
        }
    }
    @objc private func quit() { NSApp.terminate(nil) }
}
