//! Un video abierto: lee, decodifica y deja listos cuadros y sonido.
//! Tres hilos (lectura, imagen, sonido) y colas cortas; al saltar cambia `serial` y todo lo viejo se tira.
use super::{
    gpu::{Frame, Gpu, Pool},
    subs::{self, Style, Track},
};
use std::{
    collections::VecDeque,
    ffi::{c_char, c_void, CStr, CString},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
};

pub const QUEUE: usize = 4;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Info {
    pub dur: f64,
    pub fps: f64,
    pub sar: f64,
    pub w: i32,
    pub h: i32,
    pub rot: i32,
    pub video: i32,
    pub audio: i32,
    pub probed: i32,
    codec: [c_char; 32],
    acodec: [c_char; 32],
    streams: i32,
    chapters: i32,
    pub rate: f64,
    format: [c_char; 32],
}
fn text(c: &[c_char]) -> String {
    unsafe { CStr::from_ptr(c.as_ptr()) }.to_string_lossy().into()
}
/// Un dato técnico del archivo (ver `ff_text`).
fn fact(h: H, k: i32) -> String {
    let mut b = [0 as c_char; 160];
    unsafe { ff_text(h.p(), k, b.as_mut_ptr(), 160) };
    text(&b)
}
/// Una pista de sonido del archivo.
#[derive(Clone, Default)]
pub struct Sound {
    pub id: i32,
    pub lang: String,
    pub title: String,
    pub codec: String,
    pub ch: i32,
    pub rate: i32,
    pub def: bool,
}
#[repr(C)]
struct RawTrack {
    id: i32,
    kind: i32,
    ch: i32,
    rate: i32,
    def: i32,
    codec: [c_char; 24],
    lang: [c_char; 16],
    title: [c_char; 96],
}
#[repr(C)]
struct RawSub {
    id: i32,
    r: [i32; 6],
    start: f64,
    end: f64,
    text: *mut c_char,
    rgba: *mut u8,
}
impl Info {
    pub fn format(&self) -> String {
        text(&self.format)
    }
    pub fn codec(&self) -> String {
        text(&self.codec)
    }
}
#[repr(C)]
pub struct Raw {
    pub av: *mut c_void,
    pub tex: *mut c_void,
    pub d0: *const u8,
    pub d1: *const u8,
    pub pts: f64,
    pub dur: f64,
    pub idx: i32,
    pub s0: i32,
    pub s1: i32,
    pub w: i32,
    pub h: i32,
    pub ten: i32,
    pub space: i32,
    pub full: i32,
    pub trc: i32,
    pub prim: i32,
    /// 1 entrelazado con el campo superior primero, 2 con el inferior
    pub inter: i32,
    pub wide: i32,
    pub peak: f32,
}
extern "C" {
    pub fn ff_device(d: *mut c_void) -> *mut c_void;
    fn ff_open(p: *const c_char, dev: *mut c_void, queue: i32, rate: i32, ch: i32, want: i32, soft: i32, o: *mut Info, err: *mut c_char) -> *mut c_void;
    fn ff_close(h: *mut c_void);
    fn ff_abort(h: *mut c_void, v: i32);
    fn ff_vopen(h: *mut c_void, soft: i32) -> i32;
    fn ff_read(h: *mut c_void, out: *mut *mut c_void, pts: *mut f64) -> i32;
    fn ff_size(p: *mut c_void) -> i32;
    fn ff_pfree(p: *mut c_void);
    fn ff_seek(h: *mut c_void, t: f64) -> i32;
    fn ff_vskip(h: *mut c_void, on: i32);
    fn ff_vflush(h: *mut c_void);
    fn ff_aflush(h: *mut c_void);
    fn ff_vsend(h: *mut c_void, p: *mut c_void) -> i32;
    fn ff_asend(h: *mut c_void, p: *mut c_void) -> i32;
    fn ff_vrecv(h: *mut c_void, o: *mut Raw) -> i32;
    fn ff_arecv(h: *mut c_void, out: *mut f32, cap: i32, pts: *mut f64) -> i32;
    fn ff_track(h: *mut c_void, i: i32, o: *mut RawTrack) -> i32;
    fn ff_chapter(h: *mut c_void, i: i32, name: *mut c_char, n: i32) -> f64;
    fn ff_sub(h: *mut c_void, p: *mut c_void, pts: f64, o: *mut RawSub, cap: i32) -> i32;
    fn ff_mfree(p: *mut c_void);
    fn ff_subhead(h: *mut c_void, i: i32) -> *const c_char;
    fn ff_text(h: *mut c_void, k: i32, o: *mut c_char, n: i32);
    pub fn ff_ffree(f: *mut c_void);
}
#[derive(Clone, Copy)]
struct H(*mut c_void);
unsafe impl Send for H {}
unsafe impl Sync for H {}
impl H {
    fn p(self) -> *mut c_void {
        self.0
    }
}
struct Pkt(*mut c_void, f64);
unsafe impl Send for Pkt {}
impl Drop for Pkt {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ff_pfree(self.0) }
        }
    }
}
impl Pkt {
    fn take(mut self) -> *mut c_void {
        std::mem::replace(&mut self.0, std::ptr::null_mut())
    }
}

