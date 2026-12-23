//! Miniaturas: caché en disco, grupo de hilos por prioridad y texturas con límite de memoria.
use crate::model::*;
use crate::{decode, video::Grabber};
use eframe::egui::{self, Color32, ColorImage, TextureHandle, TextureOptions};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::os::windows::fs::FileExt;
use std::sync::atomic::{AtomicU64, Ordering::*};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

pub const SIDE: u32 = 400;
/// Memoria de vídeo para miniaturas; lo que está a la vista no se quita aunque se pase.
pub static QUOTA:AtomicU64=AtomicU64::new(2048<<20);
pub static PRIVATE:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
const BUDGET: usize = 110 << 20;

#[derive(Clone, Copy)]
struct Rec {
    off: u64,
    len: u32,
    w: u32,
    h: u32,
    dur: f32,
}

struct Disk {
    folder:std::path::PathBuf,
    lease:std::fs::File,
    data: std::fs::File,
    idx: std::fs::File,
    map: HashMap<u64, Rec>,
    end: u64,
    /// Lo anterior a este punto ya se soltó: el archivo tiene ahí un hueco que no ocupa disco.
    base: u64,
}

/// Convierte el principio del archivo en un hueco. No mueve ni reescribe nada de lo que queda.
fn hollow(file: &std::path::Path, to: u64) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{Foundation::HANDLE, System::IO::DeviceIoControl};
    const SPARSE: u32 = 0x900C4;
    const ZERO: u32 = 0x980C8;
    let Ok(f) = std::fs::File::options().write(true).open(file) else { return false };
    let (h, range, mut n) = (HANDLE(f.as_raw_handle() as _), [0u64, to], 0);
    unsafe {
        DeviceIoControl(h, SPARSE, None, 0, None, 0, Some(&mut n), None).is_ok()
            && DeviceIoControl(h, ZERO, Some(range.as_ptr() as _), 16, None, 0, Some(&mut n), None).is_ok()
    }
}

impl Disk {
    fn open() -> Option<Disk> {
        Self::in_folder(data_dir())
    }
    fn in_folder(d:std::path::PathBuf)->Option<Disk>{
        let lease=std::fs::File::options().read(true).write(true).create(true).truncate(false).open(d.join("miniaturas.lock")).ok()?;
        lease.lock_shared().ok()?;
        let o = |n: &str| std::fs::OpenOptions::new().read(true).append(true).create(true).open(d.join(n)).ok();
        let (data, idx) = (o("miniaturas.bin")?, o("miniaturas.idx")?);
        let end = data.metadata().ok()?.len();
        let b = std::fs::read(d.join("miniaturas.idx")).ok()?;
        let mut map = HashMap::with_capacity(b.len() / 32);
        let mut base = 0;
        for r in b.chunks_exact(32) {
            let u4 = |i: usize| u32::from_le_bytes(r[i..i + 4].try_into().unwrap());
            let u8_ = |i: usize| u64::from_le_bytes(r[i..i + 8].try_into().unwrap());
            let rec = Rec { off: u8_(8), len: u4(16), w: u4(20), h: u4(24), dur: f32::from_bits(u4(28)) };
            // sin clave ni tamaño: hasta dónde llega el hueco
            if u8_(0) == 0 && rec.len == 0 && rec.off <= end {
                base = base.max(rec.off);
            }
            // los que fallaron otra vez se reintentan: el disco pudo estar ocupado
            if rec.len > 0 && rec.len < 16_777_216 && rec.off.saturating_add(rec.len as u64) <= end {
                map.insert(u8_(0), rec);
            }
        }
        map.retain(|_, r: &mut Rec| r.off >= base);
        Some(Disk { folder:d,lease,data, idx, map, end, base })
    }
    /// Hay sitio para `more` bytes. Si la caché está llena, suelta de una vez el octavo más antiguo.
    fn room(&mut self, more: u64) -> bool {
        let quota = QUOTA.load(Relaxed);
        let end = self.data.metadata().map_or(self.end, |m| m.len());
        let index = self.idx.metadata().map_or(0, |m| m.len()) + 32;
        if end - self.base.min(end) + more + index <= quota {
            return true;
        }
        let keep = (quota - quota / 8).saturating_sub(index + more);
        let to = end.saturating_sub(keep) >> 16 << 16; // el disco suelta bloques enteros
        if keep == 0 || to <= self.base || !hollow(&self.folder.join("miniaturas.bin"), to) {
            return false;
        }
        self.base = to;
        self.map.retain(|_, r| r.off >= to);
        let mut b = [0; 32];
        b[8..16].copy_from_slice(&to.to_le_bytes());
        self.idx.write_all(&b).is_ok()
    }
    fn put(&mut self, key: u64, jpg: &[u8], w: u32, h: u32, dur: f32) {
        if PRIVATE.load(Relaxed)||jpg.is_empty()||!self.room(jpg.len() as u64)||self.data.write_all(jpg).is_err() {
            return;
        }
        // otra ventana puede estar escribiendo a la vez: la posición real, tras escribir, manda
        use std::io::Seek;
        self.end = self.data.stream_position().unwrap_or(self.end + jpg.len() as u64);
        let r = Rec { off: self.end - jpg.len() as u64, len: jpg.len() as u32, w, h, dur };
        let mut b = Vec::with_capacity(32);
        b.extend(key.to_le_bytes());
        b.extend(r.off.to_le_bytes());
        b.extend(r.len.to_le_bytes());
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.extend(dur.to_le_bytes());
        let _ = self.idx.write_all(&b);
        self.map.insert(key, r);
    }
}

