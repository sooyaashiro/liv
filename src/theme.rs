//! Paleta lila lavanda (clara y oscura) y componentes dibujados a mano.
use eframe::egui::{self, *};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Theme {
    pub back: [Color32; 4],
    pub panel: Color32,
    pub card: Color32,
    pub pop: Color32,
    pub text: Color32,
    pub sub: Color32,
    pub accent: Color32,
    pub accent2: Color32,
    pub on_accent: Color32,
    pub hover: Color32,
    pub soft: Color32,
    pub line: Color32,
    pub shadow: Color32,
    pub dark: f32,
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
fn a(v: u32, al: u8) -> Color32 {
    Color32::from_rgba_unmultiplied((v >> 16) as u8, (v >> 8) as u8, v as u8, al)
}

// Color elegido: giro de tono y fuerza respecto al lavanda de fábrica (0 y 1 lo dejan idéntico)
static HUE: AtomicU32 = AtomicU32::new(0);
static CHROMA: AtomicU32 = AtomicU32::new(0x3f80_0000);
pub fn set_tint(hue: f32, chroma: f32) {
    HUE.store(hue.to_bits(), Relaxed);
    CHROMA.store(chroma.to_bits(), Relaxed);
}
/// Colores ya preparados: (nombre, giro de tono, fuerza)
pub const TINTS: &[(&str, f32, f32)] = &[
    ("Lavanda", 0.0, 1.0),
    ("Violeta", 16.0, 1.25),
    ("Rosa", 60.0, 1.05),
    ("Coral", 98.0, 1.0),
    ("Ámbar", 142.0, 0.95),
    ("Menta", 222.0, 0.9),
    ("Turquesa", 268.0, 0.85),
    ("Azul", 322.0, 1.05),
    ("Grafito", 0.0, 0.12),
];
fn tint(c: Color32) -> Color32 {
    tint_by(c, f32::from_bits(HUE.load(Relaxed)), f32::from_bits(CHROMA.load(Relaxed)))
}
/// Gira el tono en OKLab: la luminosidad percibida no cambia, así el contraste se mantiene en cualquier color.
pub fn tint_by(c: Color32, hue: f32, chroma: f32) -> Color32 {
    if (hue == 0.0 && chroma == 1.0) || c.a() == 0 {
        return c;
    }
    let [r, g, b, al] = c.to_srgba_unmultiplied();
    let l = |v: u8| ((v as f32 / 255.0 + 0.055) / 1.055).powf(2.4).max(v as f32 / 255.0 / 12.92 * (v < 11) as u8 as f32);
    let (r, g, b) = (l(r), l(g), l(b));
    let (x, y, z) = ((0.41222 * r + 0.53633 * g + 0.05145 * b).cbrt(), (0.2119 * r + 0.6807 * g + 0.1074 * b).cbrt(), (0.0883 * r + 0.28172 * g + 0.62998 * b).cbrt());
    let li = 0.21045 * x + 0.79362 * y - 0.00407 * z;
    let (p, q) = (1.978 * x - 2.42859 * y + 0.45059 * z, 0.0259 * x + 0.78277 * y - 0.80868 * z);
    let (s, k) = hue.to_radians().sin_cos();
    let (p, q) = (p * k - q * s, p * s + q * k);
    let rgb = |m: f32| {
        let (p, q) = (p * m, q * m);
        let (x, y, z) = ((li + 0.39634 * p + 0.2158 * q).powi(3), (li - 0.10556 * p - 0.06385 * q).powi(3), (li - 0.08948 * p - 1.29149 * q).powi(3));
        [4.07674 * x - 3.30771 * y + 0.23097 * z, -1.26844 * x + 2.60976 * y - 0.3413 * z, -0.0042 * x - 0.70342 * y + 1.70761 * z]
    };
    // fuera de lo que muestra la pantalla: se baja la fuerza, no la luz
    let mut m = chroma;
    let mut o = rgb(m);
    while m > 0.02 && o.iter().any(|v| *v < -0.004 || *v > 1.004) {
        m *= 0.93;
        o = rgb(m);
    }
    let e = o.map(|v| ((if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }).clamp(0.0, 1.0) * 255.0).round() as u8);
    Color32::from_rgba_unmultiplied(e[0], e[1], e[2], al)
}

