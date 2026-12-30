//! Explora los discos en paralelo, vigila cambios y lee metadatos en segundo plano.
use crate::model::*;
use crate::probe;
use std::collections::{HashMap, HashSet};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};

pub enum Msg {
    /// Biblioteca completa o parcial (primera pasada).
    Library { lib: Library, done: bool, secs: f32 },
    Probed(Vec<(u64, probe::Meta)>),
    /// Lo mismo, de algo que está a la vista o a punto.
    Near(u64, probe::Meta),
    Changed { upserts: Vec<(String, Item)>, removed: Vec<String> },
    /// Rutas borradas o movidas que pueden ser carpetas: se va todo lo que hubiera dentro.
    Gone(Vec<String>),
    /// Repaso terminado: lo nuevo y lo quitado ya se avisó por el camino.
    Done { secs: f32 },
    Rescan,
}

#[derive(Clone, Default)]
pub struct ScanCfg {
    pub roots: Vec<String>,
    pub hidden: Vec<String>,
    pub system: bool,
    pub min_kb: u32,
}

const SKIP: &[&str] = &[
    "windows", "program files", "program files (x86)", "programdata", "appdata", "$recycle.bin",
    "system volume information", "node_modules", "__pycache__", "site-packages", "recovery", "perflogs",
    "steamlibrary", "steamapps", "riot games", "epic games", "msocache", "$windows.~bt", "$windows.~ws", "windows.old",
    "windowsapps", "xboxgames", "application data",
];
/// Carpetas con punto que sí guardan fotos (estados de WhatsApp, escáneres, editores…).
const DOT_OK: &[&str] = &[".statuses", ".images", ".image", ".media", ".photos", ".fotos", ".videos", ".video", ".shared", ".camera", ".pictures", ".dcim"];
/// Recursos gráficos de programas: miles de iconos que no son fotos de nadie.
const RES: &[&str] = &["drawable", "mipmap"];

pub fn drives() -> Vec<(String, u32)> {
    let m = unsafe { GetLogicalDrives() };
    (0..26)
        .filter(|i| m >> i & 1 == 1)
        .filter_map(|i| {
            let r = format!("{}:\\", (b'A' + i as u8) as char);
            let t = unsafe { GetDriveTypeW(&windows::core::HSTRING::from(&r)) };
            (t == 2 || t == 3).then_some((r, t))
        })
        .collect()
}

static VOLS: Mutex<std::collections::BTreeMap<char, String>> = Mutex::new(std::collections::BTreeMap::new());
/// Aprende el nombre de cada disco («Backup»). Fuera del hilo de la ventana: un disco dormido tarda en contestar.
fn learn_names() {
    for (r, _) in drives() {
        let mut b = [0u16; 261];
        let ok = unsafe { windows::Win32::Storage::FileSystem::GetVolumeInformationW(&windows::core::HSTRING::from(&r), Some(&mut b), None, None, None, None) };
        let n = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]);
        if ok.is_ok() && !n.trim().is_empty() {
            VOLS.lock().unwrap().insert(r.chars().next().unwrap_or('?'), n.trim().into());
        }
    }
}
/// «Backup (E:)», o «Disco E:» si no tiene nombre.
pub fn drive_name(c: char) -> String {
    let c = c.to_ascii_uppercase();
    VOLS.lock().unwrap().get(&c).map_or_else(|| format!("Disco {c}:"), |n| format!("{n} ({c}:)"))
}

pub fn skip_dir(name: &str) -> bool {
    let head = |p: &str| name.get(..p.len()).map_or(false, |h| h.eq_ignore_ascii_case(p));
    (name.starts_with('.') && !DOT_OK.iter().any(|s| s.eq_ignore_ascii_case(name))) || RES.iter().any(|r| head(r)) || SKIP.iter().any(|s| s.eq_ignore_ascii_case(name))
}

fn hidden(cfg: &ScanCfg, path: &str) -> bool {
    cfg.hidden.iter().any(|h| {
        let h = h.trim_end_matches('\\');
        path.len() >= h.len()
            && path.is_char_boundary(h.len())
            && path[..h.len()].eq_ignore_ascii_case(h)
            && (path.len() == h.len() || path.as_bytes()[h.len()] == b'\\')
    })
}

