# Yeni surumu derler, imzalar, GitHub'a taslak olarak yukler, geri indirip dogrular ve yayinlar.
. "$PSScriptRoot\ortak.ps1"
$depo='cemmsal/CemoDesk'
try {
  Push-Location $kok
  $surum=[regex]::Match((Get-Content Cargo.toml -Raw),'(?m)^version = "([\d.]+)"').Groups[1].Value
  $not="$kok\yayin\notlar.txt"
  if (-not (Test-Path $not)) { throw "Once $not dosyasina bu surumde ne degistigini yaz." }
  if (git status --porcelain) { throw 'Kaydedilmemis degisiklik var; once commit et.' }
  Write-Host "CemoDesk $surum yayinlanacak:`n$(Get-Content $not -Raw -Encoding UTF8)" -ForegroundColor Yellow
  if ((Read-Host 'Devam icin "evet" yaz') -ne 'evet') { throw 'Vazgecildi.' }
  Remove-Item "$cikti\cemodesk.exe","$cikti\imzala.exe" -ErrorAction SilentlyContinue # eski derleme imzalanmasin
  Step 'Derleme' { cargo build --release --target x86_64-pc-windows-gnu --target-dir "$kok\target" }
  if ((Get-Item "$cikti\cemodesk.exe").VersionInfo.FileVersion -ne $surum) { throw 'Derlenen exe bu surum degil.' }
  if (Select-String -Path "$cikti\cemodesk.exe" -Pattern 'CEMOTEX_DEMO' -Quiet) { throw 'Bu bir onizleme derlemesi.' }
  $is="$kok\target\yayin\$surum"; if (Test-Path $is) { Remove-Item $is -Recurse -Force }; New-Item -ItemType Directory -Force "$is\zip","$is\geri" | Out-Null
  Copy-Item "$cikti\cemodesk.exe" "$is\CemoDesk.exe"
  Copy-Item "$is\CemoDesk.exe",OKU.txt,LISANSLAR.txt "$is\zip"
  Compress-Archive "$is\zip\*" "$is\CemoDesk.zip"
  $m=(Get-ChildItem "$env:ProgramData\Microsoft\Windows Defender\Platform" -Recurse -Filter MpCmdRun.exe -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1).FullName; if (-not $m) { $m="$env:ProgramFiles\Windows Defender\MpCmdRun.exe" }
  Step 'Defender taramasi' { & $m -Scan -ScanType 3 -File "$is\CemoDesk.exe" -DisableRemediation }
  Step 'Sahte sistem dosyasi denemesi' { python -I -X utf8 "$PSScriptRoot\sahte_dll.py" "$is\CemoDesk.exe" }
  Step 'Imza' { & "$cikti\imzala.exe" imza $anahtar $acik $surum "$is\CemoDesk.exe" $not "$is\guncelleme.txt" }
  Step 'Imza kontrolu' { & "$cikti\imzala.exe" kontrol $acik "$is\guncelleme.txt" "$is\CemoDesk.exe" }
  Step 'Kod yukleniyor' { git push origin HEAD }
  # Taslak: arkadaslar yarim yuklenmis surum gormez.
  Step 'Taslak yukleniyor' { gh release create "v$surum" "$is\CemoDesk.exe" "$is\CemoDesk.zip" "$is\guncelleme.txt" -R $depo --draft --title "CemoDesk $surum" --notes-file $not --target (git rev-parse HEAD) }
  Step 'Geri indiriliyor' { gh release download "v$surum" -R $depo -D "$is\geri" }
  Step 'Inen dosya kontrolu' { & "$cikti\imzala.exe" kontrol $acik "$is\geri\guncelleme.txt" "$is\geri\CemoDesk.exe" }
  Expand-Archive "$is\geri\CemoDesk.zip" "$is\geri\zip"
  Step 'Inen zip kontrolu' { & "$cikti\imzala.exe" kontrol $acik "$is\geri\guncelleme.txt" "$is\geri\zip\CemoDesk.exe" }
  Step 'Yayinlaniyor' { gh release edit "v$surum" -R $depo --draft=false --latest }
  Write-Host "`nCemoDesk $surum yayinda. Arkadaslarin en gec 6 saat icinde ya da programi acinca gorecek." -ForegroundColor Green
} catch { Write-Host "HATA: $_" -ForegroundColor Red } finally { Pop-Location }
Read-Host "`nKapatmak icin Enter"
