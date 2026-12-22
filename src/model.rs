//! Biblioteca en memoria: elementos, carpetas y persistencia del índice.
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Photo,
    Video,
}

/// Nombre de archivo en 8 bytes. El texto vive en bloques compartidos que no se liberan: medio millón de
/// nombres sueltos dejaban la memoria llena de huecos.
#[derive(Clone, Copy)]
pub struct Name(&'static [u8; 2]);
static NAMES: std::sync::Mutex<&'static mut [u8]> = std::sync::Mutex::new(&mut []);
impl From<&str> for Name {
    fn from(s: &str) -> Name {
        // un nombre de Windows no pasa de 255 letras, 765 bytes
        let n = s.floor_char_boundary(u16::MAX as usize);
        let mut g = NAMES.lock().unwrap();
        if g.len() < n + 2 {
            *g = Box::leak(vec![0u8; (1 << 20).max(n + 2)].into_boxed_slice());
        }
        let (a, b) = std::mem::take(&mut *g).split_at_mut(n + 2);
        *g = b;
        a[..2].copy_from_slice(&(n as u16).to_le_bytes());
        a[2..].copy_from_slice(&s.as_bytes()[..n]);
        // el puntero conserva el permiso sobre el bloque entero, no sólo sobre los dos primeros bytes
        Name(unsafe { &*(a.as_ptr() as *const [u8; 2]) })
    }
}
impl std::ops::Deref for Name {
    type Target = str;
    fn deref(&self) -> &str {
        // sólo `From` crea nombres: longitud y luego ese número de bytes de texto válido
        unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts((self.0 as *const [u8; 2] as *const u8).add(2), u16::from_le_bytes(*self.0) as usize)) }
    }
}
impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub dir: u32,
    pub name: Name,
    pub kind: Kind,
    pub size: u64,
    /// Segundos desde 1970 en hora local.
    pub mtime: i64,
    pub date: i64,
    pub w: u32,
    pub h: u32,
    pub dur: f32,
    pub probed: bool,
    /// Archivo sólo en la nube (OneDrive): no se toca para no forzar su descarga.
    pub cloud: bool,
}

#[derive(Default, Clone)]
pub struct Library {
    pub dirs: Vec<Box<str>>,
    pub items: Vec<Item>,
    /// posición de cada archivo según la huella de su ruta (que se recalcula: así ocupa 5 bytes y no 17)
    by_path: hashbrown::HashTable<u32>,
}

pub const PHOTO_EXT: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "gif", "webp", "bmp", "dib", "tif", "tiff", "heic", "heif", "hif", "avif",
    "jxl", "ico", "jxr", "wdp", "tga", "qoi", "exr", "hdr", "ff", "ppm", "pgm", "pbm", "pnm", "dds", "psd", "jp2",
    "j2k", "cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "raf", "pef", "srw", "nrw", "apng",
    "svg", "svgz", "cur", "pcx", "sgi", "ras", "xbm", "xpm", "pam", "pfm", "dpx", "mpo", "jps", "insp", "3fr", "dcr", "erf",
    "kdc", "mrw", "rwl", "srf", "sr2", "x3f", "iiq", "mos", "mef", "gpr", "crw", "jpx", "jpf", "j2c", "jpc", "psb",
];
pub const VIDEO_EXT: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "webm", "m4v", "wmv", "flv", "f4v", "mpg", "mpeg", "mpe", "m2v", "m2ts", "mts", "vob",
    "ogv", "ogm", "3gp", "3g2", "asf", "rm", "rmvb", "divx", "mxf", "h264", "h265", "hevc", "av1", "ivf", "y4m", "dv",
    "wtv", "amv", "nut", "mjpeg", "mjpg", "264", "265", "tod", "mod", "qt",
    "m2t", "trp", "tp", "vro", "evo", "mp4v", "m1v", "mpv", "mp2v", "m2p", "bik", "smk", "roq", "flc", "fli", "nsv", "dav",
    "insv", "lrv", "wm", "xvid", "k3g", "skm", "gxf", "mpeg4", "obu", "vc1", "3gpp", "3gp2", "vvc", "ismv", "mj2", "viv",
    "dvr-ms", "f4p", "mk3d", "h263", "avchd", "cpk", "usm", "thp",
];
/// Extensiones ambiguas o ausentes: sólo cuentan si el contenido resulta ser una foto o un video.
const DOUBT: &[&str] = &[
    "", "ts", "dat", "rec", "descarga", "download", "crdownload", "part", "partial", "opdownload", "tmp", "temp", "bak",
    "old", "0", "1", "image", "img", "file", "media", "photo", "video", "unknown", "data", "attach", "thumb", "nomedia",
];

