#!/bin/sh
# Mac'te: arayuzu simulatorde gercek dokunuslarla dener. sh dene.sh cikti/
# Tek deneme: SADECE=testFavori sh dene.sh cikti/
C="${1:?cikti klasoru}"; mkdir -p "$C"; rm -rf "$C/dene.xcresult"
case "$SADECE" in *[!A-Za-z0-9]*) echo "SADECE yalnizca deneme adi olabilir"; exit 2;; esac
D=$(sh "$(dirname "$0")/cihaz.sh") || exit 1
xcodebuild test -project CemoDesk.xcodeproj -scheme CemoDesk -configuration Debug -destination "id=$D" -derivedDataPath cikti -parallel-testing-enabled NO -resultBundlePath "$C/dene.xcresult" "-only-testing:CemoDeskDene/Dokunus${SADECE:+/$SADECE}" CODE_SIGN_IDENTITY=- > "$C/dene.txt" 2>&1
S=$?
grep -E "^Test Case .*(passed|failed|skipped)|error:|^CEMO kesik|Executed [0-9]+ test|TEST (SUCC|FAIL)" "$C/dene.txt" | sort -u
# Yazili her deneme kosup gecmis olmali: atlanan ya da bulunamayan deneme de basarisizliktir.
if [ $S = 0 ] && [ -z "$SADECE" ]; then
    B=$(cat "$(dirname "$0")"/Dene/*.swift | grep -cE '^ *func test[A-Z]'); G=$(grep -E '^Test Case .* passed' "$C/dene.txt" | sort -u | wc -l | tr -d ' ')
    echo "gecen: $G, yazili: $B"; [ "$G" = "$B" ] || S=3
fi
# Basarisiz olanin ekrani da gelsin.
[ $S = 0 ] || xcrun xcresulttool export attachments --path "$C/dene.xcresult" --output-path "$C/ekler" > /dev/null 2>&1
rm -rf "$C/dene.xcresult"
exit $S
