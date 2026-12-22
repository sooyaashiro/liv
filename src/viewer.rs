//! Visor a pantalla completa: fotos con zoom fluido y reproductor de video con todos los controles.
use crate::app::{cover, mi, rgbc, spinner, Act, App, MenuItem};
use crate::model::*;
use crate::ocr::Reading;
use crate::theme::{ic, Theme, *};
use crate::{decode, thumbs, winutil};
use eframe::egui::{self, emath::Rot2, epaint::RectShape, *};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

// ---------------------------------------------------------------- carga de fotos a resolución completa

type PicMsg = (String, u32, Option<decode::Pic>);
struct Pic {
    path: String,
    max: u32,
    tex: Option<TextureHandle>,
    w: u32,
    h: u32,
}
struct Pics {
    q: Arc<(Mutex<(Vec<(String, u32)>, bool)>, Condvar)>,
    rx: Receiver<PicMsg>,
    got: Vec<Pic>,
    asked: Vec<(String, u32)>,
}
impl Pics {
    fn new() -> Pics {
        let (_tx, rx): (Sender<PicMsg>, _) = std::sync::mpsc::channel();
        Pics { q: Default::default(), rx, got: vec![], asked: vec![] }
    }
    fn start(&mut self, ctx: &Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.rx = rx;
        for _ in 0..3 {
            let (q, tx, ctx) = (self.q.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || loop {
                let r = {
                    let mut g = q.0.lock().unwrap();
                    loop {
                        if g.1 {
                            return;
                        }
                        if !g.0.is_empty() {
                            break g.0.remove(0);
                        }
                        g = q.1.wait(g).unwrap();
                    }
                };
                let p = decode::decode(std::path::Path::new(&r.0), r.1);
                let _ = tx.send((r.0, r.1, p));
                ctx.request_repaint();
            });
        }
    }
    /// Pide en orden de prioridad; reemplaza lo que aún no empezó.
    fn want(&mut self, v: Vec<(String, u32)>) {
        let need: Vec<_> = v.into_iter().filter(|r| !self.got.iter().any(|p| p.path == r.0 && p.max >= r.1)).collect();
        let mut g = self.q.0.lock().unwrap();
        let queued = std::mem::take(&mut g.0);
        self.asked.retain(|a| !queued.contains(a));
        for r in need {
            if !self.asked.contains(&r) {
                self.asked.push(r.clone());
                g.0.push(r);
            }
        }
        drop(g);
        self.q.1.notify_all();
    }
    fn poll(&mut self, ctx: &Context, keep: &[String]) {
        while let Ok((path, max, p)) = self.rx.try_recv() {
            self.asked.retain(|a| !(a.0 == path && a.1 == max));
            let (tex, w, h) = match p {
                Some(p) => {
                    let o = TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));
                    (Some(ctx.load_texture("foto", p.img, o)), p.w, p.h)
                }
                None => (None, 0, 0),
            };
            self.got.retain(|g| !(g.path == path && g.max <= max));
            // si ya cabe entera, no hace falta pedir más
            let max = if w.max(h) <= max { u32::MAX } else { max };
            self.got.push(Pic { path, max, tex, w, h });
        }
        self.got.retain(|g| keep.contains(&g.path));
    }
    fn best(&self, path: &str) -> Option<&Pic> {
        self.got.iter().filter(|g| g.path == path).max_by_key(|g| g.max)
    }
}
impl Drop for Pics {
    fn drop(&mut self) {
        self.q.0.lock().unwrap().1 = true;
        self.q.1.notify_all();
    }
}

// ---------------------------------------------------------------- zonas ocupadas de la franja de abajo

fn tools_rect(r: Rect, fs: bool) -> Rect {
    Rect::from_center_size(pos2(r.center().x, r.bottom() - 86.0 - if fs { 6.0 } else { 0.0 }), vec2(11.0 * 38.0 + 66.0, 42.0))
}
fn text_rect(r: Rect, fs: bool) -> Rect {
    let q = tools_rect(r, fs);
    Rect::from_center_size(q.center(), vec2((r.width() - 40.0).min(520.0), 42.0))
}
const MINI: f32 = 46.0;
/// Lo que de verdad ocupan la barra y las miniaturas: pulsar en el resto de la franja sale del visor.
fn low_bar(r: Rect, fs: bool, idx: usize, n: usize, reading: bool) -> [Rect; 2] {
    let tools = if reading { text_rect(r, fs) } else { tools_rect(r, fs) }.expand(8.0);
    let step = MINI + 5.0;
    let half = (r.width() - 60.0).min(step * 13.0) / 2.0;
    let left = (idx as f32 * step + MINI / 2.0 + 6.0).min(half);
    let right = (n.saturating_sub(idx + 1) as f32 * step + MINI / 2.0 + 6.0).min(half);
    let (x, y) = (r.center().x, r.bottom() - 34.0);
    let strip = Rect::from_min_max(pos2(x - left, y - 30.0), pos2(x + right, r.bottom()));
    [tools, if n > 1 { strip } else { Rect::NOTHING }]
}

// ---------------------------------------------------------------- estado

pub struct Viewer {
    paths: Vec<String>,
    idx: usize,
    first: usize,
    from: Option<Rect>,
    born: f64,
    pub closing: Option<f64>,
    /// cuándo se pidió el cambio de video, para medirlo
    asked: Option<std::time::Instant>,
    pub need_load: bool,
    pub tab: Option<u8>,
    pub copy_image: bool,
    /// altura de subtítulos enviada al motor (suben mientras se ve la barra)
    subpos: i32,
    pics: Option<Pics>,
    keys: HashMap<String, u64>,
    amb: Option<(String, TextureHandle)>,
    // foto
    z: f32,
    zs: f32,
    pan: Vec2,
    pans: Vec2,
    rot: i32,
    flip: bool,
    slide: Option<f64>,
    // video
    adj: [f32; 5],
    vz: f32,
    vpan: Vec2,
    vrot: i32,
    aspect: usize,
    fill: bool,
    deint: bool,
    sub_delay: f32,
    aud_delay: f32,
    remain: bool,
    last_move: f64,
    seek: Option<f64>,
    seek_sent: f64,
    ended: bool,
    flash: Option<(&'static str, String, f64)>,
    awake: bool,
    shader: Option<String>,
    reapply: bool,
    fitpx: f32,
    /// se pulsó fuera de la foto (al soltar ahí mismo, sale) y cuándo fue la última salida
    out: bool,
    out_at: f64,
    pub edit: Option<Box<crate::editor::Editor>>,
    /// texto leído en la foto, mientras ese modo está abierto
    pub reading: Option<Reading>,
    /// posiciones de los videos en la lista, y el largo con que se calcularon
    films: (usize, Vec<u32>),
}

impl Viewer {
    pub fn new(paths: Vec<String>, idx: usize, from: Option<Rect>, now: f64) -> Viewer {
        Viewer {
            paths,
            idx,
            first: idx,
            from,
            born: now,
            closing: None,
            need_load: true,
            tab: None,
            copy_image: false, subpos: -1,
            pics: None,
            keys: HashMap::new(),
            amb: None,
            z: 1.0,
            zs: 1.0,
            pan: Vec2::ZERO,
            pans: Vec2::ZERO,
            rot: 0,
            flip: false,
            slide: None,
            adj: [0.0; 5],
            vz: 0.0,
            vpan: Vec2::ZERO,
            vrot: 0,
            aspect: 0,
            fill: false,
            deint: false,
            sub_delay: 0.0,
            aud_delay: 0.0,
            remain: false,
            last_move: now,
            seek: None,
            seek_sent: 0.0,
            ended: false,
            flash: None,
            awake: false,
            shader: None,
            reapply: false,
            fitpx: 1.0,
            out: false,
            out_at: now,
            reading: None,
            films: (usize::MAX, vec![]),
            edit: None,
            asked: Some(std::time::Instant::now()),
        }
    }
    pub fn path(&self) -> &str {
        &self.paths[self.idx]
    }
    pub fn covers(&self, now: f64) -> bool {
        self.closing.is_none() && now - self.born > 0.3
    }
    /// Miniatura que está «volando»: la galería deja su hueco vacío.
    pub fn flying(&self) -> Option<u64> {
        (self.from.is_some() && self.idx == self.first).then(|| hash_full(self.path()))
    }
    /// Quita archivos borrados; falso si no queda ninguno.
    pub fn removed(&mut self, gone: &[String]) -> bool {
        let before = self.paths[..self.idx].iter().filter(|p| gone.contains(p)).count();
        self.paths.retain(|p| !gone.contains(p));
        self.from = None;
        self.need_load = true;
        if self.paths.is_empty() {
            return false;
        }
        self.idx = (self.idx - before).min(self.paths.len() - 1);
        self.reset_photo();
        true
    }
    fn films(&mut self) -> &[u32] {
        if self.films.0 != self.paths.len() {
            self.films = (self.paths.len(), (0..self.paths.len() as u32).filter(|i| film(&self.paths[*i as usize])).collect());
        }
        &self.films.1
    }
    /// El de al lado. Con `only`, desde un video se salta todo lo que no lo sea.
    fn beside(&mut self, d: i64, only: bool) -> Option<usize> {
        let (i, n) = (self.idx, self.paths.len());
        if only && film(self.path()) {
            let f = self.films();
            let at = f.partition_point(|x| (*x as usize) < i) as i64 + d;
            return usize::try_from(at).ok().and_then(|k| f.get(k)).map(|x| *x as usize);
        }
        usize::try_from(i as i64 + d).ok().filter(|k| *k < n)
    }
    pub fn toggle_text(&mut self, ctx: &Context) {
        if motor(self.path()) {
            return;
        }
        self.slide = None;
        self.reading = if self.reading.is_some() { None } else { Some(Reading::start(ctx, self.path(), self.rot.rem_euclid(4), self.flip)) };
    }
    /// Prepara la vista para editar; devuelve cómo estaba volteada y girada.
    pub fn stop_for_edit(&mut self) -> (bool, i32) {
        let r = (self.flip, self.rot);
        (self.slide, self.tab, self.reading) = (None, None, None);
        self.reset_photo();
        r
    }
    /// Tras guardar: muestra la copia nueva o vuelve a leer la que cambió.
    fn edited(&mut self, path: String, replaced: bool) {
        if !replaced {
            self.paths.insert(self.idx + 1, path);
            self.idx += 1;
            self.from = None;
        } else {
            self.keys.remove(&path);
            if let Some(p) = &mut self.pics {
                p.got.retain(|g| g.path != path);
                p.asked.retain(|a| a.0 != path);
            }
            self.amb = None;
        }
        self.reset_photo();
    }
    fn reset_photo(&mut self) {
        (self.z, self.zs, self.pan, self.pans, self.rot, self.flip) = (1.0, 1.0, Vec2::ZERO, Vec2::ZERO, 0, false);
    }
    fn say(&mut self, ico: &'static str, s: impl Into<String>, now: f64) {
        self.flash = Some((ico, s.into(), now));
    }
}

/// ¿Lo abre el motor de video? (videos, audio y GIF animados)
/// Deja en la memoria de Windows el principio y el final (ahí van los índices) de los videos vecinos,
/// para que el siguiente no espere al disco. No toca los que sólo están en la nube.
fn warm(paths: Vec<String>) {
    use std::io::{Read, Seek, SeekFrom};
    use std::os::windows::fs::MetadataExt;
    if paths.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        const CLOUD: u32 = 0x1000 | 0x40000 | 0x400000;
        let mut b = vec![0u8; 1 << 20];
        for p in paths {
            let Ok(m) = std::fs::metadata(&p) else { continue };
            if m.file_attributes() & CLOUD != 0 {
                continue;
            }
            let Ok(mut f) = std::fs::File::open(&p) else { continue };
            for _ in 0..4 {
                if f.read(&mut b).unwrap_or(0) == 0 {
                    break;
                }
            }
            if m.len() > 5 << 20 && f.seek(SeekFrom::End(-(1 << 20))).is_ok() {
                let _ = f.read(&mut b);
            }
        }
    });
}

pub fn motor(p: &str) -> bool {
    let e = ext_of(p).to_ascii_lowercase();
    kind_of(p) != Some(Kind::Photo) || e == "gif" || e == "apng"
}
pub fn editable(p: &str) -> bool {
    !motor(p)
}
fn film(p: &str) -> bool {
    motor(p) && !is_gif(p)
}
fn is_gif(p: &str) -> bool {
    kind_of(p) == Some(Kind::Photo)
}

