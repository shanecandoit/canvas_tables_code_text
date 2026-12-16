use canvas_tables_code_text::{app, fonts};

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([400.0, 300.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Canvas Blocks",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_fonts(fonts::definitions());
            // Ctrl +/- go through the Lua document (Msg::ScaleUi) instead.
            cc.egui_ctx
                .options_mut(|options| options.zoom_with_keyboard = false);
            Ok(Box::new(app::App::new().expect(
                "failed to initialize the embedded Lua state engine",
            )))
        }),
    )
}
