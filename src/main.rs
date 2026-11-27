#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod app;
mod config;
mod policy;
mod theme;
mod ui;

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Agent Leash")
            .with_app_id("agent-leash")
            .with_inner_size([1240.0, 780.0])
            .with_min_inner_size([860.0, 540.0]),
        ..Default::default()
    };
    eframe::run_native("Agent Leash", opts, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