impl Theme {
    pub fn dark() -> Theme {
        Theme {
            // cristal: tinte muy leve sobre el desenfoque que pone Windows
            back: [a(0x1a1825, 140), a(0x121119, 150), a(0x111017, 155), a(0x191723, 140)],
            panel: a(0x0c0b11, 84),
            card: a(0xffffff, 14),
            pop: a(0x1e1c26, 250),
            text: rgb(0xf5f3fa),
            sub: rgb(0xb3aec2),
            accent: rgb(0xb9a3ff),
            accent2: rgb(0xe0a8f5),
            on_accent: rgb(0x1c1433),
            hover: a(0xffffff, 22),
            soft: a(0xb9a3ff, 52),
            line: a(0xffffff, 26),
            shadow: Color32::from_black_alpha(90),
            dark: 1.0,
        }
        .tinted()
    }
    /// Oscuro sin transparencia, cuando no hay cristal detrás.
    pub fn solid(mut self) -> Theme {
        self.back = [0x1f1c29, 0x16141d, 0x15131b, 0x1e1a28].map(|c| tint(rgb(c)));
        self.panel = a(0x0c0b11, 120);
        self
    }
    fn tinted(mut self) -> Theme {
        for c in self.back.iter_mut().chain([&mut self.panel, &mut self.card, &mut self.pop, &mut self.text, &mut self.sub, &mut self.accent, &mut self.accent2, &mut self.on_accent, &mut self.hover, &mut self.soft, &mut self.line, &mut self.shadow]) {
            *c = tint(*c);
        }
        self
    }
    pub fn light() -> Theme {
        Theme {
            back: [rgb(0xdcd0ff), rgb(0xefe6ff), rgb(0xe6dcff), rgb(0xfbe6f5)],
            panel: a(0xffffff, 222),
            card: rgb(0xf4f0fd),
            pop: rgb(0xffffff),
            text: rgb(0x2b2342),
            sub: rgb(0x6f6689),
            accent: rgb(0x7d5fe6),
            accent2: rgb(0xb667dc),
            on_accent: rgb(0xffffff),
            hover: a(0x7d5fe6, 20),
            soft: a(0x7d5fe6, 36),
            line: a(0x5a4594, 28),
            shadow: a(0x4b3a80, 56),
            dark: 0.0,
        }
        .tinted()
    }
    pub fn mix(x: &Theme, y: &Theme, t: f32) -> Theme {
        let m = |p: Color32, q: Color32| p.lerp_to_gamma(q, t);
        Theme {
            back: std::array::from_fn(|i| m(x.back[i], y.back[i])),
            panel: m(x.panel, y.panel),
            card: m(x.card, y.card),
            pop: m(x.pop, y.pop),
            text: m(x.text, y.text),
            sub: m(x.sub, y.sub),
            accent: m(x.accent, y.accent),
            accent2: m(x.accent2, y.accent2),
            on_accent: m(x.on_accent, y.on_accent),
            hover: m(x.hover, y.hover),
            soft: m(x.soft, y.soft),
            line: m(x.line, y.line),
            shadow: m(x.shadow, y.shadow),
            dark: x.dark + (y.dark - x.dark) * t,
        }
    }
    pub fn style(&self, ctx: &Context) {
        let mut v = if self.dark > 0.5 { Visuals::dark() } else { Visuals::light() };
        v.selection.bg_fill = self.accent.gamma_multiply(0.45);
        v.window_fill = self.pop;
        v.window_stroke = Stroke::new(1.0, self.line);
        v.override_text_color = Some(self.text);
        v.window_corner_radius = CornerRadius::same(9);
        v.menu_corner_radius = CornerRadius::same(9);
        v.popup_shadow = Shadow { offset: [0, 6], blur: 20, spread: 0, color: self.shadow };
        v.widgets.inactive.bg_fill = self.soft;
        v.widgets.hovered.bg_fill = self.accent;
        v.widgets.active.bg_fill = self.accent;
        ctx.all_styles_mut(|s| {
            s.visuals = v.clone();
            s.interaction.tooltip_delay = 0.35;
            s.interaction.selectable_labels = false;
            s.spacing.item_spacing = vec2(8.0, 6.0);
        });
    }
}

