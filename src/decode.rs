//! Decodificación de imágenes: WIC (rápido, reduce el JPEG mientras lo decodifica), crate `image` y el motor de video de reserva.
use crate::model::ext_of;
use crate::{probe, video::Grabber};
use eframe::egui::{Color32, ColorImage};
use std::cell::RefCell;
use std::path::Path;
use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;

pub struct Pic {
    pub img: ColorImage,
    /// Tamaño real, ya girado.
    pub w: u32,
    pub h: u32,
}

thread_local! {
    static FAC: Option<IWICImagingFactory> = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()
    };
    static GRAB: RefCell<Option<Grabber>> = const { RefCell::new(None) };
}

fn is_srgb(b: &[u8]) -> bool {
    // el perfil sRGB clásico y los de Google/Apple se nombran así en su descripción
    b.windows(4).any(|w| w == b"sRGB") || b.windows(8).any(|w| w == b"s\0R\0G\0B\0")
}

/// Convierte del perfil incrustado (Display P3, Adobe RGB…) a sRGB cuando hace falta.
unsafe fn to_srgb(f: &IWICImagingFactory, fr: &IWICBitmapFrameDecode, src: &IWICBitmapSource) -> Option<IWICBitmapSource> {
    let mut n = 0;
    fr.GetColorContexts(&mut [], &mut n).ok()?;
    if n == 0 {
        return None;
    }
    let mut v: Vec<Option<IWICColorContext>> = (0..n.min(4)).map(|_| f.CreateColorContext().ok()).collect();
    fr.GetColorContexts(&mut v, &mut n).ok()?;
    let ctx = v.into_iter().flatten().find(|x| x.GetType().map_or(false, |t| t == WICColorContextProfile))?;
    let mut len = 0;
    let _ = ctx.GetProfileBytes(&mut [], &mut len);
    let mut b = vec![0u8; len as usize];
    ctx.GetProfileBytes(&mut b, &mut len).ok()?;
    if len < 128 || is_srgb(&b) || &b[16..20] != b"RGB " {
        return None;
    }
    let dst = f.CreateColorContext().ok()?;
    dst.InitializeFromExifColorSpace(1).ok()?;
    let t = f.CreateColorTransformer().ok()?;
    t.Initialize(src, &ctx, &dst, &GUID_WICPixelFormat32bppBGRA).ok()?;
    t.cast().ok()
}

