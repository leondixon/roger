#!/usr/bin/env python3
import http.client, json, os, socket, sys, threading, time
from urllib.parse import urlparse

control = os.environ["CONTROL_DIR"]
lock = threading.Lock()
cancelled = threading.Event()
servers = []


def send(msg):
    with lock:
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", **msg}) + "\n")
        sys.stdout.flush()


def update(sid, body):
    send({"method": "session/update", "params": {"sessionId": sid, "update": body}})


def write(name, value):
    path = os.path.join(control, name)
    with open(path + ".tmp", "w") as f:
        json.dump(value, f)
    os.rename(path + ".tmp", path)


def call(step, n):
    server = next(s for s in servers if step["server"] in s["url"])
    url = urlparse(server["url"])
    headers = {h["name"]: h["value"] for h in server.get("headers", [])}
    headers["Content-Type"] = "application/json"
    headers["Accept"] = "application/json, text/event-stream"
    conn = http.client.HTTPConnection(url.hostname, url.port)
    body = {"jsonrpc": "2.0", "id": n, "method": "tools/call",
            "params": {"name": step["tool"], "arguments": step["args"]}}
    done = threading.Event()

    def watch():
        while not done.is_set():
            if os.path.exists(os.path.join(control, f"{n}.drop")):
                conn.sock.shutdown(socket.SHUT_RDWR)
                return
            time.sleep(0.02)

    try:
        target = url.path + (f"?{url.query}" if url.query else "")
        conn.request("POST", target, json.dumps(body), headers)
        write(f"{n}.sent", True)
        threading.Thread(target=watch, daemon=True).start()
        resp = conn.getresponse()
        return {"status": resp.status, "body": resp.read().decode()}
    except Exception as e:
        return {"status": 0, "body": str(e)}
    finally:
        done.set()


def turn(mid, sid):
    cancelled.clear()
    n = 1
    while os.path.exists(os.path.join(control, f"{n}.out")):
        n += 1
    write("started", n)
    while True:
        if cancelled.is_set():
            write("cancelled", True)
            return send({"id": mid, "result": {"stopReason": "cancelled"}})
        path = os.path.join(control, f"{n}.step")
        if not os.path.exists(path):
            time.sleep(0.02)
            continue
        step = json.load(open(path))
        if step["do"] == "say":
            update(sid, {"sessionUpdate": "agent_message_chunk",
                         "content": {"type": "text", "text": step["text"]}})
            write(f"{n}.out", True)
        elif step["do"] == "work":
            for i in range(step["count"]):
                update(sid, {"sessionUpdate": "tool_call", "toolCallId": f"tc-{n}-{i}",
                             "title": "big", "kind": "execute", "status": "completed",
                             "rawOutput": {"text": "x" * step["size"]}})
            write(f"{n}.out", True)
        elif step["do"] == "call":
            tc_id = f"tc-call-{n}"
            update(sid, {"sessionUpdate": "tool_call", "toolCallId": tc_id,
                         "title": step["tool"], "kind": "other", "status": "in_progress"})
            result = call(step, n)
            update(sid, {"sessionUpdate": "tool_call_update", "toolCallId": tc_id,
                         "status": "completed"})
            write(f"{n}.out", result)
        elif step["do"] == "end":
            write(f"{n}.out", True)
            return send({"id": mid, "result": {"stopReason": "end_turn"}})
        n += 1


for line in sys.stdin:
    msg = json.loads(line)
    mid, method, params = msg.get("id"), msg.get("method"), msg.get("params") or {}
    if method == "initialize":
        send({"id": mid, "result": {"protocolVersion": 1, "agentCapabilities": {
            "loadSession": True, "mcpCapabilities": {"http": True}}}})
    elif method in ("session/new", "session/load"):
        servers = params.get("mcpServers") or []
        send({"id": mid, "result": {"sessionId": "sess-link"}})
    elif method == "session/prompt":
        threading.Thread(target=turn, args=(mid, params["sessionId"]), daemon=True).start()
    elif method == "session/cancel":
        cancelled.set()
    elif mid is not None:
        send({"id": mid, "result": {}})
