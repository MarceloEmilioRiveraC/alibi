"""Comes into Alibi like another program would: `alibi mcp` over standard input and output.

python tools/visit.py path/to/alibi.exe data-folder [--name codex-mcp-client] tool '{"json": "arguments"}' ...
"""

import json
import subprocess
import sys

args = sys.argv[1:]
name = "tester"
if "--name" in args:
    at = args.index("--name")
    name = args[at + 1]
    del args[at : at + 2]
exe, data, *calls = args
alibi = subprocess.Popen(
    [exe, "mcp", "--data", data], stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8"
)


def say(message):
    alibi.stdin.write(json.dumps({"jsonrpc": "2.0", **message}) + "\n")
    alibi.stdin.flush()


def ask(number, method, params):
    say({"id": number, "method": method, "params": params})
    while True:
        line = alibi.stdout.readline()
        if not line:
            sys.exit("it closed without an answer")
        answer = json.loads(line)
        if answer.get("id") == number:
            return answer.get("result") or answer


hello = {
    "protocolVersion": "2025-06-18",
    "capabilities": {},
    "clientInfo": {"name": name, "version": "1"},
}
print("server:", ask(1, "initialize", hello)["serverInfo"]["name"])
say({"method": "notifications/initialized"})
if not calls:
    print("tools:", ", ".join(t["name"] for t in ask(2, "tools/list", {})["tools"]))
for number, (tool, arguments) in enumerate(zip(calls[::2], calls[1::2]), 3):
    result = ask(number, "tools/call", {"name": tool, "arguments": json.loads(arguments)})
    print(f"\n== {tool}{' (refused)' if result.get('isError') else ''}")
    for part in result.get("content", [result]):
        text = part.get("text")
        print(text if text is not None else f"[{part.get('mimeType')}, {len(part.get('data', ''))} letters]")
alibi.stdin.close()
sys.exit(alibi.wait(10))
