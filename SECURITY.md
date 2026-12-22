# Security

UseComputer can see the screen and control the mouse, the keyboard and the terminal. Treat it like a person who sits at your Mac.

## What protects you

- The app enforces the policy. The model cannot change or skip it.
- Password managers, macOS password windows and the Claude desktop app are closed in the code. The Claude app can be opened, seen, read and quit, but not clicked or typed in.
- A physical Esc stops everything.
- Only processes of the same macOS user can connect to the socket.
- Every call is in the audit log.

## What does not

- **Prompt injection.** A web page or a message can contain text that tries to give Claude orders. Claude is told to ignore it, but no model does so every time. Keep `ask` on when it works with content from strangers.
- **Other programs of the same user.** They can connect to the socket and act within the policy. With "work without asking" on, that means everything except the closed apps.
- **Permission dialogs.** With `"permissionDialogs": "allow"`, Claude can give apps access to your files, camera or microphone. Only the instructions limit it to what the task needs.
- **Skills.** A skill started with `/name` has the full power of Claude Code: files, commands and connectors, under your own Claude Code permission rules. With `fullAccess` on, every chat in the box has this power. Set `skills` to `false` where the chat box should only use apps.
- **Notes.** Claude can read everything in `notesVault`. Do not keep passwords there.
- **Terminal apps.** If you allow one, commands typed there are not asked about, even with `"shell": "ask"`.
- **Claude Code's installer.** If Claude Code is missing, UseComputer downloads and runs `https://claude.ai/install.sh` or `install.ps1` as your user. `"installClaude": false` prevents this.

## Report a problem

Please use [a private security advisory](https://github.com/devrim-1283/doneusecomputer/security/advisories/new), not a public issue.
