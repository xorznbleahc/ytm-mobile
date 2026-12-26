#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod output;
mod player;
mod ui;
mod yt;

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("ytm_mobile=info,warn")).init();
    let options = eframe::NativeOptions {
        // The size of an iPhone 15, for trying the app on a PC; an iPhone ignores it.
        viewport: egui::ViewportBuilder::default().with_inner_size([393.0, 852.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native("YTM Mobile", options, Box::new(|cc| Ok(Box::new(ui::App::new(&cc.egui_ctx)?))))
}