#[derive(Default)]
pub struct St {
    pub info: Option<Result<Info, String>>,
    pk: [VecDeque<Pkt>; 2],
    bytes: usize,
    eof: bool,
    seek: Option<f64>,
    pub serial: u32,
    target: f64,
    pub frames: VecDeque<Frame>,
    pub veof: bool,
    pub aeof: bool,
    /// sonido listo, entrelazado, y el instante de su primera muestra
    pub ring: VecDeque<f32>,
    pub ring_pts: f64,
    quit: bool,
    pub hw: bool,
    pub sounds: Vec<Sound>,
    /// pista de sonido abierta
    pub sound: i32,
    pub subs: Vec<Track>,
    pub chapters: Vec<(f64, String)>,
    /// se pidió un vistazo: basta el cuadro clave más cercano
    quick: bool,
    /// datos para la ficha, en el orden de `ff_text`
    pub facts: Vec<String>,
    closed: bool,
}
impl St {
    /// Hasta qué instante hay algo leído del archivo.
    pub fn ahead(&self) -> Option<f64> {
        let v = |k: usize| self.pk[k].back().map(|p| p.1).filter(|t| !t.is_nan());
        v(0).or(v(1)).or(self.frames.back().map(|f| f.pts))
    }
    pub fn info(&self) -> Option<&Info> {
        self.info.as_ref()?.as_ref().ok()
    }
}

pub struct Session {
    pub path: String,
    st: Mutex<St>,
    cv: Condvar,
    rate: usize,
    ch: usize,
    /// pista de sonido pedida: -1 la mejor, -2 ninguna
    want: i32,
    /// decodificar con el procesador
    soft: bool,
    gpu: Arc<Gpu>,
    wake: Box<dyn Fn() + Send + Sync>,
}

/// Quien la posee la cierra al soltarla; los hilos sólo tienen la parte interna.
pub struct Owned(pub Arc<Session>);
impl Drop for Owned {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        s.quit = true;
        let old = std::mem::take(&mut s.frames);
        drop(s);
        drop(old);
        self.0.cv.notify_all();
    }
}

impl Owned {
    /// La cierra y espera a que suelte el archivo (antes de borrarlo o cambiarle el nombre).
    pub fn close(self) {
        let s = self.0.clone();
        drop(self);
        let _ = s.cv.wait_timeout_while(s.lock(), std::time::Duration::from_secs(2), |s| !s.closed);
    }
}

