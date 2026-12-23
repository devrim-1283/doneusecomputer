#!/usr/bin/env python3
"""What only the Wayland build does: tests/hyprland.sh <usecomputer binary> python3 tests/wayland.py <usecomputer binary>
Clicks beneath the box, the order of windows, Esc, who has the keyboard, the clipboard and dragging. ANIMATIONS=1 switches those of Hyprland on."""
import json, os, pathlib, subprocess, sys, tempfile, time

home = pathlib.Path(tempfile.mkdtemp(prefix="usecomputer-wayland-"))
(home / "policy.json").write_text(json.dumps({"defaultApp": "allow", "shell": "allow"}))
environment = {**os.environ, "USECOMPUTER_HOME": str(home), "USECOMPUTER_DEBUG": "1"}
page, clicks, log = home / "page.txt", home / "clicks.txt", home / "debug.txt"
page.write_text("")
results = []

def run(*command): return subprocess.run(command, capture_output=True, text=True).stdout
def check(name, passed): results.append((name, bool(passed))); print(f"{'PASS' if passed else 'FAIL'}  {name}", flush=True)
def box(): return [int(line.split("=")[1]) for line in run("xdotool", "getwindowgeometry").splitlines()]
def keys(*names): run("xdotool", "key", *names); time.sleep(0.3)
def write(text): run("xdotool", "type", text); time.sleep(0.3)
def click_field(): x, y, width, height = box(); run("xdotool", "mousemove", str(x + width - 200), str(y + height - 32), "click", "1"); time.sleep(0.5)
def saved(): keys("ctrl+s"); time.sleep(0.4); return page.read_text()
def escapes(): return log.read_text().count("wayland] Esc\n")
def terminal(name, command="sleep 60"):
    subprocess.Popen(["kitty", "-o", "confirm_os_window_close=0", "--class", name, "sh", "-c", command], stderr=subprocess.DEVNULL); time.sleep(1.5)

if os.environ.get("ANIMATIONS"): run("hyprctl", "eval", "hl.config({animations={enabled=true}})")
app = subprocess.Popen([sys.argv[1]], env=environment, stderr=open(log, "w")); time.sleep(3)
client = subprocess.Popen([sys.argv[1], "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=environment)
def ask(method, params):
    client.stdin.write(json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}) + "\n"); client.stdin.flush()
    return json.loads(client.stdout.readline())["result"]
def tool(tool_name, **arguments):
    result = ask("tools/call", {"name": tool_name, "arguments": arguments})
    text = "\n".join(part["text"] for part in result["content"] if part["type"] == "text")
    if result["isError"]: print("   ", tool_name, repr(text[:200]))
    return result["isError"], text
ask("initialize", {"clientInfo": {"name": "wayland"}})

# Windows beneath the box and beneath each other. The first one writes down the clicks it gets.
x, y, width, height = box()
rule = f"float=true,size={{500,400}},move={{{x - 300},20}}"
run("hyprctl", "eval", f'hl.window_rule({{name="test",match={{class="^(first|second)$"}},{rule}}})')
terminal("first", f"printf '\\033[?1000h\\033[?1006h'; stty raw -echo; cat > {clicks}")
def click(at_x, at_y): tool("screenshot"); return tool("click", x=at_x, y=at_y, screenshot=False)
failed, _ = click(x + 90, y + 80); time.sleep(0.3)
check("a click reaches the app beneath the box", not failed and b"<0;" in clicks.read_bytes())
terminal("second")
check("a click on windows whose order is clear works", not click(x - 200, 300)[0])
run("hyprctl", "eval", "hl.config({input={follow_mouse=0}})")
run("hyprctl", "dispatch", 'hl.dsp.window.alter_zorder({mode="top",window="class:^first$"})'); time.sleep(0.3)
failed, text = click(x - 200, 300)
check("a click on windows whose order is unclear is refused", failed and "unclear" in text)
tool("app_open", name="first", screenshot=False)
check("app_open makes the order clear", not click(x - 200, 300)[0])

before = escapes(); tool("key", app="first", keys="esc", screenshot=False)
check("the agent's own Esc does not stop it", escapes() == before and not tool("screenshot")[0])

# The keyboard and the clipboard.
run("hyprctl", "eval", "hl.config({input={follow_mouse=1}})")
for name in ("first", "second"): run("hyprctl", "dispatch", f'hl.dsp.window.close({{window="class:^{name}$"}})')
subprocess.Popen(["mousepad", str(page)], stderr=subprocess.DEVNULL); time.sleep(2)
tool("screenshot"); click_field(); write("benim yazim")
failed, _ = tool("type", app="mousepad", text="AJAN ğş", screenshot=False)
check("the agent types into the app although the box had the keyboard", not failed and saved() == "AJAN ğş")
click_field(); keys("ctrl+a", "ctrl+c"); tool("app_open", name="mousepad", screenshot=False); keys("ctrl+v")
check("copies from the box into an app", saved() == "AJAN ğşbenim yazim")
keys("ctrl+a", "ctrl+c"); click_field(); keys("ctrl+a", "ctrl+v", "ctrl+a", "ctrl+x")
tool("app_open", name="mousepad", screenshot=False); keys("ctrl+a"); write("-"); keys("ctrl+v")
check("pastes from an app into the box", saved() == "-AJAN ğşbenim yazim")

# Dragging.
def drag(*spots): run("xdotool", "drag", *map(str, spots)); time.sleep(1)
x, y, width, height = box(); drag(x + 90, y + 26, x - 210, y + 226); moved = box()
check("dragging moves the box with the mouse", abs(moved[0] - x + 300) <= 2 and abs(moved[1] - y - 200) <= 2)
click_field(); keys("ctrl+a"); write("secim"); x, y, width, height = box()
drag(x + width - 200, y + height - 32, x + 18, y + height - 32); write("Z"); keys("ctrl+a", "ctrl+c")
check("dragging in the field selects text", run("wl-paste", "-n") == "Z" and box()[:2] == moved[:2])
drag(moved[0] + 90, moved[1] + 26, 5, 5); edge = box()
check("the box stays on the screen", 0 <= edge[0] <= 5 and 0 <= edge[1] <= 5)
tool("chat_box", size="hidden", screenshot=False); time.sleep(0.5); hidden = not run("xdotool", "search", "--name", "^UseComputer$").strip()
tool("chat_box", size="open", screenshot=False); time.sleep(0.5)
check("hides and comes back in the same place", hidden and box()[:2] == edge[:2])

# Esc stops everything, and reading the config again resets the screen of this test, so both come last.
before = escapes(); keys("Escape"); check("Esc of the user stops the agent", escapes() == before + 1)
run("hyprctl", "reload"); time.sleep(1.2); keys("Escape")
check("also after Hyprland has read its config again", escapes() == before + 2)
app.terminate()
wrong = [name for name, passed in results if not passed]
print(f"{len(results) - len(wrong)}/{len(results)} passed", wrong or "")
sys.exit(1 if wrong else 0)
