#!/usr/bin/env python3
"""End-to-end smoke test against a running server (default http://127.0.0.1:3000).

Plays real rounds over WebSockets:
  * public room: two players join by matchmaking, one chases coins, one idles,
    a third joins mid-race and must spectate
  * private room: a registered host creates it, a guest joins by code, host starts
Then checks the reveal, the persisted ledger and the global numbers.

Needs: pip install websockets
"""

import asyncio
import http.cookiejar
import json
import math
import sys
import urllib.request

import websockets

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:3000"
WS = BASE.replace("http", "ws", 1)


class Client:
    def __init__(self, label):
        self.label = label
        self.jar = http.cookiejar.CookieJar()
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.jar))

    def call(self, method, path, body=None):
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(BASE + path, data=data, method=method)
        if data:
            req.add_header("content-type", "application/json")
        try:
            with self.opener.open(req) as resp:
                text = resp.read().decode()
                return resp.status, json.loads(text) if text else None
        except urllib.error.HTTPError as e:
            return e.code, json.loads(e.read().decode() or "null")

    def cookie(self):
        return "; ".join(f"{c.name}={c.value}" for c in self.jar)


async def play(client, room=None, chase=True, answer="skill", start=False, start_delay=0.5, delay=0.0,
               max_secs=110):
    """Join, play one round, answer, return (welcome, round_start, reveal rows)."""
    await asyncio.sleep(delay)
    url = f"{WS}/ws" + (f"?room={room}" if room else "")
    welcome = round_start = None
    me = None
    loop = asyncio.get_running_loop()
    deadline = loop.time() + max_secs
    async with websockets.connect(url, additional_headers={"Cookie": client.cookie()}, origin=BASE, proxy=None) as ws:
        while loop.time() < deadline:
            msg = json.loads(await asyncio.wait_for(ws.recv(), timeout=max_secs))
            t = msg["t"]
            if t == "error":
                return {"error": msg["message"]}
            if t == "welcome":
                welcome = msg
                me = msg["you"]
                if start and msg["host"]:
                    await asyncio.sleep(start_delay)
                    await ws.send(json.dumps({"t": "start"}))
            elif t == "round_start" and round_start is None:
                round_start = msg
            elif t == "snapshot" and chase and msg["countdown"] == 0:
                mine = next((p for p in msg["players"] if p["id"] == me), None)
                if mine and msg["coins"]:
                    c = min(msg["coins"], key=lambda c: (c["x"] - mine["x"]) ** 2 + (c["y"] - mine["y"]) ** 2)
                    dx, dy = c["x"] - mine["x"], c["y"] - mine["y"]
                    n = math.hypot(dx, dy) or 1
                    await ws.send(json.dumps({"t": "input", "dx": dx / n, "dy": dy / n}))
            elif t == "ask_attribution":
                if round_start and round_start["playing"]:
                    await ws.send(json.dumps({"t": "attribute", "choice": answer}))
            elif t == "reveal":
                return {"welcome": welcome, "round_start": round_start, "rows": msg["rows"], "me": me}
    return {"error": "timed out"}


def show(label, result):
    if "error" in result:
        print(f"[{label}] ERROR: {result['error']}")
        return
    w, rs = result["welcome"], result["round_start"]
    print(f"[{label}] room={w['room']} private={w['private']} host={w['host']} playing={rs['playing']}")
    for r in result["rows"]:
        tag = " <- me" if r["id"] == result["me"] else ""
        print(f"    #{r['rank']} {r['name']:<14} bot={str(r['bot']):<5} coins={r['coins']:>3} "
              f"edge={r['advantage']:<10} said={r['attribution']}{tag}")


async def main():
    alice, bilal, chen, host, guest, late, ghost = (
        Client(n) for n in ["alice", "bilal", "chen", "host", "guest", "late", "ghost"]
    )
    for c in (alice, bilal, chen, host, guest, late, ghost):
        status, me = c.call("POST", "/api/session")
        assert status == 200, me
    status, _ = host.call("POST", "/api/signup", {"username": "smoke_host", "password": "smoke-test-pw"})
    assert status in (200, 409), status
    if status == 409:
        host.call("POST", "/api/login", {"username": "smoke_host", "password": "smoke-test-pw"})
    status, room = host.call("POST", "/api/rooms")
    assert status == 200, room
    code = room["code"]
    print("private room", code)

    results = await asyncio.gather(
        play(alice, chase=True, answer="skill"),
        play(bilal, chase=False, answer="rigged", delay=0.3),
        play(chen, chase=True, delay=20.0, max_secs=140),  # public rooms mid-race: gets a fresh room
        play(host, room=code, chase=True, answer="strategy", start=True, start_delay=2.0),
        play(guest, room=code.lower(), chase=False, answer="luck", delay=0.5),
        play(late, room=code, delay=12.0),  # private room mid-race: spectates
        play(ghost, room="NOPE1"),
    )
    labels = ["alice", "bilal", "chen (late public)", "host", "guest", "late (private)", "bad code"]
    for label, r in zip(labels, results):
        show(label, r)

    a, b, c, h, g, l, bad = results
    assert a["welcome"]["room"] == b["welcome"]["room"], "matchmaking should seat alice and bilal together"
    assert c["welcome"]["room"] != a["welcome"]["room"] and c["round_start"]["playing"]
    assert h["welcome"]["room"] == g["welcome"]["room"] == l["welcome"]["room"] == code
    assert g["round_start"]["playing"] and l["round_start"]["playing"] is False, "late joiner spectates"
    assert all(r["id"] != l["me"] for r in l["rows"])
    assert h["welcome"]["host"] and not g["welcome"]["host"]
    assert "error" in bad
    rigged = [r for r in a["rows"] if r["advantage"] != "none"]
    assert len(rigged) == len(a["rows"]) // 2, "half the field gets an edge"

    await asyncio.sleep(1.0)  # rounds are persisted asynchronously
    status, ledger = host.call("GET", "/api/ledger")
    print("host ledger:", json.dumps({k: v for k, v in ledger.items() if k != "recent"}))
    assert status == 200 and ledger["rounds"] >= 1
    print("global:", alice.call("GET", "/api/global")[1])
    print("alice me:", alice.call("GET", "/api/me")[1])

    # Account deletion: the user and session go, the race rows stay anonymous.
    rounds_before = alice.call("GET", "/api/global")[1]["rounds"]
    status, _ = host.call("DELETE", "/api/account")
    assert status == 204, status
    assert host.call("GET", "/api/me")[0] == 401
    status, _ = Client("relogin").call("POST", "/api/login", {"username": "smoke_host", "password": "smoke-test-pw"})
    assert status == 401, status
    assert alice.call("GET", "/api/global")[1]["rounds"] == rounds_before
    print("deletion: ok")
    print("OK")


asyncio.run(main())
