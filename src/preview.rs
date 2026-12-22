//! Cuadros sueltos bajo demanda: al pasar por un video en la galería o por la barra de tiempo.
use crate::video::Grabber;
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

enum Msg {
    Get(String, f64, bool),
    Close(Sender<()>),
}

pub struct Preview {
    tx: Sender<Msg>,
    rx: Receiver<(String, ColorImage)>,
    last: Option<(String, i64)>,
    tex: Option<(String, TextureHandle)>,
}

impl Preview {
    pub fn new(ctx: &Context) -> Preview {
        let (tx, qrx) = channel::<Msg>();
        let (otx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut g: Option<Grabber> = None;
            let mut idle = 0;
            loop {
                let mut m = match qrx.recv_timeout(Duration::from_secs(4)) {
                    Ok(m) => m,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        g.as_mut().map(|g| g.close()); // no retener el archivo
                        idle += 1;
                        if idle > 4 {
                            g = None;
                        }
                        continue;
                    }
                    Err(_) => return,
                };
                idle = 0;
                // sólo interesa la última petición
                while let Ok(n) = qrx.try_recv() {
                    if let Msg::Close(a) = &m {
                        g.as_mut().map(|g| g.close());
                        let _ = a.send(());
                    }
                    m = n;
                }
                match m {
                    Msg::Close(a) => {
                        g.as_mut().map(|g| g.close());
                        let _ = a.send(());
                    }
                    Msg::Get(p, t, frac) => {
                        if g.is_none() {
                            g = Grabber::new(4).ok();
                        }
                        if let Some(f) = g.as_mut().and_then(|g| g.grab(&p, t, frac, 420)) {
                            let _ = otx.send((p, f.img));
                            ctx.request_repaint();
                        }
                    }
                }
            }
        });
        Preview { tx, rx, last: None, tex: None }
    }

    /// Pide el cuadro en `t` (segundos, o fracción) y devuelve el más reciente de ese archivo.
    pub fn frame(&mut self, ctx: &Context, path: &str, t: f64, frac: bool) -> Option<TextureHandle> {
        let k = if frac { (t * 1000.0) as i64 } else { (t * 10.0) as i64 };
        if self.last.as_ref().map_or(true, |l| l.0 != path || l.1 != k) {
            self.last = Some((path.into(), k));
            let _ = self.tx.send(Msg::Get(path.into(), t, frac));
        }
        while let Ok((p, i)) = self.rx.try_recv() {
            self.tex = Some((p, ctx.load_texture("previa", i, TextureOptions::LINEAR)));
        }
        self.tex.as_ref().filter(|x| x.0 == path).map(|x| x.1.clone())
    }

    /// Suelta el archivo abierto (antes de borrarlo).
    pub fn release(&mut self) {
        self.last = None;
        let (a, b) = channel();
        let _ = self.tx.send(Msg::Close(a));
        let _ = b.recv_timeout(Duration::from_millis(600));
    }
}