impl Session {
    pub fn lock(&self) -> MutexGuard<'_, St> {
        self.st.lock().unwrap()
    }
    pub fn poke(&self) {
        self.cv.notify_all();
    }
    pub fn open(path: String, gpu: Arc<Gpu>, rate: usize, ch: usize, want: i32, soft: bool, from: f64, wake: impl Fn() + Send + Sync + 'static) -> Owned {
        let s = Arc::new(Session { path, st: Default::default(), cv: Condvar::new(), rate, ch, want, soft, gpu, wake: Box::new(wake) });
        s.lock().target = f64::MIN;
        if from > 0.0 {
            s.seek(from);
        }
        let r = s.clone();
        thread::spawn(move || r.run());
        Owned(s)
    }
    /// El cuadro clave anterior a `t`, sin decodificar hasta el punto exacto.
    pub fn peek(&self, t: f64) {
        let mut s = self.lock();
        let _old = self.reset(&mut s, f64::MIN);
        (s.seek, s.quick) = (Some(t.max(0.0)), true);
        drop(s);
    }
    pub fn seek(&self, t: f64) {
        let mut s = self.lock();
        s.quick = false;
        let _old = self.reset(&mut s, if t <= 0.0 { f64::MIN } else { t });
        drop(s);
    }
    /// Devuelve los cuadros viejos: soltarlos toca la gráfica, y eso nunca con la sesión tomada
    /// (el hilo de dibujo toma primero la gráfica y después la sesión: se esperarían uno a otro).
    #[must_use]
    fn reset(&self, s: &mut St, t: f64) -> VecDeque<Frame> {
        s.serial += 1;
        s.seek = Some(t.max(0.0));
        s.target = t;
        s.pk.iter_mut().for_each(|q| q.clear());
        let old = std::mem::take(&mut s.frames);
        s.ring.clear();
        s.bytes = 0;
        let (v, a) = s.info().map_or((true, true), |i| (i.video > 0, i.audio > 0));
        (s.eof, s.veof, s.aeof) = (false, !v, !a);
        self.cv.notify_all();
        old
    }

    fn run(self: Arc<Self>) {
        let mut info: Info = unsafe { std::mem::zeroed() };
        let mut err = [0 as c_char; 256];
        let p = CString::new(self.path.replace('\0', "")).unwrap();
        let h = H(unsafe { ff_open(p.as_ptr(), self.gpu.ff.0, QUEUE as i32 + 4, self.rate as i32, self.ch as i32, self.want, self.soft as i32, &mut info, err.as_mut_ptr()) });
        {
            let mut s = self.lock();
            if !h.0.is_null() {
                s.sound = -1;
                for i in 0..info.streams {
                    unsafe {
                        let mut t: RawTrack = std::mem::zeroed();
                        let on = ff_track(h.p(), i, &mut t);
                        let (lang, title, codec) = (text(&t.lang), text(&t.title), text(&t.codec));
                        if t.kind == 1 {
                            s.sounds.push(Sound { id: i, lang, title, codec, ch: t.ch, rate: t.rate, def: t.def != 0 });
                            if on != 0 {
                                s.sound = i;
                            }
                        } else if t.kind == 2 && self.want != -2 {
                            let style = Style::of(&codec, &CStr::from_ptr(ff_subhead(h.p(), i)).to_string_lossy());
                            s.subs.push(Track { id: i, name: title, lang, codec, def: t.def != 0, style, events: vec![] });
                        }
                    }
                }
                for i in 0..info.chapters {
                    let mut b = [0 as c_char; 128];
                    let t = unsafe { ff_chapter(h.p(), i, b.as_mut_ptr(), 128) };
                    s.chapters.push((t, text(&b)));
                }
                for k in 0..9 {
                    s.facts.push(fact(h, k));
                }
            }
            s.info = Some(if h.0.is_null() { Err(unsafe { CStr::from_ptr(err.as_ptr()) }.to_string_lossy().into()) } else { Ok(info) });
            (s.aeof, s.veof) = (info.audio == 0, info.video == 0);
        }
        (self.wake)();
        if h.0.is_null() {
            return self.gone();
        }
        let v = self.clone();
        let v = (info.video > 0).then(|| thread::spawn(move || v.video(h)));
        let a = self.clone();
        let a = (info.audio > 0).then(|| thread::spawn(move || a.audio(h)));
        self.demux(h, info.video > 0, info.audio > 0);
        unsafe { ff_abort(h.p(), 1) };
        v.map(|a| a.join());
        a.map(|a| a.join());
        unsafe { ff_close(h.p()) };
        self.gone();
    }
    fn gone(&self) {
        self.lock().closed = true;
        self.cv.notify_all();
    }

    fn demux(&self, h: H, video: bool, audio: bool) {
        loop {
            let mut s = self.lock();
            let serial = loop {
                if s.quit {
                    return;
                }
                if let Some(t) = s.seek.take() {
                    let n = s.serial;
                    drop(s);
                    unsafe { ff_seek(h.p(), t) };
                    s = self.lock();
                    if s.serial != n {
                        continue;
                    }
                }
                let full = s.bytes > 64 << 20 || ((!video || s.pk[0].len() >= 48) && (!audio || s.pk[1].len() >= 48));
                if !s.eof && !full {
                    break s.serial;
                }
                s = self.cv.wait(s).unwrap();
            };
            drop(s);
            let (mut p, mut pts) = (std::ptr::null_mut(), 0.0);
            let k = unsafe { ff_read(h.p(), &mut p, &mut pts) };
            let pk = Pkt(p, pts);
            let subs = if k == 2 { self.sub(h, &pk) } else { vec![] };
            let mut s = self.lock();
            if s.serial != serial {
                continue;
            }
            if k == 2 {
                for (id, e) in subs {
                    if let Some(t) = s.subs.iter_mut().find(|t| t.id == id) {
                        t.push(e);
                    }
                }
                continue;
            }
            if k < 0 {
                s.eof = true;
            } else {
                s.bytes += unsafe { ff_size(pk.0) } as usize;
                s.pk[k as usize].push_back(pk);
            }
            self.cv.notify_all();
        }
    }

    fn sub(&self, h: H, p: &Pkt) -> Vec<(i32, subs::Event)> {
        decode_sub(h, p, &self.lock().subs)
    }

    /// Siguiente paquete para un decodificador: (paquete o fin, si hubo salto).
    fn next(&self, k: usize, serial: &mut u32, drained: &mut bool, room: impl Fn(&St) -> bool) -> Option<(Option<Pkt>, bool)> {
        let mut s = self.lock();
        let mut jump = false;
        loop {
            if s.quit {
                return None;
            }
            if s.serial != *serial {
                (*serial, *drained, jump) = (s.serial, false, true);
            }
            if s.seek.is_none() && !*drained && room(&s) {
                if let Some(p) = s.pk[k].pop_front() {
                    s.bytes = s.bytes.saturating_sub(unsafe { ff_size(p.0) } as usize);
                    self.cv.notify_all();
                    return Some((Some(p), jump));
                }
                if s.eof {
                    *drained = true;
                    return Some((None, jump));
                }
            }
            s = self.cv.wait(s).unwrap();
        }
    }

    fn video(&self, h: H) {
        let pool: Pool = Default::default();
        let (mut serial, mut drained, mut last) = (0, false, None);
        let mut known = false;
        while let Some((p, jump)) = self.next(0, &mut serial, &mut drained, |s| s.frames.len() < if s.quick { 1 } else { QUEUE }) {
            let target = self.lock().target;
            unsafe {
                if jump {
                    ff_vflush(h.p());
                    last = None;
                }
                let end = p.is_none();
                // camino al punto pedido, lo que nadie usa de referencia ni se decodifica
                ff_vskip(h.p(), p.as_ref().map_or(false, |p| p.1 < target - 0.15) as i32);
                ff_vsend(h.p(), p.map_or(std::ptr::null_mut(), |p| p.take()));
                loop {
                    let mut raw: Raw = std::mem::zeroed();
                    let r = ff_vrecv(h.p(), &mut raw);
                    if r == 1 {
                        let hw = !raw.tex.is_null();
                        let early = raw.pts + raw.dur.max(0.001) <= target;
                        let inter = raw.inter;
                        let mut f = self.gpu.frame(raw, &pool);
                        // entrelazado: cada mitad es un instante distinto, y se muestra en el suyo
                        let mut half = None;
                        if inter > 0 && f.dur > 0.0 {
                            f.dur /= 2.0;
                            let mut g = f.clone();
                            (f.field, g.field) = if inter == 1 { (1, 2) } else { (2, 1) };
                            g.pts += f.dur;
                            half = Some(g);
                        }
                        // hay datos que sólo se saben al decodificar
                        let now = (!std::mem::replace(&mut known, true)).then(|| (0..3).map(|k| fact(h, k)).collect::<Vec<_>>());
                        let mut s = self.lock();
                        for (k, t) in now.into_iter().flatten().enumerate() {
                            s.facts[k] = t;
                        }
                        if s.serial != serial {
                            break;
                        }
                        s.hw = hw;
                        if early {
                            drop(s);
                            last = Some(f);
                            continue;
                        }
                        s.frames.push_back(f);
                        s.frames.extend(half);
                        drop(s);
                        last = None;
                        (self.wake)();
                        continue;
                    }
                    if r == -2 {
                        // la gráfica no puede con este formato: a la CPU, con todos sus núcleos
                        ff_vopen(h.p(), 1);
                        let mut s = self.lock();
                        if s.serial == serial {
                            let t = s.target;
                            let _old = self.reset(&mut s, t);
                            drop(s);
                        }
                    }
                    if r == -1 && end {
                        let mut s = self.lock();
                        if s.serial == serial {
                            s.frames.extend(last.take());
                            s.veof = true;
                        }
                        drop(s);
                        (self.wake)();
                    }
                    break;
                }
            }
        }
    }

    fn audio(&self, h: H) {
        let (mut serial, mut drained) = (0, false);
        let (ch, rate) = (self.ch, self.rate as f64);
        let mut buf = vec![0f32; self.rate * ch];
        let room = self.rate * ch / 2;
        // tras un salto aún no hay sonido con el que empalmar
        let mut fresh = true;
        while let Some((p, jump)) = self.next(1, &mut serial, &mut drained, |s| s.ring.len() < room) {
            unsafe {
                if jump {
                    ff_aflush(h.p());
                    fresh = true;
                }
                let end = p.is_none();
                ff_asend(h.p(), p.map_or(std::ptr::null_mut(), |p| p.take()));
                loop {
                    let mut pts = 0.0;
                    let n = ff_arecv(h.p(), buf.as_mut_ptr(), self.rate as i32, &mut pts);
                    if n <= 0 {
                        if n < 0 && end {
                            let mut s = self.lock();
                            s.aeof |= s.serial == serial;
                            drop(s);
                            (self.wake)();
                        }
                        break;
                    }
                    let mut s = self.lock();
                    if s.serial != serial {
                        break;
                    }
                    let from = s.target.max(0.0);
                    if fresh {
                        s.ring_pts = from;
                    }
                    let at = s.ring_pts + (s.ring.len() / ch) as f64 / rate;
                    if pts.is_nan() {
                        pts = at;
                    }
                    let skip = (((from - pts) * rate).max(0.0) as usize).min(n as usize);
                    pts += skip as f64 / rate;
                    if skip == n as usize {
                        continue;
                    }
                    if s.ring.is_empty() && !(0.0..120.0).contains(&(pts - at)) {
                        s.ring_pts = pts;
                    } else if pts - at > 0.03 && pts - at < 120.0 {
                        // si al sonido le falta un trozo se oye silencio, y el video no se adelanta
                        let hole = ((pts - at) * rate) as usize * ch;
                        s.ring.extend(std::iter::repeat_n(0.0, hole));
                    }
                    s.ring.extend(&buf[skip * ch..n as usize * ch]);
                    fresh = false;
                }
            }
        }
    }
}

