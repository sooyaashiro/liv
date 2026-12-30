//! Ventana principal: barra de título, barra lateral, galería, menús y diálogos.
use crate::layout::{self, Layout, Mode};
use crate::model::*;
use crate::scan::{self, Msg, ScanCfg, Scanner};
use crate::settings::Settings;
use crate::theme::{self, ic, Theme, *};
use crate::thumbs::{Learned, Thumbs};
use crate::viewer::Viewer;
use crate::{preview, probe, video, winutil};
use eframe::egui::{self, epaint::RectShape, *};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[path = "albums.rs"]
mod albums;
use albums::{Card, Sect, SMART};

#[derive(Clone, PartialEq, Debug)]
pub enum Source {
    All,
    Photos,
    Videos,
    Favs,
    Recent,
    /// Un álbum por mes
    Moments,
    Month(i32, u32),
    Albums,
    /// Álbum automático (posición en SMART)
    Smart(u8),
    /// Carpeta con sus subcarpetas como tarjetas; vacío = todos los discos
    Browse(String),
    /// Carpeta con todo lo de dentro, mezclado
    Dir(String),
}

#[derive(Clone, Debug)]
pub enum Act {
    Open,
    Fav,
    Copy,
    Tools,
    CopyPath,
    Reveal,
    OpenWith,
    Wallpaper,
    Trash,
    HideFolder,
    GoFolder,
    /// Ver una carpeta con todo lo de sus subcarpetas
    Flat,
    /// Al revés: sus carpetas, aunque esté puesto «Todo junto»
    Folders,
    SelectAll,
    Rescan,
    Sort(u8),
    Order(bool),
    Group(u8),
    Speed(f32),
    Slide(f32),
    CopyFrame,
    /// Examinar el texto de la foto
    Text,
    Edit,
}

pub struct MenuItem {
    pub ico: &'static str,
    pub txt: String,
    pub key: &'static str,
    pub act: Option<Act>,
    pub on: bool,
}
pub fn mi(ico: &'static str, txt: impl Into<String>, key: &'static str, act: Act) -> MenuItem {
    MenuItem { ico, txt: txt.into(), key, act: Some(act), on: false }
}
pub fn sep() -> MenuItem {
    MenuItem { ico: "", txt: String::new(), key: "", act: None, on: false }
}

pub struct Menu {
    pub pos: Pos2,
    pub items: Vec<MenuItem>,
    pub born: f64,
    /// Rutas sobre las que actúa.
    pub on: Vec<String>,
    pub up: bool,
}

enum Dialog {
    Trash(Vec<String>),
    Settings,
}

pub enum Ahead {
    Place(Source, f32),
    File(String),
}

pub struct App {
    pub set: Settings,
    pub th: Theme,
    pub lib: Library,
    loaded: bool,
    t0: Instant,
    rx: Receiver<Msg>,
    tx: Sender<Msg>,
    cfg: Arc<Mutex<ScanCfg>>,
    scanner: Scanner,
    pub thumbs: Thumbs,
    learned: Vec<Learned>,
    pub preview: preview::Preview,

    source: Source,
    query: String,
    list: Vec<u32>,
    lay: Layout,
    lay_key: (u32, u32, u8),
    lay_ids: Vec<u64>,
    /// ratón y teclado simulados por el guion de prueba
    inject: Vec<Event>,
    inject2: Vec<Event>,
    demo_mods: Modifiers,
    ids_ok: bool,
    asked_close: bool,
    boot: u8,
    /// cambios que pueden esperar, y cuánto costó el último repaso de la lista
    soft_dirty: bool,
    soft_layout: bool,
    /// cambió la proporción de algo que está a la vista o cerca: se recoloca ya
    near_layout: bool,
    lay_scroll: f32,
    near: scan::Near,
    /// grupos de la lista actual (contarlos es lo más caro de recolocar)
    grouped: Option<Vec<(String, usize, usize)>>,
    aspects: Vec<f32>,
    heavy_at: Instant,
    heavy_cost: f32,
    dirty: bool,
    relayout: bool,
    cards: Vec<Card>,
    sects: Vec<Sect>,
    /// 0 todo, 1 sólo fotos, 2 sólo videos
    only: u8,
    lazy: bool,
    assoc: Option<(usize, usize)>,
    counts: [usize; 4],
    drive_counts: HashMap<char, usize>,
    /// desplazamiento de la barra lateral, cuando no cabe entera
    side_scroll: f32,
    scroll: f32,
    target: f32,
    pub sel: HashSet<u64>,
    cursor: Option<usize>,
    anchor: usize,
    band: Option<Pos2>,
    /// lo que ya estaba elegido al empezar el recuadro o el barrido
    base: std::collections::HashSet<u64>,
    /// con Ctrl, el recuadro invierte lo que toca
    flip: bool,
    /// lo que un clic sobre algo ya elegido deja para cuando se suelte el botón
    release: Option<(usize, bool)>,
    /// miniatura bajo el botón pulsado: si se mueve se la lleva; si se mantiene quieta, se elige
    grab: Option<Grab>,
    /// el recuadro del cursor sólo se ve al moverse con el teclado
    kb: bool,
    /// archivos que se están llevando fuera de la app; se espera un cuadro para que se vea la selección
    pub carry: Option<(Vec<String>, u64, u8, PointerButton)>,
    carried: Option<Instant>,
    after: Vec<Event>,
    hover: Option<(usize, f64)>,
    history: Vec<(Source, f32)>,
    /// lo que se deshizo con «atrás», para poder volver con «adelante»
    pub future: Vec<Ahead>,
    /// botones laterales del ratón pendientes: (atrás, adelante)
    side: (bool, bool),