pub fn accepts(cfg: &ScanCfg, path: &str) -> bool {
    let (dir, _) = split_path(path);
    if hidden(cfg, dir) || (!cfg.roots.is_empty() && !cfg.roots.iter().any(|r| under(dir, r))) {
        return false;
    }
    // si la raíz se eligió a mano, sólo cuenta lo que hay por debajo de ella
    let from = cfg.roots.iter().filter(|r| under(dir, r)).map(|r| r.trim_end_matches('\\').len()).max().unwrap_or(0);
    cfg.system || !dir[from..].split('\\').skip(1).any(skip_dir)
}

pub fn under(dir: &str, root: &str) -> bool {
    let r = root.trim_end_matches('\\');
    dir.len() >= r.len()
        && dir.is_char_boundary(r.len())
        && dir[..r.len()].eq_ignore_ascii_case(r)
        && (dir.len() == r.len() || dir.as_bytes()[r.len()] == b'\\')
}

/// Diferencia UTC→local en segundos.
pub fn tz() -> i64 {
    static T: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *T.get_or_init(|| unsafe {
        let mut z = Default::default();
        let r = windows::Win32::System::Time::GetTimeZoneInformation(&mut z);
        -60 * (z.Bias + if r == 2 { z.DaylightBias } else { z.StandardBias }) as i64
    })
}

fn ft(t: u64) -> i64 {
    (t / 10_000_000) as i64 - 11_644_473_600 + tz()
}

pub fn make_item(name: &str, kind: Kind, md: &std::fs::Metadata) -> Item {
    item_named(name.into(), kind, md)
}
fn item_named(name: Name, kind: Kind, md: &std::fs::Metadata) -> Item {
    let mtime = ft(md.last_write_time());
    let born = ft(md.creation_time());
    let base = if born > 0 { mtime.min(born) } else { mtime };
    Item {
        dir: 0,
        name,
        kind,
        size: md.file_size(),
        mtime,
        date: fecha_en_nombre(&name).filter(|d| *d < mtime + 86400 * 2).unwrap_or(base),
        w: 0,
        h: 0,
        dur: 0.0,
        probed: false,
        cloud: md.file_attributes() & 0x0040_0000 != 0,
    }
}

/// Un disco: sus carpetas pendientes y lo que va saliendo.
struct Walk {
    /// (carpeta, con sus subcarpetas) y cuántas hay a medias
    q: Mutex<(Vec<(String, bool)>, usize)>,
    cv: Condvar,
    out: Mutex<Vec<(String, Vec<Item>)>>,
    /// lo que no estaba en la biblioteca o ha cambiado
    fresh: Mutex<Vec<(String, Item)>>,
    /// sin extensión clara: (carpeta, nombre, huella); se miran por dentro al final
    doubt: Mutex<Vec<(String, String, u64)>>,
    left: AtomicUsize,
}

#[derive(Default)]
struct Listing {
    subs: Vec<String>,
    items: Vec<Item>,
    doubt: Vec<(String, u64)>,
}

/// Lee una carpeta. Lo ya conocido conserva lo que se averiguó de él.
fn list(dir: &str, cfg: &ScanCfg, known: &Library, no: &HashSet<u64>) -> Listing {
    let mut l = Listing::default();
    let Ok(rd) = std::fs::read_dir(if dir.ends_with(':') { format!("{dir}\\") } else { dir.to_string() }) else { return l };
    for e in rd.flatten() {
        let Ok(t) = e.file_type() else { continue };
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        if t.is_dir() {
            if !cfg.system {
                if skip_dir(name) {
                    continue;
                }
                if e.metadata().map_or(false, |m| m.file_attributes() & 6 != 0) {
                    continue; // oculta o de sistema
                }
            }
            let p = join(dir, name);
            if !hidden(cfg, &p) {
                l.subs.push(p);
            }
        } else if t.is_file() {
            let k = kind_of(name);
            if k.is_none() && !doubtful(name) {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            let k = match k {
                Some(k) => k,
                None => {
                    if md.file_size() < 8192 || md.file_attributes() & 0x0040_0000 != 0 {
                        continue;
                    }
                    let ph = path_hash(dir, name);
                    let key = media_key(ph, md.file_size(), ft(md.last_write_time()));
                    if let Some(o) = same_file(known, ph, &md) {
                        remember_kind(ph, o.kind);
                        o.kind
                    } else {
                        if !no.contains(&key) {
                            l.doubt.push((name.to_string(), key));
                        }
                        continue;
                    }
                }
            };
            if md.file_size() == 0 || (k == Kind::Photo && md.file_size() < min_bytes(name, cfg.min_kb)) {
                continue;
            }
            // lo ya conocido conserva su nombre guardado y lo que se averiguó de él
            let ph = path_hash(dir, name);
            l.items.push(match known.by_hash(ph).map(|i| &known.items[i as usize]).filter(|o| *o.name == *name) {
                Some(o) if o.size == md.file_size() && o.mtime == ft(md.last_write_time()) => Item { kind: k, cloud: md.file_attributes() & 0x0040_0000 != 0, ..o.clone() },
                Some(o) => item_named(o.name, k, &md),
                None => make_item(name, k, &md),
            });
        }
    }
    l
}

/// Lo que comparten los hilos de un repaso.
struct Pass<'a> {
    cfg: &'a ScanCfg,
    stop: &'a AtomicBool,
    found: &'a AtomicUsize,
    known: &'a Library,
    no: &'a HashSet<u64>,
    /// qué se ha vuelto a ver de la biblioteca; lo que falte al acabar un disco ya no existe
    seen: &'a [AtomicBool],
    dirs: &'a HashSet<String>,
    first: bool,
}

