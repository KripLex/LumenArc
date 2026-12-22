"""LumenArc v2. Simulated USB and receiver, with no hardware access.

Persistent mode: JSON Lines on stdin/stdout. Also supports v2 oneshot argv.
In this directory create link.txt containing usb, receiver, sleep, bt or off.
"""
import json
import os
from pathlib import Path
import sys

LINK = Path("link.txt")
STATE = Path("simulated-state.json")
ALLOWED = ((125, 500, 1000, 2000), (125, 500, 1000))


def connection():
    mode = LINK.read_text("utf-8-sig").strip() if LINK.exists() else "usb"
    # Real adapters use an identity tied to the open handle and reconnect.
    session = (LINK.stat().st_mtime_ns if LINK.exists() else 1) or 1
    return mode, session


def handle(request):
    op = request["op"]
    if op == "cancel":
        # This simulation finishes a write synchronously. A real adapter must
        # monitor cancellation until the hardware transaction actually starts.
        return None
    data = json.loads(STATE.read_text("utf-8")) if STATE.exists() else {
        "rates": [1000, 500], "original": [None, None]
    }
    mode, session = connection()
    slot = 0 if mode == "usb" else 1
    if op == "status":
        readings = [{}, {}]
        if mode == "bt":
            readings[1] = dict(present=True, bluetooth=True, percent=90)
        elif mode in ("usb", "receiver", "sleep"):
            readings[slot] = dict(present=True, supported=True, session=session,
                                  rates=data["rates"], percent=85, flag=False,
                                  waiting=mode == "sleep")
        return {"readings": readings}
    if (mode not in ("usb", "receiver") or request["slot"] != slot
            or session != request["session"] or request["from"] != data["rates"][slot]):
        return {"success": False, "deferred": True}
    if op == "set-polling-rate":
        rate = request["to"]
        if data["original"][slot] is None:
            data["original"][slot] = data["rates"][slot]
    elif op == "restore":
        rate = data["original"][slot]
    else:
        return {"success": False}
    if rate not in ALLOWED[slot] or connection() != (mode, session):
        return {"success": False}
    data["rates"][slot] = rate
    tmp = STATE.with_suffix(".tmp")
    tmp.write_text(json.dumps(data), encoding="utf-8")
    os.replace(tmp, STATE)
    return {"success": True, "polling_rate": rate}


def oneshot(args):
    request = {"op": args[0]}
    if args[0] != "status":
        values = iter(map(int, args[1:]))
        if args[0] == "set-polling-rate":
            request["to"] = next(values)
        request["slot"], request["session"], request["from"] = values
    return request


if __name__ == "__main__":
    if len(sys.argv) > 1:
        print(json.dumps(handle(oneshot(sys.argv[1:]))))
    else:
        for line in sys.stdin:
            result = handle(json.loads(line))
            if result is not None:
                print(json.dumps(result), flush=True)
