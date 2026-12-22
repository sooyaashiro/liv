//! Direct3D 11: dispositivo, texturas de los cuadros y dibujo.
use super::sesion::{ff_device, ff_ffree, Raw};
use std::{
    ffi::c_void,
    sync::{Arc, Mutex},
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::Common::*},
    },
};

pub struct Ff(pub *mut c_void);
unsafe impl Send for Ff {}
unsafe impl Sync for Ff {}

pub struct Gpu {
    pub dev: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub ff: Ff,
}
type Tex = (ID3D11Texture2D, ID3D11Texture2D, [ID3D11ShaderResourceView; 2], (i32, i32, i32, i32));
pub type Pool = Arc<Mutex<Vec<Tex>>>;

#[derive(Clone)]
pub struct Frame {
    pub pts: f64,
    pub dur: f64,
    /// 0 entero, 1 campo superior, 2 inferior
    pub field: u8,
    pic: Arc<Pic>,
}
impl Frame {
    pub fn size(&self) -> (i32, i32) {
        self.pic.size
    }
}
struct Pic {
    srv: [ID3D11ShaderResourceView; 2],
    size: (i32, i32),
    tex: (u32, u32),
    kind: Kind,
    av: *mut c_void,
    back: Option<(Pool, Tex)>,
}
unsafe impl Send for Pic {}
unsafe impl Sync for Pic {}
#[derive(Clone, Copy)]
struct Kind {
    ten: bool,
    space: i32,
    full: bool,
    trc: i32,
    prim: i32,
    /// color a tamaño completo, sin submuestrear (GIF, capturas de pantalla)
    wide: bool,
    /// luz máxima, en nits (0: no consta)
    peak: f32,
}
impl Drop for Pic {
    fn drop(&mut self) {
        if !self.av.is_null() {
            unsafe { ff_ffree(self.av) }
        }
        if let Some((p, t)) = self.back.take() {
            p.lock().unwrap().push(t);
        }
    }
}

impl Gpu {
    pub fn new() -> Result<Arc<Gpu>> {
        unsafe {
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )?;
            let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
            let _ = ctx.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            let ff = Ff(ff_device(dev.as_raw()));
            Ok(Arc::new(Gpu { dev, ctx, ff }))
        }
    }

    fn view(&self, t: &ID3D11Texture2D, f: DXGI_FORMAT, slice: Option<u32>) -> Result<ID3D11ShaderResourceView> {
        let mut d = D3D11_SHADER_RESOURCE_VIEW_DESC { Format: f, ..Default::default() };
        if let Some(s) = slice {
            d.ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2DARRAY;
            d.Anonymous.Texture2DArray = D3D11_TEX2D_ARRAY_SRV { MostDetailedMip: 0, MipLevels: 1, FirstArraySlice: s, ArraySize: 1 };
        } else {
            d.ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D;
            d.Anonymous.Texture2D = D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 };
        }
        let mut v = None;
        unsafe { self.dev.CreateShaderResourceView(t, Some(&d), Some(&mut v))? };
        Ok(v.unwrap())
    }

    pub fn frame(&self, r: Raw, pool: &Pool) -> Frame {
        let ten = r.ten != 0;
        let fm = if ten { [DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM] } else { [DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM] };
        let kind = Kind { ten, space: r.space, full: r.full != 0, trc: r.trc, prim: r.prim, wide: r.wide != 0, peak: r.peak };
        unsafe {
            if !r.tex.is_null() {
                let t = ID3D11Texture2D::from_raw_borrowed(&r.tex).unwrap();
                let mut d = D3D11_TEXTURE2D_DESC::default();
                t.GetDesc(&mut d);
                let srv = [0, 1].map(|i| self.view(t, fm[i], Some(r.idx as u32)).expect("vista del cuadro"));
                return Frame { pts: r.pts, dur: r.dur, field: 0, pic: Arc::new(Pic { srv, size: (r.w, r.h), tex: (d.Width, d.Height), kind, av: r.av, back: None }) };
            }
            let (cw, ch) = if r.wide != 0 { (r.w, r.h) } else { ((r.w + 1) / 2, (r.h + 1) / 2) };
            let mut p = pool.lock().unwrap();
            p.retain(|t| t.3 == (r.w, r.h, r.ten, r.wide));
            let t = p.pop().unwrap_or_else(|| {
                let mk = |w: i32, h: i32, f| {
                    let d = D3D11_TEXTURE2D_DESC {
                        Width: w as u32,
                        Height: h as u32,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: f,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                        ..Default::default()
                    };
                    let mut t = None;
                    self.dev.CreateTexture2D(&d, None, Some(&mut t)).expect("textura");
                    t.unwrap()
                };
                let (a, b): (ID3D11Texture2D, ID3D11Texture2D) = (mk(r.w, r.h, fm[0]), mk(cw, ch, fm[1]));
                let s = [self.view(&a, fm[0], None).unwrap(), self.view(&b, fm[1], None).unwrap()];
                (a, b, s, (r.w, r.h, r.ten, r.wide))
            });
            drop(p);
            self.ctx.UpdateSubresource(&t.0, 0, None, r.d0 as _, r.s0 as u32, 0);
            self.ctx.UpdateSubresource(&t.1, 0, None, r.d1 as _, r.s1 as u32, 0);
            ff_ffree(r.av);
            let pic = Pic { srv: t.2.clone(), size: (r.w, r.h), tex: (r.w as u32, r.h as u32), kind, av: std::ptr::null_mut(), back: Some((pool.clone(), t)) };
            Frame { pts: r.pts, dur: r.dur, field: 0, pic: Arc::new(pic) }
        }
    }
}

