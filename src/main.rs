#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod address;
mod cards;
mod desktop;
mod files;
mod i18n;
mod identity;
mod net;
mod presence;
mod recent;
mod ui;
mod wire;

use eframe::egui;

#[tokio::main]
async fn main() -> eframe::Result {
    eframe::run_native(
        "NodRelio",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([900., 768.])
                .with_min_inner_size([560., 540.]),
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