    pub menu: Option<Menu>,
    dialog: Option<Dialog>,
    tool_rx:Option<Receiver<Result<serde_json::Value,String>>>,
    pub clip_rx: Option<Receiver<Option<ColorImage>>>,
    toast: Option<(String, f64, &'static str)>,
    pub viewer: Option<Viewer>,
    pub player: Option<video::Player>,
    player_rx: Option<Receiver<Result<video::Player, String>>>,
    pub player_err: Option<String>,
    get_proc: Option<video::GetProc>,
    exif: Arc<Mutex<Option<(String, Option<probe::Exif>)>>>,
    exif_for: String,
    lib_dirty: Option<Instant>,
    cornered: bool,
    /// sin esquinas ni contorno, por estar a pantalla completa
    edgeless: bool,
    small: bool,
    hwnd: Option<windows::Win32::Foundation::HWND>,
    /// material pedido a Windows y si no lo admite
    glass: Option<(u8, bool)>,
    no_glass: bool,
    pub max_tex: usize,
    pub pip: Option<Vec2>,
    /// queda pendiente otro repaso de los discos
    again: bool,
    pub scan_secs: f32,
    pub viewer_name: String,
    demo: Option<Demo>,
}

/// Recorrido automático para medir y capturar la interfaz (`LIV_PRUEBA=guion.txt`).
struct Demo {
    steps: Vec<(f64, String)>,
    start: Instant,
    frames: Vec<f32>,
    last: Instant,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, t0: Instant, open: Vec<String>) -> App {
        let ctx = &cc.egui_ctx;
        // el mismo ritmo de doble clic que tenga puesto Windows
        ctx.options_mut(|o| o.input_options.max_double_click_delay = winutil::double_click());
        theme::install_fonts(ctx);
        let set = Settings::load();
        crate::thumbs::QUOTA.store((set.quota as u64)<<20,std::sync::atomic::Ordering::Relaxed);
        crate::thumbs::PRIVATE.store(set.private,std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = std::sync::mpsc::channel();
        let c = ctx.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || c.request_repaint());
        let roots = std::env::var("LIV_RAICES").map(|s| s.split(';').filter(|x| !x.is_empty()).map(|x| x.replace('/', "\\")).collect()).unwrap_or_else(|_|set.roots.clone());
        let cfg = Arc::new(Mutex::new(ScanCfg { roots, hidden: set.hidden.clone(), system: set.system, min_kb: set.min_kb }));
        let scanner = Scanner::new(tx.clone(), wake.clone());
        let near = scan::Near::new(tx.clone(), wake.clone());
        // si se abrió para ver un archivo, la biblioteca espera a que se cierre el visor
        let lazy = !open.is_empty();
        if !lazy {
            // el índice guardado se lee aparte; la ventana ya está en pantalla
            let (tx, wake) = (tx.clone(), wake.clone());
            std::thread::spawn(move || {
                let lib = Library::load(&data_dir().join("indice.bin")).unwrap_or_default();
                let _ = tx.send(Msg::Library { lib, done: false, secs: -1.0 });
                wake();
            });
        }
        let demo = std::env::var("LIV_PRUEBA").ok().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| Demo {
            steps: s
                .lines()
                .filter_map(|l| l.trim().split_once(' ').and_then(|(t, c)| Some((t.parse().ok()?, c.to_string()))))
                .collect(),
            start: Instant::now(),
            frames: vec![],
            last: Instant::now(),
        });
        let max_tex = cc.gl.as_ref().map_or(8192, |gl| unsafe {
            use eframe::glow::HasContext;
            gl.get_parameter_i32(eframe::glow::MAX_TEXTURE_SIZE) as usize
        });
        let mut a = App {
            th: if set.theme == 1 { Theme::light() } else { Theme::dark() },
            set,
            lib: Library::default(),
            loaded: false,
            t0,
            rx,
            tx,
            cfg,
            scanner,
            thumbs: Thumbs::new(ctx),
            learned: vec![],
            preview: preview::Preview::new(ctx),
            source: Source::All,
            query: String::new(),
            list: vec![],
            lay: Layout::default(),
            lay_key: (0, 0, 9),
            lay_ids: vec![],
            inject: vec![],
            inject2: vec![],
            demo_mods: Modifiers::NONE,
            ids_ok: false,
            asked_close: false,
            boot: 0,
            soft_dirty: false,
            soft_layout: false,
            near_layout: false,
            lay_scroll: 0.0,
            near,
            grouped: None,
            aspects: vec![],
            heavy_at: Instant::now(),
            heavy_cost: 0.0,
            dirty: true,
            relayout: true,
            cards: vec![],
            sects: vec![],
            only: 0,
            lazy,
            assoc: None,
            counts: [0; 4],
            drive_counts: HashMap::new(),
            side_scroll: 0.0,
            scroll: 0.0,
            target: 0.0,
            sel: HashSet::new(),
            cursor: None,
            anchor: 0,
            band: None,
            base: Default::default(),
            flip: false,
            release: None,
            grab: None,
            kb: false,
            carry: None,
            carried: None,
            after: vec![],
            hover: None,
            history: vec![],
            future: vec![],
            side: (false, false),
            menu: None,
            dialog: None,
            tool_rx:None,clip_rx:None,toast: None,
            viewer: None,
            player: None,
            player_rx: None,
            player_err: None,
            get_proc: cc.get_proc_address.clone(),
            exif: Default::default(),
            exif_for: String::new(),
            lib_dirty: None,
            cornered: false,
            edgeless: false,
            small: false,
            hwnd: None,
            glass: None,
            no_glass: false,
            max_tex,
            pip: None,
            again: false,
            scan_secs: 0.0,
            viewer_name: String::new(),
            demo,
        };
        if let Some(first) = open.first() {
            a.open_files(ctx, first.clone(), open);
        }
        a
    }

    // ------------------------------------------------------------ motor de video

    pub fn ensure_player(&mut self, ctx: &Context) {
        if self.player.is_some() || self.player_rx.is_some() || self.player_err.is_some() {
            return;
        }
        let Some(gp) = self.get_proc.clone() else {
            self.player_err = Some("La ventana no tiene contexto OpenGL".into());
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let (c, tune) = (ctx.clone(), self.tune());
        std::thread::spawn(move || {
            let r = video::Player::create(c.clone(), gp, tune);
            let _ = tx.send(r);
            c.request_repaint();
        });
        self.player_rx = Some(rx);
    }

    fn pump_player(&mut self, ctx: &Context) {
        if let Some(rx) = &self.player_rx {
            if let Ok(r) = rx.try_recv() {
                self.player_rx = None;
                match r {
                    Ok(p) => {
                        anota("motor de video listo");
                        self.player = Some(p);
                        self.apply_video();
                        if let Some(v) = &mut self.viewer {
                            v.need_load = true;
                        }
                    }
                    Err(e) => {
                        anota(&format!("motor de video: {e}"));
                        self.player_err = Some(e);
                    }
                }
            }
        }
        let _ = ctx;
        if let Some(p) = &mut self.player {
            p.pump();
        }
    }

    // ------------------------------------------------------------ biblioteca

    fn drain(&mut self, ctx: &Context) {
        if self.lazy && self.viewer.is_none() {
            self.lazy = false;
            let (tx, c) = (self.tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                let lib = Library::load(&data_dir().join("indice.bin")).unwrap_or_default();
                let _ = tx.send(Msg::Library { lib, done: false, secs: -1.0 });
                c.request_repaint();
            });
        }
        if self.boot > 0 {
            self.boot -= 1;
            ctx.request_repaint();
            if self.boot == 0 {
                self.scanner.start(self.cfg.lock().unwrap().clone(), &self.lib, vec![]);
                let c = ctx.clone();
                scan::watch(self.cfg.clone(), self.tx.clone(), Arc::new(move || c.request_repaint()));
                self.ensure_player(ctx);
                let s = format!("galería a la vista a los {:.0} ms", self.t0.elapsed().as_secs_f64() * 1e3);
                eprintln!("{s}");
                anota(&format!("abierta: {s}, {} elementos guardados", self.lib.items.len()));
            }
        }
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Library { lib, done, secs } => {
                    self.near.forget();
                    let boot = secs < 0.0;
                    if boot && !lib.items.is_empty() {
                        eprintln!("índice: {} elementos a los {:.0} ms", lib.items.len(), self.t0.elapsed().as_secs_f64() * 1e3);
                    }
                    let same = done
                        && lib.items.len() == self.lib.items.len()
                        && par(lib.items.len(), |r| r.into_iter().all(|i| self.lib.find(&lib.path(i as u32)).map_or(false, |j| self.lib.key(j) == lib.key(i as u32)))).into_iter().all(|x| x);
                    if !same {
                        let old = std::mem::replace(&mut self.lib, lib);
                        std::thread::spawn(move || drop(old));
                        self.dirty = true;
                    }
                    if boot {
                        self.loaded = true;
                        self.boot = 3; // primero se pinta la galería; explorar y cargar el motor van después
                    }
                    if done {
                        self.scan_secs = secs;
                        let s = format!("exploración: {} elementos en {secs:.2} s", self.lib.items.len());
                        eprintln!("{s}");
                        anota(&s);
                        self.touch();
                    }
                }
                Msg::Probed(v) => {
                    for (h, m) in v {
                        if let Some(i) = self.lib.by_hash(h) {
                            let it = &mut self.lib.items[i as usize];
                            let old = (it.date, it.w, it.h);
                            m.apply(it);
                            self.soft_dirty |= it.date != old.0;
                            self.soft_layout |= (it.w, it.h) != (old.1, old.2);
                        }
                    }
                    self.touch();
                }
                Msg::Near(h, m) => {
                    if let Some(i) = self.lib.by_hash(h) {
                        let it = &mut self.lib.items[i as usize];
                        let old = (it.w, it.h);
                        m.apply(it);
                        self.near_layout |= (it.w, it.h) != old;
                        self.touch();
                    }
                }
                Msg::Changed { upserts, removed } => {
                    let mut n = 0;
                    for (d, it) in upserts {
                        // repetido: no se pierde lo que ya se midió
                        let old = self.lib.by_hash(path_hash(&d, &it.name)).map(|i| &self.lib.items[i as usize]);
                        if old.map_or(false, |o| scan::same_item(o, &it) && (o.probed || !it.probed)) {
                            continue;
                        }
                        self.lib.upsert(&d, it);
                        n += 1;
                    }
                    for p in removed {
                        n += self.lib.remove(&p) as usize;
                    }
                    if n > 0 {
                        eprintln!("cambios: {n} a los {:.0} ms", self.t0.elapsed().as_secs_f64() * 1e3);
                        self.near.forget();
                        self.dirty = true;
                        self.touch();
                    }
                }
                Msg::Gone(v) => {
                    let n = self.lib.remove_under(&v);
                    if n > 0 {
                        eprintln!("carpetas que ya no están: {n} archivos menos a los {:.0} ms", self.t0.elapsed().as_secs_f64() * 1e3);
                        self.dirty = true;
                        self.touch();
                    }
                }
                Msg::Done { secs } => {
                    self.scan_secs = secs;
                    let s = format!("exploración: {} elementos en {secs:.2} s", self.lib.items.len());
                    eprintln!("{s}");
                    anota(&s);
                    if std::mem::take(&mut self.again) {
                        self.rescan();
                    }
                }
                // no se corta un repaso a medias para empezar otro: se hace al acabar
                Msg::Rescan if self.scanner.running.load(std::sync::atomic::Ordering::SeqCst) => self.again = true,
                Msg::Rescan => self.rescan(),
            }
        }
        for (p, w, h, dur) in std::mem::take(&mut self.learned) {
            if let Some(i) = self.lib.find(&p) {
                let it = &mut self.lib.items[i as usize];
                if (it.w, it.h) != (w, h) || (it.dur - dur).abs() > 0.01 {
                    if it.w as f32 * h as f32 != it.h as f32 * w as f32 {
                        self.near_layout = true;
                    }
                    (it.w, it.h, it.dur) = (w, h, dur);
                    self.lib_dirty.get_or_insert(Instant::now());
                }
            }
        }
        // cambios menores (medidas, fechas EXIF): se aplican sin robarle cuadros al desplazamiento
        let still = (self.target - self.scroll).abs() < 1.0;
        let since = self.heavy_at.elapsed().as_secs_f32();
        if self.soft_dirty && still && since > (self.heavy_cost * 25.0).max(1.5) {
            self.dirty = true;
        }
        if self.near_layout {
            // lo que está a la vista no espera; como mucho, un cuadro de cada tres se va en esto
            if since > self.heavy_cost * 3.0 {
                self.relayout = true;
            } else {
                ctx.request_repaint();
            }
        } else if self.soft_layout && since > 1.0 && (self.scroll - self.lay_scroll).abs() > 700.0 {
            // lo aprendido de lejos espera a que se cambie de sitio
            self.relayout = true;
        } else if self.soft_dirty {
            ctx.request_repaint_after_secs(0.25);
        }
        if still && self.loaded && self.lib_dirty.map_or(false, |t| t.elapsed().as_secs() > 120) {
            self.save_lib();
        }
    }

    fn touch(&mut self) {
        self.lib_dirty.get_or_insert(Instant::now());
    }

    fn save_lib(&mut self) {
        self.lib_dirty = None;
        let l = self.lib.snapshot();
        std::thread::spawn(move || {
            let _ = l.update(&data_dir().join("indice.bin"));
        });
    }

    pub fn rescan(&mut self) {
        if self.loaded {
            let mut c = self.cfg.lock().unwrap();
            if std::env::var_os("LIV_RAICES").is_none(){c.roots=self.set.roots.clone();}
            (c.hidden, c.system, c.min_kb) = (self.set.hidden.clone(), self.set.system, self.set.min_kb);
            // primero lo que se está mirando
            let near = match &self.source {
                Source::Browse(d) if !d.is_empty() => vec![d.clone()],
                Source::Dir(d) => self.lib.dirs.iter().filter(|x| scan::under(x, d)).take(400).map(|x| x.to_string()).collect(),
                _ => vec![],
            };
            self.scanner.start(c.clone(), &self.lib, near);
        }
    }

    pub fn is_fav(&self, p: &str) -> bool {
        self.set.favorites.contains(p)
    }

    /// Rehace la lista filtrada y ordenada, sin perder el lugar.
    fn refilter(&mut self) {
        self.dirty = false;
        self.soft_dirty = false;
        self.grouped = None;
        self.ids_ok = false;
        self.relayout = true;
        let lib = &self.lib;
        self.counts = [lib.items.len(), 0, 0, self.set.favorites.len()];
        self.drive_counts.clear();
        let mut per_dir = vec![(0usize, u32::MAX, i64::MIN); lib.dirs.len()];
        for (i, it) in lib.items.iter().enumerate() {
            self.counts[if it.kind == Kind::Photo { 1 } else { 2 }] += 1;
            let d = &mut per_dir[it.dir as usize];
            d.0 += 1;
            if it.date > d.2 {
                (d.1, d.2) = (i as u32, it.date);
            }
        }
        for (d, c) in lib.dirs.iter().zip(&per_dir) {
            *self.drive_counts.entry(d.chars().next().unwrap_or('?')).or_default() += c.0;
        }
        let mut filters=Vec::new();
        let toks: Vec<String> = fold(&self.query).split_whitespace().filter(|s|{
            if let Some((k,v))=s.split_once(':'){
                if ["ancho","alto","seg","maxseg","mb","tipo","ext"].contains(&k)&&!v.is_empty(){filters.push((k.to_string(),v.to_string(),v.parse::<f64>().unwrap_or(f64::INFINITY)));return false}
            }
            true
        }).map(String::from).collect();
        // qué palabras cumple ya cada carpeta: así sólo se miran los nombres cuando hace falta
        let all = (1u64 << toks.len().min(63)) - 1;
        let dir_hit: Vec<u64> = if toks.is_empty() {
            vec![0; lib.dirs.len()]
        } else {
            par(lib.dirs.len(), |r| {
                r.map(|i| {
                    let s = fold(&lib.dirs[i]);
                    toks.iter().take(63).enumerate().fold(0u64, |a, (k, t)| a | ((s.contains(t.as_str()) as u64) << k))
                })
                .collect::<Vec<_>>()
            })
            .concat()
        };
        let toks: Vec<(String, Option<i32>, Option<u32>)> = toks
            .into_iter()
            .take(63)
            .map(|t| {
                let (y, m) = (t.parse().ok().filter(|_| t.len() == 4), MESES.iter().position(|m| *m == t).map(|m| m as u32 + 1));
                (t, y, m)
            })
            .collect();
        let hit = |dir: u32, name: &str, date: i64| {
            let h = dir_hit[dir as usize];
            if h == all {
                return true;
            }
            let s = fold(name);
            toks.iter().enumerate().all(|(k, (t, y, m))| {
                h >> k & 1 == 1 || s.contains(t.as_str()) || ((y.is_some() || m.is_some()) && {
                    let c = civil(date);
                    *y == Some(c.0 as i32) || *m == Some(c.1 as u32)
                })
            })
        };
        let recent = scan::tz() + std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) - 30 * 86400;
        let dir_ok: Vec<bool> = match &self.source {
            Source::Dir(r) => lib.dirs.iter().map(|d| scan::under(d, r)).collect(),
            Source::Browse(r) if !r.is_empty() => {
                let r = r.trim_end_matches('\\');
                lib.dirs.iter().map(|d| if toks.is_empty() { d.trim_end_matches('\\').eq_ignore_ascii_case(r) } else { scan::under(d, r) }).collect()
            }
            Source::Browse(_) | Source::Moments | Source::Albums => vec![false; lib.dirs.len()],
            Source::Smart(k) => par(lib.dirs.len(), |r| r.map(|i| albums::smart_dir(&fold(&lib.dirs[i])) >> k & 1 == 1).collect::<Vec<_>>()).concat(),
            _ => vec![true; lib.dirs.len()],
        };
        let favs: std::collections::HashSet<u32> = if self.source == Source::Favs { self.set.favorites.iter().filter_map(|p| lib.find(p)).collect() } else { Default::default() };
        let source = &self.source;
        let month = match *source {
            Source::Month(y, m) => from_civil(y, m, 1, 0, 0, 0)..if m == 12 { from_civil(y + 1, 1, 1, 0, 0, 0) } else { from_civil(y, m + 1, 1, 0, 0, 0) },
            _ => 0..0,
        };
        let only = self.only;
        let mut v: Vec<u32> = par(lib.items.len(), |r| r.map(|i| i as u32)
            .filter(|&i| {
                let it = &lib.items[i as usize];
                (match source {
                    Source::Photos => it.kind == Kind::Photo,
                    Source::Videos => it.kind == Kind::Video,
                    Source::Favs => favs.contains(&i),
                    Source::Recent => it.mtime >= recent,
                    Source::Month(..) => month.contains(&it.date),
                    Source::Smart(k) => dir_ok[it.dir as usize] || albums::smart_name(&it.name) >> k & 1 == 1,
                    _ => dir_ok[it.dir as usize],
                }) && (only == 0 || (only == 1) == (it.kind == Kind::Photo)) && hit(it.dir, &it.name, it.date) && filters.iter().all(|(k,v,x)| match k.as_str(){
                    "ancho"=>it.w as f64>=*x,"alto"=>it.h as f64>=*x,"seg"=>it.dur as f64>=*x,"maxseg"=>it.dur>0.0&&it.dur as f64<=*x,
                    "mb"=>it.size as f64>=*x*1048576.,"tipo"=>matches!((v.as_str(),it.kind),("foto",Kind::Photo)|("video",Kind::Video)),
                    _=>ext_of(&it.name).eq_ignore_ascii_case(v)
                })
            })
            .collect::<Vec<_>>())
        .concat();
        let g = |i: &u32| &lib.items[*i as usize];
        let ty = |i: &u32| std::cmp::Reverse(g(i).date);
        match self.set.sort {
            1 => v.sort_by_cached_key(|i| albums::natural(&g(i).name)),
            2 => v.sort_by_key(|i| (g(i).size, ty(i))),
            3 => v.sort_by_key(|i| ((g(i).dur * 100.0) as u64, ty(i))),
            4 => v.sort_by_key(|i| (g(i).w as u64 * g(i).h as u64, ty(i))),
            _ => v.sort_by_key(|i| (g(i).date, g(i).dir, *i)),
        }
        if self.set.desc {
            v.reverse();
        }
        // agrupar: orden estable, así cada grupo conserva dentro el orden elegido
        match self.set.group {
            0 | 1 | 2 if self.set.sort != 0 => {
                let k = self.set.group;
                v.sort_by_cached_key(|i| {
                    let (y, m, d, ..) = civil(g(i).date);
                    std::cmp::Reverse((y, if k == 2 { 0 } else { m }, if k == 1 { d } else { 0 }))
                });
            }
            3 => {
                let mut o: Vec<u32> = (0..lib.dirs.len() as u32).collect();
                o.sort_by(|a, b| lib.dirs[*a as usize].cmp(&lib.dirs[*b as usize]));
                let mut at = vec![0u32; o.len()];
                o.iter().enumerate().for_each(|(n, d)| at[*d as usize] = n as u32);
                v.sort_by_key(|i| at[g(i).dir as usize])
            }
            5 => v.sort_by_cached_key(|i| ext_of(&g(i).name).to_ascii_lowercase()),
            6 => v.sort_by_key(|i| lib.dirs[g(i).dir as usize].bytes().next().map(|b| b.to_ascii_uppercase())),
            _ => {}
        }
        self.list = v;
        self.build_cards();
    }

    fn groups(&self) -> Vec<(String, usize, usize)> {
        let mut by = self.set.group;
        if by == 0 && !self.query.is_empty() && self.list.len() < 400 {
            // pocos resultados repartidos en muchos meses: mejor por año que una fila casi vacía por mes
            let mut ms: Vec<_> = self.list.iter().map(|&i| civil(self.lib.items[i as usize].date)).map(|c| (c.0, c.1)).collect();
            ms.dedup();
            if ms.len() > 3 && self.list.len() < ms.len() * 4 {
                by = 2;
            }
        }
        if by == 4 || self.list.is_empty() {
            return vec![(String::new(), 0, self.list.len())];
        }
        let mut out: Vec<(String, usize, usize)> = vec![];
        let mut last = (i64::MIN, 0, 0);
        let mut day = (i64::MIN, u32::MAX);
        for (n, &i) in self.list.iter().enumerate() {
            let it = &self.lib.items[i as usize];
            let dk = (it.date.div_euclid(86400), if by == 3 { it.dir } else { 0 });
            if dk == day && by < 4 {
                out.last_mut().unwrap().2 = n + 1;
                continue;
            }
            day = dk;
            let (y, m, d, ..) = civil(it.date);
            let k = match by {
                0 => (y as i64, m, 0),
                1 => (y as i64, m, d),
                2 => (y as i64, 0, 0),
                5 => (ext_of(&it.name).bytes().fold(7, |h, b| h * 131 + b.to_ascii_lowercase() as i64), 0, 0),
                6 => (self.lib.dirs[it.dir as usize].bytes().next().map_or(0, |b| b.to_ascii_uppercase()) as i64, 0, 0),
                _ => (it.dir as i64, 0, 0),
            };
            if k != last {
                last = k;
                let l = match by {
                    0 => format!("{} {y}", cap(MESES[m as usize - 1])),
                    1 => cap(fecha_larga(it.date).rsplit_once(',').unwrap().0),
                    2 => y.to_string(),
                    5 => match ext_of(&it.name) {
                        "" => "Sin extensión".into(),
                        e if e.len() > 8 => "Sin extensión".into(),
                        e => e.to_uppercase(),
                    },
                    6 => scan::drive_name(self.lib.dirs[it.dir as usize].chars().next().unwrap_or('?')),
                    _ => {
                        let d = &self.lib.dirs[it.dir as usize];
                        format!("{}  ·  {}", albums::dir_name(d), split_path(d.trim_end_matches('\\')).0)
                    }
                };
                out.push((l, n, n));
            }
            out.last_mut().unwrap().2 = n + 1;
        }
        out
    }

    fn do_layout(&mut self, w: f32) {
        let key = (w as u32, (self.set.tile * 10.0) as u32, self.set.layout);
        if !self.relayout && key == self.lay_key {
            return;
        }
        // ancla: el primer elemento a la vista se queda donde estaba
        let anchor = (self.scroll > 4.0)
            .then(|| self.lay.visible(self.scroll, self.scroll + 400.0).next())
            .flatten()
            .and_then(|i| Some((i, self.lay.tiles[i].top() - self.scroll, self.lay_ids.get(i).copied()?)));
        // si sólo cambiaron medidas, la fila de arriba sigue empezando donde empezaba
        let pin = anchor.filter(|_| self.ids_ok && key == self.lay_key).map_or(usize::MAX, |a| a.0);
        self.relayout = false;
        (self.soft_layout, self.near_layout) = (false, false);
        let t0 = Instant::now();
        self.lay_key = key;
        let mode = [Mode::Justified, Mode::Columns, Mode::Grid, Mode::Grid][self.set.layout.min(3) as usize];
        let top = self.place_cards(w);
        let its = &self.lib.items;
        let g = self.grouped.take().unwrap_or_else(|| self.groups());
        let list = &self.list;
        // de una pasada y repartido: la biblioteca no cabe en la caché del procesador
        self.aspects = par(list.len(), |r| {
            r.map(|n| {
                let it = &its[list[n] as usize];
                if it.w > 0 { it.w as f32 / it.h.max(1) as f32 } else if it.kind == Kind::Video { 16.0 / 9.0 } else { 4.0 / 3.0 }
            })
            .collect::<Vec<_>>()
        })
        .concat();
        let asp = &self.aspects;
        self.lay = Layout::build(
            &g,
            |n| asp[n],
            mode,
            w,
            self.set.tile,
            top,
            pin,
        );
        self.grouped = Some(g);
        if !self.ids_ok {
            let (lib, list) = (&self.lib, &self.list);
            self.lay_ids = par(list.len(), |r| r.map(|k| path_hash(lib.dir(list[k]), &lib.items[list[k] as usize].name)).collect::<Vec<_>>()).concat();
            self.ids_ok = true;
        }
        if let Some((i, off, id)) = anchor {
            let at = if self.lay_ids.get(i) == Some(&id) { Some(i) } else { self.lay_ids.iter().position(|x| *x == id) };
            if let Some(i) = at {
                let d = self.target - self.scroll;
                self.scroll = self.lay.tiles[i].top() - off;
                self.target = self.scroll + d;
            }
        }
        self.lay_scroll = self.scroll;
        self.heavy_at = Instant::now();
        self.heavy_cost = t0.elapsed().as_secs_f32();
    }

    fn go(&mut self, s: Source) {
        let s = match s {
            Source::Browse(d) if self.set.flat && !albums::shallow(&d) => Source::Dir(d),
            s => s,
        };
        self.jump(s);
    }
    fn jump(&mut self, s: Source) {
        if s != self.source {
            self.future.clear();
            self.history.push((std::mem::replace(&mut self.source, s), self.target));
            self.reset_view();
        }
    }
    /// Cambia entre carpeta por carpeta y todo junto, sin moverse del sitio.
    fn toggle_flat(&mut self) {
        let on = !(self.set.flat || matches!(self.source, Source::Dir(_)));
        self.set.flat = on;
        self.set.save();
        self.source = match std::mem::replace(&mut self.source, Source::All) {
            Source::Browse(d) if on && !albums::shallow(&d) => Source::Dir(d),
            Source::Dir(d) if !on => Source::Browse(d),
            s => s,
        };
        self.reset_view();
    }
    /// Un paso atrás: cierra lo que esté encima (menú, ventana, visor) o vuelve al sitio anterior.
    fn back(&mut self, ctx: &Context) {
        if self.menu.take().is_some() || self.dialog.take().is_some() {
        } else if self.viewer.as_ref().map_or(false, |v| v.closing.is_none()) {
            let mut v = self.viewer.take().unwrap();
            if let Some(e) = &mut v.edit {
                e.quit();
                self.viewer = Some(v);
                ctx.request_repaint();
                return;
            }
            self.close_viewer(ctx, &mut v, ctx.input(|i| i.time));
            self.viewer = Some(v);
        } else if let Some((s, at)) = self.history.pop() {
            self.future.push(Ahead::Place(std::mem::replace(&mut self.source, s), self.target));
            self.reset_view();
            (self.scroll, self.target) = (at, at); // vuelve justo donde estaba
        }
        ctx.request_repaint();
    }
    fn forward(&mut self, ctx: &Context) {
        if self.menu.is_some() || self.dialog.is_some() || self.viewer.as_ref().map_or(false, |v| v.closing.is_none()) {
            return;
        }
        match self.future.pop() {
            Some(Ahead::Place(s, at)) => {
                self.history.push((std::mem::replace(&mut self.source, s), self.target));
                self.reset_view();
                (self.scroll, self.target) = (at, at);
            }
            Some(Ahead::File(p)) => {
                let i = self.lib.find(&p).and_then(|i| self.list.iter().position(|x| *x == i));
                let rest = std::mem::take(&mut self.future);
                match i {
                    Some(i) => self.open_at(ctx, i, None),
                    None if Path::new(&p).is_file() => self.open_files(ctx, p.clone(), vec![p]),
                    None => {}
                }
                self.future = rest;
            }
            None => {}
        }
        ctx.request_repaint();
    }
    fn reset_view(&mut self) {
        self.scroll = 0.0;
        self.target = 0.0;
        self.sel.clear();
        self.cursor = None;
        self.dirty = true;
    }

    /// Un archivo recién escrito por la propia app: entra en la galería sin esperar al vigilante.
    pub fn file_saved(&mut self, path: &str) {
        let (dir, name) = split_path(path);
        if let (Ok(m), Some(k)) = (std::fs::metadata(path), kind_of(path)) {
            let mut it = crate::scan::make_item(name, k, &m);
            crate::probe::probe(Path::new(path), name).apply(&mut it);
            self.lib.upsert(dir, it);
            self.dirty = true;
            self.touch();
        }
    }
    pub fn toast(&mut self, ctx: &Context, s: impl Into<String>, ico: &'static str) {
        self.toast = Some((s.into(), ctx.input(|i| i.time), ico));
        ctx.request_repaint();
    }

    // ------------------------------------------------------------ acciones

    fn selected(&self) -> Vec<String> {
        self.list.iter().zip(&self.lay_ids).filter(|(_, h)| self.sel.contains(h)).map(|(&i, _)| self.lib.path(i)).collect()
    }

    pub fn act(&mut self, ctx: &Context, a: Act, on: Vec<String>) {
        let n = on.len();
        let files = if n == 1 { "Archivo".to_string() } else { format!("{n} archivos") };
        match a {
            Act::Open => {
                if let Some(i) = on.first().and_then(|p| self.lib.find(p)).and_then(|i| self.list.iter().position(|x| *x == i)) {
                    self.open_at(ctx, i, None);
                }
            }
            Act::Edit | Act::Text => {
                if self.viewer.is_none() {
                    match on.first().and_then(|p| self.lib.find(p)).and_then(|i| self.list.iter().position(|x| *x == i)) {
                        Some(i) => self.open_at(ctx, i, None),
                        None => return,
                    }
                }
                if let Some(mut v) = self.viewer.take() {
                    if matches!(a, Act::Text) {
                        v.toggle_text(ctx);
                    } else {
                        self.start_edit(ctx, &mut v);
                    }
                    self.viewer = Some(v);
                }
            }
            Act::Fav => {
                let all = on.iter().all(|p| self.is_fav(p));
                for p in on {
                    if all {
                        self.set.favorites.remove(&p);
                    } else {
                        self.set.favorites.insert(p);
                    }
                }
                self.counts[3] = self.set.favorites.len();
                self.dirty |= self.source == Source::Favs;
                self.set.save();
                self.toast(ctx, if all { "Quitado de favoritos" } else { "Añadido a favoritos" }, if all { ic::HEART } else { ic::HEART_FILL });
            }
            Act::Copy => {
                if winutil::copy_files(&on) {
                    self.toast(ctx, format!("{files} en el portapapeles"), ic::COPY);
                } else {self.toast(ctx,"No se pudieron copiar los archivos",ic::WARN);}
            }
            Act::Tools=>self.tools(ctx,on),
            Act::CopyPath => {
                if winutil::text(&on.join("\r\n")) {self.toast(ctx,if n==1{"Ruta copiada"}else{"Rutas copiadas"},ic::LINK);}
                else {self.toast(ctx,"No se pudo copiar la ruta",ic::WARN);}
            }
            Act::Reveal => on.first().map(|p| winutil::reveal(p)).unwrap_or(()),
            Act::OpenWith => on.first().map(|p| winutil::open_with(p)).unwrap_or(()),
            Act::Wallpaper => {
                let ok = on.first().map_or(false, |p| winutil::wallpaper(p));
                self.toast(ctx, if ok { "Fondo de pantalla cambiado" } else { "Windows no aceptó esa imagen como fondo" }, ic::WALL);
            }
            Act::Trash => {
                if !on.is_empty() {
                    self.dialog = Some(Dialog::Trash(on));
                }
            }
            Act::HideFolder => {
                if let Some(p) = on.first() {
                    let d = if Path::new(p).is_dir() { p.clone() } else { split_path(p).0.to_string() };
                    self.toast(ctx, format!("Carpeta oculta: {d}. Se recupera en Ajustes"), ic::HIDE);
                    self.set.hidden.push(d);
                    self.set.save();
                    self.rescan();
                }
            }
            Act::GoFolder => {
                if let Some(p) = on.first() {
                    let d = split_path(p).0.to_string();
                    self.viewer = None;
                    self.go(Source::Browse(d));
                }
            }
            Act::Flat => {
                if let Some(d) = on.into_iter().next() {
                    self.go(Source::Dir(d));
                }
            }
            Act::Folders => {
                if let Some(d) = on.into_iter().next() {
                    self.jump(Source::Browse(d));
                }
            }
            Act::SelectAll => self.sel = self.lay_ids.iter().copied().collect(),
            Act::Rescan => self.rescan(),
            Act::Sort(s) => {
                self.set.sort = s;
                self.set.desc = s != 1;
                self.dirty = true;
            }
            Act::Order(d) => {
                self.set.desc = d;
                self.dirty = true;
            }
            Act::Group(g) => {
                self.set.group = g;
                self.dirty = true;
            }
            Act::Speed(s) => {
                if let Some(p) = &self.player {
                    p.speed(s as f64);
                }
            }
            Act::Slide(s) => self.set.slide_secs = s,
            Act::CopyFrame => {
                if let Some(v) = &mut self.viewer {
                    v.copy_image = true;
                }
            }
        }
    }

    pub fn open_at(&mut self, ctx: &Context, i: usize, from: Option<Rect>) {
        let paths = self.list.iter().map(|&x| self.lib.path(x)).collect();
        self.ensure_player(ctx);
        self.menu = None;
        self.future.clear();
        self.viewer = Some(Viewer::new(paths, i, from, ctx.input(|i| i.time)));
    }

    /// Abre archivos sueltos (doble clic en Windows, arrastrar y soltar). Con uno solo navega por su carpeta.
    pub fn open_files(&mut self, ctx: &Context, first: String, all: Vec<String>) {
        let first = std::fs::canonicalize(&first).ok().and_then(|p| p.to_str().map(|s| s.trim_start_matches(r"\\?\").to_string())).unwrap_or(first);
        if Path::new(&first).is_dir() {
            self.go(Source::Browse(first.trim_end_matches('\\').into()));
            return;
        }
        let mut v: Vec<String> = if all.len() > 1 {
            all
        } else {
            let (d, _) = split_path(&first);
            let mut v: Vec<String> = std::fs::read_dir(format!("{d}\\"))
                .map(|r| r.flatten().filter_map(|e| e.file_name().to_str().map(String::from)).filter(|n| kind_of(n).is_some()).map(|n| join(d, &n)).collect())
                .unwrap_or_default();
            v.sort_by_cached_key(|p| fold(p));
            v
        };
        let i = v.iter().position(|p| p.eq_ignore_ascii_case(&first)).unwrap_or_else(|| {
            v.insert(0, first);
            0
        });
        self.ensure_player(ctx);
        self.viewer = Some(Viewer::new(v, i, None, ctx.input(|i| i.time)));
    }

    // ------------------------------------------------------------ ventana

    fn frame_edges(&self, ui: &mut Ui, r: Rect) {
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false));
        if max {
            return;
        }
        use ResizeDirection::*;
        let b = 5.0;
        let Some(p) = ui.input(|i| i.pointer.hover_pos()) else { return };
        let (l, rr, t, bo) = (p.x < r.left() + b, p.x > r.right() - b, p.y < r.top() + b, p.y > r.bottom() - b);
        let (d, c) = match (l, rr, t, bo) {
            (true, _, true, _) => (NorthWest, CursorIcon::ResizeNwSe),
            (_, true, _, true) => (SouthEast, CursorIcon::ResizeNwSe),
            (_, true, true, _) => (NorthEast, CursorIcon::ResizeNeSw),
            (true, _, _, true) => (SouthWest, CursorIcon::ResizeNeSw),
            (true, ..) => (West, CursorIcon::ResizeHorizontal),
            (_, true, ..) => (East, CursorIcon::ResizeHorizontal),
            (_, _, true, _) => (North, CursorIcon::ResizeVertical),
            (_, _, _, true) => (South, CursorIcon::ResizeVertical),
            _ => return,
        };
        ui.ctx().set_cursor_icon(c);
        if ui.input(|i| i.pointer.primary_pressed()) {
            ui.ctx().send_viewport_cmd(ViewportCommand::BeginResize(d));
        }
    }

    pub fn is_full(ctx: &Context) -> bool {
        ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
    }
    /// Entra o sale de pantalla completa. Una ventana maximizada no puede tapar la barra de tareas:
    /// hay que restaurarla antes, y volver a maximizarla al salir.
    pub fn set_full(ctx: &Context, on: bool) {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        static WAS_MAX: AtomicBool = AtomicBool::new(false);
        if on == Self::is_full(ctx) {
            return;
        }
        let max = if on { ctx.input(|i| i.viewport().maximized.unwrap_or(false)) } else { WAS_MAX.load(Relaxed) };
        WAS_MAX.store(on && max, Relaxed);
        winutil::FULL.store(on, Relaxed);
        if let Some(h) = winutil::hwnd().filter(|_| max) {
            winutil::animate(h, false); // que no se vea el paso intermedio
        }
        if on && max {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
        }
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(on));
        if !on && max {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
        }
    }

    /// Botones de ventana; devuelve el borde izquierdo que ocupan.
    pub fn window_buttons(&mut self, ui: &mut Ui, th: &Theme, r: Rect) -> f32 {
        let w = 44.0;
        let fs = Self::is_full(ui.ctx());
        let max = fs || ui.input(|i| i.viewport().maximized.unwrap_or(false));
        let at = |k: f32| Rect::from_min_size(pos2(r.right() - w * k, r.top()), vec2(w, 48.0));
        let o = Btn { size: 10.0, ..Default::default() };
        if ibtn(ui, th, at(1.0), "wc", ic::CLOSE, "", Btn { danger: true, ..o }).clicked() {
            self.asked_close = true;
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        if ibtn(ui, th, at(2.0), "wx", if max { ic::RESTORE } else { ic::MAX }, "", o).clicked() {
            if fs {
                Self::set_full(ui.ctx(), false);
            } else {
                ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
            }
        }
        if ibtn(ui, th, at(3.0), "wm", ic::MIN, "", o).clicked() {
            ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        r.right() - w * 3.0
    }

    pub fn drag_area(&self, ui: &mut Ui, r: Rect, id: &str) {
        let d = ui.interact(r, ui.scope_id().with(id), Sense::click_and_drag());
        if Self::is_full(ui.ctx()) {
            if d.double_clicked() {
                Self::set_full(ui.ctx(), false);
            }
            return;
        }
        if d.drag_started_by(PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if d.double_clicked() {
            let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
        }
    }

    fn titlebar(&mut self, ui: &mut Ui, r: Rect) {
        let th = self.th;
        self.drag_area(ui, r, "drag");
        let left = self.window_buttons(ui, &th, r);
        let y = r.center().y;
        let l = Rect::from_center_size(pos2(r.left() + 25.0, y), vec2(24.0, 24.0));
        theme::logo(ui.painter(), l, &th);
        label(ui.painter(), pos2(l.right() + 10.0, y), "Liv", semi(14.5), th.text, 90.0);
        let b = |x: f32| Rect::from_center_size(pos2(x, y), vec2(34.0, 32.0));
        let x0 = r.left() + 134.0;
        if ibtn(ui, &th, b(x0), "side", ic::SIDEBAR, "Barra lateral (Ctrl+B)", Btn::default()).clicked() {
            self.set.sidebar = !self.set.sidebar;
        }
        let off = self.history.is_empty();
        if ibtn(ui, &th, b(x0 + 36.0), "back", ic::BACK, "Atrás (botón lateral del ratón, Alt+←)", Btn { off, ..Default::default() }).clicked() {
            self.back(&ui.ctx().clone());
        }
        let off = self.future.is_empty();
        if r.width() > 760.0 && ibtn(ui, &th, b(x0 + 72.0), "fwd", ic::FWD, "Adelante (botón lateral del ratón, Alt+→)", Btn { off, ..Default::default() }).clicked() {
            self.forward(&ui.ctx().clone());
        }
        // buscador
        let w = (r.width() * 0.36).clamp(180.0, 460.0);
        let s = Rect::from_center_size(pos2(r.center().x.max(x0 + if r.width() > 760.0 { 102.0 } else { 66.0 } + w / 2.0), y), vec2(w, 33.0));
        let id = Id::unique("buscar");
        let foc = ui.memory(|m| m.has_focus(id));
        let t = ui.ctx().animate_bool_with_time(id.with("f"), foc, 0.15);
        let base = if th.dark > 0.5 { Color32::from_white_alpha(14) } else { Color32::from_white_alpha(150) };
        ui.painter().rect_filled(s, 10.0, base);
        ui.painter().rect_stroke(s, 10.0, Stroke::new(1.0 + t * 0.6, th.line.lerp_to_gamma(th.accent, t)), StrokeKind::Inside);
        ui.painter().text(pos2(s.left() + 18.0, y), Align2::CENTER_CENTER, ic::SEARCH, icon(13.0), th.sub);
        let te = TextEdit::singleline(&mut self.query)
            .id(id)
            .frame(Frame::NONE)
            .font(reg(13.5))
            .text_color(th.text)
            .align(Align2::LEFT_CENTER)
            .hint_text(RichText::new("Buscar por nombre, carpeta, mes o año").color(th.sub).font(reg(13.0)));
        let tr = Rect::from_min_max(pos2(s.left() + 34.0, s.top() + 1.0), pos2(s.right() - 32.0, s.bottom() - 1.0));
        if ui.put(tr, te).changed() {
            self.reset_view();
        }
        if !self.query.is_empty() {
            let c = Rect::from_center_size(pos2(s.right() - 18.0, y), vec2(24.0, 24.0));
            if ibtn(ui, &th, c, "qx", ic::CLOSE, "", Btn { size: 9.0, ..Default::default() }).clicked() {
                self.query.clear();
                self.reset_view();
            }
        }
        if ui.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
            ui.memory_mut(|m| m.request_focus(id));
        }
        let dark = th.dark > 0.5;
        if ibtn(ui, &th, b(left - 60.0), "tema", if dark { ic::SUN } else { ic::MOON }, if dark { "Tema claro" } else { "Tema oscuro" }, Btn::default()).clicked() {
            self.set.theme = if dark { 1 } else { 2 };
            self.set.save();
        }
        if ibtn(ui, &th, b(left - 24.0), "cfg", ic::GEAR, "Ajustes", Btn::default()).clicked() {
            self.dialog = Some(Dialog::Settings);
        }
    }

    fn side_item(&mut self, ui: &mut Ui, r: Rect, ico: &str, txt: &str, count: Option<usize>, s: Source) -> Response {
        let th = self.th;
        let on = self.source == s;
        let resp = ui.interact(r, Id::unique(("lado", txt, format!("{s:?}"))), Sense::click());
        let t = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
        let a = ui.ctx().animate_bool_with_time(resp.id.with("a"), on, 0.18);
        let p = ui.painter();
        let sel = if th.dark > 0.5 { th.soft } else { Color32::from_white_alpha(215) };
        p.rect_filled(r, 9.0, th.hover.gamma_multiply(t * (1.0 - a)));
        p.rect_filled(r, 9.0, sel.gamma_multiply(a));
        if a > 0.0 {
            let h = 16.0 * a;
            p.rect_filled(Rect::from_center_size(pos2(r.left() + 3.5, r.center().y), vec2(3.0, h)), 1.5, th.accent);
        }
        p.text(pos2(r.left() + 23.0, r.center().y), Align2::CENTER_CENTER, ico, icon(15.0), th.sub.lerp_to_gamma(th.accent, a.max(t * 0.6)));
        let cw = if let Some(c) = count {
            p.text(pos2(r.right() - 10.0, r.center().y), Align2::RIGHT_CENTER, miles(c), reg(11.5), th.sub).width() + 14.0
        } else {
            0.0
        };
        label(p, pos2(r.left() + 42.0, r.center().y), txt, if on { semi(13.5) } else { reg(13.5) }, th.text, r.width() - 52.0 - cw);
        if resp.clicked() {
            self.go(s);
        }
        resp
    }

    fn sidebar(&mut self, ui: &mut Ui, r: Rect) {
        let th = self.th;
        let mut ds: Vec<_> = self.drive_counts.iter().map(|(a, b)| (*a, *b)).collect();
        ds.sort_unstable();
        // en ventanas bajas las filas se aprietan un poco; si ni así caben, la barra se desplaza
        let need = 12.0 + 8.0 * 36.0 + 3.0 * 38.0 + (4 + ds.len()) as f32 * 34.0;
        let area = Rect::from_min_max(r.min, pos2(r.right(), r.bottom() - 34.0));
        let k = (area.height() / need).clamp(0.86, 1.0);
        let over = (need * k - area.height()).max(0.0);
        if ui.rect_contains_pointer(area) && over > 0.0 {
            self.side_scroll -= Self::wheel(ui).0 * 60.0;
        }
        self.side_scroll = self.side_scroll.clamp(0.0, over);
        let sc = ui.ctx().animate_value_with_time(Id::unique("lado-y"), self.side_scroll, 0.12);
        let whole = ui;
        let mut inner = whole.new_child(UiBuilder::new().id_salt("lado-filas").max_rect(area));
        inner.set_clip_rect(area.intersect(whole.clip_rect()));
        let ui = &mut inner;
        let mut y = r.top() + 6.0 - sc;
        let mut row = |h: f32| {
            let q = Rect::from_min_size(pos2(r.left() + 10.0, y), vec2(r.width() - 18.0, h * k));
            y += (h + 2.0) * k;
            q
        };
        let sec = |ui: &mut Ui, q: Rect, s: &str| {
            ui.painter().hline(q.x_range().shrink(8.0), q.top() + 5.0, Stroke::new(1.0, th.line));
            label(ui.painter(), pos2(q.left() + 12.0, q.bottom() - 10.0), s, semi(11.5), th.sub, 200.0);
        };
        let c = self.counts;
        self.side_item(ui, row(34.0), ic::ALL, "Todo", Some(c[0]), Source::All);
        self.side_item(ui, row(34.0), ic::PHOTOS, "Fotos", Some(c[1]), Source::Photos);
        self.side_item(ui, row(34.0), ic::VIDEO, "Videos", Some(c[2]), Source::Videos);
        self.side_item(ui, row(34.0), ic::HEART, "Favoritos", Some(c[3]), Source::Favs);
        self.side_item(ui, row(34.0), ic::CLOCK, "Últimos 30 días", None, Source::Recent);
        let q = row(36.0);
        sec(ui, q, "Explorar");
        self.side_item(ui, row(34.0), ic::CALENDAR, "Momentos", None, Source::Moments);
        self.side_item(ui, row(34.0), ic::ALBUM, "Álbumes", None, Source::Albums);
        self.side_item(ui, row(34.0), ic::FOLDER, "Carpetas", None, Source::Browse(String::new()));
        let q = row(36.0);
        sec(ui, q, "Accesos");
        let home = std::env::var("USERPROFILE").unwrap_or_default();
        for (ico, n, d) in [(ic::DESKTOP, "Escritorio", "Desktop"), (ic::DOWNLOAD, "Descargas", "Downloads"), (ic::PHOTOS, "Imágenes", "Pictures"), (ic::VIDEO, "Mis videos", "Videos")] {
            let q = row(32.0);
            self.side_item(ui, q, ico, n, None, Source::Browse(format!("{home}\\{d}")));
        }
        let q = row(36.0);
        sec(ui, q, "Discos");
        for (d, n) in ds {
            let q = row(32.0);
            self.side_item(ui, q, ic::DISK, &scan::drive_name(d), Some(n), Source::Browse(format!("{d}:")));
        }
        let ui = whole;
        if over > 0.0 {
            let h = area.height() * area.height() / (area.height() + over);
            let t = area.top() + (area.height() - h) * sc / over;
            ui.painter().rect_filled(Rect::from_min_size(pos2(r.right() - 5.0, t), vec2(3.0, h)), 1.5, th.sub.gamma_multiply(0.35));
        }
        // estado
        let run = self.scanner.running.load(std::sync::atomic::Ordering::Relaxed);
        let pend = self.thumbs.pending();
        if run || pend > 0 {
            let s = if run { format!("Explorando… {}", miles(self.scanner.found.load(std::sync::atomic::Ordering::Relaxed))) } else { format!("Miniaturas: {pend}") };
            let p = ui.painter();
            let c = pos2(r.left() + 26.0, r.bottom() - 20.0);
            spinner(p, c, 6.0, th.accent, ui.input(|i| i.time));
            label(p, pos2(c.x + 16.0, c.y), &s, reg(12.0), th.sub, r.width() - 60.0);
            ui.ctx().request_repaint_after_secs(0.033);
        }
    }

    // ------------------------------------------------------------ contenido

    fn title(&self) -> String {
        match &self.source {
            Source::All => "Todo".into(),
            Source::Photos => "Fotos".into(),
            Source::Videos => "Videos".into(),
            Source::Favs => "Favoritos".into(),
            Source::Recent => "Últimos 30 días".into(),
            Source::Moments => "Momentos".into(),
            Source::Browse(d) if d.is_empty() => "Carpetas".into(),
            Source::Month(y, m) => format!("{} {y}", cap(MESES[*m as usize - 1])),
            Source::Albums => "Álbumes".into(),
            Source::Smart(k) => SMART[*k as usize].0.into(),
            Source::Dir(d) | Source::Browse(d) => {
                albums::dir_name(d)
            }
        }
    }

    fn header(&mut self, ui: &mut Ui, r: Rect) {
        let th = self.th;
        let y = r.center().y;
        if self.sel.len() >= self.many() {
            let on = self.selected();
            let bytes: u64 = on.iter().filter_map(|p| self.lib.find(p)).map(|i| self.lib.items[i as usize].size).sum();
            let x = Rect::from_center_size(pos2(r.left() + 14.0, y), vec2(30.0, 30.0));
            if ibtn(ui, &th, x, "selx", ic::CLOSE, "Quitar selección (Esc)", Btn { size: 11.0, ..Default::default() }).clicked() {
                self.sel.clear();
                return;
            }
            let s = format!("{} {} · {}", miles(on.len()), if on.len() == 1 { "seleccionado" } else { "seleccionados" }, tamano(bytes));
            label(ui.painter(), pos2(r.left() + 40.0, y), &s, semi(15.0), th.text, 260.0);
            let mut x = r.right();
            for (id, ico, tip, act) in [
                ("sd", ic::TRASH, "Enviar a la papelera (Supr)", Act::Trash),
                ("sr", ic::FOLDER_OPEN, "Mostrar en el Explorador", Act::Reveal),
                ("sp", ic::LINK, "Copiar ruta", Act::CopyPath),
                ("sc", ic::COPY, "Copiar (Ctrl+C)", Act::Copy),
                ("sf", ic::HEART, "Favorito", Act::Fav),
            ] {
                x -= 36.0;
                if ibtn(ui, &th, Rect::from_min_size(pos2(x, y - 16.0), vec2(34.0, 32.0)), id, ico, tip, Btn::default()).clicked() {
                    self.act(ui.ctx(), act, on.clone());
                }
            }
            return;
        }
        let only_cards = self.only_cards();
        // controles de la derecha, según el espacio
        let mut x = r.right();
        let mut put = |w: f32| {
            x -= w;
            let q = Rect::from_min_size(pos2(x, y - 16.0), vec2(w, 32.0));
            x -= 6.0;
            q
        };
        if !only_cards {
            let q = put(34.0);
            if ibtn(ui, &th, q, "inf", ic::INFO, "Detalles (I)", Btn { active: self.set.info, ..Default::default() }).clicked() {
                self.set.info = !self.set.info;
            }
        }
        // ordenar y agrupar dicen siempre lo que está puesto
        const SORTS: [&str; 5] = ["Fecha", "Nombre", "Tamaño", "Duración", "Resolución"];
        const GROUPS: [&str; 7] = ["Mes", "Día", "Año", "Carpeta", "Sin grupos", "Formato", "Disco"];
        let wide = r.width() > 820.0;
        let width = |ui: &Ui, s: &str| ui.painter().layout_no_wrap(s.into(), semi(12.5), th.text).size().x + 46.0;
        if !only_cards {
            let txt = GROUPS[self.set.group.min(6) as usize];
            let q = put(if wide { width(ui, txt) } else { 34.0 });
            let hit = if wide { tbtn(ui, &th, q.min, 32.0, "agr", ic::GROUP, txt, Btn::default()).0 } else { ibtn(ui, &th, q, "agr", ic::GROUP, "Agrupar", Btn::default()) };
            if hit.on_hover_text("Agrupar por…").clicked() {
                let v = [0usize, 1, 2, 3, 6, 5, 4].iter().map(|&i| MenuItem { on: self.set.group == i as u8, ..mi([ic::CALENDAR, ic::CALENDAR, ic::CALENDAR, ic::FOLDER, ic::ALL, ic::PHOTOS, ic::DISK][i], if i == 4 { "Sin grupos".to_string() } else { format!("Agrupar por {}", GROUPS[i].to_lowercase()) }, "", Act::Group(i as u8)) }).collect();
                self.open_menu(ui.ctx(), pos2(q.right() - 200.0, q.bottom() + 6.0), v, vec![]);
            }
        }
        {
            let s = self.set.sort.min(4) as usize;
            let txt = if only_cards && s > 2 { "Cantidad" } else { SORTS[s] };
            let ico = if self.set.desc { ic::DOWN } else { ic::UP };
            let q = put(if wide { width(ui, txt) } else { 34.0 });
            let hit = if wide { tbtn(ui, &th, q.min, 32.0, "ord", ico, txt, Btn::default()).0 } else { ibtn(ui, &th, q, "ord", ic::SORT, "Ordenar", Btn::default()) };
            if hit.on_hover_text("Ordenar por…").clicked() {
                let names: &[&str] = if matches!(self.source, Source::Moments) { &SORTS[..1] } else if only_cards { &["Fecha", "Nombre", "Tamaño", "Cantidad"] } else { &SORTS };
                let mut v: Vec<MenuItem> = names.iter().enumerate().map(|(i, n)| MenuItem { on: s == i || (only_cards && s > 2 && i == 3), ..mi(ic::SORT, format!("Ordenar por {}", n.to_lowercase()), "", Act::Sort(i as u8)) }).collect();
                v.push(sep());
                let (a, b) = match s {
                    0 => ("Más reciente primero", "Más antiguo primero"),
                    1 => ("De la Z a la A", "De la A a la Z"),
                    _ => ("Mayor primero", "Menor primero"),
                };
                v.push(MenuItem { on: self.set.desc, ..mi(ic::DOWN, a, "", Act::Order(true)) });
                v.push(MenuItem { on: !self.set.desc, ..mi(ic::UP, b, "", Act::Order(false)) });
                self.open_menu(ui.ctx(), pos2(q.right() - 210.0, q.bottom() + 6.0), v, vec![]);
            }
        }
        // sin subcarpetas: se eligen las primeras carpetas y dentro sale todo junto
        if matches!(self.source, Source::Albums | Source::Browse(_) | Source::Dir(_)) {
            let on = self.set.flat || matches!(self.source, Source::Dir(_));
            let tip = if on { "Volver a ver carpeta por carpeta (J)" } else { "Todo junto: al entrar en una carpeta se ve todo lo que tiene, sin subcarpetas (J)" };
            let q = put(if wide { width(ui, "Todo junto") } else { 34.0 });
            let hit = if wide { tbtn(ui, &th, q.min, 32.0, "junto", ic::FLAT, "Todo junto", Btn { active: on, ..Default::default() }).0 } else { ibtn(ui, &th, q, "junto", ic::FLAT, tip, Btn { active: on, ..Default::default() }) };
            if (if wide { hit.on_hover_text(tip) } else { hit }).clicked() {
                self.toggle_flat();
            }
        }
        // qué se muestra
        if r.width() > 640.0 && !matches!(self.source, Source::Photos | Source::Videos) {
            let q = put(108.0);
            if let Some(i) = segments(ui, &th, q, Id::unique("que"), &[ic::ALL, ic::PHOTOS, ic::VIDEO], self.only as usize, icon(14.0), &["Fotos y videos", "Sólo fotos", "Sólo videos"]) {
                self.only = i as u8;
                self.reset_view();
            }
        }
        if !only_cards {
            let q = put(144.0);
            let tips = ["Mosaico: fotos completas en filas", "Columnas: fotos completas en columnas", "Cuadrícula: recortadas en cuadrado","Mosaico uniforme: encajar sin recortar"];
            if let Some(i) = segments(ui, &th, q, Id::unique("modo"), &["", "", "", ""], self.set.layout as usize, icon(14.0), &tips) {
                self.set.layout = i as u8;
            }
            // dibujitos de cada acomodo
            for (i, cells) in [
                &[(0.0, 0.0, 9.0, 6.0), (10.5, 0.0, 4.5, 6.0), (0.0, 7.5, 4.5, 6.0), (6.0, 7.5, 9.0, 6.0)][..],
                &[(0.0, 0.0, 6.7, 8.0), (0.0, 9.5, 6.7, 4.0), (8.2, 0.0, 6.7, 4.0), (8.2, 5.5, 6.7, 8.0)][..],
                &[(0.6, 0.0, 6.0, 6.0), (8.2, 0.0, 6.0, 6.0), (0.6, 7.6, 6.0, 6.0), (8.2, 7.6, 6.0, 6.0)][..],
                &[(0.0,0.0,15.0,13.0),(2.5,3.5,10.0,6.0)][..],
            ]
            .iter()
            .enumerate()
            {
                let o = pos2(q.left() + 36.0 * i as f32 + 10.5, q.center().y - 6.8);
                let c = if i == self.set.layout as usize { th.accent } else { th.sub };
                for (x, y, w, h) in cells.iter() {
                    ui.painter().rect_stroke(Rect::from_min_size(o + vec2(*x, *y), vec2(*w, *h)), 1.5, Stroke::new(1.2, c), StrokeKind::Inside);
                }
            }
        }
        {
            if r.width() > 760.0 {
                let q = put(118.0);
                ui.painter().text(pos2(q.left() + 6.0, y), Align2::CENTER_CENTER, ic::PHOTOS, icon(10.0), th.sub);
                ui.painter().text(pos2(q.right() - 8.0, y), Align2::CENTER_CENTER, ic::PHOTOS, icon(15.0), th.sub);
                let s = Rect::from_min_max(pos2(q.left() + 20.0, q.top()), pos2(q.right() - 26.0, q.bottom()));
                slider(ui, &th, s, Id::unique("tam"), &mut self.set.tile, 90.0, 420.0, 210.0).on_hover_text("Tamaño (Ctrl + rueda)");
            }
        }
        let w = x - r.left();
        let s = {
            let (n, k) = (self.list.len(), self.cards.len());
            let one = |n: usize, a: &str, b: &str| format!("{} {}", miles(n), if n == 1 { a } else { b });
            match &self.source {
                Source::Moments => one(k, "mes", "meses"),
                Source::Albums => one(k, "álbum", "álbumes"),
                Source::Browse(d) if d.is_empty() => String::new(),
                Source::Browse(_) if k > 0 && n > 0 => format!("{} · {}", one(k, "carpeta", "carpetas"), one(n, "archivo", "archivos")),
                Source::Browse(_) if k > 0 => one(k, "carpeta", "carpetas"),
                _ => one(n, "elemento", "elementos"),
            }
        };
        let sw = ui.painter().layout_no_wrap(s.clone(), reg(12.5), th.sub).size().x;
        let at = pos2(r.left() + 4.0, y);
        let t = match &self.source {
            Source::Browse(d) | Source::Dir(d) if !d.is_empty() => self.crumbs(ui, at, (w - sw - 30.0).max(120.0)),
            _ => label(ui.painter(), at, &self.title(), semi(21.0), th.text, w * 0.7),
        };
        label(ui.painter(), pos2(r.left() + t + 16.0, y + 3.0), &s, reg(12.5), th.sub, (w - t - 20.0).max(4.0));
    }

    pub fn open_menu(&mut self, ctx: &Context, pos: Pos2, items: Vec<MenuItem>, on: Vec<String>) {
        self.menu = Some(Menu { pos, items, born: ctx.input(|i| i.time), on, up: false });
    }

    fn wheel(ui: &Ui) -> (f32, bool) {
        ui.input(|i| {
            let mut d = 0.0;
            for e in &i.events {
                if let Event::MouseWheel { unit, delta, .. } = e {
                    d += delta.y * if *unit == MouseWheelUnit::Point { 1.0 / 50.0 } else if *unit == MouseWheelUnit::Page { 6.0 } else { 1.0 };
                }
            }
            (d, i.modifiers.command)
        })
    }

    fn grid(&mut self, ui: &mut Ui, r: Rect, live: bool) {
        let th = self.th;
        let ctx = ui.ctx().clone();
        let bar = 58.0;
        let area = Rect::from_min_max(r.min, pos2(r.right() - bar, r.bottom()));
        self.do_layout(area.width());
        let max = (self.lay.height - r.height() + 24.0).max(0.0);
        // el margen izquierdo también cuenta: es el sitio más cómodo para empezar un recuadro
        let resp = ui.interact(Rect::from_min_max(area.min - vec2(15.0, 0.0), area.max), Id::unique("rejilla"), Sense::click_and_drag());
        let ptr = ui.input(|i| i.pointer.hover_pos()).filter(|p| live && r.contains(*p) && ctx.layer_id_at(*p).map_or(true, |l| l == ui.layer_id()));
        let blocked = self.menu.is_some() || self.dialog.is_some();
        if ptr.is_some() && !blocked {
            let (d, ctrl) = Self::wheel(ui);
            if d != 0.0 && ctrl {
                self.set.tile = (self.set.tile * 1.12f32.powf(d)).clamp(90.0, 420.0);
            } else if d != 0.0 {
                self.target -= d * 130.0;
            }
        }
        if live && !blocked {
            self.grid_keys(ui, r);
        }
        self.target = self.target.clamp(0.0, max);
        let dt = ui.input(|i| i.stable_dt).min(0.05);
        let diff = self.target - self.scroll;
        if diff.abs() > 0.4 {
            let old = self.scroll;
            self.scroll += diff * (1.0 - (-dt * 15.0).exp());
            if self.scroll == old {
                self.scroll = self.target; // ya no hay precisión para acercarse más
            }
            ctx.request_repaint();
        } else {
            self.scroll = self.target;
        }
        self.scroll = self.scroll.clamp(0.0, max);

        let clip = ui.painter().with_clip_rect(r);
        let org = area.min.to_vec2() - vec2(0.0, self.scroll);
        let at = |t: Rect| t.translate(org);
        let hovered = ptr
            .filter(|p| area.contains(*p) && self.band.is_none() && !blocked)
            .and_then(|p| self.lay.visible(self.scroll, self.scroll + r.height()).find(|&i| at(self.lay.tiles[i]).contains(p)));
        let now = ui.input(|i| i.time);
        match (hovered, self.hover) {
            (Some(h), Some((o, _))) if h == o => {}
            (Some(h), _) => self.hover = Some((h, now)),
            (None, _) => self.hover = None,
        }

        // peticiones: lo visible primero, luego lo que viene
        let (h, s) = (r.height(), self.scroll);
        let mut order: Vec<usize> = self.lay.visible(s, s + h).collect();
        if (self.target - s).abs() < h * 3.0 {
            order.extend(self.lay.visible(s + h, s + h * 2.2).filter(|i| self.lay.tiles[*i].top() > s + h));
            order.extend(self.lay.visible(s - h * 0.8, s).filter(|i| self.lay.tiles[*i].bottom() < s));
        }
        if self.viewer.is_none() {
            let lib = &self.lib;
            let reqs: Vec<(u64, Box<dyn FnOnce() -> (String, bool)>)> = self
                .card_covers(s - 80.0, s + h * 1.6)
                .into_iter()
                .chain(order.iter().map(|&n| self.list[n]))
                .filter(|&i| !lib.items[i as usize].cloud)
                .map(|i| {
                    let (p, v) = (lib.path(i), lib.items[i as usize].kind == Kind::Video);
                    (lib.key(i), Box::new(move || (p, v)) as Box<dyn FnOnce() -> (String, bool)>)
                })
                .collect();
            self.thumbs.want(reqs.into_iter());
            // las medidas se piden con más antelación que las miniaturas, para que al llegar ya esté todo en su sitio
            let lib = &self.lib;
            let far = (s + h * 5.0, (s - h * 2.0).max(0.0));
            let ids = order.iter().copied().chain(self.lay.visible(s + h, far.0)).chain(self.lay.visible(far.1, s));
            let ids = ids.filter(|&n| { let it = &lib.items[self.list[n] as usize]; it.w == 0 && !it.probed && !it.cloud }).map(|n| (self.lay_ids[n], self.list[n]));
            self.near.want(ids, |i| (lib.path(i), lib.items[i as usize].kind == Kind::Video));
        }

        // cabeceras
        for hd in &self.lay.heads {
            let y = area.top() + hd.y - self.scroll;
            if y > r.bottom() {
                break;
            }
            if y + layout::HEAD_H > r.top() {
                let w = label(&clip, pos2(area.left() + 4.0, y + 26.0), &hd.label, semi(15.5), th.text, area.width() - 120.0);
                label(&clip, pos2(area.left() + w + 16.0, y + 27.5), &miles(hd.end - hd.start), reg(12.0), th.sub, 90.0);
            }
        }

        // miniaturas
        let vis: Vec<usize> = self.lay.visible(self.scroll, self.scroll + r.height()).collect();
        let skip = self.viewer.as_ref().and_then(|v| v.flying());
        let mut busy = false;
        for n in vis {
            let i = self.list[n];
            let q = at(self.lay.tiles[n]);
            let id = self.lay_ids[n];
            let it = &self.lib.items[i as usize];
            let sel = self.sel.contains(&id);
            let hot = hovered == Some(n);
            let st = ctx.animate_bool_with_time(Id::unique(("s", id)), sel, 0.12);
            let ht = ctx.animate_bool_with_time(Id::unique(("h", id)), hot, 0.14);
            let q2 = q.shrink(st * (q.width() * 0.05).min(9.0));
            let rad = CornerRadius::same(8);
            let slot = self.thumbs.get(self.lib.key(i));
            if skip.is_some() && skip == Some(id) {
                clip.rect_filled(q2, rad, th.card);
                continue;
            }
            let fade = slot.map_or(0.0, |s| ((now - s.born) / 0.18).clamp(0.0, 1.0) as f32);
            if fade < 1.0 {
                busy |= slot.is_some();
                clip.rect_filled(q2, rad, th.card);
            }
            match slot.and_then(|s| s.tex.as_ref()) {
                Some(t) => {
                    let [tw, tht] = t.resolution();
                    let (target,uv)=tile_fit(q2,tw as f32/tht as f32,self.set.layout,ht);
                    clip.rect_filled(q2,rad,th.card);
                    clip.add(RectShape::filled(target, if self.set.layout==2{rad}else{CornerRadius::ZERO}, Color32::WHITE.gamma_multiply(fade)).with_texture(t.id(),uv));
                }
                None if slot.is_some() || it.cloud => {
                    let e = if it.cloud { "Sólo en la nube".to_string() } else { ext_of(&it.name).to_uppercase() };
                    clip.text(q2.center() - vec2(0.0, 9.0), Align2::CENTER_CENTER, if it.kind == Kind::Video { ic::VIDEO } else { ic::PHOTOS }, icon(20.0), th.sub);
                    clip.text(q2.center() + vec2(0.0, 13.0), Align2::CENTER_CENTER, e, semi(11.0), th.sub);
                }
                None => {}
            }
            // vista previa animada del video bajo el puntero
            if hot && it.kind == Kind::Video && !it.cloud {
                let t = self.hover.map_or(0.0, |h| now - h.1);
                if t > 0.35 {
                    let step = ((t - 0.35) / 0.55) as usize;
                    let k = 0.05 + 0.9 * (step % 14) as f64 / 14.0;
                    let path = self.lib.path(i);
                    if let Some(tex) = self.preview.frame(&ctx, &path, k, true) {
                        let [a, b] = tex.resolution();
                        let (target,uv)=tile_fit(q2,a as f32/b as f32,self.set.layout,0.0);
                        clip.rect_filled(q2,rad,th.card);
                        clip.add(RectShape::filled(target, if self.set.layout==2{rad}else{CornerRadius::ZERO}, Color32::WHITE).with_texture(tex.id(),uv));
                    }
                    let pr = Rect::from_min_size(pos2(q2.left() + 8.0, q2.bottom() - 7.0), vec2((q2.width() - 16.0) * k as f32, 3.0));
                    clip.rect_filled(pr, 1.5, Color32::WHITE);
                }
                ctx.request_repaint_after_secs(0.05);
            }
            if ht > 0.0 && q2.height() > 70.0 && q2.width() > 70.0 {
                let g = Rect::from_min_max(pos2(q2.left(), q2.bottom() - 54.0), q2.max);
                let mut m = Mesh::default();
                let (c0, c1) = (Color32::TRANSPARENT, Color32::from_black_alpha((170.0 * ht) as u8));
                let k = 8.0;
                for (p, c) in [(g.left_top(), c0), (g.right_top(), c0), (pos2(g.right(), g.bottom() - k), c1), (pos2(g.right() - k * 0.3, g.bottom() - k * 0.3), c1), (pos2(g.right() - k, g.bottom()), c1), (pos2(g.left() + k, g.bottom()), c1), (pos2(g.left() + k * 0.3, g.bottom() - k * 0.3), c1), (pos2(g.left(), g.bottom() - k), c1)] {
                    m.colored_vertex(p, c);
                }
                (1..7).for_each(|j| m.add_triangle(0, j, j + 1));
                clip.add(Shape::mesh(m));
                label(&clip, pos2(q2.left() + 10.0, q2.bottom() - 17.0), &it.name, semi(12.0), Color32::WHITE.gamma_multiply(ht), q2.width() - if it.dur > 0.0 { 74.0 } else { 20.0 });
            }
            if it.kind == Kind::Video && q2.width() > 60.0 {
                let s = if it.dur > 0.0 { duracion(it.dur as f64) } else { String::new() };
                let g = clip.layout_no_wrap(s, semi(11.0), Color32::WHITE);
                let w = g.size().x + if it.dur > 0.0 { 27.0 } else { 22.0 };
                let b = Rect::from_min_size(pos2(q2.right() - w - 7.0, q2.bottom() - 27.0), vec2(w, 20.0));
                clip.rect_filled(b, 10.0, Color32::from_black_alpha(150));
                clip.text(pos2(b.left() + 11.5, b.center().y), Align2::CENTER_CENTER, ic::PLAY_FILL, icon(8.5), Color32::WHITE);
                clip.galley(pos2(b.left() + 20.0, b.center().y - g.size().y / 2.0), g, Color32::WHITE);
            }
            if self.set.favorites.len() > 0 && self.set.favorites.contains(&self.lib.path(i)) {
                let c = pos2(q2.right() - 17.0, q2.top() + 17.0);
                clip.circle_filled(c, 11.0, Color32::from_black_alpha(110));
                clip.text(c, Align2::CENTER_CENTER, ic::HEART_FILL, icon(11.0), rgbc(0xf0a6ff));
            }
            let chk = ht.max(st).max(if self.sel.len() < self.many() { 0.0 } else { 0.75 });
            if chk > 0.0 {
                let c = pos2(q2.left() + 18.0, q2.top() + 18.0);
                clip.circle_filled(c, 10.0, Color32::from_black_alpha((90.0 * chk) as u8).lerp_to_gamma(th.accent, st));
                clip.circle_stroke(c, 10.0, Stroke::new(1.6, Color32::WHITE.gamma_multiply(chk)));
                if st > 0.0 {
                    clip.text(c, Align2::CENTER_CENTER, ic::CHECK, icon(10.5 * st), th.on_accent);
                }
            }
            if st > 0.0 {
                clip.rect_stroke(q2, rad, Stroke::new(3.0 * st, th.accent), StrokeKind::Outside);
            } else if self.cursor == Some(n) && (self.kb || self.menu.is_some()) {
                clip.rect_stroke(q2, rad, Stroke::new(2.0, th.accent), StrokeKind::Outside);
            }
        }
        if busy {
            ctx.request_repaint();
        }

        if self.list.is_empty() && self.cards.is_empty() {
            self.empty(ui, r);
        }
        if !self.cards.is_empty() {
            self.draw_cards(ui, &clip, r, org, live && !blocked);
        }

        // ratón
        let mods = ui.input(|i| i.modifiers);
        let down = ui.input(|i| i.pointer.press_origin());
        let tile_at = |s: &Self, p: Pos2| s.lay.visible(s.scroll, s.scroll + r.height()).find(|&i| at(s.lay.tiles[i]).contains(p));
        // Como en el Explorador: se elige al pulsar, el doble clic abre, arrastrar una miniatura se la lleva
        // y arrastrar desde un hueco dibuja un recuadro
        let pressed = |b| resp.contains_pointer() && !blocked && live && ui.input(|i| i.pointer.button_pressed(b));
        let one = self.set.one_click;
        let on_box = |s: &Self, n: usize, p: Pos2| {
            let q = at(s.lay.tiles[n]);
            p.x < q.left() + 34.0 && p.y < q.top() + 34.0
        };
        if pressed(PointerButton::Primary) {
            ui.memory_mut(|m| m.stop_text_input());
            self.release = None;
            self.grab = None;
            self.kb = false;
            match down.and_then(|p| Some((tile_at(self, p)?, p))) {
                Some((n, p)) => {
                    // en el circulito ya se elige al pulsar
                    self.grab = Some(Grab { n, button: PointerButton::Primary, at: p, since: now, held: !one || on_box(self, n, p) || mods.any() });
                    let id = self.lay_ids[n];
                    let had = self.sel.contains(&id);
                    if mods.shift {
                        self.pick_range(n, mods.command);
                    } else {
                        if mods.command || on_box(self, n, p) {
                            if had {
                                self.release = Some((n, false)); // se quita al soltar: quizá se la quiera llevar
                            } else {
                                self.sel.insert(id);
                            }
                        } else if !one {
                            if had {
                                self.release = Some((n, true));
                            } else {
                                self.pick_only(n);
                            }
                        }
                        self.anchor = n;
                    }
                    self.cursor = Some(n);
                }
                None if !mods.shift && !mods.command => {
                    self.sel.clear();
                    self.cursor = None;
                }
                None => {}
            }
        }
        if pressed(PointerButton::Secondary) {
            self.kb = false;
            match down.and_then(|p| tile_at(self, p)) {
                Some(n) => {
                    if !one && !self.sel.contains(&self.lay_ids[n]) {
                        self.pick_only(n);
                    }
                    self.cursor = Some(n);
                    self.grab = down.map(|at| Grab { n, button: PointerButton::Secondary, at, since: now, held: true });
                }
                None => self.sel.clear(),
            }
        }
        let mut held = false;
        if let Some(mut g) = self.grab.take().filter(|g| g.n < self.lay_ids.len()) {
            let far = ui.input(|i| i.pointer.latest_pos()).map_or(false, |p| p.distance(g.at) > 6.0);
            let on = ui.input(|i| i.pointer.button_down(g.button));
            if on && far && !blocked {
                self.release = None;
                let all = self.sel.contains(&self.lay_ids[g.n]);
                let on = if all { self.selected() } else { vec![self.lib.path(self.list[g.n])] };
                self.carry = Some((on, self.lib.key(self.list[g.n]), 1, g.button));
                ctx.request_repaint();
            } else {
                let id = self.lay_ids[g.n];
                if !g.held && now - g.since >= HOLD {
                    g.held = true;
                    if !self.sel.insert(id) {
                        self.release = Some((g.n, false));
                    }
                    self.anchor = g.n;
                    ctx.request_repaint();
                } else if !g.held {
                    ctx.request_repaint_after_secs((HOLD - (now - g.since)).max(0.005) as f32);
                }
                held = g.held && one;
                if on {
                    self.grab = Some(g);
                } else if held && !resp.clicked() {
                    // egui no llama clic a uno muy largo, pero al soltar también se quita
                    if let Some((n, false)) = self.release.take() {
                        self.sel.remove(&self.lay_ids[n]);
                    }
                }
            }
        }
        if resp.clicked() && !blocked {
            let hit = resp.interact_pointer_pos().and_then(|p| Some((tile_at(self, p)?, p)));
            if let Some((n, only)) = self.release.take().filter(|r| hit.map_or(false, |h| h.0 == r.0)) {
                if only {
                    self.pick_only(n);
                } else {
                    self.sel.remove(&self.lay_ids[n]);
                }
            }
            if let Some((n, p)) = hit.filter(|h| !mods.shift && !mods.command && !on_box(self, h.0, h.1)) {
                if if one { !held } else { resp.double_clicked() } {
                    if one {
                        self.cursor = Some(n);
                    } else {
                        self.pick_only(n);
                    }
                    self.open_at(&ctx, n, Some(at(self.lay.tiles[n])));
                }
                let _ = p;
            }
        }
        if resp.secondary_clicked() && !blocked {
            let pos = resp.interact_pointer_pos().unwrap_or_default();
            if let Some(n) = tile_at(self, pos) {
                let on = if self.sel.contains(&self.lay_ids[n]) { self.selected() } else { vec![self.lib.path(self.list[n])] };
                self.cursor = Some(n);
                self.media_menu(&ctx, pos, on, true);
            } else if !self.list.is_empty() {
                self.empty_menu(&ctx, pos);
            }
        }
        if resp.drag_started_by(PointerButton::Primary) && !blocked && down.map_or(false, |p| tile_at(self, p).is_none()) {
            self.band = down.map(|p| p - org);
            self.base = if mods.command || mods.shift { self.sel.clone() } else { Default::default() };
            self.flip = mods.command;
        }
        if let (Some(a), Some(p)) = (self.band, ui.input(|i| i.pointer.latest_pos())) {
            let b = p - org;
            let q = Rect::from_two_pos(a, b);
            self.sel = self.base.clone();
            for n in self.lay.visible(q.top(), q.bottom()) {
                if self.lay.tiles[n].intersects(q) {
                    let id = self.lay_ids[n];
                    if !(self.flip && self.sel.remove(&id)) {
                        self.sel.insert(id);
                    }
                }
            }
            let wide = ui.painter().with_clip_rect(Rect::from_min_max(r.min - vec2(15.0, 0.0), r.max));
            wide.rect(at(q), 4.0, th.accent.gamma_multiply(0.18), Stroke::new(1.2, th.accent), StrokeKind::Inside);
            if !ui.input(|i| i.pointer.any_down()) {
                self.band = None;
            } else if ui.input(|i| i.key_pressed(Key::Escape)) {
                self.sel = std::mem::take(&mut self.base);
                self.band = None;
            }
        }
        // cerca del borde, la galería avanza sola
        if let Some(p) = ui.input(|i| i.pointer.latest_pos()).filter(|_| self.band.is_some()) {
            let edge = if p.y < r.top() + 30.0 { p.y - r.top() - 30.0 } else if p.y > r.bottom() - 30.0 { p.y - r.bottom() + 30.0 } else { 0.0 };
            if edge != 0.0 {
                self.target += edge.clamp(-60.0, 60.0) * dt * 22.0;
                ctx.request_repaint();
            }
        }
        self.timeline(ui, Rect::from_min_max(pos2(area.right(), r.top()), r.max), max, r.height());
    }

    /// Al volver del visor queda elegido lo último que se vio, no lo primero que se abrió.
    pub fn pick_path(&mut self, p: &str) {
        let n = self.lib.find(p).and_then(|i| self.list.iter().position(|x| *x == i));
        match n.filter(|n| *n < self.lay_ids.len()) {
            // si un clic abre, volver no debe dejar nada marcado
            Some(n) if self.set.one_click => self.cursor = Some(n),
            Some(n) => self.pick_only(n),
            None => self.sel.clear(),
        }
    }
    /// Cuántas elegidas hacen falta para mostrar las casillas y las acciones.
    fn many(&self) -> usize {
        if self.set.one_click { 1 } else { 2 }
    }
    fn pick_only(&mut self, n: usize) {
        self.sel.clear();
        self.sel.insert(self.lay_ids[n]);
        self.anchor = n;
        self.cursor = Some(n);
    }
    /// Del último elegido hasta `n`; con `add`, sin soltar lo demás.
    fn pick_range(&mut self, n: usize, add: bool) {
        if !add {
            self.sel.clear();
        }
        let last = self.lay_ids.len().saturating_sub(1);
        let (a, b) = (self.anchor.min(n), self.anchor.max(n).min(last));
        self.sel.extend(self.lay_ids.get(a..=b).unwrap_or_default());
    }

    /// Menú de un hueco vacío de la galería.
    fn empty_menu(&mut self, ctx: &Context, pos: Pos2) {
        let mut v = vec![mi(ic::CHECK, "Seleccionar todo", "Ctrl+A", Act::SelectAll), sep()];
        for (i, n) in ["Ordenar por fecha", "Ordenar por nombre", "Ordenar por tamaño"].into_iter().enumerate() {
            v.push(MenuItem { on: self.set.sort == i as u8, ..mi(ic::SORT, n, "", Act::Sort(i as u8)) });
        }
        v.push(mi(if self.set.desc { ic::UP } else { ic::DOWN }, "Invertir el orden", "", Act::Order(!self.set.desc)));
        v.push(sep());
        v.push(mi(ic::REFRESH, "Volver a explorar", "F5", Act::Rescan));
        self.open_menu(ctx, pos, v, vec![]);
    }

    fn carry_out(&mut self, ctx: &Context) {
        let Some((paths, key, wait, button)) = self.carry.take() else { return };
        if wait > 0 {
            self.carry = Some((paths, key, wait - 1, button));
            ctx.request_repaint();
            return;
        }
        if self.demo.is_some() {
            eprintln!("arrastre {button:?}: {}", paths.iter().map(|p| split_path(p).1).collect::<Vec<_>>().join(", "));
        } else {
            // desde el visor siempre se copia: lo que se está mirando no debe desaparecer
            let view = self.viewer.is_some();
            let video = self.player.as_ref().filter(|p| view && p.loaded && !p.b("pause"));
            video.map(|p| p.pause(true));
            crate::drag::files(self.hwnd, &paths, self.thumbs.image(key), button == PointerButton::Secondary, view);
            video.map(|p| p.pause(false));
            self.carried = Some(Instant::now());
        }
        // Windows se quedó con el «soltar» del botón: hay que contárselo a la interfaz
        let pos = ctx.input(|i| i.pointer.latest_pos()).unwrap_or_default();
        self.after = vec![Event::PointerButton { pos, button, pressed: false, modifiers: Modifiers::NONE }, Event::PointerGone, Event::ModifiersChanged(Modifiers::NONE)];
        ctx.request_repaint();
    }

    fn timeline(&mut self, ui: &mut Ui, r: Rect, max: f32, page: f32) {
        if max < 1.0 {
            return;
        }
        let th = self.th;
        let resp = ui.interact(r, Id::unique("linea"), Sense::click_and_drag());
        let track = r.shrink2(vec2(0.0, 12.0));
        let k = (self.scroll / max).clamp(0.0, 1.0);
        if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on()) {
            self.target = ((p.y - track.top()) / track.height()).clamp(0.0, 1.0) * max;
            self.scroll = self.target;
            ui.ctx().request_repaint();
        }
        let act = resp.hovered() || resp.dragged() || (self.target - self.scroll).abs() > 60.0;
        let t = ui.ctx().animate_bool_with_time(resp.id.with("a"), act, 0.2);
        let p = ui.painter().with_clip_rect(r.expand2(vec2(120.0, 0.0)));
        let dates = (self.set.group < 3 || self.source == Source::Moments) && !matches!(self.source, Source::Albums | Source::Browse(_));
        let marks: Vec<(f32, String)> = if self.list.is_empty() { self.sects.iter().map(|s| (s.y, s.title.clone())).collect() } else { self.lay.heads.iter().map(|h| (h.y, h.label.clone())).collect() };
        let mut years = vec![];
        if dates {
            let mut last = String::new();
            let mut ly = f32::MIN;
            for (hy, hl) in &marks {
                let y = track.top() + (hy / max).min(1.0) * track.height();
                let yr = hl.rsplit(' ').next().unwrap_or("").to_string();
                if yr != last {
                    if y - ly > 20.0 {
                        years.push((y, yr.clone()));
                        ly = y;
                    }
                    last = yr;
                } else if y - ly > 9.0 && t > 0.0 {
                    p.circle_filled(pos2(r.right() - 11.0, y), 1.5, th.sub.gamma_multiply(t * 0.7));
                    ly = ly.max(y - 9.0);
                }
            }
        }
        let y = track.top() + k * track.height();
        for (yy, s) in years {
            if (yy - y).abs() > 20.0 || t < 0.1 {
                p.text(pos2(r.right() - 8.0, yy), Align2::RIGHT_CENTER, s, reg(11.0), th.sub.gamma_multiply(0.55 + 0.45 * t));
            }
        }
        let h = (page / (max + page) * track.height()).clamp(26.0, 90.0);
        let b = Rect::from_center_size(pos2(r.right() - 3.0, y.clamp(track.top() + h / 2.0 - 10.0, track.bottom() - h / 2.0 + 10.0)), vec2(3.0 + t * 2.0, h));
        p.rect_filled(b, 2.5, th.accent.gamma_multiply(0.55 + 0.45 * t));
        if t > 0.02 {
            let k = marks.partition_point(|m| m.0 <= self.scroll + 11.0);
            if let Some((_, l)) = marks.get(k.saturating_sub(1)).filter(|m| !m.1.is_empty()) {
                let g = elide(&p, l, semi(12.5), th.text, 240.0);
                let w = g.size().x + 24.0;
                let q = Rect::from_min_size(pos2(r.right() - 14.0 - w, y - 14.0), vec2(w, 28.0));
                shadow(&p, q, 14, 14, th.shadow.gamma_multiply(t));
                p.rect_filled(q, 14.0, th.pop.gamma_multiply(t));
                p.galley_with_override_text_color(pos2(q.left() + 12.0, q.center().y - g.size().y / 2.0), g, th.text.gamma_multiply(t));
            }
        }
    }

    fn empty(&self, ui: &Ui, r: Rect) {
        let th = self.th;
        let p = ui.painter();
        let c = r.center() - vec2(0.0, 20.0);
        let run = !self.loaded || self.scanner.running.load(std::sync::atomic::Ordering::Relaxed);
        if run && self.query.is_empty() {
            spinner(p, c - vec2(0.0, 30.0), 16.0, th.accent, ui.input(|i| i.time));
            p.text(c + vec2(0.0, 14.0), Align2::CENTER_CENTER, "Buscando tus fotos y videos…", semi(16.0), th.text);
            ui.ctx().request_repaint_after_secs(0.016);
            return;
        }
        let (ico, a, b) = if !self.query.is_empty() {
            (ic::SEARCH, "Nada coincide con esa búsqueda", "Prueba con otra palabra, un mes o un año")
        } else if self.source == Source::Favs {
            (ic::HEART, "Aún no hay favoritos", "Marca una foto o un video con la tecla L")
        } else {
            (ic::PHOTOS, "No hay fotos ni videos aquí", "Arrastra archivos a la ventana para abrirlos")
        };
        p.circle_filled(c - vec2(0.0, 38.0), 38.0, th.soft);
        p.text(c - vec2(0.0, 38.0), Align2::CENTER_CENTER, ico, icon(30.0), th.accent);
        p.text(c + vec2(0.0, 24.0), Align2::CENTER_CENTER, a, semi(16.0), th.text);
        p.text(c + vec2(0.0, 48.0), Align2::CENTER_CENTER, b, reg(13.0), th.sub);
    }

    pub fn media_menu(&mut self, ctx: &Context, pos: Pos2, on: Vec<String>, gallery: bool) {
        let one = on.len() == 1;
        let video = one && kind_of(&on[0]) == Some(Kind::Video);
        let fav = on.iter().all(|p| self.is_fav(p));
        let mut v = vec![];
        if gallery && one {
            v.push(mi(if video { ic::PLAY } else { ic::PHOTOS }, if video { "Reproducir" } else { "Abrir" }, "Intro", Act::Open));
        }
        if one && crate::viewer::editable(&on[0]) {
            v.push(mi(ic::EDIT, "Editar", "E", Act::Edit));
        }
        if one && !crate::viewer::motor(&on[0]) {
            v.push(mi(ic::TEXT, "Examinar texto", "T", Act::Text));
        }
        v.push(mi(if fav { ic::HEART_FILL } else { ic::HEART }, if fav { "Quitar de favoritos" } else { "Añadir a favoritos" }, "L", Act::Fav));
        v.push(sep());
        v.push(mi(ic::COPY, if one { "Copiar archivo" } else { "Copiar archivos" }, "Ctrl+C", Act::Copy));
        if !gallery && !video {
            v.push(mi(ic::PHOTOS, "Copiar imagen", "", Act::CopyFrame));
        }
        v.push(mi(ic::LINK, "Copiar ruta", "Ctrl+Mayús+C", Act::CopyPath));
        v.push(mi(ic::EDIT, "Herramientas…", "", Act::Tools));
        if one {
            v.push(sep());
            v.push(mi(ic::FOLDER, "Ver su carpeta", "", Act::GoFolder));
            v.push(mi(ic::FOLDER_OPEN, "Mostrar en el Explorador", "", Act::Reveal));
            v.push(mi(ic::OPEN_WITH, "Abrir con…", "", Act::OpenWith));
            if !video {
                v.push(mi(ic::WALL, "Usar como fondo de pantalla", "", Act::Wallpaper));
            }
        }
        if gallery {
            v.push(sep());
            v.push(mi(ic::CHECK, "Seleccionar todo", "Ctrl+A", Act::SelectAll));
            if one {
                v.push(mi(ic::HIDE, "Ocultar esta carpeta", "", Act::HideFolder));
            }
        }
        v.push(sep());
        v.push(mi(ic::TRASH, "Enviar a la papelera", "Supr", Act::Trash));
        self.open_menu(ctx, pos, v, on);
    }

    fn grid_keys(&mut self, ui: &Ui, r: Rect) {
        if ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        let ctx = ui.ctx().clone();
        let k = |k: Key| ui.input(|i| i.key_pressed(k));
        let ctrl = ui.input(|i| i.modifiers.command);
        let shift = ui.input(|i| i.modifiers.shift);
        if k(Key::PageDown) {
            self.target += r.height() * 0.9;
        }
        if k(Key::PageUp) {
            self.target -= r.height() * 0.9;
        }
        if k(Key::Home) {
            self.target = 0.0;
        }
        if k(Key::End) {
            self.target = f32::MAX;
        }
        if k(Key::Escape) {
            self.sel.clear();
            self.cursor = None;
        }
        if k(Key::F5) {
            self.rescan();
        }
        if ctrl && k(Key::B) {
            self.set.sidebar = !self.set.sidebar;
        }
        if ctrl && k(Key::A) {
            self.act(&ctx, Act::SelectAll, vec![]);
        }
        if !ctrl && k(Key::J) && matches!(self.source, Source::Albums | Source::Browse(_) | Source::Dir(_)) {
            self.toggle_flat();
        }
        if !ctrl && k(Key::I) {
            self.set.info = !self.set.info;
        }
        let n = self.list.len();
        if n == 0 {
            return;
        }
        let c = self.cursor.unwrap_or(usize::MAX);
        let mut to = None;
        if k(Key::ArrowRight) {
            to = Some(if c == usize::MAX { 0 } else { (c + 1).min(n - 1) });
        }
        if k(Key::ArrowLeft) {
            to = Some(if c == usize::MAX { 0 } else { c.saturating_sub(1) });
        }
        if k(Key::ArrowDown) || k(Key::ArrowUp) {
            let down = k(Key::ArrowDown);
            to = Some(if c >= n {
                self.lay.visible(self.scroll, self.scroll + r.height()).next().unwrap_or(0)
            } else {
                // el vecino más cercano en la fila de abajo o arriba
                let t = self.lay.tiles[c];
                let y = if down { t.bottom() + 1.0 } else { t.top() - 1.0 };
                self.lay
                    .visible(y - 700.0, y + 700.0)
                    .filter(|&i| if down { self.lay.tiles[i].top() > t.center().y + 1.0 } else { self.lay.tiles[i].bottom() < t.center().y - 1.0 })
                    .min_by(|&a, &b| {
                        let d = |i: usize| {
                            let q = self.lay.tiles[i];
                            (q.center().y - t.center().y).abs() * 3.0 + (q.center().x - t.center().x).abs()
                        };
                        d(a).total_cmp(&d(b))
                    })
                    .unwrap_or(c)
            });
        }
        if let Some(i) = to {
            self.cursor = Some(i);
            self.kb = true;
            if shift {
                self.pick_range(i, ctrl);
            } else if !ctrl && !self.set.one_click {
                self.pick_only(i);
            }
            let t = self.lay.tiles[i];
            self.target = self.target.min(t.top() - 50.0).max(t.bottom() + 20.0 - r.height());
        }
        let on = if self.sel.is_empty() { self.cursor.filter(|c| *c < n && self.kb).map(|c| vec![self.lib.path(self.list[c])]).unwrap_or_default() } else { self.selected() };
        if on.is_empty() {
            return;
        }
        if k(Key::Enter) || k(Key::Space) {
            let i = self.cursor.filter(|c| *c < n && (self.kb || self.sel.contains(&self.lay_ids[*c]))).or_else(|| self.lib.find(&on[0]).and_then(|i| self.list.iter().position(|x| *x == i)));
            if let Some(i) = i {
                let q = self.lay.tiles[i].translate(r.min.to_vec2() - vec2(0.0, self.scroll));
                self.open_at(&ctx, i, Some(q));
            }
        }
        if k(Key::Delete) {
            self.act(&ctx, Act::Trash, on.clone());
        }
        if !ctrl && k(Key::L) {
            self.act(&ctx, Act::Fav, on.clone());
        }
        // Ctrl+C llega como evento de copia, no como tecla
        if path_key(ui) {self.act(&ctx,Act::CopyPath,on);} else if ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy))) {
            self.act(&ctx, if shift { Act::CopyPath } else { Act::Copy }, on);
        }
    }


    /// Filas (etiqueta, valor) con los datos de un archivo.
    pub fn details(&mut self, ctx: &Context, path: &str) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = vec![];
        let mut add = |a: &str, b: String| {
            if !b.is_empty() {
                v.push((a.into(), b));
            }
        };
        let (dir, name) = split_path(path);
        add("Nombre", name.into());
        if let Some(i) = self.lib.find(path) {
            let it = &self.lib.items[i as usize];
            add("Fecha", cap(&fecha_larga(it.date)));
            add("Tamaño", tamano(it.size));
            if it.w > 0 {
                let mp = it.w as f64 * it.h as f64 / 1e6;
                add("Dimensiones", format!("{} × {}{}", it.w, it.h, if it.kind == Kind::Photo { format!("  ({mp:.1} MP)").replace('.', ",") } else { String::new() }));
            }
            if it.dur > 0.0 {
                add("Duración", duracion(it.dur as f64));
            }
        } else if let Ok(m) = std::fs::metadata(path) {
            add("Tamaño", tamano(m.len()));
        }
        if self.exif_for != path {
            self.exif_for = path.into();
            let (e, p, c) = (self.exif.clone(), path.to_string(), ctx.clone());
            std::thread::spawn(move || {
                let x = if kind_of(&p) == Some(Kind::Photo) { probe::read_exif(Path::new(&p)) } else { None };
                *e.lock().unwrap() = Some((p, x));
                c.request_repaint();
            });
        }
        if let Some((p, Some(e))) = &*self.exif.lock().unwrap() {
            if p == path {
                let cam = if e.model.starts_with(&e.make) { e.model.clone() } else { format!("{} {}", e.make, e.model).trim().to_string() };
                add("Cámara", cam);
                add("Objetivo", e.lens.clone());
                let mut s = vec![];
                if let Some(f) = e.fnum {
                    s.push(format!("f/{f:.1}"));
                }
                if let Some((a, b)) = e.exposure {
                    s.push(if a >= b { format!("{:.1} s", a as f32 / b as f32) } else { format!("1/{:.0} s", b as f32 / a as f32) });
                }
                if let Some(i) = e.iso {
                    s.push(format!("ISO {i}"));
                }
                if let Some(f) = e.focal {
                    s.push(format!("{f:.0} mm"));
                }
                add("Toma", s.join("  ·  "));
                if let Some((a, o)) = e.gps {
                    add("Ubicación", format!("{a:.5}, {o:.5}"));
                }
            }
        }
        add("Carpeta", dir.into());
        v
    }

    pub fn detail_rows(ui: &mut Ui, th: &Theme, rows: &[(String, String)]) {
        for (a, b) in rows {
            ui.label(RichText::new(a).font(semi(11.5)).color(th.sub));
            ui.add_space(-4.0);
            ui.add(Label::new(RichText::new(b).font(reg(13.0)).color(th.text)).wrap().selectable(true));
            ui.add_space(5.0);
        }
    }

    fn info_panel(&mut self, ui: &mut Ui, r: Rect) {
        let th = self.th;
        let pick = self.cursor.filter(|c| *c < self.list.len()).or(self.hover.map(|h| h.0).filter(|c| *c < self.list.len()));
        let pick = if self.sel.len() == 1 { self.lay_ids.iter().position(|h| self.sel.contains(h)) } else { pick };
        ui.painter().vline(r.left(), r.y_range().shrink(10.0), Stroke::new(1.0, th.line));
        let q = r.shrink2(vec2(16.0, 10.0));
        let Some(n) = pick else {
            ui.painter().text(q.center(), Align2::CENTER_CENTER, "Pasa el puntero por una foto\no selecciónala con las flechas", reg(12.5), th.sub);
            return;
        };
        let i = self.list[n];
        let im = Rect::from_min_size(q.min, vec2(q.width(), q.width() * 0.68));
        if let Some(t) = self.thumbs.get(self.lib.key(i)).and_then(|s| s.tex.as_ref()) {
            let [a, b] = t.resolution();
            ui.painter().add(RectShape::filled(im, 12.0, Color32::WHITE).with_texture(t.id(), cover(a as f32 / b as f32, im.width() / im.height(), 1.0)));
        } else {
            ui.painter().rect_filled(im, 12.0, th.card);
        }
        let p = self.lib.path(i);
        let rows = self.details(ui.ctx(), &p);
        let body = Rect::from_min_max(pos2(q.left(), im.bottom() + 14.0), q.max);
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body.expand(2.0));
            ScrollArea::vertical().id_salt("info").auto_shrink(false).show(ui, |ui| Self::detail_rows(ui, &th, &rows));
        });
    }

    // ------------------------------------------------------------ capas superiores

    fn menu_ui(&mut self, ui: &mut Ui, full: Rect) {
        let Some(m) = &self.menu else { return };
        let th = self.th;
        let ctx = ui.ctx().clone();
        let now = ui.input(|i| i.time);
        let t = ease_out(((now - m.born) / 0.16) as f32);
        if t < 1.0 {
            ctx.request_repaint();
        }
        let back = ui.interact(full, Id::unique("menu-fondo"), Sense::click_and_drag());
        let base:f32=m.items.iter().map(|i|if i.act.is_some(){31.0}else{9.0}).sum();
        let scale=((full.height()-30.0)/base).clamp(0.1,1.0);
        let ih = |i: &MenuItem| scale * if i.act.is_some() { 31.0 } else { 9.0 };
        let mut w: f32 = 200.0;
        for i in &m.items {
            let a = ui.painter().layout_no_wrap(i.txt.clone(), reg(13.0), th.text).size().x;
            let b = ui.painter().layout_no_wrap(i.key.into(), reg(11.5), th.text).size().x;
            w = w.max(a + b + 72.0);
        }
        let h: f32 = m.items.iter().map(ih).sum::<f32>() + 12.0;
        let mut pos = m.pos;
        if m.up {
            pos.y -= h;
        }
        pos.x = pos.x.min(full.right() - w - 8.0).max(full.left() + 8.0);
        pos.y = pos.y.min(full.bottom() - h - 8.0).max(full.top() + 8.0);
        let r = Rect::from_min_size(pos + vec2(0.0, (1.0 - t) * if m.up { 8.0 } else { -8.0 }), vec2(w, h));
        let mut p = ui.painter().clone();
        p.set_opacity(t);
        shadow(&p, r, 12, 28, th.shadow);
        p.rect(r, 12.0, th.pop, Stroke::new(1.0, th.line), StrokeKind::Outside);
        let mut y = r.top() + 6.0;
        let mut hit = None;
        let mid=Id::unique(("menu-cursor",m.born.to_bits()));
        let mut cursor=ctx.data_mut(|d|d.get_temp::<usize>(mid));
        let keys:Vec<_>=m.items.iter().enumerate().filter(|(_,i)|i.act.is_some()).map(|(k,_)|k).collect();
        if !keys.is_empty(){
            let down=ui.input(|i|i.key_pressed(Key::ArrowDown)||(i.key_pressed(Key::Tab)&&!i.modifiers.shift));
            let up=ui.input(|i|i.key_pressed(Key::ArrowUp)||(i.key_pressed(Key::Tab)&&i.modifiers.shift));
            if up||down {
                let idx=cursor.and_then(|v|keys.iter().position(|k|*k==v));
                cursor=Some(keys[if up{(idx.unwrap_or(0)+keys.len()-1)%keys.len()}else{idx.map_or(0,|k|(k+1)%keys.len())}]);
                ctx.data_mut(|d|d.insert_temp(mid,cursor.unwrap()));
            }
        }
        for (k, i) in m.items.iter().enumerate() {
            let q = Rect::from_min_size(pos2(r.left() + 6.0, y), vec2(w - 12.0, ih(i)));
            y += ih(i);
            let Some(act) = &i.act else {
                p.hline(q.x_range().shrink(6.0), q.center().y, Stroke::new(1.0, th.line));
                continue;
            };
            let resp = ui.interact(q, Id::unique(("menu", k)), Sense::click());
            let del = matches!(act, Act::Trash);
            if resp.hovered() || cursor==Some(k) {
                p.rect_filled(q, 7.0, if del { rgbc(0xe5484d).gamma_multiply(0.16) } else { th.hover });
            }
            let col = if del { rgbc(0xe5595e) } else if i.on { th.accent } else { th.text };
            p.text(pos2(q.left() + 17.0, q.center().y), Align2::CENTER_CENTER, if i.on { ic::CHECK } else { i.ico }, icon(14.0), if del || i.on { col } else { th.sub });
            p.text(pos2(q.left() + 36.0, q.center().y), Align2::LEFT_CENTER, &i.txt, if i.on { semi(13.0) } else { reg(13.0) }, col);
            p.text(pos2(q.right() - 10.0, q.center().y), Align2::RIGHT_CENTER, i.key, reg(11.5), th.sub);
            if resp.clicked() || (cursor==Some(k) && ui.input(|i|i.key_pressed(Key::Enter))) {
                hit = Some(act.clone());
            }
        }
        let esc = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if let Some(a) = hit {
            let m = self.menu.take().unwrap();
            self.act(&ctx, a, m.on);
        } else if esc || (now - m.born > 0.05 && back.contains_pointer() && ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().map_or(false, |p| !r.contains(p)))) {
            self.menu = None;
        }
    }

    fn dialog_ui(&mut self, ui: &mut Ui, full: Rect) {
        let Some(d) = self.dialog.take() else { return };
        let th = self.th;
        let ctx = ui.ctx().clone();
        let back = ui.interact(full, Id::unique("dlg-fondo"), Sense::click_and_drag());
        ui.painter().rect_filled(full, 0.0, Color32::from_black_alpha(if th.dark > 0.5 { 130 } else { 80 }));
        let size = match &d {
            Dialog::Trash(_) => vec2(420.0, 186.0),
            Dialog::Settings => vec2(620.0, (full.height() - 60.0).min(640.0)),
        };
        let r = Rect::from_center_size(full.center(), size.min(full.size() - vec2(20.0, 20.0)));
        ui.interact(r, Id::unique("dlg"), Sense::click_and_drag());
        shadow(ui.painter(), r, 16, 40, th.shadow);
        ui.painter().rect(r, 16.0, th.pop, Stroke::new(1.0, th.line), StrokeKind::Outside);
        let mut keep = !(back.clicked() || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)));
        match &d {
            Dialog::Trash(v) => {
                let p = ui.painter();
                p.circle_filled(pos2(r.left() + 44.0, r.top() + 46.0), 20.0, rgbc(0xe5484d).gamma_multiply(0.18));
                p.text(pos2(r.left() + 44.0, r.top() + 46.0), Align2::CENTER_CENTER, ic::TRASH, icon(17.0), rgbc(0xe5595e));
                let s = if v.len() == 1 { "¿Enviar a la papelera?".into() } else { format!("¿Enviar {} archivos a la papelera?", miles(v.len())) };
                label(p, pos2(r.left() + 78.0, r.top() + 36.0), &s, semi(16.0), th.text, r.width() - 100.0);
                let n = if v.len() == 1 { split_path(&v[0]).1.to_string() } else { v.iter().take(3).map(|p| split_path(p).1).collect::<Vec<_>>().join(", ") + "…" };
                label(p, pos2(r.left() + 78.0, r.top() + 62.0), &n, reg(13.0), th.sub, r.width() - 100.0);
                label(p, pos2(r.left() + 78.0, r.top() + 84.0), "Podrás restaurarlo desde la papelera de Windows.", reg(12.5), th.sub, r.width() - 100.0);
                let y = r.bottom() - 54.0;
                let (a, w) = tbtn(ui, &th, pos2(r.right() - 178.0, y), 36.0, "tr-si", ic::TRASH, "Enviar a la papelera", Btn { fill: true, danger: true, ..Default::default() });
                let _ = w;
                let (b, _) = tbtn(ui, &th, pos2(r.right() - 270.0, y), 36.0, "tr-no", "", "Cancelar", Btn::default());
                if b.clicked() {
                    keep = false;
                }
                if a.clicked() || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                    keep = false;
                    if self.viewer.as_ref().map_or(false, |x| v.iter().any(|p| x.path() == p)) {
                        if let Some(p) = &mut self.player {
                            // mientras se ve está abierto: hay que soltarlo primero
                            p.stop(true);
                        }
                    }
                    self.preview.release();
                    if winutil::trash(v) {
                        for p in v {
                            self.lib.remove(p);
                            self.set.favorites.remove(p);
                        }
                        self.sel.clear();
                        self.cursor = None;
                        self.dirty = true;
                        self.touch();
                        if let Some(x) = &mut self.viewer {
                            if !x.removed(v) {
                                self.viewer = None;
                            }
                        }
                        self.toast(&ctx, if v.len() == 1 { "Enviado a la papelera".into() } else { format!("{} archivos en la papelera", v.len()) }, ic::TRASH);
                    } else {
                        if let Some(x) = &mut self.viewer {
                            x.need_load = true;
                        }
                        self.toast(&ctx, "No se pudo enviar a la papelera", ic::WARN);
                    }
                }
            }
            Dialog::Settings => {
                label(ui.painter(), pos2(r.left() + 26.0, r.top() + 32.0), "Ajustes", semi(20.0), th.text, 300.0);
                if ibtn(ui, &th, Rect::from_center_size(pos2(r.right() - 30.0, r.top() + 32.0), vec2(32.0, 32.0)), "cfgx", ic::CLOSE, "", Btn { size: 11.0, ..Default::default() }).clicked() {
                    keep = false;
                }
                let body = Rect::from_min_max(pos2(r.left() + 26.0, r.top() + 60.0), r.max - vec2(14.0, 14.0));
                ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
                    ui.set_clip_rect(body);
                    ScrollArea::vertical().id_salt("cfg").auto_shrink(false).show(ui, |ui| {
                        ui.set_width(body.width() - 14.0);
                        self.settings_body(ui);
                    });
                });
            }
        }
        if keep && self.dialog.is_none() {
            self.dialog = Some(d);
        } else if matches!(d, Dialog::Settings) {
            self.set.save();
        }
    }

    fn settings_body(&mut self, ui: &mut Ui) {
        let th = self.th;
        let head = |ui: &mut Ui, s: &str| {
            ui.add_space(8.0);
            ui.label(RichText::new(s).font(semi(14.0)).color(th.accent));
            ui.add_space(2.0);
        };
        let row = |ui: &mut Ui, a: &str, b: &str| -> Rect {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), if b.is_empty() { 34.0 } else { 44.0 }), Sense::hover());
            let y = if b.is_empty() { r.center().y } else { r.top() + 14.0 };
            label(ui.painter(), pos2(r.left(), y), a, reg(13.5), th.text, r.width() - 250.0);
            label(ui.painter(), pos2(r.left(), r.top() + 32.0), b, reg(11.5), th.sub, r.width() - 60.0);
            r
        };
        let right = |r: Rect, w: f32| Rect::from_min_max(pos2(r.right() - w, r.center().y - 16.0), pos2(r.right(), r.center().y + 16.0));
        head(ui, "Apariencia");
        let r = row(ui, "Tema", "");
        if let Some(i) = segments(ui, &th, right(r, 240.0), Id::unique("tema3"), &["Sistema", "Claro", "Oscuro"], self.set.theme as usize, semi(12.5), &[]) {
            self.set.theme = i as u8;
        }
        let r = row(ui, "Fondo en oscuro", "Lo dibuja Windows: no gasta más por ser cristalino");
        if let Some(i) = segments(ui, &th, right(r, 240.0), Id::unique("vidrio"), &["Cristal", "Suave", "Sólido"], self.set.glass.min(2) as usize, semi(12.5), &["Deja ver, desenfocado, lo que hay detrás", "Toma sólo el color del fondo de escritorio", "Sin transparencia"]) {
            self.set.glass = i as u8;
        }
        let r = row(ui, "Color", "");
        let n = theme::TINTS.len() as f32;
        for (k, (name, h, c)) in theme::TINTS.iter().enumerate() {
            let o = pos2(r.right() - 13.0 - (n - 1.0 - k as f32) * 29.0, r.center().y);
            let resp = ui.interact(Rect::from_center_size(o, vec2(28.0, 30.0)), Id::unique(("tinte", k)), Sense::click());
            let on = (self.set.hue - h).abs() < 0.5 && (self.set.chroma - c).abs() < 0.01;
            let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || on, 0.12);
            let col = theme::tint_by(if th.dark > 0.5 { rgbc(0xb9a3ff) } else { rgbc(0x7d5fe6) }, *h, *c);
            ui.painter().circle_filled(o, 8.5 + t, col);
            if on {
                ui.painter().circle_stroke(o, 12.5, Stroke::new(1.6, col));
            }
            if resp.clicked() {
                (self.set.hue, self.set.chroma) = (*h, *c);
            }
            resp.on_hover_text(*name);
        }
        let r = row(ui, "Tono", "");
        let q = right(r, 240.0);
        // la franja enseña a qué color lleva cada punto
        let (a, b) = (q.left() + 8.0, q.right() - 8.0);
        let mut m = Mesh::default();
        for i in 0..=36u32 {
            let t = i as f32 / 36.0;
            let col = theme::tint_by(rgbc(0x9a80f2), t * 360.0, self.set.chroma.max(0.35));
            for y in [-3.0, 3.0] {
                m.colored_vertex(pos2(a + (b - a) * t, q.center().y + y), col);
            }
            if i > 0 {
                m.add_triangle(i * 2 - 2, i * 2 - 1, i * 2);
                m.add_triangle(i * 2 - 1, i * 2, i * 2 + 1);
            }
        }
        ui.painter().add(Shape::mesh(m));
        let resp = ui.interact(q, Id::unique("tono"), Sense::click_and_drag());
        if let (true, Some(p)) = (resp.is_pointer_button_down_on() || resp.dragged(), resp.interact_pointer_pos()) {
            self.set.hue = ((p.x - a) / (b - a)).clamp(0.0, 1.0) * 359.0;
        }
        let k = pos2(a + (b - a) * self.set.hue / 359.0, q.center().y);
        ui.painter().circle(k, 8.0, th.accent, Stroke::new(2.0, Color32::WHITE));
        let r = row(ui, "Intensidad", "");
        slider(ui, &th, right(r, 240.0).shrink2(vec2(8.0, 0.0)), Id::unique("fuerza"), &mut self.set.chroma, 0.0, 1.5, 1.0);
        head(ui, "Ventana");
        let mut fix = self.set.open_size.is_some();
        let txt = self.set.open_size.map_or("Ahora se abre como la dejaste al cerrar".into(), |s| format!("{:.0} × {:.0}", s[0], s[1]));
        let r = row(ui, "Abrir siempre con el mismo tamaño", &txt);
        if toggle(ui, &th, r, Id::unique("tamfijo"), &mut fix) {
            self.set.open_size = fix.then_some(self.set.win);
        }
        if fix && self.set.open_size != Some(self.set.win) {
            let (b, _) = tbtn(ui, &th, pos2(r.right() - 178.0, r.center().y - 15.0), 30.0, "tamya", ic::CHECK, "Usar el actual", Btn::default());
            if b.clicked() {
                self.set.open_size = Some(self.set.win);
            }
        }
        head(ui, "Ratón");
        let r = row(ui, "Abrir con un solo clic", "Se selecciona manteniendo el clic o con el círculo de la esquina. Apagado: como en el Explorador");
        toggle(ui, &th, r, Id::unique("unclic"), &mut self.set.one_click);
        head(ui,"Biblioteca");
        ui.label("Buscar · tipo:video seg:30 maxseg:300 ancho:1920 alto:1080 mb:5 ext:mp4");
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(!self.query.trim().is_empty(),egui::Button::new("Guardar búsqueda como álbum")).clicked(){self.set.albums.insert(self.query.clone());}
            if ui.button("Mosaico sin recortes").clicked(){self.set.layout=3;}
        });
        for query in self.set.albums.clone(){ui.horizontal(|ui|{
            if ui.small_button("Quitar").clicked(){self.set.albums.remove(&query);}
            if ui.button(&query).clicked(){self.query=query;self.only=0;self.go(Source::All);self.reset_view();}
        });}
        ui.separator();
        ui.label("Origen · Sin carpetas elegidas se exploran los discos locales y extraíbles.");
        let mut roots_changed=false;
        for dir in self.set.roots.clone(){ui.horizontal(|ui|{
            if ui.small_button("Quitar").clicked(){self.set.roots.retain(|s|*s!=dir);roots_changed=true;}
            ui.label(&dir);
        });}
        if ui.button("Elegir carpeta o disco…").clicked(){
            if let Some(d)=rfd::FileDialog::new().pick_folder(){let s=d.to_string_lossy().to_string();if !self.set.roots.contains(&s){self.set.roots.push(s);roots_changed=true;}}
        }
        if roots_changed{self.set.save();self.rescan();}
        ui.separator();
        if ui.checkbox(&mut self.set.private,"Modo privado · sin reanudación ni nuevas miniaturas en disco").changed(){
            crate::thumbs::PRIVATE.store(self.set.private,std::sync::atomic::Ordering::Relaxed);
        }
        ui.label("El índice de la biblioteca y los favoritos se conservan.");
        ui.horizontal_wrapped(|ui|{
            if ui.button("Borrar historial de reproducción").clicked(){self.set.resume.clear();self.set.save();self.toast(ui.ctx(),"Historial borrado",ic::CHECK);}
            if ui.button("Compactar").clicked(){let ok=self.thumbs.compact();self.toast(ui.ctx(),if ok{"Caché compactada"}else{"Revisa otras ventanas de Liv y permisos de escritura"},ic::REFRESH);}
            if ui.button("Vaciar caché de miniaturas").clicked(){let ok=self.thumbs.clear_disk();self.toast(ui.ctx(),if ok{"Caché vaciada"}else{"No se pudo vaciar la caché"},ic::REFRESH);}
        });
        if ui.add(egui::Slider::new(&mut self.set.quota,64..=32768).logarithmic(true).text("Límite de miniaturas (MiB)")).changed(){
            crate::thumbs::QUOTA.store((self.set.quota as u64)<<20,std::sync::atomic::Ordering::Relaxed);
        }
        ui.label("Al llegar al límite se sueltan las más antiguas, sin reescribir el resto.");
        ui.separator();
        let r = row(ui, "Ignorar imágenes pequeñas", "Oculta iconos y recortes por debajo de este peso");
        let q = right(r, 200.0);
        let mut v = self.set.min_kb as f32;
        let s = slider(ui, &th, Rect::from_min_max(q.min, pos2(q.right() - 60.0, q.bottom())), Id::unique("minkb"), &mut v, 0.0, 200.0, 12.0);
        self.set.min_kb = v as u32;
        ui.painter().text(q.right_center(), Align2::RIGHT_CENTER, format!("{} KB", v as u32), semi(12.5), th.text);
        let mut re = s.drag_stopped() || s.clicked();
        let r = row(ui, "Incluir carpetas del sistema, juegos y ocultas", "Windows, Archivos de programa, AppData, Steam…");
        re |= toggle(ui, &th, r, Id::unique("sis"), &mut self.set.system);
        let r = row(ui, "Volver a explorar los discos", &format!("{} elementos · última pasada en {} s · los cambios se detectan solos", miles(self.lib.items.len()), format!("{:.1}", self.scan_secs).replace('.', ",")));
        let (b, _) = tbtn(ui, &th, pos2(r.right() - 112.0, r.center().y - 15.0), 30.0, "resc", ic::REFRESH, "Explorar", Btn::default());
        re |= b.clicked();
        if !self.set.hidden.is_empty() {
            ui.label(RichText::new("Carpetas ocultas").font(semi(12.5)).color(th.text));
            let mut del = None;
            for (i, h) in self.set.hidden.iter().enumerate() {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
                label(ui.painter(), pos2(r.left() + 10.0, r.center().y), h, reg(12.5), th.sub, r.width() - 60.0);
                if ibtn(ui, &th, Rect::from_center_size(pos2(r.right() - 16.0, r.center().y), vec2(26.0, 26.0)), &format!("hid{i}"), ic::CLOSE, "Volver a mostrar", Btn { size: 9.0, ..Default::default() }).clicked() {
                    del = Some(i);
                }
            }
            if let Some(i) = del {
                self.set.hidden.remove(i);
                re = true;
            }
        }
        if re {
            self.rescan();
        }
        head(ui, "Aplicación predeterminada");
        let (n, m) = *self.assoc.get_or_insert_with(winutil::associated);
        let r = row(ui, "Abrir fotos y videos con Liv", &if n >= m { "Ya es la predeterminada en todos los formatos".to_string() } else { format!("{n} de {m} formatos. En la ventana de Windows, pulsa cada uno y elige Liv") });
        let (b, _) = tbtn(ui, &th, pos2(r.right() - 122.0, r.center().y - 15.0), 30.0, "pred", ic::CHECK, "Configurar", Btn::default());
        if b.clicked() {
            winutil::register();
            winutil::open_defaults();
            self.assoc = None;
        }
        head(ui, "Reproducción");
        let r = row(ui, "Calidad de imagen del video", "Baja si tu equipo se queda corto");
        if let Some(i) = segments(ui, &th, right(r, 290.0), Id::unique("cal"), &["Eficiente", "Media", "Alta", "Máxima"], self.set.quality as usize, semi(12.0), &[]) {
            self.set.quality = i as u8;
            self.apply_video();
        }
        let r = row(ui, "Decodificar con la tarjeta gráfica", "Menos consumo y sin saltos en 4K");
        if toggle(ui, &th, r, Id::unique("hw"), &mut self.set.hwdec) {
            self.apply_video();
        }
        let r = row(ui, "Continuar donde lo dejé", "");
        toggle(ui, &th, r, Id::unique("rem"), &mut self.set.remember);
        let r = row(ui, "Pasar al siguiente al terminar", "");
        toggle(ui, &th, r, Id::unique("aut"), &mut self.set.autonext);
        let r = row(ui, "Solo videos al ver videos", "Anterior y siguiente se saltan las fotos");
        toggle(ui, &th, r, Id::unique("svi"), &mut self.set.only_video);
        head(ui,"Atajos");
        for (idx,title) in ["Pantalla completa","Herramientas de selección","Marcadores y vídeo"].iter().enumerate(){
            ui.horizontal_wrapped(|ui|{ui.label(*title);for n in [2,3,4,5,6,7,8,9,10,11,12]{
                if ui.selectable_label(self.set.hotkeys[idx]==n,format!("F{n}")).clicked(){
                    if let Some(other)=self.set.hotkeys.iter().position(|k|*k==n){self.set.hotkeys.swap(idx,other)}else{self.set.hotkeys[idx]=n}
                }
            }});
        }
        ui.label("Ctrl + Mayús + C · Copiar rutas    |    Ctrl + S · Guardar copia");
        ui.label("Editor · Ctrl + Mayús + S guarda el proyecto, Ctrl + O lo restaura.");
        for (a, b) in [
            ("Clic · Intro", "Abrir"),
            ("Mantener el clic, o el círculo", "Seleccionar"),
            ("Ctrl/Mayús + clic", "Seleccionar varios"),
            ("Arrastrar desde un hueco", "Recuadro de selección (Ctrl invierte lo que toca)"),
            ("Arrastrar una foto o video", "Llevar a otra carpeta o programa (Ctrl copia, Mayús mueve)"),
            ("Arrastrar con clic derecho", "Al soltar, Windows pregunta si mover o copiar"),
            ("Ctrl + rueda", "Tamaño de miniaturas · zoom del video"),
            ("M4 · M5 del ratón, Alt + ← →", "Atrás · adelante"),
            ("Ctrl + F", "Buscar"),
            ("L", "Favorito"),
            ("J", "En carpetas y álbumes: todo junto o carpeta por carpeta"),
            ("F · doble clic", "Pantalla completa"),
            ("Clic fuera de la foto · Esc", "Volver un paso atrás"),
            ("Espacio", "Reproducir o pausar · presentación de fotos"),
            ("← →", "Foto anterior o siguiente · ±5 s en video (Mayús ±1, Ctrl ±60)"),
            ("Re Pág · Av Pág", "Archivo anterior o siguiente"),
            ("↑ ↓ · rueda", "Volumen en video · zoom en fotos (rueda)"),
            ("[ ] · Retroceso", "Velocidad · normal"),
            (", .", "Cuadro a cuadro"),
            ("A", "Repetir tramo A–B"),
            ("S", "Capturar cuadro"),
            ("V · B", "Cambiar subtítulo · pista de audio"),
            ("R · H", "Girar · voltear"),
            ("E", "Editar la foto"),
            ("D", "Dibujar sobre la foto"),
            ("T", "Examinar el texto de la foto"),
            ("O", "En un video: pasar solo por videos o también por fotos"),
            ("Arrastrar", "Llevar la foto o el video a otro programa"),
            ("I", "Detalles"),
        ] {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            label(ui.painter(), pos2(r.left(), r.center().y), a, semi(12.5), th.text, 190.0);
            label(ui.painter(), pos2(r.left() + 200.0, r.center().y), b, reg(12.5), th.sub, r.width() - 200.0);
        }
        ui.add_space(8.0);
        if let Some(launcher)=winutil::launcher() {
            ui.separator();
            ui.label(RichText::new("Actualizaciones").font(semi(14.)).color(th.text));
            if ui.button("Buscar versiones y configurar actualizaciones…").clicked() {
                if std::process::Command::new(launcher).arg("--updates").spawn().is_err() {
                    self.toast(ui.ctx(),"No se pudo abrir el actualizador de Liv",ic::WARN);
                }
            }
            ui.add_space(8.);
        }
        ui.label(RichText::new(format!("Liv {} · motor propio con FFmpeg · miniaturas guardadas: {}", env!("CARGO_PKG_VERSION"), tamano(self.thumbs.cache_size()))).font(reg(11.5)).color(th.sub));
        ui.add_space(10.0);
    }

    fn toast_ui(&mut self, ui: &Ui, full: Rect) {
        let Some((s, t0, ico)) = &self.toast else { return };
        let th = self.th;
        let t = (ui.input(|i| i.time) - t0) as f32;
        if t > 2.8 {
            self.toast = None;
            return;
        }
        let k = ease_out(t / 0.25) * (1.0 - ((t - 2.5) / 0.3).clamp(0.0, 1.0));
        let mut p = ui.painter().clone();
        p.set_opacity(k);
        let g = elide(&p, s, semi(13.0), th.text, full.width() - 84.0);
        let w = g.size().x + 60.0;
        let r = Rect::from_center_size(pos2(full.center().x, full.bottom() - 118.0 + (1.0 - k) * 14.0), vec2(w, 40.0));
        shadow(&p, r, 20, 24, th.shadow);
        p.rect(r, 20.0, th.pop, Stroke::new(1.0, th.line), StrokeKind::Outside);
        p.text(pos2(r.left() + 24.0, r.center().y), Align2::CENTER_CENTER, ico, icon(15.0), th.accent);
        p.galley(pos2(r.left() + 42.0, r.center().y - g.size().y / 2.0), g, th.text);
        ui.ctx().request_repaint_after_secs(if t < 0.3 || t > 2.4 { 0.0 } else { 0.1 });
    }

    // ------------------------------------------------------------ guion de prueba

    fn demo(&mut self, ctx: &Context) {
        let Some(mut d) = self.demo.take() else { return };
        d.frames.push(d.last.elapsed().as_secs_f32() * 1000.0);
        d.last = Instant::now();
        let el = d.start.elapsed().as_secs_f64();
        while d.steps.first().map_or(false, |s| s.0 <= el) {
            let (_, c) = d.steps.remove(0);
            let (a, b) = c.split_once(' ').unwrap_or((&c, ""));
            let num = b.parse::<f32>().unwrap_or(0.0);
            match a {
                "foto" => {
                    let f = b.to_string();
                    ctx.send_viewport_cmd(ViewportCommand::Screenshot(ScreenshotCallback::new(move |r| {
                        let i: Arc<ColorImage> = r;
                        let rgb: Vec<u8> = i.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
                        let [w, h] = i.resolution();
                        let _ = jpeg_encoder::Encoder::new_file(&f, 92).map(|e| e.encode(&rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb));
                    })));
                }
                "tema" => self.set.theme = num as u8,
                "modo" => self.set.layout = num as u8,
                "baja" => self.target += num,
                "discos" => b.chars().for_each(|c| *self.drive_counts.entry(c).or_default() += 64414),
                "rueda" => self.inject.push(Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0.0, num), phase: TouchPhase::Move, modifiers: Modifiers::NONE, source: eframe::egui::MouseWheelSource::Wheel }),
                "info" => self.set.info = num > 0.0,
                "abre" => self.open_at(ctx, num as usize, None),
                "nombre" => {
                    if let Some(i) = self.list.iter().position(|&i| &*self.lib.items[i as usize].name == b) {
                        self.open_at(ctx, i, None);
                    } else {
                        eprintln!("no está: {b}");
                    }
                }
                "cierra" => self.viewer = None,
                "ajustes" => self.dialog = if num > 0.0 { Some(Dialog::Settings) } else { None },
                "carpetas" => self.go(Source::Browse(b.replace('/', "\\"))),
                "momentos" => self.go(Source::Moments),
                "albumes" => self.go(Source::Albums),
                "smart" => self.go(Source::Smart(num as u8)),
                "todo" => self.go(Source::All),
                "videos" => self.go(Source::Videos),
                "menu" => {
                    let p = self.lib.path(self.list[0]);
                    self.media_menu(ctx, pos2(500.0, 200.0), vec![p], true);
                }
                "nomenu" => self.menu = None,
                "sel" => {
                    self.sel = self.lay_ids.iter().take(num as usize).copied().collect();
                }
                "busca" => {
                    self.query = b.into();
                    self.reset_view();
                }
                "panel" => {
                    if let Some(v) = &mut self.viewer {
                        v.tab = if num < 0.0 { None } else { Some(num as u8) };
                    }
                }
                "video" => {
                    if let Some(p) = &self.player {
                        let (o, x) = b.split_once(' ').unwrap_or((b, ""));
                        let n: f64 = x.parse().unwrap_or(0.0);
                        match o {
                            "ir" => p.seek(n),
                            "ojea" => p.peek(n),
                            "por" => p.by(n),
                            "pausa" => p.pause(n > 0.0),
                            "veloz" => p.speed(n),
                            "sonido" => p.sound(n as i32),
                            "subs" => p.sub((n >= 0.0).then_some(n as i32)),
                            "carga" => eprintln!("  subtítulos: {}", p.add_subs(x)),
                            "repite" => p.repeat(n > 0.0),
                            "ab" => p.ab(),
                            "cuadro" => p.step(n as i32),
                            "capitulo" => p.chapter(n as usize),
                            "salida" => p.device(x),
                            _ => eprintln!("orden de video desconocida: {o}"),
                        }
                    }
                }
                "prop" => {
                    for k in b.split(' ') {
                        eprintln!("  {k} = {}", self.player.as_ref().map_or("(sin motor)".into(), |p| p.s(k).to_string()));
                    }
                }
                "mide0" => d.frames.clear(),
                "causas" => eprintln!("[{b}] {:?}", ctx.repaint_causes().iter().map(|c| format!("{}:{}", c.file, c.line)).collect::<Vec<_>>()),
                "mide" => {
                    let mut f = d.frames.clone();
                    f.sort_by(f32::total_cmp);
                    if !f.is_empty() {
                        eprintln!("{b}: {} cuadros, mediana {:.1} ms, p99 {:.1} ms, máx {:.1} ms", f.len(), f[f.len() / 2], f[f.len() * 99 / 100], f[f.len() - 1]);
                    }
                }
                "estado" => eprintln!("[{b}] visor {:?} · ratón {:?} encima {:?} pulsado {} ·orden {} {} · grupo {} · grupos {:?} · tarjetas {} · menú {} · fuente {:?} · primeros {:?}\nlista {} · pendientes {} · hechas {} · texturas {} · error {:?} {:?}", self.viewer.as_ref().map(|v| split_path(v.path()).1.to_string()), ctx.input(|i| i.pointer.latest_pos()), ctx.interaction_snapshot(|s| s.hovered.len()), ctx.input(|i| i.pointer.any_down()), self.set.sort, self.set.desc, self.set.group, self.lay.heads.iter().take(4).map(|h| &h.label).collect::<Vec<_>>(), self.cards.len(), self.menu.is_some(), self.source, self.list.iter().take(3).map(|&i| &self.lib.items[i as usize].name).collect::<Vec<_>>(), self.list.len(), self.thumbs.pending(), self.thumbs.made.load(std::sync::atomic::Ordering::Relaxed), self.thumbs.slots.len(), self.player_err, self.player.as_ref().and_then(|p| p.error.clone().or(p.render_error()))),
                // cuántos archivos de un formato se pueden leer, sin mostrarlos
                "lee" => {
                    let v: Vec<String> = (0..self.lib.items.len()).filter(|&i| self.lib.items[i].name.to_ascii_lowercase().ends_with(b)).map(|i| self.lib.path(i as u32)).collect();
                    let (mut ok, mut n, t) = (0, 0, std::time::Instant::now());
                    let (mut big, mut bad) = (0u64, vec![]);
                    for p in v.iter().step_by((v.len() / 25).max(1)).take(25) {
                        n += 1;
                        let t1 = Instant::now();
                        let r = crate::decode::decode(std::path::Path::new(p), 1920);
                        if t1.elapsed().as_secs_f32() > 1.0 {
                            eprintln!("  lento {:.1} s, leído {}: {p}", t1.elapsed().as_secs_f32(), r.is_some());
                        }
                        match r {
                            Some(d) => (ok, big) = (ok + 1, big.max(d.w as u64 * d.h as u64)),
                            None => bad.push(std::fs::metadata(p).map_or(0, |m| m.len())),
                        }
                    }
                    eprintln!("{b}: hay {}, probados {n}, leídos {ok}, {:.0} ms c/u, mayor {} MP, fallidos (bytes) {bad:?}", v.len(), t.elapsed().as_millis() as f32 / n.max(1) as f32, big / 1_000_000);
                }
                "tecla" => {
                    let (n, m) = b.split_once('+').map_or((b, Modifiers::NONE), |(m, k)| (k, if m == "ctrl" { Modifiers::COMMAND } else if m == "alt" { Modifiers::ALT } else { Modifiers::SHIFT }));
                    let m=if b.starts_with("ctrlshift+"){Modifiers::CTRL|Modifiers::COMMAND|Modifiers::SHIFT}else{m};
                    if let Some(key) = Key::from_name(n) {
                        for pressed in [true, false] {
                            self.inject.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: m });
                        }
                    } else {
                        eprintln!("tecla desconocida: {n}");
                    }
                }
                "escribe" => self.inject.push(Event::Text(b.into())),
                "raton" | "clic" | "clicd" | "m4" | "m5" => {
                    let q: Vec<f32> = b.split(' ').filter_map(|x| x.parse().ok()).collect();
                    let pos = pos2(q[0], q[1]);
                    self.inject.push(Event::PointerMoved(pos));
                    if a != "raton" {
                        let button = match a {
                            "clic" => PointerButton::Primary,
                            "m4" => PointerButton::Extra1,
                            "m5" => PointerButton::Extra2,
                            _ => PointerButton::Secondary,
                        };
                        self.inject2 = [true, false].map(|pressed| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }).into();
                    }
                }
                // cuánto de lo que está a la vista tiene su forma real, y cuánto cuesta recolocar
                "encaje" => {
                    let v: Vec<usize> = self.lay.visible(self.scroll, self.scroll + ctx.content_rect().height()).collect();
                    let its: Vec<_> = v.iter().map(|&n| (&self.lib.items[self.list[n] as usize], self.aspects[n])).collect();
                    let bad = its.iter().filter(|(i, a)| i.w == 0 || (i.w as f32 / i.h.max(1) as f32 - a).abs() > 0.01).count();
                    let left = self.lib.items.iter().filter(|i| i.w == 0).count();
                    eprintln!("[{b}] a la vista {} · sin su forma {bad} · en toda la biblioteca {left} · recolocar {:.1} ms", v.len(), self.heavy_cost * 1000.0);
                }
                "salta" => {
                    self.scroll = self.lay.height * num;
                    self.target = self.scroll;
                }
                // compara las medidas de la cabecera con las del video decodificado
                "cabeceras" => {
                    let v: Vec<u32> = (0..self.lib.items.len() as u32).filter(|&i| self.lib.items[i as usize].kind == Kind::Video && !self.lib.items[i as usize].cloud).collect();
                    let mut g = crate::video::Grabber::new(4).unwrap();
                    let (mut ok, mut none, mut bad, mut t1, mut t2) = (0, 0, 0, 0.0, 0.0);
                    for j in 0..(num as usize).min(v.len()) {
                        let p = self.lib.path(v[(j * 7919 + 13) * 104729 % v.len()]);
                        let t = Instant::now();
                        let m = probe::video(Path::new(&p));
                        t1 += t.elapsed().as_secs_f32();
                        let t = Instant::now();
                        let f = g.grab(&p, 0.12, true, 64).or_else(|| g.grab(&p, 0.0, false, 64));
                        g.close();
                        t2 += t.elapsed().as_secs_f32();
                        let Some(f) = f else { continue };
                        if m.w == 0 {
                            none += 1;
                            eprintln!("  sin leer: {}", ext_of(&p));
                        } else if (m.w as f32 / m.h as f32 / (f.w as f32 / f.h as f32) - 1.0).abs() < 0.02 && (m.dur - f.dur).abs() < 1.0 {
                            ok += 1;
                        } else {
                            bad += 1;
                            eprintln!("  distinto: {} {}x{} {:.1} s / {}x{} {:.1} s", ext_of(&p), m.w, m.h, m.dur, f.w, f.h, f.dur);
                        }
                    }
                    eprintln!("cabeceras: {ok} iguales, {bad} distintas, {none} sin leer · {t1:.1} s contra {t2:.1} s");
                }
                // "muestra N": intenta la miniatura de N fotos y N/6 videos al azar y cuenta fallos por formato
                "muestra" => {
                    let t = Instant::now();
                    let pick = |k: Kind, n: usize| -> Vec<String> {
                        let v: Vec<u32> = (0..self.lib.items.len() as u32).filter(|&i| self.lib.items[i as usize].kind == k).collect();
                        (0..n.min(v.len())).map(|j| self.lib.path(v[(j * 7919 + 13) * 104729 % v.len()])).collect()
                    };
                    let bad = |p: &str| {
                        use std::io::Read;
                        let mut b = [0u8; 16];
                        let r = std::fs::File::open(p).and_then(|mut f| f.read(&mut b));
                        eprintln!("  FALLA {} {:?} {} | {}", ext_of(p), r.map_err(|e| e.to_string()), b.map(|x| if x.is_ascii_graphic() { (x as char).to_string() } else { format!("<{x:02x}>") }).concat(), p);
                    };
                    let ph = pick(Kind::Photo, num as usize);
                    let r = par(ph.len().max(4000), |r| r.filter(|&i| i < ph.len() && crate::decode::decode(std::path::Path::new(&ph[i]), 512).is_none()).collect::<Vec<_>>()).concat();
                    eprintln!("fotos {} fallan {} · {:.0} s", ph.len(), r.len(), t.elapsed().as_secs_f32());
                    r.iter().for_each(|&i| bad(&ph[i]));
                    let vi = pick(Kind::Video, num as usize / 6);
                    let mut g = crate::video::Grabber::new(4).unwrap();
                    let (mut f, mut slow) = (vec![], 0.0f32);
                    for p in &vi {
                        let t = Instant::now();
                        if g.grab(p, 0.12, true, 512).or_else(|| g.grab(p, 0.0, false, 512)).is_none() {
                            f.push(p);
                        }
                        g.close();
                        slow = slow.max(t.elapsed().as_secs_f32());
                    }
                    eprintln!("videos {} fallan {} · más lento {slow:.1} s · total {:.0} s", vi.len(), f.len(), t.elapsed().as_secs_f32());
                    f.iter().for_each(|p| bad(p));
                }
                "top" => {
                    let mut h: std::collections::HashMap<String, usize> = Default::default();
                    for it in &self.lib.items {
                        let d = &self.lib.dirs[it.dir as usize];
                        *h.entry(d.split('\\').take(num.max(2.0) as usize).collect::<Vec<_>>().join("\\")).or_default() += 1;
                    }
                    let mut v: Vec<_> = h.into_iter().collect();
                    v.sort_by_key(|x| std::cmp::Reverse(x.1));
                    v.iter().take(22).for_each(|(d, n)| eprintln!("{n:7}  {d}"));
                }
                "edicion" => eprintln!("[{b}] {}", self.viewer.as_ref().and_then(|v| v.edit.as_ref()).map_or("sin editar".into(), |e| e.state())),
                "pulsad" | "sueltad" => {
                    let q: Vec<f32> = b.split(' ').filter_map(|x| x.parse().ok()).collect();
                    let pos = pos2(q[0], q[1]);
                    self.inject.push(Event::PointerMoved(pos));
                    self.inject2 = vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed: a == "pulsad", modifiers: Modifiers::NONE }];
                }
                "elegidos" => eprintln!("[{b}] elegidos {}, menú {}, visor {:?}, completa {:?}", self.sel.len(), self.menu.is_some(), self.viewer.as_ref().map(|v| split_path(v.path()).1.to_string()), ctx.input(|i| i.viewport().fullscreen)),
                "mods" => self.demo_mods = if b == "ctrl" { Modifiers::COMMAND | Modifiers::CTRL } else if b == "shift" { Modifiers::SHIFT } else { Modifiers::NONE },
                "doble" => {
                    let q: Vec<f32> = b.split(' ').filter_map(|x| x.parse().ok()).collect();
                    let pos = pos2(q[0], q[1]);
                    self.inject.push(Event::PointerMoved(pos));
                    self.inject2 = [true, false, true, false].map(|pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }).into();
                }
                "pulsa" | "suelta" => {
                    let q: Vec<f32> = b.split(' ').filter_map(|x| x.parse().ok()).collect();
                    let pos = pos2(q[0], q[1]);
                    self.inject.push(Event::PointerMoved(pos));
                    self.inject2 = vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed: a == "pulsa", modifiers: Modifiers::NONE }];
                }
                "maximiza" => ctx.send_viewport_cmd(ViewportCommand::Maximized(num > 0.0)),
                "ventana" => eprintln!("[{b}] {:?} maximizada {:?} completa {}", ctx.content_rect().size(), ctx.input(|i| i.viewport().maximized), Self::is_full(ctx)),
                "fin" => ctx.send_viewport_cmd(ViewportCommand::Close),
                _ => eprintln!("paso desconocido: {c}"),
            }
        }
        // Las entradas sintéticas se procesan en raw_input_hook del siguiente cuadro.
        // Hay que aplicarlas antes de observar el estado del paso siguiente.
        if !self.inject.is_empty() || !self.inject2.is_empty() {ctx.request_repaint();}
        // sin pedir cuadros de más: falsearía las medidas
        let next = d.steps.first().map_or(0.02, |s| s.0 - d.start.elapsed().as_secs_f64());
        ctx.request_repaint_after_secs(next.max(0.001) as f32);
        self.demo = Some(d);
    }
}

