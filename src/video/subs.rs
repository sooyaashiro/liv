//! Subtítulos: los que vienen dentro del video y los archivos sueltos.
use std::{collections::HashMap, path::Path, sync::Arc};

/// Un trozo de texto con su aspecto; lo que no trae se deja a gusto de la persona.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Span {
    pub text: String,
    pub it: bool,
    pub bo: bool,
    pub col: Option<u32>,
    /// alto de la letra, en partes del alto del video
    pub size: Option<f32>,
    pub font: Option<Arc<str>>,
}
#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    Text(Vec<Span>),
    /// imagen RGBA premultiplicada y comprimida (`pack`): x, y, ancho, alto y lienzo
    Image(Arc<Vec<u8>>, [i32; 6]),
    /// sólo termina lo anterior
    Clear,
}
/// Dónde va y con qué borde.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    /// posición tipo teclado numérico (2 = abajo al centro)
    pub an: u8,
    /// punto fijo del cuadro (0 a 1), si lo pide
    pub pos: Option<(f32, f32)>,
    /// margen vertical, en partes del alto
    pub margin: f32,
    /// color y grosor del contorno, si los pide
    pub edge: Option<(u32, f32)>,
}
impl Default for Place {
    fn default() -> Place {
        Place { an: 2, pos: None, margin: 0.0, edge: None }
    }
}
#[derive(Clone, PartialEq, Debug)]
pub struct Event {
    pub start: f64,
    pub end: f64,
    pub place: Place,
    pub kind: Kind,
}
#[derive(Clone, Default, Debug)]
pub struct Track {
    pub id: i32,
    pub name: String,
    pub lang: String,
    pub codec: String,
    pub def: bool,
    pub style: Style,
    pub events: Vec<Event>,
}

/// Estilos de una pista ASS.
#[derive(Clone, Default, Debug)]
pub struct Style {
    res: (f32, f32),
    by: HashMap<String, (Span, Place)>,
}
/// «&HAABBGGRR» o «&HBBGGRR&» a 0xRRGGBB
fn color(s: &str) -> Option<u32> {
    let v = u32::from_str_radix(s.trim().trim_start_matches(['&', 'H', 'h']).trim_end_matches('&'), 16).ok()?;
    Some((v & 0xff) << 16 | (v & 0xff00) | (v >> 16 & 0xff))
}
impl Style {
    pub fn of(codec: &str, head: &str) -> Style {
        if matches!(codec, "ass" | "ssa") { Style::parse(head) } else { Style::default() }
    }
    pub fn parse(head: &str) -> Style {
        let mut s = Style { res: (0.0, 0.0), by: HashMap::new() };
        let mut cols: Vec<String> = vec![];
        let mut raw = vec![];
        for l in head.lines() {
            let Some((k, v)) = l.split_once(':') else { continue };
            match k.trim() {
                "PlayResX" => s.res.0 = v.trim().parse().unwrap_or(0.0),
                "PlayResY" => s.res.1 = v.trim().parse().unwrap_or(0.0),
                "Format" if cols.is_empty() && v.contains("Fontname") => cols = v.split(',').map(|c| c.trim().to_lowercase()).collect(),
                "Style" => raw.push(v.split(',').map(|c| c.trim().to_string()).collect::<Vec<_>>()),
                _ => {}
            }
        }
        if s.res.1 <= 0.0 {
            s.res.1 = if s.res.0 > 0.0 { s.res.0 * 0.75 } else { 288.0 };
        }
        if s.res.0 <= 0.0 {
            s.res.0 = s.res.1 * 4.0 / 3.0;
        }
        for v in raw {
            let g = |k: &str| cols.iter().position(|c| c == k).and_then(|i| v.get(i)).map_or("", |x| x.as_str());
            let n = |k: &str| g(k).parse::<f32>().unwrap_or(0.0);
            let sp = Span {
                text: String::new(),
                it: n("italic") != 0.0,
                bo: n("bold") != 0.0,
                col: color(g("primarycolour")),
                size: Some(n("fontsize") / s.res.1).filter(|x| *x > 0.0),
                font: Some(g("fontname").trim_start_matches('@')).filter(|x| !x.is_empty()).map(Arc::from),
            };
            let an = n("alignment") as u8;
            let place = Place { an: if (1..=9).contains(&an) { an } else { 2 }, pos: None, margin: n("marginv") / s.res.1, edge: color(g("outlinecolour")).map(|c| (c, n("outline") / s.res.1)) };
            s.by.insert(g("name").trim_start_matches('*').to_string(), (sp, place));
        }
        s
    }
    fn get(&self, name: &str) -> (Span, Place) {
        self.by.get(name.trim_start_matches('*')).or_else(|| self.by.get("Default")).cloned().unwrap_or_default()
    }
}

