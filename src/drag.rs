//! Arrastre de archivos hacia otros programas. Junto al puntero va una tarjeta con la miniatura y un aviso que
//! dice en cada momento si ahí se puede soltar y qué pasará.
use crate::winutil::data_object;
use eframe::egui::ColorImage;
use resvg::{tiny_skia, usvg};
use std::cell::RefCell;
use windows::core::{implement, w, BOOL, HRESULT, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Copy,
    Move,
    Link,
    No,
    Own,
}
impl State {
    fn look(self) -> (&'static str, &'static str, &'static str) {
        match self {
            State::Copy => ("Copiar aquí", "#1f9d6b", "M-4.5 0H4.5M0 -4.5V4.5"),
            State::Move => ("Mover aquí", "#7c5ce0", "M-4.5 0H4.5M1 -3.8L4.8 0L1 3.8"),
            State::Link => ("Crear acceso directo", "#2f7fd6", "M-3.5 3.5L3.5 -3.5M-1.5 -3.5H3.5V1.5"),
            State::No => ("Aquí no se puede", "#d9444a", "M-3.6 -3.6L3.6 3.6M3.6 -3.6L-3.6 3.6"),
            State::Own => ("Llévalo fuera de Liv", "#5b5470", "M-3.5 3.5L3.5 -3.5M-1.5 -3.5H3.5V1.5"),
        }
    }
}

fn dpi() -> f32 {
    #[link(name = "user32")]
    extern "system" {
        fn GetDpiForSystem() -> u32;
    }
    unsafe { GetDpiForSystem() as f32 / 96.0 }
}

/// Sólo las letras de la interfaz: cargar todas las del sistema retrasaría el primer arrastre.
fn fonts() -> std::sync::Arc<usvg::fontdb::Database> {
    static F: std::sync::OnceLock<std::sync::Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        let mut d = usvg::fontdb::Database::new();
        let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
        for f in ["seguisb.ttf", "segoeui.ttf"] {
            let _ = d.load_font_file(format!("{dir}{f}"));
        }
        d.into()
    })
    .clone()
}

