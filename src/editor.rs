//! Pantalla de edición de fotos: recorte sobre la imagen, ajustes, filtros y guardado.
use crate::app::{spinner, App};
use crate::edit::{self, *};
use crate::model::*;
use crate::theme::{ic, Theme, *};
use crate::viewer::{brow, chips, srow, title, wheel, Viewer};
use crate::{decode, winutil};
use eframe::egui::{self, *};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

const ASPECTS: [(&str, f32); 7] = [("Libre", 0.0), ("Original", -1.0), ("1:1", 1.0), ("4:3", 4.0 / 3.0), ("3:2", 1.5), ("5:4", 1.25), ("16:9", 16.0 / 9.0)];

pub struct Editor {
    path: String,
    load: Receiver<Option<(Src, u32, u32)>>,
    src: Option<Arc<Src>>,
    /// tamaño real de la foto
    full: (u32, u32),
    failed: bool,
    /// sin transparencias: puede llevar sombra
    solid: bool,
    base: Option<TextureHandle>,
    tex: Option<TextureHandle>,
    /// ajustes con los que se calculó `tex` y los últimos pedidos
    shown: Option<Params>,
    asked: Option<Params>,
    work: Worker,
    pub p: Params,
    start: Params,
    hist: Vec<Params>,
    at: usize,
    pub tab: u8,
    aspect: usize,
    tall: bool,
    /// borde que se arrastra y recorte (en píxeles) al empezar
    grip: Option<(i32, i32, [f32; 4], Pos2)>,
    view: Option<Rect>,
    snap: bool,
    zoom: f32,
    pan: Vec2,
    looks: Vec<TextureHandle>,
    looks_for: Option<(bool, u8, f32, [f32; 4])>,
    small: Option<Arc<Src>>,
    saving: Option<(Receiver<Result<String, String>>, bool)>,
    pub ask: bool,
    /// se pulsó algo que debe salir de la edición
    pub leave: bool,
}

fn shrink(i: &ColorImage, max: usize) -> ColorImage {
    let [w, h] = i.resolution();
    let k = (w.max(h) as f32 / max as f32).max(1.0);
    let (nw, nh) = (((w as f32 / k) as usize).max(1), ((h as f32 / k) as usize).max(1));
    let px = i.pixels();
    let at = |x: usize, y: usize| {
        let (mut s, mut n) = ([0u32; 4], 0);
        for yy in (y * h / nh..((y + 1) * h / nh).max(y * h / nh + 1)).step_by((k as usize / 4).max(1)) {
            for xx in (x * w / nw..((x + 1) * w / nw).max(x * w / nw + 1)).step_by((k as usize / 4).max(1)) {
                px[yy * w + xx].to_array().iter().zip(&mut s).for_each(|(a, b)| *b += *a as u32);
                n += 1;
            }
        }
        let [r, g, b, a] = s.map(|v| (v / n) as u8);
        Color32::from_rgba_premultiplied(r, g, b, a)
    };
    ColorImage::new([nw, nh], (0..nw * nh).map(|i| at(i % nw, i / nw)).collect())
}

