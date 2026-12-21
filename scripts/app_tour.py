#!/usr/bin/env python3
"""Opens installed apps one by one, checks that UseComputer can bring each to the front, see it and read its controls,
then quits those that were not running. It clicks and types nothing and saves no pictures.
Usage: app_tour.py <UseComputer binary>"""
import base64, json, pathlib, subprocess, sys

FOLDERS = ["/Applications", "/System/Applications", "/System/Applications/Utilities"]
# Opening these changes something: network, camera, microphone, remote access, or a full-screen takeover.
SKIP = {"AmneziaWG", "Mullvad VPN", "ProtonVPN", "Docker", "Steam", "AnyDesk", "RustDesk", "Wispr Flow", "Raycast", "Stats",
        "Google Drive", "Google Docs", "Google Sheets", "Google Slides", "Token Monitor", "Xcode-27.1.0", "Apps",
        "Migration Assistant", "Boot Camp Assistant", "Mission Control", "Siri", "Time Machine", "Photo Booth", "FaceTime",
        "Phone", "Screenshot", "VoiceOver Utility", "iPhone Mirroring", "Magnifier"}
SEALED = {"Claude", "Passwords"}

process = subprocess.Popen([sys.argv[1], "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
counter = 0

def request(method, params):
    global counter
    counter += 1
    process.stdin.write(json.dumps({"jsonrpc": "2.0", "id": counter, "method": method, "params": params}) + "\n")
    process.stdin.flush()
    return json.loads(process.stdout.readline())["result"]

def tool(tool_name, **arguments):
    result = request("tools/call", {"name": tool_name, "arguments": arguments})
    text = "\n".join(part["text"] for part in result["content"] if part["type"] == "text")
    if "pressed Stop" in text:
        sys.exit("Stopped by the user.")
    image = sum(len(base64.b64decode(part["data"])) for part in result["content"] if part["type"] == "image")
    return result["isError"], text, image

def visit(path, running):
    name = path.stem
    failed, text, image = tool("app_open", name=name)
    if name in SEALED:
        return "OK" if failed and "blocked by policy" in text else "FAIL", "refused, as it should be"
    if failed:
        return "FAIL", text
    front = "is in front" in text
    _, controls, _ = tool("ui_read", app=name, limit=60)
    count = 0 if controls.startswith("No matching") else len(controls.splitlines())
    if path.name not in running:
        tool("app_quit", name=name, screenshot=False)
    state = "OK" if front and image and count else "WEAK"
    return state, f"front={front} controls={count} screenshot={image // 1024} KB"

request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "app-tour", "version": "1"}})
running = subprocess.run(["ps", "-axo", "comm"], capture_output=True, text=True).stdout
# Only main executables count. Widgets and helpers of a closed app also run from inside its bundle.
running = {line.split("/Contents/MacOS/")[0].split("/")[-1] for line in running.splitlines() if "/Contents/MacOS/" in line and ".appex" not in line}
apps = [path for folder in FOLDERS for path in sorted(pathlib.Path(folder).glob("*.app")) if path.stem not in SKIP]
tool("chat_say", text=f"{len(apps)} uygulamayı sırayla açıp kapatıyorum. Esc ile durdurabilirsin.")
totals = {}
for path in apps:
    state, note = visit(path, running)
    totals[state] = totals.get(state, 0) + 1
    print(f"{state:5}{path.stem}: {note}", flush=True)
tool("chat_say", text=f"Tur bitti: {totals}", done=True)
print(totals)