/// Archivos reconocidos por su contenido y no por su nombre (huella de la ruta → tipo).
pub static SNIFFED: std::sync::RwLock<Option<HashMap<u64, Kind>>> = std::sync::RwLock::new(None);
pub fn remember_kind(path: u64, k: Kind) {
    SNIFFED.write().unwrap().get_or_insert_with(HashMap::new).insert(path, k);
}

pub fn doubtful(name: &str) -> bool {
    let e = ext_of(name);
    DOUBT.iter().any(|x| x.eq_ignore_ascii_case(e)) || e.len() > 12
}

/// Mira los primeros bytes y dice si es una foto o un video.
pub fn sniff(path: &str) -> Option<Kind> {
    let mut b = vec![0u8; 1024];
    let n = std::fs::File::open(path).ok()?.read(&mut b).ok()?;
    sniff_bytes(&b[..n])
}
pub fn sniff_bytes(b: &[u8]) -> Option<Kind> {
    if b.len() < 32 {
        return None;
    }
    let at = |o: usize, s: &[u8]| b.get(o..o + s.len()) == Some(s);
    if at(0, b"\xff\xd8\xff") || at(0, b"\x89PNG\r\n\x1a\n") || at(0, b"GIF87a") || at(0, b"GIF89a") || (at(0, b"RIFF") && at(8, b"WEBP"))
        || at(0, b"II*\0") || at(0, b"MM\0*") || at(0, b"8BPS") || at(0, b"\0\0\0\x0cJXL ") || at(0, b"\0\0\0\x0cjP  ")
        || (at(0, b"BM") && at(6, &[0; 4]) && b[14] >= 12 && at(15, &[0; 3]))
    {
        return Some(Kind::Photo);
    }
    if at(4, b"ftyp") {
        let br = &b[8..12];
        return if [b"heic", b"heix", b"hevc", b"heim", b"heis", b"mif1", b"msf1", b"avif", b"avis"].iter().any(|x| &x[..] == br) {
            Some(Kind::Photo)
        } else if br.starts_with(b"M4A") || br.starts_with(b"M4B") {
            None
        } else {
            Some(Kind::Video)
        };
    }
    let ts = |p: usize, s: usize| b.len() > p + s * 4 && (0..5).all(|i| b[p + s * i] == 0x47);
    ((at(0, b"\x1a\x45\xdf\xa3") && b.windows(4).any(|w| w == b"webm" || w == b"matr"))
        || (at(0, b"RIFF") && at(8, b"AVI "))
        || at(0, b"FLV\x01")
        || at(0, b"\0\0\x01\xba")
        || at(0, b"\0\0\x01\xb3")
        || at(4, b"moov")
        || at(4, b"mdat")
        || (at(0, b"RIFF") && at(8, b"CDXA"))
        || ts(0, 188)
        || ts(4, 192))
    .then_some(Kind::Video)
}
pub const AUDIO_EXT: &[&str] =
    &["mp3", "flac", "wav", "ogg", "oga", "opus", "m4a", "aac", "wma", "aiff", "ape", "alac", "ac3", "dts", "mka", "wv"];

pub fn ext_of(name: &str) -> &str {
    name.rsplit_once('.').map(|(_, e)| e).unwrap_or("")
}

pub fn kind_of(name: &str) -> Option<Kind> {
    let e = ext_of(name);
    if e.is_empty() || e.len() > 6 {
        return known(name);
    }
    if PHOTO_EXT.iter().any(|x| x.eq_ignore_ascii_case(e)) {
        Some(Kind::Photo)
    } else if VIDEO_EXT.iter().any(|x| x.eq_ignore_ascii_case(e)) {
        Some(Kind::Video)
    } else {
        known(name)
    }
}
fn known(path: &str) -> Option<Kind> {
    if !path.contains('\\') {
        return None;
    }
    SNIFFED.read().unwrap().as_ref()?.get(&hash_full(path)).copied()
}

