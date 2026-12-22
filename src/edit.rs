//! Motor de edición de fotos: recorte, giro, luz, color y filtros. La vista previa y el guardado usan el mismo cálculo.
use crate::model::{civil, ext_of, split_path};
use crate::marks::{self, Mark};
use crate::{decode, probe};
use eframe::egui::{Color32, ColorImage, Context};
use std::path::Path;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Condvar, Mutex};

pub const BRI: usize = 0;
pub const CON: usize = 1;
pub const HIG: usize = 2;
pub const SHA: usize = 3;
pub const TEM: usize = 4;
pub const TIN: usize = 5;
pub const SAT: usize = 6;
pub const VIB: usize = 7;
pub const CLA: usize = 8;
pub const NIT: usize = 9;
pub const VIN: usize = 10;
pub const MAT: usize = 11;
const N: usize = 12;

#[derive(Clone, Copy, PartialEq, Debug)]
#[derive(serde::Serialize,serde::Deserialize)]
pub struct Params {
    /// voltear en horizontal, luego cuartos de vuelta a la derecha, luego `ang` grados
    pub flip: bool,
    pub rot: u8,
    pub ang: f32,
    /// izquierda, arriba, derecha, abajo, como fracción del cuadro ya girado
    pub crop: [f32; 4],
    /// ajustes de -100 a 100
    pub v: [f32; N],
    pub fil: usize,
    pub fk: f32,
}
impl Default for Params {
    fn default() -> Self {
        Params { flip: false, rot: 0, ang: 0.0, crop: [0.0, 0.0, 1.0, 1.0], v: [0.0; N], fil: 0, fk: 100.0 }
    }
}

pub struct Filter {
    pub name: &'static str,
    v: [f32; N],
    /// tinte de sombras y de luces
    lo: [f32; 3],
    hi: [f32; 3],
}
const Z: [f32; 3] = [0.0; 3];
//                                                  bri  con   luc   som   tem   tin   sat   vib  cla  nit  viñ  mate
pub const FILTERS: [Filter; 12] = [
    Filter { name: "Original", v: [0.0; N], lo: Z, hi: Z },
    Filter { name: "Lavanda", v: [6.0, -6.0, 0.0, 12.0, -6.0, 10.0, -14.0, 10.0, 0.0, 0.0, 0.0, 16.0], lo: [0.050, 0.010, 0.110], hi: [0.030, -0.005, 0.045] },
    Filter { name: "Vivo", v: [4.0, 16.0, -10.0, 12.0, 0.0, 0.0, 10.0, 38.0, 16.0, 0.0, 0.0, 0.0], lo: Z, hi: Z },
    Filter { name: "Cálido", v: [4.0, 6.0, -8.0, 8.0, 34.0, 4.0, 2.0, 14.0, 0.0, 0.0, 0.0, 0.0], lo: Z, hi: [0.020, 0.008, -0.02] },
    Filter { name: "Frío", v: [2.0, 8.0, 0.0, 6.0, -32.0, 0.0, -4.0, 12.0, 6.0, 0.0, 0.0, 0.0], lo: [-0.01, 0.0, 0.03], hi: Z },
    Filter { name: "Cine", v: [-2.0, 18.0, -18.0, 8.0, 6.0, 0.0, -10.0, 8.0, 12.0, 0.0, 22.0, 6.0], lo: [-0.035, 0.012, 0.050], hi: [0.045, 0.012, -0.035] },
    Filter { name: "Mate", v: [4.0, -10.0, -14.0, 10.0, 4.0, 0.0, -18.0, 0.0, 0.0, 0.0, 0.0, 42.0], lo: [0.01, 0.01, 0.02], hi: Z },
    Filter { name: "Retro", v: [4.0, -4.0, -12.0, 6.0, 24.0, -6.0, -20.0, 0.0, 0.0, 0.0, 26.0, 34.0], lo: [0.035, 0.0, 0.03], hi: [0.035, 0.02, -0.05] },
    Filter { name: "Sueño", v: [14.0, -14.0, -10.0, 20.0, 8.0, 12.0, -6.0, 10.0, -34.0, 0.0, -10.0, 14.0], lo: [0.03, 0.0, 0.04], hi: [0.03, 0.0, 0.015] },
    Filter { name: "B y N", v: [2.0, 12.0, -6.0, 6.0, 0.0, 0.0, -100.0, 0.0, 12.0, 0.0, 0.0, 0.0], lo: Z, hi: Z },
    Filter { name: "Noir", v: [-8.0, 42.0, 0.0, -14.0, 0.0, 0.0, -100.0, 0.0, 26.0, 0.0, 34.0, 0.0], lo: Z, hi: Z },
    Filter { name: "Sepia", v: [4.0, 4.0, -8.0, 6.0, 0.0, 0.0, -100.0, 0.0, 0.0, 0.0, 14.0, 14.0], lo: [0.050, 0.012, -0.04], hi: [0.055, 0.010, -0.075] },
];

/// Transformación afín: x' = a·x + b·y + c ; y' = d·x + e·y + f
#[derive(Clone, Copy, PartialEq, Debug)]
#[derive(serde::Serialize,serde::Deserialize)]
pub struct Aff(pub [f32; 6]);
impl Aff {
    #[inline]
    pub fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let m = &self.0;
        (m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5])
    }
    pub fn inv(&self) -> Aff {
        let [a, b, c, d, e, f] = self.0;
        let k = 1.0 / (a * e - b * d);
        Aff([e * k, -b * k, (b * f - e * c) * k, -d * k, a * k, (d * c - a * f) * k])
    }
}