#[derive(Clone, Copy)]
struct Grab {
    n: usize,
    button: PointerButton,
    at: Pos2,
    since: f64,
    held: bool,
}
/// Segundos con el botón quieto para elegir.
const HOLD: f64 = 0.35;

impl eframe::App for App {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn raw_input_hook(&mut self, ctx: &Context, raw: &mut egui::RawInput) {
        raw.events.append(&mut self.after);
        for event in &mut raw.events {if let Event::Paste(s)=event {*s=winutil::pasted().unwrap_or_default().replace("\r\n","\n");}}
        if self.demo.is_some() {
            // el ratón de verdad no debe cruzarse con el del guion
            raw.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone | Event::MouseWheel { .. } | Event::MouseMoved(_)));
            if self.inject.is_empty() && !self.inject2.is_empty() {
                raw.events.push(self.inject2.remove(0));
                if !self.inject2.is_empty(){ctx.request_repaint();}
            }
            raw.events.append(&mut self.inject);
            if !raw.events.is_empty() || ctx.input(|i| i.modifiers) != self.demo_mods {
                raw.events.insert(0, Event::ModifiersChanged(self.demo_mods));
            }
        }
        // Los laterales se atienden al pulsar y no llegan a la interfaz: así no cuentan como arrastre ni
        // dependen de que el ratón esté quieto
        let side = &mut self.side;
        raw.events.retain(|e| match e {
            Event::PointerButton { button: PointerButton::Extra1, pressed, .. } => {
                side.0 |= pressed;
                false
            }
            Event::PointerButton { button: PointerButton::Extra2, pressed, .. } => {
                side.1 |= pressed;
                false
            }
            _ => true,
        });
    }

    fn logic(&mut self, _: &Context, _: &mut eframe::Frame) {
        // minimizada no hace falta tener nada a mano: la memoria vuelve a Windows
        let small = self.hwnd.map_or(false, winutil::minimized);
        if small && !self.small {
            winutil::trim();
        }
        self.small = small;
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let full = ui.max_rect();
        if !self.cornered {
            if let Some(h) = winutil::hwnd() {
                winutil::edges(h, false);
                winutil::cover_all(h);
                self.hwnd = Some(h);
                self.cornered = true;
                eprintln!("ventana lista a los {:.0} ms", self.t0.elapsed().as_secs_f64() * 1e3);
            }
        }
        let fs = Self::is_full(&ctx);
        if let Some(h) = self.hwnd.filter(|_| fs != self.edgeless) {
            winutil::edges(h, fs);
            self.edgeless = fs;
        }
        // tema con transición
        let dark = match self.set.theme {
            1 => false,
            2 => true,
            _ => ctx.input(|i| i.raw.system_theme).map_or(true, |t| t == egui::Theme::Dark),
        };
        let first = self.lay_key.2 == 9;
        let t = ctx.animate_bool_with_time(Id::unique("tema-t"), dark, if first { 0.0 } else { 0.28 });
        theme::set_tint(self.set.hue, self.set.chroma);
        // el cristal sólo se pide cuando se va a ver: ni en claro ni con una foto o un video encima
        let hidden = self.viewer.as_ref().map_or(false, |v| v.covers(ctx.input(|i| i.time)));
        let want = (if dark && !hidden { self.set.glass.min(2) } else { 2 }, dark);
        if self.glass != Some(want) {
            if let Some(h) = self.hwnd {
                self.no_glass = !winutil::material(h, want.0, dark) && want.0 < 2;
                self.glass = Some(want);
            }
        }
        let mut night = theme::Theme::dark();
        if self.set.glass > 1 || self.no_glass {
            night = night.solid();
        }
        let th = theme::Theme::mix(&theme::Theme::light(), &night, t);
        if th.dark != self.th.dark || th.accent != self.th.accent || first {
            th.style(&ctx);
        }
        self.th = th;

        let t0 = Instant::now();
        let mut laps = vec![];
        let mut lap = |n: &'static str| laps.push((n, t0.elapsed().as_secs_f32() * 1e3));
        self.thumbs.poll(&ctx, &mut self.learned);
        lap("miniaturas");
        self.drain(&ctx);
        lap("mensajes");
        self.pump_player(&ctx);
        lap("motor");
        self.demo(&ctx);
        lap("guion");
        self.finish_tools(&ctx);
        if let Some(res)=self.clip_rx.as_ref().map(|rx|rx.try_recv()){
            match res{
                Err(std::sync::mpsc::TryRecvError::Empty)=>{},
                _=>{self.clip_rx=None;
                    if res.ok().flatten().is_some_and(|img|winutil::image(&img)){self.toast(&ctx,"Imagen copiada",ic::COPY);}
                    else {self.toast(&ctx,"No se pudo copiar la imagen",ic::WARN);}
                }
            }
        }
        if self.dialog.is_none() && self.menu.is_none() && self.pip.is_none(){
            if self.viewer.as_ref().is_none_or(|v|v.edit.is_none()) && self.set.hotkeys[1..].iter().enumerate().any(|(index,k)| (index==0 || self.viewer.as_ref().is_some_and(|v|crate::viewer::motor(v.path()))) && ctx.input(|i|i.events.iter().any(|e|matches!(e,Event::Key{key,pressed:true,repeat:false,modifiers,..} if modifiers.is_none()&&Some(*key)==Key::from_name(&format!("F{k}")))))) {
                let paths=if let Some(v)=self.viewer.as_ref(){vec![v.path().to_string()]}else{self.selected()};
                self.tools(&ctx,paths);
            }
            let full_key=ctx.input(|i|i.events.iter().any(|e|matches!(e,Event::Key{key,pressed:true,repeat:false,modifiers,..} if modifiers.is_none() && Some(*key)==Key::from_name(&format!("F{}",self.set.hotkeys[0])))));
            let fs=ctx.input(|i|i.viewport().fullscreen.unwrap_or(false));
            if full_key || (fs && self.viewer.is_none() && ctx.input_mut(|i|i.consume_key(Modifiers::NONE,Key::Escape))){
                Self::set_full(&ctx,!fs);
            }
        }
        // Alt+flechas y la tecla «atrás» que envían algunos ratones hacen lo mismo que los botones laterales
        let (kb, kf) = ctx.input_mut(|i| (i.consume_key(Modifiers::ALT, Key::ArrowLeft) | i.consume_key(Modifiers::NONE, Key::BrowserBack), i.consume_key(Modifiers::ALT, Key::ArrowRight)));
        let (mb, mf) = std::mem::take(&mut self.side);
        if mb || kb {
            self.back(&ctx);
        }
        if mf || kf {
            self.forward(&ctx);
        }
        if self.dirty {
            self.refilter();
        }
        lap("filtro");
        let drop: Vec<String> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path().to_str().map(String::from)).collect());
        // lo que se suelta sobre la propia app tras sacarlo de ella no se abre
        let own = self.carried.map_or(false, |t| t.elapsed().as_millis() < 1500);
        if let Some(f) = drop.first().filter(|_| !own) {
            let sub = drop.len() == 1 && ["srt", "ass", "ssa", "vtt", "sub", "sup"].iter().any(|e| ext_of(f).eq_ignore_ascii_case(e));
            match (&self.player, sub && self.viewer.is_some()) {
                (Some(_), true) => self.add_subs(&ctx, f),
                _ => self.open_files(&ctx, f.clone(), drop.clone()),
            }
        }

        let covered = self.viewer.as_ref().map_or(false, |v| v.covers(ctx.input(|i| i.time)));
        if !covered {
            backdrop(ui.painter(), full, &self.th.back);
            let live = self.viewer.is_none();
            let tb = Rect::from_min_size(full.min, vec2(full.width(), 48.0));
            let sw = 226.0 * ctx.animate_bool_with_time_and_easing(Id::unique("lado-t"), self.set.sidebar && full.width() > 840.0, 0.22, |t| ease_out(t));
            let main = Rect::from_min_max(pos2(full.left() + sw.max(8.0), tb.bottom()), full.max - vec2(8.0, 8.0));
            if sw > 1.0 {
                let r = Rect::from_min_max(pos2(full.left() + sw - 226.0, tb.bottom()), pos2(full.left() + sw, full.bottom()));
                self.sidebar(ui, r);
            }
            shadow(ui.painter(), main, 14, 18, self.th.shadow.gamma_multiply(0.45));
            ui.painter().rect(main, 14.0, self.th.panel, Stroke::new(1.0, self.th.line), StrokeKind::Outside);
            self.titlebar(ui, tb);
            let iw = 270.0 * ctx.animate_bool_with_time_and_easing(Id::unique("info-t"), self.set.info && !self.only_cards() && main.width() > 640.0, 0.22, |t| ease_out(t));
            let hd = Rect::from_min_size(main.min + vec2(18.0, 6.0), vec2(main.width() - 32.0, 48.0));
            self.header(ui, hd);
            let g = Rect::from_min_max(pos2(main.left() + 16.0, hd.bottom() + 2.0), pos2(main.right() - 2.0 - iw, main.bottom() - 2.0));
            self.grid(ui, g, live);
            if iw > 30.0 {
                self.info_panel(ui, Rect::from_min_max(pos2(main.right() - iw, hd.bottom()), main.max));
            }
        }
        if self.viewer.is_some() {
            self.viewer_ui(ui, full);
        }
        lap("galería");
        if self.demo.is_some() && laps.last().unwrap().1 > 14.0 && std::env::var_os("LIV_PERFIL").is_some() {
            eprintln!("cuadro lento: {laps:.1?}");
        }
        self.dialog_ui(ui, full);
        self.menu_ui(ui, full);
        if crate::settings::FAILED.swap(false,std::sync::atomic::Ordering::Relaxed){self.toast(&ctx,"No se pudieron guardar los ajustes",ic::WARN);}
        self.toast_ui(ui, full);
        self.frame_edges(ui, full);
        self.carry_out(&ctx);
        // egui-winit sin arboard sólo genera Paste si su búfer interno no está vacío.
        // El marcador es interno. El texto se lee de Windows al recibir el evento.
        if let Some(text)=ctx.output(|out|out.commands.iter().find_map(|cmd|match cmd{
            egui::OutputCommand::CopyText(s)=>Some(s.clone()),_=>None
        })){if !winutil::text(&text){self.toast(&ctx,"No se pudo copiar el texto",ic::WARN);}}
        if first {ctx.copy_text(" ".to_owned());
            self.lay_key.2 = 8;
        }
        ctx.input(|i| {
            if let (Some(r), Some(false), false) = (i.viewport().inner_rect, i.viewport().maximized, i.viewport().fullscreen.unwrap_or(false) || self.pip.is_some()) {
                self.set.win = [r.width(), r.height()];
            }
            if !i.viewport().fullscreen.unwrap_or(false)&&self.pip.is_none(){self.set.maximized=i.viewport().maximized.unwrap_or(false);}
        });
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.remember_pos();
        self.set.save();
        // abierta sólo para ver un archivo, la biblioteca no se ha leído: guardarla la dejaría casi vacía
        if self.loaded && self.lib_dirty.is_some() {
            let _ = self.lib.update(&data_dir().join("indice.bin"));
        }
        winutil::keep_awake(false);
        anota(&format!("cerrada tras {:.1} s ({})", self.t0.elapsed().as_secs_f32(), if self.asked_close { "botón cerrar" } else { "desde fuera: Alt+F4, barra de tareas o Windows" }));
        // Todo está guardado. Salida directa: la normal ejecuta la limpieza de cada DLL con los hilos ya
        // muertos, y ahí el motor o el controlador de video pueden quedarse esperando para siempre.
        winutil::quit();
    }
}