// ---------------------------------------------------------------- iconos (Segoe Fluent Icons)
pub mod ic {
    pub const PHOTOS: &str = "\u{E91B}";
    pub const ALL: &str = "\u{E80A}";
    pub const VIDEO: &str = "\u{E714}";
    pub const PLAY: &str = "\u{E768}";
    pub const PLAY_FILL: &str = "\u{F5B0}";
    pub const PAUSE: &str = "\u{E769}";
    pub const PAUSE_FILL: &str = "\u{F8AE}";
    pub const PREV: &str = "\u{E892}";
    pub const NEXT: &str = "\u{E893}";
    pub const VOL: &str = "\u{E767}";
    pub const MUTE: &str = "\u{E74F}";
    pub const FULL: &str = "\u{E740}";
    pub const UNFULL: &str = "\u{E73F}";
    pub const GEAR: &str = "\u{E713}";
    pub const SEARCH: &str = "\u{E721}";
    pub const HEART: &str = "\u{EB51}";
    pub const HEART_FILL: &str = "\u{EB52}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const FOLDER_OPEN: &str = "\u{E838}";
    pub const TRASH: &str = "\u{E74D}";
    pub const INFO: &str = "\u{E946}";
    pub const ROTATE: &str = "\u{E7AD}";
    pub const COPY: &str = "\u{E8C8}";
    pub const LINK: &str = "\u{E71B}";
    pub const BACK: &str = "\u{E72B}";
    pub const FWD: &str = "\u{E72A}";
    pub const LEFT: &str = "\u{E76B}";
    pub const RIGHT: &str = "\u{E76C}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const MIN: &str = "\u{E921}";
    pub const MAX: &str = "\u{E922}";
    pub const RESTORE: &str = "\u{E923}";
    pub const SORT: &str = "\u{E8CB}";
    pub const GRID: &str = "\u{F0E2}";
    pub const CLOCK: &str = "\u{E823}";
    pub const SUN: &str = "\u{E706}";
    pub const MOON: &str = "\u{E708}";
    pub const CHECK: &str = "\u{E73E}";
    pub const CAMERA: &str = "\u{E722}";
    pub const CC: &str = "\u{E7F0}";
    pub const EQ: &str = "\u{E9E9}";
    pub const DISK: &str = "\u{EDA2}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const DESKTOP: &str = "\u{E7F4}";
    pub const ZOOM_IN: &str = "\u{E8A3}";
    pub const ZOOM_OUT: &str = "\u{E71F}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const PIP: &str = "\u{E8A7}";
    pub const OPEN_WITH: &str = "\u{E7AC}";
    pub const BACK10: &str = "\u{ED3C}";
    pub const FWD30: &str = "\u{ED3D}";
    pub const SHOW: &str = "\u{E786}";
    pub const PALETTE: &str = "\u{E790}";
    pub const SIDEBAR: &str = "\u{E90C}";
    pub const HIDE: &str = "\u{ED1A}";
    pub const REPEAT: &str = "\u{E8EE}";
    pub const REPEAT1: &str = "\u{E8ED}";
    pub const MUSIC: &str = "\u{E8D6}";
    pub const SPEED: &str = "\u{EC4A}";
    pub const FLIP: &str = "\u{E8AB}";
    pub const FIT: &str = "\u{E9A6}";
    pub const WARN: &str = "\u{E7BA}";
    pub const ADD: &str = "\u{E710}";
    pub const CALENDAR: &str = "\u{E787}";
    pub const ALBUM: &str = "\u{E7AA}";
    pub const GROUP: &str = "\u{F168}";
    pub const FLAT: &str = "\u{E81E}";
    pub const DOWN: &str = "\u{E74B}";
    pub const UP: &str = "\u{E74A}";
    pub const EDIT: &str = "\u{E70F}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const REDO: &str = "\u{E7A6}";
    pub const SAVE: &str = "\u{E74E}";
    pub const COMPARE: &str = "\u{E890}";
    pub const WAND: &str = "\u{E945}";
    pub const ROT_L: &str = "\u{E777}";
    pub const TEXT: &str = "\u{E8D2}";
    pub const GLOBE: &str = "\u{E774}";
    pub const ERASER: &str = "\u{E75C}";
    pub const CROP: &str = "\u{E7A8}";
    pub const ADJUST: &str = "\u{E9E9}";
    pub const DRAW: &str = "\u{EE56}";
    pub const PHOTO: &str = "\u{E91B}";
    pub const WALL: &str = "\u{E7B5}";
}