/// La tarjeta completa, premultiplicada.
fn card(img: Option<&ColorImage>, n: usize, st: State, k: f32) -> Option<tiny_skia::Pixmap> {
    use tiny_skia::*;
    let (tw, th) = img.map_or((0.0, 0.0), |i| {
        let [w, h] = i.resolution();
        let z = (148.0 / w.max(h).max(1) as f32).min(1.0);
        ((w as f32 * z).max(40.0), (h as f32 * z).max(40.0))
    });
    let (txt, col, path) = st.look();
    let o = usvg::Options { fontdb: fonts(), ..Default::default() };
    let text = |s: &str, x: f32, y: f32, z: f32| format!(r##"<text x="{x}" y="{y}" font-family="Segoe UI" font-weight="600" font-size="{z}" fill="#fff">{s}</text>"##);
    let wide = |s: &str, z: f32| {
        let t = usvg::Tree::from_str(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="900" height="50">{}</svg>"#, text(s, 0.0, 30.0, z)), &o).ok()?;
        Some(t.root().abs_bounding_box().right())
    };
    let pw = wide(txt, 12.5)? + 42.0;
    let top = if img.is_some() { th + 8.0 } else { 2.0 };
    let (w, h) = (tw.max(pw) + 12.0, top + 36.0);
    let mut pm = Pixmap::new((w * k).ceil() as u32, (h * k).ceil() as u32)?;
    if let Some(i) = img {
        let [iw, ih] = i.resolution();
        let mut src = Pixmap::new(iw as u32, ih as u32)?;
        src.data_mut().chunks_exact_mut(4).zip(i.pixels()).for_each(|(o, c)| o.copy_from_slice(&c.to_array()));
        let fit = Transform::from_row(tw / iw as f32, 0.0, 0.0, th / ih as f32, 4.0, 4.0).post_scale(k, k);
        let paint = Paint { shader: Pattern::new(src.as_ref(), SpreadMode::Pad, FilterQuality::Bicubic, 1.0, fit), anti_alias: true, ..Default::default() };
        let r = usvg::Tree::from_str(&format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><rect x="3" y="5" width="{}" height="{}" rx="12" fill="#000" fill-opacity="0.28"/></svg>"##, tw + 2.0, th + 1.0), &o).ok()?;
        resvg::render(&r, Transform::from_scale(k, k), &mut pm.as_mut());
        let mut b = PathBuilder::new();
        let (x0, y0, x1, y1, q) = (4.0 * k, 4.0 * k, (4.0 + tw) * k, (4.0 + th) * k, 10.0 * k);
        b.move_to(x0 + q, y0);
        b.line_to(x1 - q, y0);
        b.quad_to(x1, y0, x1, y0 + q);
        b.line_to(x1, y1 - q);
        b.quad_to(x1, y1, x1 - q, y1);
        b.line_to(x0 + q, y1);
        b.quad_to(x0, y1, x0, y1 - q);
        b.line_to(x0, y0 + q);
        b.quad_to(x0, y0, x0 + q, y0);
        b.close();
        pm.fill_path(&b.finish()?, &paint, FillRule::Winding, Transform::identity(), None);
    }
    let mut s = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><rect x="4" y="{}" width="{pw}" height="28" rx="14" fill="#000" fill-opacity="0.22"/><rect x="4" y="{top}" width="{pw}" height="28" rx="14" fill="{col}"/><circle cx="18" cy="{}" r="9" fill="#fff" fill-opacity="0.24"/><path transform="translate(18 {})" d="{path}" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"##, top + 2.0, top + 14.0, top + 14.0);
    s += &text(txt, 33.0, top + 18.5, 12.5);
    if n > 1 {
        let t = crate::model::miles(n);
        let nw = wide(&t, 12.0)? + 14.0;
        let x = (4.0 + tw.max(nw) - nw - 5.0).max(4.0);
        s += &format!(r##"<rect x="{x}" y="9" width="{nw}" height="20" rx="10" fill="#7c5ce0"/>"##);
        s += &text(&t, x + 7.0, 23.4, 12.0);
    }
    s += "</svg>";
    resvg::render(&usvg::Tree::from_str(&s, &o).ok()?, Transform::from_scale(k, k), &mut pm.as_mut());
    Some(pm)
}

struct Card {
    win: HWND,
    img: Option<ColorImage>,
    n: usize,
    k: f32,
    now: Option<State>,
}
unsafe extern "system" fn proc(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, a, b) }
}
impl Card {
    fn new(img: Option<ColorImage>, n: usize) -> Option<Card> {
        unsafe {
            let class = w!("LivTarjeta");
            let wc = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: class, ..Default::default() };
            RegisterClassW(&wc); // la segunda vez falla sin más: ya existe
            // transparente al ratón: lo que hay debajo sigue recibiendo el arrastre
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let win = CreateWindowExW(ex, class, PCWSTR::null(), WS_POPUP, 0, 0, 1, 1, None, None, None, None).ok()?;
            Some(Card { win, img, n, k: dpi(), now: None })
        }
    }
    fn show(&mut self, st: State) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
            let at = POINT { x: p.x + (14.0 * self.k) as i32, y: p.y + (16.0 * self.k) as i32 };
            if self.now == Some(st) {
                let _ = SetWindowPos(self.win, Some(HWND_TOPMOST), at.x, at.y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                return;
            }
            self.now = Some(st);
            let Some(pm) = card(self.img.as_ref(), self.n, st, self.k) else { return };
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else { return };
            let out = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
            out.chunks_exact_mut(4).zip(pm.data().chunks_exact(4)).for_each(|(o, c)| o.copy_from_slice(&[c[2], c[1], c[0], c[3]]));
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, bmp.into());
            let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 240, AlphaFormat: 1 };
            let _ = UpdateLayeredWindow(self.win, None, Some(&at), Some(&SIZE { cx: w, cy: h }), Some(dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
            let _ = ShowWindow(self.win, SW_SHOWNOACTIVATE);
            SelectObject(dc, old);
            let _ = DeleteDC(dc);
            let _ = DeleteObject(bmp.into());
        }
    }
}
impl Drop for Card {
    fn drop(&mut self) {
        unsafe { let _ = DestroyWindow(self.win); }
    }
}