fn walk_worker(w: &Walk, x: &Pass) {
    loop {
        let (dir, deep) = {
            let mut g = w.q.lock().unwrap();
            loop {
                if x.stop.load(Relaxed) {
                    return;
                }
                if let Some(d) = g.0.pop() {
                    g.1 += 1;
                    break d;
                }
                if g.1 == 0 {
                    w.cv.notify_all();
                    return;
                }
                g = w.cv.wait(g).unwrap();
            }
        };
        let l = list(&dir, x.cfg, x.known, x.no);
        if deep {
            x.found.fetch_add(l.items.len(), Relaxed);
            if !l.doubt.is_empty() {
                w.doubt.lock().unwrap().extend(l.doubt.into_iter().map(|(n, k)| (dir.clone(), n, k)));
            }
        }
        if x.first {
            if !l.items.is_empty() {
                w.out.lock().unwrap().push((dir, l.items));
            }
        } else {
            let mut new = vec![];
            for it in l.items {
                let old = x.known.by_hash(path_hash(&dir, &it.name));
                if let Some(i) = old {
                    x.seen[i as usize].store(true, Relaxed);
                }
                if old.map(|i| &x.known.items[i as usize]).map_or(true, |o| !same_item(o, &it)) {
                    new.push((dir.clone(), it));
                }
            }
            if !new.is_empty() {
                w.fresh.lock().unwrap().append(&mut new);
            }
        }
        let mut g = w.q.lock().unwrap();
        // en las que se miran antes de tiempo sólo se entra a lo que sea nuevo: el resto ya llegará
        g.0.extend(l.subs.into_iter().filter(|s| deep || !x.dirs.contains(&s.to_ascii_lowercase())).map(|s| (s, true)));
        g.1 -= 1;
        drop(g);
        w.cv.notify_all();
    }
}

/// El mismo archivo, sin cambios que se vean en la carpeta.
pub fn same_item(a: &Item, b: &Item) -> bool {
    a.size == b.size && a.mtime == b.mtime && a.kind == b.kind && a.cloud == b.cloud && *a.name == *b.name
}

/// Carpetas de la biblioteca y todas las que las contienen, en minúsculas.
fn all_dirs(l: &Library) -> HashSet<String> {
    let mut v = HashSet::new();
    for d in &l.dirs {
        let mut d = d.trim_end_matches('\\').to_ascii_lowercase();
        while v.insert(d.clone()) {
            match d.rfind('\\') {
                Some(i) => d.truncate(i),
                None => break,
            }
        }
    }
    v
}

/// Las carpetas con archivos más recientes de cada disco: es donde suele aparecer lo nuevo.
fn hot_dirs(l: &Library, per_disk: usize) -> Vec<String> {
    let mut at = vec![i64::MIN; l.dirs.len()];
    for i in &l.items {
        let a = &mut at[i.dir as usize];
        *a = i.mtime.max(*a);
    }
    let mut v: Vec<usize> = (0..at.len()).filter(|i| at[*i] > i64::MIN).collect();
    v.sort_by_key(|i| std::cmp::Reverse(at[*i]));
    let mut n: HashMap<u8, usize> = HashMap::new();
    v.retain(|i| {
        let c = n.entry(l.dirs[*i].bytes().next().unwrap_or(0).to_ascii_uppercase()).or_default();
        *c += 1;
        *c <= per_disk
    });
    v.into_iter().map(|i| l.dirs[i].to_string()).collect()
}

