//! Enlace con libmpv cargado en caliente: la galería abre sin esperar al motor de video.
#![allow(non_camel_case_types)]
use eframe::egui;
use eframe::glow::{self, HasContext};
use egui::ColorImage;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

type H = *mut c_void;

#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    userdata: u64,
    data: *mut c_void,
}
#[repr(C)]
struct EvProp {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}
#[repr(C)]
struct EvEnd {
    reason: c_int,
    error: c_int,
}
#[repr(C)]
struct Param {
    ty: c_int,
    data: *mut c_void,
}
#[repr(C)]
struct GlInit {
    get: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    ctx: *mut c_void,
}
#[repr(C)]
struct GlFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    fmt: c_int,
}

macro_rules! api {
    ($($n:ident: fn($($a:ty),*) $(-> $r:ty)?;)*) => {
        struct Api { $($n: unsafe extern "C" fn($($a),*) $(-> $r)?,)* }
        impl Api {
            unsafe fn load(l: &'static libloading::Library) -> Result<Api, libloading::Error> {
                Ok(Api { $($n: *l.get(concat!("mpv_", stringify!($n)).as_bytes())?,)* })
            }
        }
    };
}
api! {
    create: fn() -> H;
    initialize: fn(H) -> c_int;
    terminate_destroy: fn(H);
    set_option_string: fn(H, *const c_char, *const c_char) -> c_int;
    set_property_string: fn(H, *const c_char, *const c_char) -> c_int;
    set_property_async: fn(H, u64, *const c_char, c_int, *mut c_void) -> c_int;
    get_property_string: fn(H, *const c_char) -> *mut c_char;
    get_property_async: fn(H, u64, *const c_char, c_int) -> c_int;
    get_property: fn(H, *const c_char, c_int, *mut c_void) -> c_int;
    observe_property: fn(H, u64, *const c_char, c_int) -> c_int;
    command: fn(H, *const *const c_char) -> c_int;
    command_async: fn(H, u64, *const *const c_char) -> c_int;
    wait_event: fn(H, f64) -> *mut Event;
    set_wakeup_callback: fn(H, unsafe extern "C" fn(*mut c_void), *mut c_void);
    free: fn(*mut c_void);
    error_string: fn(c_int) -> *const c_char;
    render_context_create: fn(*mut H, H, *mut Param) -> c_int;
    render_context_set_update_callback: fn(H, unsafe extern "C" fn(*mut c_void), *mut c_void);
    render_context_update: fn(H) -> u64;
    render_context_render: fn(H, *mut Param) -> c_int;
    render_context_free: fn(H);
}

static API: OnceLock<Result<Api, String>> = OnceLock::new();

fn api() -> Result<&'static Api, String> {
    API.get_or_init(|| {
        let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_owned())).unwrap_or_default();
        let dll = dir.join("libmpv-2.dll");
        if !dll.exists() {
            return Err("Falta libmpv-2.dll: descárgala y ponla en la misma carpeta que liv.exe".into());
        }
        unsafe {
            let l = libloading::Library::new(&dll).map_err(|e| format!("No se pudo cargar {}: {e}", dll.display()))?;
            Api::load(Box::leak(Box::new(l))).map_err(|e| format!("libmpv incompatible: {e}"))
        }
    })
    .as_ref()
    .map_err(|e| e.clone())
}

fn c(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}

pub struct Mpv {
    h: H,
    a: &'static Api,
}
unsafe impl Send for Mpv {}
unsafe impl Sync for Mpv {}

