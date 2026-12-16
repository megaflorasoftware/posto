//! Windows only: the icon and version details Explorer shows for posto.exe,
//! and the Visual C++ runtime linked in. tauri-build did both for the Tauri
//! app. Other platforms get their icon and metadata from the bundle.

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // The runtime's DLL (vcruntime140.dll) is not on every Windows install;
    // linking it statically, as tauri-build did, keeps posto.exe working
    // without a redistributable. The universal CRT ships with Windows 10+.
    static_vcruntime::metabuild();

    // Windows gives a program's main thread 1 MB of stack; macOS and Linux give
    // 8, and GPUI's nested layouts use more than one.
    println!("cargo:rustc-link-arg-bins=/STACK:8388608");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let icon = manifest_dir.join("../../packaging/icons/icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());

    let version = env::var("CARGO_PKG_VERSION").expect("set by cargo");
    let mut numbers: Vec<u16> = version
        .split(['.', '-', '+'])
        .take(3)
        .map(|part| part.parse().unwrap_or(0))
        .collect();
    numbers.resize(3, 0);
    let numeric = format!("{},{},{},0", numbers[0], numbers[1], numbers[2]);

    // ID 1 is the icon GPUI loads for its windows, and the first icon is the
    // one Explorer shows. No manifest here: gpui embeds its own (DPI
    // awareness, common controls), and a second would not link.
    let rc = format!(
        r#"1 ICON "{icon}"

1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "megaflora"
      VALUE "FileDescription", "Posto"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "posto"
      VALUE "OriginalFilename", "posto.exe"
      VALUE "ProductName", "Posto"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = icon.display().to_string().replace('\\', "\\\\"),
    );
    let out = PathBuf::from(env::var("OUT_DIR").expect("set by cargo")).join("posto.rc");
    fs::write(&out, rc).expect("writing posto.rc");
    embed_resource::compile(&out, embed_resource::NONE)
        .manifest_optional()
        .expect("compiling posto.rc (needs rc.exe from the Windows SDK)");
}