fn same_file<'a>(l: &'a Library, h: u64, md: &std::fs::Metadata) -> Option<&'a Item> {
    l.by_hash(h).map(|i| &l.items[i as usize]).filter(|o| o.size == md.file_size() && o.mtime == ft(md.last_write_time()))
}

fn build(parts: &[(String, Vec<Item>)]) -> Library {
    let mut l = Library::default();
    l.dirs.reserve_exact(parts.len());
    l.items.reserve_exact(parts.iter().map(|p| p.1.len()).sum());
    for (d, its) in parts {
        let dir = l.dirs.len() as u32;
        l.dirs.push(d.as_str().into());
        l.items.extend(its.iter().map(|i| Item { dir, ..i.clone() }));
    }
    l.reindex();
    l
}

pub struct Scanner {
    pub running: Arc<AtomicBool>,
    pub found: Arc<AtomicUsize>,
    epoch: Arc<AtomicU64>,
    tx: Sender<Msg>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Scanner {
    pub fn new(tx: Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Scanner { running: Default::default(), found: Default::default(), epoch: Default::default(), tx, wake }
    }

    /// Explora todo. `old` aporta los metadatos ya conocidos; con biblioteca vacía va mostrando avances.
    /// Con biblioteca, avisa de lo nuevo según aparece, empezando por `near` y las carpetas con actividad reciente.
    pub fn start(&self, cfg: ScanCfg, old: &Library, near: Vec<String>) {
        let ep = self.epoch.fetch_add(1, SeqCst) + 1;
        let known = old.clone();
        let first = known.items.is_empty();
        let (tx, wake, epoch) = (self.tx.clone(), self.wake.clone(), self.epoch.clone());
        let (running, found) = (self.running.clone(), self.found.clone());
        running.store(true, SeqCst);
        found.store(0, SeqCst);
        let wk = wake.clone();
        std::thread::spawn(move || {
            learn_names();
            wk();
        });
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let no_file = data_dir().join("descartados.bin");
            let mut no: HashSet<u64> = std::fs::read(&no_file).map(|b| b.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect()).unwrap_or_default();
            let stop = AtomicBool::new(false);
            // un grupo de hilos por disco: un disco lento no frena a los demás
            let mut groups: HashMap<char, Vec<(String, bool)>> = HashMap::new();
            let disk = |r: &str| r.chars().next().unwrap_or('C').to_ascii_uppercase();
            let roots = if cfg.roots.is_empty() { drives().into_iter().map(|d| d.0).collect() } else { cfg.roots.clone() };
            for r in roots {
                groups.entry(disk(&r)).or_default().push((r, true));
            }
            let dirs = all_dirs(&known);
            // la cola se vacía por el final: lo que corre más prisa va lo último
            let mut soon = HashSet::new();
            let soon: Vec<String> = near.into_iter().chain(hot_dirs(&known, 150)).filter(|d| soon.insert(d.to_ascii_lowercase())).collect();
            for d in soon.into_iter().rev() {
                if accepts(&cfg, &join(&d, "x")) {
                    if let Some(g) = groups.get_mut(&disk(&d)) {
                        g.push((d, false));
                    }
                }
            }
            const HANDS: usize = 5;
            let (letters, walks): (Vec<char>, Vec<Walk>) = groups
                .into_iter()
                .map(|(c, r)| (c, Walk { q: Mutex::new((r, 0)), cv: Condvar::new(), out: Default::default(), fresh: Default::default(), doubt: Default::default(), left: AtomicUsize::new(HANDS) }))
                .unzip();
            let seen: Vec<AtomicBool> = known.items.iter().map(|_| AtomicBool::new(false)).collect();
            let pass = Pass { cfg: &cfg, stop: &stop, found: &found, known: &known, no: &no, seen: &seen, dirs: &dirs, first };
            let mut parts: Vec<(String, Vec<Item>)> = vec![];
            let mut jobs: Vec<Job> = vec![];
            let mut job = |d: &str, i: &Item| {
                if !i.probed && !i.cloud && (i.kind == Kind::Photo || i.w == 0) {
                    jobs.push((path_hash(d, &i.name), join(d, &i.name), i.kind == Kind::Video));
                }
            };
            // lo que estaba en la biblioteca y no se ha vuelto a ver
            let lost = |of: &dyn Fn(char) -> bool| -> Vec<String> {
                (0..known.items.len()).filter(|&i| !seen[i].load(Relaxed) && of(disk(known.dir(i as u32)))).map(|i| known.path(i as u32)).collect()
            };
            std::thread::scope(|s| {
                for w in &walks {
                    for _ in 0..HANDS {
                        s.spawn(|| {
                            walk_worker(w, &pass);
                            w.left.fetch_sub(1, SeqCst);
                        });
                    }
                }
                let mut last = Instant::now();
                let mut wait = Duration::from_millis(250);
                let mut over = vec![false; walks.len()];
                while over.iter().any(|o| !o) {
                    std::thread::sleep(Duration::from_millis(15));
                    if epoch.load(SeqCst) != ep {
                        stop.store(true, SeqCst);
                        walks.iter().for_each(|w| w.cv.notify_all());
                    }
                    let mut gone = vec![];
                    let mut end = false;
                    for (k, w) in walks.iter().enumerate() {
                        if !over[k] && w.left.load(SeqCst) == 0 {
                            over[k] = true;
                            end = true;
                            if !stop.load(SeqCst) && !first {
                                gone.append(&mut lost(&|c| c == letters[k]));
                            }
                        }
                    }
                    if stop.load(SeqCst) || !(end || last.elapsed() > wait) {
                        continue;
                    }
                    if first {
                        walks.iter().for_each(|w| parts.append(&mut w.out.lock().unwrap()));
                        if !parts.is_empty() && over.iter().any(|o| !o) {
                            let _ = tx.send(Msg::Library { lib: build(&parts), done: false, secs: 0.0 });
                            wake();
                        }
                    } else {
                        let up: Vec<(String, Item)> = walks.iter().flat_map(|w| std::mem::take(&mut *w.fresh.lock().unwrap())).collect();
                        up.iter().for_each(|(d, i)| job(d, i));
                        if !up.is_empty() || !gone.is_empty() {
                            let _ = tx.send(Msg::Changed { upserts: up, removed: gone });
                            wake();
                        }
                    }
                    last = Instant::now();
                    wait = (wait * 2).min(Duration::from_secs(if first { 3 } else { 1 }));
                }
            });
            if epoch.load(SeqCst) != ep {
                return;
            }
            let secs = t0.elapsed().as_secs_f32();
            if first {
                walks.iter().for_each(|w| parts.append(&mut w.out.lock().unwrap()));
                parts.sort_by(|a, b| a.0.cmp(&b.0));
                let lib = build(&parts);
                drop(parts);
                lib.items.iter().for_each(|i| job(&lib.dirs[i.dir as usize], i));
                let _ = tx.send(Msg::Library { lib, done: true, secs });
            } else {
                // discos que ya no están o que se quitaron de los ajustes
                let gone = lost(&|c| !letters.contains(&c));
                if !gone.is_empty() {
                    let _ = tx.send(Msg::Changed { upserts: vec![], removed: gone });
                }
                known.items.iter().zip(&seen).filter(|(_, s)| s.load(Relaxed)).for_each(|(i, _)| job(&known.dirs[i.dir as usize], i));
                let _ = tx.send(Msg::Done { secs });
            }
            running.store(false, SeqCst);
            wake();
            drop((seen, dirs, known));
            // los dudosos, cada disco por su lado
            let bad = Mutex::new(vec![]);
            std::thread::scope(|s| {
                for w in &walks {
                    let (bad, tx, wake, epoch) = (&bad, tx.clone(), &wake, &epoch);
                    s.spawn(move || {
                        let (mut up, mut no) = (vec![], vec![]);
                        for (d, n, key) in w.doubt.lock().unwrap().drain(..) {
                            if epoch.load(Relaxed) != ep {
                                return;
                            }
                            let p = join(&d, &n);
                            match (sniff(&p), std::fs::metadata(&p)) {
                                (Some(k), Ok(md)) => {
                                    remember_kind(path_hash(&d, &n), k);
                                    let mut it = make_item(&n, k, &md);
                                    if k == Kind::Photo {
                                        probe::probe(Path::new(&p), &n).apply(&mut it);
                                    }
                                    up.push((d, it));
                                }
                                (None, Ok(_)) => no.push(key),
                                _ => {}
                            }
                        }
                        if !up.is_empty() {
                            anota(&format!("reconocidos por contenido: {}", up.len()));
                            let _ = tx.send(Msg::Changed { upserts: up, removed: vec![] });
                            wake();
                        }
                        bad.lock().unwrap().append(&mut no);
                    });
                }
            });
            let bad = bad.into_inner().unwrap();
            if !bad.is_empty() {
                no.extend(bad);
                let _ = std::fs::write(&no_file, no.iter().flat_map(|k| k.to_le_bytes()).collect::<Vec<u8>>());
            }
            probe_all(jobs, &tx, &*wake, &epoch, ep);
        });
    }
}

