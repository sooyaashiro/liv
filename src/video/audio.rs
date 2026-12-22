//! Salida de sonido (WASAPI compartido, por eventos). Su reloj manda sobre la imagen.
use super::sesion::{Session, St};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{Ordering::Relaxed, *},
        Arc, Condvar, Mutex,
    },
    time::Duration,
};
use windows::{
    core::*,
    Win32::{Media::Audio::*, System::Com::*, System::Threading::*},
};

pub struct Ctl {
    pub cur: Option<Arc<Session>>,
    pub on: bool,
    /// cambia con cada salto o video nuevo
    pub epoch: u32,
    /// desde qué instante del video hay que sonar (lo anterior se tira)
    pub from: f64,
    pub speed: f64,
    pub fx: Fx,
}
/// Mejoras del sonido.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Fx {
    /// decibelios por octava, de 31 Hz a 16 kHz
    pub eq: [f32; 10],
    /// realzar las voces
    pub voice: bool,
    /// modo noche: sin sobresaltos
    pub night: bool,
    /// igualar el volumen entre escenas y videos
    pub level: bool,
}
impl Default for Ctl {
    fn default() -> Ctl {
        Ctl { cur: None, on: false, epoch: 0, from: 0.0, speed: 1.0, fx: Fx::default() }
    }
}
#[derive(Default)]
pub struct Audio {
    pub ctl: Mutex<Ctl>,
    pub vol: AtomicU32,
    /// (época, instante del equipo, instante del video que suena)
    pub now: Mutex<Option<(u32, f64, f64)>>,
    /// salida elegida (vacío: la que use Windows) y aviso de que cambió
    pub device: Mutex<String>,
    pub moved: AtomicBool,
    /// despierta al hilo cuando hay algo que tocar
    pub go: Condvar,
    fmt: Mutex<Option<(usize, usize)>>,
    cv: Condvar,
}

/// Cambia la velocidad sin cambiar el tono: solapa trozos eligiendo dónde encajan mejor (WSOLA).
pub struct Stretch {
    ch: usize,
    seq: usize,
    lap: usize,
    look: usize,
    tail: Vec<f32>,
    out: VecDeque<f32>,
    frac: f64,
}
impl Stretch {
    pub fn new(rate: usize, ch: usize) -> Stretch {
        Stretch { ch, seq: rate * 42 / 1000, lap: rate / 100, look: rate * 14 / 1000, tail: vec![], out: VecDeque::new(), frac: 0.0 }
    }
    pub fn clear(&mut self) {
        self.tail.clear();
        self.out.clear();
        self.frac = 0.0;
    }
    /// Muestras que salieron del anillo y aún no suenan.
    fn waiting(&self) -> usize {
        self.out.len() / self.ch
    }
    /// Llena `out` con `n` muestras gastando `ring`; devuelve (escritas, gastadas).
    pub fn pull(&mut self, ring: &mut VecDeque<f32>, end: bool, speed: f64, out: &mut [f32]) -> (usize, usize) {
        let ch = self.ch;
        let mut used = 0;
        while self.out.len() < out.len() {
            let need = self.seq + self.look;
            let step = (self.seq - self.lap) as f64 * speed + self.frac;
            if ring.len() < need.max(step as usize) * ch {
                if end && !ring.is_empty() {
                    used += ring.len() / ch;
                    self.out.extend(ring.drain(..));
                }
                break;
            }
            let r = ring.make_contiguous();
            let mut at = 0;
            if self.tail.is_empty() {
                self.tail = r[..self.lap * ch].to_vec();
            } else {
                let mut best = f32::MIN;
                for o in (0..self.look).step_by(2) {
                    let (mut c, mut e) = (0f32, 1e-6f32);
                    for k in (0..self.lap).step_by(4) {
                        let (a, b) = (self.tail[k * ch], r[(o + k) * ch]);
                        c += a * b;
                        e += b * b;
                    }
                    let c = c / e.sqrt();
                    if c > best {
                        (best, at) = (c, o);
                    }
                }
            }
            let b = &r[at * ch..];
            for k in 0..self.lap {
                let w = k as f32 / self.lap as f32;
                for c in 0..ch {
                    self.out.push_back(self.tail[k * ch + c] * (1.0 - w) + b[k * ch + c] * w);
                }
            }
            self.out.extend(&b[self.lap * ch..(self.seq - self.lap) * ch]);
            self.tail.copy_from_slice(&b[(self.seq - self.lap) * ch..self.seq * ch]);
            self.frac = step.fract();
            used += step as usize;
            ring.drain(..step as usize * ch);
        }
        let n = self.out.len().min(out.len()) / ch;
        for (o, x) in out.iter_mut().zip(self.out.drain(..n * ch)) {
            *o = x;
        }
        (n, used)
    }
}

