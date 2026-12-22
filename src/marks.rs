//! Anotaciones sobre la foto: lápiz, pluma, rotulador, pincel, formas y texto. Se guardan como trazos, no como
//! píxeles: lo que se ve al dibujar y lo que se guarda sale del mismo código.
use crate::decode;
use crate::edit::Aff;
use eframe::egui::{pos2, Color32, ColorImage, Pos2, Rect};
use resvg::{tiny_skia::*, usvg};

#[derive(Clone, Copy, PartialEq, Debug)]
#[derive(serde::Serialize,serde::Deserialize)]
pub enum Kind {
    Pencil,
    Pen,
    Marker,
    Brush,
    Eraser,
    Line,
    Arrow,
    Box,
    Oval,
    Dashed,
    Double,
    Check,
    Cross,
    Round,
    Tri,
    Diamond,
    Penta,
    Hexa,
    Star,
    Heart,
    Bubble,
    Cloud,
    Bolt,
    Text,
}
impl Kind {
    pub fn is_line(self) -> bool {
        matches!(self, Kind::Line | Kind::Arrow | Kind::Dashed | Kind::Double)
    }
    /// Se hace con dos puntos: de una esquina a la otra.
    pub fn is_shape(self) -> bool {
        !matches!(self, Kind::Pencil | Kind::Pen | Kind::Marker | Kind::Brush | Kind::Eraser | Kind::Text)
    }
    pub fn closed(self) -> bool {
        self.is_shape() && !self.is_line() && !matches!(self, Kind::Check | Kind::Cross)
    }
}

/// Contorno de una figura dentro de `r`; sirve igual para dibujarla y para saber si la goma la toca.
fn outline(k: Kind, r: Rect) -> Vec<Vec<Pos2>> {
    use std::f32::consts::{FRAC_PI_2, TAU};
    // puntos cualesquiera, estirados hasta llenar el recuadro
    let fit = |p: Vec<(f32, f32)>| -> Vec<Pos2> {
        let mut b = Rect::NOTHING;
        p.iter().for_each(|p| b.extend_with(pos2(p.0, p.1)));
        p.iter().map(|p| pos2(r.left() + (p.0 - b.left()) / b.width() * r.width(), r.top() + (p.1 - b.top()) / b.height() * r.height())).collect()
    };
    let ring = |n: usize, f: &dyn Fn(usize) -> f32| fit((0..n).map(|i| { let (s, c) = (i as f32 / n as f32 * TAU - FRAC_PI_2).sin_cos(); (c * f(i), s * f(i)) }).collect());
    let corner = |c: Pos2, q: f32, a: f32| (0..=8).map(move |i| { let (s, k) = (a + i as f32 / 8.0 * FRAC_PI_2).sin_cos(); pos2(c.x + k * q, c.y + s * q) });
    let round = |r: Rect, q: f32| -> Vec<Pos2> {
        let i = r.shrink(q);
        corner(i.right_bottom(), q, 0.0).chain(corner(i.left_bottom(), q, FRAC_PI_2)).chain(corner(i.left_top(), q, FRAC_PI_2 * 2.0)).chain(corner(i.right_top(), q, FRAC_PI_2 * 3.0)).collect()
    };
    let side = r.width().min(r.height());
    vec![match k {
        Kind::Check => fit(vec![(0.0, 0.55), (0.35, 1.0), (1.0, 0.0)]),
        Kind::Cross => return vec![vec![r.left_top(), r.right_bottom()], vec![r.right_top(), r.left_bottom()]],
        Kind::Round => round(r, side * 0.24),
        Kind::Tri => fit(vec![(0.5, 0.0), (1.0, 1.0), (0.0, 1.0)]),
        Kind::Diamond => ring(4, &|_| 1.0),
        Kind::Penta => ring(5, &|_| 1.0),
        Kind::Hexa => fit(vec![(0.25, 0.0), (0.75, 0.0), (1.0, 0.5), (0.75, 1.0), (0.25, 1.0), (0.0, 0.5)]),
        Kind::Star => ring(10, &|i| if i % 2 == 0 { 1.0 } else { 0.42 }),
        Kind::Heart => fit((0..72).map(|i| { let t = i as f32 / 72.0 * TAU; (t.sin().powi(3) * 16.0, 5.0 * (2.0 * t).cos() + 2.0 * (3.0 * t).cos() + (4.0 * t).cos() - 13.0 * t.cos()) }).collect()),
        Kind::Cloud => ring(144, &|i| 0.78 + 0.22 * (i as f32 / 144.0 * TAU * 4.0).sin().abs().powf(0.8)),
        Kind::Bolt => fit(vec![(0.62, 0.0), (0.05, 0.56), (0.45, 0.56), (0.3, 1.0), (0.95, 0.38), (0.54, 0.38), (0.8, 0.0)]),
        Kind::Bubble => {
            let b = Rect::from_min_max(r.min, pos2(r.right(), r.top() + r.height() * 0.76));
            let mut p = round(b, b.width().min(b.height()) * 0.28);
            // el pico sale del borde de abajo, tras la esquina derecha
            let x = |t: f32| r.left() + r.width() * t;
            p.splice(9..9, [pos2(x(0.46), b.bottom()), pos2(x(0.2), r.bottom()), pos2(x(0.28), b.bottom())]);
            p
        }
        _ => vec![],
    }]
}