const EQ_HZ: [u32; 10] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
const EQ_PRE: [(&str, [f32; 10]); 6] = [
    ("Plano", [0.0; 10]),
    ("Graves", [7.0, 6.0, 4.5, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Voces", [-4.0, -3.0, -1.0, 1.5, 3.5, 4.5, 4.0, 2.5, 0.5, -1.0]),
    ("Cine", [5.0, 4.0, 2.0, 0.0, -1.0, 0.0, 1.5, 3.0, 3.5, 3.0]),
    ("Rock", [4.5, 3.5, 1.5, -1.0, -2.0, -0.5, 1.5, 3.0, 4.0, 4.5]),
    ("Agudos", [0.0, 0.0, 0.0, 0.0, 0.0, 1.5, 3.0, 4.5, 6.0, 6.5]),
];

impl App {
    // ------------------------------------------------------------ ajustes del motor

    pub fn apply_all_video(&self) {
        let Some(p) = &self.player else { return };
        let (m, s) = (&p.mpv, &self.set);
        let q: [&str; 6] = match s.quality {
            0 => ["bilinear", "bilinear", "bilinear", "no", "no", "no"],
            1 => ["spline36", "bilinear", "mitchell", "yes", "yes", "no"],
            2 => ["ewa_lanczossharp", "spline36", "mitchell", "yes", "yes", "no"],
            _ => ["ewa_lanczos4sharpest", "ewa_lanczossharp", "ewa_robidouxsharp", "yes", "yes", "yes"],
        };
        for (k, v) in ["scale", "cscale", "dscale", "correct-downscaling", "sigmoid-upscaling", "linear-downscaling"].iter().zip(q) {
            m.set(k, v);
        }
        m.set("deband", if s.deband && s.quality > 0 { "yes" } else { "no" });
        m.set("tone-mapping", &s.tone);
        m.set("hwdec", if s.hwdec { "auto-safe" } else { "no" });
        m.set("volume", &format!("{:.0}", s.volume));
        self.apply_subs();
        self.apply_audio();
        self.apply_shaders();
    }

    fn apply_subs(&self) {
        let Some(p) = &self.player else { return };
        let (m, s) = (&p.mpv, &self.set);
        m.set("sub-scale", &format!("{:.2}", s.sub_scale));
        m.set("sub-border-size", &format!("{:.1}", s.sub_border));
        m.set("sub-color", &format!("#{:06X}", s.sub_color));
        m.set("sub-bold", if s.sub_bold { "yes" } else { "no" });
        m.set("sub-ass-override", if s.sub_force { "force" } else { "scale" });
    }

    fn apply_audio(&self) {
        let Some(p) = &self.player else { return };
        let s = &self.set;
        let mut f = vec![];
        if s.eq_on {
            for (hz, g) in EQ_HZ.iter().zip(s.eq) {
                if g.abs() > 0.05 {
                    f.push(format!("equalizer=f={hz}:t=o:w=1:g={g:.1}"));
                }
            }
        }
        if s.voice {
            f.push("highpass=f=90".into());
            f.push("equalizer=f=2500:t=o:w=1.6:g=5".into());
        }
        if s.night {
            f.push("acompressor=threshold=0.06:ratio=6:attack=15:release=300:makeup=3".into());
        }
        if s.normalize {
            f.push("dynaudnorm=f=250:g=15:p=0.9".into());
        }
        if !f.is_empty() {
            f.push("alimiter=limit=0.97:level=0".into());
        }
        p.mpv.set("af", &if f.is_empty() { String::new() } else { format!("lavfi=[{}]", f.join(",")) });
    }

    /// Nitidez propia (adaptada al contraste, sin halos) como sombreador de mpv, y el que elija la persona.
    fn apply_shaders(&self) {
        let Some(p) = &self.player else { return };
        p.mpv.cmd_async(&["change-list", "glsl-shaders", "clr", ""]);
        if self.set.sharp > 0.5 {
            let f = data_dir().join(format!("nitidez_{:.0}.glsl", self.set.sharp));
            let src = format!(
                "//!HOOK OUTPUT\n//!BIND HOOKED\n//!DESC Liv: nitidez adaptativa\nvec4 hook() {{\n    vec4 c = HOOKED_tex(HOOKED_pos);\n    vec3 n = HOOKED_texOff(vec2(0.0, -1.0)).rgb, s = HOOKED_texOff(vec2(0.0, 1.0)).rgb;\n    vec3 e = HOOKED_texOff(vec2(1.0, 0.0)).rgb, w = HOOKED_texOff(vec2(-1.0, 0.0)).rgb;\n    vec3 lo = min(c.rgb, min(min(n, s), min(e, w))), hi = max(c.rgb, max(max(n, s), max(e, w)));\n    vec3 amp = sqrt(clamp(min(lo, 1.0 - hi) / max(hi, vec3(1e-4)), 0.0, 1.0));\n    vec3 k = -amp * {:.4};\n    c.rgb = clamp((c.rgb + (n + s + e + w) * k) / (1.0 + 4.0 * k), 0.0, 1.0);\n    return c;\n}}\n",
                0.02 + self.set.sharp / 100.0 * 0.18
            );
            if std::fs::write(&f, src).is_ok() {
                p.mpv.cmd_async(&["change-list", "glsl-shaders", "append", f.to_str().unwrap_or("")]);
            }
        }
        if let Some(s) = self.viewer.as_ref().and_then(|v| v.shader.as_ref()) {
            p.mpv.cmd_async(&["change-list", "glsl-shaders", "append", s]);
        }
    }

    fn apply_file(&self, v: &Viewer) {
        let Some(p) = &self.player else { return };
        let m = &p.mpv;
        for (k, x) in ["brightness", "contrast", "saturation", "gamma", "hue"].iter().zip(v.adj) {
            m.set(k, &format!("{x:.0}"));
        }
        m.set("video-zoom", &format!("{:.3}", v.vz));
        m.set("video-pan-x", &format!("{:.4}", v.vpan.x));
        m.set("video-pan-y", &format!("{:.4}", v.vpan.y));
        m.set("video-rotate", &(v.vrot.rem_euclid(4) * 90).to_string());
        m.set("video-aspect-override", ["no", "16:9", "4:3", "21:9", "1:1"][v.aspect]);
        m.set("panscan", if v.fill { "1" } else { "0" });
        m.set("deinterlace", if v.deint { "yes" } else { "no" });
        m.set("sub-delay", &format!("{:.2}", v.sub_delay));
        m.set("audio-delay", &format!("{:.2}", v.aud_delay));
    }

    pub fn remember_pos(&mut self) {
        let (Some(v), Some(p)) = (&self.viewer, &self.player) else { return };
        Self::keep_pos(&mut self.set, v, p);
    }
    fn keep_pos(set: &mut crate::settings::Settings, v: &Viewer, p: &crate::mpv::Player) {
        if !motor(v.path()) || is_gif(v.path()) || !p.loaded || v.need_load {
            return;
        }
        let (Some(t), Some(d)) = (p.f("time-pos"), p.f("duration")) else { return };
        if d > 60.0 && t > 10.0 && t < d * 0.95 {
            set.resume.insert(v.path().into(), t as f32);
        } else {
            set.resume.remove(v.path());
        }
    }

    fn step(&mut self, v: &mut Viewer, d: i64, now: f64) {
        let to = if d.abs() == 1 { v.beside(d, self.set.only_video) } else { usize::try_from(v.idx as i64 + d).ok().filter(|k| *k < v.paths.len()) };
        let Some(n) = to else {
            v.slide = None;
            if self.set.only_video && film(v.path()) && v.films().len() < v.paths.len() {
                v.say(ic::VIDEO, if d > 0 { "No hay más videos" } else { "Es el primer video" }, now);
            }
            return;
        };
        if let Some(p) = &mut self.player {
            Self::keep_pos(&mut self.set, v, p);
            if motor(v.path()) && !motor(&v.paths[n]) {
                p.stop();
            }
        }
        v.idx = n;
        v.need_load = true;
        v.asked = Some(std::time::Instant::now());
        v.ended = false;
        v.seek = None;
        v.reset_photo();
        if v.vz != 0.0 || v.vrot != 0 {
            (v.vz, v.vpan, v.vrot) = (0.0, Vec2::ZERO, 0);
        }
        if v.slide.is_some() {
            v.slide = Some(now + self.set.slide_secs as f64);
        }
    }

    fn fullscreen(ctx: &Context) -> bool {
        ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
    }
    fn toggle_full(ctx: &Context) {
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!Self::fullscreen(ctx)));
    }

    fn toggle_pip(&mut self, ctx: &Context, v: &mut Viewer) {
        match self.pip.take() {
            Some(old) => {
                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::Normal));
                ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(vec2(560.0, 380.0)));
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(old));
            }
            None => {
                let size = ctx.input(|i| i.viewport().inner_rect).map_or(vec2(1200.0, 800.0), |r| r.size());
                if Self::fullscreen(ctx) {
                    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
                }
                ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
                v.tab = None;
                self.pip = Some(size);
                let a = self.player.as_ref().and_then(|p| Some(p.f("dwidth")? / p.f("dheight")?)).unwrap_or(16.0 / 9.0) as f32;
                let s = if a >= 1.0 { vec2(480.0, 480.0 / a) } else { vec2(420.0 * a, 420.0) };
                ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(vec2(180.0, 120.0)));
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(s));
                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
            }
        }
    }

    /// Devuelve si empezó a cerrarse ahora.
    /// Un paso atrás: el panel, la pantalla completa, la miniventana y, por último, el visor.
    fn step_out(&mut self, ctx: &Context, v: &mut Viewer, now: f64) {
        if v.reading.is_some() {
            v.reading = None;
        } else if v.tab.is_some() {
            v.tab = None;
        } else if Self::fullscreen(ctx) {
            Self::toggle_full(ctx);
        } else if self.pip.is_some() {
            self.toggle_pip(ctx, v);
        } else {
            self.close_viewer(ctx, v, now);
        }
    }
    pub fn close_viewer(&mut self, ctx: &Context, v: &mut Viewer, now: f64) -> bool {
        if v.closing.is_some() {
            return false;
        }
        if let Some(p) = &mut self.player {
            Self::keep_pos(&mut self.set, v, p);
            p.stop();
        }
        if Self::fullscreen(ctx) {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
        }
        if self.pip.is_some() {
            self.toggle_pip(ctx, v);
        }
        v.closing = Some(now);
        self.pick_path(v.path());
        v.tab = None;
        self.set.save();
        self.future.push(crate::app::Ahead::File(v.path().to_string())); // «adelante» lo reabre
        true
    }

    fn shot(&mut self, ctx: &Context, subs: bool) {
        let Some(p) = &self.player else { return };
        let d = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Pictures").join("Liv");
        let _ = std::fs::create_dir_all(&d);
        let name = self.viewer_name.clone();
        let t = duracion(p.f("time-pos").unwrap_or(0.0)).replace(':', ".");
        let mut f = d.join(format!("{name} {t}.png"));
        let mut n = 2;
        while f.exists() {
            f = d.join(format!("{name} {t} ({n}).png"));
            n += 1;
        }
        p.mpv.cmd_async(&["screenshot-to-file", f.to_str().unwrap_or("captura.png"), if subs { "subtitles" } else { "video" }]);
        self.toast(ctx, "Captura guardada en Imágenes\\Liv", ic::CAMERA);
    }

    // ------------------------------------------------------------ dibujo

    pub fn viewer_ui(&mut self, ui: &mut Ui, full: Rect) {
        let Some(mut v) = self.viewer.take() else { return };
        let ctx = ui.ctx().clone();
        let now = ui.input(|i| i.time);
        self.viewer_name = split_path(v.path()).1.rsplit_once('.').map_or(v.path(), |x| x.0).to_string();
        if v.pics.is_none() {
            let mut p = Pics::new();
            p.start(&ctx);
            v.pics = Some(p);
        }
        let path = v.path().to_string();
        let mot = motor(&path);
        // el video siempre sobre negro; las fotos con el tema de la app
        let th = if mot { Theme::dark() } else { self.th };
        let t = match v.closing {
            Some(c) => 1.0 - ease_out(((now - c) / 0.22) as f32),
            None => ease_out(((now - v.born) / 0.26) as f32),
        };
        if v.closing.map_or(false, |c| now - c > 0.22) {
            winutil::keep_awake(false);
            return;
        }
        if t < 1.0 {
            ctx.request_repaint();
        }
        // atrapa el ratón: nada de lo de abajo responde
        let stage = ui.interact(full, Id::unique("escena"), Sense::click_and_drag());
        let fs = Self::fullscreen(&ctx);
        let base = if mot { Color32::BLACK } else if th.dark > 0.5 { rgbc(0x0f0c17) } else { rgbc(0xf2edfb) };
        ui.painter().rect_filled(full, 0.0, base.gamma_multiply(t));

        // miniaturas de la tira y de la entrada
        let (a, b) = (v.idx.saturating_sub(9), (v.idx + 10).min(v.paths.len()));
        let mut order: Vec<usize> = (a..b).collect();
        order.sort_by_key(|i| i.abs_diff(v.idx));
        for &i in &order {
            let p = &v.paths[i];
            if !v.keys.contains_key(p) {
                let k = match self.lib.find(p) {
                    Some(i) => self.lib.key(i),
                    None => std::fs::metadata(p).map_or(0, |m| {
                        let it = crate::scan::make_item("x", Kind::Photo, &m);
                        media_key(hash_full(p), it.size, it.mtime)
                    }),
                };
                v.keys.insert(p.clone(), k);
            }
        }
        let reqs: Vec<(u64, Box<dyn FnOnce() -> (String, bool)>)> = order
            .iter()
            .filter(|i| self.lib.find(&v.paths[**i]).map_or(true, |k| !self.lib.items[k as usize].cloud))
            .map(|&i| {
                let p = v.paths[i].clone();
                let vid = kind_of(&p) != Some(Kind::Photo);
                (v.keys[&p], Box::new(move || (p, vid)) as Box<dyn FnOnce() -> (String, bool)>)
            })
            .collect();
        self.thumbs.want(reqs.into_iter());
        let mini = self.thumbs.get(v.keys[&path]).and_then(|s| s.tex.clone());

        if v.edit.is_some() && v.closing.is_none() {
            let mut e = v.edit.take().unwrap();
            if self.menu.is_none() && ui.input(|i| i.key_pressed(Key::Escape)) {
                e.quit();
            }
            let saved = self.editor_ui(ui, &mut e, full, mini, now);
            if !e.leave {
                v.edit = Some(e);
            }
            if let Some((p, rep)) = saved {
                self.file_saved(&p);
                self.toast(&ctx, if rep { "Foto actualizada; la anterior está en la papelera".to_string() } else { format!("Guardada como {}", split_path(&p).1) }, ic::CHECK);
                v.edited(p, rep);
            }
            ctx.request_repaint_after_secs(0.3);
            self.viewer = Some(v);
            return;
        }
        let pip = self.pip.is_some();
        if ui.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_down() || i.events.iter().any(|e| matches!(e, Event::Key { .. }))) {
            v.last_move = now;
        }
        let playing = mot && self.player.as_ref().map_or(false, |p| p.loaded && !p.b("pause") && !p.b("eof-reached"));
        if playing != v.awake {
            v.awake = playing;
            winutil::keep_awake(playing);
        }
        let idle = now - v.last_move > 2.3;
        let inside = ui.input(|i| i.pointer.has_pointer());
        let quiet = if mot { playing } else { fs };
        let show = v.closing.is_none() && !(quiet && v.tab.is_none() && v.seek.is_none() && (idle || !inside) && self.menu.is_none());
        let ua = ctx.animate_bool_with_time(Id::unique("vis-ui"), show, 0.22) * t;
        if show && quiet {
            ctx.request_repaint_after_secs((2.35 - (now - v.last_move)).max(0.02) as f32);
        }
        if !show && inside && self.menu.is_none() {
            ctx.set_cursor_icon(CursorIcon::None);
        }

        if let Some(p) = self.player.as_ref().filter(|p| mot && p.loaded) {
            let top = 100.0 * (1.0 - 122.0 / full.height().max(200.0));
            let want = if show && !pip { self.set.sub_pos.min(top) } else { self.set.sub_pos }.round() as i32;
            if want != v.subpos {
                v.subpos = want;
                p.mpv.set("sub-pos", &want.to_string());
            }
        }
        let blocked = self.menu.is_some();
        // el panel lateral empuja la imagen en lugar de taparla
        let pw = 340.0 * ctx.animate_bool_with_time_and_easing(Id::unique("vis-panel"), v.tab.is_some(), 0.22, |t| ease_out(t));
        let free = Rect::from_min_max(full.min, pos2(full.right() - pw.round(), full.bottom()));
        if mot {
            v.reading = None;
            self.stage_video(ui, &mut v, free, &path, mini, t, now, &stage, blocked);
        } else {
            self.stage_photo(ui, &mut v, full, free, &path, mini, t, now, &stage, fs, blocked);
        }
        if stage.secondary_clicked() {
            let pos = stage.interact_pointer_pos().unwrap_or_default();
            self.media_menu(&ctx, pos, vec![path.clone()], false);
        }

        if ua > 0.01 {
            let mut u = ui.new_child(UiBuilder::new().id_salt("visor").max_rect(full));
            u.set_opacity(ua);
            if pw > 2.0 {
                self.side_panel(&mut u, &mut v, Rect::from_min_size(pos2(free.right(), full.top()), vec2(340.0, full.height())), &th, mot, &path, now);
            }
            self.top_bar(&mut u, &mut v, free, &th, mot, &path, now, pip, pw > 2.0);
            if mot {
                self.video_bar(&mut u, &mut v, free, &th, &path, now, pip);
            } else {
                self.photo_bar(&mut u, &mut v, free, &th, now, fs);
            }
        }
        // aviso breve de lo que se acaba de cambiar
        if let Some((ico, s, t0)) = &v.flash {
            let q = (now - t0) as f32;
            if q < 0.9 {
                let mut p = ui.painter().clone();
                p.set_opacity(ease_out(q / 0.12) * (1.0 - ((q - 0.6) / 0.3).clamp(0.0, 1.0)));
                let g = p.layout_no_wrap(s.clone(), semi(15.0), Color32::WHITE);
                let w = g.size().x + if s.is_empty() { 48.0 } else { 62.0 };
                let r = Rect::from_center_size(pos2(full.center().x, full.top() + 86.0), vec2(w, 44.0));
                p.rect_filled(r, 22.0, Color32::from_black_alpha(165));
                p.text(pos2(r.left() + 24.0, r.center().y), Align2::CENTER_CENTER, ico, icon(17.0), Theme::dark().accent);
                p.galley(pos2(r.left() + 44.0, r.center().y - g.size().y / 2.0), g, Color32::WHITE);
                ctx.request_repaint_after_secs(0.016);
            }
        }
        if v.closing.is_none() && !blocked {
            self.viewer_keys(ui, &mut v, mot, &path, now, fs);
        }
        self.viewer = Some(v);
    }

    #[allow(clippy::too_many_arguments)]
    fn stage_photo(&mut self, ui: &mut Ui, v: &mut Viewer, full: Rect, free: Rect, path: &str, mini: Option<TextureHandle>, t: f32, now: f64, stage: &Response, fs: bool, blocked: bool) {
        let ctx = ui.ctx().clone();
        let ppp = ctx.pixels_per_point();
        v.need_load = false;
        let area = if fs { free } else { Rect::from_min_max(free.min + vec2(12.0, 54.0), free.max - vec2(12.0, 96.0)) };
        // nivel 1: justo el tamaño de la pantalla (nítido e inmediato). nivel 2: completo, al acercar
        let l1 = ((full.width().max(full.height()) * ppp).ceil() as u32).next_multiple_of(256);
        let l2 = self.max_tex.min(16384) as u32;
        let zoomed = v.z > 1.02;
        let mut want = vec![(path.to_string(), if zoomed { l2 } else { l1 })];
        let mut keep = vec![path.to_string()];
        for d in [1i64, -1, 2] {
            if let Some(p) = v.paths.get((v.idx as i64 + d) as usize) {
                keep.push(p.clone());
                if !motor(p) {
                    want.push((p.clone(), l1));
                }
            }
        }
        let pics = v.pics.as_mut().unwrap();
        pics.poll(&ctx, &keep);
        pics.want(want);
        let best = pics.best(path);
        let failed = best.map_or(false, |b| b.tex.is_none());
        let lib = self.lib.find(path).map(|i| &self.lib.items[i as usize]).filter(|i| i.w > 0).map(|i| (i.w, i.h));
        let dims = best.filter(|b| b.w > 0).map(|b| (b.w, b.h)).or(lib).or(mini.as_ref().map(|m| (m.resolution()[0] as u32 * 8, m.resolution()[1] as u32 * 8)));
        let tex = best.and_then(|b| b.tex.clone()).or_else(|| mini.clone());

        // fondo ambiental con los colores de la propia foto
        if let Some(m) = &mini {
            if v.amb.as_ref().map_or(true, |a| a.0 != path) {
                if let Some(img) = self.thumbs_image(v.keys[path]) {
                    v.amb = Some((path.into(), ctx.load_texture("ambiente", thumbs::ambient(&img), TextureOptions::LINEAR)));
                }
            }
            let _ = m;
        }
        if let Some((_, a)) = &v.amb {
            let k = if self.th.dark > 0.5 { 0.42 } else { 0.38 };
            ui.painter().image(a.id(), full, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE.gamma_multiply(k * t));
        }
        let Some((iw, ih)) = dims else {
            if failed {
                let c = full.center();
                ui.painter().text(c - vec2(0.0, 16.0), Align2::CENTER_CENTER, ic::WARN, icon(34.0), self.th.accent);
                ui.painter().text(c + vec2(0.0, 22.0), Align2::CENTER_CENTER, "No se pudo leer esta imagen", semi(15.0), self.th.text);
            } else {
                spinner(ui.painter(), full.center(), 16.0, self.th.accent, now);
                ctx.request_repaint();
            }
            return;
        };
        let (rw, rh) = if v.rot.rem_euclid(2) == 1 { (ih, iw) } else { (iw, ih) };
        let fit = (area.width() / rw as f32).min(area.height() / rh as f32).min(1.0 / ppp * if rw.max(rh) < 200 { 3.0 } else { 1.0 });
        let zmax = (12.0 / (fit * ppp)).max(4.0);
        let reading = v.reading.is_some();
        // al leer texto, arrastrar sobre una palabra selecciona; lejos de ellas sigue moviendo la foto ampliada
        let on_text = v.reading.as_ref().map_or(false, |r| r.drag);
        // entrada
        if !blocked && v.closing.is_none() {
            let (d, _) = wheel(ui);
            if d != 0.0 {
                let p = ui.input(|i| i.pointer.hover_pos()).unwrap_or(area.center()) - area.center();
                let z = (v.z * 1.22f32.powf(d)).clamp(1.0, zmax);
                v.pan = p - (p - v.pan) * (z / v.z);
                v.z = z;
            }
            if stage.double_clicked() && !v.out && now - v.out_at > 0.6 && !reading {
                Self::toggle_full(&ctx);
            } else if stage.dragged_by(PointerButton::Primary) && v.z > 1.0 && !on_text {
                v.pan += stage.drag_delta();
                v.pans = v.pan;
                ctx.set_cursor_icon(CursorIcon::Grabbing);
            }
            if v.z > 1.0 && !on_text && stage.hovered() && !stage.dragged() {
                ctx.set_cursor_icon(CursorIcon::Grab);
            }
        }
        let sz = vec2(rw as f32, rh as f32) * fit * v.z;
        let lim = ((sz - area.size()) / 2.0).max(Vec2::ZERO);
        v.pan = v.pan.clamp(-lim, lim);
        let k = 1.0 - (-ui.input(|i| i.stable_dt).min(0.05) * 20.0).exp();
        v.zs += (v.z - v.zs) * k;
        v.pans += (v.pan - v.pans) * k;
        if (v.z / v.zs - 1.0).abs() > 0.001 || (v.pan - v.pans).length() > 0.3 {
            ctx.request_repaint();
        } else {
            (v.zs, v.pans) = (v.z, v.pan);
        }
        let ang = ctx.animate_value_with_time(Id::unique("giro").with(path), v.rot as f32 * 90.0, 0.2).to_radians();
        let mut c = area.center() + v.pans;
        let mut half = vec2(iw as f32, ih as f32) * fit * v.zs / 2.0;
        let mut alpha = 1.0;
        // vuelo desde (o hacia) la miniatura
        if t < 1.0 {
            match v.from.filter(|_| v.idx == v.first && v.rot == 0) {
                Some(f) => {
                    c = f.center().lerp(c, t);
                    let ar = half.x / half.y;
                    let h0 = if f.width() / f.height() > ar { vec2(f.width(), f.width() / ar) } else { vec2(f.height() * ar, f.height()) } / 2.0;
                    half = h0 * (1.0 - t) + half * t;
                }
                None => {
                    alpha = t;
                    half *= 0.96 + 0.04 * t;
                }
            }
        }
        if v.z == 1.0 && t >= 1.0 {
            // alineado al píxel: a tamaño de pantalla se ve exacto
            let m = ((c - half) * ppp).round() / ppp;
            c = m + half;
        }
        // un clic fuera de la foto sale. No cuentan las barras ni un clic fallido junto a las flechas, ni el
        // segundo clic de quien pulsa dos veces
        if !blocked && v.closing.is_none() {
            let side = if v.rot.rem_euclid(2) == 1 { vec2(half.y, half.x) } else { half };
            let photo = Rect::from_center_size(c, side * 2.0).expand(4.0);
            let low = low_bar(free, fs, v.idx, v.paths.len(), reading);
            // arrastrar la foto se la lleva a otro programa; ampliada, la mueve dentro de la ventana
            let from = ui.input(|i| i.pointer.press_origin());
            if stage.drag_started_by(PointerButton::Primary) && v.z <= 1.0 && t >= 1.0 && !reading && from.map_or(false, |p| photo.contains(p) && !low.iter().any(|r| r.contains(p))) {
                self.carry = Some((vec![path.to_string()], v.keys[path], 1, PointerButton::Primary));
            }
            let far = |p: Pos2| {
                let arrow = (p.y - full.center().y).abs() < 50.0 && (p.x < free.left() + 84.0 || p.x > free.right() - 84.0);
                let taken = low.iter().any(|r| r.contains(p));
                !photo.contains(p) && !arrow && !taken && p.x < free.right() && p.y > free.top() + 54.0
            };
            if ui.input(|i| i.pointer.button_pressed(PointerButton::Primary)) {
                v.out = t >= 1.0 && now - v.out_at > 0.45 && stage.contains_pointer() && ui.input(|i| i.pointer.press_origin()).map_or(false, far);
            }
            if stage.clicked() && v.out && stage.interact_pointer_pos().map_or(false, far) {
                v.out_at = now;
                self.step_out(&ctx, v, now);
            }
        }
        if t > 0.99 && !fs && v.rot.rem_euclid(4) == 0 {
            shadow(ui.painter(), Rect::from_center_size(c, half * 2.0).intersect(full), 2, 34, Color32::from_black_alpha(90));
        }
        let mut seen = Shape::Noop;
        if let Some(x) = &tex {
            let rot = Rot2::from_angle(ang);
            let mut m = Mesh::with_texture(x.id());
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0f32)] {
                let u = if v.flip { -sx } else { sx };
                m.vertices.push(egui::epaint::Vertex { pos: c + rot * vec2(half.x * sx, half.y * sy), uv: pos2(u * 0.5 + 0.5, sy * 0.5 + 0.5), color: Color32::WHITE.gamma_multiply(alpha) });
            }
            m.add_triangle(0, 1, 2);
            m.add_triangle(0, 2, 3);
            seen = Shape::mesh(m);
            ui.painter().with_clip_rect(full).add(seen.clone());
        }
        if t >= 1.0 && v.closing.is_none() {
            let side = if v.rot.rem_euclid(2) == 1 { vec2(half.y, half.x) } else { half };
            self.stage_text(ui, v, Rect::from_center_size(c, side * 2.0), path, stage, blocked, seen);
        }
        v.fitpx = fit * ppp;
        if std::mem::take(&mut v.copy_image) {
            let (c2, p2) = (ctx.clone(), path.to_string());
            std::thread::spawn(move || {
                if let Some(p) = decode::decode(std::path::Path::new(&p2), 8192) {
                    c2.copy_image(p.img);
                    c2.request_repaint();
                }
            });
            self.toast(&ctx, "Imagen copiada", ic::COPY);
        }
        if let Some(s) = v.slide {
            if now >= s {
                if v.idx + 1 >= v.paths.len() {
                    v.slide = None;
                } else {
                    self.step(v, 1, now);
                }
            } else {
                ctx.request_repaint_after_secs((s - now) as f32);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn stage_video(&mut self, ui: &mut Ui, v: &mut Viewer, full: Rect, path: &str, mini: Option<TextureHandle>, t: f32, now: f64, stage: &Response, blocked: bool) {
        let ctx = ui.ctx().clone();
        let th = Theme::dark();
        v.copy_image = false;
        if v.need_load && v.closing.is_none() {
            if let Some(p) = &mut self.player {
                v.need_load = false;
                v.ended = false;
                let at = if self.set.remember && !is_gif(path) { self.set.resume.get(path).copied().unwrap_or(0.0) } else { 0.0 };
                p.mpv.set("loop-file", if is_gif(path) { "inf" } else { "no" });
                p.mpv.set("pause", "no");
                p.load(path, at as f64);
                if at > 1.0 {
                    v.say(ic::CLOCK, format!("Continúa en {}", duracion(at as f64)), now);
                }
                self.apply_file(v);
            }
        }
        let err = self.player_err.clone().or_else(|| self.player.as_ref().and_then(|p| p.error.clone().or_else(|| p.render_error())));
        let ready = self.player.as_ref().map_or(false, |p| p.loaded && !v.need_load && p.f("dwidth").is_some() && p.f("time-pos").is_some());
        let sound = self.player.as_ref().map_or(false, |p| p.loaded && p.s("vid") == "no");
        if !ready || t < 1.0 {
            if let Some(m) = &mini {
                let it = self.lib.find(path).map(|i| &self.lib.items[i as usize]).filter(|i| i.w > 0);
                let ar = it.map_or(m.resolution()[0] as f32 / m.resolution()[1] as f32, |i| i.w as f32 / i.h as f32);
                let s = if full.width() / full.height() > ar { vec2(full.height() * ar, full.height()) } else { vec2(full.width(), full.width() / ar) };
                let mut r = Rect::from_center_size(full.center(), s);
                let mut al = t;
                if let Some(f) = v.from.filter(|_| v.idx == v.first) {
                    r = Rect::from_min_max(f.min.lerp(r.min, t), f.max.lerp(r.max, t));
                    al = 1.0;
                }
                let uv = cover(m.resolution()[0] as f32 / m.resolution()[1] as f32, r.width() / r.height(), 1.0);
                ui.painter().add(RectShape::filled(r, 8.0 * (1.0 - t), Color32::WHITE.gamma_multiply(al)).with_texture(m.id(), uv));
            }
        }
        if let Some(e) = err {
            let c = full.center();
            ui.painter().text(c - vec2(0.0, 26.0), Align2::CENTER_CENTER, ic::WARN, icon(36.0), th.accent);
            ui.painter().text(c + vec2(0.0, 16.0), Align2::CENTER_CENTER, "No se pudo reproducir", semi(17.0), th.text);
            ui.painter().text(c + vec2(0.0, 40.0), Align2::CENTER_CENTER, e, reg(12.5), th.sub);
            return;
        }
        if ready {
            if let Some(a) = v.asked.take() {
                crate::model::anota(&format!("video listo en {} ms", a.elapsed().as_millis()));
                let near = [1, -1].iter().filter_map(|d| v.beside(*d, self.set.only_video).map(|i| v.paths[i].clone())).filter(|p| motor(p)).collect();
                warm(near);
            }
        }
        if let Some(p) = self.player.as_ref().filter(|_| v.closing.is_none() || ready) {
            p.paint(ui.painter(), full, ready && t >= 1.0);
        }
        if ready && t >= 1.0 {
        } else if sound {
            let c = full.center();
            ui.painter().circle_filled(c, 64.0, th.soft);
            ui.painter().text(c, Align2::CENTER_CENTER, ic::MUSIC, icon(50.0), th.accent);
        } else if v.closing.is_none() && now - v.born > 0.6 {
            // sólo si de verdad tarda: en un cambio rápido sería un parpadeo
            if v.asked.map_or(true, |a| a.elapsed().as_millis() > 400) {
                spinner(ui.painter(), full.center(), 17.0, th.accent, now);
            }
            ctx.request_repaint();
        }
        let Some(p) = &self.player else { return };
        if p.b("paused-for-cache") {
            spinner(ui.painter(), full.center(), 17.0, th.accent, now);
            ctx.request_repaint();
        }
        if v.closing.is_some() {
            return;
        }
        if !blocked {
            let (d, ctrl) = wheel(ui);
            let over = v.tab.is_some() && ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| p.x > full.right() - 340.0);
            if d != 0.0 && !over {
                if ctrl {
                    v.vz = (v.vz + d * 0.12).clamp(-1.5, 3.5);
                    if v.vz.abs() < 0.05 {
                        (v.vz, v.vpan) = (0.0, Vec2::ZERO);
                    }
                    self.apply_file(v);
                    v.say(ic::ZOOM_IN, format!("{:.0} %", 2f32.powf(v.vz) * 100.0), now);
                } else {
                    self.volume(v, d * 5.0, now);
                }
            }
            if stage.clicked() {
                self.toggle_play(v, now);
            }
            if stage.double_clicked() {
                Self::toggle_full(&ctx);
            }
            if stage.dragged_by(PointerButton::Primary) && v.vz > 0.0 {
                v.vpan += stage.drag_delta() / (full.size() * 2f32.powf(v.vz));
                v.vpan = v.vpan.clamp(vec2(-0.5, -0.5), vec2(0.5, 0.5));
                self.apply_file(v);
            } else if stage.drag_started_by(PointerButton::Primary) && self.pip.is_some() {
                // la ventanita flotante no tiene barra: se mueve desde el propio video
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            } else if stage.drag_started_by(PointerButton::Primary) {
                self.carry = Some((vec![path.to_string()], v.keys[path], 1, PointerButton::Primary));
            }
        }
        if let Some(p) = &mut self.player {
            if !p.av1_soft && self.set.hwdec && p.loaded && p.s("video-format") == "av1" && p.s("hwdec-current") == "no" && p.f("time-pos").map_or(false, |t| t > 0.3) {
                p.av1_soft = true;
                p.mpv.set("hwdec-codecs", "h264,vc1,hevc,vp8,vp9,prores,prores_raw,ffv1,dpx");
            }
        }
        // fin del archivo
        let p = self.player.as_ref().unwrap();
        if p.b("eof-reached") && p.loaded && !v.ended && !is_gif(path) && !v.need_load {
            v.ended = true;
            self.set.resume.remove(path);
            let next = v.beside(1, self.set.only_video).map_or(false, |n| film(&v.paths[n]));
            if self.set.autonext && next {
                self.step(v, 1, now);
            }
        }
    }

    fn toggle_play(&mut self, v: &mut Viewer, now: f64) {
        let Some(p) = &self.player else { return };
        if p.b("eof-reached") {
            p.mpv.cmd_async(&["seek", "0", "absolute"]);
            p.mpv.set("pause", "no");
            v.ended = false;
            return;
        }
        let ps = p.b("pause");
        p.mpv.set("pause", if ps { "no" } else { "yes" });
        v.say(if ps { ic::PLAY_FILL } else { ic::PAUSE_FILL }, "", now);
    }

    fn toggle_only(&mut self, v: &mut Viewer, now: f64) {
        self.set.only_video = !self.set.only_video;
        self.set.save();
        v.say(ic::VIDEO, if self.set.only_video { "Solo videos" } else { "Videos y fotos" }, now);
    }

    fn volume(&mut self, v: &mut Viewer, d: f32, now: f64) {
        self.set.volume = (self.set.volume + d).clamp(0.0, 200.0);
        if let Some(p) = &self.player {
            p.mpv.set("volume", &format!("{:.0}", self.set.volume));
            p.mpv.set("mute", "no");
        }
        v.say(ic::VOL, format!("{:.0} %", self.set.volume), now);
    }

    fn thumbs_image(&self, key: u64) -> Option<ColorImage> {
        self.thumbs.image(key)
    }

    #[allow(clippy::too_many_arguments)]
    fn top_bar(&mut self, ui: &mut Ui, v: &mut Viewer, r: Rect, th: &Theme, mot: bool, path: &str, now: f64, pip: bool, panel: bool) {
        let ctx = ui.ctx().clone();
        let bar = Rect::from_min_size(r.min, vec2(r.width(), 50.0));
        if mot {
            vgrad(ui.painter(), Rect::from_min_size(r.min, vec2(r.width(), 96.0)), Color32::from_black_alpha(170), Color32::TRANSPARENT);
        }
        self.drag_area(ui, Rect::from_min_max(bar.min + vec2(50.0, 0.0), bar.max), "vdrag");
        let y = bar.center().y;
        let b = |x: f32| Rect::from_center_size(pos2(x, y), vec2(36.0, 34.0));
        if ibtn(ui, th, b(bar.left() + 28.0), "vback", ic::BACK, "Volver (Esc)", Btn { size: 16.0, ..Default::default() }).clicked() {
            if pip {
                self.toggle_pip(&ctx, v);
            } else {
                self.close_viewer(&ctx, v, now);
            }
            return;
        }
        if pip {
            return;
        }
        let right = if panel || Self::fullscreen(&ctx) { bar.right() - 8.0 } else { self.window_buttons(ui, th, bar) };
        let mut x = right - 24.0;
        let fav = self.is_fav(path);
        let mut act = None;
        for (id, ico, tip, on, a) in [
            ("vdel", ic::TRASH, "Enviar a la papelera (Supr)", false, 1),
            ("vinf", ic::INFO, "Detalles (I)", v.tab == Some(4), 2),
            ("vfav", if fav { ic::HEART_FILL } else { ic::HEART }, "Favorito (L)", fav, 3),
        ] {
            if ibtn(ui, th, b(x), id, ico, tip, Btn { active: on, ..Default::default() }).clicked() {
                act = Some(a);
            }
            x -= 40.0;
        }
        match act {
            Some(1) => self.act(&ctx, Act::Trash, vec![path.into()]),
            Some(2) => v.tab = if v.tab == Some(4) { None } else { Some(4) },
            Some(3) => self.act(&ctx, Act::Fav, vec![path.into()]),
            _ => {}
        }
        let mut lx = bar.left() + 56.0;
        let w = (x - lx - 20.0).max(20.0);
        lx += label(ui.painter(), pos2(lx, y), split_path(path).1, semi(14.0), th.text, w * 0.62) + 12.0;
        let mut chips = vec![];
        if v.paths.len() > 1 {
            let (i, n) = (v.idx as u32, v.films().len());
            if self.set.only_video && film(path) && n < v.paths.len() {
                chips.push(format!("Video {} / {}", miles(v.films().partition_point(|x| *x < i) + 1), miles(n)));
            } else {
                chips.push(format!("{} / {}", miles(v.idx + 1), miles(v.paths.len())));
            }
        }
        if mot {
            if let Some(p) = self.player.as_ref().filter(|p| p.loaded) {
                let vp = p.json("video-params");
                if let (Some(w), Some(h)) = (vp["w"].as_i64(), vp["h"].as_i64()) {
                    chips.push(match w.max(h).max(w.min(h) * 16 / 9) {
                        7000.. => "8K".into(),
                        3400.. => "4K".into(),
                        2500.. => "1440p".into(),
                        1900.. => "1080p".into(),
                        1260.. => "720p".into(),
                        _ => format!("{}p", w.min(h)),
                    });
                }
                match vp["gamma"].as_str() {
                    Some("pq") => chips.push("HDR10".into()),
                    Some("hlg") => chips.push("HLG".into()),
                    _ => {}
                }
                let fps = p.f("container-fps").unwrap_or(0.0);
                if fps > 45.0 {
                    chips.push(format!("{fps:.0} fps"));
                }
                if !["", "no"].contains(&p.s("hwdec-current")) {
                    chips.push(p.s("hwdec-current").to_uppercase());
                }
            }
        }
        for c in chips {
            let g = ui.painter().layout_no_wrap(c, semi(11.0), th.sub);
            let w = g.size().x + 16.0;
            if lx + w > x {
                break;
            }
            let q = Rect::from_min_size(pos2(lx, y - 10.0), vec2(w, 20.0));
            ui.painter().rect_filled(q, 10.0, th.hover);
            ui.painter().galley(pos2(lx + 8.0, y - g.size().y / 2.0), g, th.sub);
            lx += w + 6.0;
        }
    }

    fn photo_bar(&mut self, ui: &mut Ui, v: &mut Viewer, r: Rect, th: &Theme, now: f64, fs: bool) {
        let ctx = ui.ctx().clone();
        // flechas laterales
        for (id, x, ico, d) in [("vprev", r.left() + 34.0, ic::LEFT, -1i64), ("vnext", r.right() - 34.0, ic::RIGHT, 1)] {
            let ok = (v.idx as i64 + d) >= 0 && (v.idx as i64 + d) < v.paths.len() as i64;
            let q = Rect::from_center_size(pos2(x, r.center().y - 20.0), vec2(44.0, 44.0));
            if ok {
                ui.painter().circle_filled(q.center(), 22.0, th.pop.gamma_multiply(0.72));
                if ibtn(ui, th, q, id, ico, "", Btn { size: 17.0, ..Default::default() }).clicked() {
                    self.step(v, d, now);
                }
            }
        }
        // tira de miniaturas
        let y = r.bottom() - 34.0;
        let s = MINI;
        let step = s + 5.0;
        let cx = ctx.animate_value_with_time(Id::unique("tira"), v.idx as f32, 0.18);
        let strip = Rect::from_center_size(pos2(r.center().x, y), vec2((r.width() - 60.0).min(step * 13.0), s + 14.0));
        if v.paths.len() > 1 {
            let clip = ui.painter().with_clip_rect(strip);
            let half = (strip.width() / step / 2.0) as i64 + 1;
            for k in (cx as i64 - half).max(0)..=(cx as i64 + half).min(v.paths.len() as i64 - 1) {
                let i = k as usize;
                let on = i == v.idx;
                let q = Rect::from_center_size(pos2(strip.center().x + (k as f32 - cx) * step, y), Vec2::splat(if on { s + 6.0 } else { s - 2.0 }));
                let edge = 1.0 - ((q.center().x - strip.center().x).abs() / (strip.width() / 2.0)).powi(4).min(1.0);
                let resp = ui.interact(q.intersect(strip), Id::unique(("tira", k)), Sense::click());
                let al = edge * if on || resp.hovered() { 1.0 } else { 0.62 };
                let tex = v.keys.get(&v.paths[i]).and_then(|k| self.thumbs.get(*k)).and_then(|s| s.tex.as_ref());
                match tex {
                    Some(x) => {
                        let [a, b] = x.resolution();
                        clip.add(RectShape::filled(q, 8.0, Color32::WHITE.gamma_multiply(al)).with_texture(x.id(), cover(a as f32 / b as f32, 1.0, 1.0)));
                    }
                    None => {
                        clip.rect_filled(q, 8.0, th.soft.gamma_multiply(al));
                    }
                }
                if motor(&v.paths[i]) {
                    clip.text(q.center(), Align2::CENTER_CENTER, ic::PLAY_FILL, icon(13.0), Color32::WHITE.gamma_multiply(al));
                }
                if on {
                    clip.rect_stroke(q, 8.0, Stroke::new(2.2, th.accent), StrokeKind::Outside);
                }
                if resp.clicked() {
                    self.step(v, k - v.idx as i64, now);
                }
            }
        }
        // barra de herramientas
        let pct = format!("{:.0} %", v.fitpx * v.z * 100.0);
        let q = tools_rect(r, fs);
        if v.reading.is_some() {
            return self.text_bar(ui, v, r, th, fs);
        }
        let hov = ui.ctx().animate_bool_with_time(Id::unique("herr"), ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| p.y > r.bottom() - 190.0) || fs, 0.18);
        if hov > 0.02 {
            let mut u = ui.new_child(UiBuilder::new().id_salt("herr").max_rect(q));
            u.multiply_opacity(hov);
            shadow(u.painter(), q, 21, 22, th.shadow);
            u.painter().rect(q, 21.0, th.pop, Stroke::new(1.0, th.line), StrokeKind::Outside);
            let mut x = q.left() + 24.0;
            let mut nb = |w: f32| {
                let k = Rect::from_center_size(pos2(x + w / 2.0 - 19.0, q.center().y), vec2(w - 4.0, 32.0));
                x += w;
                k
            };
            let o = Btn::default();
            let zoom = |v: &mut Viewer, f: f32| {
                let z = (v.z * f).clamp(1.0, (12.0 / v.fitpx).max(4.0));
                v.pan *= z / v.z;
                v.z = z;
            };
            if ibtn(&mut u, th, nb(38.0), "ed", ic::EDIT, "Editar (E)", o).clicked() {
                self.start_edit(&ctx, v);
            }
            if ibtn(&mut u, th, nb(38.0), "di", ic::DRAW, "Dibujar (D)", o).clicked() {
                self.start_draw(&ctx, v);
            }
            if ibtn(&mut u, th, nb(38.0), "tx", ic::TEXT, "Examinar texto (T)", o).clicked() {
                v.toggle_text(&ctx);
            }
            if ibtn(&mut u, th, nb(38.0), "zm", ic::ZOOM_OUT, "Alejar (−)", o).clicked() {
                zoom(v, 1.0 / 1.4);
            }
            let k = nb(56.0);
            let rs = u.interact(k, Id::unique("pct"), Sense::click()).on_hover_text("Alternar ajustar y tamaño real (1)");
            u.painter().text(k.center(), Align2::CENTER_CENTER, pct, semi(12.5), if rs.hovered() { th.accent } else { th.text });
            if rs.clicked() {
                real(v);
            }
            if ibtn(&mut u, th, nb(38.0), "zp", ic::ZOOM_IN, "Acercar (+)", o).clicked() {
                zoom(v, 1.4);
            }
            if ibtn(&mut u, th, nb(38.0), "zf", ic::FIT, "Ajustar a la ventana (0)", o).clicked() {
                (v.z, v.pan) = (1.0, Vec2::ZERO);
            }
            if ibtn(&mut u, th, nb(38.0), "gi", ic::ROTATE, "Girar la vista (R)", o).clicked() {
                v.rot += 1;
            }
            if ibtn(&mut u, th, nb(38.0), "vo", ic::FLIP, "Voltear la vista (H)", Btn { active: v.flip, ..o }).clicked() {
                v.flip = !v.flip;
            }
            let k = nb(38.0);
            let sl = ibtn(&mut u, th, k, "sl", if v.slide.is_some() { ic::PAUSE } else { ic::SHOW }, "Presentación (Espacio) · clic derecho: tiempo", Btn { active: v.slide.is_some(), ..o });
            if sl.clicked() {
                self.toggle_slide(v, now);
            }
            if sl.secondary_clicked() {
                let c = self.set.slide_secs;
                let it = [2.0, 3.0, 4.0, 6.0, 10.0].iter().map(|s| MenuItem { on: c == *s, ..mi(ic::CLOCK, format!("{s:.0} segundos por foto"), "", Act::Slide(*s)) }).collect();
                self.open_menu(&ctx, k.center_top() - vec2(100.0, 6.0), it, vec![]);
                self.menu.as_mut().unwrap().up = true;
            }
            if ibtn(&mut u, th, nb(38.0), "cp", ic::COPY, "Copiar imagen", o).clicked() {
                v.copy_image = true;
            }
            if ibtn(&mut u, th, nb(38.0), "fs", if fs { ic::UNFULL } else { ic::FULL }, "Pantalla completa (F)", o).clicked() {
                Self::toggle_full(&ctx);
            }
        }
    }

    /// Marca las palabras leídas sobre la foto y deja seleccionarlas con el ratón.
    fn stage_text(&mut self, ui: &Ui, v: &mut Viewer, photo: Rect, path: &str, stage: &Response, blocked: bool, seen: Shape) {
        let ctx = ui.ctx().clone();
        let (rot, flip) = (v.rot.rem_euclid(4), v.flip);
        let Some(r) = &mut v.reading else { return };
        if r.key.0 != path {
            v.reading = None;
            return;
        }
        if (r.key.1, r.key.2) != (rot, flip) {
            *r = Reading::start(&ctx, path, rot, flip); // girada se lee de nuevo: las letras cambian de sitio
        }
        if r.got.is_none() {
            r.got = r.rx.try_recv().ok();
        }
        let Some(Ok(t)) = &r.got else { return };
        let to = |q: &Rect| Rect::from_min_max(photo.min + q.min.to_vec2() * photo.size(), photo.min + q.max.to_vec2() * photo.size()).expand(2.0);
        let near = |p: Pos2| t.near(((p - photo.min) / photo.size()).to_pos2(), photo.width() / photo.height());
        let on = |p: Pos2| near(p).filter(|i| to(&t.words[*i].r).expand(6.0).contains(p));
        if !blocked {
            let (down, up, from, at) = ui.input(|i| (i.pointer.button_pressed(PointerButton::Primary), !i.pointer.primary_down(), i.pointer.press_origin(), i.pointer.latest_pos()));
            if down && stage.contains_pointer() {
                let w = from.and_then(on);
                r.drag = w.is_some();
                r.sel = w.map(|w| (w, w));
            }
            if r.drag {
                if let (Some((a, _)), Some(w)) = (r.sel, at.and_then(near)) {
                    r.sel = Some((a, w));
                }
                r.drag = !up;
            }
            if r.drag || (stage.hovered() && at.and_then(on).is_some()) {
                ctx.set_cursor_icon(CursorIcon::Text);
            }
        }
        let p = ui.painter().with_clip_rect(ui.clip_rect());
        p.rect_filled(photo, 0.0, Color32::from_black_alpha(80));
        let ac = self.th.accent;
        let (a, b) = r.sel.map_or((1, 0), |(a, b)| (a.min(b), a.max(b)));
        // cada renglón como una sola franja, no palabra por palabra
        let mut rows: Vec<(usize, bool, Rect)> = vec![];
        for (i, w) in t.words.iter().enumerate() {
            let (q, s) = (to(&w.r), (a..=b).contains(&i));
            match rows.last_mut() {
                Some(l) if l.0 == w.line && l.1 == s => l.2 = l.2.union(q),
                _ => rows.push((w.line, s, q)),
            }
        }
        for (_, s, q) in rows {
            // el renglón se ve tal cual; sólo se oscurece lo que no es texto
            p.with_clip_rect(q.intersect(photo).intersect(ui.clip_rect())).add(seen.clone());
            if s {
                p.rect(q, 2.0, ac.gamma_multiply(0.38), Stroke::new(1.0, ac), StrokeKind::Middle);
            }
        }
    }

    fn copy_read(&mut self, ctx: &Context, v: &Viewer) {
        let Some(r) = &v.reading else { return };
        let Some(Ok(t)) = &r.got else { return };
        let part = r.picked();
        let msg = if part.is_some() { "Selección copiada" } else { "Texto copiado" };
        let s = part.unwrap_or_else(|| t.all());
        if !s.is_empty() {
            ctx.copy_text(s.replace('\n', "\r\n"));
            self.toast(ctx, msg, ic::COPY);
        }
    }

    /// Barra que ocupa el lugar de las herramientas mientras se examina el texto.
    fn text_bar(&mut self, ui: &mut Ui, v: &mut Viewer, r: Rect, th: &Theme, fs: bool) {
        let ctx = ui.ctx().clone();
        let Some(rd) = &v.reading else { return };
        let (msg, some) = match &rd.got {
            None => ("Leyendo el texto…".to_string(), false),
            Some(Err(e)) => (format!("No se pudo leer: {e}"), false),
            Some(Ok(t)) if t.words.is_empty() => ("No se encontró texto en esta foto".to_string(), false),
            Some(Ok(t)) => (rd.picked().map_or_else(|| format!("{} palabras · arrastra para elegir", miles(t.words.len())), |s| s.replace('\n', " ")), true),
        };
        let q = text_rect(r, fs);
        shadow(ui.painter(), q, 21, 22, th.shadow);
        ui.painter().rect(q, 21.0, th.pop, Stroke::new(1.0, th.line), StrokeKind::Outside);
        ui.interact(q, Id::unique("tx-fondo"), Sense::click_and_drag());
        let y = q.center().y;
        let mut x = q.left() + 22.0;
        if rd.got.is_none() {
            spinner(ui.painter(), pos2(x + 2.0, y), 8.0, th.accent, ui.input(|i| i.time));
            ctx.request_repaint();
        } else {
            ui.painter().text(pos2(x + 2.0, y), Align2::CENTER_CENTER, ic::TEXT, icon(15.0), th.accent);
        }
        x += 20.0;
        let picked = rd.sel.is_some();
        let mut right = q.right() - 24.0;
        let b = |x: f32| Rect::from_center_size(pos2(x, y), vec2(34.0, 32.0));
        let close = ibtn(ui, th, b(right), "tx-x", ic::CLOSE, "Dejar de examinar (T o Esc)", Btn { size: 10.0, ..Default::default() }).clicked();
        right -= 38.0;
        let lang = match &rd.got {
            Some(Ok(t)) => format!("Leído en {}. Clic para añadir otros idiomas en Windows", t.lang),
            _ => "Idiomas de lectura de Windows".into(),
        };
        if ibtn(ui, th, b(right), "tx-i", ic::GLOBE, &lang, Btn { size: 15.0, ..Default::default() }).clicked() {
            winutil::settings_page("regionlanguage");
        }
        right -= 22.0;
        let mut copy = false;
        if some {
            let s = if picked { "Copiar selección" } else { "Copiar todo" };
            let w = ui.painter().layout_no_wrap(s.into(), semi(12.5), th.text).size().x + 46.0;
            right -= w;
            copy = tbtn(ui, th, pos2(right, y - 15.0), 30.0, "tx-c", ic::COPY, s, Btn { fill: true, ..Default::default() }).0.clicked();
        }
        label(ui.painter(), pos2(x, y), &msg, reg(13.0), th.text, (right - x - 12.0).max(20.0));
        if copy {
            self.copy_read(&ctx, v);
        }
        if close {
            v.reading = None;
        }
    }

    fn toggle_slide(&mut self, v: &mut Viewer, now: f64) {
        v.slide = if v.slide.is_some() { None } else { Some(now + self.set.slide_secs as f64) };
        v.say(if v.slide.is_some() { ic::SHOW } else { ic::PAUSE_FILL }, if v.slide.is_some() { "Presentación" } else { "Detenida" }, now);
    }

    #[allow(clippy::too_many_arguments)]
    fn video_bar(&mut self, ui: &mut Ui, v: &mut Viewer, r: Rect, th: &Theme, path: &str, now: f64, pip: bool) {
        let ctx = ui.ctx().clone();
        let small = pip || r.width() < 620.0;
        let hgt = if small { 88.0 } else { 150.0 };
        vgrad(ui.painter(), Rect::from_min_max(pos2(r.left(), r.bottom() - hgt), r.max), Color32::TRANSPARENT, Color32::from_black_alpha(205));
        let m = if small { 12.0 } else { 22.0 };
        let ctl = Rect::from_min_max(pos2(r.left() + m, r.bottom() - if small { 46.0 } else { 62.0 }), pos2(r.right() - m, r.bottom() - 6.0));
        // el fondo de la barra no debe pausar al hacer clic
        ui.interact(Rect::from_min_max(pos2(r.left(), ctl.top() - 26.0), r.max), Id::unique("barra-fondo"), Sense::click());
        let (dur, pos, pause, eof, buf, chap, abl) = match &self.player {
            Some(p) => (
                p.f("duration").unwrap_or(0.0),
                p.f("time-pos").unwrap_or(0.0),
                p.b("pause"),
                p.b("eof-reached"),
                p.f("demuxer-cache-time").unwrap_or(0.0),
                p.json("chapter-list"),
                (p.f("ab-loop-a"), p.f("ab-loop-b")),
            ),
            None => return,
        };
        // ---- línea de tiempo
        let ty = ctl.top() - 12.0;
        let tr = Rect::from_min_max(pos2(ctl.left(), ty - 10.0), pos2(ctl.right(), ty + 10.0));
        let resp = ui.interact(tr, Id::unique("tiempo"), Sense::click_and_drag());
        let h = ctx.animate_bool_with_time(resp.id.with("h"), resp.hovered() || v.seek.is_some(), 0.14);
        let hh = 2.0 + h * 1.6;
        let px = |t: f64| tr.left() + (t / dur.max(0.001)).clamp(0.0, 1.0) as f32 * tr.width();
        let shown = v.seek.unwrap_or(pos);
        {
            let p = ui.painter();
            let line = |a: f32, b: f32| Rect::from_min_max(pos2(a, ty - hh), pos2(b, ty + hh));
            p.rect_filled(line(tr.left(), tr.right()), hh, Color32::from_white_alpha(52));
            if buf > pos && dur > 0.0 {
                p.rect_filled(line(px(pos), px(buf)), hh, Color32::from_white_alpha(66));
            }
            accent_bar(p, line(tr.left(), px(shown).max(tr.left() + hh * 2.0)), th);
            if let Some(c) = chap.as_array() {
                for c in c.iter().skip(1) {
                    let x = px(c["time"].as_f64().unwrap_or(0.0));
                    p.rect_filled(Rect::from_center_size(pos2(x, ty), vec2(2.5, hh * 2.0)), 0.0, Color32::from_black_alpha(190));
                }
            }
            if let Some(a) = abl.0 {
                let e = abl.1.unwrap_or(pos);
                p.rect_filled(Rect::from_min_max(pos2(px(a), ty - hh - 3.0), pos2(px(e).max(px(a) + 2.0), ty - hh - 0.5)), 1.0, th.accent2);
            }
            p.circle_filled(pos2(px(shown), ty), 6.0 + 2.5 * h, Color32::WHITE);
            p.circle_filled(pos2(px(shown), ty), 2.8 + 1.4 * h, th.accent);
        }
        if let (Some(q), true) = (resp.hover_pos().or(resp.interact_pointer_pos()), dur > 0.0) {
            let k = ((q.x - tr.left()) / tr.width()).clamp(0.0, 1.0) as f64;
            let at = k * dur;
            // ventanita con el cuadro de ese instante
            let has = self.player.as_ref().map_or(false, |p| p.f("dwidth").is_some());
            let step = (dur / 240.0).max(0.5);
            let tex = if has && !pip { self.preview.frame(&ctx, path, (at / step).round() * step, false) } else { None };
            let cname = chap.as_array().and_then(|c| c.iter().rev().find(|c| c["time"].as_f64().unwrap_or(0.0) <= at)).and_then(|c| c["title"].as_str()).unwrap_or("").to_string();
            let mut top = ty - 20.0;
            if let Some(x) = tex {
                let [a, b] = x.resolution();
                let k = (210.0 / a as f32).min(150.0 / b as f32);
                let s = vec2(a as f32, b as f32) * k;
                let cx = q.x.clamp(r.left() + s.x / 2.0 + 10.0, r.right() - s.x / 2.0 - 10.0);
                let w = Rect::from_min_size(pos2(cx - s.x / 2.0, ty - 46.0 - s.y), s);
                shadow(ui.painter(), w, 10, 22, Color32::from_black_alpha(160));
                ui.painter().add(RectShape::filled(w, 10.0, Color32::WHITE).with_texture(x.id(), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))));
                ui.painter().rect_stroke(w, 10.0, Stroke::new(1.5, th.accent), StrokeKind::Outside);
                top = ty - 32.0;
            }
            let s = if cname.is_empty() { duracion(at) } else { format!("{}  ·  {cname}", duracion(at)) };
            let g = elide(ui.painter(), &s, semi(12.0), Color32::WHITE, 260.0);
            let w = g.size().x + 18.0;
            let c = pos2(q.x.clamp(r.left() + w / 2.0 + 8.0, r.right() - w / 2.0 - 8.0), top - if top > ty - 25.0 { 8.0 } else { 0.0 });
            let b = Rect::from_center_size(c, vec2(w, 22.0));
            ui.painter().rect_filled(b, 11.0, Color32::from_black_alpha(190));
            ui.painter().galley(b.min + vec2(9.0, 11.0 - g.size().y / 2.0), g, Color32::WHITE);
            let p = self.player.as_ref().unwrap();
            if resp.is_pointer_button_down_on() {
                v.seek = Some(at);
                if now - v.seek_sent > 0.07 {
                    v.seek_sent = now;
                    p.mpv.cmd_async(&["seek", &format!("{at:.3}"), "absolute+keyframes"]);
                }
            }
        }
        if v.seek.is_some() && !resp.is_pointer_button_down_on() {
            if let (Some(p), Some(at)) = (&self.player, v.seek.take()) {
                p.mpv.cmd_async(&["seek", &format!("{at:.3}"), "absolute+exact"]);
                v.ended = false;
            }
        }
        // ---- controles
        let y = ctl.center().y + if small { 0.0 } else { 2.0 };
        let mut x = ctl.left();
        let b = |x: f32, w: f32| Rect::from_center_size(pos2(x + w / 2.0, y), vec2(w - 4.0, w - 4.0));
        let o = Btn { size: 16.0, ..Default::default() };
        let pl = if small { 36.0 } else { 46.0 };
        if ibtn(ui, th, b(x, pl), "play", if eof { ic::REFRESH } else if pause { ic::PLAY_FILL } else { ic::PAUSE_FILL }, if pause { "Reproducir (Espacio)" } else { "Pausar (Espacio)" }, Btn { fill: true, size: if small { 13.0 } else { 17.0 }, ..o }).clicked() {
            self.toggle_play(v, now);
        }
        x += pl + 8.0;
        let mut jump = 0i64;
        for (id, ico, tip, d) in [("pr", ic::PREV, "Anterior (Re Pág)", -1i64), ("nx", ic::NEXT, "Siguiente (Av Pág)", 1)] {
            let ok = v.beside(d, self.set.only_video).is_some();
            if ibtn(ui, th, b(x, 38.0), id, ico, tip, Btn { off: !ok, ..o }).clicked() {
                jump = d;
            }
            x += 38.0;
        }
        // sólo hace falta si hay fotos mezcladas
        if r.width() > 700.0 && film(path) && v.films().len() < v.paths.len() {
            let on = self.set.only_video;
            if ibtn(ui, th, b(x, 38.0), "sv", ic::VIDEO, if on { "Solo videos: anterior y siguiente se saltan las fotos (O)" } else { "Videos y fotos, en su orden. Pulsa para ver solo videos (O)" }, Btn { active: on, ..o }).clicked() {
                self.toggle_only(v, now);
            }
            x += 42.0;
        }
        if !small {
            for (id, ico, tip, d) in [("b10", ic::BACK10, "Retroceder 10 s (J)", "-10"), ("f30", ic::FWD30, "Avanzar 30 s", "30")] {
                if ibtn(ui, th, b(x, 38.0), id, ico, tip, o).clicked() {
                    if let Some(p) = &self.player {
                        p.mpv.cmd_async(&["seek", d, "relative+exact"]);
                    }
                }
                x += 38.0;
            }
        }
        // volumen
        let mute = self.player.as_ref().map_or(false, |p| p.b("mute"));
        if ibtn(ui, th, b(x, 38.0), "mut", if mute || self.set.volume < 1.0 { ic::MUTE } else { ic::VOL }, "Silenciar (M)", o).clicked() {
            if let Some(p) = &self.player {
                p.mpv.set("mute", if mute { "no" } else { "yes" });
            }
        }
        x += 44.0;
        if !small {
            let q = Rect::from_min_max(pos2(x, y - 12.0), pos2(x + 96.0, y + 12.0));
            let mut vol = self.set.volume;
            let rs = slider(ui, th, q, Id::unique("vol"), &mut vol, 0.0, 200.0, 100.0);
            if rs.changed() {
                self.set.volume = vol;
                if let Some(p) = &self.player {
                    p.mpv.set("volume", &format!("{vol:.0}"));
                    p.mpv.set("mute", "no");
                }
            }
            rs.on_hover_text(format!("Volumen {vol:.0} % (doble clic: 100 %)"));
            x += 112.0;
            let cur = (shown + 0.02).floor();
            let s = format!("{} / {}", duracion(cur), if v.remain { duracion(cur - dur.round()) } else { duracion(dur) });
            let w = ui.painter().layout_no_wrap(s.clone(), reg(13.0), th.text).size().x;
            let q = Rect::from_min_size(pos2(x, y - 12.0), vec2(w, 24.0));
            if ui.interact(q, Id::unique("resto"), Sense::click()).clicked() {
                v.remain = !v.remain;
            }
            ui.painter().text(q.left_center(), Align2::LEFT_CENTER, s, reg(13.0), th.text);
            x += w + 10.0;
        } else if !pip {
            let s = format!("{} / {}", duracion((shown + 0.02).floor()), duracion(dur));
            x += ui.painter().text(pos2(x, y), Align2::LEFT_CENTER, s, reg(12.0), th.text).width();
        }
        // derecha
        let mut rx = ctl.right();
        let fs = Self::fullscreen(&ctx);
        let mut rb = |ui: &mut Ui, id: &str, ico: &str, tip: &str, on: bool| -> Option<Response> {
            if rx - 38.0 < x {
                return None;
            }
            rx -= 38.0;
            Some(ibtn(ui, th, b(rx, 38.0), id, ico, tip, Btn { active: on, ..o }))
        };
        let hit = |r: &Option<Response>| r.as_ref().map_or(false, |r| r.clicked());
        if !pip && hit(&rb(ui, "vfs", if fs { ic::UNFULL } else { ic::FULL }, "Pantalla completa (F)", false)) {
            Self::toggle_full(&ctx);
        }
        if hit(&rb(ui, "vpip", ic::PIP, if pip { "Volver a la ventana" } else { "Ventana flotante (P)" }, pip)) {
            self.toggle_pip(&ctx, v);
        }
        if !pip {
            if hit(&rb(ui, "vcap", ic::CAMERA, "Capturar cuadro (S)", false)) {
                self.shot(&ctx, true);
            }
            for (id, ico, tip, k) in [("t3", ic::REPEAT, "Reproducción, capítulos y repetición", 3u8), ("t0", ic::PALETTE, "Imagen", 0), ("t1", ic::EQ, "Audio y ecualizador", 1), ("t2", ic::CC, "Subtítulos", 2)] {
                if hit(&rb(ui, id, ico, tip, v.tab == Some(k))) {
                    v.tab = if v.tab == Some(k) { None } else { Some(k) };
                }
            }
            let sp = self.player.as_ref().and_then(|p| p.f("speed")).unwrap_or(1.0) as f32;
            let rs = rb(ui, "vsp", ic::SPEED, "Velocidad ([ y ])", (sp - 1.0).abs() > 0.01);
            if hit(&rs) {
                let it = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0]
                    .iter()
                    .map(|s| MenuItem { on: (sp - s).abs() < 0.01, ..mi(ic::SPEED, if *s == 1.0 { "Normal".into() } else { format!("{s}×").replace('.', ",") }, "", Act::Speed(*s)) })
                    .collect();
                let q = rs.unwrap().rect;
                self.open_menu(&ctx, pos2(q.center().x - 100.0, q.top() - 8.0), it, vec![]);
                self.menu.as_mut().unwrap().up = true;
            }
        }
        if jump != 0 {
            self.step(v, jump, now);
        }
    }

    // ------------------------------------------------------------ panel lateral

    #[allow(clippy::too_many_arguments)]
    fn side_panel(&mut self, ui: &mut Ui, v: &mut Viewer, r: Rect, th: &Theme, mot: bool, path: &str, now: f64) {
        ui.interact(r, Id::unique("panel-fondo"), Sense::click_and_drag());
        let bg = if mot { Color32::from_rgba_unmultiplied(24, 20, 36, 238) } else { th.pop };
        ui.painter().rect_filled(r, 0.0, bg);
        ui.painter().vline(r.left(), r.y_range(), Stroke::new(1.0, th.line));
        let tab = v.tab.unwrap_or(9);
        let names = ["Imagen", "Audio", "Subtítulos", "Reproducción", "Detalles"];
        label(ui.painter(), pos2(r.left() + 20.0, r.top() + 27.0), names.get(tab as usize).unwrap_or(&""), semi(17.0), th.text, 220.0);
        if ibtn(ui, th, Rect::from_center_size(pos2(r.right() - 26.0, r.top() + 26.0), vec2(32.0, 32.0)), "px", ic::CLOSE, "Cerrar panel", Btn { size: 10.0, ..Default::default() }).clicked() {
            v.tab = None;
        }
        let mut top = r.top() + 54.0;
        if mot {
            let q = Rect::from_min_size(pos2(r.left() + 16.0, top), vec2(r.width() - 32.0, 34.0));
            if let Some(i) = segments(ui, th, q, Id::unique("pest"), &[ic::PALETTE, ic::EQ, ic::CC, ic::REPEAT, ic::INFO], tab.min(4) as usize, icon(15.0), &names) {
                v.tab = Some(i as u8);
            }
            top += 46.0;
        }
        let body = Rect::from_min_max(pos2(r.left() + 20.0, top), r.max - vec2(8.0, 8.0));
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body);
            ScrollArea::vertical().id_salt(("panel", tab)).auto_shrink(false).show(ui, |ui| {
                ui.set_width(body.width() - 14.0);
                match tab {
                    0 => self.tab_image(ui, v, th),
                    1 => self.tab_audio(ui, v, th),
                    2 => self.tab_subs(ui, v, th),
                    3 => self.tab_play(ui, v, th, now),
                    4 => {
                        if mot {
                            self.tab_stats(ui, th);
                        }
                        let d = self.details(ui.ctx(), path);
                        App::detail_rows(ui, th, &d);
                    }
                    _ => {}
                }
                ui.add_space(12.0);
            });
        });
    }

    fn tab_image(&mut self, ui: &mut Ui, v: &mut Viewer, th: &Theme) {
        title(ui, th, "Calidad de escalado");
        if let Some(i) = segs(ui, th, "q", &["Eficiente", "Media", "Alta", "Máxima"], self.set.quality as usize) {
            self.set.quality = i as u8;
            self.apply_all_video();
        }
        title(ui, th, "Estilo rápido");
        for (n, a) in chips(ui, th, "est", &["Natural", "Vivo", "Cine", "Suave", "B y N"], |i| v.adj == LOOKS[i]).into_iter().map(|i| (i, LOOKS[i])) {
            let _ = n;
            v.adj = a;
            self.apply_file(v);
        }
        title(ui, th, "Ajustes de color");
        let mut ch = false;
        for (i, n) in ["Brillo", "Contraste", "Saturación", "Gamma", "Tono"].iter().enumerate() {
            ch |= srow(ui, th, n, &mut v.adj[i], -100.0, 100.0, 0.0, |x| format!("{x:+.0}"));
        }
        if ch {
            self.apply_file(v);
        }
        if srow(ui, th, "Nitidez", &mut self.set.sharp, 0.0, 100.0, 0.0, |x| format!("{x:.0}")) {
            self.set.sharp = (self.set.sharp / 5.0).round() * 5.0;
            self.apply_shaders();
        }
        title(ui, th, "Mejoras");
        if trow(ui, th, "Suavizar bandas en degradados", &mut self.set.deband) | trow(ui, th, "Decodificar con la gráfica", &mut self.set.hwdec) {
            self.apply_all_video();
        }
        if trow(ui, th, "Desentrelazar (TV, cintas)", &mut v.deint) {
            self.apply_file(v);
        }
        title(ui, th, "Encuadre");
        if let Some(i) = segs(ui, th, "asp", &["Auto", "16:9", "4:3", "21:9", "1:1"], v.aspect) {
            v.aspect = i;
            self.apply_file(v);
        }
        ui.add_space(4.0);
        if trow(ui, th, "Llenar la pantalla (recorta bordes)", &mut v.fill) {
            self.apply_file(v);
        }
        let mut z = 2f32.powf(v.vz) * 100.0;
        if srow(ui, th, "Zoom", &mut z, 35.0, 400.0, 100.0, |x| format!("{x:.0} %")) {
            v.vz = (z / 100.0).log2();
            if v.vz <= 0.0 {
                v.vpan = Vec2::ZERO;
            }
            self.apply_file(v);
        }
        if brow(ui, th, "rot", ic::ROTATE, "Girar 90° (R)") {
            v.vrot += 1;
            self.apply_file(v);
        }
        title(ui, th, "Conversión de HDR a tu pantalla");
        const T: [&str; 5] = ["auto", "bt.2390", "spline", "mobius", "hable"];
        if let Some(i) = segs(ui, th, "tone", &["Auto", "BT.2390", "Spline", "Mobius", "Hable"], T.iter().position(|t| *t == self.set.tone).unwrap_or(0)) {
            self.set.tone = T[i].into();
            self.apply_all_video();
        }
        title(ui, th, "Sombreador propio (.glsl)");
        let n = v.shader.as_ref().map(|s| format!("Quitar {}", split_path(s).1));
        if brow(ui, th, "glsl", if n.is_some() { ic::CLOSE } else { ic::ADD }, n.as_deref().unwrap_or("Cargar uno, como Anime4K o FSRCNNX")) {
            v.shader = if n.is_some() { None } else { rfd::FileDialog::new().add_filter("Sombreador de mpv", &["glsl", "hook"]).pick_file().and_then(|p| p.to_str().map(String::from)) };
            v.reapply = true;
        }
        if brow(ui, th, "resi", ic::REFRESH, "Restablecer imagen") {
            v.adj = [0.0; 5];
            (v.vz, v.vpan, v.vrot, v.aspect, v.fill, v.deint) = (0.0, Vec2::ZERO, 0, 0, false, false);
            self.set.sharp = 0.0;
            self.apply_file(v);
            self.apply_shaders();
        }
    }

    fn tracks(&self, ui: &mut Ui, th: &Theme, ty: &str, prop: &str) {
        let Some(p) = &self.player else { return };
        let l = p.json("track-list");
        let none = p.s(prop) == "no" || p.s(prop).is_empty();
        if ty == "sub" && lrow(ui, th, "sub-no", "Desactivados", "", none) {
            p.mpv.set(prop, "no");
        }
        for t in l.as_array().into_iter().flatten().filter(|t| t["type"] == ty) {
            let id = t["id"].as_i64().unwrap_or(0);
            let lang = t["lang"].as_str().map(idioma).unwrap_or_default();
            let ti = t["title"].as_str().unwrap_or("");
            let name = match (lang.is_empty(), ti.is_empty()) {
                (false, false) => format!("{lang} · {ti}"),
                (false, true) => lang,
                (true, false) => ti.into(),
                _ => format!("Pista {id}"),
            };
            let mut d = t["codec"].as_str().unwrap_or("").to_uppercase();
            if let Some(c) = t["demux-channel-count"].as_i64() {
                d += match c { 1 => " mono", 2 => " 2.0", 6 => " 5.1", 8 => " 7.1", _ => "" };
            }
            if lrow(ui, th, &format!("{ty}{id}"), &name, &d, t["selected"].as_bool().unwrap_or(false) && !none) {
                p.mpv.set(prop, &id.to_string());
            }
        }
    }

    fn tab_audio(&mut self, ui: &mut Ui, v: &mut Viewer, th: &Theme) {
        if srow(ui, th, "Volumen", &mut self.set.volume, 0.0, 200.0, 100.0, |x| format!("{x:.0} %")) {
            if let Some(p) = &self.player {
                p.mpv.set("volume", &format!("{:.0}", self.set.volume));
            }
        }
        title(ui, th, "Pista");
        self.tracks(ui, th, "audio", "aid");
        title(ui, th, "Sincronía");
        if srow(ui, th, "Retraso del audio", &mut v.aud_delay, -3.0, 3.0, 0.0, |x| format!("{x:+.2} s")) {
            self.apply_file(v);
        }
        title(ui, th, "Mejoras");
        let a = trow(ui, th, "Igualar el volumen", &mut self.set.normalize);
        let b = trow(ui, th, "Modo noche (sin sobresaltos)", &mut self.set.night);
        let c = trow(ui, th, "Realzar voces", &mut self.set.voice);
        title(ui, th, "Ecualizador");
        let mut ch = trow(ui, th, "Activado", &mut self.set.eq_on);
        let names: Vec<&str> = EQ_PRE.iter().map(|e| e.0).collect();
        let eq = self.set.eq;
        for i in chips(ui, th, "eqp", &names, |i| eq == EQ_PRE[i].1) {
            self.set.eq = EQ_PRE[i].1;
            self.set.eq_on = i > 0;
            ch = true;
        }
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 150.0), Sense::hover());
        let w = r.width() / 10.0;
        let on = if self.set.eq_on { 1.0 } else { 0.4 };
        let col = r.top() + 12.0..=r.bottom() - 24.0;
        let yy = |g: f32| egui::lerp(col.clone(), 0.5 - g / 24.0);
        let pts: Vec<Pos2> = (0..10).map(|i| pos2(r.left() + (i as f32 + 0.5) * w, yy(self.set.eq[i]))).collect();
        ui.painter().hline(r.x_range(), yy(0.0), Stroke::new(1.0, th.line));
        for i in 0..10 {
            let q = Rect::from_center_size(pos2(pts[i].x, r.center().y - 6.0), vec2(w, 126.0));
            let rs = ui.interact(q, Id::unique(("eq", i)), Sense::click_and_drag());
            if rs.double_clicked() {
                self.set.eq[i] = 0.0;
                ch = true;
            } else if let Some(p) = rs.interact_pointer_pos().filter(|_| rs.is_pointer_button_down_on()) {
                let k = ((p.y - col.start()) / (col.end() - col.start())).clamp(0.0, 1.0);
                let g = ((0.5 - k) * 24.0 * 2.0).round() / 2.0;
                if g != self.set.eq[i] {
                    self.set.eq[i] = g;
                    self.set.eq_on = true;
                    ch = true;
                }
            }
            let p = ui.painter();
            p.vline(pts[i].x, *col.start()..=*col.end(), Stroke::new(3.0, th.hover));
            p.line_segment([pos2(pts[i].x, yy(0.0)), pts[i]], Stroke::new(3.0, th.accent.gamma_multiply(on * 0.6)));
            let hz = if EQ_HZ[i] >= 1000 { format!("{}k", EQ_HZ[i] / 1000) } else { EQ_HZ[i].to_string() };
            p.text(pos2(pts[i].x, r.bottom() - 8.0), Align2::CENTER_CENTER, hz, reg(10.0), th.sub);
            if rs.hovered() || rs.dragged() {
                p.text(pos2(pts[i].x, r.top() + 2.0), Align2::CENTER_CENTER, format!("{:+.1}", self.set.eq[i]), semi(10.5), th.accent);
            }
        }
        ui.painter().add(Shape::line(pts.clone(), Stroke::new(2.0, th.accent2.gamma_multiply(on))));
        for q in &pts {
            ui.painter().circle_filled(*q, 4.5, th.accent.gamma_multiply(on));
        }
        if a | b | c | ch {
            self.apply_audio();
        }
        title(ui, th, "Salida");
        if let Some(p) = &self.player {
            let cur = p.mpv_device.clone();
            let mut pick = None;
            for d in p.json("audio-device-list").as_array().into_iter().flatten() {
                let (n, t) = (d["name"].as_str().unwrap_or(""), d["description"].as_str().unwrap_or(""));
                if n == "auto" || n.starts_with("wasapi/") {
                    let t = if n == "auto" { "Predeterminada de Windows" } else { t };
                    if lrow(ui, th, n, t, "", cur == n) {
                        p.mpv.set("audio-device", n);
                        pick = Some(n.to_string());
                    }
                }
            }
            if let (Some(n), Some(p)) = (pick, &mut self.player) {
                p.mpv_device = n;
            }
        }
    }

    fn tab_subs(&mut self, ui: &mut Ui, v: &mut Viewer, th: &Theme) {
        title(ui, th, "Pista");
        self.tracks(ui, th, "sub", "sid");
        if brow(ui, th, "subf", ic::ADD, "Cargar archivo de subtítulos") {
            let f = rfd::FileDialog::new()
                .add_filter("Subtítulos", &["srt", "ass", "ssa", "vtt", "sub", "idx", "sup", "ttml", "lrc", "mks"])
                .set_directory(split_path(v.path()).0)
                .pick_file();
            if let (Some(f), Some(p)) = (f, &self.player) {
                p.mpv.cmd_async(&["sub-add", f.to_str().unwrap_or(""), "select"]);
            }
        }
        title(ui, th, "Sincronía");
        if srow(ui, th, "Retraso", &mut v.sub_delay, -10.0, 10.0, 0.0, |x| format!("{x:+.1} s")) {
            v.sub_delay = (v.sub_delay * 10.0).round() / 10.0;
            self.apply_file(v);
        }
        title(ui, th, "Apariencia");
        let mut ch = srow(ui, th, "Tamaño", &mut self.set.sub_scale, 0.4, 2.5, 1.0, |x| format!("{:.0} %", x * 100.0));
        ch |= srow(ui, th, "Altura", &mut self.set.sub_pos, 20.0, 110.0, 96.0, |x| format!("{x:.0}"));
        ch |= srow(ui, th, "Contorno", &mut self.set.sub_border, 0.0, 6.0, 2.0, |x| format!("{x:.1}"));
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        label(ui.painter(), r.left_center(), "Color", reg(13.0), th.text, 90.0);
        for (i, c) in [0xffffffu32, 0xffe45c, 0xc9b6ff, 0x8fe3ff, 0x9cf0a8, 0xffb0c8].into_iter().enumerate() {
            let q = pos2(r.right() - 12.0 - (5 - i) as f32 * 30.0, r.center().y);
            let rs = ui.interact(Rect::from_center_size(q, vec2(28.0, 28.0)), Id::unique(("sc", i)), Sense::click());
            ui.painter().circle_filled(q, 9.0, rgbc(c));
            if self.set.sub_color == c {
                ui.painter().circle_stroke(q, 12.5, Stroke::new(2.0, th.accent));
            }
            if rs.clicked() {
                self.set.sub_color = c;
                ch = true;
            }
        }
        ch |= trow(ui, th, "Negrita", &mut self.set.sub_bold);
        ch |= trow(ui, th, "Imponer mi estilo a los ASS", &mut self.set.sub_force);
        if ch {
            self.apply_subs();
        }
    }

    fn tab_play(&mut self, ui: &mut Ui, v: &mut Viewer, th: &Theme, now: f64) {
        let Some(p) = &self.player else { return };
        let mut sp = p.f("speed").unwrap_or(1.0) as f32;
        title(ui, th, "Velocidad");
        if srow(ui, th, "Conserva el tono de voz", &mut sp, 0.25, 4.0, 1.0, |x| format!("{x:.2}×")) {
            p.mpv.set("speed", &format!("{:.2}", (sp * 20.0).round() / 20.0));
        }
        title(ui, th, "Repetir");
        let lf = p.s("loop-file");
        if let Some(i) = segs(ui, th, "loop", &["No", "Este archivo"], !["no", ""].contains(&lf) as usize) {
            p.mpv.set("loop-file", if i == 1 { "inf" } else { "no" });
        }
        ui.add_space(6.0);
        let s = match (p.f("ab-loop-a"), p.f("ab-loop-b")) {
            (None, _) => "Marcar inicio del tramo A (A)".to_string(),
            (Some(a), None) => format!("A en {} · marcar final B (A)", duracion(a)),
            (Some(a), Some(b)) => format!("Repite {} – {} · quitar (A)", duracion(a), duracion(b)),
        };
        if brow(ui, th, "ab", ic::REPEAT1, &s) {
            p.mpv.cmd_async(&["ab-loop"]);
        }
        let ch = p.json("chapter-list");
        let cs = ch.as_array().cloned().unwrap_or_default();
        if !cs.is_empty() {
            title(ui, th, "Capítulos");
            let cur = p.f("chapter").unwrap_or(-1.0) as i64;
            for (i, c) in cs.iter().enumerate() {
                let t = c["title"].as_str().filter(|s| !s.is_empty()).map(String::from).unwrap_or(format!("Capítulo {}", i + 1));
                if lrow(ui, th, &format!("ch{i}"), &t, &duracion(c["time"].as_f64().unwrap_or(0.0)), cur == i as i64) {
                    p.mpv.set("chapter", &i.to_string());
                }
            }
        }
        title(ui, th, "Al terminar y al volver");
        trow(ui, th, "Pasar al siguiente video", &mut self.set.autonext);
        trow(ui, th, "Solo videos, sin las fotos (O)", &mut self.set.only_video);
        trow(ui, th, "Continuar donde lo dejé", &mut self.set.remember);
        title(ui, th, "Cuadro a cuadro");
        if brow(ui, th, "fr1", ic::RIGHT, "Avanzar un cuadro (.)") {
            self.player.as_ref().unwrap().mpv.cmd_async(&["frame-step"]);
        }
        if brow(ui, th, "fr0", ic::LEFT, "Retroceder un cuadro (,)") {
            self.player.as_ref().unwrap().mpv.cmd_async(&["frame-back-step"]);
        }
        let _ = (v, now);
    }

    fn tab_stats(&mut self, ui: &mut Ui, th: &Theme) {
        let Some(p) = self.player.as_ref().filter(|p| p.loaded) else { return };
        let vp = p.json("video-params");
        let ap = p.json("audio-params");
        let st = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
        let mut r: Vec<(String, String)> = vec![];
        let mut add = |a: &str, b: String| {
            if !b.trim().is_empty() {
                r.push((a.into(), b));
            }
        };
        add("Video", p.s("video-codec").into());
        if let (Some(w), Some(h)) = (vp["w"].as_i64(), vp["h"].as_i64()) {
            let f = p.f("container-fps").unwrap_or(0.0);
            add("Imagen", format!("{w} × {h}  ·  {f:.3} fps").replace('.', ","));
        }
        add("Color", [st(&vp["hw-pixelformat"]), st(&vp["pixelformat"]), st(&vp["primaries"]), st(&vp["gamma"])].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  "));
        let hw = p.s("hwdec-current");
        add("Decodificador", if hw.is_empty() || hw == "no" { "Procesador".into() } else { format!("Tarjeta gráfica ({hw})") });
        if let Some(b) = p.f("video-bitrate") {
            add("Flujo de video", format!("{:.1} Mb/s", b / 1e6).replace('.', ","));
        }
        add("Audio", p.s("audio-codec").into());
        if let Some(s) = ap["samplerate"].as_i64() {
            add("Muestreo", format!("{:.1} kHz  ·  {}  ·  {}", s as f64 / 1000.0, st(&ap["hr-channels"]), st(&ap["format"])));
        }
        add("Cuadros perdidos", format!("{} al mostrar  ·  {} al decodificar", p.s("frame-drop-count"), p.s("decoder-frame-drop-count")));
        add("Contenedor", p.s("file-format").to_uppercase());
        App::detail_rows(ui, th, &r);
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, th.line));
        ui.add_space(10.0);
    }

    // ------------------------------------------------------------ teclado

    fn viewer_keys(&mut self, ui: &Ui, v: &mut Viewer, mot: bool, path: &str, now: f64, fs: bool) {
        let ctx = ui.ctx().clone();
        let k = |k: Key| ui.input(|i| i.key_pressed(k));
        let m = ui.input(|i| i.modifiers);
        if std::mem::take(&mut v.reapply) {
            // necesita el visor guardado para leer el sombreador
            let s = v.shader.clone();
            self.apply_shaders();
            if let (Some(p), Some(s)) = (&self.player, s) {
                p.mpv.cmd_async(&["change-list", "glsl-shaders", "append", &s]);
            }
        }
        if k(Key::Escape) {
            return self.step_out(&ctx, v, now);
        }
        if k(Key::F) || k(Key::F11) {
            Self::toggle_full(&ctx);
        }
        if k(Key::PageDown) || k(Key::N) {
            return self.step(v, 1, now);
        }
        if k(Key::PageUp) {
            return self.step(v, -1, now);
        }
        if k(Key::Delete) {
            self.act(&ctx, Act::Trash, vec![path.into()]);
        }
        if k(Key::L) && !(mot && m.shift) {
            self.act(&ctx, Act::Fav, vec![path.into()]);
        }
        if k(Key::I) {
            v.tab = if v.tab == Some(4) { None } else { Some(4) };
        }
        if ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy))) {
            if v.reading.is_some() {
                return self.copy_read(&ctx, v);
            }
            self.act(&ctx, if m.shift { Act::CopyPath } else { Act::Copy }, vec![path.into()]);
        }
        if !mot {
            if k(Key::T) {
                v.toggle_text(&ctx);
            }
            if k(Key::D) {
                return self.start_draw(&ctx, v);
            }
            if k(Key::E) {
                return self.start_edit(&ctx, v);
            }
            if k(Key::ArrowRight) {
                return self.step(v, 1, now);
            }
            if k(Key::ArrowLeft) {
                return self.step(v, -1, now);
            }
            if k(Key::Home) {
                return self.step(v, -(v.idx as i64), now);
            }
            if k(Key::End) {
                return self.step(v, (v.paths.len() - 1 - v.idx) as i64, now);
            }
            let zmax = (12.0 / v.fitpx.max(0.01)).max(4.0);
            for (key, f) in [(Key::Plus, 1.4), (Key::Equals, 1.4), (Key::ArrowUp, 1.4), (Key::Minus, 1.0 / 1.4), (Key::ArrowDown, 1.0 / 1.4)] {
                if k(key) {
                    let z = (v.z * f).clamp(1.0, zmax);
                    v.pan *= z / v.z;
                    v.z = z;
                }
            }
            if k(Key::Num0) {
                (v.z, v.pan) = (1.0, Vec2::ZERO);
            }
            if k(Key::Num1) {
                real(v);
            }
            if k(Key::R) {
                v.rot += if m.shift { -1 } else { 1 };
            }
            if k(Key::H) {
                v.flip = !v.flip;
            }
            if k(Key::Space) {
                self.toggle_slide(v, now);
            }
            return;
        }
        if k(Key::Space) || k(Key::K) {
            self.toggle_play(v, now);
        }
        if k(Key::ArrowUp) {
            self.volume(v, 5.0, now);
        }
        if k(Key::ArrowDown) {
            self.volume(v, -5.0, now);
        }
        if k(Key::O) {
            self.toggle_only(v, now);
        }
        if k(Key::P) {
            self.toggle_pip(&ctx, v);
        }
        if k(Key::S) {
            self.shot(&ctx, !m.shift);
        }
        if k(Key::R) {
            v.vrot += 1;
            self.apply_file(v);
        }
        let Some(p) = &self.player else { return };
        let sp = p.f("speed").unwrap_or(1.0);
        let pos = p.f("time-pos").unwrap_or(0.0);
        let mut say = None;
        let mut rel = |s: f64| {
            p.mpv.cmd_async(&["seek", &s.to_string(), "relative+exact"]);
            say = Some((if s < 0.0 { ic::PREV } else { ic::NEXT }, format!("{s:+.0} s  ·  {}", duracion((pos + s).max(0.0)))));
        };
        let d = if m.shift { 1.0 } else if m.command { 60.0 } else { 5.0 };
        if k(Key::ArrowRight) {
            rel(d);
        }
        if k(Key::ArrowLeft) {
            rel(-d);
        }
        if k(Key::J) {
            rel(-10.0);
        }
        if k(Key::L) && m.shift {
            rel(10.0);
        }
        if k(Key::Home) {
            p.mpv.cmd_async(&["seek", "0", "absolute"]);
        }
        for (i, key) in [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9].into_iter().enumerate() {
            if k(key) {
                p.mpv.cmd_async(&["seek", &(i * 10).to_string(), "absolute-percent+exact"]);
            }
        }
        for (key, f) in [(Key::CloseBracket, 0.1), (Key::OpenBracket, -0.1)] {
            if k(key) {
                let s = ((sp + f) * 10.0).round() / 10.0;
                let s = s.clamp(0.2, 4.0);
                p.mpv.set("speed", &s.to_string());
                say = Some((ic::SPEED, format!("{s:.1}×").replace('.', ",")));
            }
        }
        if k(Key::Backspace) {
            p.mpv.set("speed", "1");
            say = Some((ic::SPEED, "Normal".into()));
        }
        if k(Key::Period) {
            p.mpv.cmd_async(&["frame-step"]);
        }
        if k(Key::Comma) {
            p.mpv.cmd_async(&["frame-back-step"]);
        }
        if k(Key::M) {
            let on = p.b("mute");
            p.mpv.set("mute", if on { "no" } else { "yes" });
            say = Some((if on { ic::VOL } else { ic::MUTE }, if on { "Con sonido".into() } else { "Silencio".into() }));
        }
        if k(Key::A) {
            p.mpv.cmd_async(&["ab-loop"]);
            say = Some((ic::REPEAT1, match (p.f("ab-loop-a"), p.f("ab-loop-b")) {
                (None, _) => "Inicio A marcado".into(),
                (Some(_), None) => "Repitiendo A–B".into(),
                _ => "Repetición quitada".into(),
            }));
        }
        for (key, prop, ty, ico) in [(Key::V, "sid", "sub", ic::CC), (Key::B, "aid", "audio", ic::MUSIC)] {
            if k(key) {
                let l = p.json("track-list");
                let ids: Vec<(i64, String)> = l
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|t| t["type"] == ty)
                    .map(|t| (t["id"].as_i64().unwrap_or(0), t["lang"].as_str().map(idioma).or(t["title"].as_str().map(String::from)).unwrap_or_default()))
                    .collect();
                let cur = p.s(prop).parse::<i64>().ok().and_then(|c| ids.iter().position(|i| i.0 == c));
                let nx = match cur {
                    Some(c) if c + 1 < ids.len() => Some(c + 1),
                    Some(_) if ty == "sub" => None,
                    _ if ids.is_empty() => None,
                    _ => Some(0),
                };
                match nx {
                    Some(i) => {
                        p.mpv.set(prop, &ids[i].0.to_string());
                        say = Some((ico, format!("{} ({}/{})", if ids[i].1.is_empty() { "Pista" } else { &ids[i].1 }, i + 1, ids.len())));
                    }
                    None => {
                        if ty == "sub" {
                            p.mpv.set(prop, "no");
                        }
                        say = Some((ico, if ids.is_empty() { "No hay pistas".into() } else { "Sin subtítulos".into() }));
                    }
                }
            }
        }
        if let Some((i, s)) = say {
            v.say(i, s, now);
        }
    }
}