impl Params {
    /// Medidas del cuadro tras los cuartos de vuelta.
    pub fn frame(&self, w: f32, h: f32) -> (f32, f32) {
        if self.rot % 2 == 1 { (h, w) } else { (w, h) }
    }
    /// Del cuadro girado a la foto original, en píxeles. Al enderezar se acerca lo justo para no dejar esquinas vacías.
    pub fn to_src(&self, w: f32, h: f32) -> Aff {
        let (fw, fh) = self.frame(w, h);
        let (s, c) = self.ang.to_radians().sin_cos();
        let z = c + s.abs() * (fw / fh).max(fh / fw);
        let at = |x: f32, y: f32| {
            let (px, py) = ((x - fw / 2.0) / z, (y - fh / 2.0) / z);
            let (ox, oy) = (px * c + py * s + fw / 2.0, -px * s + py * c + fh / 2.0);
            let (x, y) = match self.rot % 4 {
                0 => (ox, oy),
                1 => (oy, h - ox),
                2 => (w - ox, h - oy),
                _ => (w - oy, ox),
            };
            (if self.flip { w - x } else { x }, y)
        };
        if self.ang == 0.0 {
            // exacto, para copiar píxel a píxel
            let (o, i, j) = (at(0.0, 0.0), at(fw, 0.0), at(0.0, fh));
            let r = |a: f32, b: f32| (a - b).signum() * ((a - b).abs() > 0.5) as u8 as f32;
            return Aff([r(i.0, o.0), r(j.0, o.0), o.0.round(), r(i.1, o.1), r(j.1, o.1), o.1.round()]);
        }
        let (o, i, j) = (at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0));
        Aff([i.0 - o.0, j.0 - o.0, o.0, i.1 - o.1, j.1 - o.1, o.1])
    }
    /// Recorte en píxeles: x, y, ancho, alto.
    pub fn crop_px(&self, w: u32, h: u32) -> (u32, u32, u32, u32) {
        let (fw, fh) = self.frame(w as f32, h as f32);
        let x0 = (self.crop[0] * fw).round().clamp(0.0, fw - 1.0);
        let y0 = (self.crop[1] * fh).round().clamp(0.0, fh - 1.0);
        let x1 = (self.crop[2] * fw).round().clamp(x0 + 1.0, fw);
        let y1 = (self.crop[3] * fh).round().clamp(y0 + 1.0, fh);
        (x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32)
    }
    pub fn turn(&mut self, right: bool) {
        let [a, b, c, d] = self.crop;
        if right {
            (self.rot, self.crop) = ((self.rot + 1) % 4, [1.0 - d, a, 1.0 - b, c]);
        } else {
            (self.rot, self.crop) = ((self.rot + 3) % 4, [b, 1.0 - c, d, 1.0 - a]);
        }
    }
    pub fn mirror(&mut self, vertical: bool) {
        let [a, b, c, d] = self.crop;
        self.flip = !self.flip;
        self.rot = (4 - self.rot % 4 + if vertical { 2 } else { 0 }) % 4;
        self.ang = -self.ang;
        self.crop = if vertical { [a, 1.0 - d, c, 1.0 - b] } else { [1.0 - c, b, 1.0 - a, d] };
    }
    pub fn geometry(&self) -> (bool, u8, f32, [f32; 4]) {
        (self.flip, self.rot, self.ang, self.crop)
    }
    /// ¿Cambia el color de algún píxel?
    pub fn plain(&self) -> bool {
        self.v == [0.0; N] && (self.fil == 0 || self.fk == 0.0)
    }
    /// Lo que obliga a recalcular el color de la vista previa.
    pub fn color_key(&self) -> Params {
        let g = self.v[VIN] != 0.0 || FILTERS[self.fil].v[VIN] != 0.0;
        if g { *self } else { Params { v: self.v, fil: self.fil, fk: self.fk, ..Default::default() } }
    }
}

// ---------------------------------------------------------------- color

fn luma(c: Color32) -> f32 {
    (c.r() as f32 * 0.299 + c.g() as f32 * 0.587 + c.b() as f32 * 0.114) / 255.0
}

/// Foto cargada con sus versiones suavizadas (para nitidez, claridad, luces y sombras).
pub struct Src {
    pub img: ColorImage,
    fine: Vec<u8>,
    wide: Vec<u8>,
    ww: usize,
    wh: usize,
}

fn box_blur(b: &mut Vec<u8>, w: usize, h: usize, r: usize) {
    let r = r.min(w.max(2) - 1).min(h.max(2) - 1).max(1);
    let line = |get: &dyn Fn(usize) -> u8, n: usize, out: &mut [u8]| {
        let d = (2 * r + 1) as u32;
        let at = |i: isize| get(i.clamp(0, n as isize - 1) as usize) as u32;
        let mut s: u32 = (-(r as isize)..=r as isize).map(at).sum();
        for i in 0..n {
            out[i] = ((s + d / 2) / d) as u8;
            s = s + at(i as isize + r as isize + 1) - at(i as isize - r as isize);
        }
    };
    rows(b.clone().as_slice(), b, w, |src, y, out| line(&|i| src[y * w + i], w, out));
    // vertical: por filas con suma por columna, amable con la memoria
    let src = b.clone();
    let k = threads();
    let step = h.div_ceil(k).max(1);
    std::thread::scope(|sc| {
        for (t, part) in b.chunks_mut(step * w).enumerate() {
            let src = &src;
            sc.spawn(move || {
                let y0 = (t * step) as isize;
                let row = |y: isize| &src[y.clamp(0, h as isize - 1) as usize * w..][..w];
                let mut s = vec![0u32; w];
                for y in y0 - r as isize..=y0 + r as isize {
                    s.iter_mut().zip(row(y)).for_each(|(a, b)| *a += *b as u32);
                }
                let d = (2 * r + 1) as u32;
                for (i, out) in part.chunks_mut(w).enumerate() {
                    out.iter_mut().zip(&s).for_each(|(o, s)| *o = ((s + d / 2) / d) as u8);
                    let y = y0 + i as isize;
                    let (a, z) = (row(y + r as isize + 1), row(y - r as isize));
                    for x in 0..w {
                        s[x] = s[x] + a[x] as u32 - z[x] as u32;
                    }
                }
            });
        }
    });
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().saturating_sub(1)).clamp(1, 12)
}
/// Reparte las filas de `out` entre hilos.
pub fn rows<S: Sync + ?Sized, T: Send>(src: &S, out: &mut [T], w: usize, f: impl Fn(&S, usize, &mut [T]) + Sync) {
    let h = out.len() / w.max(1);
    let step = h.div_ceil(threads()).max(1);
    std::thread::scope(|s| {
        for (t, part) in out.chunks_mut(step * w).enumerate() {
            let f = &f;
            s.spawn(move || part.chunks_mut(w).enumerate().for_each(|(i, r)| f(src, t * step + i, r)));
        }
    });
}

