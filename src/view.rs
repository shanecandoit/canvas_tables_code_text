//! Top-level view: chrome (toolbar) plus layout. Purely a function of
//! `&RenderSnapshot` → widgets + emitted `Msg`s; it never mutates state.
//! The spatial part is delegated to `crate::canvas`.

use crate::app::{Msg, RenderSnapshot};
use crate::canvas;
use crate::cas::BlockKind;

pub fn render(
    ctx: &egui::Context,
    model: &RenderSnapshot,
    status_message: &str,
    msgs: &mut Vec<Msg>,
) {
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
            if ui
                .button("Align")
                .on_hover_text("Stack blocks by creation order with one grid gap")
                .clicked()
            {
                msgs.push(Msg::AlignBlocks);
            }
            ui.separator();
            ui.label("Drag blocks or origin · Pan: middle/Space drag or scroll · Zoom disabled");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(format!("{} blocks", model.blocks.len()));
                if ui.button("Screenshot").clicked() {
                    msgs.push(Msg::TakeScreenshot);
                }
                if !status_message.is_empty() {
                    ui.label(status_message);
                }
                if let Some(notice) = &model.notice {
                    ui.label(
                        egui::RichText::new(notice).color(egui::Color32::from_rgb(230, 180, 80)),
                    );
                }
            });
        });
    });

    egui::CentralPanel::default().show(ctx, |ui| {
        canvas::render(ui, model, msgs);
    });
}
