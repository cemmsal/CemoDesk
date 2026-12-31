//! Simge ve surum bilgisi exe'nin icine gomulur.
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/logo.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let v = env::var("CARGO_PKG_VERSION").unwrap();
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let p = |s: PathBuf| s.to_str().unwrap().replace('\\', "/");
    let root = env::current_dir().unwrap();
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
    let ok = Command::new("windres").arg(out.join("app.rc")).args(["-O", "coff", "-o"]).arg(out.join("app.o"))
        .status().expect("windres bulunamadi: C:\\tools\\winlibs\\mingw64\\bin PATH'te olmali").success();
    assert!(ok, "windres hatasi");
    println!("cargo:rustc-link-arg-bins={}", p(out.join("app.o")));
}