fn fnv(h: &mut u64, b: u8) {
    *h ^= b as u64;
    *h = h.wrapping_mul(0x100000001b3);
}

/// Huella de una ruta sin distinguir mayúsculas.
pub fn path_hash(dir: &str, name: &str) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for b in dir.trim_end_matches('\\').bytes().chain(std::iter::once(b'\\')).chain(name.bytes()) {
        fnv(&mut h, b.to_ascii_lowercase());
    }
    h
}

/// La tabla usa los bits altos de la huella, que en FNV se reparten peor.
fn mix(h: u64) -> u64 {
    (h ^ h >> 32).wrapping_mul(0x9e3779b97f4a7c15)
}

/// Reparte un recorrido de `n` elementos entre los núcleos y devuelve los trozos en orden.
pub fn par<T: Send>(n: usize, f: impl Fn(std::ops::Range<usize>) -> T + Sync) -> Vec<T> {
    let k = if n < 4000 { 1 } else { std::thread::available_parallelism().map_or(4, |x| x.get()).min(12) };
    if k == 1 {
        return vec![f(0..n)];
    }
    let c = n.div_ceil(k);
    std::thread::scope(|s| {
        let f = &f;
        let h: Vec<_> = (0..k).map(|i| s.spawn(move || f((i * c).min(n)..((i + 1) * c).min(n)))).collect();
        h.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

pub fn split_path(p: &str) -> (&str, &str) {
    match p.rfind('\\') {
        Some(i) => (&p[..i], &p[i + 1..]),
        None => ("", p),
    }
}

pub fn hash_full(p: &str) -> u64 {
    let (d, n) = split_path(p);
    path_hash(d, n)
}

/// Clave de miniatura: cambia si el archivo cambia.
pub fn media_key(ph: u64, size: u64, mtime: i64) -> u64 {
    let mut h = ph;
    for b in size.to_le_bytes().into_iter().chain(mtime.to_le_bytes()) {
        fnv(&mut h, b);
    }
    h
}

pub fn join(dir: &str, name: &str) -> String {
    let mut s = String::with_capacity(dir.len() + name.len() + 1);
    s.push_str(dir);
    if !dir.ends_with('\\') {
        s.push('\\');
    }
    s.push_str(name);
    s
}

impl Library {
    pub fn dir(&self, i: u32) -> &str {
        &self.dirs[self.items[i as usize].dir as usize]
    }
    pub fn path(&self, i: u32) -> String {
        join(self.dir(i), &self.items[i as usize].name)
    }
    pub fn key(&self, i: u32) -> u64 {
        let it = &self.items[i as usize];
        media_key(path_hash(self.dir(i), &it.name), it.size, it.mtime)
    }
    /// Copia para guardar en disco, sin la tabla de búsqueda.
    pub fn snapshot(&self) -> Library {
        Library { items: self.items.clone(), dirs: self.dirs.clone(), ..Default::default() }
    }
    fn hash_of(&self, i: u32) -> u64 {
        path_hash(self.dir(i), &self.items[i as usize].name)
    }
    pub fn find(&self, path: &str) -> Option<u32> {
        self.by_hash(hash_full(path))
    }
    pub fn by_hash(&self, h: u64) -> Option<u32> {
        self.by_path.find(mix(h), |&i| self.hash_of(i) == h).copied()
    }
    pub fn reindex(&mut self) {
        let hs = par(self.items.len(), |r| r.map(|i| self.hash_of(i as u32)).collect::<Vec<_>>()).concat();
        let mut t = hashbrown::HashTable::with_capacity(hs.len());
        for (i, h) in hs.iter().enumerate() {
            match t.entry(mix(*h), |&j: &u32| hs[j as usize] == *h, |&j| mix(hs[j as usize])) {
                hashbrown::hash_table::Entry::Occupied(mut e) => *e.get_mut() = i as u32,
                hashbrown::hash_table::Entry::Vacant(e) => {
                    e.insert(i as u32);
                }
            }
        }
        self.by_path = t;
    }

    pub fn upsert(&mut self, dir: &str, mut item: Item) {
        let h = path_hash(dir, &item.name);
        if let Some(i) = self.by_hash(h) {
            item.dir = self.items[i as usize].dir;
            self.items[i as usize] = item;
            return;
        }
        let d = match self.dirs.iter().position(|d| d.eq_ignore_ascii_case(dir)) {
            Some(d) => d as u32,
            None => {
                self.dirs.push(dir.into());
                self.dirs.len() as u32 - 1
            }
        };
        item.dir = d;
        self.items.push(item);
        let Library { dirs, items, by_path } = self;
        by_path.insert_unique(mix(h), items.len() as u32 - 1, |&i| {
            let it = &items[i as usize];
            mix(path_hash(&dirs[it.dir as usize], &it.name))
        });
    }

    pub fn remove(&mut self, path: &str) -> bool {
        let Some(i) = self.find(path) else { return false };
        // el último ocupa su lugar
        let last = self.items.len() as u32 - 1;
        let (h, hl) = (self.hash_of(i), self.hash_of(last));
        if let Ok(e) = self.by_path.find_entry(mix(h), |&j| j == i) {
            e.remove();
        }
        if let Some(j) = self.by_path.find_mut(mix(hl), |&j| j == last) {
            *j = i;
        }
        self.items.swap_remove(i as usize);
        true
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let tmp = file.with_extension("tmp");
        let mut f = std::fs::File::create(&tmp)?;
        let mut b = Vec::with_capacity(300 << 10);
        b.extend_from_slice(b"LAV2");
        b.extend((self.dirs.len() as u32).to_le_bytes());
        for d in &self.dirs {
            b.extend((d.len() as u16).to_le_bytes());
            b.extend(d.as_bytes());
        }
        b.extend((self.items.len() as u32).to_le_bytes());
        // en orden de fecha: al abrir, ordenar la galería es casi inmediato
        let mut ord: Vec<&Item> = self.items.iter().collect();
        ord.sort_by_key(|i| (i.date, i.dir));
        for i in ord {
            if b.len() > 256 << 10 {
                f.write_all(&b)?;
                b.clear();
            }
            b.extend(i.dir.to_le_bytes());
            b.extend((i.name.len() as u16).to_le_bytes());
            b.extend(i.name.as_bytes());
            b.push((i.kind == Kind::Video) as u8 | (i.probed as u8) << 1 | (i.cloud as u8) << 2);
            b.extend(i.size.to_le_bytes());
            b.extend(i.mtime.to_le_bytes());
            b.extend(i.date.to_le_bytes());
            b.extend(i.w.to_le_bytes());
            b.extend(i.h.to_le_bytes());
            b.extend(i.dur.to_le_bytes());
        }
        f.write_all(&b)?;
        drop(f);
        std::fs::rename(tmp, file)
    }

    pub fn load(file: &Path) -> Option<Library> {
        // proyectado: se lee sin copiarlo a memoria
        let b = unsafe { memmap2::Mmap::map(&std::fs::File::open(file).ok()?).ok()? };
        let mut r = Rd { b: &b, p: 0 };
        if r.take(4)? != b"LAV2" {
            return None;
        }
        let mut lib = Library::default();
        let nd = r.u32()?;
        for _ in 0..nd {
            let n = r.u16()? as usize;
            lib.dirs.push(std::str::from_utf8(r.take(n)?).ok()?.into());
        }
        let ni = r.u32()?;
        lib.items.reserve(ni as usize);
        for _ in 0..ni {
            let dir = r.u32()?;
            if dir >= nd {
                return None;
            }
            let n = r.u16()? as usize;
            let name = std::str::from_utf8(r.take(n)?).ok()?.into();
            let f = r.take(1)?[0];
            lib.items.push(Item {
                dir,
                name,
                kind: if f & 1 != 0 { Kind::Video } else { Kind::Photo },
                probed: f & 2 != 0,
                cloud: f & 4 != 0,
                size: r.u64()?,
                mtime: r.u64()? as i64,
                date: r.u64()? as i64,
                w: r.u32()?,
                h: r.u32()?,
                dur: f32::from_bits(r.u32()?),
            });
        }
        lib.reindex();
        Some(lib)
    }
}

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.p..self.p + n)?;
        self.p += n;
        Some(s)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

/// Carpeta de datos (índice, miniaturas, ajustes). `LIV_DATOS` la cambia, útil para pruebas.
pub fn data_dir() -> PathBuf {
    let p = std::env::var_os("LIV_DATOS").map(PathBuf::from).unwrap_or_else(|| {
        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into()));
        let (new, old) = (base.join("Liv"), base.join("Lavanda"));
        // antes se llamaba Lavanda: se conservan índice, miniaturas, favoritos y ajustes
        if !new.exists() && old.exists() && std::fs::rename(&old, &new).is_err() {
            return old;
        }
        new
    });
    let _ = std::fs::create_dir_all(&p);
    p
}