#[repr(C)]
#[derive(Default)]
struct K {
    rect: [f32; 4],
    tex: [f32; 4],
    m: [[f32; 4]; 3],
    mode: [f32; 4],
    adj: [f32; 4],
    fld: [f32; 4],
    ext: [f32; 4],
    hue: [f32; 4],
    lut: [[f32; 4]; 16],
}

/// Filas YUV->RGB con el desplazamiento incluido.
fn matrix(k: Kind, h: i32) -> [[f32; 4]; 3] {
    let (kr, kb) = match k.space {
        9 | 10 => (0.2627, 0.0593),
        5 | 6 => (0.299, 0.114),
        1 => (0.2126, 0.0722),
        // sin indicar: los de definición estándar usan BT.601
        _ if h < 720 => (0.299, 0.114),
        _ => (0.2126, 0.0722),
    };
    let kg = 1.0 - kr - kb;
    // P010 guarda los 10 bits arriba de 16
    let (unit, top) = if k.ten { (64.0 / 65535.0, 1023.0) } else { (1.0 / 255.0, 255.0) };
    let q = (top + 1.0) / 256.0;
    let (yo, ys, cs) = if k.full { (0.0, 1.0 / (top * unit), 1.0 / (top * unit)) } else { (16.0 * q * unit, 1.0 / (219.0 * q * unit), 1.0 / (224.0 * q * unit)) };
    let co = 128.0 * q * unit;
    let (rv, bu) = (2.0 * (1.0 - kr) * cs, 2.0 * (1.0 - kb) * cs);
    let (gu, gv) = (-bu * kb / kg, -rv * kr / kg);
    [(0.0, rv), (gu, gv), (bu, 0.0)].map(|(u, v)| [ys as f32, u as f32, v as f32, (-yo * ys - co * (u + v)) as f32])
}

/// Núcleo circular de Lanczos: (alcance, pesos).
fn kernel(radius: f64, blur: f64) -> (f32, [[f32; 4]; 16]) {
    use std::f64::consts::PI;
    let j1 = |x: f64| (0..256).map(|i| (i as f64 + 0.5) / 256.0 * PI).map(|t| (t - x * t.sin()).cos()).sum::<f64>() / 256.0;
    let jinc = |x: f64| if x < 1e-6 { 1.0 } else { 2.0 * j1(PI * x) / (PI * x) };
    let mut l = [[0.0; 4]; 16];
    for i in 0..64 {
        let x = i as f64 / 63.0 * radius;
        l[i / 4][i % 4] = (jinc(x) * jinc(x * 1.2196698912665045 / radius)) as f32;
    }
    ((radius * blur) as f32, l)
}

/// Cómo se ve el video.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    /// centro y medio tamaño, en coordenadas de pantalla (-1 a 1)
    pub rect: [f32; 4],
    pub rot: i32,
    /// brillo, contraste, saturación y gamma
    pub adj: [f32; 4],
    /// giro del tono, en radianes
    pub hue: f32,
    pub deint: bool,
    /// 0 eficiente a 3 máxima
    pub quality: u8,
    pub deband: bool,
    /// compresión de luces del HDR: 0 propia, 1 BT.2390, 2 spline, 3 mobius, 4 hable
    pub tone: u8,
    /// nitidez, 0 a 100
    pub sharp: f32,
}