impl Editor {
    pub fn state(&self) -> String {
        format!("{:?} · pasos {}/{} · pregunta {} · guardando {} · al día {}", self.p, self.at, self.hist.len(), self.ask, self.saving.is_some(), self.shown == self.asked)
    }
    pub fn new(ctx: &Context, path: &str, flip: bool, rot: i32) -> Editor {
        let (tx, load) = channel();
        let (p2, c2) = (path.to_string(), ctx.clone());
        std::thread::spawn(move || {
            let r = decode::decode(std::path::Path::new(&p2), 2048).map(|p| (Src::new(p.img), p.w, p.h));
            let _ = tx.send(r);
            c2.request_repaint();
        });
        // lo que ya se había girado al mirar la foto se conserva
        let p = Params { flip, rot: rot.rem_euclid(4) as u8, ..Default::default() };
        Editor {
            path: path.into(),
            load,
            src: None,
            full: (0, 0),
            failed: false,
            solid: true,
            base: None,
            tex: None,
            shown: None,
            asked: None,
            work: Worker::new(ctx),
            p,
            start: Params::default(),
            hist: vec![p],
            at: 0,
            tab: 1,
            aspect: 0,
            tall: false,
            grip: None,
            view: None,
            snap: false,
            zoom: 1.0,
            pan: Vec2::ZERO,
            looks: vec![],
            looks_for: None,
            small: None,
            saving: None,
            ask: false,
            leave: false,
        }
    }
    pub fn dirty(&self) -> bool {
        self.p != self.start
    }
    /// Salir; si hay cambios, primero pregunta.
    pub fn quit(&mut self) {
        if self.saving.is_some() {
        } else if self.ask {
            self.ask = false;
        } else if self.dirty() {
            self.ask = true;
        } else {
            self.leave = true;
        }
    }
    fn undo(&mut self, d: i32) {
        let n = self.at as i32 + d;
        if n >= 0 && (n as usize) < self.hist.len() {
            self.at = n as usize;
            self.p = self.hist[self.at];
            self.snap = true;
            self.aspect = 0; // la proporción fija pudo ser de otro paso
        }
    }
    /// Medidas de la foto ya girada, a tamaño real.
    fn frame(&self) -> (f32, f32) {
        self.p.frame(self.full.0 as f32, self.full.1 as f32)
    }
    fn ratio(&self) -> Option<f32> {
        let (w, h) = self.frame();
        let r = match ASPECTS[self.aspect].1 {
            0.0 => return None,
            r if r < 0.0 => (w / h).max(h / w),
            r => r,
        };
        Some(if self.tall { 1.0 / r } else { r })
    }
    fn crop_px(&self) -> [f32; 4] {
        let ((w, h), c) = (self.frame(), self.p.crop);
        [c[0] * w, c[1] * h, c[2] * w, c[3] * h]
    }
    fn set_crop(&mut self, c: [f32; 4]) {
        let (w, h) = self.frame();
        self.p.crop = [(c[0] / w).clamp(0.0, 1.0), (c[1] / h).clamp(0.0, 1.0), (c[2] / w).clamp(0.0, 1.0), (c[3] / h).clamp(0.0, 1.0)];
    }
    fn apply_ratio(&mut self) {
        if let Some(r) = self.ratio() {
            let (w, h) = self.frame();
            self.set_crop(fit_ratio(self.crop_px(), w, h, r));
        }
    }
    fn turn(&mut self, right: bool) {
        self.p.turn(right);
        self.tall = !self.tall;
        self.snap = true;
    }
}

impl App {
    pub fn start_edit(&mut self, ctx: &Context, v: &mut Viewer) {
        let path = v.path().to_string();
        if !crate::viewer::editable(&path) {
            self.toast(ctx, "Este tipo de archivo no se puede editar", ic::INFO);
            return;
        }
        let (flip, rot) = v.stop_for_edit();
        v.edit = Some(Box::new(Editor::new(ctx, &path, flip, rot)));
    }

