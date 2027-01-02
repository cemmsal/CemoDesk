//! Simge ve surum bilgisi exe'nin icine gomulur.
use std::{env, fs, path::PathBuf, process::Command};

/// Windows'un kendi parcalari bunlardan bazilarini (cryptbase, devobj, glu32, ksuser, mfcore, rtworkq, umpdc) daha program
/// calismadan once program klasorunde arar: Indirilenler'e konmus sahte biri calisabilirdi. Hangilerinin arandigi Windows
/// surumune gore degistigi icin yuklenen butun sistem dosyalari yazilir. Denetimi: yayin/sahte_dll.py
const SYSTEM: &str = "
    amsi apphelp appxdeploymentclient atlthunk audioses avrt bcrypt cfgmgr32 comppkgsup coremessaging coreuicomponents
    crypt32 cryptbase cryptnet cryptsp d2d1 d3d11 d3d12 dataexchange dbghelp dcomp devobj dhcpcsvc dhcpcsvc6 dnsapi dpapi
    drvstore dwmapi dxcore dxgi edputil explorerframe fwpuclnt glu32 gpapi iconcodecservice iertutil iphlpapi
    kernel.appcore ksuser ktmw32 mf mfcore mfh264enc mfplat mfreadwrite mmdevapi msasn1 msimg32 msmpeg2vdec mswsock
    napinsp ncrypt ncryptsslp netapi32 netutils nlaapi ntmarta oleacc opengl32 pnrpnsp powrprof profapi propsys rasadhlp
    resourcepolicyclient rsaenh rtworkq schannel secur32 srvcli sspicli textshaping twinapi.appcore umpdc urlmon userenv
    uxtheme version wbemcomn windows.applicationmodel windows.media windows.storage windowscodecs winmm winnsi winrnr
    winsta wintrust wintypes wldp wshbth wtsapi32
";

fn main() {
    println!("cargo:rerun-if-changed=assets/logo.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let v = env::var("CARGO_PKG_VERSION").unwrap();
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let p = |s: PathBuf| s.to_str().unwrap().replace('\\', "/");
    let root = env::current_dir().unwrap();
    let files: String = SYSTEM.split_whitespace().map(|n| format!(" <file name=\"{n}.dll\" loadFrom=\"%SystemRoot%\\system32\\{n}.dll\"/>\n")).collect();
    fs::write(out.join("app.manifest"), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
{files} <asmv3:application>
  <asmv3:windowsSettings xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings"><longPathAware>true</longPathAware></asmv3:windowsSettings>
 </asmv3:application>
 <trustInfo xmlns="urn:schemas-microsoft-com:asm.v2">
  <security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security>
 </trustInfo>
</assembly>
"#)).unwrap();
    fs::write(out.join("app.rc"), format!(r#"#pragma code_page(65001)
1 ICON "{}"
1 VERSIONINFO
FILEVERSION {n},0
PRODUCTVERSION {n},0
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo" BEGIN BLOCK "041F04B0" BEGIN
    VALUE "FileDescription", "CemoDesk - uzaktan masaüstü"
    VALUE "ProductName", "CemoDesk"
    VALUE "InternalName", "CemoDesk"
    VALUE "OriginalFilename", "CemoDesk.exe"
    VALUE "FileVersion", "{v}"
    VALUE "ProductVersion", "{v}"
  END END
  BLOCK "VarFileInfo" BEGIN VALUE "Translation", 0x041F, 0x04B0 END
END
"#, p(root.join("assets/logo.ico")), n = v.replace('.', ","))).unwrap();
    fs::write(out.join("manifest.rc"), format!("LANGUAGE 0, 0\n1 24 \"{}\"\n", p(out.join("app.manifest")))).unwrap();
    // GCC her exe'ye kendi default-manifest.o dosyasini ekler; ayni adla bizimki onun yerine gecer.
    for (rc, o) in [("app.rc", "app.o"), ("manifest.rc", "default-manifest.o")] {
        let ok = Command::new("windres").arg(out.join(rc)).args(["-O", "coff", "-o"]).arg(out.join(o))
            .status().expect("windres bulunamadi: C:\\tools\\winlibs\\mingw64\\bin PATH'te olmali").success();
        assert!(ok, "windres hatasi: {rc}");
    }
    println!("cargo:rustc-link-arg-bins=-B{}", p(out.clone()));
    println!("cargo:rustc-link-arg-bins={}", p(out.join("app.o")));
}
