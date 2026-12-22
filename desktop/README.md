# usecomputer for Linux and Windows

The same chat box and the same 20 tools as the [Mac app](../README.md), in one Rust program for both systems.

## Install

You need [Claude Code](https://claude.com/claude-code) and one of these packages from the [releases](https://github.com/devrim-1283/usecomputer/releases). Neither installer needs administrator rights.

| System | Package |
|---|---|
| Linux, 64-bit Intel or AMD | `usecomputer-<version>-linux-x64.tar.gz` |
| Linux, 64-bit ARM | `usecomputer-<version>-linux-arm64.tar.gz` |
| Windows 10 or 11 | `usecomputer-<version>-windows-x64.zip` |

Linux, in the unpacked folder:

```bash
./install.sh
```

Windows, in PowerShell in the unpacked folder:

```powershell
powershell -ExecutionPolicy Bypass -File install.ps1
```

The installer copies the program, adds a menu entry and connects it to Claude Code. Then open **UseComputer** from the menu.

The Windows program is not signed. SmartScreen may warn about it the first time; "More info" shows the button to run it.

## What is different from the Mac

- **Linux needs an X11 session.** Wayland hides other apps from every program, so UseComputer refuses to start work there and says so. Many login screens offer "Xorg" behind a gear icon. Recent GNOME and Fedora versions no longer ship an X11 session.
- **Linux without a compositor** cannot see beneath the chat box. That part of the screenshot is gray.
- **Windows does not let normal programs click in windows that run as administrator**, or in the elevation dialog. You do those steps.
- **A hidden chat box** comes back when you open UseComputer again. There is no tray icon.
- **App names in the policy** are program names or window classes, such as `notepad` or `org.gnome.texteditor`. `app_list` shows them.
- **Password fields** are recognized only in apps that publish their controls. Terminals do not.
- **Shortcuts** use `ctrl`, `alt`, `shift` and `super`.
- There is no "permission dialogs" rule, because these systems have no such dialogs, and no ring that marks a click.

Rules, notes and the audit log are in `~/.local/share/usecomputer` on Linux and `%LOCALAPPDATA%\UseComputer` on Windows. An administrator can put a `policy.json` into `/etc/usecomputer` or `%ProgramData%\UseComputer`; its values win. The keys are the same as in the [main README](../README.md#policy).

## Development

```bash
cargo test && cargo build --release
```

The tests with real programs run on a virtual Linux desktop, so they do not touch yours:

```bash
docker build -f Dockerfile.test -t usecomputer-test . && docker run --rm --init -v "$PWD":/work usecomputer-test sh -c 'cargo build && tests/desktop.sh python3 tests/e2e.py /target/debug/usecomputer && tests/desktop.sh python3 tests/box.py /target/debug/usecomputer'
```

GitHub Actions runs the same tests on Linux, and `tests/e2e.py` with Notepad and Calculator on Windows. A tag such as `v0.2.0` builds the packages.