#[derive(Clone, Debug)]
#[derive(serde::Serialize,serde::Deserialize)]
pub struct Mark {
    pub kind: Kind,
    /// x, y y cuánto aprieta el trazo ahí (1 = normal)
    pub pts: Vec<[f32; 3]>,
    #[serde(with="rgba")]
    pub col: Color32,
    pub op: f32,
    /// grosor, o alto de la letra
    pub w: f32,
    pub fill: bool,
    pub text: String,
    /// del cuadro tal como estaba girado al dibujar a la foto original
    pub to_src: Aff,
}

pub fn mul(a: &Aff, b: &Aff) -> Aff {
    let (a, b) = (&a.0, &b.0);
    Aff([a[0] * b[0] + a[1] * b[3], a[0] * b[1] + a[1] * b[4], a[0] * b[2] + a[1] * b[5] + a[2], a[3] * b[0] + a[4] * b[3], a[3] * b[1] + a[4] * b[4], a[3] * b[2] + a[4] * b[5] + a[5]])
}

/// Curva suave que pasa por los puntos, en pasos cortos.
fn smooth(p: &[[f32; 3]], step: f32) -> Vec<[f32; 3]> {
    if p.len() < 3 {
        return p.to_vec();
    }
    let mut out = vec![p[0]];
    for i in 0..p.len() - 1 {
        let g = |j: isize| p[(i as isize + j).clamp(0, p.len() as isize - 1) as usize];
        let (a, b, c, d) = (g(-1), g(0), g(1), g(2));
        let len = ((c[0] - b[0]).powi(2) + (c[1] - b[1]).powi(2)).sqrt();
        let n = ((len / step.max(0.1)).ceil() as usize).clamp(1, 60);
        for k in 1..=n {
            let t = k as f32 / n as f32;
            let (t2, t3) = (t * t, t * t * t);
            out.push(std::array::from_fn(|j| 0.5 * (2.0 * b[j] + (c[j] - a[j]) * t + (2.0 * a[j] - 5.0 * b[j] + 4.0 * c[j] - d[j]) * t2 + (3.0 * b[j] - a[j] - 3.0 * c[j] + d[j]) * t3)));
        }
    }
    out
}

