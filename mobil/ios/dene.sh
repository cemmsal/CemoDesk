#!/bin/sh
# Mac'te: arayuzu simulatorde gercek dokunuslarla dener. sh dene.sh cikti/
D=$(sh "$(dirname "$0")/cihaz.sh") || exit 1
C="$1"; mkdir -p "$C"; rm -rf "$C/dene.xcresult"
xcodebuild test -project CemoDesk.xcodeproj -scheme CemoDesk -configuration Debug -destination "id=$D" -derivedDataPath cikti -parallel-testing-enabled NO -resultBundlePath "$C/dene.xcresult" ${SADECE:+-only-testing:CemoDeskDene/Dokunus/$SADECE} CODE_SIGN_IDENTITY=- > "$C/dene.txt" 2>&1
S=$?
grep -E "^Test Case .*(passed|failed)|error:|Executed [0-9]+ test|TEST (SUCC|FAIL)" "$C/dene.txt" | sort -u
# Basarisiz olanin ekrani da gelsin.
[ $S = 0 ] || xcrun xcresulttool export attachments --path "$C/dene.xcresult" --output-path "$C/ekler" > /dev/null 2>&1
rm -rf "$C/dene.xcresult"
exit $S
