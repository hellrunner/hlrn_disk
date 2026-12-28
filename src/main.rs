#![windows_subsystem = "windows"]
mod bench;
mod demo;
mod disk;
mod model;
mod store;
mod theme;
mod ui;

use std::sync::atomic::AtomicBool;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (demo, start) = match args[..] {
        [] => (false, ui::Start::Disk(0)),
        ["--no-focus"] => (false, ui::Start::Disk(0)),
        ["--demo"] => (true, ui::Start::Disk(0)),
        ["--demo", "watch"] => (true, ui::Start::Disk(2)),
        ["--demo", "settings"] => (true, ui::Start::Settings),
        // For checks: what the program sees, without a window. Serial numbers are not printed.
        ["--list"] => {
            let list: Vec<_> = disk::scan().into_iter().map(|d| serde_json::json!({ "verdict": d.verdict(), "note": d.note(), "disk": d })).collect();
            println!("{}", serde_json::to_string_pretty(&list).unwrap_or_default());
            return Ok(());
        }
        // The same check as in the window: writes up to 2 GB into a temporary file.
        ["--speed", letter] if letter.len() == 1 && letter.as_bytes()[0].is_ascii_alphabetic() => {
            let r = bench::run(format!("{letter}:\\").as_ref(), &AtomicBool::new(false), |_, _, _| {});
            println!("{r:#?}");
            return Ok(());
        }
        _ => {
            println!("--list | --speed C | --no-focus | --demo [watch|settings]");
            return Ok(());
        }
    };
    let view = eframe::egui::ViewportBuilder::default().with_inner_size(ui::SIZE).with_resizable(false).with_decorations(false).with_transparent(true).with_icon(theme::icon());
    // For checks: does not take the keyboard away from the program in use.
    let view = if demo || args == ["--no-focus"] { view.with_active(false) } else { view };
    let options = eframe::NativeOptions { viewport: view, centered: true, ..Default::default() };
    let result = eframe::run_native("hlrn_disk", options, Box::new(move |cc| Ok(Box::new(ui::App::new(&cc.egui_ctx, demo, start)))));
    if let Err(e) = &result {
        // There is no console, so without this the program would just not appear.
        ui::show_error(&format!("Окно не открылось. Скорее всего, нужен свежий драйвер видеокарты (OpenGL 2.0 или новее).\n\n{e}"));
    }
    result
}
