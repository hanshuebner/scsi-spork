#!/usr/bin/env python3
"""boardweb.py IP COMMAND: a rig board's web interface for the
performance round (TST-15, TST-16).

Commands:
  card          prints the SD card and firmware as JSON
  ensure-image  creates HD4.hda (64 MB, zero filled) when the card lacks
                it, applies the configuration and waits for ID 4

The password is read from the file in SPORK_WEB_PASSWORD_FILE (default
~/.config/spork/web-password) and never printed. Exit code: 0 done,
2 the board does not answer or refuses.
"""

import base64
import json
import os
import sys
import time
import urllib.error
import urllib.request

IMAGE, SIZE = "/HD4.hda", 64 * 1024 * 1024


def call(ip, path, data=None, timeout=30):
    pw_file = os.environ.get("SPORK_WEB_PASSWORD_FILE", os.path.expanduser("~/.config/spork/web-password"))
    with open(pw_file) as f:
        pw = f.read().strip()
    req = urllib.request.Request(f"http://{ip}{path}", data=data, method="POST" if data is not None else "GET")
    req.add_header("Authorization", "Basic " + base64.b64encode(b"admin:" + pw.encode()).decode())
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read() or b"null")


def card(ip):
    s = call(ip, "/api/status")
    c = s.get("card") or {}
    print(json.dumps({
        "card": c.get("name") if c.get("present") else None,
        "card_bytes": c.get("bytes"),
        "fs": c.get("fs"),
        "sd_clock_khz": c.get("clock_khz"),
        "firmware": (s.get("firmware") or {}).get("version"),
        "chip": s.get("chip"),
    }))


def ensure_image(ip):
    if any(t.get("id") == 4 for t in call(ip, "/api/status")["targets"]):
        print("ID 4 present")
        return
    r = call(ip, "/api/images/create", f"{IMAGE}\n{SIZE}".encode())
    if r.get("error") and "exists" not in r["error"]:
        raise SystemExit(f"creating {IMAGE}: {r['error']}")
    while True:
        c = call(ip, "/api/images/state").get("create")
        if not c or c.get("state") != "writing":
            break
        time.sleep(2)
    if c and c.get("state") != "done":
        raise SystemExit(f"creating {IMAGE}: {c.get('state')} {c.get('error', '')}")
    call(ip, "/api/reload", b"", timeout=60)
    for _ in range(30):
        if any(t.get("id") == 4 for t in call(ip, "/api/status")["targets"]):
            print(f"{IMAGE} created, ID 4 present")
            return
        time.sleep(1)
    raise SystemExit(f"{IMAGE} created, but ID 4 does not appear")


def main():
    if len(sys.argv) != 3 or sys.argv[2] not in ("card", "ensure-image"):
        raise SystemExit(__doc__)
    ip, cmd = sys.argv[1:]
    try:
        card(ip) if cmd == "card" else ensure_image(ip)
    except (OSError, urllib.error.URLError, KeyError) as e:
        print(f"boardweb: {ip}: {e}", file=sys.stderr)
        sys.exit(2)
    except SystemExit as e:
        if isinstance(e.code, str):
            print(f"boardweb: {ip}: {e.code}", file=sys.stderr)
            sys.exit(2)
        raise


if __name__ == "__main__":
    main()