/// Filtros en cadena, compresor, nivelador y freno final.
struct Chain {
    rate: f32,
    fx: Fx,
    k: Vec<[f32; 5]>,
    z: Vec<Vec<[f32; 2]>>,
    env: f32,
    loud: f32,
    gain: f32,
    lim: f32,
}
impl Chain {
    fn new(rate: usize, ch: usize) -> Chain {
        Chain { rate: rate as f32, fx: Fx::default(), k: vec![], z: vec![vec![]; ch], env: 0.0, loud: 0.02, gain: 1.0, lim: 1.0 }
    }
    fn set(&mut self, fx: Fx) {
        if fx == self.fx {
            return;
        }
        self.fx = fx;
        self.k.clear();
        // campana de `db` en `f`, con el ancho en octavas
        let bell = |f: f32, db: f32, oct: f32| {
            let w = std::f32::consts::TAU * f.min(self.rate * 0.45) / self.rate;
            let a = 10f32.powf(db / 40.0);
            let al = w.sin() * (std::f32::consts::LN_2 / 2.0 * oct * w / w.sin()).sinh();
            let a0 = 1.0 + al / a;
            [(1.0 + al * a) / a0, -2.0 * w.cos() / a0, (1.0 - al * a) / a0, -2.0 * w.cos() / a0, (1.0 - al / a) / a0]
        };
        for (i, g) in fx.eq.iter().enumerate().filter(|g| g.1.abs() > 0.05) {
            self.k.push(bell(31.25 * (1 << i) as f32, *g, 1.0));
        }
        if fx.voice {
            // fuera el retumbar por debajo de 90 Hz
            let w = std::f32::consts::TAU * 90.0 / self.rate;
            let (c, al) = (w.cos(), w.sin() / 2.0 * std::f32::consts::SQRT_2);
            let a0 = 1.0 + al;
            self.k.push([(1.0 + c) / 2.0 / a0, -(1.0 + c) / a0, (1.0 + c) / 2.0 / a0, -2.0 * c / a0, (1.0 - al) / a0]);
            self.k.push(bell(2500.0, 5.0, 1.6));
        }
        let n = self.k.len();
        self.z.iter_mut().for_each(|z| z.resize(n, [0.0; 2]));
    }
    /// Un instante de sonido, con todos sus canales; `vol` ya incluido.
    fn run(&mut self, f: &mut [f32], vol: f32) {
        for (x, z) in f.iter_mut().zip(&mut self.z) {
            for (k, z) in self.k.iter().zip(z) {
                let y = k[0] * *x + z[0];
                z[0] = k[1] * *x - k[3] * y + z[1];
                z[1] = k[2] * *x - k[4] * y;
                *x = y;
            }
        }
        let mut g = vol;
        let top = |f: &[f32]| f.iter().fold(0f32, |a, x| a.max(x.abs()));
        if self.fx.night {
            // por encima de -24 dB, 6 a 1
            let p = top(f);
            self.env += (p - self.env) * 1.0 / (self.rate * if p > self.env { 0.015 } else { 0.3 });
            g *= 3.0 * if self.env > 0.06 { (self.env / 0.06).powf(1.0 / 6.0 - 1.0) } else { 1.0 };
        }
        if self.fx.level {
            let p = f.iter().map(|x| x * x).sum::<f32>() / f.len() as f32;
            if p > 1e-7 {
                // los silencios no cuentan, o subiría el ruido de fondo
                self.loud += (p - self.loud) / (self.rate * if p > self.loud { 0.6 } else { 3.0 });
            }
            let want = (0.13 / self.loud.sqrt().max(1e-4)).clamp(0.35, 6.0);
            self.gain += (want - self.gain) / (self.rate * 0.25);
            g *= self.gain;
        }
        f.iter_mut().for_each(|x| *x *= g);
        // freno: baja al instante y se recupera despacio
        let p = top(f) * self.lim;
        if p > 0.97 {
            self.lim *= 0.97 / p;
        } else if self.lim < 1.0 {
            self.lim = (self.lim + 1.0 / (self.rate * 0.12)).min(1.0);
        }
        if self.lim < 1.0 {
            f.iter_mut().for_each(|x| *x *= self.lim);
        }
    }
}

