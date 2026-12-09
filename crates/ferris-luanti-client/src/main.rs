//! The viewer's program.

use eframe::egui;
use ferris_luanti_client::Viewer;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]),
        ..eframe::NativeOptions::default()
    };
    eframe::run_native(
        "Ferris Luanti viewer",
        options,
        Box::new(|_| Ok(Box::new(Viewer::default()))),
    )
}
