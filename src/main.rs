#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod access;
mod address;
mod audio;
mod background;
mod call;
mod cards;
mod desktop;
mod directory;
mod files;
mod i18n;
mod icon;
mod identity;
#[cfg(target_os = "linux")]
mod launcher;
mod media;
mod net;
mod pace;
mod permissions;
mod presence;
mod recent;
mod settings;
mod star;
mod terminal;
mod terminal_ui;
mod tray;
mod ui;
mod update;
mod update_ui;
mod video;
mod voice;
mod voice_ui;
mod wire;

use eframe::egui;

fn main() -> eframe::Result {
    let runtime = tokio::runtime::Runtime::new().expect("Cannot start network runtime");
    let result = runtime.block_on(async { run() });
    drop(runtime);
    if let Some(path) = update::RESTART.get()
        && let Err(error) = std::process::Command::new(path).spawn()
    {
        eprintln!("Update installed. Open NodRelio manually. {error}");
    }
    result
}

fn run() -> eframe::Result {
    eframe::run_native(
        "NodRelio",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_app_id("NodRelio")
                .with_icon(icon::window())
                .with_inner_size([900., 768.])
                .with_min_inner_size([560., 540.]),
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
