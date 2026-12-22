//! Puente en C con FFmpeg, icono y datos de versión del ejecutable (herramientas de w64devkit).
//! FFMPEG_DIR: carpeta de FFmpeg 8 para desarrollo (include/ y lib/ con los .def).
use std::{env, fs, path::Path, process::Command};
const FFMPEG: [&str; 5] = ["avformat-62", "avcodec-62", "swscale-9", "swresample-6", "avutil-60"];
fn run(p: &str, a: &[&str]) {
    assert!(Command::new(p).args(a).status().is_ok_and(|s| s.success()), "falló {p} {a:?}");
}
fn video(out: &str) {
    println!("cargo:rerun-if-changed=src/video/ff.c");
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    let ff = env::var("FFMPEG_DIR").expect("falta FFMPEG_DIR: la carpeta de FFmpeg 8 con include y lib").replace('\\', "/");
    run("gcc", &["-O2", "-Wall", "-c", "src/video/ff.c", "-I", &format!("{ff}/include"), "-o", &format!("{out}/ff.o")]);
    let _ = fs::remove_file(format!("{out}/libffpuente.a"));
    run("ar", &["crs", &format!("{out}/libffpuente.a"), &format!("{out}/ff.o")]);
    println!("cargo:rustc-link-search=native={out}");
    println!("cargo:rustc-link-lib=static=ffpuente");
    // carga diferida: las DLL se abren al ver el primer video, no al arrancar
    for l in FFMPEG {
        let (def, dll, lib) = (format!("{ff}/lib/{l}.def"), format!("{l}.dll"), format!("libd{l}.a"));
        let ok = Command::new("dlltool").current_dir(out).args(["-d", &def, "-D", &dll, "-y", &lib, "-t", l]).status();
        assert!(ok.is_ok_and(|s| s.success()), "falló dlltool con {l}");
        println!("cargo:rustc-link-lib=static=d{l}");
    }
    println!("cargo:rustc-link-lib=delayimp");
}
fn main() {
    println!("cargo:rerun-if-changed=assets/icono.ico");
    let out = env::var("OUT_DIR").unwrap().replace('\\', "/");
    video(&out);
    let ver = env::var("CARGO_PKG_VERSION").unwrap();
    let num = ver.replace('.', ",");
    let ico = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/icono.ico");
    let ico = ico.to_str().unwrap().replace('\\', "/");
    let rc = format!(
        r#"1 ICON "{ico}"
1 24 BEGIN "<assembly xmlns=""urn:schemas-microsoft-com:asm.v1"" manifestVersion=""1.0""><application xmlns=""urn:schemas-microsoft-com:asm.v3""><windowsSettings><longPathAware xmlns=""http://schemas.microsoft.com/SMI/2016/WindowsSettings"">true</longPathAware><activeCodePage xmlns=""http://schemas.microsoft.com/SMI/2019/WindowsSettings"">UTF-8</activeCodePage></windowsSettings></application></assembly>" END
1 VERSIONINFO FILEVERSION {num},0 PRODUCTVERSION {num},0
BEGIN BLOCK "StringFileInfo" BEGIN BLOCK "040a04b0" BEGIN
VALUE "FileDescription", "Liv"
VALUE "ProductName", "Liv"
VALUE "FileVersion", "{ver}"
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
