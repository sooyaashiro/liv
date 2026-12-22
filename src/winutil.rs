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

/// Imagen que acompaña al puntero: la miniatura con esquinas redondeadas y, si son varios, cuántos.
unsafe fn drag_bitmap(img: &eframe::egui::ColorImage, n: usize) -> Option<(windows::Win32::Graphics::Gdi::HBITMAP, i32, i32)> {
    use windows::Win32::Graphics::Gdi::*;
    let [iw, ih] = img.resolution();
    if iw == 0 || ih == 0 {
        return None;
    }
    let k = (132.0 / iw.max(ih) as f32).min(1.0);
    let (w, h) = (((iw as f32 * k) as i32).max(24), ((ih as f32 * k) as i32).max(24));
    let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
    let mut bits = std::ptr::null_mut();
    let bmp = unsafe { CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
    if bits.is_null() {
        return None;
    }
    let out = unsafe { std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize) };
    let px = img.pixels();
    // etiqueta con el número, en cifras de 3×5 puntos
    const DIG: [u16; 10] = [0x7B6F, 0x2C97, 0x73E7, 0x73CF, 0x5BC9, 0x79CF, 0x79EF, 0x7249, 0x7BEF, 0x7BCF];
    let txt: Vec<usize> = if n > 1 { n.min(9999).to_string().bytes().map(|b| (b - b'0') as usize).collect() } else { vec![] };
    let bw = txt.len() as i32 * 8 + 8;
    let bx = w - bw - 5;
    for y in 0..h {
        for x in 0..w {
            // promedio del bloque de origen que cae en este punto
            let (x0, x1) = ((x as usize * iw) / w as usize, (((x as usize + 1) * iw) / w as usize).min(iw));
            let (y0, y1) = ((y as usize * ih) / h as usize, (((y as usize + 1) * ih) / h as usize).min(ih));
            let (mut c, mut m) = ([0u32; 3], 0);
            for yy in y0..y1.max(y0 + 1) {
                for xx in x0..x1.max(x0 + 1) {
                    let p = px[yy * iw + xx];
                    c = [c[0] + p.r() as u32, c[1] + p.g() as u32, c[2] + p.b() as u32];
                    m += 1;
                }
            }
            c = c.map(|v| v / m);
            let (dx, dy) = ((9 - x).max(x - (w - 10)).max(0) as f32, (9 - y).max(y - (h - 10)).max(0) as f32);
            let mut a = (9.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) * 0.9;
            let (tx, ty) = (x - bx, y - 5);
            if n > 1 && (0..bw).contains(&tx) && (0..18).contains(&ty) {
                (c, a) = ([0x7c, 0x5c, 0xe0], 1.0);
                let (gx, gy) = (tx - 5, ty - 4);
                if gx >= 0 && (0..10).contains(&gy) && gx % 8 < 6 {
                    if let Some(d) = txt.get((gx / 8) as usize) {
                        if DIG[*d] >> (14 - (gy / 2 * 3 + gx % 8 / 2)) & 1 == 1 {
                            c = [255; 3];
                        }
                    }
                }
            }
            let q = |v: u32| (v as f32 * a) as u32;
            out[(y * w + x) as usize] = ((a * 255.0) as u32) << 24 | q(c[0]) << 16 | q(c[1]) << 8 | q(c[2]);
        }
    }
    Some((bmp, w, h))
}

/// Objeto de datos del propio Explorador para esos archivos, aunque estén en carpetas distintas.
fn data_object(paths: &[String]) -> Option<IDataObject> {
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

/// Arrastra archivos hacia otros programas, igual que el Explorador: Ctrl copia, Mayús mueve. No vuelve hasta
/// soltar; se llama desde el hilo de la ventana, que es donde OLE atiende el ratón.
pub fn drag_files(h: Option<HWND>, paths: &[String], img: Option<eframe::egui::ColorImage>) {
    use windows::Win32::System::Ole::*;
    let Some(data) = data_object(paths) else { return };
    unsafe {
        if let Some((bmp, w, hh)) = img.and_then(|i| drag_bitmap(&i, paths.len())) {
            let di = SHDRAGIMAGE { sizeDragImage: SIZE { cx: w, cy: hh }, ptOffset: POINT { x: w / 2, y: hh - 12 }, hbmpDragImage: bmp, crColorKey: COLORREF(u32::MAX) };
            let ok = CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).and_then(|d| d.InitializeFromBitmap(&di, &data));
            if ok.is_err() {
                let _ = windows::Win32::Graphics::Gdi::DeleteObject(bmp.into());
            }
        }
        if let Err(e) = SHDoDragDrop(h, &data, None::<&IDropSource>, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK) {
            crate::model::anota(&format!("arrastre: {e}"));
        }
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
        let img = eframe::egui::ColorImage::filled([320, 200], eframe::egui::Color32::from_rgb(90, 160, 120));
        unsafe {
            let (bmp, w, h) = drag_bitmap(&img, 27).unwrap();
            assert_eq!((w, h), (132, 82));
            let di = SHDRAGIMAGE { sizeDragImage: SIZE { cx: w, cy: h }, ptOffset: POINT { x: w / 2, y: h - 12 }, hbmpDragImage: bmp, crColorKey: COLORREF(u32::MAX) };
            let help: IDragSourceHelper = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).unwrap();
            help.InitializeFromBitmap(&di, &data).unwrap();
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

    /// Con LIV_VER deja la imagen del puntero en un archivo para mirarla.
    #[test]
    fn imagen_del_puntero() {
        use windows::Win32::Graphics::Gdi::*;
        let px = (0..320 * 200).map(|i| eframe::egui::Color32::from_rgb((i % 320 * 255 / 320) as u8, (i / 320 * 255 / 200) as u8, 180)).collect();
        let (b, w, h) = unsafe { drag_bitmap(&eframe::egui::ColorImage::new([320, 200], px), 1234567890 % 10000).unwrap() };
        let mut o = BITMAP::default();
        unsafe { GetObjectW(b.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut o as *mut _ as *mut _)) };
        let s = unsafe { std::slice::from_raw_parts(o.bmBits as *const u32, (w * h) as usize) };
        assert_eq!(s[0] >> 24, 0, "esquina transparente");
        assert!(s[(h / 2 * w + w / 2) as usize] >> 24 > 200);
        if let Ok(f) = std::env::var("LIV_VER") {
            let v: Vec<u8> = s.iter().flat_map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8, (c >> 24) as u8]).collect();
            image::RgbaImage::from_raw(w as u32, h as u32, v).unwrap().save(f).unwrap();
        }
        unsafe { let _ = DeleteObject(b.into()); }
    }
}