pub fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}
pub fn reg(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icon".into()))
}

pub fn install_fonts(ctx: &Context) {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
    // Las fuentes se proyectan en memoria: no se copian ni retrasan el arranque
    let map = |n: &str| -> Option<&'static [u8]> {
        let f = std::fs::File::open(format!("{dir}{n}")).ok()?;
        let m = unsafe { memmap2::Mmap::map(&f).ok()? };
        Some(&Box::leak(Box::new(m))[..])
    };
    let mut d = FontDefinitions::empty();
    let mut add = |name: &str, files: &[&str]| {
        for f in files {
            if let Some(b) = map(f) {
                d.font_data.insert(name.into(), Arc::new(FontData::from_static(b)));
                return true;
            }
        }
        false
    };
    add("reg", &["segoeui.ttf", "arial.ttf"]);
    add("semi", &["seguisb.ttf", "segoeuib.ttf", "arialbd.ttf"]);
    add("icon", &["SegoeIcons.ttf", "segmdl2.ttf"]);
    let mut fall: Vec<String> = vec![];
    for (n, f) in [("sym", "seguisym.ttf"), ("emoji", "seguiemj.ttf"), ("jp", "YuGothM.ttc"), ("cn", "msyh.ttc"), ("kr", "malgun.ttf")] {
        if add(n, &[f]) {
            fall.push(n.into());
        }
    }
    let fam = |first: &str| -> Vec<String> { std::iter::once(first.to_string()).chain(fall.iter().cloned()).collect() };
    d.families.insert(FontFamily::Proportional, fam("reg"));
    d.families.insert(FontFamily::Monospace, fam("reg"));
    d.families.insert(FontFamily::Name("semi".into()), fam("semi"));
    d.families.insert(FontFamily::Name("icon".into()), vec!["icon".into()]);
    ctx.set_fonts(d);
}

// ---------------------------------------------------------------- dibujo

pub fn elide(p: &Painter, s: &str, f: FontId, c: Color32, w: f32) -> Arc<Galley> {
    let mut j = text::LayoutJob::simple_singleline(s.to_owned(), f, c);
    j.wrap = text::TextWrapping::truncate_at_width(w.max(4.0));
    p.layout_job(j)
}

/// Texto de una línea recortado con puntos suspensivos, centrado en vertical sobre `pos`.
pub fn label(p: &Painter, pos: Pos2, s: &str, f: FontId, c: Color32, w: f32) -> f32 {
    let g = elide(p, s, f, c, w);
    let sz = g.size();
    p.galley(pos2(pos.x, pos.y - sz.y / 2.0), g, c);
    sz.x
}

