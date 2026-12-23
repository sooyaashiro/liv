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

/// Esquinas redondeadas y contorno fino de Windows. A pantalla completa sobran: dejarían ver el fondo.
pub fn edges(h: HWND, full: bool) {
    let v = if full { DWMWCP_DONOTROUND } else { DWMWCP_ROUND };
    let c: u32 = if full { DWMWA_COLOR_NONE } else { DWMWA_COLOR_DEFAULT };
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &v as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &c as *const _ as *const _, 4);
    }
    animate(h, true);
}
/// La ventana va a ocupar la pantalla entera (o deja de hacerlo).
pub static FULL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// winit baja el contenido un píxel para que Windows dibuje la sombra. A pantalla completa esa fila
/// de arriba enseñaría el escritorio: el contenido tiene que ocupar la ventana entera.
pub fn cover_all(h: HWND) {
    unsafe extern "system" fn hook(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
        if msg == WM_NCCALCSIZE && w.0 != 0 && FULL.load(std::sync::atomic::Ordering::Relaxed) {
            return LRESULT(0);
        }
        unsafe { DefSubclassProc(h, msg, w, l) }
    }
    unsafe {
        let _ = SetWindowSubclass(h, Some(hook), 1, 0);
    }
}
/// Animaciones de Windows al agrandar o restaurar la ventana.
pub fn animate(h: HWND, on: bool) {
    let off: i32 = !on as i32;
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const _ as *const _, 4);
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
            let _=GlobalFree(Some(h));return false;
        }
        let d = DROPFILES { pFiles: head as u32, fWide: true.into(), ..Default::default() };
        std::ptr::write_unaligned(p as *mut DROPFILES, d);
        std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, p.add(head), list.len() * 2);
        let _ = GlobalUnlock(h);
        if OpenClipboard(hwnd()).is_err() {
            let _ = GlobalFree(Some(h));
            return false;
        }
        let ok = EmptyClipboard().is_ok() && SetClipboardData(15, Some(HANDLE(h.0))).is_ok();
        let _ = CloseClipboard();
        if !ok {let _=GlobalFree(Some(h));}
        ok
    }
}

/// Objeto de datos del propio Explorador para esos archivos, aunque estén en carpetas distintas.
pub fn data_object(paths: &[String]) -> Option<IDataObject> {
    unsafe {
        let mut ids = vec![];
        for p in paths {
            let mut id = std::ptr::null_mut();
            if SHParseDisplayName(&HSTRING::from(p), None, &mut id, 0, None).is_ok() {
                ids.push(id as *const _);
            }
        }
        let r = if ids.is_empty() { None } else { SHCreateShellItemArrayFromIDLists(&ids).ok().and_then(|a| a.BindToHandler::<_, IDataObject>(None, &BHID_DataObject).ok()) };
        ids.iter().for_each(|i| CoTaskMemFree(Some(*i as *const _)));
        r
    }
}

pub fn double_click() -> f64 {
    #[link(name = "user32")]
    extern "system" {
        fn GetDoubleClickTime() -> u32;
    }
    unsafe { GetDoubleClickTime() as f64 / 1000.0 }
}
pub fn minimized(h: HWND) -> bool {
    unsafe { IsIconic(h).as_bool() }
}
/// Devuelve a Windows la memoria que no se está usando ahora mismo.
pub fn trim() {
    use windows::Win32::System::Threading::*;
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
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
/// Sólo la instalación administrada utiliza el iniciador estable.
pub fn launcher() -> Option<std::path::PathBuf> {
    let base=std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Programs").join("Liv");
    let target=base.join("versions").join(env!("CARGO_PKG_VERSION")).join("liv.exe");
    let start=base.join("Liv.exe");
    (base.is_absolute() && start.is_file() && std::env::current_exe().ok()?==target).then_some(start)
}
fn registered_exe()->Option<String>{
    launcher().or_else(||std::env::current_exe().ok()).and_then(|p|p.to_str().map(str::to_owned))
}
pub fn register() {
    let Some(exe) = registered_exe() else { return };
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
    let exe = registered_exe().map(|s|s.to_lowercase()).unwrap_or_default();
    let n = FOTOS.iter().chain(VIDEOS).filter(|e| {
        let mut b = [0u16; 520];
        let mut n = b.len() as u32;
        let r = unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_EXECUTABLE, &HSTRING::from(format!(".{e}")), &HSTRING::from("open"), Some(windows::core::PWSTR(b.as_mut_ptr())), &mut n) };
        r.is_ok() && String::from_utf16_lossy(&b[..(n as usize).saturating_sub(1)]).to_lowercase() == exe
    });
    (n.count(), FOTOS.len() + VIDEOS.len())
}