/// Diario breve (registro.txt): aperturas, cierres y errores, para poder explicar un fallo.
pub fn anota(s: &str) {
    use std::io::Write;
    let f = data_dir().join("registro.txt");
    if std::fs::metadata(&f).map_or(false, |m| m.len() > 200_000) {
        let _ = std::fs::rename(&f, f.with_extension("anterior.txt"));
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) + crate::scan::tz();
    let (y, m, d, h, mi, se) = civil(now);
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(f) {
        let _ = f.write_all(format!("{y}-{m:02}-{d:02} {h:02}:{mi:02}:{se:02} [{}] {s}\r\n", std::process::id()).as_bytes());
    }
}

// ---------- fechas ----------

pub fn civil(secs: i64) -> (i32, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86400);
    let s = secs.rem_euclid(86400) as u32;
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = (yoe + era * 400 + (m <= 2) as i64) as i32;
    (y, m, d, s / 3600, s / 60 % 60, s % 60)
}

pub fn from_civil(y: i32, m: u32, d: u32, h: u32, mi: u32, s: u32) -> i64 {
    let y = y as i64 - (m <= 2) as i64;
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146097 + doe - 719468) * 86400 + (h * 3600 + mi * 60 + s) as i64
}

pub const MESES: [&str; 12] = [
    "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre",
    "diciembre",
];

