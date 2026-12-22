# usecomputer

**Lets Claude use your computer the way you do: it looks at the screen, clicks, types, and talks to you in a small chat box that stays on top.**

[![license](https://img.shields.io/badge/license-MIT-blue.svg)](./LICENSE)
![macOS 14+](https://img.shields.io/badge/macOS-14%2B-lightgrey.svg)
![Linux X11](https://img.shields.io/badge/Linux-X11-lightgrey.svg)
![Windows 10+](https://img.shields.io/badge/Windows-10%2B-lightgrey.svg)

[Türkçe](README.tr.md)

<img src="docs/chat-box.png" width="340" alt="The chat box while Claude works, with the stop button, the settings gear and the plan limit ring.">

An MCP server and a native app in one binary, for macOS (Swift), Linux and Windows (Rust). It controls any app through screenshots, mouse and keyboard, so the app needs no API and no CLI. It also runs terminal commands.

Write `Open WhatsApp and tell Ayşe "On my way"` in the chat box. Claude opens the app, finds the chat, checks the name in the header, types and sends. If there are two Ayşes, it asks you which one.

The chat box itself is in Turkish for now. You can write to Claude in any language.

## Install

Download the installer for your system from the [releases](https://github.com/devrim-1283/doneusecomputer/releases):

| System | Installer |
|---|---|
| macOS 14 or later, Apple silicon and Intel | `usecomputer-<version>-mac.dmg` |
| Windows 10 or 11 | `usecomputer-<version>-windows-x64.msi` |
| Debian 12, Ubuntu 22.04 or later | `usecomputer-<version>-linux-x64.deb` or `-linux-arm64.deb` |

Packages without administrator rights, silent installation and the differences on Linux and Windows are in [desktop/README.md](desktop/README.md). The rest of this page describes the Mac app; the tools, the rules and the chat box are the same.

**[Claude Code](https://claude.com/claude-code) is set up for you.** At its first start UseComputer looks for Claude Code. If it is missing, it runs Anthropic's own installer for your user, connects itself as an MCP server, and offers to open the sign-in page. Set `installClaude` to `false` in the [policy](#policy) to prevent the installation.

**On the Mac**, open the image and drag UseComputer to Applications. The app is signed but not notarized by Apple, so macOS stops it the first time: open System Settings, Privacy & Security, and press "Open Anyway".

To build it yourself you need Xcode and a code signing identity (a free Apple Development one is enough). This installs into `~/Applications`:

```bash
git clone https://github.com/devrim-1283/doneusecomputer.git && cd doneusecomputer && ./scripts/build-app.sh
```

The chat box asks for two permissions, and only you can turn them on:

- **Accessibility**, to click and type.
- **Screen Recording**, to see. Press the restart button in the chat box after you turn it on.

There is no API key and no `.env` file. The chat box uses your Claude Code login.

To uninstall, remove the app and run `claude mcp remove --scope user usecomputer`. Claude Code itself stays.

## Two ways to use it

**From the chat box.** It starts Claude Code in the background with only these tools. No other app has to be open. Turn on "Her şeye eriş" in the settings menu if this Claude should also use your MCP servers, skills and files. It then starts a little slower and uses more of your plan, because every connector takes part of the context.

**With a slash command.** Write `/` in the chat box to see the list, then use the arrow keys and Tab.

| Command | What it does |
|---|---|
| `/new`, `/clear` | starts a new chat |
| `/compact` | sums up a long chat to free context |
| `/name` | runs any skill or custom command of your Claude Code, also from plugins |

A skill moves the chat into a normal Claude Code session with your own settings, hooks and connectors, and the chat stays there until `/new`. Commands, skills and hooks are shown in blue. If you write only the name of a skill, the box offers it but does not run it.

**From Claude Code, or any MCP client.** While that session controls the Mac, what you write in the chat box goes to it. When it finishes, the box answers by itself again.

Press **Esc** or **Durdur** (Stop) at any time. Nothing moves again until you write.

## Tools

| Area | Tools |
|---|---|
| Screen | `screenshot`, `ui_read`, `wait` |
| Mouse and keyboard | `click`, `move`, `drag`, `scroll`, `type`, `key` |
| Apps and terminal | `app_list`, `app_open`, `app_quit`, `shell` |
| Chat | `chat_say`, `chat_ask`, `chat_wait`, `chat_box` |
| Notes | `notes_search`, `notes_read`, `notes_write` |

## Policy

By default the app asks before it uses an app for the first time and before every command. The rules live in `~/Library/Application Support/UseComputer/policy.json` and apply at once:

```json
{
  "defaultApp": "ask",
  "apps": { "com.apple.Safari": "allow", "com.apple.mail": "deny" },
  "shell": "ask"
}
```

| Key | Value | Default |
|---|---|---|
| `defaultApp` | `allow`, `ask` or `deny` for apps without their own rule | `ask` |
| `apps` | a rule per bundle id | none |
| `shell` | `allow`, `ask` or `deny` | `ask` |
| `skills` | `false` turns skills off. They are also off when `shell` is `deny` | `true` |
| `fullAccess` | `true` starts every chat with your MCP servers, skills and files | `false` |
| `permissionDialogs` | `allow`, `ask` or `deny` for clicking macOS "X wants to access Y" dialogs | `ask` |
| `auditTypedText` | keep typed text in the audit log | `false` |
| `auditRetentionDays` | days to keep the audit log | `90` |
| `maxScreenshotEdge` | long edge of a screenshot in pixels | `1440` |
| `agentModel` | model for the chat box | `opus` |
| `claudePath` | path of `claude`, if it is not in a usual place | none |
| `installClaude` | install Claude Code at the start if it is missing | `true` |
| `notesFolder` | where Claude keeps its own notes | next to the policy |
| `notesVault` | a folder of Markdown notes it may read, such as an Obsidian vault | none |

- **Skills.** What your Claude Code settings already allow runs without a question. For everything else `shell` decides: `allow` runs it, `ask` shows a card in the chat box. If a hook asks for approval, you always get the card.
- **Company rules.** An administrator can put the same file at `/Library/Application Support/UseComputer/policy.json`. Its values win over the user's.
- **Work without asking.** "Sormadan çalış" in the settings menu allows every app and command.
- **Permission dialogs.** "İzin pencerelerine bas" lets Claude click Allow when the task needs that access. This includes dialogs about UseComputer itself.
- **Always closed.** No setting lets Claude use password managers or macOS password windows, and they are left out of screenshots. Claude may open, see, read and quit the Claude desktop app, but it cannot click or type there. Otherwise it could approve its own requests.
- **Password fields.** Typing is refused while one is active.
- **Broken file.** If the policy cannot be read, everything is denied.

The ring in the chat box shows how full the chat's context is. Point at it for the numbers. It turns orange at 80%. It covers the built-in Claude only, because outside sessions do not report theirs.

The ring next to the send button shows how much of your Claude plan's 5-hour limit is used. Point at it for the weekly limit and the reset times. It is read every five minutes and costs no quota.

Claude can shrink or hide the chat box while it works, for example during full-screen video. The box returns when the task ends or Claude has a question. Esc still stops it.

The crossed-out eye hides the box at once. It comes back from the menu bar, or when you open UseComputer again.

The settings menu opens from the gear in the chat box and from the menu bar.

## Notes

Claude saves what it learns about your apps as short Markdown files, and looks there before the next task. It writes only into `notesFolder`. With `notesVault` it can also search and read your own notes. If the folder is in Documents, macOS asks once for access.

## Privacy

- Notes that Claude reads are sent to the model you use.
- UseComputer never writes screenshots to disk. They go from memory to the model you use.
- The chat box keeps no session history, except for skills and full access: those sessions are saved like any other Claude Code session. An outside Claude Code session does store the pictures it receives, in its own history.
- Every tool call adds one line to `~/Library/Application Support/UseComputer/audit/`. Commands are logged in full, typed text only by its length.

## Limits

- Any program that runs as your macOS user can connect to the local socket. With "work without asking" on, it can control the Mac too. See [SECURITY.md](SECURITY.md).
- It does not work while the screen is locked.
- You share one mouse and one keyboard with it. If you switch to another app, it waits until your hands are still, brings its app back and types there. It never clicks a spot that another app has covered.
- A model can misread a screen. Stay near the Mac for anything you cannot undo.
- The Mac app is not notarized, so macOS asks for one extra step the first time.

## Development

The Linux and Windows app is in [desktop](desktop/README.md). For the Mac app:

```bash
swift test
```

```bash
python3 scripts/mcp_client.py .build/debug/UseComputer screenshot '{}'
```

`scripts/build-dmg.sh` builds the disk image. `scripts/app_tour.py` opens the installed apps one by one and checks that each can be seen and read. The design is in [docs/design.md](docs/design.md).

## License

[MIT](LICENSE)
