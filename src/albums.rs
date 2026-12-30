//! Formas de explorar además del muro: momentos por mes, álbumes automáticos y carpetas navegables.
use super::*;

/// Resumen de un conjunto de archivos: cuántos hay, cuánto pesan, de cuándo son y tres portadas.
#[derive(Clone, Copy)]
pub struct Agg {
    pub n: usize,
    pub vids: usize,
    pub bytes: u64,
    pub new: i64,
    pub old: i64,
    /// (puntuación, elemento): la primera es la más reciente; las otras, variadas y estables
    cov: [(i64, u32); 4],
}
impl Default for Agg {
    fn default() -> Self {
        Agg { n: 0, vids: 0, bytes: 0, new: i64::MIN, old: i64::MAX, cov: [(i64::MIN, u32::MAX); 4] }
    }
}
impl Agg {
    fn add(&mut self, i: u32, it: &Item) {
        self.n += 1;
        self.vids += (it.kind == Kind::Video) as usize;
        self.bytes += it.size;
        self.new = self.new.max(it.date);
        self.old = self.old.min(it.date);
        if it.cloud {
            return;
        }
        let h = (it.size ^ (it.mtime as u64) << 20).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 2;
        // las fotos grandes hacen mejor portada que un video o un recorte
        let good = ((it.kind == Kind::Photo && it.size > 60_000) as i64) << 62;
        self.cover((it.date, i), (h as i64 >> 1 | good, i));
    }
    fn cover(&mut self, a: (i64, u32), b: (i64, u32)) {
        if a.0 > self.cov[0].0 {
            self.cov[0] = a;
        }
        if b.1 == u32::MAX || self.cov[1..].iter().any(|c| c.1 == b.1) {
            return;
        }
        // una de reserva, por si la más reciente también saliera entre las variadas
        if let Some(k) = (1..4).find(|&k| b.0 > self.cov[k].0) {
            self.cov[k..].rotate_right(1);
            self.cov[k] = b;
        }
    }
    fn merge(&mut self, o: &Agg) {
        self.n += o.n;
        self.vids += o.vids;
        self.bytes += o.bytes;
        self.new = self.new.max(o.new);
        self.old = self.old.min(o.old);
        for b in &o.cov[1..] {
            self.cover(o.cov[0], *b);
        }
    }
    fn covers(&self) -> Vec<u32> {
        let mut v: Vec<u32> = vec![];
        for c in self.cov {
            if c.1 != u32::MAX && !v.contains(&c.1) {
                v.push(c.1);
            }
        }
        v.truncate(3);
        v
    }
    /// «820 fotos · 14 videos»
    fn what(&self) -> String {
        let one = |n: usize, a: &str| format!("{} {a}{}", miles(n), if n == 1 { "" } else { "s" });
        match (self.n - self.vids, self.vids) {
            (p, 0) => one(p, "foto"),
            (0, v) => one(v, "video"),
            (p, v) => format!("{} · {}", one(p, "foto"), one(v, "video")),
        }
    }
    fn years(&self) -> String {
        let (a, b) = (civil(self.old).0, civil(self.new).0);
        if a == b { a.to_string() } else { format!("{a} a {b}") }
    }
}

pub struct Card {
    pub title: String,
    pub sub: String,
    pub foot: String,
    ico: &'static str,
    agg: Agg,
    cov: Vec<u32>,
    pub go: Source,
    /// carpeta real, para el menú del botón derecho
    dir: Option<String>,
    r: Rect,
}

pub struct Sect {
    pub title: String,
    pub start: usize,
    pub end: usize,
    pub y: f32,
}