pub fn fecha_larga(t: i64) -> String {
    let (y, m, d, h, mi, _) = civil(t);
    const DIAS: [&str; 7] = ["jueves", "viernes", "sábado", "domingo", "lunes", "martes", "miércoles"];
    let dow = DIAS[t.div_euclid(86400).rem_euclid(7) as usize];
    format!("{dow} {d} de {} de {y}, {h:02}:{mi:02}", MESES[m as usize - 1])
}

pub fn tamano(b: u64) -> String {
    let u = ["B", "KB", "MB", "GB", "TB"];
    let mut f = b as f64;
    let mut i = 0;
    while f >= 1024.0 && i < 4 {
        f /= 1024.0;
        i += 1;
    }
    let s = if i == 0 || f >= 100.0 { format!("{f:.0}") } else { format!("{f:.1}") };
    format!("{} {}", s.replace('.', ","), u[i])
}

pub fn duracion(s: f64) -> String {
    let neg = if s < -0.5 { "-" } else { "" };
    let s = s.abs().round() as i64;
    if s >= 3600 {
        format!("{neg}{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{neg}{}:{:02}", s / 60, s % 60)
    }
}

pub fn miles(n: usize) -> String {
    let s = n.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            o.push('.');
        }
        o.push(c);
    }
    o
}