#[implement(IDropSource)]
struct Source {
    card: RefCell<Option<Card>>,
    own: Option<HWND>,
    button: u32,
}
impl Source {
    /// ¿El puntero sigue sobre la propia Liv?
    fn home(&self) -> bool {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
            self.own.map_or(false, |o| GetAncestor(WindowFromPoint(p), GA_ROOT) == o)
        }
    }
}
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, esc: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if esc.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & self.button == 0 {
            if self.home() { DRAGDROP_S_CANCEL } else { DRAGDROP_S_DROP }
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, e: DROPEFFECT) -> HRESULT {
        let home = self.home();
        let has = |x: DROPEFFECT| e.0 & x.0 != 0;
        let st = if home { State::Own } else if has(DROPEFFECT_MOVE) { State::Move } else if has(DROPEFFECT_COPY) { State::Copy } else if has(DROPEFFECT_LINK) { State::Link } else { State::No };
        if let Some(c) = self.card.borrow_mut().as_mut() {
            c.show(st);
        }
        if home {
            unsafe { SetCursor(LoadCursorW(None, IDC_ARROW).ok()) };
            return S_OK;
        }
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Arrastra archivos como el Explorador: Ctrl copia, Mayús mueve. No vuelve hasta soltar; se llama desde el hilo de
/// la ventana, que es donde OLE atiende el ratón. `only_copy`: nunca se lleva el original.
pub fn files(h: Option<HWND>, paths: &[String], img: Option<ColorImage>, right: bool, only_copy: bool) {
    let Some(data) = data_object(paths) else { return };
    let src: IDropSource = Source { card: RefCell::new(Card::new(img, paths.len())), own: h, button: if right { 2 } else { 1 } }.into();
    let can = if only_copy { DROPEFFECT_COPY } else { DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK };
    let mut e = DROPEFFECT::default();
    let r = unsafe { DoDragDrop(&data, &src, can, &mut e) };
    if r.is_err() {
        crate::model::anota(&format!("arrastre: {r:?}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Color32;
    /// Con LIV_VER deja las tarjetas en archivos para mirarlas.
    #[test]
    fn tarjetas() {
        let img = ColorImage::new([320, 200], (0..320 * 200).map(|i| Color32::from_rgb((i % 320 * 255 / 320) as u8, (i / 320 * 255 / 200) as u8, 180)).collect());
        for (i, st) in [State::Copy, State::Move, State::Link, State::No, State::Own].into_iter().enumerate() {
            let p = card(if i == 2 { None } else { Some(&img) }, [1, 27, 1, 1234, 1][i], st, 1.5).unwrap();
            assert_eq!(p.data()[3], 0, "esquina transparente");
            assert!(p.pixels().iter().any(|c| c.alpha() == 255));
            if let Ok(d) = std::env::var("LIV_VER") {
                p.save_png(format!("{d}/tarjeta{i}.png")).unwrap();
            }
        }
    }

    /// La tarjeta aparece junto al puntero, cambia con lo que admite el destino y desaparece al terminar.
    #[test]
    fn avisa_si_se_puede_soltar() {
        unsafe {
            OleInitialize(None).unwrap();
            let c = Card::new(Some(ColorImage::filled([64, 48], Color32::GRAY)), 1).unwrap();
            let win = c.win;
            let s = windows::core::ComObject::new(Source { card: RefCell::new(Some(c)), own: None, button: 1 });
            for (e, st) in [(DROPEFFECT_NONE, State::No), (DROPEFFECT_COPY, State::Copy), (DROPEFFECT_MOVE, State::Move), (DROPEFFECT_LINK, State::Link)] {
                assert_eq!(s.GiveFeedback(e), DRAGDROP_S_USEDEFAULTCURSORS);
                assert_eq!(s.card.borrow().as_ref().unwrap().now, Some(st));
                let mut r = RECT::default();
                GetWindowRect(win, &mut r).unwrap();
                assert!(IsWindowVisible(win).as_bool() && r.right - r.left > 60 && r.bottom - r.top > 60, "{r:?}");
            }
            assert_eq!(s.QueryContinueDrag(BOOL(1), MODIFIERKEYS_FLAGS(1)), DRAGDROP_S_CANCEL);
            assert_eq!(s.QueryContinueDrag(BOOL(0), MODIFIERKEYS_FLAGS(1)), S_OK);
            assert_eq!(s.QueryContinueDrag(BOOL(0), MODIFIERKEYS_FLAGS(0)), DRAGDROP_S_DROP);
            drop(s);
            assert!(!IsWindow(Some(win)).as_bool(), "la tarjeta se quedó en pantalla");
        }
    }
}
