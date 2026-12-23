//! Motor de video de Liv: FFmpeg lee y decodifica en la gráfica, Direct3D pinta y el sonido marca el paso.
mod audio;
mod gpu;
mod grab;
mod puente;
mod sesion;
mod subs;
mod texto;

pub use audio::Fx;
pub use grab::Grabber;
pub use texto::Taste;

use audio::Audio;
use eframe::egui;
use gpu::{Canvas, Frame, Gpu, Look};
use puente::Bridge;
use sesion::{Owned, Session};
use std::{
    collections::HashMap,
    ffi::{c_void, CStr},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex, MutexGuard, OnceLock,
    },
    time::Duration,
};
use subs::Track;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Dwm::*,
        System::{LibraryLoader::*, Performance::*, Threading::*},
    },
};

pub type GetProc = Arc<dyn Fn(&CStr) -> *const c_void + Send + Sync>;

/// Carga FFmpeg la primera vez que hace falta: la galería abre sin esperarlo.
pub fn ready() -> std::result::Result<(), String> {
    static R: OnceLock<std::result::Result<(), String>> = OnceLock::new();
    R.get_or_init(|| {
        let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())).unwrap_or_default();
        for n in ["avutil-60", "swresample-6", "swscale-9", "avcodec-62", "avformat-62"] {
            let f = dir.join(format!("{n}.dll"));
            unsafe { LoadLibraryExW(&HSTRING::from(f.as_os_str()), None, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(|e| format!("Falta {n}.dll junto a liv.exe, o no se puede abrir ({})", e.message()))?;
        }
        Ok(())
    })
    .clone()
}

fn qpf() -> f64 {
    static F: OnceLock<f64> = OnceLock::new();
    *F.get_or_init(|| {
        let mut f = 0;
        unsafe { QueryPerformanceFrequency(&mut f).unwrap() };
        f as f64
    })
}
fn qpc() -> f64 {
    let mut t = 0;
    unsafe { QueryPerformanceCounter(&mut t).unwrap() };
    t as f64 / qpf()
}

/// Reloj del video: avanza con el del equipo y el sonido lo corrige poco a poco.
struct Clock {
    q: f64,
    m: f64,
    held: bool,
    speed: f64,
}
impl Clock {
    fn at(&self, q: f64) -> f64 {
        if self.held { self.m } else { self.m + (q - self.q) * self.speed }
    }
    fn when(&self, m: f64) -> f64 {
        self.q + (m - self.m) / self.speed
    }
    fn set(&mut self, q: f64, m: f64, held: bool) {
        (self.q, self.m, self.held) = (q, m, held);
    }
}

/// Refrescos del monitor, para asignar cada cuadro al suyo.
struct Vsync {
    period: f64,
    at: f64,
}
impl Vsync {
    fn update(&mut self) {
        let mut i = DWM_TIMING_INFO { cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
        if unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut i) }.is_ok() {
            let (p, a) = (i.qpcRefreshPeriod as f64 / qpf(), i.qpcVBlank as f64 / qpf());
            if (0.002..0.05).contains(&p) {
                (self.period, self.at) = (p, a);
            }
        }
    }
    fn next(&self, t: f64) -> f64 {
        self.at + ((t - self.at) / self.period).ceil() * self.period
    }
}

/// Avisa a la ventana cuando toca repintar, ni antes ni después.
struct Signal {
    ctx: egui::Context,
    due: Mutex<f64>,
    ev: isize,
    /// la ventana espera un cuadro que aún no está: que la despierten en cuanto llegue
    hungry: AtomicBool,
}
impl Signal {
    fn new(ctx: egui::Context) -> Arc<Signal> {
        let ev = unsafe { CreateEventW(None, false, false, None) }.unwrap_or_default().0 as isize;
        let s = Arc::new(Signal { ctx, due: Mutex::new(f64::MAX), ev, hungry: AtomicBool::new(false) });
        let t = s.clone();
        std::thread::spawn(move || unsafe {
            let ev = HANDLE(t.ev as _);
            let timer = CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0).unwrap_or_default();
            loop {
                let due = *t.due.lock().unwrap();
                if due == f64::MAX || timer.is_invalid() {
                    WaitForSingleObject(ev, if due == f64::MAX { INFINITE } else { 5 });
                } else {
                    let left = -((due - qpc()).clamp(0.0, 10.0) * 1e7) as i64;
                    if left < 0 && SetWaitableTimer(timer, &left, 0, None, None, false).is_ok() && WaitForMultipleObjects(&[ev, timer], false, INFINITE) == WAIT_OBJECT_0 {
                        continue;
                    }
                }
                let mut d = t.due.lock().unwrap();
                if *d <= qpc() + 2e-4 {
                    *d = f64::MAX;
                    drop(d);
                    // con cero, egui pinta dos veces por aviso
                    t.ctx.request_repaint_after(Duration::from_nanos(1));
                }
            }
        });
        s
    }
    fn at(&self, t: f64) {
        *self.due.lock().unwrap() = t;
        unsafe {
            let _ = SetEvent(HANDLE(self.ev as _));
        }
    }
    fn wake(&self) {
        if self.hungry.load(Relaxed) {
            self.ctx.request_repaint();
        }
    }
}

