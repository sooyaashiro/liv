//! Lectura mínima de cabeceras: dimensiones, orientación, fecha y datos de cámara.
use crate::model::*;
use std::io::Read;
use std::path::Path;

#[derive(Default, Clone, Debug)]
pub struct Meta {
    pub w: u32,
    pub h: u32,
    pub date: Option<i64>,
}

impl Meta {
    pub fn apply(&self, it: &mut Item) {
        if self.w > 0 && it.w == 0 {
            (it.w, it.h) = (self.w, self.h);
        }
        if let Some(d) = self.date {
            it.date = d;
        }
        it.probed = true;
    }
}

#[derive(Default, Clone, Debug)]
pub struct Exif {
    pub orientation: u16,
    pub date: Option<i64>,
    pub make: String,
    pub model: String,
    pub lens: String,
    pub exposure: Option<(u32, u32)>,
    pub fnum: Option<f32>,
    pub iso: Option<u32>,
    pub focal: Option<f32>,
    pub gps: Option<(f64, f64)>,
}

fn head(path: &Path, n: u64) -> Vec<u8> {
    let mut b = Vec::with_capacity(n as usize);
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(n).read_to_end(&mut b);
    }
    b
}

pub fn probe(path: &Path, _name: &str) -> Meta {
    let b = head(path, 96 * 1024);
    let mut m = Meta::default();
    let jpeg = b.starts_with(&[0xff, 0xd8]);
    let size = if jpeg { jpeg_size(&b) } else { None }
        .or_else(|| imagesize::blob_size(&b).ok().map(|s| (s.width as u32, s.height as u32)))
        .or_else(|| imagesize::size(path).ok().map(|s| (s.width as u32, s.height as u32)));
    let ex = exif(&b);
    if let Some((w, h)) = size {
        let swap = jpeg && ex.as_ref().map_or(false, |e| e.orientation >= 5);
        (m.w, m.h) = if swap { (h, w) } else { (w, h) };
    }
    m.date = ex.and_then(|e| e.date);
    m
}

pub fn read_exif(path: &Path) -> Option<Exif> {
    exif(&head(path, 512 * 1024))
}

fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
    let mut p = 2;
    while p + 9 < b.len() {
        if b[p] != 0xff {
            p += 1;
            continue;
        }
        let m = b[p + 1];
        if m == 0xff {
            p += 1;
            continue;
        }
        if (0xc0..=0xcf).contains(&m) && ![0xc4, 0xc8, 0xcc].contains(&m) {
            let r = |i: usize| (b[i] as u32) << 8 | b[i + 1] as u32;
            return Some((r(p + 7), r(p + 5)));
        }
        if m == 0xd8 || (0xd0..=0xd7).contains(&m) || m == 1 {
            p += 2;
            continue;
        }
        p += 2 + ((b[p + 2] as usize) << 8 | b[p + 3] as usize);
    }
    None
}

struct Tiff<'a> {
    b: &'a [u8],
    le: bool,
}
impl Tiff<'_> {
    fn u16(&self, p: usize) -> Option<u16> {
        let s: [u8; 2] = self.b.get(p..p + 2)?.try_into().ok()?;
        Some(if self.le { u16::from_le_bytes(s) } else { u16::from_be_bytes(s) })
    }
    fn u32(&self, p: usize) -> Option<u32> {
        let s: [u8; 4] = self.b.get(p..p.checked_add(4)?)?.try_into().ok()?;
        Some(if self.le { u32::from_le_bytes(s) } else { u32::from_be_bytes(s) })
    }
    fn entries(&self, off: usize) -> Vec<(u16, u16, u32, usize)> {
        let n = self.u16(off).unwrap_or(0).min(400) as usize;
        (0..n)
            .filter_map(|i| {
                let p = off + 2 + i * 12;
                let (t, ty, c) = (self.u16(p)?, self.u16(p + 2)?, self.u32(p + 4)?);
                let sz = [0u32, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8][*[ty as usize, 0].iter().find(|x| **x < 13)?];
                let at = if sz.saturating_mul(c) <= 4 { p + 8 } else { self.u32(p + 8)? as usize };
                Some((t, ty, c, at))
            })
            .collect()
    }
    fn text(&self, at: usize, n: u32) -> String {
        let s = self.b.get(at..at.saturating_add(n as usize)).unwrap_or(&[]);
        String::from_utf8_lossy(s).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string()
    }
    fn rat(&self, at: usize) -> Option<(u32, u32)> {
        Some((self.u32(at)?, self.u32(at + 4)?))
    }
}