impl Src {
    pub fn new(img: ColorImage) -> Src {
        let [w, h] = img.resolution();
        let mut fine = vec![0u8; w * h];
        rows(img.pixels(), &mut fine, w, |p, y, o| o.iter_mut().zip(&p[y * w..]).for_each(|(o, c)| *o = (luma(*c) * 255.0 + 0.5) as u8));
        // mapa amplio: reducido a unos 400 px y suavizado; basta porque sólo guarda zonas
        let k = (w.max(h) as f32 / 400.0).max(1.0);
        let (ww, wh) = (((w as f32 / k) as usize).max(1), ((h as f32 / k) as usize).max(1));
        let mut wide = vec![0u8; ww * wh];
        for y in 0..wh {
            let (y0, y1) = (y * h / wh, ((y + 1) * h / wh).max(y * h / wh + 1));
            for x in 0..ww {
                let (x0, x1) = (x * w / ww, ((x + 1) * w / ww).max(x * w / ww + 1));
                let (mut s, mut n) = (0u32, 0u32);
                for yy in (y0..y1).step_by(((y1 - y0) / 6).max(1)) {
                    for xx in (x0..x1).step_by(((x1 - x0) / 6).max(1)) {
                        (s, n) = (s + fine[yy * w + xx] as u32, n + 1);
                    }
                }
                wide[y * ww + x] = (s / n) as u8;
            }
        }
        for _ in 0..3 {
            box_blur(&mut wide, ww, wh, (ww.max(wh) / 50).max(1));
        }
        let r = ((w.max(h) as f32 / 1900.0).round() as usize).max(1);
        box_blur(&mut fine, w, h, r);
        Src { img, fine, wide, ww, wh }
    }
    pub fn size(&self) -> (usize, usize) {
        let [w, h] = self.img.resolution();
        (w, h)
    }
    #[inline]
    fn wide_at(&self, x: f32, y: f32) -> f32 {
        let (w, h) = self.size();
        let fx = (x / w as f32 * self.ww as f32 - 0.5).clamp(0.0, self.ww as f32 - 1.0);
        let fy = (y / h as f32 * self.wh as f32 - 0.5).clamp(0.0, self.wh as f32 - 1.0);
        let (x0, y0) = (fx as usize, fy as usize);
        let (x1, y1) = ((x0 + 1).min(self.ww - 1), (y0 + 1).min(self.wh - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let g = |x: usize, y: usize| self.wide[y * self.ww + x] as f32;
        let (a, b) = (g(x0, y0) + (g(x1, y0) - g(x0, y0)) * tx, g(x0, y1) + (g(x1, y1) - g(x0, y1)) * tx);
        (a + (b - a) * ty) / 255.0
    }

    /// Mejora automática a partir del reparto de luz.
    pub fn auto(&self) -> [f32; N] {
        let mut hist = [0u32; 256];
        let (mut n, mut r, mut b) = (0u32, 0f64, 0f64);
        for c in self.img.pixels().iter().step_by((self.img.pixels().len() / 200_000).max(1)).filter(|c| c.a() > 200) {
            hist[(luma(*c) * 255.0 + 0.5) as usize] += 1;
            n += 1;
            r += c.r() as f64;
            b += c.b() as f64;
        }
        let mut v = [0.0; N];
        if n == 0 {
            return v;
        }
        let q = |f: f32| {
            let mut s = 0;
            hist.iter().position(|h| { s += h; s as f32 >= f * n as f32 }).unwrap_or(255) as f32 / 255.0
        };
        let (lo, mid, hi) = (q(0.01), q(0.5).clamp(0.04, 0.96), q(0.99));
        v[BRI] = ((0.46 * (1.0 - mid) / (mid * 0.54)).log2() * 0.5 * 50.0).clamp(-30.0, 45.0);
        v[CON] = ((0.94 - (hi - lo)) * 70.0).clamp(0.0, 32.0);
        v[SHA] = ((0.16 - q(0.15)) * 220.0).clamp(0.0, 32.0);
        v[HIG] = -((q(0.9) - 0.84) * 180.0).clamp(0.0, 28.0);
        v[TEM] = (((b - r) / n as f64 / 255.0) as f32 * 50.0).clamp(-10.0, 10.0);
        v[VIB] = 16.0;
        v[CLA] = 8.0;
        v.map(f32::round)
    }
}

struct Grade {
    lut: [[f32; 256]; 3],
    con: f32,
    hig: f32,
    sha: f32,
    sat: f32,
    vib: f32,
    cla: f32,
    nit: f32,
    vin: f32,
    mat: f32,
    lo: [f32; 3],
    hi: [f32; 3],
}
impl Grade {
    fn new(p: &Params) -> Grade {
        let f = &FILTERS[p.fil];
        let k = p.fk / 100.0;
        let v = |i: usize| ((p.v[i] + f.v[i] * k) / 100.0).clamp(-1.0, 1.0);
        // brillo sin quemar: 0 y 1 no se mueven
        let g = 2f32.powf(v(BRI) * 2.0);
        let (t, m) = (v(TEM), v(TIN));
        let mut w = [1.0 + 0.24 * t + 0.05 * m, 1.0 + 0.03 * t - 0.14 * m, 1.0 - 0.28 * t + 0.05 * m];
        let l = 0.299 * w[0] + 0.587 * w[1] + 0.114 * w[2];
        w.iter_mut().for_each(|x| *x /= l);
        let lut = w.map(|w| std::array::from_fn(|i| { let x = i as f32 / 255.0; x * g / (1.0 + x * (g - 1.0)) * w }));
        let sat = if v(SAT) > 0.0 { 1.0 + v(SAT) * 0.9 } else { 1.0 + v(SAT) };
        Grade { lut, con: v(CON), hig: v(HIG), sha: v(SHA), sat, vib: v(VIB), cla: v(CLA), nit: v(NIT), vin: v(VIN), mat: v(MAT).max(0.0), lo: f.lo.map(|x| x * k), hi: f.hi.map(|x| x * k) }
    }
    /// `fine` y `wide`: luz suavizada alrededor; `d`: distancia al centro (1 en las esquinas).
    #[inline]
    fn px(&self, c: Color32, fine: f32, wide: f32, d: f32) -> Color32 {
        let al = c.a();
        if al == 0 {
            return c;
        }
        let [r, g, b, _] = if al == 255 { c.to_array() } else { c.to_srgba_unmultiplied() };
        let mut p = [self.lut[0][r as usize], self.lut[1][g as usize], self.lut[2][b as usize]];
        let lum = |p: &[f32; 3]| 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
        let l0 = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0;
        if self.hig != 0.0 || self.sha != 0.0 {
            // decide por zonas y no por píxel, para conservar el detalle
            let m = (lum(&p) * 0.45 + self.lut[1][(wide * 255.0) as usize] * 0.55).clamp(0.0, 1.0);
            let n = 1.0 - m;
            let k = 1.0 + 1.35 * (self.sha * m * n * n * n + self.hig * m * m * m * n) / m.max(0.03);
            p.iter_mut().for_each(|x| *x *= k);
        }
        let add = self.cla * 0.55 * (l0 - wide) * (1.0 - (2.0 * l0 - 1.0).powi(2) * 0.7) + self.nit * if self.nit > 0.0 { 1.9 } else { 0.9 } * (l0 - fine);
        if self.con != 0.0 || add != 0.0 {
            for x in &mut p {
                let y = x.clamp(0.0, 1.0);
                *x += add + if self.con > 0.0 { self.con * 1.15 * (y * y * (3.0 - 2.0 * y) - y) } else { self.con * 0.6 * (y - 0.5) };
            }
        }
        if self.sat != 1.0 || self.vib != 0.0 {
            let l = lum(&p);
            let (hi, lo) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
            let s = ((hi - lo) / hi.max(0.05)).clamp(0.0, 1.0);
            let k = self.sat * (1.0 + self.vib * if self.vib > 0.0 { 1.0 - s } else { 0.7 });
            p.iter_mut().for_each(|x| *x = l + (*x - l) * k);
        }
        if self.mat > 0.0 {
            p.iter_mut().for_each(|x| *x = *x * (1.0 - self.mat * 0.2) + self.mat * 0.13);
        }
        if self.lo != Z || self.hi != Z {
            let l = lum(&p).clamp(0.0, 1.0);
            for i in 0..3 {
                p[i] += self.lo[i] * (1.0 - l) * (1.0 - l) + self.hi[i] * l;
            }
        }
        if self.vin != 0.0 {
            let t = ((d - 0.25) / 0.85).clamp(0.0, 1.0);
            let t = t * t * (3.0 - 2.0 * t) * self.vin.abs();
            p.iter_mut().for_each(|x| *x = if self.vin > 0.0 { *x * (1.0 - 0.85 * t) } else { *x + (1.0 - *x) * 0.85 * t });
        }
        let q = p.map(|x| (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        if al == 255 { Color32::from_rgb(q[0], q[1], q[2]) } else { Color32::from_rgba_unmultiplied(q[0], q[1], q[2], al) }
    }
}

/// Color de toda la foto, sin recortar ni girar: de eso se encarga la gráfica al dibujar.
pub fn preview(s: &Src, p: &Params) -> ColorImage {
    let (w, h) = s.size();
    let g = Grade::new(p);
    let to = p.to_src(w as f32, h as f32).inv();
    let (fw, fh) = p.frame(w as f32, h as f32);
    let (cx, cy) = ((p.crop[0] + p.crop[2]) / 2.0 * fw, (p.crop[1] + p.crop[3]) / 2.0 * fh);
    let (rx, ry) = ((p.crop[2] - p.crop[0]) / 2.0 * fw, (p.crop[3] - p.crop[1]) / 2.0 * fh);
    let mut out = vec![Color32::TRANSPARENT; w * h];
    rows(s, &mut out, w, |s, y, row| {
        for (x, o) in row.iter_mut().enumerate() {
            let i = y * w + x;
            let (sx, sy) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = if g.vin != 0.0 {
                let (a, b) = to.at(sx, sy);
                (((a - cx) / rx).powi(2) + ((b - cy) / ry).powi(2)) / 2.0
            } else {
                0.0
            };
            *o = g.px(s.img.pixels()[i], s.fine[i] as f32 / 255.0, s.wide_at(sx, sy), d);
        }
    });
    ColorImage::new([w, h], out)
}

fn cubic(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [-0.5 * t + t2 - 0.5 * t3, 1.0 - 2.5 * t2 + 1.5 * t3, 0.5 * t + 2.0 * t2 - 1.5 * t3, -0.5 * t2 + 0.5 * t3]
}
/// Muestra bicúbica (premultiplicada, así los bordes transparentes no se ensucian).
pub fn sample(px: &[Color32], w: usize, h: usize, x: f32, y: f32) -> Color32 {
    let (x, y) = (x - 0.5, y - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (kx, ky) = (cubic(x - x0), cubic(y - y0));
    let mut s = [0f32; 4];
    for j in 0..4 {
        let yy = (y0 as isize + j as isize - 1).clamp(0, h as isize - 1) as usize;
        for i in 0..4 {
            let xx = (x0 as isize + i as isize - 1).clamp(0, w as isize - 1) as usize;
            let (c, k) = (px[yy * w + xx].to_array(), kx[i] * ky[j]);
            for n in 0..4 {
                s[n] += c[n] as f32 * k;
            }
        }
    }
    let a = s[3].clamp(0.0, 255.0);
    let q = |v: f32| (v.clamp(0.0, a) + 0.5) as u8;
    Color32::from_rgba_premultiplied(q(s[0]), q(s[1]), q(s[2]), (a + 0.5) as u8)
}

/// Resultado final a tamaño completo.
pub fn render(s: &Src, p: &Params) -> ColorImage {
    let (w, h) = s.size();
    let (x0, y0, ow, oh) = p.crop_px(w as u32, h as u32);
    let (g, m, plain) = (Grade::new(p), p.to_src(w as f32, h as f32), p.plain());
    let mut out = vec![Color32::TRANSPARENT; ow as usize * oh as usize];
    rows(s, &mut out, ow as usize, |s, y, row| {
        for (x, o) in row.iter_mut().enumerate() {
            let (sx, sy) = m.at(x0 as f32 + x as f32 + 0.5, y0 as f32 + y as f32 + 0.5);
            let i = (sy as usize).min(h - 1) * w + (sx as usize).min(w - 1);
            let c = if p.ang == 0.0 { s.img.pixels()[i] } else { sample(s.img.pixels(), w, h, sx, sy) };
            *o = if plain {
                c
            } else {
                let (u, v) = ((x as f32 + 0.5) / ow as f32 * 2.0 - 1.0, (y as f32 + 0.5) / oh as f32 * 2.0 - 1.0);
                g.px(c, s.fine[i] as f32 / 255.0, s.wide_at(sx, sy), (u * u + v * v) / 2.0)
            };
        }
    });
    ColorImage::new([ow as usize, oh as usize], out)
}

/// Resultado con las anotaciones encima. Los trazos están en píxeles de una foto de medidas `full`.
pub fn finish(s: &Src, p: &Params, marks: &[Mark], full: (u32, u32)) -> ColorImage {
    let out = render(s, p);
    if marks.is_empty() {
        return out;
    }
    let (w, h) = s.size();
    let [ow, oh] = out.resolution();
    let (x0, y0, ..) = p.crop_px(w as u32, h as u32);
    let g = p.to_src(w as f32, h as f32).inv();
    let size = Aff([w as f32 / full.0 as f32, 0.0, 0.0, 0.0, h as f32 / full.1 as f32, 0.0]);
    let view = marks::mul(&Aff([1.0, 0.0, -(x0 as f32), 0.0, 1.0, -(y0 as f32)]), &marks::mul(&g, &size));
    let mut px = out.pixels().to_vec();
    marks::draw(marks, &mut px, ow, oh, &view);
    ColorImage::new([ow, oh], px)
}

// ---------------------------------------------------------------- vista previa en segundo plano

pub struct Worker {
    q: Arc<(Mutex<(Option<(Arc<Src>, Params)>, bool)>, Condvar)>,
    pub rx: Receiver<(Params, ColorImage)>,
}
impl Worker {
    pub fn new(ctx: &Context) -> Worker {
        let q: Arc<(Mutex<(Option<(Arc<Src>, Params)>, bool)>, Condvar)> = Default::default();
        let (tx, rx) = channel();
        let (q2, ctx) = (q.clone(), ctx.clone());
        std::thread::spawn(move || loop {
            let (s, p) = {
                let mut g = q2.0.lock().unwrap();
                loop {
                    if g.1 {
                        return;
                    }
                    // sólo interesa lo último que se pidió
                    if let Some(j) = g.0.take() {
                        break j;
                    }
                    g = q2.1.wait(g).unwrap();
                }
            };
            let _ = tx.send((p, preview(&s, &p)));
            ctx.request_repaint();
        });
        Worker { q, rx }
    }
    pub fn ask(&self, s: Arc<Src>, p: Params) {
        self.q.0.lock().unwrap().0 = Some((s, p));
        self.q.1.notify_all();
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.q.0.lock().unwrap().1 = true;
        self.q.1.notify_all();
    }
}

// ---------------------------------------------------------------- guardado

/// Formatos que se pueden volver a escribir tal cual.
pub fn rewritable(path: &str) -> bool {
    ["jpg", "jpeg", "jpe", "jfif", "png"].contains(&ext_of(path).to_ascii_lowercase().as_str())
}

/// EXIF de un JPEG con la orientación ya aplicada y sin la miniatura vieja.
fn exif_of(b: &[u8]) -> Option<Vec<u8>> {
    let mut p = 2;
    while p + 4 < b.len() && b[p] == 0xff && b[p + 1] != 0xda {
        let n = (b[p + 2] as usize) << 8 | b[p + 3] as usize;
        let s = b.get(p + 4..p + 2 + n)?;
        if b[p + 1] == 0xe1 && s.starts_with(b"Exif\0\0") {
            let mut t = s[6..].to_vec();
            let le = t.first() == Some(&b'I');
            let r = |t: &[u8], i: usize, n: usize| -> Option<usize> {
                let x = t.get(i..i + n)?;
                Some(if le { x.iter().rev().fold(0, |a, b| a << 8 | *b as usize) } else { x.iter().fold(0, |a, b| a << 8 | *b as usize) })
            };
            let d = r(&t, 4, 4)?;
            let n = r(&t, d, 2)?;
            for i in 0..n {
                let e = d + 2 + i * 12;
                if r(&t, e, 2)? == 0x112 {
                    t.get_mut(e + 8..e + 10)?.copy_from_slice(&if le { 1u16.to_le_bytes() } else { 1u16.to_be_bytes() });
                }
            }
            t.get_mut(d + 2 + n * 12..d + 6 + n * 12)?.fill(0);
            return Some(t);
        }
        p += 2 + n;
    }
    None
}
/// EXIF mínimo con sólo la fecha, para fotos de otros formatos.
fn exif_date(t: i64) -> Vec<u8> {
    let (y, m, d, h, mi, s) = civil(t);
    let mut v = b"II*\0\x08\0\0\0\x01\0\x32\x01\x02\0\x14\0\0\0\x1a\0\0\0\0\0\0\0".to_vec();
    v.extend(format!("{y:04}:{m:02}:{d:02} {h:02}:{mi:02}:{s:02}\0").bytes());
    v
}

fn write(path: &str, to: &Path, img: &ColorImage, png: bool) -> Result<(), String> {
    let [w, h] = img.resolution();
    if png {
        let mut raw = Vec::with_capacity(w * h * 4);
        img.pixels().iter().for_each(|c| raw.extend(c.to_srgba_unmultiplied()));
        let i = image::RgbaImage::from_raw(w as u32, h as u32, raw).ok_or("tamaño no válido")?;
        let solid = img.pixels().iter().all(|c| c.a() == 255);
        let r = if solid { image::DynamicImage::from(i).into_rgb8().save_with_format(to, image::ImageFormat::Png) } else { i.save_with_format(to, image::ImageFormat::Png) };
        return r.map_err(|e| e.to_string());
    }
    if w > 65535 || h > 65535 {
        return Err("es demasiado grande para JPEG".into());
    }
    let mut rgb = Vec::with_capacity(w * h * 3);
    img.pixels().iter().for_each(|c| rgb.extend([c.r(), c.g(), c.b()]));
    let mut e = jpeg_encoder::Encoder::new_file(to, 95).map_err(|e| e.to_string())?;
    e.set_optimized_huffman_tables(true);
    let head = std::fs::read(path).unwrap_or_default();
    let ex = if head.starts_with(&[0xff, 0xd8]) { exif_of(&head) } else { probe::read_exif(Path::new(path)).and_then(|e| e.date).map(exif_date) };
    if let Some(x) = ex.filter(|x| x.len() < 65_000) {
        let _ = e.add_exif_metadata(&x);
    }
    e.encode(&rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())
}

/// Guarda el resultado y devuelve la ruta. `replace`: se valida y sustituye con respaldo antes de reciclar.
pub fn save(path: &str, p: &Params, marks: &[Mark], full: (u32, u32), replace: bool) -> Result<String, String> {
    let old = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
    let pic = decode::decode(Path::new(path), if ext_of(path).eq_ignore_ascii_case("svg") { 4096 } else { 60_000 }).ok_or("no se pudo leer la foto")?;
    let out = finish(&Src::new(pic.img), p, marks, full);
    let (dir, name) = split_path(path);
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let png = ext.eq_ignore_ascii_case("png") || (!rewritable(path) && out.pixels().iter().any(|c| c.a() < 255));
    let ext = if rewritable(path) { ext } else if png { "png" } else { "jpg" };

    let tmp = format!("{dir}\\~liv-{}-{}.tmp", std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    let mut keep=false;
    let done = (|| {
        write(path, Path::new(&tmp), &out, png)?;
        if let (Some(t), Ok(f)) = (old, std::fs::File::options().write(true).open(&tmp)) {
            // conserva su sitio en la galería; un segundo más para distinguirla de la anterior
            let _ = f.set_modified(t + std::time::Duration::from_secs(1));
        }
        if replace {
            use windows::{core::HSTRING,Win32::Storage::FileSystem::*};
            std::fs::File::options().write(true).open(&tmp).and_then(|f|f.sync_all()).map_err(|e|e.to_string())?;
            let check=decode::decode(Path::new(&tmp), 128);
            if check.is_none(){return Err("No se pudo validar la copia. Se conserva el original".into());}
            if old.is_none()||std::fs::metadata(path).and_then(|m|m.modified()).ok()!=old{return Err("El original cambió durante el guardado".into());}
            let backup=format!("{tmp}.original.{ext}");
            keep=true;
            unsafe {ReplaceFileW(&HSTRING::from(path),&HSTRING::from(&tmp),&HSTRING::from(&backup),REPLACE_FILE_FLAGS(0),None,None)}
                .map_err(|e|format!("No se completó el reemplazo. Revisa {tmp} y {backup}. {e}"))?;
            #[cfg(not(test))]
            if !crate::winutil::trash(&[backup.clone()]) {crate::model::anota("Se conservó una copia .original junto a la imagen");}
            return Ok(path.to_string());
        }
        let mut n = 1;
        loop {
            let to = format!("{dir}\\{stem} (editada{}).{ext}", if n > 1 { format!(" {n}") } else { String::new() });
            n += 1;
            if Path::new(&to).exists() {
                continue;
            }
            use windows::{core::HSTRING,Win32::Storage::FileSystem::MoveFileW};
            return unsafe{MoveFileW(&HSTRING::from(&tmp),&HSTRING::from(&to))}.map(|_|to).map_err(|e|e.to_string());
        }
    })();
    if done.is_err() && !keep {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

// ---------------------------------------------------------------- recorte

/// Mueve un borde o esquina. `hx`/`hy`: -1 izquierda/arriba, 1 derecha/abajo, 0 ninguno. En píxeles, dentro de `w`×`h`.
pub fn resize(c: [f32; 4], hx: i32, hy: i32, x: f32, y: f32, w: f32, h: f32, ratio: Option<f32>) -> [f32; 4] {
    let min = (w.min(h) * 0.04).max(1.0);
    let [mut a, mut b, mut d, mut e] = c;
    match hx {
        -1 => a = x.clamp(0.0, d - min),
        1 => d = x.clamp(a + min, w),
        _ => {}
    }
    match hy {
        -1 => b = y.clamp(0.0, e - min),
        1 => e = y.clamp(b + min, h),
        _ => {}
    }
    let Some(r) = ratio else { return [a, b, d, e] };
    // el punto que no se mueve: la esquina o el borde contrario
    let ax = match hx { -1 => c[2], 1 => c[0], _ => (c[0] + c[2]) / 2.0 };
    let ay = match hy { -1 => c[3], 1 => c[1], _ => (c[1] + c[3]) / 2.0 };
    let room = |h: i32, p: f32, m: f32| match h { -1 => p, 1 => m - p, _ => 2.0 * p.min(m - p) };
    let want = if hx == 0 { (e - b) * r } else if hy == 0 { d - a } else { (d - a).max((e - b) * r) };
    let nw = want.max(min).max(min * r).min(room(hx, ax, w)).min(room(hy, ay, h) * r);
    let nh = nw / r;
    let (a, d) = match hx { -1 => (ax - nw, ax), 1 => (ax, ax + nw), _ => (ax - nw / 2.0, ax + nw / 2.0) };
    let (b, e) = match hy { -1 => (ay - nh, ay), 1 => (ay, ay + nh), _ => (ay - nh / 2.0, ay + nh / 2.0) };
    [a, b, d, e]
}

/// El mayor recorte de esa proporción, centrado donde estaba el anterior.
pub fn fit_ratio(c: [f32; 4], w: f32, h: f32, r: f32) -> [f32; 4] {
    let (nw, nh) = if w / h > r { (h * r, h) } else { (w, w / r) };
    let x = ((c[0] + c[2] - nw) / 2.0).clamp(0.0, w - nw);
    let y = ((c[1] + c[3] - nh) / 2.0).clamp(0.0, h - nh);
    [x, y, x + nw, y + nh]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn foto(w: usize, h: usize) -> ColorImage {
        ColorImage::new([w, h], (0..w * h).map(|i| Color32::from_rgb((i % w * 255 / w) as u8, (i / w * 255 / h) as u8, (i * 7 % 256) as u8)).collect())
    }
    #[test]
    fn neutro_y_giros_exactos() {
        let s = Src::new(foto(40, 24));
        let mut p = Params::default();
        assert_eq!(render(&s, &p).pixels(), s.img.pixels());
        assert_eq!(preview(&s, &p).pixels(), s.img.pixels(), "sin ajustes no debe cambiar nada");
        for (right, o) in [(true, 6), (false, 8)] {
            p = Params::default();
            p.turn(right);
            assert_eq!(render(&s, &p), decode::orient(s.img.clone(), o));
        }
        p = Params::default();
        p.mirror(false);
        assert_eq!(render(&s, &p), decode::orient(s.img.clone(), 2));
        p = Params::default();
        p.mirror(true);
        assert_eq!(render(&s, &p), decode::orient(s.img.clone(), 4));
        // girar y voltear en cualquier orden equivale a hacerlo sobre la imagen ya girada
        p = Params::default();
        p.turn(true);
        p.mirror(false);
        assert_eq!(render(&s, &p), decode::orient(decode::orient(s.img.clone(), 6), 2));
        p.turn(false);
        assert_eq!(render(&s, &p), decode::orient(decode::orient(decode::orient(s.img.clone(), 6), 2), 8));
    }
    #[test]
    fn el_recorte_acompaña_al_giro() {
        let s = Src::new(foto(40, 20));
        let mut p = Params { crop: [0.25, 0.1, 0.5, 0.6], ..Default::default() };
        let a = render(&s, &p);
        p.turn(true);
        assert_eq!(render(&s, &p), decode::orient(a.clone(), 6));
        p.mirror(true);
        assert_eq!(render(&s, &p), decode::orient(decode::orient(a, 6), 4));
    }
    #[test]
    fn enderezar_no_deja_esquinas() {
        for ang in [-45.0, -12.5, 3.0, 45.0] {
            for rot in 0..4 {
                let p = Params { ang, rot, flip: rot == 2, ..Default::default() };
                let (m, (fw, fh)) = (p.to_src(300.0, 200.0), p.frame(300.0, 200.0));
                for (x, y) in [(0.0, 0.0), (fw, 0.0), (0.0, fh), (fw, fh)] {
                    let (a, b) = m.at(x, y);
                    assert!((-0.1..=300.1).contains(&a) && (-0.1..=200.1).contains(&b), "{ang} {rot}: {a} {b}");
                    let (u, v) = m.inv().at(a, b);
                    assert!((u - x).abs() < 0.05 && (v - y).abs() < 0.05);
                }
            }
        }
    }
    #[test]
    fn vista_previa_igual_al_resultado() {
        let s = Src::new(foto(64, 48));
        let mut p = Params { fil: 5, ..Default::default() };
        p.v = [20.0, 10.0, -30.0, 40.0, 15.0, -5.0, 10.0, 20.0, 30.0, 25.0, 40.0, 10.0];
        assert_eq!(preview(&s, &p), render(&s, &p));
    }
    #[test]
    fn ajustes_en_su_sentido() {
        let g = |i: usize, v: f32, c: u8| { let mut p = Params::default(); p.v[i] = v; Grade::new(&p).px(Color32::from_gray(c), c as f32 / 255.0, c as f32 / 255.0, 0.0) };
        assert!(g(BRI, 50.0, 100).g() > 130 && g(BRI, -50.0, 100).g() < 75);
        assert!(g(BRI, 100.0, 255).g() == 255 && g(BRI, 100.0, 0).g() == 0);
        assert!(g(SHA, 100.0, 50).g() > 65 && g(SHA, 100.0, 230).g() < 234);
        assert!(g(HIG, -100.0, 200).g() < 180 && g(HIG, -100.0, 40).g() > 35);
        let t = g(TEM, 100.0, 128);
        assert!(t.r() > 145 && t.b() < 105);
        for i in 0..N {
            // siempre crece con la luz: sin inversiones raras
            for v in [-100.0, 100.0] {
                let q = (0..=255u8).map(|c| g(i, v, c).g()).collect::<Vec<u8>>();
                assert!(q.windows(2).all(|w| w[1] as i32 + 1 >= w[0] as i32), "ajuste {i} a {v}");
            }
        }
    }
    #[test]
    fn recorte_con_proporcion() {
        let c = [100.0, 100.0, 300.0, 200.0];
        for (hx, hy) in [(-1, -1), (1, -1), (-1, 1), (1, 1), (1, 0), (0, 1), (-1, 0), (0, -1)] {
            for (x, y) in [(-50.0, -50.0), (900.0, 700.0), (180.0, 150.0), (500.0, 20.0)] {
                for r in [None, Some(2.0), Some(1.0), Some(0.5625)] {
                    let base = r.map_or(c, |r| fit_ratio(c, 800.0, 600.0, r));
                    let q = resize(base, hx, hy, x, y, 800.0, 600.0, r);
                    assert!(q[0] >= -0.01 && q[1] >= -0.01 && q[2] <= 800.01 && q[3] <= 600.01 && q[2] > q[0] && q[3] > q[1], "{hx}{hy} {q:?}");
                    if let Some(r) = r {
                        assert!(((q[2] - q[0]) / (q[3] - q[1]) - r).abs() < 0.01, "{q:?} {r}");
                    }
                }
            }
        }
    }
    #[test]
    fn guarda_con_su_fecha() {
        let d = std::env::temp_dir().join(format!("liv-prueba-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("IMG.jpg");
        let img = foto(64, 40);
        let rgb: Vec<u8> = img.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
        let mut e = jpeg_encoder::Encoder::new_file(&f, 95).unwrap();
        let mut x = exif_date(1_600_000_000);
        // orientación 6: el archivo está tumbado
        x[8] = 2;
        x.splice(10..10, b"\x12\x01\x03\0\x01\0\0\0\x06\0\0\0".iter().copied());
        x[30] += 12;
        e.add_exif_metadata(&x).unwrap();
        e.encode(&rgb, 64, 40, jpeg_encoder::ColorType::Rgb).unwrap();
        let f = f.to_str().unwrap().replace('/', "\\");
        let a = probe::read_exif(Path::new(&f)).unwrap();
        assert_eq!((a.orientation, a.date), (6, Some(1_600_000_000)));
        let p = Params { crop: [0.0, 0.0, 1.0, 0.5], ..Default::default() };
        let r = save(&f, &p, &[], (1, 1), false).unwrap();
        assert!(r.ends_with("IMG (editada).jpg"));
        let b = probe::read_exif(Path::new(&r)).unwrap();
        assert_eq!((b.orientation, b.date), (1, Some(1_600_000_000)));
        assert_eq!(imagesize::size(&r).map(|s| (s.width, s.height)).unwrap(), (40, 32));
        assert!(save(&f, &p, &[], (1, 1), false).unwrap().ends_with("IMG (editada 2).jpg"));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 3, "no deben quedar temporales");
        let original=std::fs::read(&f).unwrap();
        save(&f,&p,&[],(1,1),true).unwrap();
        let backup=std::fs::read_dir(&d).unwrap().flatten().find(|f|f.file_name().to_string_lossy().contains(".original.")).unwrap();
        assert_eq!(std::fs::read(backup.path()).unwrap(),original);
        assert_ne!(std::fs::read(&f).unwrap(),original);
        std::fs::remove_dir_all(&d).unwrap();
    }
    /// Con `LIV_GRANDE=foto`: tiempos reales de abrir, mover un ajuste y guardar.
    #[test]
    fn tiempos() {
        let Ok(f) = std::env::var("LIV_GRANDE") else { return };
        let t = std::time::Instant::now();
        let s = Src::new(decode::decode(Path::new(&f), 2048).unwrap().img);
        eprintln!("abrir {:.0} ms", t.elapsed().as_secs_f32() * 1e3);
        let mut p = Params { fil: 5, ang: 3.0, ..Default::default() };
        p.v = [20.0; N];
        let t = std::time::Instant::now();
        (0..10).for_each(|_| { preview(&s, &p); });
        eprintln!("cada cambio {:.1} ms", t.elapsed().as_secs_f32() * 1e2);
        let t = std::time::Instant::now();
        let o = save(&f, &p, &[], (1, 1), false).unwrap();
        eprintln!("guardar {:.1} s, {} KB", t.elapsed().as_secs_f32(), std::fs::metadata(o).unwrap().len() / 1024);
    }

    /// Un trazo hecho sobre la foto girada y recortada cae en el mismo punto al guardar, aunque la foto se lea a otro tamaño.
    #[test]
    fn anotaciones_en_su_sitio() {
        use crate::marks::Kind;
        let full = (800u32, 500u32);
        let base = Params { flip: true, rot: 1, ang: 7.0, crop: [0.1, 0.2, 0.9, 0.8], ..Default::default() };
        let g = base.to_src(800.0, 500.0);
        // en el cuadro girado (500 × 800)
        let m = Mark { kind: Kind::Oval, pts: vec![[190.0, 290.0, 1.0], [210.0, 310.0, 1.0]], col: Color32::from_rgb(255, 0, 0), op: 1.0, w: 2.0, fill: true, text: String::new(), to_src: g };
        for (p, k) in [(base, 1.0f32), (base, 0.5), (Params { rot: 3, flip: false, ang: 0.0, crop: [0.0, 0.0, 1.0, 1.0], ..base }, 1.0)] {
            let (w, h) = ((800.0 * k) as usize, (500.0 * k) as usize);
            let s = Src::new(ColorImage::new([w, h], vec![Color32::WHITE; w * h]));
            let o = finish(&s, &p, &[m.clone()], full);
            let [ow, oh] = o.resolution();
            let (mut c, mut n) = ((0.0, 0.0), 0.0);
            for (i, x) in o.pixels().iter().enumerate() {
                if x.g() < 128 {
                    c = (c.0 + (i % ow) as f32 + 0.5, c.1 + (i / ow) as f32 + 0.5);
                    n += 1.0;
                }
            }
            assert!(n > 50.0 * k * k, "sin trazo");
            let (sx, sy) = g.at(200.0, 300.0);
            let (fx, fy) = p.to_src(800.0, 500.0).inv().at(sx, sy);
            let (fw, fh) = p.frame(800.0, 500.0);
            let want = ((fx - p.crop[0] * fw) * k, (fy - p.crop[1] * fh) * k);
            assert!((c.0 / n - want.0).abs() < 1.2 && (c.1 / n - want.1).abs() < 1.2, "{:?} {want:?} {ow}x{oh}", (c.0 / n, c.1 / n));
        }
    }
}