/// Todo lo que se ajusta desde los paneles.
#[derive(Clone, PartialEq, Debug)]
pub struct Tune {
    /// 0 eficiente a 3 máxima
    pub quality: u8,
    pub deband: bool,
    pub tone: u8,
    pub sharp: f32,
    pub soft: bool,
    /// brillo, contraste, saturación, gamma y tono, de -100 a 100
    pub adj: [f32; 5],
    /// ampliación en potencias de 2 y desplazamiento en partes del video
    pub zoom: f32,
    pub pan: [f32; 2],
    pub rot: i32,
    /// proporción forzada
    pub aspect: Option<f32>,
    pub fill: bool,
    pub deint: bool,
    pub sub_delay: f64,
    pub delay: f64,
    pub taste: Taste,
    pub fx: Fx,
}

struct Core {
    gpu: Arc<Gpu>,
    canvas: Canvas,
    text: Option<texto::Text>,
    bridge: Bridge,
    audio: Arc<Audio>,
    sig: Arc<Signal>,
    path: String,
    /// número de carga: descarta lo que llegue tarde del archivo anterior
    gen: u64,
    cur: Option<Owned>,
    told: bool,
    shown: Option<Frame>,
    first: bool,
    /// adónde se está yendo, hasta que aparezca el cuadro
    aim: f64,
    asked: f64,
    /// salto pedido mientras el anterior no termina: (instante, vistazo)
    next: Option<(f64, bool)>,
    /// arrastrando la barra: se ven cuadros sueltos y no corre el tiempo
    scrub: bool,
    playing: bool,
    ended: bool,
    repeat: bool,
    ab: (Option<f64>, Option<f64>),
    tail: Option<f64>,
    ck: Clock,
    vs: Vsync,
    held_at: f64,
    last_v: f64,
    epoch: u32,
    late: u32,
    vol: f32,
    mute: bool,
    want: i32,
    tune: Tune,
    /// None: la que convenga; negativo: ninguna
    sub: Option<i32>,
    ext: Vec<Track>,
    devices: Vec<(String, String)>,
    /// hay que volver a pintar la textura, y volver a contar las pistas
    dirty: bool,
    listed: (usize, usize, u64, usize),
    stale: bool,
}

