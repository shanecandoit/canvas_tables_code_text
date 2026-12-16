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
    if model.can_undo_delete && !model.blocks.iter().any(|block| block.edit_mode) {
        ctx.input(|input| {
            if input.modifiers.command && input.key_pressed(Key::Z) {
                msgs.push(Msg::UndoDelete);
            }
        });
    }
    let toolbar_bottom = render_toolbar(ctx, model, msgs);

    let mut canvas_rect = egui::Rect::NOTHING;
    egui::CentralPanel::default()
        .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(0.0))
        .show(ctx, |ui| {
            let mut rect = ui.available_rect_before_wrap();
            rect.min.y = rect.min.y.max(toolbar_bottom);
            canvas_rect = rect;
            if model.flow_mode {
                crate::flow::render(ui, rect, model, msgs);
            } else {
                canvas::render(ui, rect, model, msgs);
            }
            if model.blocks.is_empty() {
                ui.allocate_new_ui(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_center_size(rect.center(), Vec2::new(520.0, 120.0))),
                    |ui| {
                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new(
                                    "Empty canvas — use + Text, + Code, + Table, or File → Load example",
                                )
                                .size(15.0)
                                .color(egui::Color32::GRAY),
                            );
                            ui.add_space(10.0);
                            if ui
                                .button("New bridge")
                                .on_hover_text(
                                    "Start a Have → Want page: Have at the top, Want at the bottom, one empty step between",
                                )
                                .clicked()
                            {
                                msgs.push(Msg::NewBridge { example_id: None });
                            }
                        });
                    },
                );
            }
        });

    for msg in msgs.iter_mut() {
        if let Msg::FitAll { width, height } | Msg::ActualSize { width, height } = msg {
            *width = canvas_rect.width();
            *height = canvas_rect.height();
        }
    }
    render_status(ctx, model, status_message);
    render_role_question(ctx, model, msgs);
    if !model.flow_mode {
        crate::flow::comparison::show(ctx, model, msgs);
    }

    render_scale_controls(ctx, model, msgs);
    canvas_rect
}