pub fn rgbc(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// Minúsculas y sin tildes, para buscar y ordenar.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            _ => c,
        })
        .collect()
}

/// Recorte centrado para llenar un marco de otra proporción.
pub fn cover(img: f32, frame: f32, zoom: f32) -> Rect {
    let (w, h) = if img > frame { (frame / img, 1.0) } else { (1.0, img / frame) };
    Rect::from_center_size(pos2(0.5, 0.5), vec2(w, h) / zoom)
}

pub fn spinner(p: &Painter, c: Pos2, r: f32, col: Color32, t: f64) {
    let n = 26;
    let a0 = t as f32 * 5.0;
    let pts: Vec<Pos2> = (0..=n).map(|i| c + Vec2::angled(a0 + i as f32 / n as f32 * 4.4) * r).collect();
    p.add(Shape::line(pts, Stroke::new((r * 0.24).max(1.8), col)));
}

pub fn path_key(ui:&Ui)->bool{
    ui.input(|i|i.events.iter().any(|e|matches!(e,Event::Key{key:Key::C,pressed:true,repeat:false,modifiers:m,..} if (m.ctrl||m.command)&&m.shift&&!m.alt)))
}
fn tile_fit(q:Rect,aspect:f32,mode:u8,hover:f32)->(Rect,Rect){
    if mode==2{return (q,cover(aspect,q.aspect_ratio(),1.0+hover*0.045))}
    let w=q.width().min(q.height()*aspect);
    (Rect::from_center_size(q.center(),vec2(w,w/aspect)),Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)))
}
#[test]fn encaje_completo(){
    for a in [0.1,0.56,1.,1.8,8.] {for m in [0,1,3]{
        let q=Rect::from_min_size(Pos2::ZERO,vec2(210.,180.));
        let (r,uv)=tile_fit(q,a,m,1.);
        assert!(q.expand(0.001).contains_rect(r)&&(r.aspect_ratio()-a).abs()<0.001&&uv.size()==vec2(1.,1.));
    }}
}

