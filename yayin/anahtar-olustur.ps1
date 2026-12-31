# Bir kez calistirilir: yayin anahtarini olusturur, parolayi sen yazarsin.
. "$PSScriptRoot\ortak.ps1"
try {
  if (-not (Test-Path "$cikti\imzala.exe")) { Push-Location $kok; Step 'Imza araci derleniyor' { cargo build --release --bin imzala }; Pop-Location }
  & "$cikti\imzala.exe" anahtar $anahtar $acik
  if ($LASTEXITCODE) { throw 'Anahtar olusturulmadi.' }
  Write-Host "`nBu dosyayi bir USB bellege de kopyala: $anahtar" -ForegroundColor Yellow
  Write-Host 'Dosyayi ya da parolayi kaybedersen arkadaslarina yeni surumu bir kez elle gondermen gerekir.'
} catch { Write-Host "HATA: $_" -ForegroundColor Red }
Read-Host "`nKapatmak icin Enter"
