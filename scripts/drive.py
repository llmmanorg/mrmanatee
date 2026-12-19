#!/usr/bin/env python3
"""Drives the web UI in a browser started with --remote-debugging-port, for the
demo recording. It uses the browser's DevTools protocol to read the page and
to click and type in it, the way a person at the keyboard would.

  drive.py click <id>              click an element (scrolled into view first)
  drive.py type <id> <text>        put text in an input, as typing does
  drive.py text <id>               print an element's text
  drive.py wait <id> <text> [s]    wait until the element's text ends with <text>
  drive.py chip <phrase>           press a wake phrase preset in the settings
  drive.py submit <id>             submit a form
  drive.py eval <javascript>       print the value of an expression
"""
import json
import sys
import time
import urllib.request

import websocket

PORT = 9222


def connect():
    for _ in range(100):
        try:
            tabs = json.load(urllib.request.urlopen(f"http://127.0.0.1:{PORT}/json"))
            page = next(t for t in tabs if t["type"] == "page")
            return websocket.create_connection(page["webSocketDebuggerUrl"], timeout=20)
        except Exception:
            time.sleep(0.3)
    sys.exit("no browser page found")


def evaluate(ws, expression):
    ws.send(json.dumps({"id": 1, "method": "Runtime.evaluate",
                        "params": {"expression": expression, "returnByValue": True}}))
    while True:
        msg = json.loads(ws.recv())
        if msg.get("id") == 1:
            if "exceptionDetails" in msg.get("result", {}):
                sys.exit("page error: " + json.dumps(msg["result"]["exceptionDetails"])[:300])
            return msg["result"]["result"].get("value")


def main():
    cmd, args = sys.argv[1], sys.argv[2:]
    ws = connect()
    if cmd == "click":
        evaluate(ws, f"(()=>{{const e=document.getElementById({json.dumps(args[0])});"
                     "e.scrollIntoView({block:'center'});e.click();})()")
    elif cmd == "chip":
        evaluate(ws, f"(()=>{{const e=[...document.querySelectorAll('.chip')].find(b=>b.dataset.phrase==={json.dumps(args[0])});"
                     "e.scrollIntoView({block:'center'});e.click();})()")
    elif cmd == "type":
        evaluate(ws, f"(()=>{{const e=document.getElementById({json.dumps(args[0])});"
                     f"e.value={json.dumps(args[1])};e.dispatchEvent(new Event('input',{{bubbles:true}}));}})()")
    elif cmd == "submit":
        evaluate(ws, f"document.getElementById({json.dumps(args[0])}).requestSubmit()")
    elif cmd == "eval":
        print(evaluate(ws, args[0]))
    elif cmd == "text":
        print(evaluate(ws, f"document.getElementById({json.dumps(args[0])}).textContent"))
    elif cmd == "wait":
        limit = float(args[2]) if len(args) > 2 else 30
        end = time.time() + limit
        while time.time() < end:
            text = evaluate(ws, f"document.getElementById({json.dumps(args[0])}).textContent") or ""
            if text.endswith(args[1]):
                return
            time.sleep(0.1)
        sys.exit(f"timed out waiting for {args[0]} = {args[1]!r}, last {text!r}")
    else:
        sys.exit("unknown command")


main()