fn decode_sub(h: H, p: &Pkt, tracks: &[Track]) -> Vec<(i32, subs::Event)> {
    let mut o = vec![];
    unsafe {
        let mut r: [RawSub; 16] = std::mem::zeroed();
        let n = ff_sub(h.p(), p.0, p.1, r.as_mut_ptr(), 16) as usize;
        for q in &r[..n] {
            let (mut kind, mut place) = (subs::Kind::Clear, subs::Place::default());
            if !q.text.is_null() {
                let (t, a) = subs::from_ass(&CStr::from_ptr(q.text).to_string_lossy(), tracks.iter().find(|t| t.id == q.id).map(|t| &t.style));
                ff_mfree(q.text as _);
                if t.is_empty() {
                    continue;
                }
                (kind, place) = (subs::Kind::Text(t), a);
            } else if !q.rgba.is_null() {
                let b = subs::pack(std::slice::from_raw_parts(q.rgba, (q.r[2] * q.r[3] * 4) as usize));
                ff_mfree(q.rgba as _);
                kind = subs::Kind::Image(Arc::new(b), q.r);
            }
            o.push((q.id, subs::Event { start: q.start, end: q.end, place, kind }));
        }
    }
    o
}

/// Todos los subtítulos de un archivo suelto, en cualquier formato que entienda FFmpeg.
pub fn sub_file(path: &str) -> Vec<Track> {
    let mut info: Info = unsafe { std::mem::zeroed() };
    let mut err = [0 as c_char; 256];
    let Ok(p) = CString::new(path) else { return vec![] };
    let h = H(unsafe { ff_open(p.as_ptr(), std::ptr::null_mut(), 0, 0, 2, -3, 1, &mut info, err.as_mut_ptr()) });
    if h.0.is_null() {
        return vec![];
    }
    let mut v: Vec<Track> = vec![];
    unsafe {
        for i in 0..info.streams {
            let mut t: RawTrack = std::mem::zeroed();
            ff_track(h.p(), i, &mut t);
            if t.kind == 2 {
                let codec = text(&t.codec);
                let style = Style::of(&codec, &CStr::from_ptr(ff_subhead(h.p(), i)).to_string_lossy());
                v.push(Track { id: i, name: text(&t.title), lang: text(&t.lang), codec, style, ..Default::default() });
            }
        }
        for _ in 0..200_000 {
            let (mut p, mut pts) = (std::ptr::null_mut(), 0.0);
            let k = ff_read(h.p(), &mut p, &mut pts);
            if k < 0 {
                break;
            }
            let p = Pkt(p, pts);
            if k == 2 {
                for (id, e) in decode_sub(h, &p, &v) {
                    if let Some(t) = v.iter_mut().find(|t| t.id == id) {
                        t.push(e);
                    }
                }
            }
        }
        ff_close(h.p());
    }
    v.retain(|t| !t.events.is_empty());
    v
}
