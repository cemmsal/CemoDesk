#!/bin/sh
# Simulatordeki en yeni iPhone Pro'nun kimligi; baslamasi beklenir.
set -e
D=$(xcrun simctl list devices available -j | python3 -c 'import json,sys; l=[d for k,v in json.load(sys.stdin)["devices"].items() if "iOS" in k for d in v if d["name"].startswith("iPhone")]; l.sort(key=lambda d: "Pro" in d["name"] and "Max" not in d["name"]); print(l[-1]["udid"]); print(l[-1]["name"],file=sys.stderr)')
xcrun simctl bootstatus "$D" -b > /dev/null
echo "$D"
