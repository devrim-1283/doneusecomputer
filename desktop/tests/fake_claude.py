#!/usr/bin/env python3
"""Stands in for Claude Code in tests: speaks the same stream-json, needs no login, and does what the message says."""
import json, subprocess, sys

def say(message): print(json.dumps(message), flush=True)
def text(words): say({"type": "assistant", "parent_tool_use_id": None, "message": {"model": "fake", "content": [{"type": "text", "text": words}],
                      "usage": {"input_tokens": 60000, "output_tokens": 10}}})
def control(id, answer): say({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": answer}})
def ask(tool, given):
    say({"type": "control_request", "request_id": tool, "request": {"subtype": "can_use_tool", "tool_name": tool, "input": given}})
    return json.loads(sys.stdin.readline())["response"]["response"]

def use_computer():
    """Calls a tool through the bridge that the app put into the arguments."""
    server = json.loads(sys.argv[sys.argv.index("--mcp-config") + 1])["mcpServers"]["usecomputer"]
    bridge = subprocess.Popen([server["command"], *server["args"]], env=server["env"] | {"PATH": "/usr/bin:/bin"}, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    for number, (method, params) in enumerate([("initialize", {}), ("tools/call", {"name": "app_list", "arguments": {}})]):
        bridge.stdin.write(json.dumps({"jsonrpc": "2.0", "id": number, "method": method, "params": params}) + "\n"); bridge.stdin.flush()
        answer = json.loads(bridge.stdout.readline())
    return answer["result"]["content"][0]["text"]

def turn(words):
    if words.startswith("/"):
        for event in ["SessionStart", "SessionStart", "UserPromptSubmit"]: say({"type": "system", "subtype": "hook_started", "hook_event": event})
        fruit = ask("AskUserQuestion", {"questions": [{"question": "Elma mı, armut mu?", "options": [{"label": "Elma"}, {"label": "Armut"}]}]})
        allowed = ask("Bash", {"command": "echo selam"})
        text(f"{words} bitti. Seçim: {list(fruit['updatedInput']['answers'].values())[0]}. Komut: {allowed['behavior']}.")
    else:
        text(f"Şunu yazdın: {words}. Açık: {use_computer().splitlines()[0]}")
    say({"type": "result", "subtype": "success", "is_error": False, "modelUsage": {"fake": {"contextWindow": 200000}}})

for line in sys.stdin:
    message = json.loads(line)
    kind = message.get("request", {}).get("subtype")
    if kind == "initialize":
        control(message["request_id"], {"commands": [{"name": "gunaydin", "description": "Sabah brifingi"}, {"name": "blog", "description": "Blogları tarar"}]})
    elif kind == "get_usage":
        control(message["request_id"], {"rate_limits": {"five_hour": {"utilization": 40, "resets_at": "2099-01-01T00:00:00Z"}, "seven_day": {"utilization": 93, "resets_at": "2099-01-01T00:00:00Z"}}})
    elif message["type"] == "user":
        turn(message["message"]["content"])
