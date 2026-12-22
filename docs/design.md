# Design

## Shape

```
Claude Code ── stdio ── UseComputer mcp ──┐
                        (bridge, no logic) ├─ unix socket ── UseComputer.app
built-in claude -p ──── UseComputer mcp ──┘                  permissions, tools, policy, audit, chat box
```

- **One signed app owns everything.** macOS gives Accessibility and Screen Recording to an app, not to a script. If the MCP server did the work itself, every terminal and editor that starts it would need both permissions.
- **Swift, no dependencies.** ScreenCaptureKit, CGEvent, Accessibility and SwiftUI are all native. MCP over stdio is newline-delimited JSON-RPC and needs about a hundred lines.
- **Screenshot first.** `ui_read` (the accessibility tree) is a helper for exact text, because many apps expose a poor tree.

## Decisions worth knowing

- The chat box is a non-activating panel: the user can write in it while the target app stays in front. Before the agent types, the panel waits until the user stops writing and gives the keyboard back.
- During agent clicks the panel ignores the mouse, so a click lands on the app beneath it. It is left out of screenshots.
- `type` and `key` name their target app. If it was in front at the last look, it is brought back after 1.5 seconds without input; otherwise the call is refused. Every character checks the front app again.
- The same idea protects the mouse: a click compares who owned the spot in the last screenshot with who owns it now. The Dock and Notification Center keep a clear window over the whole screen, so those windows are skipped.
- Typing checks the front app before every character and stops when it changes.
- Our own events carry a signature. Only a physical Esc stops the agent.
- A chat message goes to a waiting question first, then to the session that is active, else to the built-in agent. An outside session is active for 150 seconds after its last call, until it reports `done`, or until it disconnects.
- The built-in agent has two profiles. `screen` has only our tools and starts in about a second. A skill needs files, connectors and hooks, so it runs in `full`: a normal Claude Code session started through the login shell. Only text the user writes in the box can start one. Claude Code sends its permission requests to us (`--permission-prompt-tool stdio`).
- `fullAccess` makes `full` the profile of every chat.
- **Linux and Windows are one Rust program** in `desktop/`, next to the Swift app. Screen, input and windows have no common ground with macOS, so only the rules, the tools and the wording are shared, and both sides test them. Everything that depends on the system is in `desktop/src/platform/`.
- **The app sets up Claude Code, not the installers.** A disk image cannot run anything, and the `.msi` and `.deb` run as administrator while Claude Code belongs to a user. So the app does it at its first start, the same way on all three systems.
- The command list comes from Claude Code itself (`initialize`), in a short session with hooks off.
- Shortcuts are resolved through the active keyboard layout, so `cmd+z` works on Turkish Q. Text is typed as Unicode.
- The policy is enforced in the app, never by the prompt. The one exception is which permission dialogs deserve Allow: that is a judgement, so it is in the instructions. `Policy.sealed` cannot be opened by any file.
