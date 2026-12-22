#!/usr/bin/env python3
"""Uses the chat box like a person, with mouse and keyboard, on a Linux test desktop: box.py <usecomputer binary>
fake_claude.py answers, so no login is needed. Pictures go to $SHOTS."""
import base64, glob, json, os, pathlib, subprocess, sys, tempfile, time

here = pathlib.Path(__file__).parent
home = pathlib.Path(tempfile.mkdtemp(prefix="usecomputer-box-"))
(home / "policy.json").write_text(json.dumps({"defaultApp": "allow", "shell": "ask", "claudePath": str(here.resolve() / "fake_claude.py")}))
shots = pathlib.Path(os.environ.get("SHOTS", home))
page = home / "page.txt"
page.write_text("")
editor = subprocess.Popen(["mousepad", str(page)], stderr=subprocess.DEVNULL)
time.sleep(2)
app = subprocess.Popen([sys.argv[1]], env={**os.environ, "USECOMPUTER_HOME": str(home)})
results = []

def run(*command): return subprocess.run(command, capture_output=True, text=True).stdout.strip()
def box():
    """x, y, width, height of the chat box, or None while it is hidden."""
    window = run("xdotool", "search", "--onlyvisible", "--name", "^UseComputer$").splitlines()
    if not window: return None
    place = dict(line.split("=") for line in run("xdotool", "getwindowgeometry", "--shell", window[-1]).splitlines())
    return [int(place[key]) for key in ("X", "Y", "WIDTH", "HEIGHT")]
def picture(name): run("import", "-window", "root", str(shots / f"box-{name}.png"))
def click(from_right, from_bottom=None, from_top=None):
    x, y, width, height = box()
    run("xdotool", "mousemove", str(x + width - from_right), str(y + height - from_bottom if from_top is None else y + from_top), "click", "1")
    time.sleep(0.6)
def write(text):
    click(200, 32)
    run("xdotool", "type", "--delay", "25", text); time.sleep(0.6)
def press(*keys): run("xdotool", "key", *keys); time.sleep(0.6)
def check(name, passed): results.append((name, bool(passed))); print(f"{'PASS' if passed else 'FAIL'}  {name}", flush=True)
def audit(): return "".join(open(f).read() for f in glob.glob(str(home / "audit/*.jsonl")))

time.sleep(4)
picture("1-start")
x, y, width, height = box()
print('   ', box())
check("sits in the top right corner", 1440 - 40 < x + width <= 1440 and y < 60 and width == 340)
write("selam"); press("Return"); time.sleep(3); picture("2-chat")
check("the built-in Claude answered through the bridge", '"built-in agent"' in audit())
write("/gu"); picture("3-suggest")
press("Tab"); picture("4-command"); press("Return"); time.sleep(1.5); picture("5-question")
check("the box grew and kept its corner", box()[3] > height + 40 and abs(box()[0] + box()[2] - x - width) < 3)
check("the skill started", "/gunaydin" in audit())
write("Armut"); press("Return"); time.sleep(1); picture("6-approval")
before = audit()
click(287, 66 + 14); time.sleep(1); picture("7-done")
check("the approval button works", audit() != before and '"skill"' in audit())
click(82, from_top=26); time.sleep(0.5); hidden = box() is None; picture("14-hidden")
subprocess.run([sys.argv[1]], env={**os.environ, "USECOMPUTER_HOME": str(home)}, timeout=5); time.sleep(1.5)
check("hides at once and comes back when the app is opened again", hidden and box() == [x, y, *box()[2:]])
click(26, from_top=26); picture("8-small")
check("gets small", box()[2] == 250 and box()[3] < 80)
click(26, from_top=26)
def point(from_right, from_bottom=None, from_top=None):
    x, y, width, height = box()
    run("xdotool", "mousemove", str(x + width - from_right), str(y + height - from_bottom if from_top is None else y + from_top)); time.sleep(0.8)
def pixels(): return subprocess.run(["import", "-window", "root", "rgb:-"], capture_output=True).stdout
point(170, 32); plain, before = box(), pixels()
point(28, 32); picture("9-limits")
check("the limits lie over the box while the mouse is on the ring", box() == plain and pixels() != before)
point(170, 32); time.sleep(0.4)
check("and go with it", pixels() == before)
point(110, from_top=26); picture("9-context"); same = box() == plain and pixels() != before
point(170, from_top=80); check("the mouse can move onto the context card", pixels() != before and same)
point(170, 32); time.sleep(0.4)
click(54, from_top=26); picture("10-settings"); click(54, from_top=26)
# The agent sees and clicks what is beneath the box.
def tool(name, **arguments):
    calls = [{"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "beneath"}}}, {"id": 2, "method": "tools/call", "params": {"name": "screenshot", "arguments": {}}},
             {"id": 3, "method": "tools/call", "params": {"name": name, "arguments": arguments}}]
    client = subprocess.Popen([sys.argv[1], "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env={**os.environ, "USECOMPUTER_HOME": str(home)})
    for call in calls:
        client.stdin.write(json.dumps({"jsonrpc": "2.0", **call}) + "\n"); client.stdin.flush()
        answer = json.loads(client.stdout.readline())["result"]
    client.stdin.close()
    return answer
window = run("xdotool", "search", "--onlyvisible", "--class", "mousepad").splitlines()[-1]
run("xdotool", "windowactivate", "--sync", window, "windowmove", window, "0", "0", "windowsize", window, "1430", "850"); time.sleep(0.6)
for _ in range(8):
    run("xdotool", "type", "--delay", "4", "satir" * 28); run("xdotool", "key", "Return")
time.sleep(0.6)
x, y, width, height = box()
answer = tool("click", x=x + 150, y=y + 90)
beneath = [part for part in answer["content"] if part["type"] == "image"][0]["data"]
(shots / "box-12-beneath.jpg").write_bytes(base64.b64decode(beneath))
run("xdotool", "type", "TIK"); run("xdotool", "key", "ctrl+s"); time.sleep(1)
text = page.read_text()
check("a click reaches the app beneath the box", not answer["isError"] and "TIK" in text and "TIK" in text[:text.rindex("satir")])
finish_box = box()
check("the box is still there", finish_box == [x, y, width, height])
write("/new"); picture("13-typed"); press("Return"); time.sleep(1); picture("11-new")
check("starts a new chat", box()[3] < 260)
short = box()[3]
click(200, 32); run("xdotool", "type", "--delay", "8", "uzun bir istek yaziyorum " * 40); time.sleep(1); picture("15-long")
long = box()
check("a long prompt scrolls inside the field and does not push the box off the screen", 30 < long[3] - short < 100 and long[2] == 340)
press("ctrl+a"); press("ctrl+x"); emptied = box()[3]; press("ctrl+v")
check("cut and paste work in the field", emptied == short and box() == long)
press("Return"); time.sleep(3); picture("16-long-sent")
check("the sent prompt wraps in its bubble and the field is small again", 330 < box()[3] < 480 and box()[2] == 340)
write("/new"); press("Return"); time.sleep(1)
write("yazdigim kaybolmasin")
second = subprocess.run([sys.argv[1]], env={**os.environ, "USECOMPUTER_HOME": str(home)}, timeout=5)
check("a second start only shows the running one", second.returncode == 0 and app.poll() is None)
app.terminate(); editor.terminate()
wrong = [name for name, passed in results if not passed]
print(f"{len(results) - len(wrong)}/{len(results)} passed", wrong or "")
sys.exit(1 if wrong else 0)