/// Abre una página de la Configuración de Windows.
pub fn settings_page(p: &str) {
    unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(format!("ms-settings:{p}")), None, None, SW_SHOWNORMAL) };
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Ole::*;

    /// Dos archivos de carpetas distintas, soltados en el receptor de carpetas del propio Windows.
    #[test]
    fn arrastre_de_varias_carpetas() {
        unsafe { OleInitialize(None).unwrap() };
        let d = std::env::temp_dir().join(format!("liv_arrastre_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for s in ["uno", "dos ñ", "destino"] {
            std::fs::create_dir_all(d.join(s)).unwrap();
        }
        let f: Vec<String> = [d.join("uno").join("a.jpg"), d.join("dos ñ").join("b é.mp4")].iter().map(|p| p.to_str().unwrap().to_string()).collect();
        f.iter().for_each(|p| std::fs::write(p, b"x").unwrap());
        let data = data_object(&f).expect("sin objeto de datos");
        unsafe {
            let it: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(d.join("destino").to_str().unwrap()), None).unwrap();
            let t: IDropTarget = it.BindToHandler(None, &BHID_SFUIObject).unwrap();
            let keys = windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS(1 | 8); // botón izquierdo y Ctrl: copiar
            let mut e = DROPEFFECT_COPY | DROPEFFECT_MOVE;
            t.DragEnter(&data, keys, POINTL::default(), &mut e).unwrap();
            assert_eq!(e, DROPEFFECT_COPY);
            t.Drop(&data, keys, POINTL::default(), &mut e).unwrap();
            let t0 = std::time::Instant::now();
            let ok = || d.join("destino/a.jpg").exists() && d.join("destino/b é.mp4").exists();
            while !ok() && t0.elapsed().as_secs() < 10 {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(ok(), "no llegaron los dos");
        }
        assert!(f.iter().all(|p| std::path::Path::new(p).exists()), "copiar no debe quitar los originales");
        let _ = std::fs::remove_dir_all(&d);
    }
}

// Windows toma la propiedad del bloque únicamente si SetClipboardData tiene éxito.
fn publish(fmt:u32, bytes:&[u8]) -> bool {
    unsafe {
        let Some(owner)=hwnd() else {return false};
        let Ok(h)=GlobalAlloc(GMEM_MOVEABLE,bytes.len()) else {return false};
        let dst=GlobalLock(h) as *mut u8;
        if !dst.is_null() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(),dst,bytes.len());
            let _=GlobalUnlock(h);
            for _ in 0..5 {
                if OpenClipboard(Some(owner)).is_ok(){
                    let ok=EmptyClipboard().is_ok() && SetClipboardData(fmt,Some(HANDLE(h.0))).is_ok();
                    let _=CloseClipboard();
                    if ok{return true}
                    break
                }
                std::thread::sleep(std::time::Duration::from_millis(6));
            }
        }
        let _=GlobalFree(Some(h));
        false
    }
}
pub fn text(s:&str)->bool {
    !s.is_empty() && publish(13,&s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<_>>())
}
pub fn pasted()->Option<String>{
    unsafe{
        OpenClipboard(hwnd()).ok()?;
        let s=GetClipboardData(13).ok().and_then(|v|{
            let h=HGLOBAL(v.0);
            let n=GlobalSize(h)/2;
            if n>16_000_000{return None}
            let ptr=GlobalLock(h) as *const u16;
            if ptr.is_null(){return None}
            let a=std::slice::from_raw_parts(ptr,n);
            let t=String::from_utf16_lossy(&a[..a.iter().position(|&c|c==0).unwrap_or(n)]);
            let _=GlobalUnlock(h);
            Some(t)
        });
        let _=CloseClipboard();
        s
    }
}
pub fn image(img:&eframe::egui::ColorImage)->bool{
    let [w,h]=img.resolution();
    let mut out=Vec::with_capacity(124+w*h*4);
    // BITMAPV5HEADER, BGRA con máscara alfa, de arriba abajo
    for word in [124u32,w as u32,(-(h as i32)) as u32,0x200001,3,(w*h*4) as u32,0,0,0,0,0xff0000,0xff00,0xff,0xff000000,0x73524742]{
        out.extend(word.to_le_bytes());
    }
    out.resize(124,0); out[108]=4;
    for c in img.pixels(){let [r,g,b,a]=c.to_srgba_unmultiplied();out.extend([b,g,r,a]);}
    publish(17,&out)
}
