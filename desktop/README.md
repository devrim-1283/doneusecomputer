# usecomputer for Linux and Windows

The same chat box and the same 20 tools as the [Mac app](../README.md), in one Rust program for both systems.

## Install

Take one of these from the [releases](https://github.com/devrim-1283/doneusecomputer/releases). The `.msi` and `.deb` install for all users and need an administrator. The other packages install for you alone.

| System | Installer | Without administrator rights |
|---|---|---|
| Windows 10 or 11 | `windows-x64.msi` | `windows-x64.zip` |
| Debian 12, Ubuntu 22.04 or later, Intel or AMD | `linux-x64.deb` | `linux-x64.tar.gz` |
| The same on 64-bit ARM | `linux-arm64.deb` | `linux-arm64.tar.gz` |

On Windows open the `.msi`. On Linux:

```bash
sudo apt install ./usecomputer-*.deb
```

From the unpacked `.tar.gz` or `.zip`, run `./install.sh` or, in PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File install.ps1
```

Then open **UseComputer** from the menu. If [Claude Code](https://claude.com/claude-code) is missing, UseComputer installs it for your user with Anthropic's own installer. It also connects itself to Claude Code and offers to open the sign-in page.

The Windows program is not signed. SmartScreen may warn about it the first time; "More info" shows the button to run it.

### Many computers

```powershell
msiexec /i usecomputer-<version>-windows-x64.msi /qn /norestart
```

A newer version replaces the old one. Claude Code belongs to each user, so it is installed when that user first opens UseComputer. `usecomputer setup` does the same without a window, for a logon script. To keep UseComputer from installing it, set `"installClaude": false` in the administrator's `policy.json` (see below).

### Uninstall

Remove UseComputer in the Windows settings, or with `sudo apt remove usecomputer`. Then run `claude mcp remove --scope user usecomputer`. Claude Code itself stays.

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

`USECOMPUTER_DEBUG=1 usecomputer` prints what the Linux platform layer does to stderr: captures, focus, key borrowing, Esc. It leaves out typed text, window titles and opened files.

The tests with real programs run on a virtual Linux desktop, so they do not touch yours:

```bash
docker build -f Dockerfile.test -t usecomputer-test . && docker run --rm --init -v "$PWD":/work usecomputer-test sh -c 'cargo build && tests/desktop.sh python3 tests/e2e.py /target/debug/usecomputer && tests/desktop.sh python3 tests/box.py /target/debug/usecomputer'
```

### Wayland (Hyprland, in progress)

A separate build runs on Hyprland instead of X11. The chat box is a layer surface there, like a panel, and needs neither XWayland nor a graphics driver.

```bash
cargo build --release --features wayland
```

If Hyprland enforces permissions, allow that binary to use `screencopy`. The tests open a Hyprland window of their own inside your session:

```bash
tests/hyprland.sh target/release/usecomputer python3 tests/e2e.py target/release/usecomputer
```

GitHub Actions runs the same tests on Linux, and `tests/e2e.py` with Notepad and Calculator on Windows. It also installs, starts and removes every package. A tag such as `v0.3.0` attaches them to a release.
