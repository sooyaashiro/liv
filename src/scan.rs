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

struct Walk {
    q: Mutex<(Vec<String>, usize)>,
    cv: Condvar,
    out: Mutex<Vec<(String, Vec<Item>)>>,
    /// sin extensión clara: (carpeta, nombre, huella); se miran por dentro al final
    doubt: Mutex<Vec<(String, String, u64)>>,
}

fn walk_worker(w: &Walk, cfg: &ScanCfg, stop: &AtomicBool, found: &AtomicUsize, known: &Library, no: &HashSet<u64>) {
    loop {
        let dir = {
            let mut g = w.q.lock().unwrap();
            loop {
                if stop.load(Relaxed) {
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
        let mut subs = vec![];
        let mut items = vec![];
        if let Ok(rd) = std::fs::read_dir(&dir) {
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
                    let p = join(&dir, name);
                    if !hidden(cfg, &p) {
                        subs.push(p);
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
                            let ph = path_hash(&dir, name);
                            let key = media_key(ph, md.file_size(), ft(md.last_write_time()));
                            if let Some(o) = same_file(known, ph, &md) {
                                remember_kind(ph, o.kind);
                                o.kind
                            } else {
                                if !no.contains(&key) {
                                    w.doubt.lock().unwrap().push((dir.clone(), name.to_string(), key));
                                }
                                continue;
                            }
                        }
                    };
                    if md.file_size() == 0 || (k == Kind::Photo && md.file_size() < min_bytes(name, cfg.min_kb)) {
                        continue;
                    }
                    // lo ya conocido conserva su nombre guardado y lo que se averiguó de él
                    let ph = path_hash(&dir, name);
                    items.push(match known.by_hash(ph).map(|i| &known.items[i as usize]).filter(|o| *o.name == *name) {
                        Some(o) if o.size == md.file_size() && o.mtime == ft(md.last_write_time()) => Item { kind: k, cloud: md.file_attributes() & 0x0040_0000 != 0, ..o.clone() },
                        Some(o) => item_named(o.name, k, &md),
                        None => make_item(name, k, &md),
                    });
                }
            }
        }
        if !items.is_empty() {
            found.fetch_add(items.len(), Relaxed);
            w.out.lock().unwrap().push((dir, items));
        }
        let mut g = w.q.lock().unwrap();
        g.0.extend(subs);
        g.1 -= 1;
        drop(g);
        w.cv.notify_all();
    }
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
    pub fn start(&self, cfg: ScanCfg, old: &Library) {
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
            let mut groups: HashMap<char, Vec<String>> = HashMap::new();
            let roots = if cfg.roots.is_empty() { drives().into_iter().map(|d| d.0).collect() } else { cfg.roots.clone() };
            for r in roots {
                groups.entry(r.chars().next().unwrap_or('C').to_ascii_uppercase()).or_default().push(r);
            }
            let walks: Vec<Walk> = groups
                .into_values()
                .map(|r| Walk { q: Mutex::new((r, 0)), cv: Condvar::new(), out: Default::default(), doubt: Default::default() })
                .collect();
            let left = AtomicUsize::new(walks.len() * 5);
            let mut parts: Vec<(String, Vec<Item>)> = vec![];
            std::thread::scope(|s| {
                for w in &walks {
                    for _ in 0..5 {
                        s.spawn(|| {
                            walk_worker(w, &cfg, &stop, &found, &known, &no);
                            left.fetch_sub(1, SeqCst);
                        });
                    }
                }
                let mut last = Instant::now();
                let mut wait = Duration::from_millis(250);
                while left.load(SeqCst) > 0 {
                    std::thread::sleep(Duration::from_millis(15));
                    if epoch.load(SeqCst) != ep {
                        stop.store(true, SeqCst);
                        walks.iter().for_each(|w| w.cv.notify_all());
                    } else if first && last.elapsed() > wait {
                        walks.iter().for_each(|w| parts.append(&mut w.out.lock().unwrap()));
                        if !parts.is_empty() {
                            let _ = tx.send(Msg::Library { lib: build(&parts), done: false, secs: 0.0 });
                            wake();
                        }
                        last = Instant::now();
                        wait = (wait * 2).min(Duration::from_secs(3));
                    }
                }
            });
            if epoch.load(SeqCst) != ep {
                return;
            }
            walks.iter().for_each(|w| parts.append(&mut w.out.lock().unwrap()));
            parts.sort_by(|a, b| a.0.cmp(&b.0));
            drop(known);
            let lib = build(&parts);
            drop(parts);
            running.store(false, SeqCst);
            let jobs: Vec<Job> = lib
                .items
                .iter()
                .filter(|i| !i.probed && !i.cloud && (i.kind == Kind::Photo || i.w == 0))
                .map(|i| {
                    let d = &lib.dirs[i.dir as usize];
                    (path_hash(d, &i.name), join(d, &i.name), i.kind == Kind::Video)
                })
                .collect();
            let _ = tx.send(Msg::Library { lib, done: true, secs: t0.elapsed().as_secs_f32() });
            wake();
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

/// Vigila los discos y agrupa los cambios.
pub fn watch(cfg: Arc<Mutex<ScanCfg>>, tx: Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>) {
    use notify::{EventKind, RecursiveMode, Watcher};
    std::thread::spawn(move || {
        let (etx, erx) = std::sync::mpsc::channel::<(String, bool)>();
        let c2 = cfg.clone();
        let mut w = match notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
            let Ok(e) = r else { return };
            if matches!(e.kind, EventKind::Access(_)) {
                return;
            }
            for p in e.paths {
                let Some(s) = p.to_str() else { continue };
                let (_, name) = split_path(s);
                let media = kind_of(name).is_some();
                let dirlike = !media && !name.contains('.') && matches!(e.kind, EventKind::Remove(_) | EventKind::Modify(notify::event::ModifyKind::Name(_)));
                if (media || dirlike) && accepts(&c2.lock().unwrap(), s) {
                    let _ = etx.send((s.to_owned(), dirlike));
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
            let (p,d)=match erx.recv_timeout(Duration::from_secs(3)){
                Ok(ev)=>ev, Err(std::sync::mpsc::RecvTimeoutError::Timeout)=>continue,Err(_)=>break
            };
            let mut set = HashSet::new();
            let mut rescan = false;
            let t0 = Instant::now();
            let mut push = |p: String, d: bool| {
                if d {
                    // carpeta movida o borrada (o un archivo sin extensión, que se ignora)
                    rescan |= !Path::new(&p).is_file();
                } else {
                    set.insert(p);
                }
            };
            push(p, d);
            while t0.elapsed() < Duration::from_secs(8) {
                match erx.recv_timeout(Duration::from_millis(600)) {
                    Ok((p, d)) => push(p, d),
                    Err(_) => break,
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