impl Core {
    fn session(&self) -> Option<Arc<Session>> {
        self.cur.as_ref().map(|c| c.0.clone())
    }
    fn info(&self) -> Option<sesion::Info> {
        self.cur.as_ref()?.0.lock().info().copied()
    }
    fn pos(&self) -> f64 {
        if self.first {
            return self.aim;
        }
        self.tail.or(self.shown.as_ref().map(|f| f.pts)).unwrap_or(self.aim).max(0.0)
    }
    fn moving(&self) -> bool {
        self.playing && !self.scrub
    }
    fn sound(&mut self, on: bool) {
        self.epoch += 1;
        let from = self.pos();
        let mut c = self.audio.ctl.lock().unwrap();
        (c.cur, c.on, c.epoch) = (self.session(), on, self.epoch);
        (c.from, c.speed, c.fx) = (from, self.ck.speed, self.tune.fx);
        drop(c);
        self.audio.go.notify_all();
    }
    fn volume(&self) {
        // el oído es logarítmico: la escala es cúbica, y por encima de 100 % amplifica
        let v = if self.mute { 0.0 } else { (self.vol / 100.0).powi(3) };
        self.audio.vol.store(v.to_bits(), Relaxed);
    }
    fn open(&mut self, from: f64) {
        let (rate, ch) = self.audio.format();
        let sig = self.sig.clone();
        self.cur = Some(Session::open(self.path.clone(), self.gpu.clone(), rate, ch, self.want, self.tune.soft, from, move || sig.wake()));
        (self.first, self.aim, self.asked, self.next, self.tail) = (true, from, qpc(), None, None);
        self.ck.set(qpc(), from, true);
        self.sig.hungry.store(true, Relaxed);
        self.stale = true;
        self.sound(false);
    }
    /// Vuelve a abrir el mismo archivo donde iba (otra pista de sonido, otro decodificador).
    fn reopen(&mut self) {
        if self.cur.is_some() {
            let t = self.pos();
            self.open(t);
        }
    }
    fn pause(&mut self, on: bool) {
        if on != self.playing {
            return;
        }
        let now = qpc();
        self.ck.set(now, self.pos(), true);
        self.held_at = now;
        self.playing = !on;
        if !self.first && !self.scrub {
            self.sound(!on);
        }
    }
    fn seek(&mut self, t: f64, quick: bool) {
        let Some(s) = self.session() else { return };
        let d = self.info().map_or(0.0, |i| i.dur);
        let t = if d > 0.0 { t.clamp(0.0, (d - 0.05).max(0.0)) } else { t.max(0.0) };
        self.scrub = quick;
        (self.aim, self.ended, self.tail) = (t, false, None);
        // si llegan más deprisa de lo que se decodifican, se atiende el último y no se deja la imagen quieta
        if self.first && qpc() - self.asked < 0.4 {
            self.next = Some((t, quick));
            return;
        }
        (self.first, self.asked, self.next) = (true, qpc(), None);
        if quick { s.peek(t) } else { s.seek(t) }
        self.ck.set(qpc(), t, true);
        self.sig.hungry.store(true, Relaxed);
        self.sound(false);
    }
    fn step(&mut self, d: i32) {
        self.pause(true);
        if d < 0 {
            let f = self.shown.as_ref().map_or(0.04, |f| f.dur.max(0.005));
            let t = (self.pos() - f * 0.5).max(0.0);
            self.seek(t, false);
        } else if let (Some(s), false) = (self.session(), self.first) {
            let f = s.lock().frames.pop_front();
            if f.is_some() {
                (self.shown, self.tail, self.dirty) = (f, None, true);
                self.ck.m = self.pos();
                s.poke();
            }
        }
    }

