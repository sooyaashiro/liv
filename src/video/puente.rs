//! De la textura de Direct3D a la ventana, que es de OpenGL: compartida si la gráfica sabe, copiada si no.
use super::{gpu::Canvas, GetProc};
use eframe::glow::{self, HasContext};
use std::ffi::c_void;
use windows::{core::Interface, Win32::Graphics::Direct3D11::ID3D11Texture2D};

type H = *mut c_void;
struct Api {
    open: unsafe extern "system" fn(H) -> H,
    register: unsafe extern "system" fn(H, H, u32, u32, u32) -> H,
    unregister: unsafe extern "system" fn(H, H) -> i32,
    lock: unsafe extern "system" fn(H, i32, *mut H) -> i32,
    unlock: unsafe extern "system" fn(H, i32, *mut H) -> i32,
}
#[derive(Default)]
pub struct Bridge {
    get: Option<GetProc>,
    /// None: sin mirar; Some(None): no se puede compartir
    api: Option<Option<(Api, H)>>,
    d3: Option<ID3D11Texture2D>,
    gl: Option<(glow::Framebuffer, glow::Texture)>,
    obj: H2,
    size: (u32, u32),
    pub failed: Option<String>,
}
struct H2(H);
impl Default for H2 {
    fn default() -> H2 {
        H2(std::ptr::null_mut())
    }
}
unsafe impl Send for Bridge {}

impl Bridge {
    pub fn new(get: GetProc) -> Bridge {
        Bridge { get: Some(get), ..Default::default() }
    }
    unsafe fn connect(&self, c: &Canvas) -> Option<(Api, H)> {
        if std::env::var_os("LIV_SIN_PUENTE").is_some() {
            return None;
        }
        let g = |n: &std::ffi::CStr| Some((self.get.as_ref()?)(n)).filter(|p| !p.is_null());
        let a = Api {
            open: std::mem::transmute::<*const c_void, unsafe extern "system" fn(H) -> H>(g(c"wglDXOpenDeviceNV")?),
            register: std::mem::transmute::<*const c_void, unsafe extern "system" fn(H, H, u32, u32, u32) -> H>(g(c"wglDXRegisterObjectNV")?),
            unregister: std::mem::transmute::<*const c_void, unsafe extern "system" fn(H, H) -> i32>(g(c"wglDXUnregisterObjectNV")?),
            lock: std::mem::transmute::<*const c_void, unsafe extern "system" fn(H, i32, *mut H) -> i32>(g(c"wglDXLockObjectsNV")?),
            unlock: std::mem::transmute::<*const c_void, unsafe extern "system" fn(H, i32, *mut H) -> i32>(g(c"wglDXUnlockObjectsNV")?),
        };
        let h = (a.open)(c.gpu.dev.as_raw());
        (!h.is_null()).then_some((a, h))
    }
    pub fn texture(&self) -> Option<ID3D11Texture2D> {
        self.d3.clone()
    }
    /// Deja listas las dos texturas para ese tamaño. Devuelve true si son nuevas.
    pub unsafe fn fit(&mut self, gl: &glow::Context, c: &Canvas, size: (u32, u32)) -> bool {
        if self.size == size && self.d3.is_some() {
            return false;
        }
        // sin el candado de Direct3D: el controlador lo pide desde otro hilo suyo y se quedaría esperando
        if self.api.is_none() {
            let a = self.connect(c);
            crate::model::anota(if a.is_some() { "video: textura compartida con la ventana" } else { "video: la gráfica no comparte texturas; se copian" });
            self.api = Some(a);
        }
        if let (Some(Some((a, h))), false) = (&self.api, self.obj.0.is_null()) {
            (a.unregister)(*h, self.obj.0);
        }
        self.obj = H2::default();
        if let Some((f, t)) = self.gl.take() {
            gl.delete_framebuffer(f);
            gl.delete_texture(t);
        }
        self.d3 = None;
        self.size = size;
        let d = match c.target(size) {
            Ok(d) => d,
            Err(e) => {
                self.failed = Some(format!("Falta memoria de video ({})", e.message()));
                return false;
            }
        };
        let (Ok(t), Ok(f)) = (gl.create_texture(), gl.create_framebuffer()) else { return false };
        if let Some(Some((a, h))) = &self.api {
            self.obj = H2((a.register)(*h, d.as_raw(), t.0.get(), glow::TEXTURE_2D, 0));
            if self.obj.0.is_null() {
                self.api = Some(None);
            }
        }
        if self.obj.0.is_null() {
            gl.bind_texture(glow::TEXTURE_2D, Some(t));
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, size.0 as i32, size.1 as i32);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
        (self.d3, self.gl, self.failed) = (Some(d), Some((f, t)), None);
        true
    }
    /// Lleva la textura al recuadro `at` (esquina inferior izquierda) de la ventana.
    pub unsafe fn show(&mut self, gl: &glow::Context, c: &Canvas, new: bool, to: Option<glow::Framebuffer>, at: (i32, i32)) {
        let (Some((f, t)), Some(d)) = (self.gl, &self.d3) else { return };
        let (w, h) = (self.size.0 as i32, self.size.1 as i32);
        let mut o = self.obj.0;
        let shared = match (&self.api, o.is_null()) {
            (Some(Some((a, h))), false) => (a.lock)(*h, 1, &mut o) != 0,
            _ => {
                if !new {
                    return self.blit(gl, f, t, to, at);
                }
                let g = c.lock();
                let p = c.read(d);
                drop(g);
                if let Ok(p) = p {
                    gl.bind_texture(glow::TEXTURE_2D, Some(t));
                    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
                    gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, w, h, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(&p.2)));
                    gl.bind_texture(glow::TEXTURE_2D, None);
                }
                false
            }
        };
        self.blit(gl, f, t, to, at);
        if let (true, Some(Some((a, h)))) = (shared, &self.api) {
            (a.unlock)(*h, 1, &mut o);
        }
    }
    unsafe fn blit(&self, gl: &glow::Context, f: glow::Framebuffer, t: glow::Texture, to: Option<glow::Framebuffer>, at: (i32, i32)) {
        let (w, h) = (self.size.0 as i32, self.size.1 as i32);
        gl.disable(glow::SCISSOR_TEST);
        gl.disable(glow::FRAMEBUFFER_SRGB);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(f));
        gl.framebuffer_texture_2d(glow::READ_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(t), 0);
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, to);
        // Direct3D cuenta las filas desde arriba y OpenGL desde abajo
        gl.blit_framebuffer(0, 0, w, h, at.0, at.1 + h, at.0 + w, at.1, glow::COLOR_BUFFER_BIT, glow::NEAREST);
        gl.bind_framebuffer(glow::FRAMEBUFFER, to);
    }
}
