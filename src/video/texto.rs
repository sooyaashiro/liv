//! Subtítulos dibujados con Direct2D sobre la misma textura del video.
use super::subs::{unpack, Event, Kind, Span};
use std::{collections::HashMap, sync::Arc};
use windows::{
    core::*,
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        Direct3D11::*,
        DirectWrite::*,
        Dxgi::{Common::*, *},
    },
};
use windows_numerics::Vector2;

/// Gustos de la persona.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Taste {
    pub scale: f32,
    /// altura: 100 abajo del todo, 0 arriba
    pub pos: f32,
    /// contorno, en puntos de un video de 720 líneas
    pub border: f32,
    pub color: u32,
    pub bold: bool,
    /// no hacer caso del aspecto que traiga la pista
    pub force: bool,
}

/// Rectángulo en puntos: x, y, ancho, alto.
pub type Area = [f32; 4];

pub struct Text {
    dc: ID2D1DeviceContext,
    pen: ID2D1SolidColorBrush,
    dw: IDWriteFactory,
    pics: HashMap<usize, ID2D1Bitmap1>,
}
fn d2(c: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: (c >> 16 & 255) as f32 / 255.0, g: (c >> 8 & 255) as f32 / 255.0, b: (c & 255) as f32 / 255.0, a }
}

impl Text {
    pub fn new(dev: &ID3D11Device) -> Result<Text> {
        unsafe {
            let f: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?;
            let dc = f.CreateDevice(&dev.cast::<IDXGIDevice>()?)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let pen = dc.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
            Ok(Text { dc, pen, dw: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?, pics: HashMap::new() })
        }
    }