/// Casi todo es transparente: se guardan tramos de puntos iguales.
pub fn pack(b: &[u8]) -> Vec<u8> {
    let mut o = vec![];
    let mut it = b.chunks_exact(4).peekable();
    while let Some(p) = it.next() {
        let mut n = 1u16;
        while n < u16::MAX && it.next_if_eq(&p).is_some() {
            n += 1;
        }
        o.extend(n.to_le_bytes());
        o.extend(p);
    }
    o
}
pub fn unpack(b: &[u8]) -> Vec<u8> {
    b.chunks_exact(6).flat_map(|r| std::iter::repeat_n(&r[2..], u16::from_le_bytes([r[0], r[1]]) as usize)).flatten().copied().collect()
}

impl Track {
    pub fn push(&mut self, e: Event) {
        let i = self.events.partition_point(|x| x.start < e.start - 1e-4);
        if self.events[i..].iter().take_while(|x| x.start < e.start + 1e-4).any(|x| x.kind == e.kind) {
            return; // ya estaba, de antes de un salto
        }
        // los de imagen duran hasta que llega el siguiente
        for x in self.events[..i].iter_mut().rev().take(8) {
            if x.end > 1e8 {
                x.end = e.start;
            }
        }
        self.events.insert(i, e);
        let img = |e: &Event| matches!(e.kind, Kind::Image(..));
        if self.events.iter().filter(|e| img(e)).count() > 4000 {
            let k = self.events.iter().position(img).unwrap();
            self.events.remove(k);
        }
    }
    pub fn at(&self, t: f64) -> impl Iterator<Item = &Event> {
        self.events.iter().filter(move |e| e.start <= t && t < e.end && e.kind != Kind::Clear)
    }
}

