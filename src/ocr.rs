//! Lectura del texto de una imagen con el reconocedor que trae Windows. Todo ocurre en el equipo.
use crate::decode;
use eframe::egui::{Color32, ColorImage, Pos2, Rect};
use std::sync::mpsc::Receiver;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

pub struct Word {
    pub line: usize,
    pub text: String,
    /// fracción de la imagen tal como se ve
    pub r: Rect,
}
pub struct Text {
    pub words: Vec<Word>,
    pub lang: String,
}
impl Text {
    /// Texto de las palabras `a..=b`, con sus saltos de línea.
    pub fn slice(&self, a: usize, b: usize) -> String {
        let mut s = String::new();
        let mut last = None;
        for w in self.words.iter().take(b + 1).skip(a) {
            if let Some(l) = last {
                s.push(if l == w.line { ' ' } else { '\n' });
            }
            last = Some(w.line);
            s += &w.text;
        }
        s
    }
    pub fn all(&self) -> String {
        self.slice(0, self.words.len())
    }
    /// La palabra más cercana, dando más peso a acertar la línea.
    pub fn near(&self, p: Pos2, aspect: f32) -> Option<usize> {
        let d = |r: &Rect| {
            let dx = (r.left() - p.x).max(p.x - r.right()).max(0.0) * aspect;
            let dy = (r.top() - p.y).max(p.y - r.bottom()).max(0.0);
            dx + dy * 4.0
        };
        (0..self.words.len()).min_by(|a, b| d(&self.words[*a].r).total_cmp(&d(&self.words[*b].r)))
    }
}

/// Lo que se está leyendo o ya se leyó de la foto a la vista.
pub struct Reading {
    pub key: (String, i32, bool),
    pub rx: Receiver<Result<Text, String>>,
    pub got: Option<Result<Text, String>>,
    /// selección: palabra donde empezó y donde va
    pub sel: Option<(usize, usize)>,
    pub drag: bool,
}
impl Reading {
    pub fn start(ctx: &eframe::egui::Context, path: &str, rot: i32, flip: bool) -> Reading {
        let (tx, rx) = std::sync::mpsc::channel();
        let (p, c) = (path.to_string(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(read(&p, rot, flip));
            c.request_repaint();
        });
        Reading { key: (path.into(), rot, flip), rx, got: None, sel: None, drag: false }
    }
    pub fn picked(&self) -> Option<String> {
        let (Some(Ok(t)), Some((a, b))) = (&self.got, self.sel) else { return None };
        Some(t.slice(a.min(b), a.max(b)))
    }
}

/// Agranda lo pequeño: el reconocedor falla con letras de menos de unos 20 puntos de alto.
fn enlarge(i: ColorImage) -> ColorImage {
    let [w, h] = i.resolution();
    let k = (3000.0 / w.max(h) as f32).min(3.0);
    if k < 1.25 {
        return i;
    }
    let (nw, nh) = ((w as f32 * k) as usize, (h as f32 * k) as usize);
    let px = i.pixels();
    let mut out = vec![Color32::WHITE; nw * nh];
    crate::edit::rows(px, &mut out, nw, |px, y, row| {
        for (x, o) in row.iter_mut().enumerate() {
            *o = crate::edit::sample(px, w, h, (x as f32 + 0.5) / k, (y as f32 + 0.5) / k);
        }
    });
    ColorImage::new([nw, nh], out)
}

fn read(path: &str, rot: i32, flip: bool) -> Result<Text, String> {
    let mut img = decode::decode(std::path::Path::new(path), 5000).ok_or("no se pudo leer la foto")?.img;
    if flip {
        img = decode::orient(img, 2);
    }
    img = match rot.rem_euclid(4) {
        1 => decode::orient(img, 6),
        2 => decode::orient(img, 3),
        3 => decode::orient(img, 8),
        _ => img,
    };
    recognize(enlarge(img)).map_err(|e| e.message())
}

fn recognize(img: ColorImage) -> windows::core::Result<Text> {
    let [w, h] = img.resolution();
    // sobre blanco: lo transparente no debe leerse como negro
    let bgra: Vec<u8> = img.pixels().iter().flat_map(|c| { let v = 255 - c.a(); [c.b().saturating_add(v), c.g().saturating_add(v), c.r().saturating_add(v), 255] }).collect();
    let d = DataWriter::new()?;
    d.WriteBytes(&bgra)?;
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&d.DetachBuffer()?, BitmapPixelFormat::Bgra8, w as i32, h as i32)?;
    // con varios idiomas instalados se queda la lectura que más letras reconoce
    let mut best: Option<(usize, Text)> = None;
    let mut err = None;
    let langs: Vec<Language> = OcrEngine::AvailableRecognizerLanguages()?.into_iter().take(6).collect();
    for l in langs {
        let one = || -> windows::core::Result<Text> {
            let r = OcrEngine::TryCreateFromLanguage(&l)?.RecognizeAsync(&bmp)?.join()?;
            // si el texto está inclinado, las cajas vienen enderezadas: se devuelven a su sitio
            let ang = r.TextAngle().and_then(|a| a.Value()).unwrap_or(0.0).to_radians() as f32;
            let (s, c) = ang.sin_cos();
            let mut words = vec![];
            for (n, line) in r.Lines()?.into_iter().enumerate() {
                for x in line.Words()? {
                    let q = x.BoundingRect()?;
                    let mid = eframe::egui::vec2(q.X + q.Width / 2.0 - w as f32 / 2.0, q.Y + q.Height / 2.0 - h as f32 / 2.0);
                    let mid = eframe::egui::pos2(mid.x * c - mid.y * s + w as f32 / 2.0, mid.x * s + mid.y * c + h as f32 / 2.0);
                    let r = Rect::from_center_size(mid, eframe::egui::vec2(q.Width, q.Height));
                    let f = |p: Pos2| Pos2::new(p.x / w as f32, p.y / h as f32);
                    words.push(Word { line: n, text: x.Text()?.to_string(), r: Rect::from_min_max(f(r.min), f(r.max)) });
                }
            }
            Ok(Text { words, lang: l.DisplayName()?.to_string() })
        };
        match one() {
            Ok(t) => {
                let n = t.words.iter().flat_map(|w| w.text.chars()).filter(|c| c.is_alphanumeric()).count();
                if best.as_ref().map_or(true, |b| n > b.0) {
                    best = Some((n, t));
                }
            }
            Err(e) => err = Some(e),
        }
    }
    match (best, err) {
        (Some(b), _) => Ok(b.1),
        (None, Some(e)) => Err(e),
        _ => Ok(Text { words: vec![], lang: "ninguno instalado".into() }),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lee_ingles_y_espanol() {
        use crate::marks::*;
        let mut px = vec![eframe::egui::Color32::WHITE; 900 * 260];
        let id = crate::edit::Aff([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let m = Mark { kind: Kind::Text, pts: vec![[30.0, 30.0, 1.0]], col: eframe::egui::Color32::BLACK, op: 1.0, w: 34.0, fill: false, text: "The quick brown fox jumps\nEl niño comió piñas en otoño".into(), to_src: id };
        draw(&[m], &mut px, 900, 260, &id);
        let t = super::recognize(super::enlarge(eframe::egui::ColorImage::new([900, 260], px))).unwrap();
        if t.words.is_empty() && t.lang.starts_with("ninguno") {
            return; // equipo sin reconocedor
        }
        let s = t.all();
        assert!(s.contains("quick brown fox") && s.contains("niño") && s.contains('\n'), "{s}");
        assert!((t.words[0].r.left() * 900.0 - 30.0).abs() < 8.0, "{:?}", t.words[0].r);
    }
}
