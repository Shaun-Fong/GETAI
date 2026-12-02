#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod announcement;
mod app;
mod data;
mod gamecheck;
mod icon;
mod logs;
mod packages;
mod saves;
mod settings;
mod storage;
mod theme;
mod update;
mod widgets;

fn main() -> eframe::Result {
    std::panic::set_hook(Box::new(|info| {
        let path = std::env::temp_dir().join("vic-panic.log");
        let backtrace = std::backtrace::Backtrace::force_capture();
        let _ = std::fs::write(path, format!("{info}\n\n{backtrace}\n"));
        eprintln!("Vic panic: {info}");
    }));

    let channel = update::Channel::detect();
    let channel_suffix = if channel.is_dev() { " · DEV" } else { "" };
    let viewport = egui::ViewportBuilder::default()
        .with_title(format!("Vic v{}{channel_suffix}", update::CURRENT_VERSION))
        .with_app_id("vic")
        .with_inner_size([1180.0 * theme::UI_SCALE, 780.0 * theme::UI_SCALE])
        .with_min_inner_size([1000.0 * theme::UI_SCALE, 680.0 * theme::UI_SCALE])
        .with_decorations(false)
        .with_resizable(true)
        .with_transparent(false)
        .with_icon(icon::app_icon());

    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };

    eframe::run_native(
        "Vic",
        options,
        Box::new(|cc| Ok(Box::new(app::VicApp::new(cc)))),
    )
}