    /// Escribe `ev` sobre `to`. `pic`: dónde cae el video; `size`: la textura entera.
    pub fn draw(&mut self, to: &ID3D11Texture2D, size: (f32, f32), pic: Area, ev: &[Event], t: &Taste) -> Result<()> {
        unsafe {
            let p = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_R8G8B8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let b = self.dc.CreateBitmapFromDxgiSurface(&to.cast::<IDXGISurface>()?, Some(&p))?;
            self.dc.SetTarget(&b);
            self.dc.BeginDraw();
            // varios a la vez se apilan: los de abajo hacia arriba y los de arriba hacia abajo
            let (mut low, mut high) = (0.0, 0.0);
            for e in ev {
                match &e.kind {
                    Kind::Text(s) => self.text(s, e, size, pic, t, &mut low, &mut high)?,
                    Kind::Image(b, r) => self.image(b, *r, size, pic, t),
                    Kind::Clear => {}
                }
            }
            let r = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            r
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn text(&mut self, spans: &[Span], e: &Event, size: (f32, f32), pic: Area, t: &Taste, low: &mut f32, high: &mut f32) -> Result<()> {
        let (own, scale) = (!t.force, t.scale);
        let place = e.place;
        // el texto corriente puede usar las franjas negras; el que trae su sitio, sólo el cuadro
        let area = if own && (place.pos.is_some() || spans.iter().any(|s| s.size.is_some())) { pic } else { [0.0, 0.0, size.0, size.1] };
        let area = [area[0], area[1].max(0.0), area[2], area[3].min(size.1)];
        let base = (area[3].min(area[2] * 0.75) * 0.053).max(12.0) * t.scale;
        let s: Vec<u16> = spans.iter().flat_map(|t| t.text.encode_utf16()).collect();
        let f = self.dw.CreateTextFormat(w!("Segoe UI"), None, DWRITE_FONT_WEIGHT(if t.bold { 800 } else { 600 }), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, base, w!("es"))?;
        let make = |paint: bool| -> Result<IDWriteTextLayout> {
            let l = self.dw.CreateTextLayout(&s, &f, area[2] * 0.9, 4000.0)?;
            l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            l.SetTextAlignment([DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING][((place.an - 1) % 3) as usize])?;
            let mut at = 0;
            for t in spans {
                let g = DWRITE_TEXT_RANGE { startPosition: at, length: t.text.encode_utf16().count() as u32 };
                at += g.length;
                if t.it {
                    l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, g)?;
                }
                if own && t.size.is_some() {
                    l.SetFontWeight(DWRITE_FONT_WEIGHT(if t.bo { 700 } else { 400 }), g)?;
                } else if t.bo {
                    l.SetFontWeight(DWRITE_FONT_WEIGHT(800), g)?;
                }
                if own {
                    if let Some(z) = t.size {
                        // ASS mide la línea entera; aquí se mide la letra
                        l.SetFontSize((z * pic[3] * 0.86 * scale).max(4.0), g)?;
                    }
                    if let Some(n) = &t.font {
                        l.SetFontFamilyName(&HSTRING::from(&**n), g)?;
                    }
                    if let (Some(c), true) = (t.col, paint) {
                        l.SetDrawingEffect(&self.dc.CreateSolidColorBrush(&d2(c, 1.0), None)?, g)?;
                    }
                }
            }
            Ok(l)
        };
        let l = make(false)?;
        let mut m = DWRITE_TEXT_METRICS::default();
        l.GetMetrics(&mut m)?;
        let row = (place.an - 1) / 3;
        let lift = (100.0 - t.pos) / 100.0 * size.1;
        let mut x = area[0] + area[2] * 0.05;
        let mut y = match row {
            0 => {
                *low += m.height;
                area[1] + area[3] - *low - if own && place.margin > 0.0 { (place.margin * pic[3]).max(lift - (size.1 - area[1] - area[3])) } else { lift }
            }
            1 => area[1] + (area[3] - m.height) / 2.0,
            _ => {
                *high += m.height;
                area[1] + *high - m.height + if own && place.margin > 0.0 { place.margin * pic[3] } else { size.1 * 0.03 }
            }
        };
        if let Some((px, py)) = place.pos.filter(|_| own) {
            let (px, py) = (pic[0] + px * pic[2], pic[1] + py * pic[3]);
            x = px - [m.left, m.left + m.width / 2.0, m.left + m.width][((place.an - 1) % 3) as usize];
            y = py - [m.height, m.height / 2.0, 0.0][row as usize];
        }
        let (ec, w) = place.edge.filter(|_| own).map_or((0, t.border / 720.0 * area[3].min(area[2] * 0.75)), |(c, w)| (c, w * pic[3]));
        if w > 0.2 {
            self.pen.SetColor(&d2(ec, 0.92));
            for i in 0..16 {
                let (s, c) = (i as f32 * std::f32::consts::TAU / 16.0).sin_cos();
                self.dc.DrawTextLayout(Vector2 { X: x + c * w, Y: y + s * w }, &l, &self.pen, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            self.pen.SetColor(&d2(0, 0.45));
            self.dc.DrawTextLayout(Vector2 { X: x + w * 0.8, Y: y + w * 1.8 }, &l, &self.pen, D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
        self.pen.SetColor(&d2(t.color, 1.0));
        self.dc.DrawTextLayout(Vector2 { X: x, Y: y }, &make(true)?, &self.pen, D2D1_DRAW_TEXT_OPTIONS_NONE);
        Ok(())
    }

    unsafe fn image(&mut self, b: &Arc<Vec<u8>>, [x, y, w, h, cw, ch]: [i32; 6], size: (f32, f32), pic: Area, t: &Taste) {
        let k = Arc::as_ptr(b) as usize;
        if !self.pics.contains_key(&k) {
            if self.pics.len() > 6 {
                self.pics.clear();
            }
            let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_R8G8B8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
            let raw = unpack(b);
            if raw.len() < (w * h * 4) as usize {
                return;
            }
            if let Ok(t) = self.dc.CreateBitmap(D2D_SIZE_U { width: w as u32, height: h as u32 }, Some(raw.as_ptr() as _), w as u32 * 4, &p) {
                self.pics.insert(k, t);
            }
        }
        if let Some(b) = self.pics.get(&k) {
            let z = (pic[2] / cw as f32).max(1e-3);
            // las barras de Liv los empujan hacia arriba sólo si los taparían
            let bottom = pic[1] + pic[3] - (ch - y - h) as f32 * z;
            let push = (bottom - size.1 * t.pos / 100.0).max(0.0) * (t.pos < 95.0) as i32 as f32;
            let (l, top) = (pic[0] + x as f32 * z, bottom - h as f32 * z - push);
            let r = D2D_RECT_F { left: l, top, right: l + w as f32 * z, bottom: top + h as f32 * z };
            self.dc.DrawBitmap(b, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
        }
    }
    /// Olvida las imágenes del video anterior.
    pub fn forget(&mut self) {
        self.pics.clear();
    }
}
