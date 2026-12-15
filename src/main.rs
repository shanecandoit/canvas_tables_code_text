mod app;
mod canonical;
mod canvas;
mod cas;
mod fonts;
mod graph;
mod lua;
mod manifest;
mod runtime;
mod table_diff;
mod view;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 600.0])
            .with_min_inner_size([400.0, 300.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Canvas Text Boxes",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_fonts(fonts::definitions());
            Ok(Box::new(app::App::default()))
        }),
    )
}