/// Texto con marcas (HTML de SRT/VTT o llaves de ASS) a tramos con su aspecto.
pub fn styled(s: &str, st: Option<(&Style, &str)>) -> (Vec<Span>, Place) {
    let (base, mut place) = st.map_or_else(Default::default, |(s, n)| s.get(n));
    let res = st.filter(|s| s.0.res.1 > 0.0).map(|s| s.0.res);
    let mut out: Vec<Span> = vec![];
    let (mut now, mut draw) = (base.clone(), false);
    let mut stack = vec![];
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let close = if c == '{' { '}' } else { '>' };
        let tag = (c == '{' && rest.starts_with("{\\")) || (c == '<' && rest[1..].starts_with(|c: char| c == '/' || c.is_ascii_alphabetic() || c.is_ascii_digit()));
        if let (true, Some(e)) = (tag, rest.find(close)) {
            let t = &rest[1..e];
            let was = now.clone();
            if c == '{' {
                for p in t.split('\\').skip(1) {
                    let p = p.trim();
                    let num = |k: &str| p.strip_prefix(k).and_then(|x| x.parse::<f32>().ok());
                    if let Some(a) = p.strip_prefix("an") {
                        place.an = a.trim().parse().ok().filter(|a| (1..=9).contains(a)).unwrap_or(place.an);
                    } else if let (Some(a), Some(r)) = (p.strip_prefix("pos(").or(p.strip_prefix("move(")), res) {
                        let v: Vec<f32> = a.trim_end_matches(')').split(',').filter_map(|x| x.trim().parse().ok()).collect();
                        if v.len() >= 2 {
                            place.pos = Some((v[0] / r.0, v[1] / r.1));
                        }
                    } else if let Some(n) = num("fs") {
                        now.size = res.filter(|_| n > 0.0).map(|r| n / r.1).or(base.size);
                    } else if let Some(f) = p.strip_prefix("fn") {
                        now.font = if f.is_empty() { base.font.clone() } else { Some(f.into()) };
                    } else if let Some(n) = num("i") {
                        now.it = n != 0.0;
                    } else if let Some(n) = num("b") {
                        now.bo = n != 0.0;
                    } else if let (Some(n), Some(r)) = (num("bord"), res) {
                        place.edge = Some((place.edge.map_or(0, |e| e.0), n / r.1));
                    } else if let Some(n) = num("p") {
                        draw = n != 0.0;
                    } else if let Some(x) = p.strip_prefix("1c").or(p.strip_prefix('c')).filter(|x| x.starts_with('&')) {
                        now.col = color(x).or(base.col);
                    } else if let Some(x) = p.strip_prefix("3c").filter(|x| x.starts_with('&')) {
                        place.edge = color(x).map(|c| (c, place.edge.map_or(0.004, |e| e.1)));
                    } else if matches!(p, "i" | "b" | "c" | "1c") {
                        match p {
                            "i" => now.it = base.it,
                            "b" => now.bo = base.bo,
                            _ => now.col = base.col,
                        }
                    } else if p.starts_with('r') {
                        now = base.clone();
                    }
                }
            } else {
                let l = t.to_lowercase();
                match l.split_whitespace().next().unwrap_or("") {
                    "i" => now.it = true,
                    "/i" => now.it = false,
                    "b" => now.bo = true,
                    "/b" => now.bo = false,
                    "font" => {
                        stack.push(now.col);
                        let c = l.split_once("color=").map(|x| x.1.trim_start_matches(['"', '\'', '#']));
                        now.col = c.and_then(|c| c.get(..6)).and_then(|c| u32::from_str_radix(c, 16).ok()).or(now.col);
                    }
                    "/font" => now.col = stack.pop().unwrap_or(base.col),
                    _ => {}
                }
            }
            // sólo se parte si algo cambió
            now.text = was.text.clone();
            if now != was && !was.text.is_empty() {
                out.push(was);
                now.text.clear();
            }
            rest = &rest[e + 1..];
            continue;
        }
        if rest.starts_with("\\N") || rest.starts_with("\\n") || rest.starts_with("\\h") {
            if !draw {
                now.text.push(if rest.starts_with("\\h") { '\u{a0}' } else { '\n' });
            }
            rest = &rest[2..];
            continue;
        }
        if !draw && c != '\r' {
            now.text.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    now.text.truncate(now.text.trim_end().len());
    if !now.text.is_empty() {
        out.push(now);
    }
    for t in &mut out {
        for (a, b) in [("&lt;", "<"), ("&gt;", ">"), ("&nbsp;", "\u{a0}"), ("&amp;", "&")] {
            if t.text.contains('&') {
                t.text = t.text.replace(a, b);
            }
        }
    }
    (out, place)
}
/// Lo que entrega FFmpeg: «orden,capa,estilo,nombre,márgenes...,texto».
pub fn from_ass(s: &str, st: Option<&Style>) -> (Vec<Span>, Place) {
    let p: Vec<&str> = s.splitn(9, ',').collect();
    if p.len() < 9 {
        return styled(s, None);
    }
    let (t, mut a) = styled(p[8], st.filter(|s| !s.by.is_empty()).map(|s| (s, p[2])));
    if let (Some(s), Ok(m)) = (st, p[6].trim().parse::<f32>()) {
        if m > 0.0 && s.res.1 > 0.0 {
            a.margin = m / s.res.1;
        }
    }
    (t, a)
}

fn time(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    let mut t = 0.0;
    for p in s.split(':') {
        t = t * 60.0 + p.trim().parse::<f64>().ok()?;
    }
    Some(t)
}
pub fn text_of(b: &[u8]) -> String {
    match b {
        [0xEF, 0xBB, 0xBF, r @ ..] => String::from_utf8_lossy(r).into(),
        [0xFF, 0xFE, r @ ..] => String::from_utf16_lossy(&r.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        [0xFE, 0xFF, r @ ..] => String::from_utf16_lossy(&r.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        // los viejos vienen en la codificación occidental de Windows
        _ => std::str::from_utf8(b).map(|s| s.to_string()).unwrap_or_else(|_| {
            const HI: [char; 32] = ['€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ'];
            b.iter().map(|&c| if (0x80..0xA0).contains(&c) { HI[c as usize - 0x80] } else { c as char }).collect()
        }),
    }
}
pub fn parse(s: &str) -> Vec<Event> {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let mut v = vec![];
    if s.contains("[Events]") {
        let st = Style::parse(&s);
        for l in s.lines().filter_map(|l| l.strip_prefix("Dialogue:")) {
            let p: Vec<&str> = l.splitn(10, ',').collect();
            if let (10, Some(a), Some(b)) = (p.len(), p.get(1).and_then(|x| time(x)), p.get(2).and_then(|x| time(x))) {
                let (t, place) = from_ass(&["", p[0], p[3], p[4], p[5], p[6], p[7], p[8], p[9]].join(","), Some(&st));
                if !t.is_empty() {
                    v.push(Event { start: a, end: b, place, kind: Kind::Text(t) });
                }
            }
        }
    } else {
        let mut l = s.lines().peekable();
        while let Some(x) = l.next() {
            let Some((a, b)) = x.split_once("-->") else { continue };
            let (Some(a), Some(b)) = (time(a), time(b.trim().split_whitespace().next().unwrap_or(""))) else { continue };
            let mut t = vec![];
            while let Some(x) = l.next_if(|x| !x.trim().is_empty()) {
                t.push(x);
            }
            let (t, place) = styled(&t.join("\n"), None);
            if !t.is_empty() {
                v.push(Event { start: a, end: b, place, kind: Kind::Text(t) });
            }
        }
    }
    v.sort_by(|a, b| a.start.total_cmp(&b.start));
    v
}
const PLAIN: [&str; 4] = ["srt", "vtt", "ass", "ssa"];
fn is_sub(p: &Path) -> bool {
    p.extension().map_or(false, |e| PLAIN.iter().chain(&["sup", "idx", "ttml", "lrc", "smi", "sub"]).any(|x| e.eq_ignore_ascii_case(x)))
}
pub fn load(p: &Path, id: i32, video: &str) -> Vec<Track> {
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let file = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // «Peli.es.srt» junto a «Peli.mkv» se anuncia como «es»
    let lang = stem.strip_prefix(video).map(|s| s.trim_matches(['.', '_', '-', ' ']).to_string()).unwrap_or_default();
    let ext = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if PLAIN.contains(&ext.as_str()) {
        let events = std::fs::read(p).map(|b| parse(&text_of(&b))).unwrap_or_default();
        return if events.is_empty() { vec![] } else { vec![Track { id, name: file, lang, codec: ext, events, ..Default::default() }] };
    }
    let mut v = super::sesion::sub_file(&p.to_string_lossy());
    for (i, t) in v.iter_mut().enumerate() {
        t.id = id + i as i32;
        t.name = if t.name.is_empty() { file.clone() } else { format!("{} · {file}", t.name) };
        if t.lang.is_empty() {
            t.lang = lang.clone();
        }
    }
    v
}
/// Los que acompañan al video: mismo nombre, en su carpeta o en «Subs».
pub fn beside(video: &str) -> Vec<Track> {
    let v = Path::new(video);
    let (Some(d), Some(stem)) = (v.parent(), v.file_stem().map(|s| s.to_string_lossy().into_owned())) else { return vec![] };
    let mut o = vec![];
    for d in [d.to_path_buf(), d.join("Subs"), d.join("subs")].iter().take(2) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            // «clip1» no se queda con «clip10.srt»
            let mine = p.file_stem().and_then(|n| n.to_string_lossy().strip_prefix(&stem).map(|r| !r.starts_with(|c: char| c.is_alphanumeric())));
            // el «.sub» que acompaña a un «.idx» ya va con él
            let twin = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sub")) && p.with_extension("idx").exists();
            if is_sub(&p) && mine == Some(true) && !twin {
                o.extend(load(&p, 1000 + o.len() as i32, &stem));
            }
        }
    }
    o
}
/// La que conviene mostrar sola: español, luego inglés, luego la que el archivo marca o acompaña al video.
pub fn best(t: &[Track]) -> Option<i32> {
    let rank = |t: &Track| {
        let (l, n) = (t.lang.to_lowercase(), t.name.to_lowercase());
        let forced = (n.contains("forz") || n.contains("forced")) as i32;
        if l.starts_with("es") || l.starts_with("spa") || n.contains("espa") {
            Some(forced)
        } else if l.starts_with("en") {
            Some(4 + forced)
        } else {
            (t.id >= 1000 || t.def).then_some(8 + forced)
        }
    };
    t.iter().filter_map(|t| Some((rank(t)?, t.id))).min_by_key(|x| x.0).map(|x| x.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn txt(e: &Event) -> String {
        match &e.kind {
            Kind::Text(t) => t.iter().map(|t| t.text.as_str()).collect(),
            _ => String::new(),
        }
    }
    #[test]
    fn formatos() {
        let s = parse("1\r\n00:00:01,500 --> 00:00:03,000\r\n<i>Hola</i>, ¿qué tal?\r\nBien\r\n\r\n2\r\n00:01:00,000 --> 00:01:02,000\r\n{\\an8}Arriba &amp; 3 < 4\r\n");
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].start, s[0].end), (1.5, 3.0));
        assert_eq!(s[0].kind, Kind::Text(vec![Span { text: "Hola".into(), it: true, ..Default::default() }, Span { text: ", ¿qué tal?\nBien".into(), ..Default::default() }]));
        assert_eq!((txt(&s[1]).as_str(), s[1].place.an, s[1].start), ("Arriba & 3 < 4", 8, 60.0));
        let v = parse("WEBVTT\n\nNOTE x\n\n01:02.000 --> 01:03.500 line:0\n<c.y>Uno</c>\n");
        assert_eq!((v[0].start, txt(&v[0]).as_str()), (62.0, "Uno"));
        let a = parse("[Script Info]\n[Events]\nFormat: x\nDialogue: 0,0:00:02.00,0:00:04.50,Default,,0,0,0,,{\\b1}Hola{\\b0}, coma\\Ndos{\\p1}m 0 0{\\p0}\n");
        assert_eq!((a[0].end, txt(&a[0]).as_str()), (4.5, "Hola, coma\ndos"));
        assert_eq!(txt(&Event { kind: Kind::Text(from_ass("0,0,Default,,0,0,0,,a, b\\Nc", None).0), ..s[0].clone() }), "a, b\nc");
        assert_eq!(text_of(b"ma\xf1ana \x93s\xed\x94"), "mañana “sí”");
        assert!(parse("1\n00:00:01,000 --> \n\n<").is_empty());
        for x in ["{\\", "<", "{\\an}", "<b", "\\", "é<é>", "{\\p}"] {
            styled(x, None);
        }
    }
    #[test]
    fn imagen_dura_hasta_la_siguiente_y_no_se_repite() {
        let mut t = Track::default();
        let e = |s, k| Event { start: s, end: 1e9, place: Place::default(), kind: k };
        t.push(e(1.0, Kind::Image(Arc::new(vec![1]), [0; 6])));
        t.push(Event { end: 2.0, ..e(2.0, Kind::Clear) });
        t.push(e(1.0, Kind::Image(Arc::new(vec![1]), [0; 6])));
        assert_eq!((t.events.len(), t.at(1.5).count(), t.at(2.5).count()), (2, 1, 0));
    }
    #[test]
    fn estilos_de_ass() {
        let h = "[Script Info]\nPlayResX: 1280\nPlayResY: 720\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,72,&H0000FFFF,&H0,&H00112233,&H0,-1,0,0,0,100,100,0,0,1,3.6,0,8,10,10,36,1\n[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(640,180)\\c&HFF0000&}Azul{\\r} y {\\fs36\\fnTahoma}chica\n";
        let e = &parse(h)[0];
        let Kind::Text(t) = &e.kind else { panic!() };
        assert_eq!((e.place.an, e.place.pos, e.place.margin), (8, Some((0.5, 0.25)), 0.05));
        assert_eq!(e.place.edge, Some((0x332211, 0.005)));
        assert_eq!((t[0].text.as_str(), t[0].col, t[0].size, t[0].bo), ("Azul", Some(0x0000ff), Some(0.1), true));
        assert_eq!((t[1].text.as_str(), t[1].col), (" y ", Some(0xffff00)));
        assert_eq!((t[2].text.as_str(), t[2].size, t[2].font.as_deref()), ("chica", Some(0.05), Some("Tahoma")));
        let (f, _) = styled("<font color=\"#ff8800\">a</font>b", None);
        assert_eq!((f[0].col, f[1].col), (Some(0xff8800), None));
    }
    #[test]
    fn imagen_comprimida() {
        let b: Vec<u8> = (0..70000u32).flat_map(|i| (i / 9000).to_le_bytes()).collect();
        assert_eq!(unpack(&pack(&b)), b);
        assert!(pack(&b).len() < 100);
    }
}
