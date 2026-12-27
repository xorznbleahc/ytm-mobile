#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod account;
mod art;
#[allow(dead_code)] // Taken whole from Aeri.
mod bidi;
mod film;
mod jsc;
mod login;
mod lyrics;
mod output;
mod pages;
mod player;
mod settings;
mod shader;
mod sound;
mod themes;
mod translate;
mod tv;
mod ui;
mod versions;
mod yt;

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("ytm_mobile=info,warn")).init();
    let mut options = eframe::NativeOptions {
        // The size of an iPhone 15, for trying the app on a PC; an iPhone ignores it.
        viewport: egui::ViewportBuilder::default().with_inner_size([393.0, 852.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        // egui asks for more than some iPhones' chips have: ask for just what this one does.
        setup.device_descriptor = std::sync::Arc::new(|adapter| wgpu::DeviceDescriptor { required_limits: adapter.limits(), ..Default::default() });
    }
    eframe::run_native("YTM Mobile", options, Box::new(|cc| Ok(Box::new(ui::App::new(&cc.egui_ctx, cc.wgpu_render_state.as_ref())?))))
}