    /// Mira el reloj y elige cuadro. Devuelve cuándo hay que volver.
    fn tick(&mut self) -> f64 {
        let Some(cur) = self.session() else { return f64::MAX };
        let now = qpc();
        let mut due = f64::MAX;
        self.end_check(now, &cur, &mut due);
        // --- reloj
        if self.moving() && !self.first {
            let s = *self.audio.now.lock().unwrap();
            if let Some((_, q, m)) = s.filter(|s| s.0 == self.epoch) {
                let m = m + self.tune.delay;
                let err = m - self.ck.at(q);
                if self.ck.held || err.abs() > 0.08 * self.ck.speed.max(1.0) {
                    self.ck.set(q, m, false);
                } else {
                    self.ck.m += err * 0.03;
                }
            }
            // sin sonido que mande, no se espera más
            if self.ck.held && now - self.held_at > 0.25 {
                self.ck.set(now, self.ck.m, false);
            }
        }
        // --- elegir cuadro
        self.vs.update();
        let t = self.vs.period;
        let v = self.vs.next(now + 0.0025);
        let limit = if self.ck.held { self.ck.m } else { self.ck.at(v) + t * 0.5 * self.ck.speed };
        let (mut new, mut dry, mut heard, mut video) = (None, false, false, true);
        {
            let mut s = cur.lock();
            video = s.info().map_or(video, |i| i.video > 0);
            if self.first {
                new = s.frames.pop_front();
                heard = !video && (!s.ring.is_empty() || s.aeof);
                dry = new.is_none() && !heard;
            } else if self.moving() && !self.ck.held {
                while s.frames.front().is_some_and(|f| f.pts <= limit) {
                    self.late += new.is_some() as u32;
                    new = s.frames.pop_front();
                }
                match s.frames.front() {
                    Some(f) => due = due.min(self.vs.next(self.ck.when(f.pts) - t * 0.5) - t + 0.0006),
                    None => dry = !s.veof,
                }
            }
        }
        if new.is_some() {
            cur.poke();
        }
        self.sig.hungry.store(dry, Relaxed);
        if dry {
            due = due.min(now + 0.05);
        }
        if self.moving() && !self.first && self.ck.held {
            due = due.min(now + 0.004);
        }
        // la imagen terminó (o nunca hubo) y el sonido sigue
        let only = self.moving() && !self.first && !self.ck.held && new.is_none() && {
            let s = cur.lock();
            s.veof && s.frames.is_empty()
        };
        if only {
            self.tail = Some(self.ck.at(now)).filter(|t| *t > self.shown.as_ref().map_or(-1.0, |f| f.pts + f.dur)).or(self.tail);
            due = due.min(now + 0.1);
        } else if new.is_some() {
            self.tail = None;
        }
        if new.is_some() || heard {
            if new.is_some() {
                (self.shown, self.dirty) = (new, true);
            }
            if self.first {
                self.landed(v);
                due = due.min(now + 0.001);
            }
            self.last_v = v;
        }
        // tras el último cuadro ya no hay otro que despierte a la ventana: hay que volver solos a ver si terminó
        if due == f64::MAX && self.moving() && !self.first {
            due = now + 0.02;
        }
        due
    }
    /// Apareció el cuadro que se esperaba tras abrir o saltar.
    fn landed(&mut self, v: f64) {
        self.first = false;
        if let Some((t, quick)) = self.next.take() {
            return self.seek(t, quick);
        }
        if self.shown.is_none() {
            self.tail = Some(self.aim);
        }
        self.held_at = qpc();
        let on = self.moving();
        let audio = self.info().is_some_and(|i| i.audio > 0);
        self.ck.set(v, self.pos(), audio || !on);
        self.sound(on);
    }
    fn end_check(&mut self, now: f64, cur: &Session, due: &mut f64) {
        if self.first || !self.moving() {
            return;
        }
        if let (Some(a), Some(b)) = self.ab {
            if self.pos() >= b {
                return self.seek(a, false);
            }
        }
        {
            let s = cur.lock();
            // el sonido que aún está en la tarjeta (~20 ms) se solapa con la espera del primer cuadro
            if !(s.veof && s.frames.is_empty() && s.aeof && s.ring.is_empty() && !self.ck.held) {
                return;
            }
        }
        let end = self.shown.as_ref().map_or(self.pos(), |f| (f.pts + f.dur).max(self.tail.unwrap_or(0.0)));
        let left = self.ck.when(end) - self.vs.period * 1.5 - now;
        if left > 0.0 && self.shown.is_some() {
            *due = now + left;
        } else if self.repeat {
            self.seek(0.0, false);
        } else {
            self.ck.set(now, end, true);
            (self.playing, self.ended) = (false, true);
            self.sound(false);
        }
    }