/// Fecha escrita en el nombre: IMG_20240831_1200, WhatsApp «IMG-20240831-WA», «2024-08-31 12.30»…
pub fn fecha_en_nombre(n: &str) -> Option<i64> {
    let dg: Vec<(usize, u32)> = n.bytes().enumerate().filter(|(_, c)| c.is_ascii_digit()).map(|(i, c)| (i, (c - b'0') as u32)).collect();
    let b = n.as_bytes();
    for s in 0..dg.len().saturating_sub(7) {
        let i0 = dg[s].0;
        if i0 > 0 && b[i0 - 1].is_ascii_digit() {
            continue;
        }
        // dígitos seguidos o separados por un solo carácter
        let w = &dg[s..];
        if (1..8).any(|k| w[k].0 - w[k - 1].0 > if k == 4 || k == 6 { 2 } else { 1 }) {
            continue;
        }
        let num = |a: usize, z: usize| w[a..z].iter().fold(0, |x, d| x * 10 + d.1);
        let (y, m, d) = (num(0, 4), num(4, 6), num(6, 8));
        if !(1990..=2100).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            continue;
        }
        let compact = w[7].0 - w[0].0 == 7;
        let ends = w.get(8).map_or(true, |x| x.0 - w[7].0 > 1);
        if compact && !ends && w.len() < 14 {
            continue;
        }
        let (mut h, mut mi, mut se) = (12, 0, 0);
        if w.len() >= 14 && w[8].0 - w[7].0 <= 5 && w[13].0 - w[8].0 <= 7 {
            let (a, b, c) = (num(8, 10), num(10, 12), num(12, 14));
            if a < 24 && b < 60 && c < 60 {
                (h, mi, se) = (a, b, c);
            }
        }
        return Some(from_civil(y as i32, m, d, h, mi, se));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contenido() {
        let f = |b: &[u8]| {
            let mut v = b.to_vec();
            v.resize(1024, 0);
            sniff_bytes(&v)
        };
        assert_eq!(f(b"\xff\xd8\xff\xe0"), Some(Kind::Photo));
        assert_eq!(f(b"\0\0\0\x20ftypheic"), Some(Kind::Photo));
        assert_eq!(f(b"\0\0\0\x20ftypisom"), Some(Kind::Video));
        assert_eq!(f(b"\0\0\0\x20ftypM4A "), None);
        assert_eq!(f(b"import x from 'react'; // .ts de TypeScript"), None);
        assert_eq!(f(b"PK\x03\x04"), None);
        let mut ts = vec![0u8; 1024];
        (0..5).for_each(|i| ts[i * 188] = 0x47);
        assert_eq!(sniff_bytes(&ts), Some(Kind::Video));
        assert!(doubtful("IMG_sin_extension") && doubtful("a.ts") && !doubtful("a.pdf"));
        remember_kind(hash_full("C:\\x\\foto"), Kind::Photo);
        assert_eq!(kind_of("c:\\X\\foto"), Some(Kind::Photo));
        assert_eq!(kind_of("C:\\x\\otra"), None);
    }
    #[test]
    fn fechas() {
        for t in [0i64, 951782400, 1735689599, 4102444800, -86400 * 400] {
            let (y, m, d, h, mi, s) = civil(t);
            assert_eq!(from_civil(y, m, d, h, mi, s), t);
        }
        let f = |n: &str| fecha_en_nombre(n).map(|t| civil(t));
        assert_eq!(f("IMG_20240831_153012.jpg"), Some((2024, 8, 31, 15, 30, 12)));
        assert_eq!(f("IMG-20230102-WA0003.jpg"), Some((2023, 1, 2, 12, 0, 0)));
        assert_eq!(f("WhatsApp Image 2025-03-04 at 10.20.30.jpeg"), Some((2025, 3, 4, 10, 20, 30)));
        assert_eq!(f("1234567890123.jpg"), None);
        assert_eq!(f("foto 99999999.jpg"), None);
        assert!(fecha_larga(0).starts_with("jueves 1 de enero"));
    }
    #[test]
    fn indice_ida_y_vuelta() {
        let mut l = Library::default();
        for i in 0..50 {
            l.upsert(
                if i % 2 == 0 { "C:\\a" } else { "D:\\Ñandú" },
                Item { dir: 0, name: format!("f{i}.jpg").as_str().into(), kind: Kind::Photo, size: i, mtime: 5, date: 6, w: 7, h: 8, dur: 1.5, probed: true, cloud: false },
            );
        }
        assert!(l.remove("d:\\Ñandú\\F1.JPG"));
        assert!(l.find("C:\\a\\f1.jpg").is_none());
        let f = std::env::temp_dir().join(format!("lav_test_{}.bin", std::process::id()));
        l.save(&f).unwrap();
        let m = Library::load(&f).unwrap();
        std::fs::remove_file(&f).unwrap();
        assert_eq!(m.items.len(), 49);
        // quitar y poner sin parar no pierde a nadie
        let mut z = m.clone();
        for i in (0..50).step_by(3) {
            z.remove(&if i % 2 == 0 { format!("c:\\A\\F{i}.jpg") } else { format!("D:\\Ñandú\\f{i}.jpg") });
        }
        assert_eq!(z.items.len(), 32);
        assert!((0..32).all(|i| z.find(&z.path(i)) == Some(i)));
        assert!(!z.remove("C:\\a\\f0.jpg"));
        // al guardar se reordena por fecha: se compara por ruta, no por posición
        for i in 0..49 {
            let j = m.find(&l.path(i)).expect("falta en el índice");
            assert_eq!(m.path(j), l.path(i));
            assert_eq!(m.key(j), l.key(i));
        }
        assert!(m.items.windows(2).all(|w| w[0].date <= w[1].date));
    }
}