/// Álbumes automáticos: (nombre, icono, palabras en la ruta)
pub const SMART: &[(&str, &str, &[&str])] = &[
    ("Cámara", ic::CAMERA, &["\\camera", "\\camara", "\\100andro", "\\100media", "\\100apple", "camera roll", "\\dcim\\1"]),
    ("Capturas de pantalla", ic::DESKTOP, &["screenshot", "capturas", "screen rec", "\\screen"]),
    ("WhatsApp", ic::LINK, &["whatsapp"]),
    ("Facebook y Messenger", ic::LINK, &["facebook", "messenger", "\\fb"]),
    ("Instagram", ic::LINK, &["instagram"]),
    ("TikTok", ic::MUSIC, &["tiktok", "tikdownloader", "snaptik"]),
    ("Telegram", ic::LINK, &["telegram"]),
    ("X y Twitter", ic::LINK, &["twitter"]),
    ("Pinterest", ic::LINK, &["pinterest"]),
    ("Google Fotos", ic::PHOTOS, &["google fotos", "google photos", "\\takeout"]),
    ("Stickers", ic::HEART, &["sticker"]),
    ("Ediciones", ic::PALETTE, &["capcut", "inshot", "vivavideo", "picsart", "lightroom", "snapseed", "\\edited"]),
    ("Descargas", ic::DOWNLOAD, &["\\download", "\\descarga", "snaptube"]),
    ("GIF animados", ic::REPEAT, &[]),
    ("RAW de cámara", ic::CAMERA, &[]),
];
const RAWS: &[&str] = &["cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "raf", "pef", "srw"];

pub fn smart_dir(folded: &str) -> u32 {
    SMART.iter().enumerate().fold(0, |m, (k, x)| m | ((x.2.iter().any(|t| folded.contains(t)) as u32) << k))
}
pub fn smart_name(n: &str) -> u32 {
    let head = |p: &str| n.get(..p.len()).map_or(false, |h| h.eq_ignore_ascii_case(p));
    let e = ext_of(n);
    (head("screenshot") || head("captura de pantalla") || head("screen_recording")) as u32 * 2
        | (n.contains("-WA") || head("WhatsApp ")) as u32 * 4
        | (e.eq_ignore_ascii_case("gif") as u32) << 13
        | (RAWS.iter().any(|r| r.eq_ignore_ascii_case(e)) as u32) << 14
}

fn norm(d: &str) -> &str {
    d.trim_end_matches('\\')
}
/// Nombre visible de una carpeta («Backup (E:)» para la raíz de un disco).
pub fn dir_name(d: &str) -> String {
    let d = norm(d);
    let n = split_path(d).1;
    if n.is_empty() || n.ends_with(':') { crate::scan::drive_name(d.chars().next().unwrap_or('?')) } else { n.into() }
}

/// Niveles que sólo sirven para elegir por dónde entrar: los discos y la carpeta de la persona.
pub fn shallow(d: &str) -> bool {
    let d = norm(d);
    let is = |x: Option<&str>| x.map_or(false, |x| d.eq_ignore_ascii_case(norm(x)));
    let home = std::env::var("USERPROFILE").ok();
    d.len() <= 2 || is(home.as_deref()) || is(home.as_deref().map(|h| split_path(h).0))
}

/// La primera carpeta que hay que enseñar para llegar a `d`, partiendo del disco.
fn entry(d: &str) -> &str {
    let mut from = 0;
    loop {
        let end = d[from..].find('\\').map_or(d.len(), |i| from + i);
        if end == d.len() || !shallow(&d[..end]) {
            return &d[..end];
        }
        from = end + 1;
    }
}

pub const CARD_GAP: f32 = 16.0;

impl App {
    /// Vistas hechas sólo de tarjetas, sin muro debajo.
    pub fn only_cards(&self) -> bool {
        matches!(self.source, Source::Moments | Source::Albums) || matches!(&self.source, Source::Browse(d) if d.is_empty())
    }

    pub fn build_cards(&mut self) {
        self.cards.clear();
        self.sects.clear();
        let lib = &self.lib;
        let only = self.only;
        let take = |it: &Item| match only {
            1 => it.kind == Kind::Photo,
            2 => it.kind == Kind::Video,
            _ => true,
        };
        let words: Vec<String> = fold(&self.query).split_whitespace().map(String::from).collect();
        let hit = |s: &str| {
            let s = fold(s);
            words.iter().all(|w| s.contains(w.as_str()))
        };
        let per_dir = || -> Vec<Agg> {
            let parts = par(lib.items.len(), |r| {
                let mut m: HashMap<u32, Agg> = HashMap::new();
                for i in r {
                    let it = &lib.items[i];
                    if take(it) {
                        m.entry(it.dir).or_default().add(i as u32, it);
                    }
                }
                m
            });
            let mut v = vec![Agg::default(); lib.dirs.len()];
            for p in parts {
                p.iter().for_each(|(d, a)| v[*d as usize].merge(a));
            }
            v
        };
        let card = |title: String, sub: String, foot: String, ico, agg: Agg, go, dir| Card { title, sub, foot, ico, cov: agg.covers(), agg, go, dir, r: Rect::ZERO };
        match &self.source {
            Source::Moments => {
                let parts = par(lib.items.len(), |r| {
                    let mut m: HashMap<(i32, u32), Agg> = HashMap::new();
                    let (mut day, mut key) = (i64::MIN, (0, 0));
                    for i in r {
                        let it = &lib.items[i];
                        if !take(it) {
                            continue;
                        }
                        let d = it.date.div_euclid(86400);
                        if d != day {
                            let c = civil(it.date);
                            (day, key) = (d, (c.0, c.1));
                        }
                        m.entry(key).or_default().add(i as u32, it);
                    }
                    m
                });
                let mut all: HashMap<(i32, u32), Agg> = HashMap::new();
                for p in parts {
                    p.iter().for_each(|(k, a)| all.entry(*k).or_default().merge(a));
                }
                let mut v: Vec<_> = all.into_iter().collect();
                v.sort_by_key(|x| x.0);
                if self.set.desc {
                    v.reverse();
                }
                for ((y, m), a) in v {
                    let t = cap(MESES[m as usize - 1]);
                    if !hit(&format!("{t} {y}")) {
                        continue;
                    }
                    if self.sects.last().map_or(true, |s| s.title != y.to_string()) {
                        let n = self.cards.len();
                        self.sects.push(Sect { title: y.to_string(), start: n, end: n, y: 0.0 });
                    }
                    self.cards.push(card(t, a.what(), tamano(a.bytes), "", a, Source::Month(y, m), None));
                    self.sects.last_mut().unwrap().end += 1;
                }
            }
            Source::Albums => {
                let dirs = per_dir();
                // colecciones automáticas, juntando todos los discos
                let masks = par(lib.dirs.len(), |r| r.map(|i| smart_dir(&fold(&lib.dirs[i]))).collect::<Vec<_>>()).concat();
                let parts = par(lib.items.len(), |r| {
                    let mut v = vec![Agg::default(); SMART.len()];
                    for i in r {
                        let it = &lib.items[i];
                        if !take(it) {
                            continue;
                        }
                        let mut m = masks[it.dir as usize] | smart_name(&it.name);
                        while m != 0 {
                            v[m.trailing_zeros() as usize].add(i as u32, it);
                            m &= m - 1;
                        }
                    }
                    v
                });
                let mut all = vec![Agg::default(); SMART.len()];
                parts.iter().for_each(|p| all.iter_mut().zip(p).for_each(|(a, b)| a.merge(b)));
                let mut v: Vec<Card> = all
                    .into_iter()
                    .enumerate()
                    .filter(|(k, a)| a.n > 0 && hit(SMART[*k].0))
                    .map(|(k, a)| card(SMART[k].0.into(), a.what(), a.years(), SMART[k].1, a, Source::Smart(k as u8), None))
                    .collect();
                v.sort_by_key(|c| std::cmp::Reverse(c.agg.n));
                self.sects.push(Sect { title: "Colecciones".into(), start: 0, end: v.len(), y: 0.0 });
                self.cards = v;
                // y cada carpeta con contenido propio, disco por disco
                let mut by: std::collections::BTreeMap<char, Vec<Card>> = Default::default();
                // «Todo junto»: sólo las primeras, cada una con todo lo de dentro
                let mut whole: std::collections::BTreeMap<String, (String, Agg)> = Default::default();
                for (i, a) in dirs.into_iter().enumerate().filter(|(_, a)| a.n > 0) {
                    let d = norm(&lib.dirs[i]);
                    let top = if self.set.flat { entry(d) } else { d };
                    if !words.is_empty() && !hit(top) {
                        continue;
                    }
                    whole.entry(top.to_ascii_lowercase()).or_insert_with(|| (top.to_string(), Agg::default())).1.merge(&a);
                }
                for (d, a) in whole.into_values() {
                    by.entry(d.chars().next().unwrap_or('?').to_ascii_uppercase()).or_default().push(card(dir_name(&d), a.what(), split_path(&d).0.to_string(), "", a, Source::Browse(d.clone()), Some(d)));
                }
                for (c, mut v) in by {
                    Self::sort_cards(&mut v, self.set.sort, self.set.desc);
                    let n = self.cards.len();
                    self.sects.push(Sect { title: crate::scan::drive_name(c), start: n, end: n + v.len(), y: 0.0 });
                    self.cards.append(&mut v);
                }
                self.sects.retain(|s| s.end > s.start);
            }
            Source::Browse(root) => {
                let r = norm(root).to_string();
                let mut idx: HashMap<String, usize> = HashMap::new();
                let mut out: Vec<(String, Agg, usize)> = vec![];
                for (i, a) in per_dir().iter().enumerate().filter(|(_, a)| a.n > 0) {
                    let d = norm(&lib.dirs[i]);
                    let path = if r.is_empty() {
                        if words.is_empty() { &d[..d.len().min(2)] } else { d }
                    } else {
                        if d.len() <= r.len() || !scan::under(d, &r) {
                            continue;
                        }
                        let rest = &d[r.len() + 1..];
                        if words.is_empty() { &d[..r.len() + 1 + rest.find('\\').unwrap_or(rest.len())] } else { d }
                    };
                    if !words.is_empty() && !hit(split_path(d).1) {
                        continue;
                    }
                    let k = *idx.entry(path.to_ascii_lowercase()).or_insert_with(|| {
                        out.push((path.to_string(), Agg::default(), 0));
                        out.len() - 1
                    });
                    out[k].1.merge(a);
                    out[k].2 += (d.len() > path.len()) as usize;
                }
                let mut v: Vec<Card> = out
                    .into_iter()
                    .map(|(p, a, subs)| {
                        let f = if subs == 0 { a.years() } else { format!("{} {} · {}", miles(subs), if subs == 1 { "carpeta dentro" } else { "carpetas dentro" }, a.years()) };
                        card(dir_name(&p), a.what(), f, if r.is_empty() && words.is_empty() { ic::DISK } else { ic::FOLDER }, a, Source::Browse(p.clone()), Some(p))
                    })
                    .collect();
                if r.is_empty() && words.is_empty() {
                    v.sort_by(|a, b| a.title.cmp(&b.title));
                } else {
                    Self::sort_cards(&mut v, self.set.sort, self.set.desc);
                }
                if !v.is_empty() {
                    let t = if r.is_empty() && words.is_empty() { "Discos" } else { "Carpetas" };
                    self.sects.push(Sect { title: t.into(), start: 0, end: v.len(), y: 0.0 });
                }
                self.cards = v;
            }
            _ => {}
        }
    }

    fn sort_cards(v: &mut [Card], sort: u8, desc: bool) {
        match sort {
            1 => v.sort_by_cached_key(|c| natural(&c.title)),
            2 => v.sort_by_key(|c| c.agg.bytes),
            3 | 4 => v.sort_by_key(|c| c.agg.n),
            _ => v.sort_by_key(|c| c.agg.new),
        }
        if desc {
            v.reverse();
        }
    }

    /// Coloca las tarjetas y devuelve la altura que ocupan.
    pub fn place_cards(&mut self, w: f32) -> f32 {
        if self.cards.is_empty() {
            return 0.0;
        }
        let want = (self.set.tile * 1.12).clamp(150.0, 400.0);
        let n = ((w + CARD_GAP) / (want + CARD_GAP)).round().max(1.0);
        let cw = (w - CARD_GAP * (n - 1.0)) / n;
        let ch = (cw * 0.66).round() + 66.0;
        let mut y = 0.0;
        for s in &mut self.sects {
            s.y = y;
            y += layout::HEAD_H;
            for (k, c) in self.cards[s.start..s.end].iter_mut().enumerate() {
                let (i, j) = (k % n as usize, k / n as usize);
                c.r = Rect::from_min_size(pos2(i as f32 * (cw + CARD_GAP), y + j as f32 * (ch + CARD_GAP)), vec2(cw, ch));
            }
            y += ((s.end - s.start) as f32 / n).ceil() * (ch + CARD_GAP) + 6.0;
        }
        y + 4.0
    }

    /// Portadas a la vista, para pedir sus miniaturas antes que nada.
    pub fn card_covers(&self, y0: f32, y1: f32) -> Vec<u32> {
        self.cards.iter().filter(|c| c.r.bottom() > y0 && c.r.top() < y1).flat_map(|c| c.cov.iter().copied()).collect()
    }

    pub fn draw_cards(&mut self, ui: &mut Ui, clip: &Painter, r: Rect, org: Vec2, live: bool) {
        let th = self.th;
        let ctx = ui.ctx().clone();
        for s in &self.sects {
            let y = org.y + s.y;
            if y < r.bottom() && y + layout::HEAD_H > r.top() {
                let w = label(clip, pos2(org.x + 4.0, y + 26.0), &s.title, semi(16.5), th.text, r.width() - 160.0);
                label(clip, pos2(org.x + w + 16.0, y + 27.5), &miles(s.end - s.start), reg(12.0), th.sub, 90.0);
            }
        }
        let (mut go, mut menu) = (None, None);
        for (k, c) in self.cards.iter().enumerate() {
            let q = c.r.translate(org);
            if q.bottom() < r.top() || q.top() > r.bottom() {
                continue;
            }
            let resp = ui.interact(q.intersect(r), Id::unique(("tarjeta", k)), if live { Sense::click() } else { Sense::hover() });
            let t = ctx.animate_bool_with_time(resp.id, resp.hovered() && live, 0.14);
            shadow(clip, q, 16, 20, th.shadow.gamma_multiply(0.25 + t * 0.75));
            clip.rect(q, 16.0, th.card.lerp_to_gamma(th.pop, t), Stroke::new(1.0, th.line.lerp_to_gamma(th.accent, t * 0.7)), StrokeKind::Inside);
            let im = Rect::from_min_size(q.min, vec2(q.width(), q.height() - 66.0)).shrink(6.0);
            // portada: una grande y dos pequeñas
            let g = 3.0;
            let a = (im.width() * 0.655).round();
            let hh = (im.height() - g) / 2.0;
            let full: &[(Rect, [u8; 4])] = &match c.cov.len() {
                0 | 1 => vec![(im, [11; 4])],
                2 => vec![
                    (Rect::from_min_size(im.min, vec2((im.width() - g) / 2.0, im.height())), [11, 3, 11, 3]),
                    (Rect::from_min_max(pos2(im.left() + (im.width() + g) / 2.0, im.top()), im.max), [3, 11, 3, 11]),
                ],
                _ => vec![
                    (Rect::from_min_size(im.min, vec2(a, im.height())), [11, 3, 11, 3]),
                    (Rect::from_min_size(pos2(im.left() + a + g, im.top()), vec2(im.width() - a - g, hh)), [3, 11, 3, 3]),
                    (Rect::from_min_size(pos2(im.left() + a + g, im.top() + hh + g), vec2(im.width() - a - g, hh)), [3, 3, 3, 11]),
                ],
            }[..];
            for (j, (b, rad)) in full.iter().enumerate() {
                let rad = CornerRadius { nw: rad[0], ne: rad[1], sw: rad[2], se: rad[3] };
                let tex = c.cov.get(j).and_then(|&i| self.thumbs.get(self.lib.key(i))).and_then(|s| s.tex.as_ref());
                match tex {
                    Some(x) => {
                        let [tw, tht] = x.resolution();
                        clip.add(RectShape::filled(*b, rad, Color32::WHITE).with_texture(x.id(), cover(tw as f32 / tht as f32, b.width() / b.height(), 1.0 + t * 0.05)));
                    }
                    None => {
                        clip.rect_filled(*b, rad, th.hover);
                    }
                }
            }
            let mut x = q.left() + 14.0;
            let y = im.bottom();
            if !c.ico.is_empty() {
                clip.text(pos2(x + 7.0, y + 17.0), Align2::CENTER_CENTER, c.ico, icon(13.5), th.accent);
                x += 21.0;
            }
            label(clip, pos2(x, y + 16.0), &c.title, semi(14.5), th.text, q.right() - x - 12.0);
            label(clip, pos2(q.left() + 14.0, y + 35.0), &c.sub, reg(12.0), th.accent, q.width() - 26.0);
            label(clip, pos2(q.left() + 14.0, y + 52.0), &c.foot, reg(11.0), th.sub, q.width() - 26.0);
            if resp.hovered() && live {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                go = Some(c.go.clone());
            }
            if resp.secondary_clicked() {
                menu = c.dir.clone().zip(resp.interact_pointer_pos());
            }
            if let Some(d) = c.dir.as_ref().filter(|_| resp.hovered()) {
                resp.on_hover_text(d);
            }
        }
        if let Some(s) = go {
            self.go(s);
        }
        if let Some((d, p)) = menu {
            let v = vec![
                if self.set.flat { mi(ic::FOLDER, "Ver sus carpetas", "", Act::Folders) } else { mi(ic::ALL, "Ver todo, con subcarpetas", "", Act::Flat) },
                mi(ic::FOLDER_OPEN, "Mostrar en el Explorador", "", Act::Reveal),
                mi(ic::LINK, "Copiar ruta", "", Act::CopyPath),
                sep(),
                mi(ic::HIDE, "Ocultar esta carpeta", "", Act::HideFolder),
            ];
            self.open_menu(&ctx, p, v, vec![d]);
        }
    }

    /// Ruta de la carpeta abierta, con cada tramo pulsable. Devuelve lo que ocupa.
    pub fn crumbs(&mut self, ui: &mut Ui, at: Pos2, w: f32) -> f32 {
        let th = self.th;
        let d = match &self.source {
            Source::Browse(d) | Source::Dir(d) => norm(d).to_string(),
            _ => return 0.0,
        };
        let mut parts = vec![(String::new(), "Carpetas".to_string())];
        let mut acc = String::new();
        for p in d.split('\\').filter(|p| !p.is_empty()) {
            if !acc.is_empty() {
                acc.push('\\');
            }
            acc.push_str(p);
            parts.push((acc.clone(), dir_name(&acc)));
        }
        let last = parts.len() - 1;
        let f = |i: usize| if i == last { semi(19.0) } else { reg(14.0) };
        let mut g: Vec<_> = parts.iter().enumerate().map(|(i, p)| elide(ui.painter(), &p.1, f(i), if i == last { th.text } else { th.sub }, if i == last { w * 0.55 } else { 150.0 })).collect();
        // si no cabe, se quitan tramos del medio
        let mut from = 1;
        let total = |g: &Vec<Arc<Galley>>, from: usize| g.iter().enumerate().filter(|(i, _)| *i == 0 || *i >= from).map(|(_, g)| g.size().x + 26.0).sum::<f32>();
        while from < last && total(&g, from) > w {
            from += 1;
        }
        let mut x = at.x;
        for (i, g) in g.drain(..).enumerate() {
            if i > 0 && i < from {
                continue;
            }
            if i > 0 {
                ui.painter().text(pos2(x + 9.0, at.y + 1.0), Align2::CENTER_CENTER, if i == from && from > 1 { "…" } else { ic::RIGHT }, if i == from && from > 1 { semi(14.0) } else { icon(9.0) }, th.sub);
                x += 20.0;
            }
            let sz = g.size();
            let q = Rect::from_min_size(pos2(x - 4.0, at.y - 15.0), vec2(sz.x + 8.0, 30.0));
            if i < last {
                let resp = ui.interact(q, Id::unique(("ruta", i)), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(q, 7.0, th.hover);
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    self.go(Source::Browse(parts[i].0.clone()));
                }
            }
            ui.painter().galley(pos2(x, at.y - sz.y / 2.0), g, th.text);
            x += sz.x + 6.0;
        }
        x - at.x
    }
}

/// Clave para ordenar nombres como lo haría una persona: «Foto 2» antes que «Foto 10».
pub fn natural(s: &str) -> String {
    let mut o = String::new();
    let mut num = String::new();
    for c in fold(s).chars().chain(std::iter::once('\0')) {
        if c.is_ascii_digit() {
            num.push(c);
        } else {
            if !num.is_empty() {
                let n = num.trim_start_matches('0');
                o.push_str(&format!("{:0>18}", n));
                num.clear();
            }
            if c != '\0' {
                o.push(c);
            }
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn albumes() {
        let on = |d: &str, n: &str| {
            let m = smart_dir(&fold(d)) | smart_name(n);
            SMART.iter().enumerate().filter(|(k, _)| m >> k & 1 == 1).map(|(_, s)| s.0).collect::<Vec<_>>()
        };
        assert_eq!(on("D:\\DCIM\\Camera", "IMG_1.jpg"), ["Cámara"]);
        assert_eq!(on("D:\\fotos", "IMG-20240101-WA0003.jpg"), ["WhatsApp"]);
        assert_eq!(on("D:\\x", "Screenshot_2024.png"), ["Capturas de pantalla"]);
        assert_eq!(on("E:\\Descargas", "a.GIF"), ["Descargas", "GIF animados"]);
        assert_eq!(on("C:\\Viajes\\Uyuni", "a.jpg"), Vec::<&str>::new());
    }
    #[test]
    fn orden_natural() {
        let mut v = vec!["Foto 10", "foto 2", "Ánima", "Foto 1"];
        v.sort_by_cached_key(|s| natural(s));
        assert_eq!(v, ["Ánima", "Foto 1", "foto 2", "Foto 10"]);
    }
}

#[cfg(test)]
mod tests_junto {
    use super::*;
    #[test]
    fn primeras_carpetas() {
        let home = std::env::var("USERPROFILE").unwrap();
        assert!(shallow("") && shallow("D:") && shallow("D:\\") && shallow(&home));
        assert!(!shallow("D:\\Fotos") && !shallow(&format!("{home}\\Pictures")));
        assert_eq!(entry("D:\\Fotos\\2020\\enero"), "D:\\Fotos");
        assert_eq!(entry("D:"), "D:");
        let p = format!("{home}\\Pictures");
        assert_eq!(entry(&format!("{p}\\a\\b")), p);
        assert_eq!(entry(&home), home);
    }
}