    fn sub_id(&self) -> Option<i32> {
        match self.sub {
            Some(i) => (i >= 0).then_some(i),
            None => subs::best(&self.ext).or_else(|| subs::best(&self.cur.as_ref()?.0.lock().subs)),
        }
    }
    /// Recuadro del video dentro de una textura de ese tamaño.
    fn place(&self, w: f32, h: f32) -> [f32; 4] {
        let Some(f) = &self.shown else { return [0.0, 0.0, w, h] };
        let (sar, rot) = self.info().map_or((1.0, 0), |i| (i.sar as f32, i.rot));
        let (mut a, mut b) = (f.size().0 as f32 * sar, f.size().1 as f32);
        if (rot + self.tune.rot) % 2 == 1 {
            (a, b) = (b, a);
        }
        let k = self.tune.aspect.unwrap_or(a / b);
        let z = if self.tune.fill { (w / k).max(h) } else { (w / k).min(h) } * 2f32.powf(self.tune.zoom);
        let (a, b) = (z * k, z);
        [(w - a) / 2.0 + self.tune.pan[0] * a, (h - b) / 2.0 + self.tune.pan[1] * b, a, b]
    }
    fn look(&self, at: [f32; 4], size: (u32, u32)) -> Look {
        let t = &self.tune;
        let (w, h) = (size.0 as f32, size.1 as f32);
        let rot = self.info().map_or(0, |i| i.rot);
        let [b, c, s, g, hue] = t.adj;
        Look {
            rect: [(at[0] + at[2] / 2.0) / w * 2.0 - 1.0, 1.0 - (at[1] + at[3] / 2.0) / h * 2.0, at[2] / w, at[3] / h],
            rot: (rot + t.rot).rem_euclid(4),
            adj: [b / 100.0, 1.0 + c / 100.0, 1.0 + s / 100.0, (-(8f32.ln()) * g / 100.0).exp()],
            hue: hue / 100.0 * std::f32::consts::PI,
            deint: t.deint,
            quality: t.quality,
            deband: t.deband && t.quality > 0,
            tone: t.tone,
            sharp: t.sharp,
        }
    }
    /// Pinta el cuadro actual, con sus subtítulos, en una textura.
    fn render(&mut self, to: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D, size: (u32, u32), native: bool, subs: bool) -> Result<()> {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let at = if native { [0.0, 0.0, w, h] } else { self.place(w, h) };
        let look = self.look(at, size);
        let id = self.sub_id().filter(|_| subs);
        let when = self.pos() - self.tune.sub_delay;
        let ev: Vec<_> = id.map_or(vec![], |id| {
            let s = self.cur.as_ref().map(|c| c.0.lock());
            let t = self.ext.iter().chain(s.as_ref().map_or(&[][..], |s| &s.subs)).find(|t| t.id == id);
            t.map_or(vec![], |t| t.at(when).cloned().collect())
        });
        let _g = self.canvas.lock();
        self.canvas.draw(to, size, self.shown.as_ref(), &look)?;
        if !ev.is_empty() {
            if self.text.is_none() {
                self.text = texto::Text::new(&self.gpu.dev).ok();
            }
            if let Some(t) = &mut self.text {
                t.draw(to, (w, h), at, &ev, &self.tune.taste)?;
            }
        }
        Ok(())
    }
    fn shot(&mut self, subs: bool) -> Option<(u32, u32, Vec<u8>)> {
        let (sar, rot) = self.info().map(|i| (i.sar, i.rot))?;
        let f = self.shown.as_ref()?;
        let (mut w, mut h) = ((f.size().0 as f64 * sar).round() as u32, f.size().1 as u32);
        if (rot + self.tune.rot) % 2 == 1 {
            (w, h) = (h, w);
        }
        let t = self.canvas.target((w, h)).ok()?;
        self.render(&t, (w, h), true, subs).ok()?;
        let _g = self.canvas.lock();
        self.canvas.read(&t).ok()
    }
}

pub struct Player {
    core: Arc<Mutex<Core>>,
    egui: egui::Context,
    pub props: HashMap<String, String>,
    pub loaded: bool,
    pub error: Option<String>,
}

impl Player {
    /// Crea el motor (se llama fuera del hilo de la interfaz).
    pub fn create(egui: egui::Context, get_proc: GetProc, tune: Tune) -> std::result::Result<Player, String> {
        ready()?;
        let bad = |e: Error| format!("La gráfica no admite Direct3D 11 ({})", e.message());
        let gpu = Gpu::new().map_err(bad)?;
        let audio = Audio::start();
        audio.format();
        let core = Core {
            canvas: Canvas::new(gpu.clone()).map_err(bad)?,
            text: None,
            bridge: Bridge::new(get_proc),
            audio,
            sig: Signal::new(egui.clone()),
            gpu,
            path: String::new(),
            gen: 0,
            cur: None,
            told: false,
            shown: None,
            first: true,
            aim: 0.0,
            asked: 0.0,
            next: None,
            scrub: false,
            playing: true,
            ended: false,
            repeat: false,
            ab: (None, None),
            tail: None,
            ck: Clock { q: 0.0, m: 0.0, held: true, speed: 1.0 },
            vs: Vsync { period: 1.0 / 60.0, at: 0.0 },
            held_at: 0.0,
            last_v: 0.0,
            epoch: 0,
            late: 0,
            vol: 100.0,
            mute: false,
            want: -1,
            tune,
            sub: None,
            ext: vec![],
            devices: Audio::devices(),
            dirty: false,
            listed: (0, 0, 0, 0),
            stale: true,
        };
        Ok(Player { core: Arc::new(Mutex::new(core)), egui, props: HashMap::new(), loaded: false, error: None })
    }
    fn core(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap()
    }
    /// Cambia algo y pide que se note.
    fn with<T>(&self, f: impl FnOnce(&mut Core) -> T) -> T {
        let mut c = self.core();
        let r = f(&mut c);
        c.dirty = true;
        drop(c);
        self.egui.request_repaint();
        r
    }

    // ---- órdenes