fn own(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

impl Audio {
    pub fn start() -> Arc<Audio> {
        let a = Arc::new(Audio::default());
        a.vol.store(1f32.to_bits(), Relaxed);
        let t = a.clone();
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let f = Self::endpoint("").and_then(|d| Self::mix(&d.0)).map(|f| (f.0, f.1));
            *t.fmt.lock().unwrap() = Some(f.unwrap_or((48000, 2)));
            t.cv.notify_all();
            loop {
                // sin nada que tocar no se tiene despierta la tarjeta de sonido
                drop(t.go.wait_while(t.ctl.lock().unwrap(), |c| c.cur.is_none()).unwrap());
                // vuelve cuando se desconecta el altavoz o se elige otro: se abre el nuevo
                let r = t.run();
                *t.now.lock().unwrap() = None;
                if r.is_err() {
                    for _ in 0..50 {
                        t.silent();
                    }
                }
            }
        });
        a
    }
    /// Sin altavoz: gasta el sonido a su ritmo para que el video no se atasque.
    fn silent(&self) {
        std::thread::sleep(Duration::from_millis(10));
        let (cur, on, speed) = {
            let c = self.ctl.lock().unwrap();
            (c.cur.clone(), c.on, c.speed)
        };
        let (rate, ch) = self.format();
        if let (Some(s), true) = (cur, on) {
            let mut st = s.lock();
            let n = ((rate as f64 * 0.0105 * speed) as usize * ch).min(st.ring.len());
            st.ring.drain(..n);
            st.ring_pts += (n / ch) as f64 / rate as f64;
            s.poke();
        }
    }
    /// (muestras por segundo, canales)
    pub fn format(&self) -> (usize, usize) {
        let mut f = self.fmt.lock().unwrap();
        while f.is_none() {
            f = self.cv.wait(f).unwrap();
        }
        f.unwrap()
    }

    /// La salida pedida, o la de Windows si no está; con su identificador.
    unsafe fn endpoint(want: &str) -> Result<(IMMDevice, String)> {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let there = |d: &IMMDevice| d.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE);
        let d = match en.GetDevice(&HSTRING::from(want)) {
            Ok(d) if !want.is_empty() && there(&d) => d,
            _ => en.GetDefaultAudioEndpoint(eRender, eConsole)?,
        };
        let id = own(d.GetId()?);
        Ok((d, id))
    }
    unsafe fn mix(d: &IMMDevice) -> Result<(usize, usize)> {
        let c: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        let f = c.GetMixFormat()?;
        let r = ((*f).nSamplesPerSec as usize, (*f).nChannels as usize);
        CoTaskMemFree(Some(f as _));
        Ok(r)
    }
    /// Salidas disponibles: (identificador, nombre).
    pub fn devices() -> Vec<(String, String)> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let list = || -> Result<Vec<(String, String)>> {
                let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                let l = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
                let mut v = vec![];
                for i in 0..l.GetCount()? {
                    let d = l.Item(i)?;
                    let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName)?.to_string();
                    v.push((own(d.GetId()?), name));
                }
                Ok(v)
            };
            list().unwrap_or_default()
        }
    }

    unsafe fn run(&self) -> Result<()> {
        self.moved.store(false, Relaxed);
        let pick = self.device.lock().unwrap().clone();
        let (dev, id) = Self::endpoint(&pick)?;
        let c: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let f = c.GetMixFormat()?;
        let (rate, ch) = self.format();
        let mut flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
        let mine = WAVEFORMATEX { wFormatTag: 3, nChannels: ch as u16, nSamplesPerSec: rate as u32, nAvgBytesPerSec: (rate * ch * 4) as u32, nBlockAlign: (ch * 4) as u16, wBitsPerSample: 32, cbSize: 0 };
        let same = (*f).nSamplesPerSec as usize == rate && (*f).nChannels as usize == ch;
        if !same {
            // otro altavoz con otro formato: que convierta Windows y nada más se entere
            flags |= AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        }
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 200_000, 0, if same { f } else { &mine }, None)?;
        CoTaskMemFree(Some(f as _));
        let ev = CreateEventW(None, false, false, None)?;
        c.SetEventHandle(ev)?;
        let r: IAudioRenderClient = c.GetService()?;
        let clock: IAudioClock = c.GetService()?;
        let freq = clock.GetFrequency()? as f64;
        let cap = c.GetBufferSize()?;
        let mut task = 0;
        let _ = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task);
        // muestras escritas, dónde empezó el tramo seguido y a qué instante del video llega lo escrito
        let (mut written, mut run, mut epoch, mut gain) = (0u64, None::<(u64, f64)>, 0, 0f32);
        let mut st = Stretch::new(rate, ch);
        let mut fx = Chain::new(rate, ch);
        let (mut ticks, mut idle) = (0u32, 0u32);
        c.Start()?;
        loop {
            if WaitForSingleObject(ev, 500).0 != 0 {
                c.GetCurrentPadding()?; // si el altavoz ya no está, falla aquí
                return Err(Error::empty());
            }
            ticks += 1;
            if self.moved.load(Relaxed) || (ticks % 100 == 0 && Self::endpoint(&pick).is_ok_and(|d| d.1 != id)) {
                return Ok(());
            }
            let n = cap.saturating_sub(c.GetCurrentPadding()?) as usize;
            if n == 0 {
                continue;
            }
            let (cur, on, ep, from, speed, g) = {
                let c = self.ctl.lock().unwrap();
                (c.cur.clone(), c.on, c.epoch, c.from, c.speed, c.fx)
            };
            idle = if cur.is_some() { 0 } else { idle + 1 };
            if idle > 300 {
                return Ok(());
            }
            let fresh = ep != epoch;
            if fresh {
                (epoch, run) = (ep, None);
                st.clear();
            }
            fx.set(g);
            let out = std::slice::from_raw_parts_mut(r.GetBuffer(n as u32)? as *mut f32, n * ch);
            let mut got = 0;
            if let (Some(s), true) = (&cur, on) {
                let mut l = s.lock();
                let q: &mut St = &mut l;
                if fresh && q.ring_pts < from - 0.005 {
                    let k = (((from - q.ring_pts) * rate as f64) as usize * ch).min(q.ring.len());
                    q.ring.drain(..k);
                    q.ring_pts += (k / ch) as f64 / rate as f64;
                }
                if (speed - 1.0).abs() < 1e-3 && st.waiting() == 0 {
                    got = (q.ring.len() / ch).min(n);
                    for (o, x) in out.iter_mut().zip(q.ring.drain(..got * ch)) {
                        *o = x;
                    }
                    q.ring_pts += got as f64 / rate as f64;
                    st.clear();
                } else {
                    let (a, used) = st.pull(&mut q.ring, q.aeof, speed, out);
                    got = a;
                    q.ring_pts += used as f64 / rate as f64;
                }
                if got > 0 {
                    run = Some((run.map_or(written, |r| r.0), q.ring_pts - st.waiting() as f64 / rate as f64 * speed));
                    s.poke();
                }
            }
            let vol = f32::from_bits(self.vol.load(Relaxed));
            for f in out[..got * ch].chunks_mut(ch) {
                gain += (vol - gain) * 0.004; // sin chasquidos al empezar ni al mover el volumen
                fx.run(f, gain);
            }
            out[got * ch..].fill(0.0);
            r.ReleaseBuffer(n as u32, 0)?;
            written += got as u64;
            let (mut pos, mut q) = (0, 0);
            if let (Some((from, end)), Ok(())) = (run, clock.GetPosition(&mut pos, Some(&mut q))) {
                let played = pos as f64 / freq * rate as f64;
                if played > from as f64 {
                    *self.now.lock().unwrap() = Some((epoch, q as f64 / 1e7, end - (written as f64 - played) / rate as f64 * speed));
                }
            }
            if got < n {
                written += (n - got) as u64;
                (run, gain) = (None, 0.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tone(f: f32, n: usize) -> VecDeque<f32> {
        (0..n).flat_map(|i| [(i as f32 * f * std::f32::consts::TAU / 48000.0).sin() * 0.5; 2]).collect()
    }
    /// cruces por cero ascendentes por segundo
    fn pitch(v: &[f32]) -> f32 {
        let m: Vec<f32> = v.iter().step_by(2).copied().collect();
        m.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32 / m.len() as f32 * 48000.0
    }
    #[test]
    fn velocidad_sin_cambiar_el_tono() {
        for sp in [0.5, 0.75, 1.25, 1.5, 2.0, 4.0] {
            let mut s = Stretch::new(48000, 2);
            let (mut ring, mut out, mut used) = (tone(440.0, 48000 * 4), vec![], 0);
            loop {
                let mut b = vec![0.0; 960];
                let (n, u) = s.pull(&mut ring, false, sp, &mut b);
                used += u;
                out.extend(&b[..n * 2]);
                if n < 480 {
                    break;
                }
            }
            let ratio = used as f64 / (out.len() / 2 + s.waiting()) as f64;
            assert!((ratio / sp - 1.0).abs() < 0.01, "{sp}: {ratio}");
            assert!((pitch(&out) - 440.0).abs() < 6.0, "{sp}: tono {}", pitch(&out));
            // sin saltos bruscos entre muestras: serían chasquidos
            let jump = out.chunks(2).collect::<Vec<_>>().windows(2).map(|w| (w[1][0] - w[0][0]).abs()).fold(0.0, f32::max);
            assert!(jump < 0.06, "{sp}: salto {jump}");
        }
    }
    /// nivel, en dB, al que sale un tono de `f` Hz y amplitud `a` con esos efectos
    fn level(f: f32, a: f32, fx: Fx, vol: f32) -> f32 {
        let mut e = Chain::new(48000, 2);
        e.set(fx);
        let mut v: Vec<f32> = tone(f, 48000 * 8).into_iter().map(|x| x * 2.0 * a).collect();
        v.chunks_mut(2).for_each(|c| e.run(c, vol));
        assert!(v.iter().all(|x| x.abs() <= 0.971));
        20.0 * (v[48000 * 14..].iter().fold(0f32, |a, x| a.max(x.abs())) / a).log10()
    }
    #[test]
    fn efectos() {
        let no = Fx::default();
        let mut eq = [0.0; 10];
        eq[5] = 6.0;
        assert!(level(1000.0, 0.3, no, 1.0).abs() < 0.01);
        assert!((level(1000.0, 0.1, Fx { eq, ..no }, 1.0) - 6.0).abs() < 0.2);
        // 7900 y no 8000: a un sexto de la frecuencia de muestreo ninguna muestra cae en la cresta
        assert!(level(7900.0, 0.1, Fx { eq, ..no }, 1.0).abs() < 0.4);
        let voice = Fx { voice: true, ..no };
        assert!(level(30.0, 0.1, voice, 1.0) < -15.0 && level(2500.0, 0.1, voice, 1.0) > 4.0);
        // de noche, lo fuerte y lo flojo se acercan
        let n = Fx { night: true, ..no };
        assert!(level(500.0, 0.02, n, 1.0) - level(500.0, 0.9, n, 1.0) > 15.0);
        // nivelado, dos volúmenes muy distintos acaban casi iguales
        let l = Fx { level: true, ..no };
        let d = |a: f32| 20.0 * a.log10() + level(500.0, a, l, 1.0);
        assert!((d(0.05) - d(0.4)).abs() < 2.0, "{} {}", d(0.05), d(0.4));
        // al 200 % nunca se pasa del máximo (lo comprueba `level`)
        level(500.0, 0.9, no, 8.0);
    }
}