/// Huella de la ruta, ruta, y si es video.
pub type Job = (u64, String, bool);
fn measure(j: &Job) -> probe::Meta {
    if j.2 { probe::video(Path::new(&j.1)) } else { probe::probe(Path::new(&j.1), "") }
}

/// Mide enseguida lo que se está a punto de ver; lo último pedido va primero.
pub struct Near {
    q: Arc<(Mutex<Vec<Job>>, std::sync::Condvar)>,
    asked: HashSet<u64>,
}
impl Near {
    pub fn new(tx: Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>) -> Near {
        let q: Arc<(Mutex<Vec<Job>>, std::sync::Condvar)> = Default::default();
        for _ in 0..4 {
            let (q, tx, wake) = (q.clone(), tx.clone(), wake.clone());
            std::thread::spawn(move || loop {
                let mut g = q.0.lock().unwrap();
                let j = loop {
                    match g.pop() {
                        Some(j) => break j,
                        None => g = q.1.wait(g).unwrap(),
                    }
                };
                drop(g);
                if tx.send(Msg::Near(j.0, measure(&j))).is_err() {
                    return;
                }
                wake();
            });
        }
        Near { q, asked: HashSet::new() }
    }
    pub fn forget(&mut self) {
        self.asked.clear();
    }
    /// `ids` en orden de importancia; cada archivo se mide una sola vez.
    pub fn want(&mut self, ids: impl Iterator<Item = (u64, u32)>, job: impl Fn(u32) -> (String, bool)) {
        let new: Vec<_> = ids.filter(|(h, _)| self.asked.insert(*h)).map(|(h, i)| (h, job(i))).collect();
        if !new.is_empty() {
            self.q.0.lock().unwrap().extend(new.into_iter().rev().map(|(h, (p, v))| (h, p, v)));
            self.q.1.notify_all();
        }
    }
}

