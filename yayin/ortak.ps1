# Ortak ayarlar. Anahtar depo klasorunun disinda durur.
$ErrorActionPreference='Stop'
$kok=Split-Path $PSScriptRoot
$anahtar='C:\tools\cemodesk-anahtar\yayin.anahtar'
$acik="$kok\assets\yayin.pub"
$env:PATH="C:\tools\winlibs\mingw64\bin;$env:USERPROFILE\.cargo\bin;$env:PATH"; $env:CMAKE_GENERATOR='Ninja'
# Derleyici exe'ye kaynak yollarini yazar: Windows kullanici adi gorunmesin.
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="--remap-path-prefix=$env:USERPROFILE=~"
$env:CFLAGS_x86_64_pc_windows_gnu=$env:CXXFLAGS_x86_64_pc_windows_gnu="-ffile-prefix-map=$($env:USERPROFILE -replace '\\','/')=src"
$cikti="$kok\target\x86_64-pc-windows-gnu\release"
# Parametre adi, cagiran betigin degiskenleriyle ayni olmamali: blok icinde onlar gorunmez olur.
function Step($ne,[scriptblock]$komut){ Write-Host "`n== $ne" -ForegroundColor Cyan; $global:LASTEXITCODE=0; & $komut; if ($LASTEXITCODE) { throw "$ne basarisiz ($LASTEXITCODE)" } }