fn wic(path: &Path, max: u32) -> Option<Pic> {
    FAC.with(|f| unsafe {
        let f = f.as_ref()?;
        let dec = f.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let mut idx = 0;
        let fmt = dec.GetContainerFormat().ok()?;
        if fmt == GUID_ContainerFormatIco {
            // el icono más grande del archivo
            let mut best = 0;
            for i in 0..dec.GetFrameCount().unwrap_or(1) {
                let (mut w, mut h) = (0, 0);
                if dec.GetFrame(i).and_then(|x| x.GetSize(&mut w, &mut h)).is_ok() && w > best {
                    (best, idx) = (w, i);
                }
            }
        }
        let fr = dec.GetFrame(idx).ok()?;
        let (mut w, mut h) = (0, 0);
        fr.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let k = (max as f64 / w.max(h) as f64).min(1.0);
        let (tw, th) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
        let mut src: IWICBitmapSource = fr.cast().ok()?;
        if k < 1.0 {
            let s = f.CreateBitmapScaler().ok()?;
            s.Initialize(&src, tw, th, WICBitmapInterpolationModeFant).ok()?;
            src = s.cast().ok()?;
        }
        if let Some(s) = to_srgb(f, &fr, &src) {
            src = s;
        }
        let cv = f.CreateFormatConverter().ok()?;
        cv.Initialize(&src, &GUID_WICPixelFormat32bppPRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut img = ColorImage::filled([tw as usize, th as usize], Color32::TRANSPARENT);
        cv.CopyPixels(std::ptr::null(), tw * 4, img.as_raw_mut()).ok()?;
        // HEIF ya sale girado del códec; en el resto manda la etiqueta EXIF
        let o = if [GUID_ContainerFormatJpeg, GUID_ContainerFormatTiff, GUID_ContainerFormatWebp].contains(&fmt) {
            probe::read_exif(path).map_or(1, |e| e.orientation)
        } else {
            1
        };
        if o >= 5 {
            std::mem::swap(&mut w, &mut h);
        }
        Some(Pic { img: orient(img, o), w, h })
    })
}

pub fn orient(img: ColorImage, o: u16) -> ColorImage {
    if !(2..=8).contains(&o) {
        return img;
    }
    let [w, h] = img.resolution();
    let s = img.pixels();
    let (nw, nh) = if o >= 5 { (h, w) } else { (w, h) };
    let mut v = Vec::with_capacity(w * h);
    for y in 0..nh {
        for x in 0..nw {
            let (sx, sy) = match o {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            v.push(s[sy * w + sx]);
        }
    }
    ColorImage::new([nw, nh], v)
}

fn via_image(path: &Path, max: u32) -> Option<Pic> {
    let i = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let (w, h) = (i.width(), i.height());
    let i = if w.max(h) > max { i.thumbnail(max, max) } else { i };
    let r = i.to_rgba8();
    Some(Pic { img: ColorImage::from_rgba_unmultiplied([r.width() as usize, r.height() as usize], &r), w, h })
}

fn via_video(path: &Path, max: u32) -> Option<Pic> {
    GRAB.with(|g| {
        let mut g = g.borrow_mut();
        if g.is_none() {
            *g = Grabber::new(4).ok();
        }
        let gr = g.as_mut()?;
        let f = gr.grab(path.to_str()?, 0.0, false, max);
        gr.close();
        f.map(|f| Pic { img: f.img, w: f.w, h: f.h })
    })
}

const RAW: &[&str] = &[
    "cr2", "cr3", "crw", "nef", "nrw", "arw", "srf", "sr2", "dng", "orf", "rw2", "raf", "pef", "srw", "3fr", "dcr", "erf", "kdc",
    "mrw", "rwl", "x3f", "iiq", "mos", "mef", "gpr",
];

/// Un RAW sin códec instalado casi siempre trae dentro un JPEG a buen tamaño: se usa el mayor.
fn embedded(path: &Path, max: u32) -> Option<Pic> {
    let f = std::fs::File::open(path).ok()?;
    let b = unsafe { memmap2::Mmap::map(&f).ok()? };
    let (mut best, mut i) = ((0usize, 0usize), 0);
    while let Some(p) = b[i..].windows(3).position(|w| w == b"\xff\xd8\xff") {
        let a = i + p;
        let Some(e) = b[a..].windows(2).position(|w| w == b"\xff\xd9") else { break };
        // el final real es el último FFD9 antes del siguiente inicio
        let next = b[a + 3..].windows(3).position(|w| w == b"\xff\xd8\xff").map_or(b.len(), |n| a + 3 + n);
        let z = b[a..next].windows(2).rposition(|w| w == b"\xff\xd9").unwrap_or(e) + a + 2;
        if z - a > best.1 - best.0 {
            best = (a, z);
        }
        i = a + 3;
    }
    if best.1 - best.0 < 4096 {
        return None;
    }
    let img = crate::thumbs::from_jpeg(&b[best.0..best.1])?;
    let [w, h] = img.resolution();
    let img = orient(shrink(img, max), crate::probe::exif(&b[..b.len().min(1 << 20)]).map_or(1, |e| e.orientation));
    let r = img.resolution();
    let (w, h) = if (w > h) == (r[0] > r[1]) { (w, h) } else { (h, w) };
    Some(Pic { img, w: w as u32, h: h as u32 })
}

fn shrink(i: ColorImage, max: u32) -> ColorImage {
    let [w, h] = i.resolution();
    if w.max(h) <= max as usize {
        return i;
    }
    let k = w.max(h) as f32 / max as f32;
    let (nw, nh) = (((w as f32 / k) as usize).max(1), ((h as f32 / k) as usize).max(1));
    let raw: Vec<u8> = i.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
    let im = image::RgbImage::from_raw(w as u32, h as u32, raw).unwrap();
    let o = image::imageops::thumbnail(&im, nw as u32, nh as u32);
    ColorImage::from_rgb([nw, nh], &o)
}

/// Letras del sistema; se cargan una sola vez.
pub fn fonts() -> std::sync::Arc<resvg::usvg::fontdb::Database> {
    static FONTS: std::sync::OnceLock<std::sync::Arc<resvg::usvg::fontdb::Database>> = std::sync::OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut d = resvg::usvg::fontdb::Database::new();
            d.load_system_fonts();
            d.into()
        })
        .clone()
}

/// Un SVG sólo puede incluir imágenes de su propia carpeta. Si no, un archivo preparado podría hacer que
/// Liv leyera otros sitios del disco o abriera `\\servidor\…`, y Windows se identificaría ante ese servidor.
pub fn svg_options(dir: Option<&Path>) -> resvg::usvg::Options<'static> {
    use resvg::usvg::{ImageHrefResolver, Options};
    let usual = ImageHrefResolver::default_string_resolver();
    let near = move |href: &str, o: &Options| {
        let name = href.strip_prefix("./").unwrap_or(href);
        let plain = !name.is_empty() && !name.contains([':', '\\']) && Path::new(name).components().all(|c| matches!(c, std::path::Component::Normal(_)));
        (plain && o.resources_dir.is_some()).then(|| usual(name, o)).flatten()
    };
    Options {
        fontdb: fonts(),
        resources_dir: dir.map(|p| p.into()),
        image_href_resolver: ImageHrefResolver { resolve_data: ImageHrefResolver::default_data_resolver(), resolve_string: Box::new(near) },
        ..Default::default()
    }
}