impl Mpv {
    pub fn new(opts: &[(&str, &str)]) -> Result<Mpv, String> {
        let a = api()?;
        unsafe {
            let h = (a.create)();
            if h.is_null() {
                return Err("mpv_create falló".into());
            }
            let m = Mpv { h, a };
            for (k, v) in opts {
                let r = (a.set_option_string)(h, c(k).as_ptr(), c(v).as_ptr());
                if r < 0 {
                    eprintln!("opción mpv {k}={v}: {}", m.err(r));
                }
            }
            let r = (a.initialize)(h);
            if r < 0 {
                return Err(m.err(r));
            }
            Ok(m)
        }
    }
    fn err(&self, r: c_int) -> String {
        unsafe { CStr::from_ptr((self.a.error_string)(r)).to_string_lossy().into_owned() }
    }
    pub fn cmd(&self, args: &[&str]) -> bool {
        let cs: Vec<CString> = args.iter().map(|s| c(s)).collect();
        let mut p: Vec<*const c_char> = cs.iter().map(|s| s.as_ptr()).collect();
        p.push(std::ptr::null());
        unsafe { (self.a.command)(self.h, p.as_ptr()) >= 0 }
    }
    pub fn cmd_async(&self, args: &[&str]) {
        let cs: Vec<CString> = args.iter().map(|s| c(s)).collect();
        let mut p: Vec<*const c_char> = cs.iter().map(|s| s.as_ptr()).collect();
        p.push(std::ptr::null());
        unsafe { (self.a.command_async)(self.h, 1, p.as_ptr()) };
    }
    pub fn set(&self, k: &str, v: &str) {
        let v = c(v);
        let mut p = v.as_ptr();
        unsafe { (self.a.set_property_async)(self.h, 2, c(k).as_ptr(), 1, &mut p as *mut _ as *mut c_void) };
    }
    pub fn set_sync(&self, k: &str, v: &str) -> Result<(), String> {
        let r = unsafe { (self.a.set_property_string)(self.h, c(k).as_ptr(), c(v).as_ptr()) };
        if r < 0 { Err(self.err(r)) } else { Ok(()) }
    }
    pub fn get(&self, k: &str) -> Option<String> {
        unsafe {
            let p = (self.a.get_property_string)(self.h, c(k).as_ptr());
            if p.is_null() {
                return None;
            }
            let s = CStr::from_ptr(p).to_string_lossy().into_owned();
            (self.a.free)(p as *mut c_void);
            Some(s)
        }
    }
    pub fn get_f(&self, k: &str) -> Option<f64> {
        let mut d = 0f64;
        let r = unsafe { (self.a.get_property)(self.h, c(k).as_ptr(), 5, &mut d as *mut _ as *mut c_void) };
        (r >= 0).then_some(d)
    }
    /// Devuelve el siguiente evento: (id, propiedad cambiada, error de fin de archivo).
    fn next(&self, timeout: f64) -> Option<Ev> {
        unsafe {
            let e = &*(self.a.wait_event)(self.h, timeout);
            match e.id {
                0 => None,
                3 if e.error < 0 || e.data.is_null() => Some(Ev::Other),
                3 | 22 => {
                    let p = &*(e.data as *const EvProp);
                    let name = CStr::from_ptr(p.name).to_string_lossy().into_owned();
                    let v = if p.format == 1 && !p.data.is_null() {
                        Some(CStr::from_ptr(*(p.data as *const *const c_char)).to_string_lossy().into_owned())
                    } else {
                        None
                    };
                    if e.id == 3 { Some(Ev::Reply(e.userdata, name, v)) } else { Some(Ev::Prop(name, v)) }
                }
                7 => {
                    let p = &*(e.data as *const EvEnd);
                    Some(Ev::End { error: (p.reason == 4).then(|| self.err(p.error)) })
                }
                8 => Some(Ev::Loaded),
                21 => Some(Ev::Restart),
                1 => Some(Ev::Shutdown),
                _ => Some(Ev::Other),
            }
        }
    }
}
impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe { (self.a.terminate_destroy)(self.h) }
    }
}

pub enum Ev {
    /// respuesta a una consulta: (número de carga, propiedad, valor)
    Reply(u64, String, Option<String>),
    Prop(String, Option<String>),
    End { error: Option<String> },
    Loaded,
    Restart,
    Shutdown,
    Other,
}

