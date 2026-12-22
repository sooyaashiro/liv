//! Pantalla de edición de fotos: recorte sobre la imagen, ajustes, filtros y guardado.
use crate::app::{spinner, App};
use crate::edit::{self, *};
use crate::model::*;
use crate::theme::{ic, Theme, *};
use crate::marks::{self, Kind as Pen, Mark};
use crate::viewer::{brow, srow, title, wheel, Viewer};
use crate::{decode, winutil};
use eframe::egui::{self, *};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

/// Proporciones: nombre, ancho entre alto (0 libre, -1 la de la foto) y detalle.
const ASPECTS: [(&str, f32, &str); 22] = [
    ("Forma libre", 0.0, "Sin proporción fija"),
    ("Original", -1.0, "La misma de la foto"),
    ("Cuadrado", 1.0, "1:1"),
    ("9:16", 9.0 / 16.0, "Vertical de celular"),
    ("16:9", 16.0 / 9.0, "Panorámica de video"),
    ("4:5", 0.8, ""),
    ("5:4", 1.25, ""),
    ("3:4", 0.75, ""),
    ("4:3", 4.0 / 3.0, ""),
    ("2:3", 2.0 / 3.0, ""),
    ("3:2", 1.5, ""),
    ("5:7", 5.0 / 7.0, ""),
    ("7:5", 1.4, ""),
    ("1:2", 0.5, ""),
    ("2:1", 2.0, ""),
    ("Historia de Instagram", 9.0 / 16.0, "9:16 · 1080 × 1920"),
    ("Publicación de Instagram", 0.8, "4:5 · 1080 × 1350"),
    ("Publicación de Facebook", 1200.0 / 630.0, "1,91:1 · 1200 × 630"),
    ("Portada de X", 3.0, "3:1 · 1500 × 500"),
    ("YouTube", 16.0 / 9.0, "Miniatura 16:9 · 1280 × 720"),
    ("Portada de LinkedIn", 4.0, "4:1 · 1584 × 396"),
    ("Publicación de LinkedIn", 1200.0 / 627.0, "1,91:1 · 1200 × 627"),
];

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
    hist: Vec<(Params, Arc<Vec<Mark>>)>,
    pub ink: Ink,
    at: usize,
    pub tab: u8,
    aspect: usize,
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
        format!("{:?} · trazos {} · escribiendo {:?} · pasos {}/{} · pregunta {} · guardando {} · al día {}", self.p, self.ink.marks.len(), self.ink.typing.as_ref().map(|m| &m.text), self.at, self.hist.len(), self.ask, self.saving.is_some(), self.shown == self.asked)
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
        let ink = Ink::new();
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
            hist: vec![(p, ink.marks.clone())],
            ink,
            at: 0,
            tab: 1,
            aspect: 0,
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
        self.p != self.start || !self.ink.marks.is_empty() || self.ink.typing.is_some()
    }
    /// Salir; si hay cambios, primero pregunta.
    pub fn quit(&mut self) {
        if self.saving.is_some() {
        } else if self.ink.typing.is_some() {
            self.ink.end_text();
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
            self.p = self.hist[self.at].0;
            self.ink.set(self.hist[self.at].1.clone());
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
            r if r < 0.0 => w / h,
            r => r,
        };
        Some(r)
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
        // la proporción gira con la foto: 9:16 pasa a 16:9
        let r = ASPECTS[self.aspect].1;
        if r > 0.0 {
            self.aspect = ASPECTS.iter().position(|a| (a.1 * r - 1.0).abs() < 0.001).unwrap_or(0);
        }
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

    /// Abre el editor directamente en «Dibujar».
    pub fn start_draw(&mut self, ctx: &Context, v: &mut Viewer) {
        self.start_edit(ctx, v);
        if let Some(e) = &mut v.edit {
            e.tab = 3;
        }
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
        if !blocked && e.ink.typing.is_some() {
            e.ink.keys(ui);
        } else if !blocked {
            let (save_project,restore)=ui.input_mut(|i|(i.consume_key(Modifiers::COMMAND|Modifiers::SHIFT,Key::S),i.consume_key(Modifiers::COMMAND,Key::O)));
            if save_project||restore{
                let res=e.project(restore);
                match res{Ok(msg)=>self.toast(&ctx,msg,ic::CHECK),Err(err)=>self.toast(&ctx,err.to_string(),ic::WARN)}
            }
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
            for (k, t) in [(Key::Num1, 0), (Key::Num2, 1), (Key::Num3, 2), (Key::Num4, 3)] {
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
        if !ui.input(|i| i.pointer.any_down()) && (e.p != e.hist[e.at].0 || !Arc::ptr_eq(&e.ink.marks, &e.hist[e.at].1)) {
            e.hist.truncate(e.at + 1);
            e.hist.push((e.p, e.ink.marks.clone()));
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
        e.ink.end_text();
        let (tx, rx) = channel();
        let (path, p, c) = (e.path.clone(), e.p, ctx.clone());
        let (marks, full) = (e.ink.marks.clone(), e.full);
        e.saving = Some((rx, replace));
        std::thread::spawn(move || {
            // la papelera de Windows necesita COM en este hilo
            winutil::com_init();
            let _ = tx.send(edit::save(&path, &p, &marks, full, replace));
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
            // al dibujar, el botón izquierdo pinta y el derecho o la rueda mueven la foto
            let ink = e.tab == 3;
            if if ink { resp.dragged_by(PointerButton::Secondary) || resp.dragged_by(PointerButton::Middle) } else { resp.dragged() } {
                e.pan += resp.drag_delta();
            }
            if resp.double_clicked() && !ink {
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
        if e.tab != 3 {
            e.ink.end_text();
        }
        if !compare {
            let view = View { org, s, g, geo: e.p.geometry(), unit: crop.width().max(crop.height()) / 1000.0, ppp: ctx.pixels_per_point(), clip: vis.intersect(room) };
            if e.tab == 3 && !blocked {
                e.ink.input(ui, &resp, &view);
            }
            e.ink.paint(ui, &view, goal, th);
        }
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
        let q = Rect::from_min_size(pos2(r.left() + 16.0, r.top() + 50.0), vec2(r.width() - 32.0, 58.0));
        for (i, (ico, s)) in [(ic::CROP, "Recortar"), (ic::ADJUST, "Ajustes"), (ic::WAND, "Filtros"), (ic::DRAW, "Dibujar")].into_iter().enumerate() {
            let w = q.width() / 4.0;
            let c = Rect::from_min_size(pos2(q.left() + w * i as f32, q.top()), vec2(w, q.height())).shrink2(vec2(3.0, 0.0));
            let rs = ui.interact(c, Id::unique(("ed-pest", i)), Sense::click());
            let on = e.tab as usize == i;
            let t = ctx.animate_bool_with_time(rs.id.with("t"), on, 0.16);
            if on || rs.hovered() {
                ui.painter().rect_filled(c, 11.0, if on { th.soft } else { th.hover });
            }
            let col = th.text.lerp_to_gamma(th.accent, t);
            ui.painter().text(pos2(c.center().x, c.top() + 21.0), Align2::CENTER_CENTER, ico, icon(18.0), col);
            ui.painter().text(pos2(c.center().x, c.top() + 43.0), Align2::CENTER_CENTER, s, if on { semi(12.0) } else { reg(12.0) }, col);
            if rs.clicked() {
                e.tab = i as u8;
            }
        }
        if e.src.is_none() {
            return;
        }
        let foot = if rewritable(&e.path) { 104.0 } else { 62.0 };
        let body = Rect::from_min_max(pos2(r.left() + 20.0, r.top() + 116.0), pos2(r.right() - 8.0, r.bottom() - foot));
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body.expand2(vec2(5.0, 0.0)));
            ScrollArea::vertical().id_salt(("ed-cuerpo", e.tab)).auto_shrink(false).show(ui, |ui| {
                ui.set_width(body.width() - 14.0);
                match e.tab {
                    0 => Self::ed_crop(ui, e, th),
                    1 => Self::ed_adjust(ui, e, th),
                    2 => Self::ed_filters(ui, e, th),
                    _ => e.ink.panel(ui, th),
                }
                ui.add_space(12.0);
            });
        });
        // guardar
        ui.painter().hline(r.left() + 1.0..=r.right(), r.bottom() - foot, Stroke::new(1.0, th.line));
        let on = e.dirty();
        let big = |ui: &mut Ui, y: f32, id: &str, ico: &str, s: &str, fill: bool, tip: &str| {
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
        title(ui, th, "Girar");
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
        title(ui, th, "Enderezar");
        srow(ui, th, "Ángulo", &mut e.p.ang, -45.0, 45.0, 0.0, |x| if x == 0.0 { "0°".into() } else { format!("{x:+.1}°") });
        e.p.ang = (e.p.ang * 10.0).round() / 10.0;
        title(ui, th, "Relación de aspecto");
        let (gap, cols, ch) = (7.0, 4, 66.0);
        let w = (ui.available_width() - gap * 3.0) / cols as f32;
        let n = ASPECTS.len();
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), n.div_ceil(cols) as f32 * (ch + gap)), Sense::hover());
        for (i, (name, ra, tip)) in ASPECTS.iter().enumerate() {
            let q = Rect::from_min_size(r.min + vec2((i % cols) as f32 * (w + gap), (i / cols) as f32 * (ch + gap)), vec2(w, ch));
            let rs = ui.interact(q, Id::unique(("ed-asp", i)), Sense::click());
            let on = e.aspect == i;
            let p = ui.painter();
            p.rect(q, 11.0, if on { th.soft } else { th.hover }, Stroke::new(if on { 1.8 } else { 1.0 }, if on || rs.hovered() { th.accent } else { th.line }), StrokeKind::Inside);
            let col = if on { th.accent } else { th.text };
            let long = name.len() > 11;
            let c = pos2(q.center().x, q.top() + if long { 18.0 } else { 23.0 });
            let st = Stroke::new(1.5, col);
            match *ra {
                0.0 => {
                    // sólo esquinas: nada queda fijo
                    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0f32)] {
                        let k = c + vec2(9.0 * sx, 9.0 * sy);
                        p.add(Shape::line(vec![k - vec2(6.0 * sx, 0.0), k, k - vec2(0.0, 6.0 * sy)], st));
                    }
                }
                x if x < 0.0 => {
                    p.text(c, Align2::CENTER_CENTER, ic::PHOTO, icon(18.0), col);
                }
                x => {
                    let m = if long { 19.0 } else { 23.0 };
                    let z = if x > 1.0 { vec2(m * 1.25, (m * 1.25 / x).max(7.0)) } else { vec2(m * x, m) };
                    p.rect_stroke(Rect::from_center_size(c, z), 3.0, st, StrokeKind::Middle);
                }
            }
            let mut job = text::LayoutJob::simple((*name).into(), if on { semi(if long { 10.0 } else { 11.5 }) } else { reg(if long { 10.0 } else { 11.5 }) }, col, w - 6.0);
            job.halign = Align::Center;
            let g = p.layout_job(job);
            p.galley(pos2(q.center().x, q.bottom() - if long { 20.0 } else { 16.0 } - g.size().y / 2.0), g, col);
            let rs = if tip.is_empty() { rs } else { rs.on_hover_text(*tip) };
            if rs.clicked() {
                e.aspect = i;
                e.apply_ratio();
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

// ---------------------------------------------------------------- dibujo

type Geo = (bool, u8, f32, [f32; 4]);

/// De qué manera se ve el cuadro en pantalla.
pub struct View {
    org: Pos2,
    s: f32,
    /// de la foto original al cuadro girado
    g: Aff,
    geo: Geo,
    /// una milésima del lado mayor de lo visible: los grosores no dependen del tamaño de la foto
    unit: f32,
    ppp: f32,
    clip: Rect,
}
impl View {
    fn to(&self, p: Pos2) -> Pos2 {
        self.org + p.to_vec2() * self.s
    }
    fn from(&self, p: Pos2) -> Pos2 {
        ((p - self.org) / self.s).to_pos2()
    }
}

struct Layer {
    px: Vec<Color32>,
    size: [usize; 2],
    tex: TextureHandle,
    rev: u64,
    geo: Geo,
    /// zona del cuadro que cubre y píxeles por punto de cuadro
    zone: Rect,
    k: f32,
    at: f64,
}

const COLORS: [u32; 16] = [0x111014, 0xffffff, 0x8a8794, 0xe5383b, 0xff7a1a, 0xffd21f, 0x8ac926, 0x1f9d6b, 0x18b8c9, 0x2f7fd6, 0x2b3a8f, 0x7c5ce0, 0xb79cf2, 0xe056b8, 0xffb3c7, 0x7a4a2b];
const TOOLS: [(Pen, &str, &str); 24] = [
    (Pen::Pencil, "Lápiz", "Trazo parejo y fino"),
    (Pen::Pen, "Pluma", "Más fino cuanto más rápido"),
    (Pen::Marker, "Marcador", "Resalta y deja ver lo de abajo"),
    (Pen::Brush, "Pincel", "Puntas afinadas"),
    (Pen::Line, "Línea", "Línea · Mayús: cada 45°"),
    (Pen::Dashed, "Punteada", "Línea punteada · Mayús: cada 45°"),
    (Pen::Arrow, "Flecha", "Flecha · Mayús: cada 45°"),
    (Pen::Double, "Flecha doble", "Flecha doble · Mayús: cada 45°"),
    (Pen::Check, "Visto", "Visto bueno"),
    (Pen::Cross, "Equis", "Equis"),
    (Pen::Box, "Rectángulo", "Rectángulo · Mayús: cuadrado"),
    (Pen::Round, "Redondeado", "Rectángulo redondeado"),
    (Pen::Oval, "Óvalo", "Óvalo · Mayús: círculo"),
    (Pen::Tri, "Triángulo", "Triángulo"),
    (Pen::Diamond, "Rombo", "Rombo"),
    (Pen::Penta, "Pentágono", "Pentágono"),
    (Pen::Hexa, "Hexágono", "Hexágono"),
    (Pen::Star, "Estrella", "Estrella"),
    (Pen::Heart, "Corazón", "Corazón"),
    (Pen::Bubble, "Globo", "Globo de diálogo"),
    (Pen::Cloud, "Nube", "Nube"),
    (Pen::Bolt, "Rayo", "Rayo"),
    (Pen::Text, "Texto", "Pulsa en la foto y escribe; arrastra un texto para moverlo"),
    (Pen::Eraser, "Borrador", "Quita los trazos que toca"),
];

pub struct Ink {
    pub marks: Arc<Vec<Mark>>,
    pub typing: Option<Mark>,
    tool: usize,
    /// grosor y opacidad de cada herramienta
    set: Vec<(f32, f32)>,
    col: Color32,
    /// el marcador lleva su propio color
    hi: Color32,
    fill: bool,
    live: Option<Mark>,
    /// texto que se está moviendo: cuál, dónde se tomó, su sitio y si ya se movió
    held: Option<(usize, Pos2, [f32; 3], bool)>,
    rev: u64,
    live_rev: u64,
    /// lo único que cambió desde la última capa fue añadir el último trazo
    added: bool,
    base: Option<Layer>,
    top: Option<Layer>,
    samples: Vec<TextureHandle>,
    samples_for: Option<(Color32, Color32, Color32, u32)>,
    /// zona visible en el último dibujo del cuadro
    unit: f32,
    caret: Option<(u64, f32)>,
}

fn paint_layer(ctx: &Context, slot: &mut Option<Layer>, marks: &[Mark], g: &Aff, geo: Geo, zone: Rect, scale: f32, rev: u64, one_more: bool) {
    let zone = Rect::from_min_max(zone.min, zone.min.max(zone.max));
    // tope de puntos: muy de cerca se ve algo más suave, pero nunca se atasca
    let k = scale.min(3000.0 / zone.width().max(zone.height()).max(1.0));
    let now = ctx.input(|i| i.time);
    if let Some(l) = slot {
        let same = l.zone == zone && l.k == k && l.geo == geo;
        if same && l.rev == rev {
            return;
        }
        if l.rev == rev && l.geo == geo && l.zone == zone && now - l.at < 0.12 {
            // acercando: se estira la capa que hay y se rehace al parar
            ctx.request_repaint_after_secs(0.13);
            return;
        }
        if same && one_more && l.rev + 1 == rev {
            let view = marks::mul(&Aff([k, 0.0, -zone.left() * k, 0.0, k, -zone.top() * k]), g);
            marks::draw(&marks[marks.len() - 1..], &mut l.px, l.size[0], l.size[1], &view);
            l.tex.set(ColorImage::new(l.size, l.px.clone()), TextureOptions::LINEAR);
            (l.rev, l.at) = (rev, now);
            return;
        }
    }
    let img = marks::layer(marks, g, zone, k);
    let size = img.resolution();
    let px = img.pixels().to_vec();
    let tex = match slot.take() {
        Some(mut l) => {
            l.tex.set(img, TextureOptions::LINEAR);
            l.tex
        }
        None => ctx.load_texture("trazos", img, TextureOptions::LINEAR),
    };
    *slot = Some(Layer { px, size, tex, rev, geo, zone, k, at: now });
}

impl Ink {
    fn new() -> Ink {
        Ink {
            marks: Default::default(),
            typing: None,
            tool: 0,
            set: TOOLS
                .iter()
                .map(|t| match t.0 {
                    Pen::Pencil => (5.0, 1.0),
                    Pen::Pen => (9.0, 1.0),
                    Pen::Marker => (30.0, 0.4),
                    Pen::Brush => (22.0, 1.0),
                    Pen::Arrow | Pen::Double | Pen::Check | Pen::Cross => (8.0, 1.0),
                    Pen::Text => (50.0, 1.0),
                    Pen::Eraser => (24.0, 1.0),
                    _ => (6.0, 1.0),
                })
                .collect(),
            col: Color32::from_rgb(0xe5, 0x38, 0x3b),
            hi: Color32::from_rgb(0xff, 0xd2, 0x1f),
            fill: false,
            live: None,
            held: None,
            rev: 1,
            live_rev: 1,
            added: false,
            base: None,
            top: None,
            samples: vec![],
            samples_for: None,
            unit: 1.0,
            caret: None,
        }
    }
    fn edit(&mut self) -> &mut Vec<Mark> {
        self.rev += 1;
        self.added = false;
        Arc::make_mut(&mut self.marks)
    }
    fn set(&mut self, m: Arc<Vec<Mark>>) {
        self.end_text();
        self.rev += 1;
        self.added = false;
        self.marks = m;
    }
    fn push(&mut self, m: Mark) {
        self.edit().push(m);
        self.added = true;
    }
    pub fn end_text(&mut self) {
        if let Some(m) = self.typing.take() {
            if !m.text.trim().is_empty() {
                self.push(m);
            }
            self.live_rev += 1;
        }
    }
    fn color(&self) -> Color32 {
        if TOOLS[self.tool].0 == Pen::Marker { self.hi } else { self.col }
    }
    fn mark(&self, at: Pos2, v: &View) -> Mark {
        let (w, op) = self.set[self.tool];
        Mark { kind: TOOLS[self.tool].0, pts: vec![[at.x, at.y, 1.0]], col: self.color(), op, w: w * v.unit, fill: self.fill, text: String::new(), to_src: v.g.inv() }
    }
    /// Teclas mientras se escribe un texto sobre la foto.
    fn keys(&mut self, ui: &Ui) {
        let Some(m) = &mut self.typing else { return };
        let mut end = false;
        for e in ui.input(|i| i.events.clone()) {
            match e {
                Event::Text(s) | Event::Paste(s) => m.text += &s.replace("\r\n", "\n").replace('\t', "    "),
                Event::Key { key: Key::Backspace, pressed: true, modifiers, .. } => {
                    if modifiers.command {
                        let t = m.text.trim_end();
                        m.text = t[..t.rfind([' ', '\n']).map_or(0, |i| i + 1)].to_string();
                    } else {
                        m.text.pop();
                    }
                }
                Event::Key { key: Key::Enter, pressed: true, modifiers, .. } => {
                    if modifiers.command { end = true } else { m.text.push('\n') }
                }
                _ => continue,
            }
            self.live_rev += 1;
        }
        if end {
            self.end_text();
        }
    }
    fn input(&mut self, ui: &Ui, resp: &Response, v: &View) {
        let ctx = ui.ctx().clone();
        self.unit = v.unit;
        let kind = TOOLS[self.tool].0;
        let (down, held, up, from, at, shift) = ui.input(|i| (i.pointer.button_pressed(PointerButton::Primary), i.pointer.primary_down(), i.pointer.button_released(PointerButton::Primary), i.pointer.press_origin(), i.pointer.latest_pos(), i.modifiers.shift));
        let rad = self.set[self.tool].0 * v.unit / 2.0;
        if down && resp.contains_pointer() {
            let q = v.from(from.or(at).unwrap_or_default());
            match kind {
                Pen::Eraser => {}
                Pen::Text => {
                    let was = self.typing.is_some();
                    self.end_text();
                    let hit = self.marks.iter().rposition(|m| m.kind == Pen::Text && m.touches(q, 0.0, &v.g));
                    match hit {
                        Some(i) => self.held = Some((i, q, self.marks[i].pts[0], false)),
                        None if was => {} // pulsar fuera sólo termina el texto anterior
                        None => {
                            let mut m = self.mark(q, v);
                            m.pts[0][1] -= m.w * 0.6; // el renglón queda a la altura del puntero
                            self.typing = Some(m);
                            self.live_rev += 1;
                        }
                    }
                }
                _ => self.live = Some(self.mark(q, v)),
            }
        }
        if held {
            let moves: Vec<Pos2> = ui.input(|i| i.events.iter().filter_map(|e| if let Event::PointerMoved(p) = e { Some(*p) } else { None }).collect());
            if kind == Pen::Eraser && resp.is_pointer_button_down_on() {
                for p in moves.iter().copied().chain(from.filter(|_| down)) {
                    let q = v.from(p);
                    if self.marks.iter().any(|m| m.touches(q, rad, &v.g)) {
                        self.edit().retain(|m| !m.touches(q, rad, &v.g));
                    }
                }
            } else if let Some((i, q0, p0, _)) = self.held {
                if let Some(p) = at {
                    // el desplazamiento se pasa a las medidas en que se escribió
                    let k = marks::mul(&v.g, &self.marks[i].to_src).inv();
                    let (a, b) = (k.at(q0.x, q0.y), v.from(p));
                    let b = k.at(b.x, b.y);
                    let d = (b.0 - a.0, b.1 - a.1);
                    if (p - v.to(q0)).length() > 4.0 || self.held.unwrap().3 {
                        self.held.as_mut().unwrap().3 = true;
                        self.edit()[i].pts[0] = [p0[0] + d.0, p0[1] + d.1, 1.0];
                    }
                }
            } else if let Some(m) = &mut self.live {
                match kind {
                    k if k.is_shape() => {
                        if let Some(p) = at {
                            let a = pos2(m.pts[0][0], m.pts[0][1]);
                            let mut d = v.from(p) - a;
                            if shift && !kind.is_line() {
                                let l = d.x.abs().max(d.y.abs());
                                d = vec2(l * d.x.signum(), l * d.y.signum());
                            } else if shift {
                                let q = std::f32::consts::FRAC_PI_4;
                                d = Vec2::angled((d.angle() / q).round() * q) * d.length();
                            }
                            m.pts.truncate(1);
                            m.pts.push([a.x + d.x, a.y + d.y, 1.0]);
                        }
                    }
                    _ => {
                        for p in moves {
                            let q = v.from(p);
                            let l = *m.pts.last().unwrap();
                            let far = (q - pos2(l[0], l[1])).length() * v.s;
                            if far < 1.5 {
                                continue;
                            }
                            // más rápido, más fino; suavizado para que no tiemble
                            let k = (1.25 - far / 70.0).clamp(0.45, 1.25);
                            m.pts.push([q.x, q.y, l[2] * 0.7 + k * 0.3]);
                        }
                    }
                }
                self.live_rev += 1;
            }
        }
        if up || !held {
            if let Some(m) = self.live.take() {
                let shape = m.kind.is_shape();
                let long = m.pts.last().map_or(0.0, |p| ((p[0] - m.pts[0][0]).powi(2) + (p[1] - m.pts[0][1]).powi(2)).sqrt()) * v.s;
                if !shape || (m.pts.len() > 1 && long > 4.0) {
                    self.push(m);
                }
                self.live_rev += 1;
            }
            if let Some((i, _, _, moved)) = self.held.take() {
                if !moved {
                    // un clic sobre un texto lo vuelve a abrir
                    self.typing = Some(self.edit().remove(i));
                    self.live_rev += 1;
                }
            }
        }
        // puntero: el tamaño real de lo que se va a pintar
        if let Some(p) = at.filter(|_| resp.contains_pointer() || self.live.is_some()) {
            match kind {
                Pen::Text => {
                    let over = self.held.is_some() || self.marks.iter().any(|m| m.kind == Pen::Text && m.touches(v.from(p), 0.0, &v.g));
                    ctx.set_cursor_icon(if over { CursorIcon::Move } else { CursorIcon::Text });
                }
                Pen::Pencil | Pen::Pen | Pen::Marker | Pen::Brush | Pen::Eraser => {
                    ctx.set_cursor_icon(CursorIcon::None);
                    let r = (rad * v.s).max(2.0);
                    let q = ui.painter();
                    q.circle_stroke(p, r + 1.0, Stroke::new(1.0, Color32::from_black_alpha(150)));
                    q.circle(p, r, if kind == Pen::Eraser { Color32::from_white_alpha(60) } else { Color32::TRANSPARENT }, Stroke::new(1.0, Color32::WHITE));
                    if r < 6.0 {
                        // demasiado chico para verse: cuatro rayitas alrededor
                        for d in [vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, -1.0)] {
                            q.line_segment([p + d * (r + 4.0), p + d * (r + 9.0)], Stroke::new(3.0, Color32::from_black_alpha(120)));
                            q.line_segment([p + d * (r + 4.0), p + d * (r + 9.0)], Stroke::new(1.2, Color32::WHITE));
                        }
                    }
                }
                _ => ctx.set_cursor_icon(CursorIcon::Crosshair),
            }
        }
    }
    fn paint(&mut self, ui: &Ui, v: &View, zone: Rect, th: &Theme) {
        let ctx = ui.ctx().clone();
        let k = v.s * v.ppp;
        let show = |l: &Option<Layer>, p: &Painter| {
            if let Some(l) = l {
                let r = Rect::from_min_size(l.zone.min, vec2(l.size[0] as f32, l.size[1] as f32) / l.k);
                p.image(l.tex.id(), Rect::from_min_max(v.to(r.min), v.to(r.max)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        };
        let p = ui.painter().with_clip_rect(v.clip);
        if !self.marks.is_empty() {
            paint_layer(&ctx, &mut self.base, &self.marks, &v.g, v.geo, zone, k, self.rev, self.added);
            show(&self.base, &p);
        }
        let Some(m) = self.live.as_ref().or(self.typing.as_ref()) else { return };
        // lo que se está dibujando va aparte y sólo ocupa su propia zona
        let q = mark_rect(m, &v.g).intersect(zone);
        if q.is_positive() {
            paint_layer(&ctx, &mut self.top, std::slice::from_ref(m), &v.g, v.geo, q, k, self.live_rev, false);
            show(&self.top, &p);
        }
        if let Some(m) = &self.typing {
            let last = m.text.rsplit('\n').next().unwrap_or("");
            if self.caret.map_or(true, |c| c.0 != self.live_rev) {
                let wide = |s: String| Mark { text: s, ..m.clone() }.text_width();
                self.caret = Some((self.live_rev, if last.is_empty() { 0.0 } else { wide(format!("{last}|")) - wide("|".into()) }));
            }
            let g = marks::mul(&v.g, &m.to_src);
            let line = m.text.matches('\n').count() as f32;
            let at = |x: f32, y: f32| { let (a, b) = g.at(m.pts[0][0] + x, m.pts[0][1] + y); v.to(pos2(a, b)) };
            let b = m.bounds();
            let pad = m.w * 0.15;
            let (w, h) = (b.width() + pad, b.height());
            let c = [at(-pad, 0.0), at(w, 0.0), at(w, h), at(-pad, h), at(-pad, 0.0)];
            ui.painter().add(Shape::dashed_line(&c, Stroke::new(1.3, th.accent), 5.0, 4.0));
            if ui.input(|i| i.time) % 1.06 < 0.6 {
                let x = self.caret.unwrap().1 + m.w * 0.03;
                let y = m.w * (0.12 + 1.22 * line);
                p.line_segment([at(x, y), at(x, y + m.w)], Stroke::new(2.0, th.accent));
            }
            ctx.request_repaint_after_secs(0.1);
        }
    }

    fn panel(&mut self, ui: &mut Ui, th: &Theme) {
        let ctx = ui.ctx().clone();
        // las letras del sistema se cargan ya, para que el primer texto salga al instante
        static LETTERS: std::sync::Once = std::sync::Once::new();
        LETTERS.call_once(|| { std::thread::spawn(crate::decode::fonts); });
        let key = (self.col, self.hi, th.text, ctx.pixels_per_point().to_bits());
        if self.samples_for != Some(key) {
            self.samples_for = Some(key);
            let id = Aff([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
            self.samples = TOOLS[..22].iter().map(|(k, ..)| {
                let pts = match k {
                    k if k.is_line() => vec![[16.0, 25.0, 1.0], [40.0, 7.0, 1.0]],
                    Pen::Box | Pen::Oval | Pen::Round | Pen::Bubble | Pen::Cloud => vec![[15.0, 6.5, 1.0], [41.0, 25.5, 1.0]],
                    k if k.is_shape() => vec![[17.5, 5.5, 1.0], [38.5, 26.5, 1.0]],
                    _ => (0..=20).map(|i| { let t = i as f32 / 20.0; [7.0 + 42.0 * t, 16.0 - (t * 6.6).sin() * 7.0 * (1.0 - t * 0.25), 1.25 - (t * std::f32::consts::PI).sin() * 0.55] }).collect(),
                };
                let w = match k { Pen::Pencil => 2.2, Pen::Pen => 4.0, Pen::Marker => 11.0, Pen::Brush => 8.5, Pen::Arrow | Pen::Double => 2.2, _ => 2.0 };
                let m = Mark { kind: *k, pts, col: if *k == Pen::Marker { self.hi } else { self.col }, op: if *k == Pen::Marker { 0.6 } else { 1.0 }, w, fill: false, text: String::new(), to_src: id };
                ctx.load_texture("muestra", marks::layer(&[m], &id, Rect::from_min_size(Pos2::ZERO, vec2(56.0, 32.0)), 2.0 * ctx.pixels_per_point()), TextureOptions::LINEAR)
            }).collect();
        }
        let gap = 7.0;
        let full = ui.available_width();
        let mut pick = None;
        for (name, a, b) in [("Trazos", 0usize, 4usize), ("Formas", 4, 22), ("", 22, 24)] {
            if name.is_empty() { ui.add_space(gap); } else { title(ui, th, name); }
            let cols = (b - a).min(6);
            let n = cols as f32;
            let w = (full - gap * (n - 1.0)) / n;
            let h = if cols == 4 { 62.0 } else { 38.0 };
            let lines = (b - a).div_ceil(cols) as f32;
            let (r, _) = ui.allocate_exact_size(vec2(full, lines * (h + gap) - gap), Sense::hover());
            for i in a..b {
                let q = Rect::from_min_size(r.min + vec2(((i - a) % cols) as f32 * (w + gap), ((i - a) / cols) as f32 * (h + gap)), vec2(w, h));
                let rs = ui.interact(q, Id::unique(("ed-pluma", i)), Sense::click()).on_hover_text(TOOLS[i].2);
                let on = self.tool == i;
                let p = ui.painter();
                p.rect(q, 11.0, if on { th.soft } else { th.hover }, Stroke::new(if on { 1.8 } else { 1.0 }, if on || rs.hovered() { th.accent } else { th.line }), StrokeKind::Inside);
                let c = if on { th.accent } else { th.text };
                if let Some(t) = self.samples.get(i) {
                    p.image(t.id(), Rect::from_center_size(pos2(q.center().x, q.top() + if cols == 4 { 24.0 } else { h / 2.0 }), vec2(56.0, 32.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    if cols == 4 {
                        p.text(pos2(q.center().x, q.bottom() - 12.0), Align2::CENTER_CENTER, TOOLS[i].1, if on { semi(11.0) } else { reg(11.0) }, c);
                    }
                } else {
                    let g = p.layout_no_wrap(TOOLS[i].1.into(), if on { semi(12.5) } else { reg(12.5) }, c);
                    let x = q.center().x - (g.size().x + 24.0) / 2.0;
                    p.text(pos2(x + 8.0, q.center().y), Align2::CENTER_CENTER, if TOOLS[i].0 == Pen::Text { ic::TEXT } else { ic::ERASER }, icon(16.0), c);
                    p.galley(pos2(x + 24.0, q.center().y - g.size().y / 2.0), g, c);
                }
                if rs.clicked() {
                    pick = Some(i);
                }
            }
        }
        if let Some(i) = pick {
            self.end_text();
            self.tool = i;
        }
        let kind = TOOLS[self.tool].0;
        let old = self.color();
        if kind != Pen::Eraser {
            title(ui, th, "Color");
            let mut c = old;
            let w = full / 8.0;
            let (r, _) = ui.allocate_exact_size(vec2(full, w * 2.0), Sense::hover());
            for (i, x) in COLORS.iter().enumerate() {
                let q = pos2(r.left() + w * ((i % 8) as f32 + 0.5), r.top() + w * ((i / 8) as f32 + 0.5));
                let k = Color32::from_rgb((x >> 16) as u8, (x >> 8) as u8, *x as u8);
                let rs = ui.interact(Rect::from_center_size(q, Vec2::splat(w)), Id::unique(("ed-color", i)), Sense::click());
                let rad = w * 0.36;
                ui.painter().circle(q, rad, k, Stroke::new(1.0, th.line));
                if old == k {
                    ui.painter().circle_stroke(q, rad + 3.0, Stroke::new(2.0, th.accent));
                } else if rs.hovered() {
                    ui.painter().circle_stroke(q, rad + 2.0, Stroke::new(1.2, th.accent));
                }
                if rs.clicked() {
                    c = k;
                }
            }
            if c != old {
                if kind == Pen::Marker { self.hi = c } else { self.col = c }
            }
        }
        if kind == Pen::Eraser {
            title(ui, th, "Borrador");
        } else {
            ui.add_space(8.0);
        }
        let (w, op) = &mut self.set[self.tool];
        let (lo, hi, def) = match kind { Pen::Text => (14.0, 200.0, 50.0), Pen::Marker | Pen::Brush | Pen::Eraser => (4.0, 120.0, 24.0), _ => (1.0, 60.0, 6.0) };
        srow(ui, th, if kind == Pen::Text { "Tamaño" } else { "Grosor" }, w, lo, hi, def, |x| format!("{x:.0}"));
        *w = w.round();
        if kind != Pen::Eraser {
            let mut pct = *op * 100.0;
            srow(ui, th, "Opacidad", &mut pct, 5.0, 100.0, if kind == Pen::Marker { 40.0 } else { 100.0 }, |x| format!("{x:.0} %"));
            *op = pct.round() / 100.0;
        }
        if kind.closed() {
            if let Some(i) = crate::viewer::segs(ui, th, "ed-relleno", &["Contorno", "Relleno"], self.fill as usize) {
                self.fill = i == 1;
            }
        }
        if kind != Pen::Eraser {
            title(ui, th, "Más tonos");
            let old = self.color();
            let mut c = old;
            // todos los tonos: de izquierda a derecha el color, de arriba abajo de claro a oscuro
            let (r, rs) = ui.allocate_exact_size(vec2(full, 58.0), Sense::click_and_drag());
            let tone = |x: f32, y: f32| -> Color32 {
                let (s, v) = if y < 0.5 { (0.12 + y * 1.76, 1.0) } else { (1.0, 1.0 - (y - 0.5) * 1.7) };
                ecolor::Hsva::new(x.clamp(0.0, 0.999), s, v, 1.0).into()
            };
            let mut m = Mesh::default();
            let (nx, ny) = (36u32, 10u32);
            for j in 0..=ny {
                for i in 0..=nx {
                    let (x, y) = (i as f32 / nx as f32, j as f32 / ny as f32);
                    m.colored_vertex(r.min + vec2(x * r.width(), y * r.height()), tone(x, y));
                    if i < nx && j < ny {
                        let a = j * (nx + 1) + i;
                        m.add_triangle(a, a + 1, a + nx + 1);
                        m.add_triangle(a + 1, a + nx + 2, a + nx + 1);
                    }
                }
            }
            ui.painter().add(Shape::mesh(m));
            ui.painter().rect_stroke(r.expand(2.0), 7.0, Stroke::new(4.0, th.pop), StrokeKind::Middle); // esquinas suaves
            if let Some(p) = rs.interact_pointer_pos().filter(|_| rs.is_pointer_button_down_on() || rs.clicked()) {
                let q = r.clamp(p);
                c = tone((q.x - r.left()) / r.width(), (q.y - r.top()) / r.height());
                ui.painter().circle(q, 7.0, c, Stroke::new(2.0, Color32::WHITE));
            }
            if c != old {
                if kind == Pen::Marker { self.hi = c } else { self.col = c }
            }
        }
        // el texto que se está escribiendo toma los cambios al momento
        let (col, (w, op)) = (self.col, self.set[self.tool]);
        if let Some(m) = &mut self.typing {
            let nw = w * self.unit;
            if m.col != col || m.op != op || m.w != nw {
                (m.col, m.op, m.w) = (col, op, nw);
                self.live_rev += 1;
            }
        }
        ui.add_space(8.0);
        if !self.marks.is_empty() && brow(ui, th, "ed-limpia", ic::TRASH, "Borrar todas las anotaciones") {
            self.edit().clear();
        }
        ui.add_space(4.0);
        let tip = "Rueda: acercar · Botón derecho: mover la foto";
        ui.add(Label::new(RichText::new(tip).font(reg(11.5)).color(th.sub)).wrap());
    }
}

/// Lo que ocupa un trazo en el cuadro tal como se ve ahora.
fn mark_rect(m: &Mark, g: &Aff) -> Rect {
    let (b, t) = (m.bounds(), marks::mul(g, &m.to_src));
    let mut r = Rect::NOTHING;
    for c in [b.left_top(), b.right_top(), b.right_bottom(), b.left_bottom()] {
        let (x, y) = t.at(c.x, c.y);
        r.extend_with(pos2(x, y));
    }
    r
}

impl Editor {
    fn project(&mut self,restore:bool)->std::io::Result<&'static str>{
        let d=crate::model::data_dir().join("Proyectos");
        std::fs::create_dir_all(&d)?;
        let f=d.join(format!("{:016x}.json",crate::model::hash_full(&self.path)));
        let meta=std::fs::metadata(&self.path)?;
        let id=(meta.len(),meta.modified()?.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64);
        if restore{
            let (stamp,p,marks):((u64,u64),Params,Vec<Mark>)=serde_json::from_slice(&std::fs::read(f)?)?;
            if stamp!=id||p.rot>3||p.fil>11||p.crop[2]<=p.crop[0]||p.crop[3]<=p.crop[1]||marks.iter().any(|m|m.pts.is_empty()){
                return Err(std::io::Error::other("El proyecto no corresponde a esta versión de la foto"))
            }
            self.p=p;self.ink.set(Arc::new(marks));self.snap=true;self.aspect=0;
            Ok("Proyecto recuperado · Ctrl+Z para volver")
        }else{
            let tmp=f.with_extension(format!("{}.tmp",std::process::id()));
            std::fs::write(&tmp,serde_json::to_vec(&(id,self.p,&*self.ink.marks))?)?;
            std::fs::rename(tmp,f)?;
            Ok("Proyecto guardado · Ctrl+O para recuperar")
        }
    }
}

#[test] fn proyecto_con_trazo(){
    let a=Mark{kind:crate::marks::Kind::Pencil,pts:vec![[0.,2.,1.],[4.,3.,1.]],col:Color32::RED,op:1.,w:3.,fill:false,text:"ñ".into(),to_src:crate::edit::Aff([1.,0.,0.,0.,1.,0.])};
    let data=serde_json::to_vec(&(Params::default(),vec![a])).unwrap();
    let (p,m):(Params,Vec<Mark>)=serde_json::from_slice(&data).unwrap();
    assert_eq!(m[0].col,Color32::RED);assert_eq!(m[0].text,"ñ");assert_eq!(p,Params::default());
}