/// The toolbar, drawn as a Foreground area across the top of the window.
/// Returns its bottom edge, where the canvas starts.
fn render_toolbar(ctx: &egui::Context, model: &RenderSnapshot, msgs: &mut Vec<Msg>) -> f32 {
    let screen = ctx.screen_rect();
    let area = egui::Area::new(egui::Id::new("toolbar"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .constrain(false)
        .show(ctx, |ui| {
            let frame = egui::Frame::side_top_panel(ui.style()).show(ui, |ui| {
                ui.set_width(screen.width() - 16.0);
                ui.horizontal_wrapped(|ui| toolbar_contents(ui, model, msgs));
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

fn toolbar_contents(ui: &mut egui::Ui, model: &RenderSnapshot, msgs: &mut Vec<Msg>) {
    let loose_tables: Vec<u64> = model
        .blocks
        .iter()
        .filter(|block| {
            block.kind == BlockKind::Table
                && !model
                    .examples
                    .iter()
                    .any(|example| example.members.contains(&block.id))
        })
        .map(|block| block.id)
        .collect();
    // A selection turns into an example; without one, every loose table is
    // wrapped. Tables still on the default role are asked for have or want.
    let selected: Vec<u64> = model
        .blocks
        .iter()
        .filter(|block| model.selection.contains(&block.id) && block.kind != BlockKind::Code)
        .map(|block| block.id)
        .collect();
    let example_members = if selected.is_empty() {
        loose_tables.clone()
    } else {
        selected.clone()
    };
    ui.menu_button("File", |ui| {
        if ui.button("New canvas…").clicked() {
            msgs.push(Msg::RequestNewCanvas);
            ui.close_menu();
        }
        if ui.button("Load example…").clicked() {
            msgs.push(Msg::RequestExample);
            ui.close_menu();
        }
        if ui
            .button("New example")
            .on_hover_text("Add an Example frame with a have table, a want table and a note")
            .clicked()
        {
            msgs.push(Msg::NewExample);
            ui.close_menu();
        }
        if ui
            .add_enabled(
                !example_members.is_empty(),
                egui::Button::new(if selected.is_empty() {
                    "Make example"
                } else {
                    "Make example from selection"
                }),
            )
            .on_hover_text(if selected.is_empty() {
                "Wrap every table not yet in an example in a new Example frame"
            } else {
                "Wrap the selected blocks in a new Example frame and ask for each table's role"
            })
            .on_disabled_hover_text(
                "Select blocks (Shift+Click) or add a table with + Table first.",
            )
            .clicked()
        {
            msgs.push(Msg::MakeExample {
                member_ids: example_members.clone(),
                ask_roles: !selected.is_empty(),
            });
            ui.close_menu();
        }
        if ui
            .button("New bridge")
            .on_hover_text(
                "Make a Flow page: the Have tables at the top, the Want at the bottom, and one empty step between",
            )
            .clicked()
        {
            msgs.push(Msg::NewBridge { example_id: None });
            ui.close_menu();
        }
        if ui.button("Screenshot").clicked() {
            msgs.push(Msg::TakeScreenshot);
            ui.close_menu();
        }
    });
    if ui.button("+ Text").clicked() {
        msgs.push(Msg::AddBlock(BlockKind::Text));
    }
    if ui.button("+ Code").clicked() {
        msgs.push(Msg::AddBlock(BlockKind::Code));
    }
    if ui.button("+ Table").clicked() {
        msgs.push(Msg::AddBlock(BlockKind::Table));
    }
    if model.can_undo_delete
        && ui
            .button("Undo delete")
            .on_hover_text("Restore the last deleted block (Ctrl+Z)")
            .clicked()
    {
        msgs.push(Msg::UndoDelete);
    }
    ui.separator();
    if ui
        .selectable_label(!model.flow_mode, "Canvas")
        .on_hover_text("Freeform canvas")
        .clicked()
    {
        msgs.push(Msg::SetFlowMode(false));
    }
    if ui
        .selectable_label(model.flow_mode, "Flow")
        .on_hover_text("Read blocks in dependency order")
        .clicked()
    {
        msgs.push(Msg::SetFlowMode(true));
    }
    ui.menu_button("View", |ui| {
        let mut technical = model.technical;
        if ui
            .checkbox(&mut technical, "Show technical details")
            .on_hover_text("Show block numbers, roles and hashes in labels")
            .changed()
        {
            msgs.push(Msg::SetTechnical(technical));
            ui.close_menu();
        }
        ui.separator();
        if ui
            .add_enabled(!model.flow_mode, egui::Button::new("Align blocks"))
            .on_hover_text("Stack blocks by creation order with one grid gap")
            .on_disabled_hover_text("Switch to Canvas to change spatial positions")
            .clicked()
        {
            msgs.push(Msg::AlignBlocks);
            ui.close_menu();
        }
        if ui
            .add_enabled(!model.flow_mode, egui::Button::new("Fit all"))
            .on_hover_text("Fit every visible block on the canvas")
            .on_disabled_hover_text("Flow lays itself out; nothing to fit")
            .clicked()
        {
            msgs.push(Msg::FitAll {
                width: 0.0,
                height: 0.0,
            });
            ui.close_menu();
        }
        if !model.flow_mode
            && (model.camera.zoom - 1.0).abs() > 0.001
            && ui
                .button("Actual size")
                .on_hover_text("Return canvas blocks to full size")
                .clicked()
        {
            msgs.push(Msg::ActualSize {
                width: 0.0,
                height: 0.0,
            });
            ui.close_menu();
        }
    });
}

/// After "Make example from selection", ask for the role of each table
/// that still has the default `input` role. Lua decides which tables are
/// pending; clicking a role sends SetRole and Lua clears the question.
fn render_role_question(ctx: &egui::Context, model: &RenderSnapshot, msgs: &mut Vec<Msg>) {
    let Some(question) = &model.role_question else {
        return;
    };
    if question.table_ids.is_empty() {
        return;
    }
    egui::Window::new("Role for each table")
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::new(0.0, -120.0))
        .show(ctx, |ui| {
            ui.label("Is each table data you start from, or the result you expect?");
            for id in &question.table_ids {
                let Some(block) = model.blocks.iter().find(|block| block.id == *id) else {
                    continue;
                };
                ui.horizontal(|ui| {
                    let title = block
                        .title
                        .as_deref()
                        .filter(|title| !title.is_empty())
                        .unwrap_or("Table");
                    ui.label(egui::RichText::new(format!("#{id} {title}")).strong());
                    for role in ["have", "want"] {
                        let (label, hint) = block
                            .role_choices
                            .iter()
                            .find(|choice| choice.role == role)
                            .map(|choice| (role, choice.hint.as_str()))
                            .unwrap_or((role, ""));
                        if ui.button(label).on_hover_text(hint).clicked() {
                            msgs.push(Msg::SetRole {
                                id: *id,
                                role: role.to_owned(),
                            });
                        }
                    }
                });
            }
        });
}

fn render_status(ctx: &egui::Context, model: &RenderSnapshot, status_message: &str) {
    if !status_message.is_empty() || model.notice.is_some() {
        egui::Area::new(egui::Id::new("status"))
            .order(egui::Order::Foreground)
            .anchor(Align2::LEFT_BOTTOM, Vec2::new(12.0, -12.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    if !status_message.is_empty() {
                        ui.label(
                            egui::RichText::new(status_message)
                                .color(egui::Color32::from_rgb(230, 180, 80)),
                        );
                    }
                    if let Some(notice) = &model.notice {
                        ui.label(
                            egui::RichText::new(notice)
                                .color(egui::Color32::from_rgb(230, 180, 80)),
                        );
                    }
                });
            });
    }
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