pub fn shadow(p: &Painter, r: Rect, rad: u8, blur: u8, c: Color32) {
    p.add(Shadow { offset: [0, blur as i8 / 3], blur, spread: 0, color: c }.as_shape(r, CornerRadius::same(rad)));
}

/// Fondo con degradado suave de cuatro esquinas.
pub fn backdrop(p: &Painter, r: Rect, c: &[Color32; 4]) {
    let n = 12u32;
    let mut m = Mesh::default();
    for y in 0..=n {
        for x in 0..=n {
            let (tx, ty) = (x as f32 / n as f32, y as f32 / n as f32);
            let s = |t: f32| t * t * (3.0 - 2.0 * t);
            let top = c[0].lerp_to_gamma(c[1], s(tx));
            let bot = c[2].lerp_to_gamma(c[3], s(tx));
            m.colored_vertex(r.lerp_inside(vec2(tx, ty)), top.lerp_to_gamma(bot, s(ty)));
        }
    }
    for y in 0..n {
        for x in 0..n {
            let i = y * (n + 1) + x;
            m.add_triangle(i, i + 1, i + n + 1);
            m.add_triangle(i + 1, i + n + 1, i + n + 2);
        }
    }
    p.add(Shape::mesh(m));
}

pub fn vgrad(p: &Painter, r: Rect, top: Color32, bot: Color32) {
    p.add(Shape::gradient_rect(r, Direction::TopDown, [top, bot]));
}

/// Barra redondeada con degradado de acento.
pub fn accent_bar(p: &Painter, r: Rect, th: &Theme) {
    if r.width() < 1.0 {
        return;
    }
    let rad = r.height() / 2.0;
    p.rect_filled(r, rad, th.accent);
    let g = r.shrink2(vec2(rad, 0.0));
    if g.width() > 2.0 {
        p.add(Shape::gradient_rect(g, Direction::LeftToRight, [th.accent2, th.accent]));
        p.circle_filled(pos2(g.left(), r.center().y), rad, th.accent2);
    }
}

#[derive(Default, Clone, Copy)]
pub struct Btn {
    pub active: bool,
    pub size: f32,
    pub fill: bool,
    pub danger: bool,
    pub off: bool,
}

pub fn ibtn(ui: &mut Ui, th: &Theme, r: Rect, id: &str, ico: &str, tip: &str, o: Btn) -> Response {
    let sense = if o.off { Sense::hover() } else { Sense::click() };
    let resp = ui.interact(r, ui.scope_id().with(id), sense);
    let t = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered() && !o.off, 0.12);
    let press = if resp.is_pointer_button_down_on() { 0.92 } else { 1.0 };
    let p = ui.painter();
    let rad = (r.height() * 0.3).min(10.0);
    if o.fill {
        p.rect_filled(r, r.height() / 2.0, th.accent.lerp_to_gamma(Color32::WHITE, t * 0.18));
    } else if o.active {
        p.rect_filled(r, rad, th.soft);
    }
    if t > 0.0 && !o.fill {
        let c = if o.danger { rgb(0xe5484d) } else { th.hover };
        p.rect_filled(r, if o.danger { 0.0 } else { rad }, c.gamma_multiply(t));
    }
    let c = if o.fill {
        th.on_accent
    } else if o.off {
        th.sub.gamma_multiply(0.45)
    } else if o.active {
        th.accent
    } else if o.danger {
        th.text.lerp_to_gamma(Color32::WHITE, t)
    } else {
        th.text.gamma_multiply(0.86 + 0.14 * t)
    };
    let s = if o.size > 0.0 { o.size } else { 15.0 };
    p.text(r.center(), Align2::CENTER_CENTER, ico, icon(s * press), c);
    if tip.is_empty() { resp } else { resp.on_hover_text(tip) }
}