// ---------------------------------------------------------------- reproductor

pub type GetProc = Arc<dyn Fn(&CStr) -> *const c_void + Send + Sync>;

struct Cb {
    ctx: egui::Context,
    flag: Arc<AtomicBool>,
}
unsafe extern "C" fn on_wake(p: *mut c_void) {
    let cb = &*(p as *const Cb);
    cb.flag.store(true, SeqCst);
    cb.ctx.request_repaint();
}
unsafe extern "C" fn gl_get(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    (*(ctx as *const GetProc))(CStr::from_ptr(name)) as *mut c_void
}

/// Lado de render: vive en el hilo de la ventana, con su propio framebuffer.
struct Render {
    ctx: H,
    fbo: Option<(glow::Framebuffer, glow::Texture)>,
    size: (i32, i32),
    failed: Option<String>,
}
unsafe impl Send for Render {}

pub struct Player {
    pub mpv: Arc<Mpv>,
    render: Arc<Mutex<Render>>,
    get_proc: GetProc,
    frame_flag: Arc<AtomicBool>,
    event_flag: Arc<AtomicBool>,
    egui: egui::Context,
    pub props: HashMap<String, String>,
    pub loaded: bool,
    /// número de carga: descarta respuestas del archivo anterior
    gen: u64,
    /// la gráfica no sabe AV1: no volver a intentarlo en cada video (medio segundo perdido)
    pub av1_soft: bool,
    pub error: Option<String>,
    pub mpv_device: String,
}

const OBSERVE: &[&str] = &[
    "time-pos", "duration", "pause", "eof-reached", "volume", "mute", "speed", "track-list", "chapter-list", "chapter",
    "demuxer-cache-time", "hwdec-current", "video-params", "video-codec", "video-format", "audio-codec", "audio-params", "container-fps",
    "estimated-vf-fps", "video-bitrate", "audio-bitrate", "frame-drop-count", "decoder-frame-drop-count", "file-format",
    "aid", "sid", "secondary-sid", "vid", "ab-loop-a", "ab-loop-b", "loop-file", "paused-for-cache", "dwidth", "dheight",
    "audio-device-list", "core-idle", "seeking", "avsync", "path", "metadata", "current-gpu-context",
];

/// Crea el contexto de dibujo de mpv (necesita el OpenGL de la ventana activo).
unsafe fn make_ctx(r: &mut Render, mpv: &Mpv, gp: &GetProc, flag: &Arc<AtomicBool>, ectx: &egui::Context) -> bool {
    let a = mpv.a;
    if !r.ctx.is_null() {
        return true;
    }
    if r.failed.is_some() {
        return false;
    }
    unsafe {
        let gpb = Box::leak(Box::new(gp.clone()));
        let mut gi = GlInit { get: gl_get, ctx: gpb as *mut _ as *mut c_void };
        let mut ps = [
            Param { ty: 1, data: c"opengl".as_ptr() as *mut c_void },
            Param { ty: 2, data: &mut gi as *mut _ as *mut c_void },
            Param { ty: 0, data: std::ptr::null_mut() },
        ];
        let e = (a.render_context_create)(&mut r.ctx, mpv.h, ps.as_mut_ptr());
        if e < 0 {
            r.ctx = std::ptr::null_mut();
            r.failed = Some(mpv.err(e));
            return false;
        }
        let cb = Box::leak(Box::new(Cb { ctx: ectx.clone(), flag: flag.clone() }));
        (a.render_context_set_update_callback)(r.ctx, on_wake, cb as *mut _ as *mut c_void);
        flag.store(true, SeqCst);
    }
    true
}

/// Propiedades que dejan de valer al cambiar de archivo.
const PER_FILE: [&str; 8] = ["time-pos", "duration", "track-list", "chapter-list", "video-params", "eof-reached", "dwidth", "dheight"];

