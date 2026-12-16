use canvas_tables_code_text::{app, fonts, workspace};

/// The window size to open with: the size remembered in the canvas, or the
/// default. A canvas that cannot be read fails here, before a window opens.
fn window_size() -> Result<(egui::Vec2, Option<(f32, f32)>), String> {
    let saved = workspace::Workspace::window_size(".")?;
    Ok((
        saved.map_or(egui::vec2(1280.0, 800.0), |(w, h)| egui::vec2(w, h)),
        saved,
    ))
}

fn main() -> eframe::Result<()> {
    // Headless check for CI or a Git hook:
    //   canvas_tables_code_text verify <folder>
    // runs every Code block, checks every bridge's goal (or want table)
    // and exits non-zero on any failure.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("verify") {
        let folder = args.get(1).map(String::as_str).unwrap_or(".");
        match workspace::verify_folder(folder) {
            Ok((true, lines)) => {
                for line in lines {
                    println!("{line}");
                }
                std::process::exit(0);
            }
            Ok((false, lines)) => {
                for line in lines {
                    println!("{line}");
                }
                std::process::exit(1);
            }
            Err(error) => {
                eprintln!("verify: {error}");
                std::process::exit(2);
            }
        }
    }
    let (size, saved_window) = match window_size() {
        Ok(size) => size,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(size)
            .with_min_inner_size([400.0, 300.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Canvas Blocks",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_fonts(fonts::definitions());
            // Ctrl +/- go through the Lua document (Msg::ScaleUi) instead.
            cc.egui_ctx
                .options_mut(|options| options.zoom_with_keyboard = false);
            Ok(Box::new(app::App::new(saved_window).expect(
                "failed to initialize the embedded Lua state engine",
            )))
        }),
    )
}
