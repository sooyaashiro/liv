#![windows_subsystem = "windows"]
//! Liv: galería de fotos y videos de toda la PC con reproductor propio sobre FFmpeg y Direct3D.
mod app;
mod decode;
mod drag;
mod edit;
mod editor;
mod layout;
mod marks;
mod model;
mod ocr;
mod preview;
mod probe;
mod scan;
mod settings;
mod theme;
mod thumbs;
mod video;
mod viewer;
mod winutil;

use eframe::egui;

fn main() -> eframe::Result {
    let t0 = std::time::Instant::now();
    unsafe {
        // Si se abrió desde una terminal, los avisos salen ahí
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(p: u32) -> i32;
            fn GetStdHandle(n: u32) -> isize;
        }
        if GetStdHandle(-12i32 as u32) == 0 {
            AttachConsole(u32::MAX);
        }
    }
    std::panic::set_hook(Box::new(|i| {
        eprintln!("{i}");
        model::anota(&format!("ERROR INTERNO: {i}"));
    }));
    let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("--")).collect();
    if std::env::args().any(|a| a == "--registrar") {
        winutil::register();
        let (n, m) = winutil::associated();
        model::anota(&format!("registrada en Windows; predeterminada en {n} de {m} formatos"));
        if std::env::args().any(|a| a == "--configurar") {
            winutil::open_defaults();
        }
        return Ok(());
    }
    let s = settings::Settings::load();
    let win = s.open_size.unwrap_or(s.win);
    let icon = egui::IconData { rgba: include_bytes!("../assets/icono64.rgba").to_vec(), width: 64, height: 64 };
    let vp = egui::ViewportBuilder::default()
        .with_title("Liv")
        .with_app_id("Liv")
        .with_inner_size([win[0].max(640.0), win[1].max(420.0)])
        .with_min_inner_size([560.0, 380.0])
        .with_maximized(s.maximized && s.open_size.is_none())
        .with_decorations(false)
        .with_transparent(true)
        .with_icon(icon);
    let opt = eframe::NativeOptions {
        viewport: vp,
        renderer: eframe::Renderer::Glow,
        centered: true,
        persist_window: false,
        ..Default::default()
    };
    let r = eframe::run_native("Liv", opt, Box::new(move |cc| Ok(Box::new(app::App::new(cc, t0, args)))));
    model::anota(&format!("la ventana terminó: {r:?}"));
    r
}