    pub fn load(&mut self, path: &str, start: f64) {
        (self.loaded, self.error) = (false, None);
        self.props.clear();
        let (gen, core, p) = (self.core().gen + 1, self.core.clone(), path.to_string());
        self.with(|c| {
            c.cur = None;
            (c.path, c.gen, c.told) = (p.clone(), gen, false);
            (c.shown, c.want, c.sub, c.late, c.ended, c.scrub) = (None, -1, None, 0, false, false);
            c.ab = (None, None);
            c.ext.clear();
            if let Some(t) = &mut c.text {
                t.forget();
            }
            c.open(if start > 1.0 { start } else { 0.0 });
        });
        // lo que haya junto al video se busca aparte: el disco puede tardar
        let ctx = self.egui.clone();
        std::thread::spawn(move || {
            let (t, d) = (subs::beside(&p), Audio::devices());
            let mut c = core.lock().unwrap();
            if c.gen == gen {
                (c.devices, c.stale, c.dirty) = (d, true, true);
                c.ext.extend(t);
                drop(c);
                ctx.request_repaint();
            }
        });
    }
    /// Deja de reproducir y suelta el archivo; con `wait`, no vuelve hasta que esté libre.
    pub fn stop(&mut self, wait: bool) {
        self.loaded = false;
        self.props.clear();
        let old = self.with(|c| {
            let old = c.cur.take();
            (c.gen, c.shown, c.first) = (c.gen + 1, None, true);
            c.sig.hungry.store(false, Relaxed);
            c.sig.at(f64::MAX);
            c.sound(false);
            old
        });
        if let (Some(o), true) = (old, wait) {
            o.close();
        }
    }
    pub fn tune(&self, f: impl FnOnce(&mut Tune)) {
        self.with(|c| {
            let old = c.tune.clone();
            f(&mut c.tune);
            c.tune.rot = c.tune.rot.rem_euclid(4);
            if c.tune.soft != old.soft {
                c.reopen();
            }
            if c.tune.fx != old.fx {
                c.audio.ctl.lock().unwrap().fx = c.tune.fx;
            }
        });
    }
    pub fn pause(&self, on: bool) {
        self.with(|c| c.pause(on));
    }
    /// Al punto exacto.
    pub fn seek(&self, t: f64) {
        self.with(|c| c.seek(t, false));
    }
    /// Un vistazo al cuadro clave más cercano, mientras se arrastra la barra.
    pub fn peek(&self, t: f64) {
        self.with(|c| c.seek(t, true));
    }
    /// Adelanta o atrasa tantos segundos.
    pub fn by(&self, d: f64) {
        self.with(|c| {
            let t = c.pos() + d;
            c.seek(t, false);
        });
    }
    /// A una fracción de la duración.
    pub fn part(&self, k: f64) {
        self.with(|c| {
            let d = c.info().map_or(0.0, |i| i.dur);
            c.seek(d * k, false);
        });
    }
    pub fn step(&self, d: i32) {
        self.with(|c| c.step(d));
    }
    pub fn speed(&self, s: f64) {
        self.with(|c| {
            let now = qpc();
            let (m, held) = (c.ck.at(now), c.ck.held);
            c.ck.set(now, m, held);
            c.ck.speed = s.clamp(0.2, 4.0);
            c.audio.ctl.lock().unwrap().speed = c.ck.speed;
        });
    }
    pub fn volume(&self, v: f32) {
        self.with(|c| {
            c.vol = v.clamp(0.0, 200.0);
            c.volume();
        });
    }
    pub fn mute(&self, on: bool) {
        self.with(|c| {
            c.mute = on;
            c.volume();
        });
    }
    pub fn repeat(&self, on: bool) {
        self.with(|c| c.repeat = on);
    }
    /// Marca A, luego B, y a la tercera quita la repetición.
    pub fn ab(&self) {
        self.with(|c| {
            let t = c.pos();
            c.ab = match c.ab {
                (None, _) => (Some(t), None),
                (Some(a), None) if t > a + 0.05 => (Some(a), Some(t)),
                (Some(a), None) if t < a - 0.05 => (Some(t), Some(a)),
                _ => (None, None),
            };
        });
    }
    pub fn chapter(&self, i: usize) {
        self.with(|c| {
            let t = c.session().and_then(|s| s.lock().chapters.get(i).map(|x| x.0));
            t.map(|t| c.seek(t, false));
        });
    }
    /// Pista de sonido, por su número.
    pub fn sound(&self, id: i32) {
        self.with(|c| {
            if c.session().is_some_and(|s| s.lock().sound != id) {
                c.want = id;
                c.reopen();
            }
        });
    }
    /// Pista de subtítulos; `None` los quita.
    pub fn sub(&self, id: Option<i32>) {
        self.with(|c| (c.sub, c.stale) = (Some(id.unwrap_or(-1)), true));
    }
    /// Carga subtítulos sueltos y los pone. Falso si no se entienden.
    pub fn add_subs(&self, path: &str) -> bool {
        let id = 2000 + self.core().ext.len() as i32;
        let t = subs::load(std::path::Path::new(path), id, "");
        let ok = !t.is_empty();
        self.with(|c| {
            if ok {
                c.ext.extend(t);
                (c.sub, c.stale) = (Some(id), true);
            }
        });
        ok
    }
    /// Salida de sonido, o vacío para la de Windows.
    pub fn device(&self, id: &str) {
        self.with(|c| {
            *c.audio.device.lock().unwrap() = id.into();
            c.audio.moved.store(true, Relaxed);
            c.stale = true;
        });
    }
    /// El cuadro actual a su tamaño, para guardarlo: ancho, alto y RGBA.
    pub fn shot(&self, subs: bool) -> Option<(u32, u32, Vec<u8>)> {
        self.core().shot(subs)
    }