impl Player {
    /// Crea el motor (se llama fuera del hilo de la interfaz).
    pub fn create(egui: egui::Context, get_proc: GetProc, opts: &[(&str, &str)]) -> Result<Player, String> {
        let mut o = vec![
            ("vo", "libmpv"),
            ("config", "no"),
            ("terminal", "no"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("ytdl", "no"),
            ("load-scripts", "no"),
            ("idle", "yes"),
            ("keep-open", "always"),
            ("audio-client-name", "Liv"),
            ("sub-auto", "fuzzy"),
            ("audio-file-auto", "exact"),
            ("sub-codepage", "auto"),
            ("slang", "es,spa,es-419,en,eng"),
            ("hr-seek", "yes"),
            ("cache", "auto"),
            ("demuxer-max-bytes", "256MiB"),
            ("demuxer-max-back-bytes", "96MiB"),
            ("volume-max", "200"),
            ("image-display-duration", "inf"),
            ("background", "color"),
            ("background-color", "#000000"),
            ("screenshot-format", "png"),
            ("hidpi-window-scale", "no"),
        ];
        o.extend_from_slice(opts);
        let mpv = Arc::new(Mpv::new(&o)?);
        let event_flag = Arc::new(AtomicBool::new(true));
        unsafe {
            let cb = Box::leak(Box::new(Cb { ctx: egui.clone(), flag: event_flag.clone() }));
            (mpv.a.set_wakeup_callback)(mpv.h, on_wake, cb as *mut _ as *mut c_void);
            for p in OBSERVE {
                (mpv.a.observe_property)(mpv.h, 0, c(p).as_ptr(), 1);
            }
        }
        Ok(Player {
            mpv,
            render: Arc::new(Mutex::new(Render { ctx: std::ptr::null_mut(), fbo: None, size: (0, 0), failed: None })),
            get_proc,
            frame_flag: Arc::new(AtomicBool::new(false)),
            event_flag,
            egui,
            props: HashMap::new(),
            loaded: false,
            gen: 0,
            av1_soft: false,
            error: None,
            mpv_device: "auto".into(),
        })
    }

    /// Procesa eventos pendientes. Devuelve true si terminó de cargar un archivo.
    pub fn pump(&mut self) -> bool {
        let mut loaded = false;
        if !self.event_flag.swap(false, SeqCst) {
            return false;
        }
        while let Some(e) = self.mpv.next(0.0) {
            match e {
                Ev::Prop(k, Some(v)) => {
                    self.props.insert(k, v);
                }
                Ev::Prop(k, None) => {
                    self.props.remove(&k);
                }
                Ev::Reply(g, k, Some(v)) if g == self.gen => {
                    self.props.entry(k).or_insert(v);
                }
                Ev::Loaded => {
                    loaded = true;
                    self.loaded = true;
                    self.error = None;
                }
                Ev::Restart => {
                    // mpv no repite un aviso si el valor coincide con el del archivo anterior
                    for k in PER_FILE {
                        if !self.props.contains_key(k) {
                            // sin esperar la respuesta: mpv puede estar aguardando a que esta ventana dibuje
                            unsafe { (self.mpv.a.get_property_async)(self.mpv.h, self.gen, c(k).as_ptr(), 1) };
                        }
                    }
                }
                Ev::End { error: Some(e) } => self.error = Some(e),
                _ => {}
            }
        }
        loaded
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

    /// Debe llamarse antes del primer `load`: sin contexto de dibujo mpv descarta la pista de video.
    pub fn prepare(&self) {
        unsafe { make_ctx(&mut self.render.lock().unwrap(), &self.mpv, &self.get_proc, &self.frame_flag, &self.egui) };
    }

    pub fn load(&mut self, path: &str, start: f64) {
        self.prepare();
        self.loaded = false;
        self.gen += 1;
        self.error = None;
        for k in PER_FILE {
            self.props.remove(k);
        }
        self.mpv.set("start", &if start > 1.0 { format!("{start:.2}") } else { "none".into() });
        self.mpv.set("ab-loop-a", "no");
        self.mpv.set("ab-loop-b", "no");
        self.mpv.cmd_async(&["loadfile", path, "replace"]);
    }
    pub fn stop(&mut self) {
        self.loaded = false;
        self.mpv.cmd_async(&["stop"]);
    }

    pub fn render_error(&self) -> Option<String> {
        self.render.lock().unwrap().failed.clone()
    }

    /// Añade el video a la escena. Sólo vuelve a dibujar cuando hay cuadro nuevo o cambia el tamaño.
    /// Con `show` en falso atiende a mpv sin mostrar nada: hay que hacerlo mientras carga, porque
    /// si nadie dibuja, mpv se queda esperando 200 ms en cada paso de la apertura.
    pub fn paint(&self, painter: &egui::Painter, rect: egui::Rect, show: bool) {
        let (render, mpv, gp, flag, ectx) =
            (self.render.clone(), self.mpv.clone(), self.get_proc.clone(), self.frame_flag.clone(), self.egui.clone());
        let cb = egui_glow::CallbackFn::new(move |info, p| unsafe {
            let gl = p.gl();
            let vp = info.viewport_in_pixels();
            let mut r = render.lock().unwrap();
            let r = &mut *r;
            let a = mpv.a;
            if !make_ctx(r, &mpv, &gp, &flag, &ectx) {
                return;
            }
            let size = (vp.width_px.max(1), vp.height_px.max(1));
            let mut draw = false;
            if r.size != size || r.fbo.is_none() {
                if let Some((f, t)) = r.fbo.take() {
                    gl.delete_framebuffer(f);
                    gl.delete_texture(t);
                }
                let t = gl.create_texture().unwrap();
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
                gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, size.0, size.1);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
                let f = gl.create_framebuffer().unwrap();
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(t), 0);
                r.fbo = Some((f, t));
                r.size = size;
                draw = true;
            }
            if flag.swap(false, SeqCst) {
                draw |= (a.render_context_update)(r.ctx) & 1 != 0;
            }
            let f = r.fbo.unwrap().0;
            if draw {
                let mut fb = GlFbo { fbo: f.0.get() as c_int, w: size.0, h: size.1, fmt: glow::RGBA8 as c_int };
                let (mut flip, mut block) = (1i32, 0i32);
                let mut ps = [
                    Param { ty: 3, data: &mut fb as *mut _ as *mut c_void },
                    Param { ty: 4, data: &mut flip as *mut _ as *mut c_void },
                    Param { ty: 12, data: &mut block as *mut _ as *mut c_void },
                    Param { ty: 0, data: std::ptr::null_mut() },
                ];
                gl.disable(glow::SCISSOR_TEST);
                (a.render_context_render)(r.ctx, ps.as_mut_ptr());
                gl.use_program(None);
                gl.bind_vertex_array(None);
                gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);
                gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
                gl.disable(glow::FRAMEBUFFER_SRGB);
                gl.active_texture(glow::TEXTURE0);
                gl.bind_sampler(0, None);
            }
            if !show {
                gl.bind_framebuffer(glow::FRAMEBUFFER, p.intermediate_fbo());
                return;
            }
            gl.disable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(f));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, p.intermediate_fbo());
            gl.blit_framebuffer(
                0, 0, size.0, size.1,
                vp.left_px, vp.from_bottom_px, vp.left_px + size.0, vp.from_bottom_px + size.1,
                glow::COLOR_BUFFER_BIT, glow::NEAREST,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, p.intermediate_fbo());
        });
        painter.add(egui::PaintCallback { rect, callback: Arc::new(cb) });
    }
}

