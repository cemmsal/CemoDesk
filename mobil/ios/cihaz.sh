#!/bin/sh
# En yeni iOS'taki en yeni iPhone Pro'nun kimligi; baslamasi beklenir.
set -e
D=$(xcrun simctl list devices available -j | python3 -c 'import json,re,sys; n=lambda s: [int(x) for x in re.findall("[0-9]+",s)]; l=[(n(k.split("iOS")[-1]),d["name"].endswith("Pro"),n(d["name"]),d["udid"],d["name"]) for k,v in json.load(sys.stdin)["devices"].items() if "iOS" in k for d in v if d["name"].startswith("iPhone")]; c=max(l); print(c[3]); print(c[4],c[0],file=sys.stderr)')
xcrun simctl bootstatus "$D" -b > /dev/null
echo "$D"
