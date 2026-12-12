//! The viewer's program.

use std::process::ExitCode;

use eframe::egui;
use ferris_luanti_client::{Arguments, Viewer};

fn main() -> ExitCode {
    let arguments = match Arguments::parse(std::env::args().skip(1)) {
        Ok(arguments) => arguments,
        Err(error) => {
            eprintln!(
                "{error}\nusage: ferris-luanti-viewer [--address ADDRESS] [--token TOKEN] [--media-cache FOLDER]"
            );
            return ExitCode::from(2);
        }
    };
    match run(arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: Arguments) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]),
        ..eframe::NativeOptions::default()
    };
    eframe::run_native(
        "Ferris Luanti viewer",
        options,
        Box::new(move |window| {
            let mut viewer = Viewer::default();
            if let Some(file) = Viewer::usual_options_file() {
                viewer.keep_options_in(file);
            }
            viewer.start(arguments, &window.egui_ctx);
            Ok(Box::new(viewer))
        }),
    )
}