    /// Devuelve la ruta guardada y si sustituyó a la original.
    pub fn editor_ui(&mut self, ui: &mut Ui, e: &mut Editor, full: Rect, mini: Option<TextureHandle>, now: f64) -> Option<(String, bool)> {
        let ctx = ui.ctx().clone();
        let th = self.th.solid();
        let blocked = e.ask || e.saving.is_some();
        ui.painter().rect_filled(full, 0.0, if th.dark > 0.5 { Color32::from_rgb(15, 12, 23) } else { Color32::from_rgb(242, 237, 251) });

        if let Ok(r) = e.load.try_recv() {
            match r {
                Some((s, w, h)) => {
                    let o = TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));
                    e.base = Some(ctx.load_texture("editar", s.img.clone(), o));
                    e.solid = s.img.pixels().iter().all(|c| c.a() == 255);
                    e.small = Some(Arc::new(Src::new(shrink(&s.img, 150))));
                    (e.src, e.full) = (Some(Arc::new(s)), (w, h));
                    e.tall = h > w;
                }
                None => e.failed = true,
            }
        }
        while let Ok((p, img)) = e.work.rx.try_recv() {
            match &mut e.tex {
                Some(t) => t.set(img, TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear))),
                t => *t = Some(ctx.load_texture("editada", img, TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear)))),
            }
            e.shown = Some(p);
        }
        if let Some(s) = &e.src {
            let k = e.p.color_key();
            if !e.p.plain() && e.asked != Some(k) {
                e.asked = Some(k);
                e.work.ask(s.clone(), k);
            }
        }
        let mut out = None;
        if let Some((rx, rep)) = &e.saving {
            ctx.request_repaint();
            if let Ok(r) = rx.try_recv() {
                match r {
                    Ok(p) => {
                        out = Some((p, *rep));
                        e.leave = true;
                    }
                    Err(s) => self.toast(&ctx, format!("No se guardó: {s}"), ic::WARN),
                }
                e.saving = None;
            }
        }

        let panel = Rect::from_min_max(pos2(full.right() - 330.0, full.top()), full.max);
        let free = Rect::from_min_max(full.min, pos2(panel.left(), full.bottom()));
        ui.interact(full, Id::unique("ed-fondo"), Sense::click_and_drag());
        let area = Rect::from_min_max(free.min + vec2(28.0, 66.0), free.max - vec2(28.0, 34.0));
        let mut compare = false;
        ui.add_enabled_ui(!blocked, |ui| {
            // enabled_ui atenúa; aquí sólo interesa que no responda
            ui.set_opacity(1.0);
            self.editor_top(ui, e, free, &th, &mut compare);
            self.editor_panel(ui, e, panel, &th, now);
        });
        if !blocked {
            let (z, y, s) = ui.input_mut(|i| {
                let y = i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) | i.consume_key(Modifiers::COMMAND, Key::Y);
                (i.consume_key(Modifiers::COMMAND, Key::Z), y, i.consume_key(Modifiers::COMMAND, Key::S))
            });
            if z || y {
                e.undo(if z { -1 } else { 1 });
            }
            if s && e.dirty() && e.src.is_some() {
                self.save_edit(&ctx, e, false);
            }
            compare |= ui.input(|i| i.key_down(Key::Space));
            for (k, t) in [(Key::Num1, 0), (Key::Num2, 1), (Key::Num3, 2)] {
                if ui.input(|i| i.key_pressed(k)) {
                    e.tab = t;
                }
            }
            if ui.input(|i| i.key_pressed(Key::R)) {
                e.turn(!ui.input(|i| i.modifiers.shift));
            }
        }
        if e.src.is_none() {
            match (&mini, e.failed) {
                (_, true) => {
                    ui.painter().text(area.center(), Align2::CENTER_CENTER, "No se pudo leer esta imagen", semi(15.0), th.text);
                }
                _ => spinner(ui.painter(), area.center(), 16.0, th.accent, now),
            }
            ctx.request_repaint();
        } else {
            self.editor_stage(ui, e, free, area, &th, compare, blocked);
        }
        // un paso en el historial cada vez que se suelta el ratón o se termina de pulsar
        if !ui.input(|i| i.pointer.any_down()) && e.p != e.hist[e.at] {
            e.hist.truncate(e.at + 1);
            e.hist.push(e.p);
            if e.hist.len() > 200 {
                e.hist.remove(0);
            }
            e.at = e.hist.len() - 1;
        }
        if e.saving.is_some() {
            ui.painter().rect_filled(full, 0.0, Color32::from_black_alpha(90));
            let r = Rect::from_center_size(full.center(), vec2(210.0, 64.0));
            ui.painter().rect_filled(r, 16.0, th.pop);
            spinner(ui.painter(), pos2(r.left() + 38.0, r.center().y), 11.0, th.accent, now);
            label(ui.painter(), pos2(r.left() + 66.0, r.center().y), "Guardando…", semi(14.0), th.text, 130.0);
        }
        if e.ask {
            ui.painter().rect_filled(full, 0.0, Color32::from_black_alpha(110));
            let r = Rect::from_center_size(full.center(), vec2(390.0, 158.0));
            shadow(ui.painter(), r, 18, 30, Color32::from_black_alpha(110));
            ui.painter().rect(r, 18.0, th.pop, Stroke::new(1.0, th.line), StrokeKind::Outside);
            label(ui.painter(), pos2(r.left() + 24.0, r.top() + 34.0), "¿Descartar los cambios?", semi(17.0), th.text, 340.0);
            label(ui.painter(), pos2(r.left() + 24.0, r.top() + 64.0), "La foto original no se ha tocado.", reg(13.0), th.sub, 340.0);
            let y = r.bottom() - 54.0;
            let (a, w) = tbtn(ui, &th, pos2(r.left() + 24.0, y), 34.0, "ed-des", "", "Descartar", Btn { fill: true, danger: true, ..Default::default() });
            let (b, _) = tbtn(ui, &th, pos2(r.left() + 34.0 + w, y), 34.0, "ed-seg", "", "Seguir editando", Btn::default());
            if a.clicked() {
                e.leave = true;
            }
            if b.clicked() {
                e.ask = false;
            }
        }
        out
    }

    fn save_edit(&mut self, ctx: &Context, e: &mut Editor, replace: bool) {
        let (tx, rx) = channel();
        let (path, p, c) = (e.path.clone(), e.p, ctx.clone());
        e.saving = Some((rx, replace));
        std::thread::spawn(move || {
            // la papelera de Windows necesita COM en este hilo
            winutil::com_init();
            let _ = tx.send(edit::save(&path, &p, replace));
            c.request_repaint();
        });
    }

    fn editor_top(&mut self, ui: &mut Ui, e: &mut Editor, r: Rect, th: &Theme, compare: &mut bool) {
        let bar = Rect::from_min_size(r.min, vec2(r.width(), 50.0));
        self.drag_area(ui, Rect::from_min_max(bar.min + vec2(50.0, 0.0), bar.max), "ed-arrastra");
        let y = bar.center().y;
        let b = |x: f32| Rect::from_center_size(pos2(x, y), vec2(36.0, 34.0));
        if ibtn(ui, th, b(bar.left() + 28.0), "ed-atras", ic::BACK, "Salir de la edición (Esc)", Btn { size: 16.0, ..Default::default() }).clicked() {
            e.quit();
        }
        let x = bar.right() - 30.0;
        let cmp = ibtn(ui, th, b(x), "ed-cmp", ic::COMPARE, "Mantén pulsado para ver la original (Espacio)", Btn { active: *compare, ..Default::default() });
        *compare |= cmp.is_pointer_button_down_on();
        if ibtn(ui, th, b(x - 40.0), "ed-re", ic::REDO, "Rehacer (Ctrl+Y)", Btn { off: e.at + 1 >= e.hist.len(), ..Default::default() }).clicked() {
            e.undo(1);
        }
        if ibtn(ui, th, b(x - 80.0), "ed-un", ic::UNDO, "Deshacer (Ctrl+Z)", Btn { off: e.at == 0, ..Default::default() }).clicked() {
            e.undo(-1);
        }
        let w = label(ui.painter(), pos2(bar.left() + 56.0, y), split_path(&e.path).1, semi(14.0), th.text, (r.width() - 330.0).max(60.0));
        if e.src.is_some() {
            let (_, _, cw, ch) = e.p.crop_px(e.full.0, e.full.1);
            label(ui.painter(), pos2(bar.left() + 68.0 + w, y), &format!("{cw} × {ch}"), reg(12.0), th.sub, 120.0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn editor_stage(&mut self, ui: &mut Ui, e: &mut Editor, free: Rect, area: Rect, th: &Theme, compare: bool, blocked: bool) {
        let ctx = ui.ctx().clone();
        let (fw, fh) = e.frame();
        let cropping = e.tab == 0;
        let c = e.crop_px();
        let crop = Rect::from_min_max(pos2(c[0], c[1]), pos2(c[2], c[3]));
        let goal = if cropping { Rect::from_min_size(Pos2::ZERO, vec2(fw, fh)) } else { crop };
        let sw = 8.0 / ctx.pixels_per_point();
        let fit = |r: Rect| (area.width() / r.width()).min(area.height() / r.height()).min(sw);
        if cropping {
            (e.zoom, e.pan) = (1.0, Vec2::ZERO);
        }
        let resp = ui.interact(Rect::from_min_max(pos2(free.left(), free.top() + 50.0), free.max), Id::unique("ed-lienzo"), if blocked { Sense::hover() } else { Sense::click_and_drag() });
        if !cropping && !blocked {
            let (d, _) = wheel(ui);
            if let Some(p) = ui.input(|i| i.pointer.hover_pos()).filter(|p| d != 0.0 && free.contains(*p)) {
                let q = p - area.center();
                let z = (e.zoom * 1.22f32.powf(d)).clamp(1.0, 8.0);
                e.pan = q - (q - e.pan) * (z / e.zoom);
                e.zoom = z;
            }
            if resp.dragged() {
                e.pan += resp.drag_delta();
            }
            if resp.double_clicked() {
                (e.zoom, e.pan) = if e.zoom > 1.0 { (1.0, Vec2::ZERO) } else { (2.5, Vec2::ZERO) };
            }
            let lim = ((crop.size() * fit(crop) * e.zoom - area.size()) / 2.0).max(Vec2::ZERO);
            e.pan = e.pan.clamp(-lim, lim);
        }
        // la vista se desliza de «todo el cuadro» a «sólo el recorte»
        let old = e.view.filter(|_| !std::mem::take(&mut e.snap)).unwrap_or(goal);
        let k = 1.0 - (-ui.input(|i| i.stable_dt).min(0.05) * 16.0).exp();
        let mut vr = Rect::from_min_max(old.min.lerp(goal.min, k), old.max.lerp(goal.max, k));
        if (vr.min - goal.min).length() + (vr.max - goal.max).length() < fw.max(fh) * 0.0015 {
            vr = goal;
        } else {
            ctx.request_repaint();
        }
        e.view = Some(vr);
        let s = fit(vr) * e.zoom;
        let org = area.center() + e.pan - vr.center().to_vec2() * s;
        let to = |p: Pos2| org + p.to_vec2() * s;
        let onto = |r: Rect| Rect::from_min_max(to(r.min), to(r.max));

        let ready = !e.p.plain() && !compare && e.tex.is_some();
        let cur = if ready { e.tex.clone() } else { e.base.clone() };
        let Some(tex) = cur else { return };
        // la foto entera como un cuadrilátero; la gráfica la gira y la recorta
        let g = e.p.to_src(e.full.0 as f32, e.full.1 as f32).inv();
        let mut m = Mesh::with_texture(tex.id());
        for (u, v) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0f32)] {
            let (x, y) = g.at(u * e.full.0 as f32, v * e.full.1 as f32);
            m.vertices.push(egui::epaint::Vertex { pos: to(pos2(x, y)), uv: pos2(u, v), color: Color32::WHITE });
        }
        m.add_triangle(0, 1, 2);
        m.add_triangle(0, 2, 3);
        let vis = onto(if cropping { goal } else { vr });
        let room = Rect::from_min_max(pos2(free.left(), free.top() + 50.0), free.max);
        if e.solid {
            shadow(ui.painter(), vis.intersect(room), 2, 30, Color32::from_black_alpha(80));
        }
        ui.painter().with_clip_rect(vis.intersect(room)).add(Shape::mesh(m));
        if !cropping {
            return;
        }

        // ---- recorte
        let q = onto(crop);
        let p = ui.painter().with_clip_rect(free);
        let dark = Color32::from_black_alpha(if e.grip.is_some() { 110 } else { 150 });
        for r in [
            Rect::from_min_max(vis.min, pos2(vis.right(), q.top())),
            Rect::from_min_max(pos2(vis.left(), q.bottom()), vis.max),
            Rect::from_min_max(pos2(vis.left(), q.top()), pos2(q.left(), q.bottom())),
            Rect::from_min_max(pos2(q.right(), q.top()), pos2(vis.right(), q.bottom())),
        ] {
            if r.is_positive() {
                p.rect_filled(r, 0.0, dark);
            }
        }
        let fine = ctx.animate_bool_with_time(Id::unique("ed-malla"), e.p.ang != 0.0 && ui.input(|i| i.pointer.any_down()) && e.grip.is_none(), 0.15);
        let ln = |a: u8| Stroke::new(1.0, Color32::from_white_alpha(a));
        for i in 1..3 {
            let t = i as f32 / 3.0;
            p.vline(q.left() + q.width() * t, q.y_range(), ln(90));
            p.hline(q.x_range(), q.top() + q.height() * t, ln(90));
        }
        if fine > 0.0 {
            for i in 1..12 {
                let t = i as f32 / 12.0;
                p.vline(q.left() + q.width() * t, q.y_range(), ln((60.0 * fine) as u8));
                p.hline(q.x_range(), q.top() + q.height() * t, ln((60.0 * fine) as u8));
            }
        }
        p.rect_stroke(q, 0.0, Stroke::new(1.5, Color32::WHITE), StrokeKind::Middle);
        let l = 20f32.min(q.width() / 3.0).min(q.height() / 3.0);
        for (hx, hy) in [(-1, -1), (1, -1), (-1, 1), (1, 1), (0, -1), (0, 1), (-1, 0), (1, 0)] {
            let c = pos2(if hx < 0 { q.left() } else if hx > 0 { q.right() } else { q.center().x }, if hy < 0 { q.top() } else if hy > 0 { q.bottom() } else { q.center().y });
            let st = Stroke::new(4.0, if e.grip.map_or(false, |g| (g.0, g.1) == (hx, hy)) { th.accent } else { Color32::WHITE });
            if hx != 0 && hy != 0 {
                p.add(Shape::line(vec![c - vec2(0.0, l * hy as f32), c, c - vec2(l * hx as f32, 0.0)], st));
            } else {
                let d = if hx == 0 { vec2(l * 0.6, 0.0) } else { vec2(0.0, l * 0.6) };
                p.line_segment([c - d, c + d], st);
            }
        }
        if blocked {
            return;
        }
        let near = |m: Pos2| {
            let t = 16.0;
            let f = |v: f32, a: f32, b: f32| if (v - a).abs() < t && (v - a).abs() <= (v - b).abs() { -1 } else if (v - b).abs() < t { 1 } else { 0 };
            if !q.expand(t).contains(m) { None } else { Some((f(m.x, q.left(), q.right()), f(m.y, q.top(), q.bottom()))) }
        };
        let ptr = ui.input(|i| i.pointer.latest_pos());
        if resp.drag_started() || (resp.is_pointer_button_down_on() && e.grip.is_none()) {
            if let Some(m) = ui.input(|i| i.pointer.press_origin()) {
                e.grip = near(m).map(|(x, y)| (x, y, e.crop_px(), m));
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            e.grip = None;
        }
        if let (Some((hx, hy, c0, m0)), Some(m)) = (e.grip, ptr) {
            let d = (m - m0) / s;
            let n = if (hx, hy) == (0, 0) {
                let (dx, dy) = (d.x.clamp(-c0[0], fw - c0[2]), d.y.clamp(-c0[1], fh - c0[3]));
                [c0[0] + dx, c0[1] + dy, c0[2] + dx, c0[3] + dy]
            } else {
                let (x, y) = (if hx < 0 { c0[0] } else { c0[2] } + d.x, if hy < 0 { c0[1] } else { c0[3] } + d.y);
                let keep = e.ratio().or_else(|| ui.input(|i| i.modifiers.shift).then(|| (c0[2] - c0[0]) / (c0[3] - c0[1])));
                edit::resize(c0, hx, hy, x, y, fw, fh, keep)
            };
            if d != Vec2::ZERO {
                e.set_crop(n);
            }
            ctx.request_repaint();
        }
        let over = e.grip.map(|g| (g.0, g.1)).or_else(|| ptr.filter(|_| resp.hovered()).and_then(near));
        if let Some(h) = over {
            ctx.set_cursor_icon(match h {
                (0, 0) => CursorIcon::Move,
                (0, _) => CursorIcon::ResizeVertical,
                (_, 0) => CursorIcon::ResizeHorizontal,
                (a, b) if a == b => CursorIcon::ResizeNwSe,
                _ => CursorIcon::ResizeNeSw,
            });
        }
    }

    fn editor_panel(&mut self, ui: &mut Ui, e: &mut Editor, r: Rect, th: &Theme, _now: f64) {
        let ctx = ui.ctx().clone();
        ui.interact(r, Id::unique("ed-panel"), Sense::click_and_drag());
        ui.painter().rect_filled(r, 0.0, th.pop);
        ui.painter().vline(r.left(), r.y_range(), Stroke::new(1.0, th.line));
        label(ui.painter(), pos2(r.left() + 20.0, r.top() + 27.0), "Editar", semi(17.0), th.text, 200.0);
        if ibtn(ui, th, Rect::from_center_size(pos2(r.right() - 26.0, r.top() + 26.0), vec2(32.0, 32.0)), "ed-x", ic::CLOSE, "Salir de la edición (Esc)", Btn { size: 10.0, ..Default::default() }).clicked() {
            e.quit();
        }
        let q = Rect::from_min_size(pos2(r.left() + 16.0, r.top() + 54.0), vec2(r.width() - 32.0, 34.0));
        if let Some(i) = segments(ui, th, q, Id::unique("ed-pest"), &["Recortar", "Ajustes", "Filtros"], e.tab as usize, semi(12.5), &[]) {
            e.tab = i as u8;
        }
        if e.src.is_none() {
            return;
        }
        let foot = if rewritable(&e.path) { 104.0 } else { 62.0 };
        let body = Rect::from_min_max(pos2(r.left() + 20.0, r.top() + 98.0), pos2(r.right() - 8.0, r.bottom() - foot));
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body.expand2(vec2(5.0, 0.0)));
            ScrollArea::vertical().id_salt(("ed-cuerpo", e.tab)).auto_shrink(false).show(ui, |ui| {
                ui.set_width(body.width() - 14.0);
                match e.tab {
                    0 => Self::ed_crop(ui, e, th),
                    1 => Self::ed_adjust(ui, e, th),
                    _ => Self::ed_filters(ui, e, th),
                }
                ui.add_space(12.0);
            });
        });
        // guardar
        ui.painter().hline(r.left() + 1.0..=r.right(), r.bottom() - foot, Stroke::new(1.0, th.line));
        let on = e.dirty();
        let mut big = |ui: &mut Ui, y: f32, id: &str, ico: &str, s: &str, fill: bool, tip: &str| {
            let q = Rect::from_min_size(pos2(r.left() + 16.0, y), vec2(r.width() - 32.0, 38.0));
            let rs = ui.interact(q, Id::unique(id), if on { Sense::click() } else { Sense::hover() });
            let p = ui.painter();
            let (bg, fg) = match (fill, rs.hovered() && on) {
                (true, h) => (th.accent.lerp_to_gamma(Color32::WHITE, if h { 0.15 } else { 0.0 }), th.on_accent),
                (false, true) => (th.soft, th.text),
                _ => (th.hover, th.text),
            };
            let (bg, fg, k) = if on { (bg, fg, 1.0) } else { (th.hover, th.sub, 0.7) };
            p.rect_filled(q, 10.0, bg.gamma_multiply(k));
            let g = p.layout_no_wrap(s.into(), semi(13.0), fg.gamma_multiply(k));
            let x = q.center().x - g.size().x / 2.0 + 10.0;
            p.text(pos2(x - 16.0, q.center().y), Align2::CENTER_CENTER, ico, icon(14.0), fg.gamma_multiply(k));
            p.galley(pos2(x, q.center().y - g.size().y / 2.0), g, fg);
            rs.on_hover_text(tip).clicked()
        };
        let y = r.bottom() - foot + 12.0;
        if big(ui, y, "ed-copia", ic::SAVE, "Guardar copia", true, "Crea un archivo nuevo junto al original (Ctrl+S)") {
            self.save_edit(&ctx, e, false);
        } else if rewritable(&e.path) && big(ui, y + 44.0, "ed-pisa", ic::REFRESH, "Reemplazar original", false, "La versión anterior va a la papelera de Windows") {
            self.save_edit(&ctx, e, true);
        }
    }

    fn ed_crop(ui: &mut Ui, e: &mut Editor, th: &Theme) {
        title(ui, th, "Proporción");
        let names: Vec<&str> = ASPECTS.iter().map(|a| a.0).collect();
        for (n, k) in [(0..4, "ed-p1"), (4..7, "ed-p2")] {
            let o = n.start;
            if let Some(i) = chips(ui, th, k, &names[n], |i| e.aspect == i + o) {
                e.aspect = i + o;
                e.apply_ratio();
            }
            ui.add_space(3.0);
        }
        if e.aspect != 0 && ASPECTS[e.aspect].1 != 1.0 {
            if let Some(i) = crate::viewer::segs(ui, th, "ed-ori", &["Horizontal", "Vertical"], e.tall as usize) {
                e.tall = i == 1;
                e.apply_ratio();
            }
        }
        title(ui, th, "Enderezar");
        srow(ui, th, "Ángulo", &mut e.p.ang, -45.0, 45.0, 0.0, |x| if x == 0.0 { "0°".into() } else { format!("{x:+.1}°") });
        e.p.ang = (e.p.ang * 10.0).round() / 10.0;
        title(ui, th, "Girar y voltear");
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
        let w = r.width() / 4.0;
        for (i, (id, ico, tip)) in [("ed-gi", ic::ROT_L, "Girar a la izquierda (Mayús+R)"), ("ed-gd", ic::ROTATE, "Girar a la derecha (R)"), ("ed-vh", ic::FLIP, "Voltear en horizontal"), ("ed-vv", ic::FLIP, "Voltear en vertical")].into_iter().enumerate() {
            let q = Rect::from_min_size(pos2(r.left() + w * i as f32, r.top() + 4.0), vec2(w - 6.0, 38.0));
            ui.painter().rect_filled(q, 9.0, th.hover);
            let turned = i == 3;
            let ico2 = if turned { "" } else { ico };
            let c = ibtn(ui, th, q, id, ico2, tip, Btn { size: 16.0, ..Default::default() });
            if turned {
                // la misma flecha doble, en vertical
                let g = ui.painter().layout_no_wrap(ic::FLIP.into(), icon(16.0), th.text);
                let at = q.center() + vec2(g.size().y / 2.0, -g.size().x / 2.0);
                ui.painter().add(egui::epaint::TextShape::new(at, g, th.text).with_angle(std::f32::consts::FRAC_PI_2));
            }
            if c.clicked() {
                match i {
                    0 => e.turn(false),
                    1 => e.turn(true),
                    _ => {
                        e.p.mirror(i == 3);
                        e.snap = true;
                    }
                }
            }
        }
        ui.add_space(8.0);
        if brow(ui, th, "ed-rr", ic::REFRESH, "Restablecer recorte y giro") {
            let d = Params::default();
            (e.p.flip, e.p.rot, e.p.ang, e.p.crop, e.aspect, e.snap) = (d.flip, d.rot, d.ang, d.crop, 0, true);
        }
    }

    fn ed_adjust(ui: &mut Ui, e: &mut Editor, th: &Theme) {
        ui.add_space(6.0);
        if brow(ui, th, "ed-auto", ic::WAND, "Mejora automática") {
            if let Some(s) = &e.src {
                e.p.v = s.auto();
            }
        }
        let groups: [(&str, &[(&str, usize)]); 3] = [
            ("Luz", &[("Brillo", BRI), ("Contraste", CON), ("Luces", HIG), ("Sombras", SHA), ("Mate", MAT)]),
            ("Color", &[("Temperatura", TEM), ("Matiz", TIN), ("Saturación", SAT), ("Intensidad", VIB)]),
            ("Detalle", &[("Claridad", CLA), ("Nitidez", NIT), ("Viñeta", VIN)]),
        ];
        for (g, l) in groups {
            title(ui, th, g);
            for (n, i) in l {
                let lo = if *i == MAT { 0.0 } else { -100.0 };
                if srow(ui, th, n, &mut e.p.v[*i], lo, 100.0, 0.0, |x| if x == 0.0 { "0".into() } else { format!("{x:+.0}") }) {
                    e.p.v[*i] = e.p.v[*i].round();
                }
            }
        }
        ui.add_space(6.0);
        if brow(ui, th, "ed-ra", ic::REFRESH, "Restablecer ajustes") {
            e.p.v = Default::default();
        }
    }

    fn ed_filters(ui: &mut Ui, e: &mut Editor, th: &Theme) {
        // muestras hechas con la propia foto, ya recortada
        if let (Some(s), true) = (&e.small, e.looks_for != Some(e.p.geometry()) && !ui.input(|i| i.pointer.any_down())) {
            e.looks_for = Some(e.p.geometry());
            e.looks = (0..FILTERS.len()).map(|i| ui.ctx().load_texture("filtro", render(s, &Params { v: Default::default(), fil: i, fk: 100.0, ..e.p }), TextureOptions::LINEAR)).collect();
        }
        ui.add_space(6.0);
        if e.p.fil != 0 {
            srow(ui, th, "Fuerza del filtro", &mut e.p.fk, 0.0, 100.0, 100.0, |x| format!("{x:.0} %"));
            e.p.fk = e.p.fk.round();
        }
        let gap = 8.0;
        let w = (ui.available_width() - gap * 2.0) / 3.0;
        let n = FILTERS.len();
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), (n.div_ceil(3)) as f32 * (w + 28.0)), Sense::hover());
        for i in 0..n {
            let q = Rect::from_min_size(r.min + vec2((i % 3) as f32 * (w + gap), (i / 3) as f32 * (w + 28.0)), vec2(w, w));
            let rs = ui.interact(q.expand2(vec2(2.0, 10.0)), Id::unique(("ed-f", i)), Sense::click());
            let on = e.p.fil == i;
            if let Some(t) = e.looks.get(i) {
                let [a, b] = t.resolution();
                ui.painter().add(egui::epaint::RectShape::filled(q, 10.0, Color32::WHITE).with_texture(t.id(), crate::app::cover(a as f32 / b as f32, 1.0, 1.0)));
            }
            if on || rs.hovered() {
                ui.painter().rect_stroke(q, 10.0, Stroke::new(if on { 2.6 } else { 1.4 }, th.accent), StrokeKind::Outside);
            }
            ui.painter().text(pos2(q.center().x, q.bottom() + 13.0), Align2::CENTER_CENTER, FILTERS[i].name, if on { semi(11.5) } else { reg(11.5) }, if on { th.accent } else { th.text });
            if rs.clicked() {
                (e.p.fil, e.p.fk) = (i, 100.0);
            }
        }
    }
}