struct Target {
    tex: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    srv: ID3D11ShaderResourceView,
    size: (u32, u32),
}

/// Pinta cuadros en una textura propia, del tamaño que se pida.
pub struct Canvas {
    pub gpu: Arc<Gpu>,
    sh: (ID3D11VertexShader, [ID3D11PixelShader; 2]),
    cb: ID3D11Buffer,
    samp: ID3D11SamplerState,
    ras: ID3D11RasterizerState,
    luts: [(f32, [[f32; 4]; 16]); 2],
    /// paso intermedio de la nitidez
    mid: Option<Target>,
}

impl Canvas {
    pub fn new(gpu: Arc<Gpu>) -> Result<Canvas> {
        unsafe {
            let (mut a, mut b, mut n) = (None, None, None);
            gpu.dev.CreateVertexShader(include_bytes!("sombras/vs.cso"), None, Some(&mut a))?;
            gpu.dev.CreatePixelShader(include_bytes!("sombras/ps.cso"), None, Some(&mut b))?;
            gpu.dev.CreatePixelShader(include_bytes!("sombras/nitidez.cso"), None, Some(&mut n))?;
            let (mut cb, mut samp, mut ras) = (None, None, None);
            let bd = D3D11_BUFFER_DESC { ByteWidth: std::mem::size_of::<K>() as u32, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
            gpu.dev.CreateBuffer(&bd, None, Some(&mut cb))?;
            let c = D3D11_TEXTURE_ADDRESS_CLAMP;
            gpu.dev.CreateSamplerState(&D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT, AddressU: c, AddressV: c, AddressW: c, ..Default::default() }, Some(&mut samp))?;
            gpu.dev.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, ..Default::default() }, Some(&mut ras))?;
            let luts = [kernel(3.2383154841662362, 0.9812505644269356), kernel(4.24106286379607, 0.8845120932605005)];
            Ok(Canvas { gpu, sh: (a.unwrap(), [b.unwrap(), n.unwrap()]), cb: cb.unwrap(), samp: samp.unwrap(), ras: ras.unwrap(), luts, mid: None })
        }
    }
    /// El decodificador comparte el contexto: mientras se dibuja, que espere.
    pub fn lock(&self) -> Guard {
        let m: ID3D11Multithread = self.gpu.ctx.cast().unwrap();
        unsafe { m.Enter() };
        Guard(m)
    }
    pub fn target(&self, size: (u32, u32)) -> Result<ID3D11Texture2D> {
        Ok(self.make(size)?.tex)
    }
    fn make(&self, size: (u32, u32)) -> Result<Target> {
        unsafe {
            let d = D3D11_TEXTURE2D_DESC {
                Width: size.0,
                Height: size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
                ..Default::default()
            };
            let (mut t, mut v, mut s) = (None, None, None);
            self.gpu.dev.CreateTexture2D(&d, None, Some(&mut t))?;
            let t = t.unwrap();
            self.gpu.dev.CreateRenderTargetView(&t, None, Some(&mut v))?;
            self.gpu.dev.CreateShaderResourceView(&t, None, Some(&mut s))?;
            Ok(Target { tex: t, rtv: v.unwrap(), srv: s.unwrap(), size })
        }
    }
    /// Pinta `f` sobre `to` (o sólo negro).
    pub fn draw(&mut self, to: &ID3D11Texture2D, size: (u32, u32), f: Option<&Frame>, l: &Look) -> Result<()> {
        let c = self.gpu.ctx.clone();
        let mut out = None;
        unsafe { self.gpu.dev.CreateRenderTargetView(to, None, Some(&mut out))? };
        let out = out.unwrap();
        let sharp = l.sharp > 0.5;
        if sharp && self.mid.as_ref().map_or(true, |m| m.size != size) {
            self.mid = Some(self.make(size)?);
        } else if !sharp {
            self.mid = None;
        }
        let rtv = self.mid.as_ref().map_or(&out, |m| &m.rtv);
        unsafe { c.ClearRenderTargetView(rtv, &[0.0, 0.0, 0.0, 1.0]) };
        if let Some(f) = f {
            let p = &f.pic;
            let (tw, th) = (p.tex.0 as f32, p.tex.1 as f32);
            // tamaño en pantalla a lo ancho y a lo alto del video, no de la ventana
            let (mut sw, mut sh) = (l.rect[2] * size.0 as f32, l.rect[3] * size.1 as f32);
            if l.rot % 2 == 1 {
                (sw, sh) = (sh, sw);
            }
            let (reach, lut) = self.luts[(l.quality > 2) as usize];
            let cs = if p.kind.wide { 1.0 } else { 2.0 };
            let peak = if p.kind.trc == 18 { 1000.0 } else if p.kind.peak > 210.0 { p.kind.peak } else { 1000.0 };
            let k = K {
                rect: l.rect,
                tex: [p.size.0 as f32 / tw, p.size.1 as f32 / th, 1.0 / tw, 1.0 / th],
                m: matrix(p.kind, p.size.1),
                mode: [if p.kind.trc == 16 { 1.0 } else if p.kind.trc == 18 { 2.0 } else { 0.0 }, (p.kind.prim == 9) as i32 as f32, l.rot as f32, l.quality as f32],
                adj: l.adj,
                fld: [if l.deint { f.field as f32 } else { 0.0 }, 0.0, cs, cs],
                ext: [p.size.0 as f32 / sw.max(1.0), p.size.1 as f32 / sh.max(1.0), l.deband as i32 as f32, l.tone as f32],
                hue: [l.hue.cos(), l.hue.sin(), peak / 203.0, reach],
                lut,
            };
            self.pass(rtv, size, 0, &k, [Some(p.srv[0].clone()), Some(p.srv[1].clone()), None]);
        }
        if let Some(m) = &self.mid {
            let k = K { rect: [0.0, 0.0, 1.0, 1.0], adj: [0.02 + l.sharp / 100.0 * 0.18, 0.0, 0.0, 0.0], ..Default::default() };
            self.pass(&out, size, 1, &k, [None, None, Some(m.srv.clone())]);
        }
        unsafe { c.OMSetRenderTargets(None, None) };
        Ok(())
    }
    fn pass(&self, rtv: &ID3D11RenderTargetView, size: (u32, u32), ps: usize, k: &K, srv: [Option<ID3D11ShaderResourceView>; 3]) {
        let c = &self.gpu.ctx;
        unsafe {
            // Direct2D deja su propio estado puesto: se fija todo lo que se usa
            c.UpdateSubresource(&self.cb, 0, None, k as *const _ as _, 0, 0);
            c.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            c.OMSetBlendState(None, None, !0);
            c.OMSetDepthStencilState(None, 0);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: size.0 as f32, Height: size.1 as f32, MaxDepth: 1.0, ..Default::default() }]));
            c.RSSetState(&self.ras);
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            c.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.samp.clone())]));
            c.PSSetShaderResources(0, Some(&srv));
            c.VSSetShader(&self.sh.0, None);
            c.GSSetShader(None, None);
            c.PSSetShader(&self.sh.1[ps], None);
            c.Draw(4, 0);
            c.PSSetShaderResources(0, Some(&[None, None, None]));
        }
    }

    /// Lee una textura desde la CPU (RGBA).
    pub fn read(&self, t: &ID3D11Texture2D) -> Result<(u32, u32, Vec<u8>)> {
        unsafe {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            t.GetDesc(&mut d);
            (d.Usage, d.BindFlags, d.CPUAccessFlags, d.MiscFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, 0);
            let mut s = None;
            self.gpu.dev.CreateTexture2D(&d, None, Some(&mut s))?;
            let s = s.unwrap();
            self.gpu.ctx.CopyResource(&s, t);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.gpu.ctx.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let mut v = Vec::with_capacity((d.Width * d.Height * 4) as usize);
            for y in 0..d.Height {
                v.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize), d.Width as usize * 4));
            }
            self.gpu.ctx.Unmap(&s, 0);
            v.chunks_mut(4).for_each(|p| p[3] = 255);
            Ok((d.Width, d.Height, v))
        }
    }
}

/// Suelta el contexto de la gráfica aunque algo falle a mitad.
pub struct Guard(ID3D11Multithread);
impl Drop for Guard {
    fn drop(&mut self) {
        unsafe { self.0.Leave() }
    }
}
