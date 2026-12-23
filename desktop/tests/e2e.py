#!/usr/bin/env python3
"""Uses real programs through the built app, the way an MCP client does: e2e.py <usecomputer binary>
It needs a desktop of its own, because it types, clicks and closes windows. Pictures go to $SHOTS if that is set."""
import base64, json, os, pathlib, subprocess, sys, tempfile, time

WINDOWS = os.name == "nt"
EDITOR, CALCULATOR, OTHER = ("notepad", "calc", "charmap") if WINDOWS else ("mousepad", "gnome-calculator", os.environ.get("OTHER", "xterm"))
TEXT = "Merhaba Dünya ğüşıöç İĞÜŞÖÇ 42 €"
home = pathlib.Path(tempfile.mkdtemp(prefix="usecomputer-e2e-"))
policy = {"defaultApp": "allow", "shell": "allow", "apps": {OTHER: "deny"}}
(home / "policy.json").write_text(json.dumps(policy), encoding="utf-8")
environment = {**os.environ, "USECOMPUTER_HOME": str(home)}
results = []
sys.stdout.reconfigure(encoding="utf-8")

class Client:
    def __init__(self, binary):
        self.process = subprocess.Popen([binary, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=environment)
        self.count = 0
        self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "1"}})
    def request(self, method, params):
        self.count += 1
        self.process.stdin.write((json.dumps({"jsonrpc": "2.0", "id": self.count, "method": method, "params": params}) + "\n").encode())
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())["result"]
    def tool(self, tool_name, **arguments):
        result = self.request("tools/call", {"name": tool_name, "arguments": arguments})
        text = "\n".join(part["text"] for part in result["content"] if part["type"] == "text")
        images = [base64.b64decode(part["data"]) for part in result["content"] if part["type"] == "image"]
        if images and os.environ.get("SHOTS"):
            pathlib.Path(os.environ["SHOTS"], f"{self.count:02}-{tool_name}.jpg").write_bytes(images[0])
        print(f"   {tool_name} {'ERROR' if result['isError'] else 'ok'}: {text[:300]!r} {[len(i) for i in images] or ''}", flush=True)
        return result["isError"], text, images

def check(name, passed):
    results.append((name, bool(passed)))
    print(f"{'PASS' if passed else 'FAIL'}  {name}", flush=True)

def place(client, app, query):
    """Where a control is, from ui_read."""
    _, text, _ = client.tool("ui_read", app=app, query=query)
    for line in text.splitlines():
        if line.startswith("(") and "off screen" not in line:
            return [int(n) for n in line[1:line.index(")")].split(",")]

try:
    client = Client(sys.argv[1])
except json.JSONDecodeError:
    sys.exit(f"The app did not start: {[(f.name, f.read_text(errors='replace')) for f in home.glob('last-error.txt')]}")
check("20 tools", len(client.request("tools/list", {})["tools"]) == 20)
time.sleep(2)
failed, text, images = client.tool("screenshot")
check("screenshot", not failed and images and images[0][:2] == b"\xff\xd8" and len(images[0]) > 5000)

# An editor: open a file, type every kind of letter, save, read the file.
file = home / "deneme.txt"
file.write_text("", encoding="utf-8")
failed, text, _ = client.tool("app_open", name=EDITOR, target=str(file))
check("opens an app with a file", not failed and "is in front" in text)
editor = "Notepad" if WINDOWS else EDITOR
time.sleep(1.5)
failed, _, _ = client.tool("type", app=editor, text=TEXT)
check("types", not failed)
client.tool("key", app=editor, keys="ctrl+s")
time.sleep(1.5)
saved = file.read_text(encoding="utf-8-sig", errors="replace").strip()
print("   saved:", repr(saved))
check("the text arrived exactly", saved == TEXT)
failed, text, _ = client.tool("ui_read", app=editor, query="Merhaba")
check("reads the text back from the controls", not failed and "Merhaba" in text)
check("lists the app", "[front]" in client.tool("app_list")[1])

# A calculator: click its buttons, read the result.
failed, text, _ = client.tool("app_open", name=CALCULATOR)
calculator = text.split(" is in front")[0].split(" was opened")[0]
check("opens a second app", not failed and "is in front" in text)
time.sleep(1.5)
client.tool("key", app=calculator, keys="esc", screenshot=False)
client.tool("type", app=calculator, text="12*8=")
check("the calculator shows 96", "96" in client.tool("ui_read", app=calculator)[1])
client.tool("key", app=calculator, keys="esc")
spot = place(client, calculator, "7")
if spot:
    client.tool("click", x=spot[0], y=spot[1])
read = client.tool("ui_read", app=calculator, query="7")[1]
# On Linux the display is a text box. The button itself says 7 too, which proves nothing.
check("a click presses a button", spot and ("7" in read if WINDOWS else any(line.rstrip().removesuffix(" [focused]").endswith("= 7") for line in read.splitlines())))

# Guards.
failed, text, _ = client.tool("type", app=editor, text="x", screenshot=False)
check("typing to an app that is not in front is refused", failed and "nothing was typed" in text)
failed, text, _ = client.tool("app_open", name=OTHER)
check("a denied app stays closed", failed and "blocked by policy" in text)
failed, text, _ = client.tool("click", x=99999, y=5)
check("a click outside the picture is refused", failed)
client.tool("app_quit", name=calculator)
check("quits an app", calculator not in client.tool("app_list")[1])
second = Client(sys.argv[1])
check("a click without a look is refused", second.tool("click", x=5, y=5)[0])

# Everything else.
check("runs a command", "exit 0\nselam" in client.tool("shell", command="echo selam")[1].replace("\r", ""))
client.tool("notes_write", name="Deneme Notu", about="e2e", text="Kısayol ctrl+s")
check("keeps notes", "deneme-notu" in client.tool("notes_search", query="kısayol")[1])
for size in ["small", "hidden", "open"]:
    failed, _, _ = client.tool("chat_box", size=size)
    time.sleep(1)
    client.tool("screenshot")
check("the chat box moves", not failed)
check("a question times out politely", "No answer yet" in client.tool("chat_ask", question="Elma mı, armut mu?", options=["Elma", "Armut"], timeout=2)[1])
audit = "".join(f.read_text(encoding="utf-8") for f in (home / "audit").glob("*.jsonl"))
check("the audit log hides typed text", "ğüşıöç" not in audit and "characters>" in audit)
client.tool("app_quit", name=editor, force=True, screenshot=False)
# The bridge started the app, so nobody else ends it. Only this one: the user may have another open.
if WINDOWS: subprocess.run(["taskkill", "/F", "/IM", "usecomputer.exe"], capture_output=True)
for process in pathlib.Path("/proc").glob("[0-9]*"):
    try:
        ours = f"USECOMPUTER_HOME={home}".encode() in (process / "environ").read_bytes().split(b"\0")
        # An AppImage has a second process that serves its files and ends by itself.
        if ours and os.readlink(process / "exe").rpartition("/")[2] in ("usecomputer", "usecomputer-wayland"): os.kill(int(process.name), 15)
    except OSError: pass

wrong = [name for name, passed in results if not passed]
print(f"{len(results) - len(wrong)}/{len(results)} passed", wrong or "")
sys.exit(1 if wrong else 0)