const LOOKS: [[f32; 5]; 5] = [[0.0; 5], [0.0, 8.0, 28.0, 0.0, 0.0], [-2.0, 12.0, -8.0, -4.0, 0.0], [4.0, -10.0, -6.0, 6.0, 0.0], [0.0, 6.0, -100.0, 0.0, 0.0]];

/// Alterna entre ajustar a la ventana y tamaño real (un píxel de foto por píxel de pantalla).
fn real(v: &mut Viewer) {
    let one = 1.0 / v.fitpx.max(0.001);
    if v.z > 1.01 || one <= 1.01 {
        (v.z, v.pan) = (1.0, Vec2::ZERO);
    } else {
        v.z = one;
    }
}

pub fn wheel(ui: &Ui) -> (f32, bool) {
    ui.input(|i| {
        let d = i
            .events
            .iter()
            .map(|e| match e {
                Event::MouseWheel { unit, delta, .. } => delta.y * if *unit == MouseWheelUnit::Point { 1.0 / 50.0 } else { 1.0 },
                _ => 0.0,
            })
            .sum();
        (d, i.modifiers.command)
    })
}

pub fn title(ui: &mut Ui, th: &Theme, s: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(s).font(semi(12.0)).color(th.accent));
}

pub fn segs(ui: &mut Ui, th: &Theme, id: &str, o: &[&str], cur: usize) -> Option<usize> {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    segments(ui, th, r, Id::unique(id), o, cur, semi(11.5), &[])
}