/// Lee dimensiones y fecha EXIF con prioridad de fondo, un puñado de hilos por disco.
fn probe_all(jobs: Vec<Job>, tx: &Sender<Msg>, wake: &(dyn Fn() + Send + Sync), epoch: &AtomicU64, ep: u64) {
    let mut by: HashMap<u8, Vec<_>> = HashMap::new();
    for j in jobs {
        by.entry(j.1.as_bytes()[0].to_ascii_uppercase()).or_default().push(j);
    }
    std::thread::scope(|s| {
        for v in by.values() {
            let next = Arc::new(AtomicUsize::new(0));
            for _ in 0..3 {
                let next = next.clone();
                let tx = tx.clone();
                s.spawn(move || {
                    unsafe {
                        use windows::Win32::System::Threading::*;
                        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
                    }
                    let mut out = vec![];
                    let mut last = Instant::now();
                    while epoch.load(Relaxed) == ep {
                        let Some(j) = v.get(next.fetch_add(1, Relaxed)) else { break };
                        out.push((j.0, measure(j)));
                        if last.elapsed() > Duration::from_secs(2) {
                            let _ = tx.send(Msg::Probed(std::mem::take(&mut out)));
                            wake();
                            last = Instant::now();
                        }
                    }
                    let _ = tx.send(Msg::Probed(out));
                    wake();
                });
            }
        }
    });
}

enum Seen {
    File(String),
    /// Ni foto ni video por su nombre: puede ser una carpeta.
    Other(String),
    Lost,
}