pub fn exif(b: &[u8]) -> Option<Exif> {
    let start = if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        0
    } else {
        // «Exif» y, a poca distancia, la cabecera TIFF (JPEG, HEIC, WebP, PNG)
        let mut from = 0;
        loop {
            let i = from + b[from..].windows(4).position(|w| w.eq_ignore_ascii_case(b"exif"))?;
            let lim = (i + 24).min(b.len());
            if let Some(k) = (i + 4..lim).find(|&k| b[k..].starts_with(b"II*\0") || b[k..].starts_with(b"MM\0*")) {
                break k;
            }
            from = i + 4;
        }
    };
    let t = Tiff { b: &b[start..], le: b[start] == b'I' };
    let mut e = Exif { orientation: 1, ..Default::default() };
    let (mut sub, mut gps, mut d0) = (0, 0, None);
    for (tag, _, n, at) in t.entries(t.u32(4)? as usize) {
        match tag {
            0x112 => e.orientation = t.u16(at).unwrap_or(1),
            0x10f => e.make = t.text(at, n),
            0x110 => e.model = t.text(at, n),
            0x132 => d0 = parse_date(&t.text(at, n)),
            0x8769 => sub = t.u32(at)? as usize,
            0x8825 => gps = t.u32(at)? as usize,
            _ => {}
        }
    }
    if sub > 0 {
        for (tag, ty, n, at) in t.entries(sub) {
            match tag {
                0x9003 => e.date = parse_date(&t.text(at, n)),
                0x9004 if e.date.is_none() => e.date = parse_date(&t.text(at, n)),
                0x829a => e.exposure = t.rat(at).filter(|r| r.0 > 0 && r.1 > 0),
                0x829d => e.fnum = t.rat(at).filter(|r| r.1 > 0).map(|r| r.0 as f32 / r.1 as f32),
                0x8827 => e.iso = if ty == 3 { t.u16(at).map(u32::from) } else { t.u32(at) },
                0x920a => e.focal = t.rat(at).filter(|r| r.1 > 0).map(|r| r.0 as f32 / r.1 as f32),
                0xa434 => e.lens = t.text(at, n),
                _ => {}
            }
        }
    }
    if gps > 0 {
        let (mut la, mut lo, mut s, mut w) = (None, None, 1.0, 1.0);
        let dms = |at: usize| {
            let f = |k: usize| t.rat(at + k * 8).filter(|r| r.1 > 0).map(|r| r.0 as f64 / r.1 as f64);
            Some(f(0)? + f(1)? / 60.0 + f(2)? / 3600.0)
        };
        for (tag, _, n, at) in t.entries(gps) {
            match tag {
                1 if t.text(at, n) == "S" => s = -1.0,
                2 => la = dms(at),
                3 if t.text(at, n) == "W" => w = -1.0,
                4 => lo = dms(at),
                _ => {}
            }
        }
        if let (Some(a), Some(o)) = (la, lo) {
            if a != 0.0 || o != 0.0 {
                e.gps = Some((a * s, o * w));
            }
        }
    }
    e.date = e.date.or(d0);
    Some(e)
}

fn parse_date(s: &str) -> Option<i64> {
    let v: Vec<u32> = s.split(|c: char| !c.is_ascii_digit()).filter(|x| !x.is_empty()).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 6 || !(1980..2100).contains(&v[0]) || !(1..=12).contains(&v[1]) || !(1..=31).contains(&v[2]) || v[3] > 23 || v[4] > 59 {
        return None;
    }
    Some(from_civil(v[0] as i32, v[1], v[2], v[3], v[4], v[5].min(59)))
}
