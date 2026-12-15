//! Top-level view: chrome (toolbar) plus layout. Purely a function of
//! `&Model` → widgets + emitted `Msg`s; it never mutates the model.
//! The spatial part is delegated to `crate::canvas`.

use crate::app::{Model, Msg};
use crate::canvas;
use crate::cas::BlockKind;

pub fn render(ctx: &egui::Context, model: &Model, screenshot_status: &str, msgs: &mut Vec<Msg>) {
    egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
        ui.horizontal(|ui| {
            if ui.button("+ Text").clicked() {
                msgs.push(Msg::AddBlock(BlockKind::Text));
            }
            if ui.button("+ Code").clicked() {
                msgs.push(Msg::AddBlock(BlockKind::Code));
            }
            if ui.button("+ Table").clicked() {
                msgs.push(Msg::AddBlock(BlockKind::Table));
            }
            ui.separator();
            ui.label("Drag blocks or the origin · Pan: middle/Space drag or scroll · Zoom: Ctrl+scroll/pinch");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(format!("{} blocks", model.blocks.len()));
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