/// Vigila los discos y agrupa los cambios.
pub fn watch(cfg: Arc<Mutex<ScanCfg>>, tx: Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>) {
    use notify::{EventKind, RecursiveMode, Watcher};
    std::thread::spawn(move || {
        let (etx, erx) = std::sync::mpsc::channel::<Seen>();
        let c2 = cfg.clone();
        let mut w = match notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
            let Ok(e) = r else { return };
            if e.need_rescan() {
                let _ = etx.send(Seen::Lost); // hubo tantos cambios a la vez que Windows no los contó todos
                return;
            }
            use notify::event::{ModifyKind::Name, RenameMode};
            let (came, left) = match e.kind {
                EventKind::Access(_) => return,
                EventKind::Create(_) => (true, false),
                EventKind::Remove(_) => (false, true),
                EventKind::Modify(Name(RenameMode::From)) => (false, true),
                EventKind::Modify(Name(RenameMode::To)) => (true, false),
                EventKind::Modify(Name(_)) => (true, true),
                _ => (false, false),
            };
            for p in e.paths {
                let Some(s) = p.to_str() else { continue };
                let media = kind_of(split_path(s).1).is_some();
                if (media || came || left) && accepts(&c2.lock().unwrap(), s) {
                    let _ = etx.send(if media { Seen::File(s.to_owned()) } else { Seen::Other(s.to_owned()) });
                }
            }
        }) {
            Ok(w) => w,
            Err(_) => return,
        };
        let mut watching:Vec<String>=vec![];
        loop {
            let roots=cfg.lock().unwrap().roots.clone();
            let next=if roots.is_empty(){drives().into_iter().filter(|d| d.1==3).map(|d|d.0).collect()}else{roots};
            for r in &watching{if !next.contains(r){let _=w.unwatch(Path::new(r));}}
            for r in &next{if !watching.contains(r){let _=w.watch(Path::new(r),RecursiveMode::Recursive);}}
            watching=next;
            let ev=match erx.recv_timeout(Duration::from_secs(3)){
                Ok(ev)=>ev, Err(std::sync::mpsc::RecvTimeoutError::Timeout)=>continue,Err(_)=>break
            };
            let (mut set, mut other, mut rescan) = (HashSet::new(), HashSet::new(), false);
            let t0 = Instant::now();
            let mut push = |e: Seen| match e {
                Seen::File(p) => drop(set.insert(p)),
                Seen::Other(p) => drop(other.insert(p)),
                Seen::Lost => rescan = true,
            };
            push(ev);
            while t0.elapsed() < Duration::from_millis(1500) {
                match erx.recv_timeout(Duration::from_millis(250)) {
                    Ok(e) => push(e),
                    Err(_) => break,
                }
            }
            // sin extensión de foto o video: sólo importa si es una carpeta que llega o que se va
            let (mut came, mut gone) = (vec![], vec![]);
            for p in other {
                match std::fs::metadata(&p) {
                    Ok(m) if m.is_dir() => {
                        // «skip_dir» de la propia carpeta: accepts sólo mira las que la contienen
                        if accepts(&cfg.lock().unwrap(), &join(&p, "x")) {
                            came.push(p);
                        }
                    }
                    Ok(_) => {}
                    Err(_) => gone.push(p),
                }
            }
            if !gone.is_empty() {
                let _ = tx.send(Msg::Gone(gone));
            }
            let c = cfg.lock().unwrap().clone();
            let (none, no) = (Library::default(), HashSet::new());
            let mut n = 0;
            while let Some(d) = came.pop() {
                let l = list(&d, &c, &none, &no);
                came.extend(l.subs);
                let up: Vec<_> = l
                    .items
                    .into_iter()
                    .map(|mut i| {
                        n += 1;
                        if n < 400 && i.kind == Kind::Photo && !i.cloud {
                            probe::probe(Path::new(&join(&d, &i.name)), &i.name).apply(&mut i);
                        }
                        (d.clone(), i)
                    })
                    .collect();
                if !up.is_empty() {
                    let _ = tx.send(Msg::Changed { upserts: up, removed: vec![] });
                    wake();
                }
            }
            let (min, mut up, mut rm) = (cfg.lock().unwrap().min_kb, vec![], vec![]);
            for p in set {
                let (dir, name) = split_path(&p);
                match (std::fs::metadata(&p), kind_of(name)) {
                    (Ok(md), Some(k)) if md.is_file() => {
                        if md.file_size() > 0 && (k == Kind::Video || md.file_size() >= min_bytes(name, min)) {
                            let mut it = make_item(name, k, &md);
                            if k == Kind::Photo && !it.cloud {
                                probe::probe(Path::new(&p), name).apply(&mut it);
                            }
                            up.push((dir.to_owned(), it));
                        }
                    }
                    _ => rm.push(p),
                }
            }
            if !up.is_empty() || !rm.is_empty() {
                let _ = tx.send(Msg::Changed { upserts: up, removed: rm });
            }
            if rescan {
                let _ = tx.send(Msg::Rescan);
            }
            wake();
        }
    });
}

