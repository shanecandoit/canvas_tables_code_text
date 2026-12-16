//! Top-level view: chrome (toolbar, UI scale controls) plus layout. Purely a
//! function of `&RenderSnapshot` → widgets + emitted `Msg`s; it never
//! mutates state. The spatial part is delegated to `crate::canvas`.
//!
//! Layers: the canvas backdrop is a panel, blocks are windows on the Middle
//! layer, and the toolbar and scale controls are on the Foreground layer.
//! So blocks moved or panned upward slide under the toolbar instead of
//! covering it, and the toolbar keeps its clicks.

use egui::{Align2, Key, Margin, Vec2};

use crate::app::{Msg, RenderSnapshot};
use crate::canvas;
use crate::cas::BlockKind;

pub fn render(
    ctx: &egui::Context,
    model: &RenderSnapshot,
    status_message: &str,
    msgs: &mut Vec<Msg>,
) -> egui::Rect {
    read_scale_shortcuts(ctx, msgs);
    let toolbar_bottom = render_toolbar(ctx, model, status_message, msgs);

    let mut canvas_rect = egui::Rect::NOTHING;
    egui::CentralPanel::default()
        .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(0.0))
        .show(ctx, |ui| {
            let mut rect = ui.available_rect_before_wrap();
            rect.min.y = rect.min.y.max(toolbar_bottom);
            canvas_rect = rect;
            canvas::render(ui, rect, model, msgs);
        });

    render_scale_controls(ctx, model, msgs);
    canvas_rect
}

/// The toolbar, drawn as a Foreground area across the top of the window.
/// Returns its bottom edge, where the canvas starts.
fn render_toolbar(
    ctx: &egui::Context,
    model: &RenderSnapshot,
    status_message: &str,
    msgs: &mut Vec<Msg>,
) -> f32 {
    let screen = ctx.screen_rect();
    let area = egui::Area::new(egui::Id::new("toolbar"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .constrain(false)
        .show(ctx, |ui| {
            let frame = egui::Frame::side_top_panel(ui.style()).show(ui, |ui| {
                ui.set_width(screen.width() - 16.0);
                ui.horizontal(|ui| toolbar_contents(ui, model, status_message, msgs));
            });
            // The line a top panel draws along its bottom edge.
            let rect = frame.response.rect;
            ui.painter().hline(
                rect.x_range(),
                rect.bottom(),
                ui.visuals().widgets.noninteractive.bg_stroke,
            );
        });
    area.response.rect.bottom()
}

fn toolbar_contents(
    ui: &mut egui::Ui,
    model: &RenderSnapshot,
    status_message: &str,
    msgs: &mut Vec<Msg>,
) {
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
    ui.label("Drag blocks or origin · Pan: middle/Space drag or scroll");
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.label(format!("{} blocks", model.blocks.len()));
        if ui.button("Screenshot").clicked() {
            msgs.push(Msg::TakeScreenshot);
        }
        if !status_message.is_empty() {
            ui.label(status_message);
        }
        if let Some(notice) = &model.notice {
            ui.label(egui::RichText::new(notice).color(egui::Color32::from_rgb(230, 180, 80)));
        }
    });
}

/// `−  100%  +` in the bottom-right corner. Lua owns the scale and its
/// steps; the percentage resets it to 100%.
fn render_scale_controls(ctx: &egui::Context, model: &RenderSnapshot, msgs: &mut Vec<Msg>) {
    egui::Area::new(egui::Id::new("ui-scale"))
        .order(egui::Order::Foreground)
        .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-12.0, -12.0))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(Margin::symmetric(6.0, 3.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("−")
                            .on_hover_text("Smaller UI (Ctrl+Minus)")
                            .clicked()
                        {
                            msgs.push(Msg::ScaleUi(-1));
                        }
                        let reset = egui::Button::new(model.ui_scale_label.as_str())
                            .small()
                            .frame(false);
                        if ui
                            .add(reset)
                            .on_hover_text("UI size. Click for 100% (Ctrl+0)")
                            .clicked()
                        {
                            msgs.push(Msg::ScaleUi(0));
                        }
                        if ui
                            .small_button("+")
                            .on_hover_text("Larger UI (Ctrl+Plus)")
                            .clicked()
                        {
                            msgs.push(Msg::ScaleUi(1));
                        }
                    });
                });
        });
}

/// Ctrl+Plus, Ctrl+Minus and Ctrl+0, which egui would otherwise handle
/// itself (main.rs turns that off so the scale stays in the Lua document).
fn read_scale_shortcuts(ctx: &egui::Context, msgs: &mut Vec<Msg>) {
    ctx.input(|input| {
        if !input.modifiers.command {
            return;
        }
        if input.key_pressed(Key::Plus) || input.key_pressed(Key::Equals) {
            msgs.push(Msg::ScaleUi(1));
        }
        if input.key_pressed(Key::Minus) {
            msgs.push(Msg::ScaleUi(-1));
        }
        if input.key_pressed(Key::Num0) {
            msgs.push(Msg::ScaleUi(0));
        }
    });
}