impl App{
    fn tools(&mut self,ctx:&Context,mut paths:Vec<String>){
        if self.tool_rx.is_some(){return self.toast(ctx,"Hay una ventana de herramientas abierta",ic::WARN)}
        let viewing=self.viewer.is_some();
        let video=self.viewer.as_ref().is_some_and(|v|crate::viewer::motor(v.path()));
        if paths.is_empty(){return self.toast(ctx,"Selecciona archivos o abre un vídeo",ic::WARN)}

        let mut times=[None;4];
        if video{if let Some(p)=&self.player{
            times=["time-pos","duration","ab-loop-a","ab-loop-b"].map(|k|p.f(k));
            p.pause(true);
        }}
        paths.retain(|s|!self.lib.find(s).is_some_and(|i|self.lib.items[i as usize].cloud));
        if paths.is_empty(){return self.toast(ctx,"Los archivos solo están en la nube",ic::WARN)}
        let (tx,rx)=std::sync::mpsc::channel();
        self.tool_rx=Some(rx);
        let private=self.set.private;
        let c=ctx.clone();
        std::thread::spawn(move||{
            use std::process::{Command,Stdio};
            use std::os::windows::process::CommandExt;
            let run=||->std::io::Result<serde_json::Value>{
                let exe=std::env::current_exe()?;
                let script=exe.with_file_name("LivTools.py");
                let py=std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Programs/Python/Python312/python.exe");
                let helper=exe.with_file_name("Herramientas").join("LivTools.exe");
                let mut command=if helper.is_file(){Command::new(helper)}else{
                    let system=std::path::PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_default()).join("Python312/python.exe");
                    let interpreter=[py,system].into_iter().find(|p|p.is_absolute()&&p.is_file()).ok_or_else(||std::io::Error::other("Instala Python 3.12 o usa Liv completo"))?;
                    let mut python=Command::new(interpreter);
                    python.args(["-I","-X","utf8"]).arg(script);python
                };
                let mut proc=command.current_dir(exe.parent().unwrap()).env("LIV_BIN",exe.parent().unwrap())
                    .creation_flags(0x08000000).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
                serde_json::to_writer(proc.stdin.take().unwrap(),&serde_json::json!({"paths":paths,"viewing":viewing,"private":private,"video":video,"times":times,"data":data_dir()}))?;
                let result=proc.wait_with_output()?;
                if !result.status.success(){return Err(std::io::Error::other("No se pudieron iniciar las herramientas de Liv"))}
                Ok(serde_json::from_slice(&result.stdout)?)
            };
            let _=tx.send(run().map_err(|e|e.to_string()));c.request_repaint();
        });
    }
    fn finish_tools(&mut self,ctx:&Context){
        let Some(rx)=&self.tool_rx else{return};
        let r=match rx.try_recv(){Ok(r)=>r,Err(std::sync::mpsc::TryRecvError::Empty)=>return,_=>Err("Se interrumpió el asistente".into())};
        self.tool_rx=None;
        let x=match r{Ok(x)=>x,Err(e)=>return self.toast(ctx,e,ic::WARN)};
        if let Some(ops)=x["renames"].as_array().filter(|a|!a.is_empty()){
            for op in ops{
                if let (Some(a),Some(b))=(op[0].as_str(),op[1].as_str()){
                    if self.set.favorites.remove(a){self.set.favorites.insert(b.into());}
                    if let Some(t)=self.set.resume.remove(a){self.set.resume.insert(b.into(),t);}
                    let d=data_dir().join("Proyectos");
                    let project=|s:&str|d.join(format!("{:016x}.json",hash_full(s)));
                    if !project(b).exists(){let _=std::fs::rename(project(a),project(b));}
                }
            }
            self.set.save();self.rescan();
        }
        if let Some(t)=x["seek"].as_f64(){
            if let Some(p)=self.player.as_ref().filter(|_|self.viewer.as_ref().is_some_and(|v|Some(v.path())==x["path"].as_str())){
                p.seek(t);p.pause(false);
            }
        }
        if let Some(q)=x["queue"].as_array(){
            let paths:Vec<_>=q.iter().filter_map(|v|v.as_str()).filter(|p|Path::new(p).is_file()).map(String::from).collect();
            if !paths.is_empty()&&self.viewer.is_none(){self.ensure_player(ctx);self.viewer=Some(Viewer::new(paths,0,None,ctx.input(|i|i.time)));}
        }
    }
}