/// Contorno de un trazo de grosor variable: círculos unidos, todos con el mismo sentido de giro.
fn ribbon(p: &[[f32; 3]]) -> Option<Path> {
    let mut b = PathBuilder::new();
    for c in p {
        b.push_circle(c[0], c[1], c[2].max(0.05));
    }
    for w in p.windows(2) {
        let (a, c) = (w[0], w[1]);
        let (dx, dy) = (c[0] - a[0], c[1] - a[1]);
        let l = (dx * dx + dy * dy).sqrt();
        if l < 1e-3 {
            continue;
        }
        let (nx, ny) = (-dy / l, dx / l);
        b.move_to(a[0] - nx * a[2], a[1] - ny * a[2]);
        b.line_to(c[0] - nx * c[2], c[1] - ny * c[2]);
        b.line_to(c[0] + nx * c[2], c[1] + ny * c[2]);
        b.line_to(a[0] + nx * a[2], a[1] + ny * a[2]);
        b.close();
    }
    b.finish()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

impl Mark {
    fn tree(&self) -> Option<usvg::Tree> {
        let [r, g, b, _] = self.col.to_array();
        let mut s = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100000" height="100000">"#);
        for (i, l) in self.text.lines().enumerate() {
            s += &format!(r##"<text xml:space="preserve" x="0" y="{}" font-family="Segoe UI" font-weight="600" font-size="{}" fill="#{r:02x}{g:02x}{b:02x}" fill-opacity="{}">{}</text>"##, self.w * (0.95 + 1.22 * i as f32), self.w, self.op, esc(l));
        }
        s += "</svg>";
        usvg::Tree::from_str(&s, &usvg::Options { fontdb: decode::fonts(), ..Default::default() }).ok()
    }
    pub fn text_width(&self) -> f32 {
        self.tree().map_or(0.0, |t| t.root().abs_bounding_box().right())
    }
    /// Zona que ocupa, en las medidas en que se dibujó.
    pub fn bounds(&self) -> Rect {
        let mut r = Rect::NOTHING;
        self.pts.iter().for_each(|p| r.extend_with(pos2(p[0], p[1])));
        if self.kind == Kind::Text {
            let n = self.text.lines().count().max(1) as f32;
            let w = self.text_width();
            return Rect::from_min_size(r.min, eframe::egui::vec2(w.max(self.w * 0.6), self.w * (0.2 + 1.22 * n)));
        }
        r.expand(self.w * if matches!(self.kind, Kind::Arrow | Kind::Double) { 3.2 } else { 1.3 } + 1.0)
    }
    fn draw(&self, pm: &mut PixmapMut, t: Transform) {
        let Some(&[x, y, _]) = self.pts.first() else { return };
        let [r, g, b, _] = self.col.to_array();
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color_rgba8(r, g, b, (self.op.clamp(0.0, 1.0) * 255.0) as u8);
        let mut line = Stroke { width: self.w, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
        let end = self.pts.last().unwrap();
        let bx = Rect::from_two_pos(pos2(x, y), pos2(end[0], end[1]));
        let sk = tiny_skia_rect(bx);
        let mut pb = PathBuilder::new();
        match self.kind {
            Kind::Text => {
                if let Some(tr) = self.tree() {
                    resvg::render(&tr, t.pre_translate(x, y), pm);
                }
                return;
            }
            Kind::Eraser => return,
            Kind::Pencil | Kind::Marker => {
                if self.pts.len() == 1 {
                    pb.push_circle(x, y, self.w / 2.0);
                } else {
                    let s = smooth(&self.pts, self.w * 0.3);
                    pb.move_to(x, y);
                    s[1..].iter().for_each(|p| pb.line_to(p[0], p[1]));
                    if self.kind == Kind::Marker {
                        line.line_cap = LineCap::Square;
                    }
                }
            }
            Kind::Pen | Kind::Brush => {
                let mut s = smooth(&self.pts, self.w * 0.12);
                let n = s.len();
                let ends = if self.kind == Kind::Brush { self.w * 2.6 } else { self.w * 0.8 };
                let mut d = vec![0.0f32; n];
                for i in 1..n {
                    d[i] = d[i - 1] + ((s[i][0] - s[i - 1][0]).powi(2) + (s[i][1] - s[i - 1][1]).powi(2)).sqrt();
                }
                let all = d[n - 1];
                for (p, d) in s.iter_mut().zip(&d) {
                    // punta afinada al entrar y al salir
                    let k = if all < self.w * 0.5 { 1.0 } else { (d.min(all - d) / ends.min(all / 2.0)).clamp(0.0, 1.0) };
                    let lo = if self.kind == Kind::Brush { 0.12 } else { 0.45 };
                    p[2] = self.w / 2.0 * p[2].clamp(0.2, 1.6) * (lo + (1.0 - lo) * k.sqrt());
                }
                if let Some(p) = ribbon(&s) {
                    pm.fill_path(&p, &paint, FillRule::Winding, t, None);
                }
                return;
            }
            Kind::Line | Kind::Dashed => {
                if self.kind == Kind::Dashed {
                    line.dash = StrokeDash::new(vec![self.w * 2.2, self.w * 2.4], 0.0);
                }
                pb.move_to(x, y);
                pb.line_to(end[0], end[1]);
            }
            Kind::Arrow => {
                let (dx, dy) = (end[0] - x, end[1] - y);
                let l = (dx * dx + dy * dy).sqrt().max(0.01);
                let (ux, uy) = (dx / l, dy / l);
                let h = (self.w * 4.2).min(l);
                let neck = (end[0] - ux * h * 0.8, end[1] - uy * h * 0.8);
                let (ox, oy) = (-uy * self.w / 2.0, ux * self.w / 2.0);
                let half = h * 0.5;
                // un solo contorno: así tampoco se nota la unión con transparencia
                pb.move_to(x - ox, y - oy);
                pb.line_to(neck.0 - ox, neck.1 - oy);
                pb.line_to(end[0] - ux * h + uy * half, end[1] - uy * h - ux * half);
                pb.line_to(end[0], end[1]);
                pb.line_to(end[0] - ux * h - uy * half, end[1] - uy * h + ux * half);
                pb.line_to(neck.0 + ox, neck.1 + oy);
                pb.line_to(x + ox, y + oy);
                pb.close();
                if let Some(p) = pb.finish() {
                    pm.fill_path(&p, &paint, FillRule::Winding, t, None);
                }
                return;
            }
            Kind::Double => {
                let (dx, dy) = (end[0] - x, end[1] - y);
                let l = (dx * dx + dy * dy).sqrt().max(0.01);
                let (ux, uy) = (dx / l, dy / l);
                let h = (self.w * 4.2).min(l / 2.0);
                let mut c = vec![];
                for (e, s) in [((x, y), 1.0f32), ((end[0], end[1]), -1.0)] {
                    // cada mitad, de un lado del cuello a la punta y de vuelta
                    for (a, o) in [(h * 0.8, self.w / 2.0), (h, h * 0.5), (0.0, 0.0), (h, -h * 0.5), (h * 0.8, -self.w / 2.0)] {
                        c.push((e.0 + s * (ux * a - uy * o), e.1 + s * (uy * a + ux * o)));
                    }
                }
                pb.move_to(c[0].0, c[0].1);
                c[1..].iter().for_each(|p| pb.line_to(p.0, p.1));
                pb.close();
                if let Some(p) = pb.finish() {
                    pm.fill_path(&p, &paint, FillRule::Winding, t, None);
                }
                return;
            }
            Kind::Box => {
                if let Some(r) = sk {
                    pb.push_rect(r);
                }
            }
            Kind::Oval => {
                if let Some(r) = sk {
                    pb.push_oval(r);
                }
            }
            k => {
                for l in outline(k, bx) {
                    pb.move_to(l[0].x, l[0].y);
                    l[1..].iter().for_each(|p| pb.line_to(p.x, p.y));
                    if k.closed() {
                        pb.close();
                    }
                }
            }
        }
        let Some(p) = pb.finish() else { return };
        let solid = (self.fill && self.kind.closed()) || (self.pts.len() == 1 && matches!(self.kind, Kind::Pencil | Kind::Marker));
        if solid {
            pm.fill_path(&p, &paint, FillRule::Winding, t, None);
        } else {
            pm.stroke_path(&p, &paint, &line, t, None);
        }
    }
    /// ¿La goma, en `q` (del cuadro de ahora) y con radio `rad`, toca este trazo?
    pub fn touches(&self, q: Pos2, rad: f32, now: &Aff) -> bool {
        let (x, y) = mul(now, &self.to_src).inv().at(q.x, q.y);
        let q = pos2(x, y);
        let b = self.bounds();
        if !b.expand(rad).contains(q) {
            return false;
        }
        let near = |l: &[Pos2]| l.windows(2).any(|w| seg(q, w[0], w[1]) < rad + self.w / 2.0) || l.len() == 1 && l[0].distance(q) < rad + self.w / 2.0;
        let p: Vec<Pos2> = self.pts.iter().map(|p| pos2(p[0], p[1])).collect();
        match self.kind {
            Kind::Text => true,
            Kind::Box | Kind::Oval => {
                let r = Rect::from_two_pos(p[0], *p.last().unwrap());
                if self.fill {
                    return r.expand(rad).contains(q);
                }
                let l: Vec<Pos2> = if self.kind == Kind::Box {
                    vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()]
                } else {
                    (0..=40).map(|i| { let (s, c) = (i as f32 / 40.0 * std::f32::consts::TAU).sin_cos(); r.center() + eframe::egui::vec2(c * r.width() / 2.0, s * r.height() / 2.0) }).collect()
                };
                near(&l)
            }
            k if k.is_shape() && !k.is_line() => {
                let r = Rect::from_two_pos(p[0], *p.last().unwrap());
                (self.fill && k.closed() && r.shrink2(r.size() * 0.15).contains(q))
                    || outline(k, r).into_iter().any(|mut l| {
                        if k.closed() {
                            l.push(l[0]);
                        }
                        near(&l)
                    })
            }
            _ => near(&p),
        }
    }
}

fn tiny_skia_rect(r: Rect) -> Option<resvg::tiny_skia::Rect> {
    resvg::tiny_skia::Rect::from_ltrb(r.left(), r.top(), r.right().max(r.left() + 0.01), r.bottom().max(r.top() + 0.01))
}

fn seg(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let d = b - a;
    let t = if d.length_sq() > 0.0 { ((p - a).dot(d) / d.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(a + d * t)
}

/// Dibuja sobre píxeles premultiplicados. `view`: de la foto original a esos píxeles.
pub fn draw(marks: &[Mark], px: &mut [Color32], w: usize, h: usize, view: &Aff) {
    if marks.is_empty() || w == 0 || h == 0 {
        return;
    }
    assert_eq!(px.len(), w * h);
    // Color32 son cuatro bytes RGBA premultiplicados, justo lo que usa el dibujante
    let b = unsafe { std::slice::from_raw_parts_mut(px.as_mut_ptr() as *mut u8, px.len() * 4) };
    let Some(mut pm) = PixmapMut::from_bytes(b, w as u32, h as u32) else { return };
    for m in marks {
        let t = mul(view, &m.to_src).0;
        m.draw(&mut pm, Transform::from_row(t[0], t[3], t[1], t[4], t[2], t[5]));
    }
}

/// Capa transparente con los trazos de una zona del cuadro (`g`: de la foto original a ese cuadro).
pub fn layer(marks: &[Mark], g: &Aff, zone: Rect, scale: f32) -> ColorImage {
    let (w, h) = (((zone.width() * scale).ceil() as usize).max(1), ((zone.height() * scale).ceil() as usize).max(1));
    let mut px = vec![Color32::TRANSPARENT; w * h];
    draw(marks, &mut px, w, h, &mul(&Aff([scale, 0.0, -zone.left() * scale, 0.0, scale, -zone.top() * scale]), g));
    ColorImage::new([w, h], px)
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: Aff = Aff([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    fn mark(kind: Kind, pts: &[[f32; 3]]) -> Mark {
        Mark { kind, pts: pts.to_vec(), col: Color32::from_rgb(200, 10, 20), op: 1.0, w: 10.0, fill: false, text: "Hola ñ <&".into(), to_src: ID }
    }
    #[test]
    fn trazos_sin_huecos_y_goma() {
        let zig: Vec<[f32; 3]> = (0..40).map(|i| [20.0 + i as f32 * 4.0, 50.0 + (i as f32 * 0.7).sin() * 25.0, 1.0]).collect();
        for k in [Kind::Pencil, Kind::Pen, Kind::Brush, Kind::Marker, Kind::Line, Kind::Arrow] {
            let m = mark(k, &zig);
            let i = layer(&[m.clone()], &ID, Rect::from_min_size(Pos2::ZERO, eframe::egui::vec2(200.0, 100.0)), 1.0);
            // por el medio del trazo no puede quedar ningún punto vacío
            if !matches!(k, Kind::Line | Kind::Arrow) {
                for p in &zig[4..36] {
                    assert!(i.pixels()[p[1] as usize * 200 + p[0] as usize].a() > 200, "{k:?} hueco en {p:?}");
                }
            }
            assert!(i.pixels().iter().any(|c| c.a() == 255), "{k:?} vacío");
            assert!(m.touches(pos2(zig[0][0], zig[0][1]), 2.0, &ID), "{k:?} no se borra");
            assert!(!m.touches(pos2(100.0, 98.0), 2.0, &ID));
        }
        use Kind::*;
        for k in [Round, Tri, Diamond, Penta, Hexa, Star, Heart, Bubble, Cloud, Bolt, Check, Cross, Dashed, Double] {
            let m = mark(k, &[[40.0, 20.0, 1.0], [160.0, 85.0, 1.0]]);
            let i = layer(&[m.clone()], &ID, Rect::from_min_size(Pos2::ZERO, eframe::egui::vec2(200.0, 100.0)), 1.0);
            // la goma toca justo donde hay tinta, y nada se sale de la zona declarada
            let b = m.bounds();
            let (mut ink, mut hit) = (0, 0);
            for (n, _) in i.pixels().iter().enumerate().filter(|c| c.1.a() > 200) {
                let q = pos2((n % 200) as f32 + 0.5, (n / 200) as f32 + 0.5);
                assert!(b.contains(q), "{k:?} fuera de su zona en {q:?}");
                ink += 1;
                hit += m.touches(q, 3.0, &ID) as i32;
            }
            assert!(ink > 300 && hit * 10 >= ink * (if k == Double { 7 } else { 9 }), "{k:?}: {hit} de {ink}");
            assert!(!m.touches(pos2(5.0, 95.0), 2.0, &ID));
        }
        for k in [Kind::Box, Kind::Oval] {
            let m = mark(k, &[[20.0, 20.0, 1.0], [180.0, 80.0, 1.0]]);
            assert!(m.touches(pos2(100.0, 20.0), 2.0, &ID) && !m.touches(pos2(100.0, 50.0), 2.0, &ID));
            assert!(Mark { fill: true, ..m }.touches(pos2(100.0, 50.0), 2.0, &ID));
        }
        let t = mark(Kind::Text, &[[10.0, 10.0, 1.0]]);
        assert!(t.bounds().width() > 25.0, "{:?}", t.bounds());
    }
}

mod rgba{
    use super::Color32;
    use serde::{Serialize,Deserialize};
    pub fn serialize<S:serde::Serializer>(c:&Color32,s:S)->Result<S::Ok,S::Error>{c.to_array().serialize(s)}
    pub fn deserialize<'de,D:serde::Deserializer<'de>>(d:D)->Result<Color32,D::Error>{
        let [r,g,b,a]=<[u8;4]>::deserialize(d)?;
        Ok(Color32::from_rgba_premultiplied(r,g,b,a))
    }
}
