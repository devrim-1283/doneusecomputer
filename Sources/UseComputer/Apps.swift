import AppKit

@MainActor enum Apps {
    private static let folders = ["/Applications", "/Applications/Utilities", "/System/Applications",
                                  "/System/Applications/Utilities", "/System/Library/CoreServices",
                                  NSHomeDirectory() + "/Applications"]

    static func key(_ name: String) -> String {
        name.replacingOccurrences(of: ".app", with: "")
            .replacingOccurrences(of: "\u{200E}", with: "")
            .folding(options: [.caseInsensitive, .diacriticInsensitive], locale: Locale(identifier: "en_US"))
            .replacingOccurrences(of: "ı", with: "i")
    }

    /// Accepts a bundle id, the file name, or the localized name ("Hesap Makinesi").
    static func find(_ name: String) throws -> URL {
        if let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: name) { return url }
        if let url = running(name)?.bundleURL { return url }
        let wanted = key(name)
        let installed = folders.flatMap { folder in
            ((try? FileManager.default.contentsOfDirectory(atPath: folder)) ?? [])
                .filter { $0.hasSuffix(".app") }.map { URL(fileURLWithPath: folder + "/" + $0) }
        }
        let match = installed.first { key($0.lastPathComponent) == wanted }
            ?? installed.first { localizedNames($0).contains { key($0) == wanted } }
        guard let match else { throw ToolError("No app named \"\(name)\" is installed.") }
        return match
    }

    /// Names in the user's languages, read from the app itself. System lookups follow our own localization instead.
    private static func localizedNames(_ app: URL) -> [String] {
        let resources = app.appendingPathComponent("Contents/Resources")
        let table = NSDictionary(contentsOf: resources.appendingPathComponent("InfoPlist.loctable"))
        return Locale.preferredLanguages.flatMap { language -> [String] in
            let code = String(language.prefix { $0 != "-" })
            let strings = table?[code] as? NSDictionary
                ?? NSDictionary(contentsOf: resources.appendingPathComponent("\(code).lproj/InfoPlist.strings"))
            return ["CFBundleDisplayName", "CFBundleName"].compactMap { strings?[$0] as? String }
        }
    }

    static func running(_ name: String) -> NSRunningApplication? {
        NSWorkspace.shared.runningApplications.first { $0.activationPolicy != .prohibited && matches($0, name) }
    }

    static func matches(_ app: NSRunningApplication, _ name: String) -> Bool {
        let names = [app.localizedName, app.bundleURL?.lastPathComponent].compactMap { $0 }
        return app.bundleIdentifier == name || names.contains { key($0) == key(name) }
    }

    static func open(_ url: URL, document: URL?) async throws -> NSRunningApplication {
        let config = NSWorkspace.OpenConfiguration()
        config.activates = true
        let app = if let document {
            try await NSWorkspace.shared.open([document], withApplicationAt: url, configuration: config)
        } else {
            try await NSWorkspace.shared.openApplication(at: url, configuration: config)
        }
        for _ in 0..<120 where !(app.isFinishedLaunching && app.isActive) { await pause(0.1) }
        return app
    }

    static func quit(_ app: NSRunningApplication, force: Bool) async -> Bool {
        _ = force ? app.forceTerminate() : app.terminate()
        for _ in 0..<40 where !app.isTerminated { await pause(0.1) }
        return app.isTerminated
    }

    struct Window { let pid: pid_t; let owner: String; let title: String; let bounds: CGRect; let layer: Int }

    static func windows() -> [Window] {
        let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
        let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] ?? []
        return list.compactMap(window)
    }

    private static func window(_ info: [String: Any]) -> Window? {
        guard let pid = info[kCGWindowOwnerPID as String] as? pid_t, pid != getpid(),
              info[kCGWindowAlpha as String] as? Double ?? 1 > 0,
              let raw = info[kCGWindowBounds as String] as? NSDictionary,
              let bounds = CGRect(dictionaryRepresentation: raw) else { return nil }
        return Window(pid: pid, owner: info[kCGWindowOwnerName as String] as? String ?? "",
                      title: info[kCGWindowName as String] as? String ?? "", bounds: bounds,
                      layer: info[kCGWindowLayer as String] as? Int ?? 0)
    }

    /// The app that would receive a click at this point. The menu bar belongs to the front app, the desktop to Finder.
    static func owner(at point: CGPoint, in sight: Sight) -> NSRunningApplication? {
        if let layer = sight.layer(at: point), Accessibility.owner(at: point) == layer { return NSRunningApplication(processIdentifier: layer) }
        guard let pid = sight.owner(at: point) else { return running("com.apple.finder") }
        return NSRunningApplication(processIdentifier: pid)
    }

    /// Which app owned which part of the screen at one moment.
    struct Sight {
        let windows: [Window]
        let front: pid_t?
        var displays: [CGRect] = []

        @MainActor static var now: Sight {
            Sight(windows: Apps.windows(), front: NSWorkspace.shared.frontmostApplication?.processIdentifier,
                  displays: NSScreen.screens.compactMap { $0.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID }
                      .map(CGDisplayBounds))
        }
        /// nil means the desktop.
        func owner(at point: CGPoint) -> pid_t? {
            guard let hit = windows.first(where: { $0.bounds.contains(point) && !isSystemLayer($0) }) else { return nil }
            return hit.owner == "Window Server" ? front : hit.pid
        }
        /// The Dock and Notification Center keep a clear window over the whole screen. Clicks pass through it except on
        /// the Dock itself or a banner, so it must not count as the owner of every point.
        // ponytail: a banner that slides in after the screenshot is not noticed. Record banner frames if that ever matters.
        private func isSystemLayer(_ window: Window) -> Bool { window.layer > 0 && displays.contains(window.bounds) }
        func layer(at point: CGPoint) -> pid_t? {
            windows.first { $0.bounds.contains(point) && isSystemLayer($0) }?.pid
        }
    }
}