    // ---- estado

    /// Avanza el reloj y pone al día las propiedades. Devuelve true si acaba de abrir un archivo.
    pub fn pump(&mut self) -> bool {
        let core = self.core.clone();
        let mut c = core.lock().unwrap();
        let Some(cur) = c.session() else { return false };
        let due = c.tick();
        c.sig.at(due);
        let mut fresh = false;
        if !c.told {
            match &cur.lock().info {
                Some(Ok(_)) => (c.told, fresh) = (true, true),
                Some(Err(e)) => (c.told, self.error) = (true, Some(human(e))),
                None => {}
            }
        }
        if c.told && self.error.is_none() {
            self.loaded = true;
            self.tell(&mut c, &cur);
        }
        fresh
    }
    fn tell(&mut self, c: &mut Core, cur: &Session) {
        let p = &mut self.props;
        let mut put = |k: &str, v: Option<String>| match v {
            Some(v) => drop(p.insert(k.into(), v)),
            None => drop(p.remove(k)),
        };
        let yes = |b: bool| Some(if b { "yes" } else { "no" }.to_string());
        let num = |v: Option<f64>| v.map(|v| format!("{v:.6}"));
        let pos = c.pos();
        let s = cur.lock();
        let Some(i) = s.info().copied() else { return };
        let seen = c.shown.is_some() || (i.video == 0 && !c.first);
        put("time-pos", num(seen.then_some(pos)));
        put("pause", yes(!c.playing));
        put("eof-reached", yes(c.ended));
        put("mute", yes(c.mute));
        put("speed", num(Some(c.ck.speed)));
        put("ab-loop-a", num(c.ab.0));
        put("ab-loop-b", num(c.ab.1));
        put("loop-file", Some(if c.repeat { "inf" } else { "no" }.into()));
        put("frame-drop-count", Some(c.late.to_string()));
        put("demuxer-cache-time", num(s.ahead()));
        put("chapter", s.chapters.iter().rposition(|x| x.0 <= pos + 0.01).map(|k| k.to_string()));
        put("hwdec-current", Some(if s.hw { "d3d11va" } else { "no" }.into()));
        if let Some(f) = &c.shown {
            let (mut w, mut h) = ((f.size().0 as f64 * i.sar).round() as i32, f.size().1);
            if i.rot % 2 == 1 {
                (w, h) = (h, w);
            }
            put("dwidth", Some(w.to_string()));
            put("dheight", Some(h.to_string()));
        }
        let now = (s.subs.len(), c.ext.len(), c.gen, s.facts.iter().take(3).map(|f| f.len()).sum());
        if !c.stale && c.listed == now {
            return;
        }
        (c.listed, c.stale) = (now, false);
        let on = s.sound;
        let names = |v: &Vec<Track>| v.iter().map(|t| serde_json::json!({"type": "sub", "id": t.id, "lang": t.lang, "title": t.name, "codec": t.codec})).collect::<Vec<_>>();
        let mut list: Vec<_> = s.sounds.iter().map(|t| serde_json::json!({"type": "audio", "id": t.id, "lang": t.lang, "title": t.title, "codec": t.codec, "demux-channel-count": t.ch, "default": t.def, "selected": t.id == on})).collect();
        list.extend(names(&c.ext));
        list.extend(names(&s.subs));
        let caps: Vec<_> = s.chapters.iter().map(|x| serde_json::json!({"time": x.0, "title": x.1})).collect();
        let fact = |k: usize| s.facts.get(k).cloned().unwrap_or_default();
        let rate = s.sounds.iter().find(|t| t.id == on).map_or(0, |t| t.rate);
        put("chapter-list", Some(serde_json::Value::from(caps).to_string()));
        put("duration", num(Some(i.dur)));
        put("path", Some(cur.path.clone()));
        put("vid", Some(if i.video > 0 { "1" } else { "no" }.into()));
        put("aid", Some(on.to_string()));
        put("video-codec", Some(fact(3)));
        put("audio-codec", Some(fact(4)));
        put("file-format", Some(i.format()));
        put("container-fps", num(Some(i.fps)));
        put("video-params", Some(serde_json::json!({"w": i.w, "h": i.h, "pixelformat": fact(0), "primaries": fact(1), "gamma": match fact(2).as_str() { "smpte2084" => "pq", "arib-std-b67" => "hlg", x => x }}).to_string()));
        put("audio-params", (i.audio > 0).then(|| serde_json::json!({"samplerate": rate, "hr-channels": fact(5), "format": fact(6)}).to_string()));
        let (vb, ab) = (fact(7).parse::<f64>().unwrap_or(0.0), fact(8).parse::<f64>().unwrap_or(0.0));
        put("video-bitrate", num(Some(if vb > 0.0 { vb } else { i.rate - ab }).filter(|b| *b > 0.0 && i.video > 0)));
        let mut d = vec![serde_json::json!({"name": "", "description": ""})];
        d.extend(c.devices.iter().map(|x| serde_json::json!({"name": x.0, "description": x.1})));
        put("audio-device-list", Some(serde_json::Value::from(d).to_string()));
        put("audio-device", Some(c.audio.device.lock().unwrap().clone()));
        drop(s);
        let sid = c.sub_id().map_or("no".into(), |i| i.to_string());
        self.props.insert("sid".into(), sid.clone());
        for t in &mut list {
            if t["type"] == "sub" {
                t["selected"] = (t["id"].to_string() == sid).into();
            }
        }
        self.props.insert("track-list".into(), serde_json::Value::from(list).to_string());
    }
    pub fn f(&self, k: &str) -> Option<f64> {
        self.props.get(k)?.parse().ok()
    }
    pub fn s(&self, k: &str) -> &str {
        self.props.get(k).map(|s| s.as_str()).unwrap_or("")
    }
    pub fn b(&self, k: &str) -> bool {
        self.s(k) == "yes"
    }
    pub fn json(&self, k: &str) -> serde_json::Value {
        serde_json::from_str(self.s(k)).unwrap_or(serde_json::Value::Null)
    }
    pub fn render_error(&self) -> Option<String> {
        self.core().bridge.failed.clone()
    }