pub fn chips(ui: &mut Ui, th: &Theme, id: &str, o: &[&str], on: impl Fn(usize) -> bool) -> Option<usize> {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let gap = 5.0;
    let ws: Vec<f32> = o.iter().map(|s| ui.painter().layout_no_wrap(s.to_string(), semi(11.5), th.text).size().x).collect();
    let pad = ((r.width() - gap * (o.len() - 1) as f32 - ws.iter().sum::<f32>()) / o.len() as f32).min(24.0);
    let mut x = r.left();
    let mut out = None;
    for (i, s) in o.iter().enumerate() {
        let q = Rect::from_min_size(pos2(x, r.top() + 1.0), vec2(ws[i] + pad, 28.0));
        x += ws[i] + pad + gap;
        let rs = ui.interact(q, Id::unique((id, i)), Sense::click());
        let a = on(i);
        ui.painter().rect_filled(q, 14.0, if a { th.accent } else if rs.hovered() { th.soft } else { th.hover });
        ui.painter().text(q.center(), Align2::CENTER_CENTER, s, semi(11.5), if a { th.on_accent } else { th.text });
        if rs.clicked() {
            out = Some(i);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn srow(ui: &mut Ui, th: &Theme, name: &str, v: &mut f32, lo: f32, hi: f32, def: f32, f: impl Fn(f32) -> String) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    label(ui.painter(), pos2(r.left(), r.top() + 11.0), name, reg(13.0), th.text, r.width() - 70.0);
    ui.painter().text(pos2(r.right(), r.top() + 11.0), Align2::RIGHT_CENTER, f(*v).replace('.', ","), semi(12.0), if *v == def { th.sub } else { th.accent });
    let q = Rect::from_min_max(pos2(r.left() + 7.0, r.top() + 22.0), pos2(r.right() - 7.0, r.bottom() - 2.0));
    slider(ui, th, q, Id::unique(("fila", name)), v, lo, hi, def).changed()
}

fn trow(ui: &mut Ui, th: &Theme, name: &str, v: &mut bool) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    label(ui.painter(), r.left_center(), name, reg(13.0), th.text, r.width() - 50.0);
    toggle(ui, th, r, Id::unique(("int", name)), v)
}

fn lrow(ui: &mut Ui, th: &Theme, id: &str, name: &str, det: &str, on: bool) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let rs = ui.interact(r, Id::unique(("lista", id)), Sense::click());
    let p = ui.painter();
    if on || rs.hovered() {
        p.rect_filled(r, 8.0, if on { th.soft } else { th.hover });
    }
    let w = p.text(pos2(r.right() - 10.0, r.center().y), Align2::RIGHT_CENTER, det, reg(11.0), th.sub).width();
    label(p, pos2(r.left() + 12.0, r.center().y), name, if on { semi(13.0) } else { reg(13.0) }, if on { th.accent } else { th.text }, r.width() - w - 34.0);
    rs.clicked()
}