#[derive(Clone)]
pub struct Req {
    pub key: u64,
    pub path: String,
    pub video: bool,
}

struct Done {
    key: u64,
    path: String,
    img: Option<ColorImage>,
    w: u32,
    h: u32,
    dur: f32,
}

#[derive(Default)]
struct Queue {
    any: VecDeque<Req>,
    video: VecDeque<Req>,
    wanted: HashSet<u64>,
    busy: HashSet<u64>,
}

struct Shared {
    q: Mutex<Queue>,
    cv: Condvar,
    disk: Mutex<Option<Disk>>,
}

pub struct Slot {
    pub tex: Option<TextureHandle>,
    pub avg: Color32,
    pub born: f64,
    used: u64,
    bytes: usize,
}

pub struct Thumbs {
    sh: Arc<Shared>,
    rx: Receiver<Done>,
    pub slots: HashMap<u64, Slot>,
    ready: VecDeque<Done>,
    frame: u64,
    last: Vec<u64>,
    pub made: Arc<AtomicU64>,
}

/// Lo que se aprende al decodificar: (ruta, ancho, alto, duración).
pub type Learned = (String, u32, u32, f32);

pub fn encode(img: &ColorImage) -> Vec<u8> {
    let [w, h] = img.resolution();
    let mut rgb = Vec::with_capacity(w * h * 3);
    for p in img.pixels() {
        // transparencia sobre un lavanda muy claro
        let k = 255 - p.a() as u32;
        rgb.push((p.r() as u32 + 240 * k / 255).min(255) as u8);
        rgb.push((p.g() as u32 + 236 * k / 255).min(255) as u8);
        rgb.push((p.b() as u32 + 250 * k / 255).min(255) as u8);
    }
    let mut out = Vec::new();
    let _ = jpeg_encoder::Encoder::new(&mut out, 82).encode(&rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb);
    out
}

pub fn from_jpeg(b: &[u8]) -> Option<ColorImage> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let o = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(b), o);
    let px = d.decode().ok()?;
    let (w, h) = d.dimensions()?;
    Some(ColorImage::from_rgba_premultiplied([w as usize, h as usize], &px))
}

fn load_cached(sh: &Shared, r: &Req) -> Option<Done> {
    let (rec, f) = {
        let mut g = sh.disk.lock().unwrap();
        let d = g.as_mut()?;
        (*d.map.get(&r.key)?, d.data.try_clone().ok()?)
    };
    let fail = Done { key: r.key, path: String::new(), img: None, w: rec.w, h: rec.h, dur: rec.dur };
    if rec.len == 0 {
        return Some(fail); // archivo que ya se supo ilegible
    }
    let mut b = vec![0; rec.len as usize];
    f.seek_read(&mut b, rec.off).ok()?;
    let img = from_jpeg(&b)?;
    Some(Done { img: Some(img), path: r.path.clone(), ..fail })
}