    /// Añade el video a la escena; sólo vuelve a pintarlo cuando algo cambió.
    pub fn paint(&self, painter: &egui::Painter, rect: egui::Rect) {
        let core = self.core.clone();
        let cb = egui_glow::CallbackFn::new(move |info, p| {
            let vp = info.viewport_in_pixels();
            let mut c = core.lock().unwrap();
            let c = &mut *c;
            let size = (vp.width_px.max(1) as u32, vp.height_px.max(1) as u32);
            let mut b = std::mem::take(&mut c.bridge);
            unsafe {
                if b.fit(p.gl(), &c.canvas, size) {
                    c.dirty = true;
                }
                if let Some(t) = b.texture() {
                    let new = std::mem::take(&mut c.dirty);
                    if new {
                        if let Err(e) = c.render(&t, size, false, true) {
                            b.failed = Some(format!("La gráfica dejó de responder ({})", e.message()));
                        }
                    }
                    b.show(p.gl(), &c.canvas, new, p.intermediate_fbo(), (vp.left_px, vp.from_bottom_px));
                }
            }
            c.bridge = b;
        });
        painter.add(egui::PaintCallback { rect, callback: Arc::new(cb) });
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stop(false);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Los errores de FFmpeg, para personas.
fn human(e: &str) -> String {
    let has = |s: &str| e.contains(s);
    if has("No such file") {
        "El archivo ya no está ahí".into()
    } else if has("Permission denied") {
        "Otro programa lo tiene ocupado, o falta permiso para leerlo".into()
    } else if has("Invalid data") || has("moov") || has("End of file") {
        "El archivo está dañado, incompleto o no es un video".into()
    } else if has("Stream not found") {
        "Este archivo no tiene imagen ni sonido".into()
    } else {
        format!("No se pudo abrir ({e})")
    }
}
