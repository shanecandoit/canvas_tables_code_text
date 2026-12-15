//! Top-level view: chrome (toolbar) plus layout. Purely a function of
//! `&Model` → widgets + emitted `Msg`s; it never mutates the model.
//! The spatial part is delegated to `crate::canvas`.

use crate::app::{Model, Msg};
use crate::canvas;

pub fn render(ctx: &egui::Context, model: &Model, screenshot_status: &str, msgs: &mut Vec<Msg>) {
    egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
        ui.horizontal(|ui| {
            if ui.button("+ Add text box").clicked() {
                msgs.push(Msg::AddBox);
            }
            ui.separator();
            ui.label("Drag a box's title bar to move it. Pan: middle-drag, Space+drag, or scroll.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(format!("{} box(es)", model.boxes.len()));
                if ui.button("Screenshot").clicked() {
                    msgs.push(Msg::TakeScreenshot);
                }
                if !screenshot_status.is_empty() {
                    ui.label(screenshot_status);
                }
            });
        });
    });

    egui::CentralPanel::default().show(ctx, |ui| {
        canvas::render(ui, model, msgs);
    });
}
