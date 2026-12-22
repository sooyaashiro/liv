//! Acciones del sistema: papelera, portapapeles, Explorador, fondo de pantalla y esquinas redondeadas.
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Power::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn hwnd() -> Option<HWND> {
    let h = unsafe { GetForegroundWindow() };
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    (pid == std::process::id()).then_some(h)
}

pub fn round_corners(h: HWND) {
    let v = DWMWCP_ROUND;
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &v as *const _ as *const _, 4);
    }
}

/// Material que Windows pinta detrás de la ventana: 0 cristal, 1 suave, 2 ninguno. Lo compone el propio
/// escritorio en la tarjeta gráfica, así que la app no gasta nada en desenfocar.
pub fn material(h: HWND, m: u8, dark: bool) -> bool {
    let kind: i32 = [3, 2, 1][m.min(2) as usize]; // acrílico, Mica, nada
    let dk: i32 = dark as i32;
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dk as *const _ as *const _, 4);
        DwmSetWindowAttribute(h, DWMWA_SYSTEMBACKDROP_TYPE, &kind as *const _ as *const _, 4).is_ok()
    }
}

fn multi(paths: &[String]) -> Vec<u16> {
    let mut v: Vec<u16> = vec![];
    for p in paths {
        v.extend(p.encode_utf16());
        v.push(0);
    }
    v.push(0);
    v
}

/// COM para hilos sueltos que usan el shell.
pub fn com_init() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
}

/// Envía a la papelera. Si algo no cabe en ella, Windows avisa antes de borrarlo del todo.
pub fn trash(paths: &[String]) -> bool {
    let from = multi(paths);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: hwnd().unwrap_or_default(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_WANTNUKEWARNING.0) as u16,
        ..Default::default()
    };
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}

pub fn reveal(path: &str) {
    let path = path.to_owned();
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut pidl = std::ptr::null_mut();
        if SHParseDisplayName(&HSTRING::from(&path), None, &mut pidl, 0, None).is_ok() {
            let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
            CoTaskMemFree(Some(pidl as *const _));
        }
    });
}

pub fn open_with(path: &str) {
    let path = path.to_owned();
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let f = HSTRING::from(&path);
        let info = OPENASINFO { pcszFile: PCWSTR(f.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC | OAIF_HIDE_REGISTRATION };
        let _ = SHOpenWithDialog(None, &info);
    });
}

pub fn wallpaper(path: &str) -> bool {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(w) = CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL) else { return false };
        w.SetWallpaper(PCWSTR::null(), &HSTRING::from(path)).is_ok()
    }
}

/// Copia archivos al portapapeles para pegarlos en el Explorador, WhatsApp, etc.
pub fn copy_files(paths: &[String]) -> bool {
    let list = multi(paths);
    unsafe {
        let head = std::mem::size_of::<DROPFILES>();
        let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, head + list.len() * 2) else { return false };
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() {
            return false;
        }
        let d = DROPFILES { pFiles: head as u32, fWide: true.into(), ..Default::default() };
        std::ptr::write_unaligned(p as *mut DROPFILES, d);
        std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, p.add(head), list.len() * 2);
        let _ = GlobalUnlock(h);
        if OpenClipboard(hwnd()).is_err() {
            let _ = GlobalFree(Some(h));
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(15, Some(HANDLE(h.0))).is_ok();
        let _ = CloseClipboard();
        ok
    }
}

/// Mantiene la pantalla encendida mientras se reproduce.
pub fn keep_awake(on: bool) {
    unsafe {
        SetThreadExecutionState(if on { ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS });
    }
}

// ------------------------------------------------- aplicación predeterminada

const FOTOS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "gif", "webp", "bmp", "dib", "tif", "tiff", "heic", "heif", "hif", "avif", "jxl", "jxr",
    "tga", "qoi", "jp2", "psd", "cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "raf", "pef", "srw",
];
const VIDEOS: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "webm", "m4v", "wmv", "flv", "f4v", "mpg", "mpeg", "m2ts", "mts", "vob", "ogv", "3gp", "3g2", "asf",
    "rm", "rmvb", "divx", "mxf",
];