pub fn brow(ui: &mut Ui, th: &Theme, id: &str, ico: &str, s: &str) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let rs = ui.interact(r, Id::unique(("boton", id)), Sense::click());
    let p = ui.painter();
    p.rect_filled(r, 9.0, if rs.hovered() { th.soft } else { th.hover });
    p.text(pos2(r.left() + 19.0, r.center().y), Align2::CENTER_CENTER, ico, icon(13.0), th.accent);
    label(p, pos2(r.left() + 38.0, r.center().y), s, reg(13.0), th.text, r.width() - 46.0);
    rs.clicked()
}

fn idioma(c: &str) -> String {
    let l = c.to_ascii_lowercase();
    match l.split('-').next().unwrap_or("") {
        "es" | "spa" => if l.contains("419") || l.contains("mx") { "Español (Latinoamérica)" } else { "Español" },
        "en" | "eng" => "Inglés",
        "ja" | "jpn" => "Japonés",
        "pt" | "por" => "Portugués",
        "fr" | "fre" | "fra" => "Francés",
        "de" | "ger" | "deu" => "Alemán",
        "it" | "ita" => "Italiano",
        "ko" | "kor" => "Coreano",
        "zh" | "chi" | "zho" => "Chino",
        "ru" | "rus" => "Ruso",
        "ar" | "ara" => "Árabe",
        "und" | "" => "",
        _ => return c.to_string(),
    }
    .into()
}
