//! Lectura mínima de cabeceras: dimensiones, orientación, fecha y datos de cámara.
use crate::model::*;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Default, Clone, Debug)]
pub struct Meta {
    pub w: u32,
    pub h: u32,
    pub date: Option<i64>,
    pub dur: f32,
}

impl Meta {
    pub fn apply(&self, it: &mut Item) {
        if self.w > 0 && it.w == 0 {
            (it.w, it.h) = (self.w, self.h);
        }
        if self.dur > 0.0 && it.dur == 0.0 {
            it.dur = self.dur;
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

/// Medidas y duración de un video, leyendo sólo su cabecera: ni se decodifica ni se carga FFmpeg.
/// Lo que no se entienda queda en cero, y se sabrá al hacer la miniatura.
pub fn video(path: &Path) -> Meta {
    std::fs::File::open(path).ok().and_then(|f| video_size(std::io::BufReader::with_capacity(4096, f))).unwrap_or_default()
}

fn video_size<R: Read + Seek>(mut f: R) -> Option<Meta> {
    let mut b = [0u8; 72];
    f.read_exact(&mut b).ok()?;
    let le = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    if &b[..4] == b"RIFF" && &b[8..12] == b"AVI " && &b[24..28] == b"avih" {
        let (us, n) = (le(32) as f64, le(48) as f64);
        return Some(Meta { w: le(64), h: le(68), dur: (us * n / 1e6) as f32, date: None }).filter(|m| sane(m.w, m.h));
    }
    if b.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        return mkv(&mut f);
    }
    if [b"ftyp", b"moov", b"mdat", b"free", b"wide", b"skip"].iter().any(|t| &b[4..8] == *t) {
        let end = f.seek(SeekFrom::End(0)).ok()?;
        let mut m = Meta::default();
        mp4(&mut f, 0, end, 0, &mut m)?;
        return Some(m).filter(|m| m.w > 0);
    }
    None
}
fn sane(w: u32, h: u32) -> bool {
    (1..=16384).contains(&w) && (1..=16384).contains(&h)
}

/// Recorre las cajas de un MP4/MOV/3GP hasta dar con la pista de imagen.
fn mp4<R: Read + Seek>(f: &mut R, mut at: u64, end: u64, depth: u8, m: &mut Meta) -> Option<()> {
    let be = |b: &[u8]| b.iter().fold(0u64, |n, x| n << 8 | *x as u64);
    for _ in 0..400 {
        if m.w > 0 || at + 8 > end {
            break;
        }
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8]).ok()?;
        let (mut n, mut head) = (be(&h[..4]), 8);
        if n == 1 {
            f.read_exact(&mut h[8..]).ok()?;
            (n, head) = (be(&h[8..]), 16);
        } else if n == 0 {
            n = end - at;
        }
        if n < head || n > end - at {
            break;
        }
        match &h[4..8] {
            b"moov" if depth == 0 => {
                mp4(f, at + head, at + n, 1, m)?;
                break;
            }
            b"trak" if depth == 1 => mp4(f, at + head, at + n, 2, m)?,
            b"mvhd" if depth == 1 => {
                let mut b = [0u8; 32];
                f.read_exact(&mut b).ok()?;
                let (scale, d) = if b[0] == 1 { (be(&b[20..24]), be(&b[24..32])) } else { (be(&b[12..16]), be(&b[16..20])) };
                if scale > 0 && d < u32::MAX as u64 * scale.min(1000) {
                    m.dur = (d as f64 / scale as f64) as f32;
                }
            }
            b"tkhd" if depth == 2 => {
                let mut b = [0u8; 96];
                let k = (n - head).min(96) as usize;
                f.read_exact(&mut b[..k]).ok()?;
                let p = if b[0] == 1 { 52 } else { 40 }; // matriz de giro; detrás, ancho y alto
                if k >= p + 44 {
                    let (w, h) = (be(&b[p + 36..p + 38]) as u32, be(&b[p + 40..p + 42]) as u32);
                    let turned = be(&b[p..p + 4]) == 0 && be(&b[p + 4..p + 8]) != 0;
                    if sane(w, h) {
                        (m.w, m.h) = if turned { (h, w) } else { (w, h) };
                    }
                }
            }
            _ => {}
        }
        at += n;
    }
    Some(())
}

/// Lo mismo en Matroska y WebM: basta el principio del archivo.
fn mkv<R: Read + Seek>(f: &mut R) -> Option<Meta> {
    f.seek(SeekFrom::Start(0)).ok()?;
    let mut b = vec![];
    f.take(256 << 10).read_to_end(&mut b).ok()?;
    // número de largo variable: (valor, bytes)
    fn var(b: &[u8], p: usize, id: bool) -> Option<(u64, usize)> {
        let x = *b.get(p)?;
        let n = x.leading_zeros() as usize + 1;
        let s = b.get(p..p + n).filter(|_| n <= 8)?;
        let v = s.iter().fold(0u64, |v, x| v << 8 | *x as u64);
        Some((if id { v } else { v & !(1u64.checked_shl(7 * n as u32)?) }, n))
    }
    fn walk(b: &[u8], mut p: usize, end: usize, m: &mut Meta, v: &mut [f64; 6]) -> Option<()> {
        while p < end {
            let (id, n) = var(b, p, true)?;
            let (len, k) = var(b, p + n, false)?;
            let a = p + n + k;
            let z = a.saturating_add(len as usize).min(end);
            let d = b.get(a..z.min(b.len()))?;
            let num = || d.iter().take(8).fold(0u64, |n, x| n << 8 | *x as u64) as f64;
            match id {
                0x1853_8067 | 0x1549_a966 | 0x1654_ae6b => walk(b, a, z, m, v)?,
                0xae => {
                    v[2..].fill(0.0);
                    walk(b, a, z, m, v)?;
                    let (w, h) = if v[4] > 0.0 && v[5] > 0.0 { (v[4], v[5]) } else { (v[2], v[3]) };
                    // la proporción mostrada puede venir sin ser píxeles; el alto manda
                    let (w, h) = if v[3] > 0.0 { ((v[3] * w / h).round() as u32, v[3] as u32) } else { (0, 0) };
                    if sane(w, h) {
                        (m.w, m.h) = (w, h);
                        return None;
                    }
                }
                0xe0 => walk(b, a, z, m, v)?,
                0x2a_d7b1 => v[0] = num(),
                0x4489 => v[1] = match d.len() { 4 => f32::from_be_bytes(d.try_into().ok()?) as f64, 8 => f64::from_be_bytes(d.try_into().ok()?), _ => 0.0 },
                0xb0 => v[2] = num(),
                0xba => v[3] = num(),
                0x54b0 => v[4] = num(),
                0x54ba => v[5] = num(),
                0x1f43_b675 => return None,
                _ => {}
            }
            p = z;
        }
        Some(())
    }
    let (mut m, mut v) = (Meta::default(), [1e6, 0.0, 0.0, 0.0, 0.0, 0.0]);
    let _ = walk(&b, 0, usize::MAX, &mut m, &mut v);
    m.dur = (v[0] * v[1] / 1e9) as f32;
    Some(m).filter(|m| m.w > 0)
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
