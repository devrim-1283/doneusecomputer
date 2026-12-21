import AppKit

// One binary, two modes. `mcp` is the thin stdio bridge an MCP client spawns. Without arguments it is the
// app that owns the macOS permissions, the chat box and the audit log.
if CommandLine.arguments.dropFirst().first == "mcp" {
    Bridge.run()
} else {
    MainActor.assumeIsolated {
        let delegate = AppDelegate()
        NSApplication.shared.delegate = delegate
        NSApplication.shared.setActivationPolicy(.accessory)
        withExtendedLifetime(delegate) { NSApplication.shared.run() }
    }
}