fn store(sh: &Shared, d: &Done) {
    let jpg = d.img.as_ref().map(encode).unwrap_or_default();
    if let Some(k) = sh.disk.lock().unwrap().as_mut() {
        k.put(d.key, &jpg, d.w, d.h, d.dur);
    }
}

fn worker(sh: Arc<Shared>, tx: Sender<Done>, ctx: egui::Context, video: bool, made: Arc<AtomicU64>) {
    let mut grab: Option<Grabber> = None;
    loop {
        let r = {
            let mut g = sh.q.lock().unwrap();
            loop {
                let r = if video { g.video.pop_front() } else { g.any.pop_front() };
                match r {
                    Some(r) if !g.wanted.contains(&r.key) => {
                        g.busy.remove(&r.key);
                    }
                    Some(r) => {
                        g.busy.insert(r.key);
                        break r;
                    }
                    // sin videos que mirar, el motor de miniaturas se apaga y devuelve su memoria
                    None if grab.is_some() => {
                        let (h, t) = sh.cv.wait_timeout(g, std::time::Duration::from_secs(6)).unwrap();
                        g = h;
                        if t.timed_out() && g.video.is_empty() {
                            drop(g);
                            grab = None;
                            g = sh.q.lock().unwrap();
                        }
                    }
                    None => g = sh.cv.wait(g).unwrap(),
                }
            }
        };
        let d = if video {
            if grab.is_none() {
                grab = Grabber::new(3).ok();
            }
            let Some(gr) = grab.as_mut() else {
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            };
            let f = gr.grab(&r.path, 0.12, true, SIDE).or_else(|| gr.grab(&r.path, 0.0, false, SIDE));
            gr.close();
            let d = match f {
                Some(f) => Done { key: r.key, path: r.path, w: f.w, h: f.h, dur: f.dur, img: Some(f.img) },
                None => Done { key: r.key, path: r.path, w: 0, h: 0, dur: 0.0, img: None },
            };
            store(&sh, &d);
            made.fetch_add(1, Relaxed);
            d
        } else if let Some(d) = load_cached(&sh, &r) {
            d
        } else if r.video {
            let mut g = sh.q.lock().unwrap();
            g.video.push_back(r);
            sh.cv.notify_all();
            continue;
        } else {
            let p = decode::decode(std::path::Path::new(&r.path), SIDE);
            let d = match p {
                Some(p) => Done { key: r.key, path: r.path, w: p.w, h: p.h, dur: 0.0, img: Some(p.img) },
                None => Done { key: r.key, path: r.path, w: 0, h: 0, dur: 0.0, img: None },
            };
            store(&sh, &d);
            made.fetch_add(1, Relaxed);
            d
        };
        if tx.send(d).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

impl Thumbs {
    pub fn new(ctx: &egui::Context) -> Thumbs {
        let (tx, rx) = std::sync::mpsc::channel();
        let sh = Arc::new(Shared { q: Default::default(), cv: Condvar::new(), disk: Mutex::new(None) });
        let made = Arc::new(AtomicU64::new(0));
        let n = std::thread::available_parallelism().map_or(4, |n| n.get());
        {
            let (sh, tx, ctx, made) = (sh.clone(), tx, ctx.clone(), made.clone());
            std::thread::spawn(move || {
                *sh.disk.lock().unwrap() = Disk::open();
                for i in 0..(n.saturating_sub(4)).clamp(2, 12) + 3 {
                    let (sh, tx, ctx, made) = (sh.clone(), tx.clone(), ctx.clone(), made.clone());
                    std::thread::spawn(move || worker(sh, tx, ctx, i < 3, made));
                }
            });
        }
        Thumbs { sh, rx, slots: HashMap::new(), ready: VecDeque::new(), frame: 0, last: vec![], made }
    }

    /// Publica lo que hace falta ahora, en orden de prioridad; lo que ya no interesa se descarta.
    pub fn want(&mut self, reqs: impl Iterator<Item = (u64, Box<dyn FnOnce() -> (String, bool)>)>) {
        let mut keys = vec![];
        let mut miss = vec![];
        for (k, f) in reqs {
            keys.push(k);
            match self.slots.get_mut(&k) {
                Some(s) => s.used = self.frame,
                None => miss.push((k, f)),
            }
        }
        if keys == self.last && miss.is_empty() {
            return;
        }
        let mut g = self.sh.q.lock().unwrap();
        g.wanted = keys.iter().copied().collect();
        self.last = keys;
        let old: HashMap<u64, Req> = g.any.drain(..).map(|r| (r.key, r)).collect();
        let mut old = old;
        for (k, f) in miss {
            if g.busy.contains(&k) {
                continue;
            }
            let r = old.remove(&k).unwrap_or_else(|| {
                let (path, video) = f();
                Req { key: k, path, video }
            });
            g.any.push_back(r);
        }
        drop(g);
        self.sh.cv.notify_all();
    }

    /// Sube a la GPU lo que haya llegado, sin pasarse del presupuesto del cuadro.
    pub fn poll(&mut self, ctx: &egui::Context, learned: &mut Vec<Learned>) {
        self.frame += 1;
        self.ready.extend(self.rx.try_iter());
        let now = ctx.input(|i| i.time);
        let t0 = std::time::Instant::now();
        while let Some(d) = self.ready.pop_front() {
            self.sh.q.lock().unwrap().busy.remove(&d.key);
            if !d.path.is_empty() && d.w > 0 {
                learned.push((d.path, d.w, d.h, d.dur));
            }
            // con sus reducciones, una textura ocupa un tercio más
            let bytes = d.img.as_ref().map_or(0, |i| i.pixels().len() * 16 / 3);
            let (tex, avg) = match d.img {
                Some(img) => {
                    let avg = average(&img);
                    let o = TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
                    (Some(ctx.load_texture("mini", img, o)), avg)
                }
                None => (None, Color32::TRANSPARENT),
            };
            self.slots.insert(d.key, Slot { tex, avg, born: now, used: self.frame, bytes });
            if t0.elapsed().as_micros() > 2500 {
                break;
            }
        }
        if !self.ready.is_empty() {
            ctx.request_repaint();
        }
        let mut sum: usize = self.slots.values().map(|s| s.bytes + 256).sum();
        if sum > BUDGET + BUDGET / 8 {
            let mut v: Vec<(u64, u64)> = self.slots.iter().filter(|(_, s)| s.used + 2 < self.frame).map(|(k, s)| (s.used, *k)).collect();
            v.sort_unstable();
            for (_, k) in v {
                if sum <= BUDGET {
                    break;
                }
                sum -= self.slots.remove(&k).map_or(0, |s| s.bytes + 256);
            }
            self.last.clear();
        }
    }

    pub fn get(&self, key: u64) -> Option<&Slot> {
        self.slots.get(&key)
    }
    /// Lee de la caché en disco la imagen de una miniatura.
    pub fn image(&self, key: u64) -> Option<ColorImage> {
        load_cached(&self.sh, &Req { key, path: String::new(), video: false })?.img
    }
    pub fn pending(&self) -> usize {
        let g = self.sh.q.lock().unwrap();
        g.any.len() + g.video.len() + g.busy.len()
    }
    pub fn clear_disk(&self)->bool{self.repack(false)}
    pub fn compact(&self)->bool{self.repack(true)}
    fn repack(&self,retain:bool)->bool{
        let mut guard=self.sh.disk.lock().unwrap();
        let Some(d)=guard.as_mut() else{return false};
        let _=d.lease.unlock();
        if d.lease.try_lock().is_err(){let _=d.lease.lock_shared();return false}
        let mut recs:Vec<_>=if retain{d.map.iter().map(|(&k,&v)|(k,v)).collect()}else{vec![]};
        recs.sort_unstable_by_key(|(_,v)|std::cmp::Reverse(v.off));
        let cap=QUOTA.load(Relaxed)*3/4;
        let mut total=0;
        recs.retain(|(_,v)|{total+=v.len as u64+32;total<=cap});
        // Copiar hacia el principio en orden ascendente evita pisar el siguiente origen.
        let result=(||->std::io::Result<()>{
            std::fs::File::options().write(true).open(d.folder.join("miniaturas.idx"))?.set_len(0)?;
            d.map.clear();
            let f=std::fs::File::options().write(true).open(d.folder.join("miniaturas.bin"))?;
            let mut off=0u64;
            for (key,mut rec) in recs.into_iter().rev(){
                let mut bytes=vec![0;rec.len as usize];
                if d.data.seek_read(&mut bytes,rec.off)?!=bytes.len(){continue}
                if f.seek_write(&bytes,off)?!=bytes.len(){return Err(std::io::Error::other("Caché incompleta"))}
                rec.off=off;
                let mut b=Vec::with_capacity(32);
                b.extend(key.to_le_bytes());b.extend(off.to_le_bytes());b.extend(rec.len.to_le_bytes());
                b.extend(rec.w.to_le_bytes());b.extend(rec.h.to_le_bytes());b.extend(rec.dur.to_le_bytes());
                d.idx.write_all(&b)?;
                d.map.insert(key,rec);
                off+=rec.len as u64;
            }
            f.set_len(off)?;
            d.end=off;
            d.base=0;
            Ok(())
        })();
        let _=d.lease.unlock();let _=d.lease.lock_shared();
        if let Err(e)=&result {anota(&format!("Compactación: {e}"));}
        result.is_ok()
    }
    pub fn cache_size(&self) -> u64 {
        self.sh.disk.lock().unwrap().as_ref().map_or(0, |d| d.end - d.base.min(d.end))
    }
}

fn average(i: &ColorImage) -> Color32 {
    let p = i.pixels();
    let step = (p.len() / 256).max(1);
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for c in p.iter().step_by(step) {
        r += c.r() as u32;
        g += c.g() as u32;
        b += c.b() as u32;
        n += 1;
    }
    let n = n.max(1);
    Color32::from_rgb((r / n) as u8, (g / n) as u8, (b / n) as u8)
}

/// Versión diminuta y difuminada para usar de fondo ambiental.
pub fn ambient(img: &ColorImage) -> ColorImage {
    let [w, h] = img.resolution();
    let n = 12usize;
    let mut v = vec![[0f32; 3]; n * n];
    for y in 0..n {
        for x in 0..n {
            let (x0, x1) = (x * w / n, ((x + 1) * w / n).max(x * w / n + 1).min(w));
            let (y0, y1) = (y * h / n, ((y + 1) * h / n).max(y * h / n + 1).min(h));
            let mut c = 0f32;
            for yy in (y0..y1).step_by(3) {
                for xx in (x0..x1).step_by(3) {
                    let p = img.pixels()[yy * w + xx];
                    for (k, s) in [p.r(), p.g(), p.b()].into_iter().enumerate() {
                        v[y * n + x][k] += s as f32;
                    }
                    c += 1.0;
                }
            }
            v[y * n + x].iter_mut().for_each(|k| *k /= c.max(1.0));
        }
    }
    // desenfoque separable sobre la rejilla y ampliación suave
    for _ in 0..2 {
        let s = v.clone();
        for y in 0..n {
            for x in 0..n {
                let mut a = [0f32; 3];
                let mut c = 0.0;
                for (dx, dy) in [(0i32, 0i32), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                    if (0..n as i32).contains(&xx) && (0..n as i32).contains(&yy) {
                        (0..3).for_each(|k| a[k] += s[yy as usize * n + xx as usize][k]);
                        c += 1.0;
                    }
                }
                (0..3).for_each(|k| v[y * n + x][k] = a[k] / c);
            }
        }
    }
    let m = 96usize;
    let mut px = Vec::with_capacity(m * m);
    let sm = |t: f32| t * t * (3.0 - 2.0 * t);
    for y in 0..m {
        for x in 0..m {
            let (fx, fy) = (x as f32 / (m - 1) as f32 * (n - 1) as f32, y as f32 / (m - 1) as f32 * (n - 1) as f32);
            let (x0, y0) = ((fx as usize).min(n - 2), (fy as usize).min(n - 2));
            let (tx, ty) = (sm(fx - x0 as f32), sm(fy - y0 as f32));
            let q = |k: usize| {
                let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
                l(l(v[y0 * n + x0][k], v[y0 * n + x0 + 1][k], tx), l(v[(y0 + 1) * n + x0][k], v[(y0 + 1) * n + x0 + 1][k], tx), ty) as u8
            };
            px.push(Color32::from_rgb(q(0), q(1), q(2)));
        }
    }
    ColorImage::new([m, m], px)
}

#[test]
fn compactar_vaciar_y_reabrir(){
    let dir=std::env::temp_dir().join(format!("liv-cache-test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&dir).unwrap();
    let mut disk=Disk::in_folder(dir.clone()).unwrap();
    disk.put(1,b"primero",1,1,0.);
    disk.put(2,b"segundo",1,1,0.);
    disk.put(1,b"nuevo",1,1,0.);
    let cache=Thumbs{
        sh:Arc::new(Shared{q:Default::default(),cv:Condvar::new(),disk:Mutex::new(Some(disk))}),
        rx:std::sync::mpsc::channel().1,slots:HashMap::new(),ready:VecDeque::new(),frame:0,last:vec![],made:Arc::new(AtomicU64::new(0))
    };
    let other=Disk::in_folder(dir.clone()).unwrap();
    assert!(!cache.compact());
    drop(other);
    assert!(cache.compact());
    assert_eq!(std::fs::read(dir.join("miniaturas.bin")).unwrap(),b"segundonuevo");
    assert_eq!(Disk::in_folder(dir.clone()).unwrap().map.len(),2);
    assert!(cache.clear_disk());
    assert_eq!(cache.cache_size(),0);
    drop(cache);
    assert!(Disk::in_folder(dir.clone()).unwrap().map.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Llena varias veces el límite: el disco ocupado no lo pasa y lo reciente sigue ahí, también al reabrir.
#[test]
fn al_llenarse_suelta_lo_antiguo(){
    use std::os::windows::io::AsRawHandle;
    let dir=std::env::temp_dir().join(format!("liv-lleno-{}",std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut d=Disk::in_folder(dir.clone()).unwrap();
    let old=QUOTA.swap(4<<20,Relaxed);
    let body=|k:u64|vec![(k%250+1) as u8;20_000];
    for k in 1..=1000 {d.put(k,&body(k),1,1,0.);}
    let used=|d:&Disk|{
        let mut i=windows::Win32::Storage::FileSystem::FILE_STANDARD_INFO::default();
        unsafe{windows::Win32::Storage::FileSystem::GetFileInformationByHandleEx(windows::Win32::Foundation::HANDLE(d.data.as_raw_handle() as _),windows::Win32::Storage::FileSystem::FileStandardInfo,&mut i as *mut _ as _,std::mem::size_of_val(&i) as u32)}.unwrap();
        i.AllocationSize as u64
    };
    let check=|d:&Disk|{
        assert!(d.map.len()>150&&d.map.contains_key(&1000)&&!d.map.contains_key(&1),"{}",d.map.len());
        for (&k,r) in &d.map{
            let mut b=vec![0;r.len as usize];
            d.data.seek_read(&mut b,r.off).unwrap();
            assert!(b==body(k));
        }
    };
    check(&d);
    assert!(used(&d)<=(4<<20)+(1<<17),"{}",used(&d));
    let n=d.map.len();
    drop(d);
    let d=Disk::in_folder(dir.clone()).unwrap();
    assert_eq!(d.map.len(),n);
    check(&d);
    QUOTA.store(old,Relaxed);
    drop(d);
    std::fs::remove_dir_all(&dir).unwrap();
}
