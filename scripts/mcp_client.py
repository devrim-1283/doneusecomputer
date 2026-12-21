#!/usr/bin/env python3
"""Minimal MCP client for manual tests: mcp_client.py <binary> '<tool>' '<json args>' [...more pairs]"""
import base64, json, os, subprocess, sys

binary, calls = sys.argv[1], sys.argv[2:]
process = subprocess.Popen([binary, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

def request(number, method, params):
    process.stdin.write(json.dumps({"jsonrpc": "2.0", "id": number, "method": method, "params": params}) + "\n")
    process.stdin.flush()
    return json.loads(process.stdout.readline())

start = request(0, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test-client", "version": "1"}})
print(start["result"]["serverInfo"], len(request(1, "tools/list", {})["result"]["tools"]), "tools")
folder = os.environ.get("SHOTS", ".")
for index in range(0, len(calls), 2):
    reply = request(index + 2, "tools/call", {"name": calls[index], "arguments": json.loads(calls[index + 1])})
    result = reply.get("result", reply)
    print(f"## {calls[index]} isError={result.get('isError')}")
    for part in result.get("content", []):
        if part["type"] == "image":
            path = os.path.join(folder, f"shot-{index // 2}.jpg")
            open(path, "wb").write(base64.b64decode(part["data"]))
            print("image:", path)
        else:
            print(part["text"])
process.stdin.close()
