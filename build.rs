//! Icono y datos de versión del ejecutable (windres de w64devkit).
use std::{env, fs, path::Path, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=assets/icono.ico");
    let out = env::var("OUT_DIR").unwrap();
    let ico = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/icono.ico");
    let ico = ico.to_str().unwrap().replace('\\', "/");
    let rc = format!(
        r#"1 ICON "{ico}"
1 24 BEGIN "<assembly xmlns=""urn:schemas-microsoft-com:asm.v1"" manifestVersion=""1.0""><application xmlns=""urn:schemas-microsoft-com:asm.v3""><windowsSettings><longPathAware xmlns=""http://schemas.microsoft.com/SMI/2016/WindowsSettings"">true</longPathAware><activeCodePage xmlns=""http://schemas.microsoft.com/SMI/2019/WindowsSettings"">UTF-8</activeCodePage></windowsSettings></application></assembly>" END
1 VERSIONINFO FILEVERSION 0,1,3,0 PRODUCTVERSION 0,1,3,0
BEGIN BLOCK "StringFileInfo" BEGIN BLOCK "040a04b0" BEGIN
VALUE "FileDescription", "Liv"
VALUE "ProductName", "Liv"
VALUE "FileVersion", "0.1.3"
END END BLOCK "VarFileInfo" BEGIN VALUE "Translation", 0x40a, 1200 END END
"#
    );
    fs::write(format!("{out}/r.rc"), rc).unwrap();
    let ok = Command::new("windres").args([&format!("{out}/r.rc"), "-O", "coff", "-o", &format!("{out}/r.o")]).status();
    if ok.map_or(false, |s| s.success()) {
        println!("cargo:rustc-link-arg-bins={out}/r.o");
    } else {
        println!("cargo:warning=windres no disponible: el exe queda sin icono");
    }
}
