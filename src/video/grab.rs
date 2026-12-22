//! Cuadros sueltos por la CPU, sin ventana: miniaturas, vista previa de la barra y formatos de imagen raros.
use eframe::egui::{Color32, ColorImage};
use std::ffi::{c_char, c_void, CString};

#[repr(C)]
#[derive(Default)]
struct Raw {
    dur: f64,
    sar: f64,
    w: i32,
    h: i32,
    rot: i32,
    trc: i32,
    prim: i32,
}
extern "C" {
    fn ff_gopen(p: *const c_char, threads: i32, budget: i64) -> *mut c_void;
    fn ff_gseek(h: *mut c_void, at: f64, frac: i32, budget: i64, o: *mut Raw) -> i32;
    fn ff_gpic(h: *mut c_void, out: *mut u8, w: i32, ht: i32) -> i32;
    fn ff_close(h: *mut c_void);
}
/// Lo que se espera como mucho por un archivo, en microsegundos.
const PATIENCE: i64 = 9_000_000;

pub struct Grabber {
    h: *mut c_void,
    path: String,
    threads: i32,
}
unsafe impl Send for Grabber {}

pub struct Frame {
    pub img: ColorImage,
    pub w: u32,
    pub h: u32,
    pub dur: f32,
}

impl Grabber {
    pub fn new(threads: u32) -> Result<Grabber, String> {
        super::ready()?;
        Ok(Grabber { h: std::ptr::null_mut(), path: String::new(), threads: threads as i32 })
    }
    pub fn close(&mut self) {
        if !self.h.is_null() {
            unsafe { ff_close(self.h) };
            self.h = std::ptr::null_mut();
        }
        self.path.clear();
    }
    /// `at`: segundos, o fracción si `frac`. `max`: lado mayor del resultado.
    pub fn grab(&mut self, path: &str, at: f64, frac: bool, max: u32) -> Option<Frame> {
        if self.path != path || self.h.is_null() {
            self.close();
            let p = CString::new(path).ok()?;
            self.h = unsafe { ff_gopen(p.as_ptr(), self.threads, PATIENCE) };
            if self.h.is_null() {
                return None;
            }
            self.path = path.to_owned();
        }
        let mut r = Raw::default();
        if unsafe { ff_gseek(self.h, at, frac as i32, PATIENCE, &mut r) } == 0 {
            self.close();
            return None;
        }
        let w = ((r.w as f64 * r.sar).round() as u32).max(1);
        let h = r.h as u32;
        let k = (max as f64 / w.max(h) as f64).min(1.0);
        let (tw, th) = (((w as f64 * k) as usize).max(2), ((h as f64 * k) as usize).max(2));
        let mut b = vec![0u8; tw * th * 4];
        if unsafe { ff_gpic(self.h, b.as_mut_ptr(), tw as i32, th as i32) } == 0 {
            return None;
        }
        // sobre negro, como se ve el video
        let mut px: Vec<Color32> = b
            .chunks_exact(4)
            .map(|p| {
                let a = p[3] as u16;
                let m = |x: u8| (x as u16 * a / 255) as u8;
                if a == 255 { Color32::from_rgb(p[0], p[1], p[2]) } else { Color32::from_rgb(m(p[0]), m(p[1]), m(p[2])) }
            })
            .collect();
        if matches!(r.trc, 16 | 18) {
            to_sdr(&mut px, r.trc == 18, r.prim == 9);
        }
        let (px, size) = turn(px, tw, th, r.rot);
        let (w, h) = if r.rot % 2 == 1 { (h, w) } else { (w, h) };
        Some(Frame { img: ColorImage::new(size, px), w, h, dur: r.dur as f32 })
    }
}
impl Drop for Grabber {
    fn drop(&mut self) {
        self.close();
    }
}

/// Gira `rot` cuartos de vuelta a la derecha.
fn turn(px: Vec<Color32>, w: usize, h: usize, rot: i32) -> (Vec<Color32>, [usize; 2]) {
    match rot {
        1 => ((0..w).flat_map(|x| (0..h).rev().map(move |y| (x, y))).map(|(x, y)| px[y * w + x]).collect(), [h, w]),
        2 => (px.into_iter().rev().collect(), [w, h]),
        3 => ((0..w).rev().flat_map(|x| (0..h).map(move |y| (x, y))).map(|(x, y)| px[y * w + x]).collect(), [h, w]),
        _ => (px, [w, h]),
    }
}