fn put(key: &str, name: Option<&str>, val: &str) {
    use windows::Win32::System::Registry::*;
    let w: Vec<u16> = val.encode_utf16().chain([0]).collect();
    let n = name.map(HSTRING::from);
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), n.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr())), REG_SZ.0, Some(w.as_ptr() as *const _), w.len() as u32 * 2);
    }
}
fn has(key: &str, name: &str) -> bool {
    use windows::Win32::System::Registry::*;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_ANY, None, None, None).is_ok() }
}

/// Se presenta a Windows como visor de fotos y videos. Los formatos en los que la persona nunca eligió
/// programa quedan ya asignados; en los demás Windows exige que lo confirme ella.
pub fn register() {
    let Some(exe) = std::env::current_exe().ok().and_then(|p| p.to_str().map(String::from)) else { return };
    forget_old_name();
    let cap = "Software\\Liv\\Capabilities";
    put(cap, Some("ApplicationName"), "Liv");
    put(cap, Some("ApplicationDescription"), "Galería y reproductor de fotos y videos");
    put(cap, Some("ApplicationIcon"), &format!("{exe},0"));
    put("Software\\RegisteredApplications", Some("Liv"), cap);
    let app = "Software\\Classes\\Applications\\liv.exe";
    put(app, Some("FriendlyAppName"), "Liv");
    put(&format!("{app}\\shell\\open\\command"), None, &format!("\"{exe}\" \"%1\""));
    for (id, name, exts) in [("Liv.Foto", "Imagen", FOTOS), ("Liv.Video", "Video", VIDEOS)] {
        let k = format!("Software\\Classes\\{id}");
        put(&k, None, name);
        put(&format!("{k}\\DefaultIcon"), None, &format!("{exe},0"));
        put(&format!("{k}\\shell\\open\\command"), None, &format!("\"{exe}\" \"%1\""));
        for e in exts {
            put(&format!("{cap}\\FileAssociations"), Some(&format!(".{e}")), id);
            put(&format!("{app}\\SupportedTypes"), Some(&format!(".{e}")), "");
            put(&format!("Software\\Classes\\.{e}\\OpenWithProgids"), Some(id), "");
            if !has(&format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.{e}\\UserChoice"), "ProgId") {
                put(&format!("Software\\Classes\\.{e}"), None, id);
            }
        }
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// La app se llamó antes Lavanda: se quita del registro lo que ella misma escribió con ese nombre.
fn forget_old_name() {
    use windows::Win32::System::Registry::*;
    let h = |s: &str| HSTRING::from(s);
    unsafe {
        for k in ["Lavanda", "Classes\\Lavanda.Foto", "Classes\\Lavanda.Video", "Classes\\Applications\\lavanda.exe"] {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &h(&format!("Software\\{k}")));
        }
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &h("Software\\RegisteredApplications"), &h("Lavanda"));
        for (id, exts) in [("Lavanda.Foto", FOTOS), ("Lavanda.Video", VIDEOS)] {
            for e in exts {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &h(&format!("Software\\Classes\\.{e}\\OpenWithProgids")), &h(id));
            }
        }
    }
}

/// (formatos que ya abre esta app, formatos en total)
pub fn associated() -> (usize, usize) {
    let exe = std::env::current_exe().ok().and_then(|p| p.to_str().map(|s| s.to_lowercase())).unwrap_or_default();
    let n = FOTOS.iter().chain(VIDEOS).filter(|e| {
        let mut b = [0u16; 520];
        let mut n = b.len() as u32;
        let r = unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_EXECUTABLE, &HSTRING::from(format!(".{e}")), &HSTRING::from("open"), Some(windows::core::PWSTR(b.as_mut_ptr())), &mut n) };
        r.is_ok() && String::from_utf16_lossy(&b[..(n as usize).saturating_sub(1)]).to_lowercase() == exe
    });
    (n.count(), FOTOS.len() + VIDEOS.len())
}

pub fn open_defaults() {
    unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from("ms-settings:defaultapps?registeredAppUser=Liv"), None, None, SW_SHOWNORMAL) };
}

pub fn quit() -> ! {
    use windows::Win32::System::Threading::*;
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::abort()
}