/// Botón con icono opcional y texto; devuelve también el ancho usado.
pub fn tbtn(ui: &mut Ui, th: &Theme, at: Pos2, h: f32, id: &str, ico: &str, txt: &str, o: Btn) -> (Response, f32) {
    let g = ui.painter().layout_no_wrap(txt.into(), semi(12.5), th.text);
    let iw = if ico.is_empty() { 0.0 } else { 22.0 };
    let w = g.size().x + iw + 24.0;
    let r = Rect::from_min_size(at, vec2(w, h));
    let resp = ui.interact(r, ui.scope_id().with(id), Sense::click());
    let t = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
    let p = ui.painter();
    let (bg, fg) = if o.fill && o.danger {
        (rgb(0xd9444a).lerp_to_gamma(Color32::WHITE, t * 0.12), Color32::WHITE)
    } else if o.fill {
        (th.accent.lerp_to_gamma(Color32::WHITE, t * 0.15), th.on_accent)
    } else if o.active {
        (th.soft, th.accent)
    } else {
        (th.hover.gamma_multiply(0.7 + t * 0.9), th.text)
    };
    p.rect_filled(r, 8.0, bg);
    if iw > 0.0 {
        p.text(pos2(r.left() + 19.0, r.center().y), Align2::CENTER_CENTER, ico, icon(13.0), fg);
    }
    p.text(pos2(r.left() + 12.0 + iw, r.center().y), Align2::LEFT_CENTER, txt, semi(12.5), fg);
    (resp, w)
}

/// Deslizador; doble clic vuelve a `def`.
pub fn slider(ui: &mut Ui, th: &Theme, r: Rect, id: Id, v: &mut f32, lo: f32, hi: f32, def: f32) -> Response {
    let mut resp = ui.interact(r.expand2(vec2(6.0, 5.0)), id, Sense::click_and_drag());
    let old = *v;
    if resp.double_clicked() {
        *v = def;
    } else if resp.dragged() || resp.is_pointer_button_down_on() {
        if let Some(p) = resp.interact_pointer_pos() {
            let k = ((p.x - r.left()) / r.width()).clamp(0.0, 1.0);
            *v = lo + (hi - lo) * k;
            // imán suave en el valor neutro
            if (*v - def).abs() < (hi - lo) * 0.012 {
                *v = def;
            }
        }
    }
    if *v != old {
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered() || resp.dragged(), 0.12);
    let p = ui.painter();
    let k = ((*v - lo) / (hi - lo)).clamp(0.0, 1.0);
    let y = r.center().y;
    let hh = 2.0 + t * 0.6;
    let track = Rect::from_min_max(pos2(r.left(), y - hh), pos2(r.right(), y + hh));
    p.rect_filled(track, hh, th.soft);
    let x = r.left() + r.width() * k;
    let x0 = r.left() + r.width() * if lo < 0.0 && def == 0.0 { (0.0 - lo) / (hi - lo) } else { 0.0 };
    accent_bar(p, Rect::from_min_max(pos2(x.min(x0), y - hh), pos2(x.max(x0), y + hh)), th);
    p.circle_filled(pos2(x, y), 6.0 + t * 1.5, th.accent);
    p.circle_filled(pos2(x, y), 2.6 + t, if th.dark > 0.5 { th.on_accent } else { Color32::WHITE });
    resp
}

pub fn toggle(ui: &mut Ui, th: &Theme, r: Rect, id: Id, v: &mut bool) -> bool {
    let resp = ui.interact(r, id, Sense::click());
    if resp.clicked() {
        *v = !*v;
    }
    let t = ui.ctx().animate_bool_with_time(id.with("t"), *v, 0.14);
    let p = ui.painter();
    let b = Rect::from_center_size(pos2(r.right() - 19.0, r.center().y), vec2(38.0, 21.0));
    p.rect_filled(b, 10.5, th.soft.lerp_to_gamma(th.accent, t));
    let x = egui::lerp(b.left() + 10.5..=b.right() - 10.5, t);
    p.circle_filled(pos2(x, b.center().y), 7.2, th.sub.lerp_to_gamma(if th.dark > 0.5 { th.on_accent } else { Color32::WHITE }, t));
    resp.clicked()
}