fn svg(path: &Path, max: u32) -> Option<Pic> {
    use resvg::{tiny_skia, usvg};
    let b = std::fs::read(path).ok()?;
    let o = svg_options(path.parent());
    let t = usvg::Tree::from_data(&b, &o).ok()?;
    let (w, h) = (t.size().width(), t.size().height());
    // es vectorial: se dibuja al tamaño pedido, sin perder nitidez
    let k = (max as f32 / w.max(h)).min(8.0);
    let mut p = tiny_skia::Pixmap::new((w * k).ceil().max(1.0) as u32, (h * k).ceil().max(1.0) as u32)?;
    p.fill(tiny_skia::Color::WHITE);
    resvg::render(&t, tiny_skia::Transform::from_scale(k, k), &mut p.as_mut());
    let size = [p.width() as usize, p.height() as usize];
    Some(Pic { img: ColorImage::from_rgba_premultiplied(size, p.data()), w: w.ceil() as u32, h: h.ceil() as u32 })
}

pub fn decode(path: &Path, max: u32) -> Option<Pic> {
    let e = ext_of(path.to_str()?).to_ascii_lowercase();
    if ["tga", "qoi", "exr", "hdr", "ff", "ppm", "pgm", "pbm", "pnm"].contains(&e.as_str()) {
        return via_image(path, max).or_else(|| via_video(path, max));
    }
    if e == "svg" || e == "svgz" {
        return svg(path, max);
    }
    if ["pcx", "sgi", "ras", "xbm", "xpm", "pam", "pfm", "dpx", "jp2", "j2k", "jpx", "jpf", "j2c", "jpc"].contains(&e.as_str()) {
        return via_video(path, max).or_else(|| wic(path, max));
    }
    if RAW.contains(&e.as_str()) {
        return wic(path, max).or_else(|| embedded(path, max));
    }
    wic(path, max).or_else(|| via_video(path, max)).or_else(|| via_image(path, max))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn giros() {
        let c = |n: u8| Color32::from_gray(n);
        // 1 2 3 / 4 5 6
        let img = || ColorImage::new([3, 2], (1..=6).map(c).collect());
        let g = |o| orient(img(), o).pixels().iter().map(|p| p.r()).collect::<Vec<_>>();
        assert_eq!(g(1), [1, 2, 3, 4, 5, 6]);
        assert_eq!(g(3), [6, 5, 4, 3, 2, 1]);
        assert_eq!(g(6), [4, 1, 5, 2, 6, 3]); // 90° a la derecha
        assert_eq!(g(8), [3, 6, 2, 5, 1, 4]); // 90° a la izquierda
        assert_eq!(g(5), [1, 4, 2, 5, 3, 6]); // transpuesta
        assert_eq!(g(7), [6, 3, 5, 2, 4, 1]);
    }
}

#[cfg(test)]
mod svg_tests {
    use super::*;

    /// Lo de su carpeta se dibuja; lo de fuera, por la vía que sea, no.
    #[test]
    fn un_svg_no_sale_de_su_carpeta() {
        let base = std::env::temp_dir().join(format!("liv-svg-{}", std::process::id()));
        let (dir, other) = (base.join("a/sub"), base.join("fuera"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        for f in [base.join("a/roja.png"), dir.join("roja.png"), other.join("roja.png")] {
            image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255])).save(f).unwrap();
        }
        let out = other.join("roja.png").to_str().unwrap().to_string();
        let unc = format!("\\\\localhost\\{}", out.replacen(':', "$", 1));
        let unc2 = unc.replace('\\', "/");
        let draw = |href: &str| {
            let f = base.join("a/x.svg");
            std::fs::write(&f, format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><image href="{href}" width="8" height="8"/></svg>"#)).unwrap();
            let p = decode(&f, 8).unwrap();
            p.img.pixels()[27].g() < 100
        };
        assert!(draw("roja.png") && draw("./roja.png") && draw("sub/roja.png"));
        for h in [out.as_str(), &out.replace('\\', "/"), "../fuera/roja.png", "sub/../../fuera/roja.png", "..\\fuera\\roja.png", &unc, &unc2, &format!("file:///{out}"), "/fuera/roja.png"] {
            assert!(!draw(h), "{h}");
        }
        let _ = std::fs::remove_dir_all(base);
    }
}
