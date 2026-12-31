# Ortak ayarlar. Anahtar depo klasorunun disinda durur.
$ErrorActionPreference='Stop'
$kok=Split-Path $PSScriptRoot
$anahtar='C:\tools\cemodesk-anahtar\yayin.anahtar'
$acik="$kok\assets\yayin.pub"
$env:PATH="C:\tools\winlibs\mingw64\bin;$env:USERPROFILE\.cargo\bin;$env:PATH"; $env:CMAKE_GENERATOR='Ninja'
$cikti="$kok\target\x86_64-pc-windows-gnu\release"
# Parametre adi, cagiran betigin degiskenleriyle ayni olmamali: blok icinde onlar gorunmez olur.
function Step($ne,[scriptblock]$komut){ Write-Host "`n== $ne" -ForegroundColor Cyan; $global:LASTEXITCODE=0; & $komut; if ($LASTEXITCODE) { throw "$ne basarisiz ($LASTEXITCODE)" } }