/// HDR (BT.2020, PQ o HLG) a SDR (BT.709) con compresión suave de las luces.
fn to_sdr(px: &mut [Color32], hlg: bool, wide: bool) {
    // de código de 8 bits a luz lineal, con 1.0 = blanco de referencia (203 cd/m²)
    let lut: Vec<f32> = (0..256)
        .map(|i| {
            let e = i as f32 / 255.0;
            if hlg {
                let (a, b, c) = (0.17883277f32, 0.28466892f32, 0.55991073f32);
                let l = if e <= 0.5 { e * e / 3.0 } else { (((e - c) / a).exp() + b) / 12.0 };
                l.powf(1.2) * 1000.0 / 203.0
            } else {
                let p = e.powf(1.0 / 78.84375);
                ((p - 0.8359375).max(0.0) / (18.8515625 - 18.6875 * p)).powf(1.0 / 0.1593017578125) * 10000.0 / 203.0
            }
        })
        .collect();
    let gam: Vec<u8> = (0..=4096).map(|i| ((i as f32 / 4096.0).powf(1.0 / 2.2) * 255.0 + 0.5) as u8).collect();
    for c in px {
        let (r, g, b) = (lut[c.r() as usize], lut[c.g() as usize], lut[c.b() as usize]);
        let mut o = if wide { [1.6605 * r - 0.5876 * g - 0.0728 * b, -0.1246 * r + 1.1329 * g - 0.0083 * b, -0.0182 * r - 0.1006 * g + 1.1187 * b] } else { [r, g, b] };
        // lo que no cabe en la pantalla se acerca al gris de su mismo brillo, sin virar el tono
        let l = (0.2126 * o[0] + 0.7152 * o[1] + 0.0722 * o[2]).max(0.0);
        let low = o[0].min(o[1]).min(o[2]);
        if low < 0.0 {
            o = o.map(|x| l + (x - l) * l / (l - low));
        }
        // lineal hasta 0,6 y luego curva asintótica: conserva los tonos medios y el matiz
        let m = o[0].max(o[1]).max(o[2]);
        if m > 0.6 {
            let t = 0.6 + 0.4 * (1.0 - (-(m - 0.6) / 0.9).exp());
            o = o.map(|x| x * t / m);
        }
        let [r, g, b] = o.map(|x| gam[(x.clamp(0.0, 1.0) * 4096.0) as usize]);
        *c = Color32::from_rgb(r, g, b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Un video pequeño, que no hay que reducir, y de ancho que no es múltiplo de 8 no debe escribir de más.
    #[test]
    fn no_se_sale_del_bufer() {
        super::super::ready().unwrap();
        let f = std::env::temp_dir().join(format!("liv_bufer_{}.y4m", std::process::id()));
        for (w, h) in [(398usize, 720usize), (406, 720), (478, 850), (330, 90), (18, 18)] {
            let mut d = format!("YUV4MPEG2 W{w} H{h} F25:1 Ip A1:1 C420\n").into_bytes();
            for _ in 0..3 {
                d.extend(b"FRAME\n");
                d.extend(vec![120u8; w * h * 3 / 2]);
            }
            std::fs::write(&f, d).unwrap();
            let p = CString::new(f.to_str().unwrap()).unwrap();
            unsafe {
                let g = ff_gopen(p.as_ptr(), 1, PATIENCE);
                assert!(!g.is_null() && ff_gseek(g, 0.0, 0, PATIENCE, &mut Raw::default()) != 0);
                let n = w * h * 4;
                let mut b = vec![0xA5u8; n + 256];
                assert!(ff_gpic(g, b.as_mut_ptr(), w as i32, h as i32) != 0);
                assert!(b[n..].iter().all(|x| *x == 0xA5), "{w}x{h}");
                assert!(b[n - 4] != 0xA5);
                ff_close(g);
            }
        }
        let _ = std::fs::remove_file(f);
    }
    #[test]
    fn giros() {
        let c = |n: u8| Color32::from_gray(n);
        let g = |r| turn((1..=6).map(c).collect(), 3, 2, r).0.iter().map(|p| p.r()).collect::<Vec<_>>();
        assert_eq!((g(0), g(1)), (vec![1, 2, 3, 4, 5, 6], vec![4, 1, 5, 2, 6, 3]));
        assert_eq!((g(2), g(3)), (vec![6, 5, 4, 3, 2, 1], vec![3, 6, 2, 5, 1, 4]));
    }
}
