#!/bin/sh
# Mac'te: simulatorde her ekranin resmini ceker. sh resimler.sh CemoDesk.app cikti/
set -e
K="$(cd "$(dirname "$0")" && pwd)/deneme/klip.bin"; A="$1"; C="$2"; mkdir -p "$C"
D=$(xcrun simctl list devices available -j | python3 -c 'import json,sys; l=[d for k,v in json.load(sys.stdin)["devices"].items() if "iOS" in k for d in v if d["name"].startswith("iPhone")]; l.sort(key=lambda d: "Pro" in d["name"] and "Max" not in d["name"]); print(l[-1]["udid"]); print(l[-1]["name"],file=sys.stderr)')
xcrun simctl bootstatus "$D" -b > /dev/null
xcrun simctl install "$D" "$A"
cek() { ad=$1; shift; env "$@" xcrun simctl launch --terminate-running-process "$D" com.cemodesk.mobil > /dev/null; sleep "${BEKLE:-3}"; xcrun simctl io "$D" screenshot "$C/$ad.png" > /dev/null 2>&1; echo "$ad"; }
E=SIMCTL_CHILD_CEMO_EKRAN T=SIMCTL_CHILD_CEMO_TEMA V=SIMCTL_CHILD_CEMO_KLIP
BEKLE=8 cek 1-ana $E=ana
cek 2-ana-acik $E=ana $T=1
cek 3-bos $E=bos
cek 3b-cok $E=ana SIMCTL_CHILD_CEMO_KISI=12
cek 3d-favori $E=favori SIMCTL_CHILD_CEMO_KISI=12
cek 3c-tek $E=ana $T=1 SIMCTL_CHILD_CEMO_KISI=1
cek 4-numara $E=numara
cek 5-ayar $E=ayar
cek 6-ad $E=ad
cek 7-onay $E=onay
cek 7b-soru $E=soru $T=1
cek 7c-benzer $E=benzer
cek 8-kapandi $E=kapandi
BEKLE=6 cek 9-dikey $E=izle $V="$K"
BEKLE=6 cek 10-dikey-acik $E=izle $T=1 $V="$K"
BEKLE=6 cek 11-yatay $E=izle $V="$K" SIMCTL_CHILD_CEMO_YATAY=1
BEKLE=6 cek 12-dikey-gizli $E=izle $V="$K" SIMCTL_CHILD_CEMO_GIZLI=1
BEKLE=6 cek 13-kopuk $E=kopuk $V="$K"
BEKLE=6 cek 14-kalite $E=izle $V="$K" SIMCTL_CHILD_CEMO_PANEL=1
for a in yuzey kutu dokun klavye tuslar eylem yapistir istek ret; do BEKLE=6 cek 20-kontrol-$a $E=kontrol $V="$K" SIMCTL_CHILD_CEMO_ALT=$a; done
BEKLE=6 cek 21-kontrol-acik $E=kontrol $T=1 $V="$K"
for a in yok klavye tuslar eylem istek; do BEKLE=6 cek 22-yatay-kontrol-$a $E=kontrol $V="$K" SIMCTL_CHILD_CEMO_ALT=$a SIMCTL_CHILD_CEMO_YATAY=1; done
# Gercek cekirdek: uygulama ornek olmadan acilinca cokmemeli ve aga baglanmali.
BEKLE=12 cek 15-gercek SIMCTL_CHILD_X=1
xcrun simctl spawn "$D" launchctl list | grep -q com.cemodesk.mobil && echo "gercek acilis ayakta"
xcrun simctl spawn "$D" log show --last 5m --style compact --predicate 'eventMessage CONTAINS "CEMO "' | grep CEMO | tail -24