/// Peso mínimo para no llenar la galería de iconos; los formatos modernos comprimen mucho más.
fn min_bytes(name: &str, kb: u32) -> u64 {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let modern = matches!(ext.as_str(), "avif" | "jxl" | "heic" | "heif" | "hif" | "webp");
    kb as u64 * if modern { 256 } else { 1024 }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Un repaso con biblioteca previa avisa de lo nuevo y de lo que falta, y no toca lo demás.
    #[test]
    fn repaso_por_cambios() {
        let base = std::env::temp_dir().join(format!("liv-repaso-{}", std::process::id()));
        let b = base.to_str().unwrap().to_string();
        let put = |p: &str, n: usize| {
            let f = base.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, vec![7u8; n]).unwrap();
        };
        put("a\\1.mp4", 9000);
        put("a\\2.mp4", 9000);
        put("b.c\\d\\3.mp4", 9000);
        let cfg = ScanCfg { roots: vec![b.clone()], system: true, ..Default::default() };
        let run = |lib: &mut Library| {
            let (tx, rx) = std::sync::mpsc::channel();
            Scanner::new(tx, Arc::new(|| ())).start(cfg.clone(), lib, vec![]);
            let (mut up, mut rm) = (vec![], vec![]);
            while let Ok(m) = rx.recv_timeout(Duration::from_secs(20)) {
                match m {
                    Msg::Library { lib: l, done, .. } => {
                        *lib = l;
                        if done { break }
                    }
                    Msg::Changed { upserts, removed } => {
                        for (d, i) in upserts { up.push(i.name.to_string()); lib.upsert(&d, i); }
                        for p in removed { rm.push(p.clone()); lib.remove(&p); }
                    }
                    Msg::Done { .. } => break,
                    _ => {}
                }
            }
            up.sort();
            up.dedup();
            (up, rm)
        };
        let mut lib = Library::default();
        run(&mut lib);
        assert_eq!(lib.items.len(), 3);
        assert_eq!(run(&mut lib), (vec![], vec![]));
        put("a\\4.mp4", 9000);
        put("nueva\\x\\5.mp4", 9000);
        put("a\\1.mp4", 9500);
        std::fs::remove_dir_all(base.join("b.c")).unwrap();
        let (up, rm) = run(&mut lib);
        assert_eq!(up, ["1.mp4", "4.mp4", "5.mp4"]);
        assert_eq!(rm, [format!("{b}\\b.c\\d\\3.mp4")]);
        assert_eq!(lib.items.len(), 4);
        assert_eq!(run(&mut lib), (vec![], vec![]));
        assert_eq!(lib.remove_under(&[format!("{b}\\nueva")]), 1);
        assert_eq!(lib.remove_under(&[format!("{b}\\a\\4"), "Z:\\no".into()]), 0);
        assert_eq!(lib.items.len(), 3);
        std::fs::remove_dir_all(&base).unwrap();
    }
    #[test]
    fn filtros() {
        let mut c = ScanCfg::default();
        for dir in [".hidden",".private",".trash",".recycle"]{assert!(!accepts(&c,&format!("C:\\{dir}\\x.jpg")));}
        assert!(accepts(&c, "C:\\Users\\a\\Pictures\\x.jpg"));
        assert!(!accepts(&c, "C:\\Users\\a\\AppData\\Local\\x.jpg"));
        assert!(!accepts(&c, "C:\\Windows\\x.jpg"));
        c.hidden.push("C:\\Users\\a\\Pic".into());
        assert!(accepts(&c, "C:\\Users\\a\\Pictures\\x.jpg"));
        assert!(!accepts(&c, "c:\\users\\A\\pic\\x.jpg"));
        assert!(under("C:\\a\\b", "C:\\"));
        assert!(!under("C:\\ab", "C:\\a"));
    }
}