/// Selector segmentado con textos; devuelve el nuevo índice al cambiar.
pub fn segments(ui: &mut Ui, th: &Theme, r: Rect, id: Id, opts: &[&str], cur: usize, f: FontId, tips: &[&str]) -> Option<usize> {
    let mut out = None;
    ui.painter().rect_filled(r, 9.0, th.hover);
    let w = r.width() / opts.len() as f32;
    let x = ui.ctx().animate_value_with_time(id.with("x"), cur as f32, 0.16);
    if cur < opts.len() {
        let s = Rect::from_min_size(pos2(r.left() + x * w, r.top()), vec2(w, r.height())).shrink(2.0);
        ui.painter().rect_filled(s, 7.0, if th.dark > 0.5 { th.soft } else { Color32::WHITE });
    }
    for (i, o) in opts.iter().enumerate() {
        let c = Rect::from_min_size(pos2(r.left() + i as f32 * w, r.top()), vec2(w, r.height()));
        let mut resp = ui.interact(c, id.with(i), Sense::click());
        if let Some(t) = tips.get(i) {
            resp = resp.on_hover_text(*t);
        }
        let col = if i == cur { th.accent } else if resp.hovered() { th.text } else { th.sub };
        ui.painter().text(c.center(), Align2::CENTER_CENTER, o, f.clone(), col);
        if resp.clicked() && i != cur {
            out = Some(i);
        }
    }
    out
}

pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(4)
}

/// Un pétalo: dos arcos que se juntan en punta. `b` es la base; `g`, el giro en grados.
fn petal(b: Pos2, len: f32, wide: f32, g: f32) -> Vec<Pos2> {
    let (s, c) = g.to_radians().sin_cos();
    let n = 14;
    let at = |t: f32, side: f32| {
        // más ancho arriba que en la base
        let w = (t.powf(0.8) * std::f32::consts::PI).sin().max(0.0).powf(0.85) * wide * side;
        let (x, y) = (w, -t * len);
        b + vec2(x * c - y * s, x * s + y * c)
    };
    (0..=n).map(|i| at(i as f32 / n as f32, 1.0)).chain((1..n).rev().map(|i| at(i as f32 / n as f32, -1.0))).collect()
}

/// Logotipo: la flor del icono, simplificada y con el color elegido.
pub fn logo(p: &Painter, r: Rect, th: &Theme) {
    let w = r.width();
    p.rect_filled(r, w * 0.29, tint(rgb(0x8160ea)));
    let base = pos2(r.center().x, r.top() + w * 0.83);
    for g in [-44.0, 44.0] {
        p.add(Shape::convex_polygon(petal(base, w * 0.6, w * 0.15, g), Color32::from_white_alpha(140), Stroke::NONE));
    }
    p.add(Shape::convex_polygon(petal(base, w * 0.68, w * 0.18, 0.0), Color32::WHITE, Stroke::NONE));
    let _ = th;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tinte() {
        let lum = |c: Color32| 0.2126 * (c.r() as f32 / 255.0).powf(2.2) + 0.7152 * (c.g() as f32 / 255.0).powf(2.2) + 0.0722 * (c.b() as f32 / 255.0).powf(2.2);
        let c = rgb(0x7d5fe6);
        assert_eq!(tint_by(c, 0.0, 1.0), c);
        let k = tint_by(c, 360.0, 1.0);
        assert!((k.r() as i32 - c.r() as i32).abs() < 4 && (k.b() as i32 - c.b() as i32).abs() < 4, "{k:?}");
        for (n, h, m) in TINTS {
            let k = tint_by(c, *h, *m);
            let contrast = 1.05 / (lum(k) + 0.05);
            assert!(contrast > 3.4, "{n}: el texto blanco no se leería ({contrast:.1})");
        }
    }
}
