//! Acomodo de las miniaturas: mosaico justificado, columnas y cuadrícula, con cabeceras por grupo.
use eframe::egui::{pos2, vec2, Rect};

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Justified,
    Columns,
    Grid,
}

pub struct Head {
    pub y: f32,
    pub label: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Default)]
pub struct Layout {
    pub tiles: Vec<Rect>,
    pub heads: Vec<Head>,
    pub height: f32,
    buckets: Vec<(u32, u32)>,
}

pub const HEAD_H: f32 = 46.0;
pub const GAP: f32 = 6.0;
const BUCKET: f32 = 512.0;

impl Layout {
    /// `pin`: aquí empieza una fila pase lo que pase, para que no baile lo que se está viendo.
    /// `groups`: (etiqueta, desde, hasta); `aspect(i)`: ancho/alto del elemento i.
    pub fn build(groups: &[(String, usize, usize)], aspect: impl Fn(usize) -> f32, mode: Mode, width: f32, size: f32, top: f32, pin: usize) -> Layout {
        let mut l = Layout::default();
        let mut y = top;
        for (label, a, b) in groups {
            if !label.is_empty() {
                l.heads.push(Head { y, label: label.clone(), start: *a, end: *b });
                y += HEAD_H;
            }
            match mode {
                Mode::Justified => {
                    let mut i = *a;
                    while i < *b {
                        let (mut j, mut sum) = (i, 0.0);
                        while j < *b && (j != pin || j == i) {
                            let r = aspect(j).clamp(0.45, 3.0);
                            // cierra la fila cuando añadir otra la dejaría más lejos de la altura deseada
                            let gaps = (j - i) as f32 * GAP;
                            if j > i {
                                let now = (width - (gaps - GAP)) / sum;
                                let then = (width - gaps) / (sum + r);
                                if now <= size || (then < size && now - size < size - then) {
                                    break;
                                }
                            }
                            sum += r;
                            j += 1;
                        }
                        let free = width - (j - i - 1) as f32 * GAP;
                        let full = free / sum;
                        let last = j == *b || j == pin;
                        let h = if last && full > size * 1.25 { size } else { full.min(size * 2.2) };
                        let mut x = 0.0;
                        for k in i..j {
                            let w = aspect(k).clamp(0.45, 3.0) * h;
                            l.tiles.push(Rect::from_min_size(pos2(x, y), vec2(w.min(width), h)));
                            x += w + GAP;
                        }
                        y += h + GAP;
                        i = j;
                    }
                }
                Mode::Grid => {
                    let n = (((width + GAP) / (size * 0.9 + GAP)).round() as usize).max(1);
                    let s = (width - GAP * (n - 1) as f32) / n as f32;
                    for k in *a..*b {
                        let i = k - a;
                        l.tiles.push(Rect::from_min_size(
                            pos2((i % n) as f32 * (s + GAP), y + (i / n) as f32 * (s + GAP)),
                            vec2(s, s),
                        ));
                    }
                    y += (b - a).div_ceil(n) as f32 * (s + GAP);
                }
                Mode::Columns => {
                    let n = (((width + GAP) / (size * 1.15 + GAP)).round() as usize).max(1);
                    let s = (width - GAP * (n - 1) as f32) / n as f32;
                    let mut col = vec![y; n];
                    for k in *a..*b {
                        let c = (0..n).min_by(|p, q| col[*p].total_cmp(&(col[*q]))).unwrap();
                        let h = s / aspect(k).clamp(0.45, 3.0);
                        l.tiles.push(Rect::from_min_size(pos2(c as f32 * (s + GAP), col[c]), vec2(s, h)));
                        col[c] += h + GAP;
                    }
                    y = col.into_iter().fold(y, f32::max);
                }
            }
            y += 10.0;
        }
        l.height = y;
        l.buckets = vec![(u32::MAX, 0); (y / BUCKET) as usize + 1];
        for (i, t) in l.tiles.iter().enumerate() {
            for b in (t.top() / BUCKET) as usize..=(t.bottom() / BUCKET) as usize {
                if let Some(b) = l.buckets.get_mut(b) {
                    b.0 = b.0.min(i as u32);
                    b.1 = b.1.max(i as u32 + 1);
                }
            }
        }
        l
    }

    /// Índices que tocan la franja vertical [y0, y1].
    pub fn visible(&self, y0: f32, y1: f32) -> impl Iterator<Item = usize> + '_ {
        let (mut a, mut b) = (u32::MAX, 0);
        if y1 > 0.0 && !self.buckets.is_empty() {
            let last = self.buckets.len() - 1;
            for k in ((y0.max(0.0) / BUCKET) as usize).min(last)..=((y1 / BUCKET) as usize).min(last) {
                a = a.min(self.buckets[k].0);
                b = b.max(self.buckets[k].1);
            }
        }
        (a.min(b) as usize..b as usize).filter(move |&i| self.tiles[i].bottom() >= y0 && self.tiles[i].top() <= y1)
    }

    pub fn head_at(&self, y: f32) -> Option<&Head> {
        let i = self.heads.partition_point(|h| h.y <= y + 1.0);
        self.heads.get(i.saturating_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sin_solapes_ni_desbordes() {
        let asp = |i: usize| [1.5, 0.66, 1.0, 1.78, 9.0, 0.1][i % 6];
        let g = vec![("a".into(), 0, 37), ("b".into(), 37, 38), ("c".into(), 38, 400)];
        for mode in [Mode::Justified, Mode::Columns, Mode::Grid] {
            for (w, s) in [(900.0, 200.0), (300.0, 260.0), (1800.0, 90.0)] {
                let l = Layout::build(&g, asp, mode, w, s, 0.0, usize::MAX);
                assert_eq!(l.tiles.len(), 400);
                // fijada una fila, lo de antes puede cambiar de forma sin mover lo de después
                if mode == Mode::Justified {
                    let k = 100 + l.tiles[100..].iter().position(|t| t.left() == 0.0).unwrap();
                    let m = Layout::build(&g, |i| if i < k { 0.7 } else { asp(i) }, mode, w, s, 0.0, k);
                    let d = m.tiles[k].top() - l.tiles[k].top();
                    assert!((k..400).all(|i| (m.tiles[i].top() - d - l.tiles[i].top()).abs() < 0.1 && (m.tiles[i].size() - l.tiles[i].size()).length() < 0.1));
                }
                for (i, t) in l.tiles.iter().enumerate() {
                    assert!(t.left() >= -0.01 && t.right() <= w + 0.5, "{i} {t:?} {w}");
                    assert!(t.bottom() <= l.height);
                    for u in &l.tiles[i + 1..(i + 60).min(400)] {
                        let x = t.intersect(*u);
                        assert!(x.width() < 0.1 || x.height() < 0.1, "solape");
                    }
                }
                // lo visible coincide con la búsqueda exhaustiva
                for y in [0.0, 333.0, 1500.0] {
                    let v: Vec<_> = l.visible(y, y + 700.0).collect();
                    let e: Vec<_> = (0..400).filter(|&i| l.tiles[i].bottom() >= y && l.tiles[i].top() <= y + 700.0).collect();
                    assert_eq!(v, e);
                }
            }
        }
    }
}