// ------------------------------------------------- extractor de cuadros por software

/// Instancia sin ventana que entrega cuadros sueltos: miniaturas, vista previa de la barra y formatos raros.
pub struct Grabber {
    m: Mpv,
    rc: H,
    cur: String,
    /// 0 normal, 1 PQ (HDR10, Dolby Vision), 2 HLG
    hdr: u8,
}
unsafe impl Send for Grabber {}

unsafe extern "C" fn noop(_: *mut c_void) {}

pub struct Frame {
    pub img: ColorImage,
    pub w: u32,
    pub h: u32,
    pub dur: f32,
}

impl Grabber {
    pub fn new(threads: u32) -> Result<Grabber, String> {
        let t = threads.to_string();
        let m = Mpv::new(&[
            ("vo", "libmpv"),
            ("config", "no"),
            ("terminal", "no"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("ytdl", "no"),
            ("load-scripts", "no"),
            ("idle", "yes"),
            ("pause", "yes"),
            ("keep-open", "always"),
            ("aid", "no"),
            ("sid", "no"),
            ("ao", "null"),
            ("audio-file-auto", "no"),
            ("sub-auto", "no"),
            ("hwdec", "no"),
            ("hr-seek", "no"),
            ("cache", "no"),
            ("demuxer-readahead-secs", "0"),
            ("demuxer-max-bytes", "24MiB"),
            ("vd-lavc-threads", &t),
            ("vd-lavc-fast", "yes"),
            ("vd-lavc-skiploopfilter", "nonkey"),
            ("sws-scaler", "bilinear"),
            ("sws-fast", "yes"),
            ("image-display-duration", "inf"),
        ])?;
        let mut rc: H = std::ptr::null_mut();
        let mut ps = [Param { ty: 1, data: c"sw".as_ptr() as *mut c_void }, Param { ty: 0, data: std::ptr::null_mut() }];
        let r = unsafe { (m.a.render_context_create)(&mut rc, m.h, ps.as_mut_ptr()) };
        if r < 0 {
            return Err(m.err(r));
        }
        unsafe { (m.a.render_context_set_update_callback)(rc, noop, std::ptr::null_mut()) };
        Ok(Grabber { m, rc, cur: String::new(), hdr: 0 })
    }

    pub fn close(&mut self) {
        if !self.cur.is_empty() {
            self.cur.clear();
            self.m.cmd(&["stop"]);
        }
    }

    fn wait(&mut self, until: Instant) -> bool {
        let mut loaded = false;
        loop {
            let left = until.saturating_duration_since(Instant::now()).as_secs_f64();
            if left <= 0.0 {
                return false;
            }
            match self.m.next(left.min(0.5)) {
                Some(Ev::Restart) => return true,
                Some(Ev::Loaded) => {
                    loaded = true;
                    if self.m.get("vid").as_deref() == Some("no") {
                        self.close();
                        return false;
                    }
                }
                Some(Ev::End { error }) if error.is_some() || loaded => {
                    self.cur.clear();
                    return false;
                }
                Some(Ev::Shutdown) => return false,
                _ => {}
            }
        }
    }

    /// `at`: segundos, o fracción si `frac`. `max`: lado mayor del resultado.
    pub fn grab(&mut self, path: &str, at: f64, frac: bool, max: u32) -> Option<Frame> {
        let until = Instant::now() + Duration::from_secs(9);
        while self.m.next(0.0).is_some() {}
        let fresh = self.cur != path;
        if fresh {
            self.cur = path.to_owned();
            if self.hdr != 0 {
                self.hdr = 0;
                let _ = self.m.set_sync("vf", "");
            }
            let _ = self.m.set_sync("start", &if frac { format!("{:.1}%", at * 100.0) } else { format!("{at:.2}") });
            if !self.m.cmd(&["loadfile", path, "replace"]) {
                self.cur.clear();
                return None;
            }
        } else {
            let (v, mode) = if frac { (at * 100.0, "absolute-percent+keyframes") } else { (at, "absolute+keyframes") };
            self.m.cmd(&["seek", &format!("{v:.3}"), mode]);
        }
        if !self.wait(until) {
            // el reintento tiene que volver a abrir el archivo, no saltar dentro de uno cerrado
            self.cur.clear();
            return None;
        }
        if fresh {
            self.hdr = match self.m.get("video-params/gamma").as_deref() {
                Some("pq") => 1,
                Some("hlg") => 2,
                _ => 0,
            };
            if self.hdr != 0 {
                // sin GPU mpv recorta el HDR: se piden los valores crudos y se convierten aquí
                let _ = self.m.set_sync("vf", "format=gamma=bt.1886:primaries=bt.709");
                self.wait(Instant::now() + Duration::from_millis(1500));
            }
        }
        // El cuadro puede llegar un instante después del reinicio
        let a = self.m.a;
        for _ in 0..200 {
            if unsafe { (a.render_context_update)(self.rc) } & 1 != 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let (w, h) = (self.m.get_f("dwidth")? as u32, self.m.get_f("dheight")? as u32);
        if w == 0 || h == 0 {
            return None;
        }
        let k = (max as f64 / w.max(h) as f64).min(1.0);
        let (tw, th) = (((w as f64 * k) as usize).max(2), ((h as f64 * k) as usize).max(2));
        let mut stride = (tw * 4 + 63) & !63;
        let mut buf = vec![0u8; stride * th + 64];
        let off = buf.as_ptr().align_offset(64);
        let (mut sz, mut block) = ([tw as c_int, th as c_int], 0 as c_int);
        let mut ps = [
            Param { ty: 17, data: sz.as_mut_ptr() as *mut c_void },
            Param { ty: 18, data: c"rgb0".as_ptr() as *mut c_void },
            Param { ty: 19, data: &mut stride as *mut _ as *mut c_void },
            Param { ty: 20, data: unsafe { buf.as_mut_ptr().add(off) } as *mut c_void },
            Param { ty: 12, data: &mut block as *mut _ as *mut c_void },
            Param { ty: 0, data: std::ptr::null_mut() },
        ];
        if unsafe { (a.render_context_render)(self.rc, ps.as_mut_ptr()) } < 0 {
            return None;
        }
        let mut px = Vec::with_capacity(tw * th);
        for y in 0..th {
            let row = &buf[off + y * stride..][..tw * 4];
            px.extend(row.chunks_exact(4).map(|p| egui::Color32::from_rgb(p[0], p[1], p[2])));
        }
        if self.hdr != 0 {
            to_sdr(&mut px, self.hdr == 2);
        }
        Some(Frame { img: ColorImage::new([tw, th], px), w, h, dur: self.m.get_f("duration").unwrap_or(0.0) as f32 })
    }
}
/// HDR (BT.2020, PQ o HLG) a SDR (BT.709) con compresión suave de las luces.
fn to_sdr(px: &mut [egui::Color32], hlg: bool) {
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
        let mut o = [1.6605 * r - 0.5876 * g - 0.0728 * b, -0.1246 * r + 1.1329 * g - 0.0083 * b, -0.0182 * r - 0.1006 * g + 1.1187 * b];
        // lineal hasta 0,6 y luego curva asintótica: conserva los tonos medios y el matiz
        let m = o[0].max(o[1]).max(o[2]);
        if m > 0.6 {
            let t = 0.6 + 0.4 * (1.0 - (-(m - 0.6) / 0.9).exp());
            o = o.map(|x| x * t / m);
        }
        let [r, g, b] = o.map(|x| gam[(x.clamp(0.0, 1.0) * 4096.0) as usize]);
        *c = egui::Color32::from_rgb(r, g, b);
    }
}

impl Drop for Grabber {
    fn drop(&mut self) {
        unsafe { (self.m.a.render_context_free)(self.rc) }
    }
}
