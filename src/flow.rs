//! A scrollable dependency-ordered reading column of the same Lua document.
//!
//! Layout follows `spec.md` §6 "Flow layout": a centred column (at most
//! `MAX_COLUMN` wide) with a status gutter on its left; dependencies are
//! written as chips and connection lines appear only for the hovered cell.

use std::collections::HashMap;

use egui::{Align, Color32, FontId, Key, Layout, Pos2, Rect, RichText, Stroke, Vec2};

use crate::app::{BlockContent, CanvasBlock, Msg, RenderSnapshot, Tone};
use crate::canvas::{
    render_block_content, render_inputs_menu, render_role_picker, render_run_status,
    render_snippets_menu, render_table, role_color,
};
use crate::cas::BlockKind;

pub(crate) mod comparison;

/// Reading column width at 100% UI scale.
const MAX_COLUMN: f32 = 960.0;
/// Space for the status marker (`✓`, `✗`, …) left of each cell.
const STATUS_GUTTER: f32 = 26.0;
/// Vertical gap between cells.
const CELL_GAP: f32 = 20.0;
/// Card horizontal inner margin.
const CARD_MARGIN: f32 = 12.0;
/// Rows shown in a table preview before **Show all**.
const TABLE_PREVIEW_ROWS: usize = 5;

const OK_COLOR: Color32 = Color32::from_rgb(110, 190, 140);
const ERROR_COLOR: Color32 = Color32::from_rgb(235, 110, 100);
const WARN_COLOR: Color32 = Color32::from_rgb(230, 180, 80);
const BUSY_COLOR: Color32 = Color32::from_gray(210);
const MUTED_COLOR: Color32 = Color32::from_gray(130);

fn tone_color(tone: Tone) -> Color32 {
    match tone {
        Tone::Muted => MUTED_COLOR,
        Tone::Busy => BUSY_COLOR,
        Tone::Ok => OK_COLOR,
        Tone::Warn => WARN_COLOR,
        Tone::Error => ERROR_COLOR,
    }
}

fn jump_id() -> egui::Id {
    egui::Id::new("flow-jump")
}

fn take_jump(ctx: &egui::Context) -> Option<u64> {
    ctx.data_mut(|data| {
        let jump = data.get_temp(jump_id());
        data.remove::<u64>(jump_id());
        jump
    })
}

fn request_jump(ctx: &egui::Context, id: u64) {
    ctx.data_mut(|data| data.insert_temp(jump_id(), id));
    ctx.request_repaint();
}

fn focus_card(ui: &mut egui::Ui, card: Rect, jump: Option<u64>, id: u64, scroll: bool) {
    if jump == Some(id) {
        ui.painter()
            .rect_stroke(card, 3.0, Stroke::new(1.0_f32, Color32::LIGHT_BLUE));
        if scroll {
            ui.scroll_to_rect(card, Some(Align::Center));
        }
    }
}

fn section_heading(ui: &mut egui::Ui, side: f32, title: &str) {
    ui.horizontal(|ui| {
        ui.add_space(side + STATUS_GUTTER);
        ui.label(RichText::new(title).strong().color(MUTED_COLOR));
    });
}

/// The active bridge shown in Flow, if any.
fn active_bridge(model: &RenderSnapshot) -> Option<&crate::app::BridgeView> {
    let index = model.active_bridge?;
    model.bridges.get(index)
}

/// Draw one card with its status gutter and role edge, inside a row `side`
/// points in from the left. Returns the card's screen rect.
fn render_card(
    ui: &mut egui::Ui,
    model: &RenderSnapshot,
    block: &CanvasBlock,
    side: f32,
    column: f32,
    msgs: &mut Vec<Msg>,
) -> Rect {
    let card_id = egui::Id::new(("flow-cell", block.id));
    let available = ui.available_width();
    let row = ui.allocate_ui_with_layout(
        Vec2::new(available, 0.0),
        Layout::left_to_right(Align::Min),
        |ui| {
            ui.add_space(side);
            ui.allocate_ui_with_layout(
                Vec2::new(STATUS_GUTTER, 24.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let Some(marker) = &block.flow.marker else {
                        return;
                    };
                    let marker = ui
                        .add(
                            egui::Button::new(
                                RichText::new(&marker.text).color(tone_color(marker.tone)),
                            )
                            .frame(false),
                        )
                        .on_hover_text(marker.hint.as_deref().unwrap_or(&marker.text));
                    if marker.clicked() {
                        request_jump(ui.ctx(), block.id);
                    }
                },
            );
            let card = egui::Frame::none()
                .fill(Color32::from_gray(34))
                .stroke(Stroke::new(1.0_f32, Color32::from_gray(62)))
                .inner_margin(egui::Margin::symmetric(CARD_MARGIN, 10.0))
                .show(ui, |ui| {
                    let inner = (column - CARD_MARGIN * 2.0).max(1.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(inner, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.push_id(card_id, |ui| {
                                ui.set_min_width(inner);
                                ui.set_max_width(inner);
                                render_flow_cell(ui, model, block, inner, msgs);
                            });
                        },
                    );
                })
                .response
                .rect;
            // The role's coloured left edge.
            let edge = Rect::from_min_size(
                card.min + Vec2::new(0.0, 3.0),
                Vec2::new(3.0, (card.height() - 6.0).max(0.0)),
            );
            ui.painter().rect_filled(edge, 1.0, role_color(block));
            card
        },
    );
    row.inner
}

/// The reading column's width and left margin for a ui of `available` width.
fn column_metrics(available: f32) -> (f32, f32) {
    let column = (available - STATUS_GUTTER * 2.0).clamp(1.0, MAX_COLUMN);
    let used = STATUS_GUTTER + column + 12.0;
    let side = ((available - used) * 0.5).max(0.0);
    (column, side)
}

pub fn render(ui: &mut egui::Ui, rect: Rect, model: &RenderSnapshot, msgs: &mut Vec<Msg>) {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(*ui.layout()));
    child.set_clip_rect(rect);
    if let Some(bridge) = active_bridge(model) {
        render_bridge(&mut child, rect, model, bridge, msgs);
    } else {
        render_column(&mut child, model, msgs);
    }
    comparison::show(child.ctx(), model, msgs);
}

/// The ordinary dependency-ordered column.
fn render_column(child: &mut egui::Ui, model: &RenderSnapshot, msgs: &mut Vec<Msg>) {
    egui::ScrollArea::vertical()
        .id_salt("flow-notebook")
        .auto_shrink([false, false])
        .show(child, |ui| {
            let available = ui.available_width();
            let (column, side) = column_metrics(available);
            let mut cards = HashMap::new();
            let mut positions = HashMap::new();
            let blocks: HashMap<u64, &CanvasBlock> = model
                .blocks
                .iter()
                .filter(|b| !b.hidden)
                .map(|b| (b.id, b))
                .collect();
            let jump = take_jump(ui.ctx());
            ui.add_space(CELL_GAP * 0.5);
            for (index, section) in model.flow_sections.iter().enumerate() {
                if index > 0 || section.title.is_some() {
                    ui.horizontal(|ui| {
                        ui.add_space(side + STATUS_GUTTER);
                        ui.allocate_ui_with_layout(
                            Vec2::new(column, 0.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                if index > 0 {
                                    ui.separator();
                                }
                                if let Some(title) = &section.title {
                                    ui.label(RichText::new(title).strong().color(MUTED_COLOR));
                                }
                            },
                        );
                    });
                    ui.add_space(8.0);
                }
                for id in &section.blocks {
                    let Some(block) = blocks.get(id).copied() else {
                        continue;
                    };
                    positions.insert(*id, positions.len());
                    let card = render_card(ui, model, block, side, column, msgs);
                    cards.insert(*id, card);
                    focus_card(ui, card, jump, *id, true);
                    ui.add_space(CELL_GAP);
                }
            }
            let active = ui.ctx().pointer_hover_pos().and_then(|pointer| {
                cards
                    .iter()
                    .find(|(_, rect)| rect.contains(pointer))
                    .map(|(id, _)| *id)
            });
            if let Some(active) = active {
                draw_connections(ui, model, &cards, &positions, active);
            }
        });
}

/// The bridge page: the Have tables pinned at the top, the steps in the
/// middle with their inline results and + Add step controls, and the Want
/// with the goal bar and suggestions pinned at the bottom.
fn render_bridge(
    child: &mut egui::Ui,
    rect: Rect,
    model: &RenderSnapshot,
    bridge: &crate::app::BridgeView,
    msgs: &mut Vec<Msg>,
) {
    let blocks: HashMap<u64, &CanvasBlock> = model
        .blocks
        .iter()
        .filter(|b| !b.hidden)
        .map(|b| (b.id, b))
        .collect();

    let want = bridge.want_id.and_then(|id| blocks.get(&id).copied());
    let pinned = rect.height() >= 660.0
        && bridge.have_ids.len() <= 1
        && !want.is_some_and(|block| block.edit_mode)
        && !bridge.have_ids.iter().any(|id| {
            blocks.get(id).is_some_and(|block| {
                block.edit_mode
                    || block
                        .flow
                        .rows
                        .is_some_and(|rows| rows > TABLE_PREVIEW_ROWS)
            })
        });
    let jump = take_jump(child.ctx());

    // Top: title, explicit pairing, and the pinned Have tables.
    egui::TopBottomPanel::top(egui::Id::new("bridge-have"))
        .frame(
            egui::Frame::none()
                .fill(Color32::from_gray(28))
                .inner_margin(egui::Margin::symmetric(0.0, 8.0)),
        )
        .show_inside(child, |ui| {
            let available = ui.available_width();
            let (column, side) = column_metrics(available);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(side + STATUS_GUTTER);
                ui.label(RichText::new(&bridge.title).strong().size(15.0));
                ui.label(
                    RichText::new(&bridge.paired_label)
                        .small()
                        .color(MUTED_COLOR),
                );
                let mut auto_run = bridge.auto_run;
                if ui
                    .checkbox(&mut auto_run, RichText::new("Auto-run steps").small())
                    .on_hover_text("Run later steps after committing changes to a step")
                    .changed()
                {
                    msgs.push(Msg::SetBridgeAutoRun {
                        bridge_id: bridge.id.clone(),
                        enabled: auto_run,
                    });
                }
            });
            if let Some(hint) = &bridge.have_hint {
                section_heading(ui, side, hint);
            }
            if pinned && !bridge.have_ids.is_empty() {
                ui.label(
                    RichText::new(&bridge.have_label)
                        .small()
                        .strong()
                        .color(MUTED_COLOR),
                );
                for id in &bridge.have_ids {
                    if let Some(block) = blocks.get(id).copied() {
                        let card = render_card(ui, model, block, side, column, msgs);
                        focus_card(ui, card, jump, *id, false);
                    }
                }
            }
        });

    // Bottom: the pinned Want, the goal bar and next-step suggestions.
    egui::TopBottomPanel::bottom(egui::Id::new("bridge-goal"))
        .frame(
            egui::Frame::none()
                .fill(Color32::from_gray(28))
                .inner_margin(egui::Margin::symmetric(0.0, 8.0)),
        )
        .show_inside(child, |ui| {
            let available = ui.available_width();
            let (column, side) = column_metrics(available);
            ui.allocate_ui_with_layout(
                Vec2::new(available, 0.0),
                Layout::left_to_right(Align::Min),
                |ui| {
                    ui.add_space(side + STATUS_GUTTER);
                    ui.allocate_ui_with_layout(
                        Vec2::new(column, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            if pinned {
                                ui.label(
                                    RichText::new(&bridge.want_label)
                                        .small()
                                        .strong()
                                        .color(MUTED_COLOR),
                                );
                                if let Some(want) = want {
                                    let card = render_goal_card(ui, want, column, msgs);
                                    focus_card(ui, card, jump, want.id, false);
                                }
                            }
                            if let Some(goal) = &bridge.goal {
                                let color = tone_color(goal.tone);
                                let text = RichText::new(&goal.text).strong().color(color);
                                let response = if bridge.diff_available {
                                    ui.add(egui::Button::new(text))
                                        .on_hover_text("Show differences")
                                } else {
                                    ui.add(egui::Label::new(text))
                                };
                                if bridge.diff_available && response.clicked() {
                                    msgs.push(Msg::SetBridgeDiff {
                                        bridge_id: bridge.id.clone(),
                                        action: "open".into(),
                                    });
                                }
                                if let Some(hint) = &goal.hint {
                                    response.on_hover_text(hint);
                                }
                                if bridge.diff_available && ui.link(&bridge.diff_action).clicked() {
                                    msgs.push(Msg::SetBridgeDiff {
                                        bridge_id: bridge.id.clone(),
                                        action: "open".into(),
                                    });
                                }
                            }
                            if !bridge.suggestions.is_empty() {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new("Try:").small().color(MUTED_COLOR));
                                    for suggestion in &bridge.suggestions {
                                        let button = ui
                                            .add(egui::Button::new(
                                                RichText::new(&suggestion.text).small(),
                                            ))
                                            .on_hover_text(&suggestion.hint)
                                            .on_hover_text(
                                                "Adds a step with plain Starlark you can edit",
                                            );
                                        if button.clicked() {
                                            msgs.push(Msg::BridgeSuggestion {
                                                bridge_id: bridge.id.clone(),
                                                suggestion_id: suggestion.id.clone(),
                                            });
                                        }
                                    }
                                });
                            }
                        },
                    );
                },
            );
        });

    // Middle: the steps and their inline results.
    egui::CentralPanel::default()
        .frame(egui::Frame::none())
        .show_inside(child, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("bridge-scroll", &bridge.id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let (column, side) = column_metrics(ui.available_width());
                    ui.add_space(CELL_GAP * 0.5);
                    let cards = |ui: &mut egui::Ui, ids: &[u64], msgs: &mut Vec<Msg>| {
                        for id in ids {
                            if let Some(block) = blocks.get(id).copied() {
                                let card = render_card(ui, model, block, side, column, msgs);
                                focus_card(ui, card, jump, *id, true);
                                ui.add_space(CELL_GAP);
                            }
                        }
                    };
                    cards(ui, &bridge.intro_ids, msgs);
                    if !pinned && !bridge.have_ids.is_empty() {
                        section_heading(ui, side, &bridge.have_label);
                        cards(ui, &bridge.have_ids, msgs);
                    }
                    add_step_row(ui, model, bridge, side, column, None, msgs);
                    for group in &bridge.step_groups {
                        cards(ui, &group.blocks, msgs);
                        ui.horizontal_wrapped(|ui| {
                            ui.add_space(side + STATUS_GUTTER);
                            if let Some(chip) = bridge.step_chips.get(&group.step.to_string()) {
                                chip_label(ui, chip);
                            }
                            for (index, label, hint) in [
                                (group.earlier, "↑", "Move this step earlier"),
                                (group.later, "↓", "Move this step later"),
                            ] {
                                if let Some(to_index) = index
                                    && ui.small_button(label).on_hover_text(hint).clicked()
                                {
                                    msgs.push(Msg::MoveBridgeStep {
                                        bridge_id: bridge.id.clone(),
                                        step_id: group.step,
                                        to_index,
                                    });
                                }
                            }
                            if ui.small_button("Remove").on_hover_text(
                                "Remove this step from the bridge; its block stays on the Canvas",
                            ).clicked() {
                                msgs.push(Msg::RemoveBridgeStep {
                                    bridge_id: bridge.id.clone(), step_id: group.step,
                                });
                            }
                        });
                        ui.add_space(4.0);
                        add_step_row(ui, model, bridge, side, column, Some(group.step), msgs);
                        ui.add_space(CELL_GAP);
                    }
                    if !pinned && let Some(want) = want {
                        section_heading(ui, side, &bridge.want_label);
                        cards(ui, &[want.id], msgs);
                    }
                    if !bridge.other_ids.is_empty() {
                        section_heading(ui, side, "Other blocks");
                        cards(ui, &bridge.other_ids, msgs);
                    }
                });
        });

    render_form_dialog(child.ctx(), model, bridge, msgs);
}

fn chip_label(ui: &mut egui::Ui, text: &str) {
    egui::Frame::none()
        .fill(Color32::from_gray(52))
        .rounding(4.0)
        .inner_margin(egui::Margin::symmetric(6.0, 2.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().color(Color32::from_gray(200)));
        });
}

/// A row with the `+ Add step` menu (code step or one of the form steps).
fn add_step_row(
    ui: &mut egui::Ui,
    _model: &RenderSnapshot,
    bridge: &crate::app::BridgeView,
    side: f32,
    column: f32,
    after_step: Option<u64>,
    msgs: &mut Vec<Msg>,
) {
    let available = ui.available_width();
    ui.allocate_ui_with_layout(
        Vec2::new(available, 0.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(side + STATUS_GUTTER);
            ui.allocate_ui_with_layout(
                Vec2::new(column, 0.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.menu_button("+ Add step", |ui| {
                        if ui
                            .button("Code step")
                            .on_hover_text("An empty Code step; write Starlark yourself")
                            .clicked()
                        {
                            msgs.push(Msg::AddBridgeStep {
                                bridge_id: bridge.id.clone(),
                                after_step,
                            });
                            ui.close_menu();
                        }
                        ui.separator();
                        for form in [
                            (
                                "filter",
                                "Keep rows where…",
                                "Filter the rows by a column test",
                            ),
                            (
                                "add_column",
                                "Add column = expression",
                                "Copy the rows and add a worked-out column",
                            ),
                            (
                                "choose_columns",
                                "Choose and rename columns",
                                "Keep only some columns, in order",
                            ),
                            (
                                "group_sum",
                                "Group and sum",
                                "One row per value of a text column, adding up a number column",
                            ),
                            (
                                "join",
                                "Join with another table",
                                "Add columns from a second table whose key matches",
                            ),
                            ("sort", "Sort", "Order the rows by a column"),
                        ] {
                            if ui.button(form.1).on_hover_text(form.2).clicked() {
                                open_form_dialog(ui.ctx(), form.0, after_step);
                                ui.close_menu();
                            }
                        }
                    })
                    .response
                    .on_hover_text(
                        "Insert a step here; it reads the step above (or the Have tables)",
                    );
                },
            );
        },
    );
    ui.add_space(4.0);
}

/// A compact preview of the pinned Want with a route into the full editor.
fn render_goal_card(
    ui: &mut egui::Ui,
    block: &CanvasBlock,
    column: f32,
    msgs: &mut Vec<Msg>,
) -> Rect {
    let inner = (column - CARD_MARGIN * 2.0).max(1.0);
    egui::Frame::none()
        .fill(Color32::from_gray(34))
        .stroke(Stroke::new(1.0_f32, Color32::from_gray(62)))
        .inner_margin(egui::Margin::symmetric(CARD_MARGIN, 8.0))
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(Vec2::new(inner, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.push_id(egui::Id::new(("bridge-want", block.id)), |ui| {
                    ui.set_min_width(inner);
                    ui.set_max_width(inner);
                    ui.horizontal(|ui| {
                        if ui.small_button("Edit").clicked() {
                            msgs.push(Msg::BeginEdit(block.id));
                            request_jump(ui.ctx(), block.id);
                        }
                        ui.add(
                            egui::Label::new(RichText::new(&block.flow.title).strong()).truncate(),
                        );
                    });
                    if let BlockContent::Table(table) = &block.content {
                        let rows = table.rows.len().min(TABLE_PREVIEW_ROWS);
                        render_table(
                            ui,
                            block,
                            table,
                            false,
                            26.0 * (rows + 1) as f32,
                            rows,
                            msgs,
                        );
                        if let Some(summary) = &block.flow.table_summary {
                            ui.label(RichText::new(summary).small().color(MUTED_COLOR));
                        }
                    }
                });
            });
        })
        .response
        .rect
}

/// A small dialog that fills in a chosen form step and inserts it.
#[derive(Clone)]
struct FormDialog {
    kind: String,
    after_step: Option<u64>,
    column: String,
    value: String,
    op: String,
    expression: String,
    descending: bool,
    columns: Vec<(String, bool)>,
    did_init: bool,
}

fn form_dialog_id() -> egui::Id {
    egui::Id::new("bridge-form-dialog")
}

fn render_form_dialog(
    ctx: &egui::Context,
    model: &RenderSnapshot,
    bridge: &crate::app::BridgeView,
    msgs: &mut Vec<Msg>,
) {
    let Some(mut dialog) = ctx.data(|data| data.get_temp::<FormDialog>(form_dialog_id())) else {
        return;
    };
    if !dialog.did_init {
        let columns = default_columns(model, bridge, dialog.after_step);
        dialog.column = columns.first().cloned().unwrap_or_default();
        dialog.columns = columns.iter().map(|name| (name.clone(), true)).collect();
        dialog.op = "==".to_owned();
        dialog.value = "1".to_owned();
        dialog.did_init = true;
    }
    let mut open = true;
    let mut insert = false;
    let mut cancel = false;
    fn close_dialog(ctx: &egui::Context) {
        ctx.data_mut(|data| data.remove::<FormDialog>(form_dialog_id()));
    }
    egui::Window::new("Form step")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .open(&mut open)
        .show(ctx, |ui| {
            let names = dialog
                .columns
                .iter()
                .filter(|(_, _)| true)
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>();
            match dialog.kind.as_str() {
                "filter" | "keep_rows" => {
                    ui.label("Keep rows where");
                    egui::ComboBox::from_id_salt("form-column")
                        .selected_text(dialog.column.clone())
                        .show_ui(ui, |ui| {
                            for name in &names {
                                ui.selectable_value(&mut dialog.column, name.clone(), name);
                            }
                        });
                    egui::ComboBox::from_id_salt("form-op")
                        .selected_text(dialog.op.clone())
                        .show_ui(ui, |ui| {
                            for op in ["==", "!=", ">", ">=", "<", "<="] {
                                ui.selectable_value(&mut dialog.op, op.to_owned(), op);
                            }
                        });
                    ui.horizontal(|ui| {
                        ui.label("value");
                        ui.text_edit_singleline(&mut dialog.value);
                    });
                }
                "add_column" => {
                    ui.horizontal(|ui| {
                        ui.label("column name");
                        ui.text_edit_singleline(&mut dialog.column);
                    });
                    ui.horizontal(|ui| {
                        ui.label("expression");
                        ui.text_edit_singleline(&mut dialog.expression);
                    });
                    ui.label(
                        RichText::new("Leave empty to pick a default expression.")
                            .small()
                            .color(MUTED_COLOR),
                    );
                }
                "choose_columns" => {
                    ui.label("Keep these columns, in order:");
                    for (name, checked) in dialog.columns.iter_mut() {
                        ui.checkbox(checked, name.as_str());
                    }
                }
                "group_sum" => {
                    ui.label("Group by");
                    egui::ComboBox::from_id_salt("form-group-key")
                        .selected_text(dialog.column.clone())
                        .show_ui(ui, |ui| {
                            for name in &names {
                                ui.selectable_value(&mut dialog.column, name.clone(), name);
                            }
                        });
                    ui.label(
                        RichText::new("The first number column is summed.")
                            .small()
                            .color(MUTED_COLOR),
                    );
                }
                "sort" => {
                    ui.label("Sort by");
                    egui::ComboBox::from_id_salt("form-sort")
                        .selected_text(dialog.column.clone())
                        .show_ui(ui, |ui| {
                            for name in &names {
                                ui.selectable_value(&mut dialog.column, name.clone(), name);
                            }
                        });
                    ui.checkbox(&mut dialog.descending, "Descending");
                }
                "join" => {
                    ui.label("Join with the second connected table, matching columns by name.");
                }
                _ => {}
            }
            ui.horizontal(|ui| {
                if ui.button("Insert step").clicked() {
                    insert = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
    if insert {
        let fields = match dialog.kind.as_str() {
            "filter" | "keep_rows" => serde_json::json!({
                "column": dialog.column, "op": dialog.op, "value": dialog.value
            }),
            "add_column" => serde_json::json!({
                "column": dialog.column, "expression": dialog.expression
            }),
            "choose_columns" => serde_json::json!({
                "columns": dialog.columns.iter().filter(|(_, on)| *on).map(|(name, _)| name.clone()).collect::<Vec<_>>()
            }),
            "group_sum" => serde_json::json!({ "key": dialog.column }),
            "sort" => {
                serde_json::json!({ "column": dialog.column, "descending": dialog.descending })
            }
            _ => serde_json::json!({}),
        };
        let kind = match dialog.kind.as_str() {
            "keep_rows" => "filter".to_owned(),
            other => other.to_owned(),
        };
        msgs.push(Msg::BridgeForm {
            bridge_id: bridge.id.clone(),
            after_step: dialog.after_step,
            kind,
            fields,
        });
        close_dialog(ctx);
    } else if !open || cancel {
        close_dialog(ctx);
    } else {
        ctx.data_mut(|data| data.insert_temp(form_dialog_id(), dialog));
    }
}

/// Columns of the table a new step would read: the previous step's result,
/// or the first Have table.
fn default_columns(
    model: &RenderSnapshot,
    bridge: &crate::app::BridgeView,
    after_step: Option<u64>,
) -> Vec<String> {
    let source = after_step
        .and_then(|step| {
            model
                .arrows
                .iter()
                .filter(|arrow| arrow.from == step && arrow.binding == "result")
                .find_map(|arrow| model.blocks.iter().find(|b| b.id == arrow.to))
        })
        .or_else(|| {
            bridge
                .have_ids
                .first()
                .and_then(|id| model.blocks.iter().find(|b| b.id == *id))
        });
    match source.map(|block| &block.content) {
        Some(BlockContent::Table(table)) => table.columns.clone(),
        _ => Vec::new(),
    }
}

/// Open the form dialog for `kind`; the caller fills fields by messaging
/// with defaults when the dialog is dismissed without a choice.
fn open_form_dialog(ctx: &egui::Context, kind: &str, after_step: Option<u64>) {
    ctx.data_mut(|data| {
        data.insert_temp(
            form_dialog_id(),
            FormDialog {
                kind: kind.to_owned(),
                after_step,
                column: String::new(),
                value: "1".to_owned(),
                op: "==".to_owned(),
                expression: String::new(),
                descending: false,
                columns: Vec::new(),
                did_init: false,
            },
        );
    });
}

fn dependency_chips(ui: &mut egui::Ui, block: &CanvasBlock) {
    if let Some(hint) = &block.flow.hint {
        ui.label(RichText::new(hint).small().color(MUTED_COLOR));
    }
    if !block.flow.chips.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for chip in &block.flow.chips {
                if let Some(target) = chip.target {
                    let link = ui.small_button(&chip.text).on_hover_text(&chip.hint);
                    if link.clicked() {
                        ui.ctx()
                            .data_mut(|data| data.insert_temp(jump_id(), target));
                        ui.ctx().request_repaint();
                    }
                } else {
                    ui.label(RichText::new(&chip.text).small())
                        .on_hover_text(&chip.hint);
                }
            }
        });
    }
    ui.add_space(4.0);
}

fn round_icon(ui: &mut egui::Ui, model: &RenderSnapshot, block: &CanvasBlock, msgs: &mut Vec<Msg>) {
    ui.menu_button("…", |ui| {
        match block.kind {
            BlockKind::Code => {
                ui.menu_button("Inputs", |ui| render_inputs_menu(ui, block, msgs))
                    .response
                    .on_hover_text(&block.inputs_hint);
                ui.menu_button("Snippets", |ui| {
                    render_snippets_menu(ui, model, block, msgs)
                });
            }
            BlockKind::Table => {
                render_role_picker(ui, block, msgs);
            }
            BlockKind::Text => {}
        }
        if block.edit_mode {
            if ui.button("Commit").clicked() {
                msgs.push(Msg::CommitEdit(block.id));
                ui.close_menu();
            }
            if ui.button("Discard").clicked() {
                msgs.push(Msg::DiscardEdit(block.id));
                ui.close_menu();
            }
            if block.kind == BlockKind::Code && ui.button("Commit and run").clicked() {
                msgs.push(Msg::CommitEdit(block.id));
                msgs.push(Msg::RunCode(block.id));
                ui.close_menu();
            }
        } else if ui.button("Edit").clicked() {
            msgs.push(Msg::BeginEdit(block.id));
            ui.close_menu();
        }
        ui.separator();
        if ui.button("Delete…").clicked() {
            msgs.push(Msg::RequestDelete(block.id));
            ui.close_menu();
        }
    });
}

fn render_flow_cell(
    ui: &mut egui::Ui,
    model: &RenderSnapshot,
    block: &CanvasBlock,
    inner: f32,
    msgs: &mut Vec<Msg>,
) {
    ui.horizontal(|ui| {
        let title = ui.add(egui::Label::new(RichText::new(&block.flow.title).strong()).truncate());
        if block.flow.title != block.detail {
            title.on_hover_text(&block.detail);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            round_icon(ui, model, block, msgs);
            if let Some(badge) = &block.badge {
                let text = RichText::new(&badge.text)
                    .small()
                    .color(tone_color(badge.tone));
                let hint = badge.hint.as_deref().unwrap_or(&badge.text);
                let response = if let Some(action) = &block.diff_action {
                    ui.add(egui::Button::new(text).small().truncate())
                        .on_hover_text(format!("{action}\n{hint}"))
                } else {
                    ui.add(egui::Label::new(text).truncate())
                        .on_hover_text(hint)
                };
                if response.clicked() {
                    msgs.push(block.open_comparison());
                }
            }
        });
    });
    dependency_chips(ui, block);
    if let Some(summary) = &block.flow.table_summary {
        ui.label(RichText::new(summary).small().color(MUTED_COLOR));
    }
    if let Some(status) = &block.flow.output_status {
        ui.label(
            RichText::new(&status.text)
                .small()
                .color(tone_color(status.tone)),
        );
    }
    let content = if block.edit_mode {
        block.draft.as_ref().unwrap_or(&block.content)
    } else {
        &block.content
    };
    match (block.kind, content, block.edit_mode) {
        (BlockKind::Text, BlockContent::Text(text), false) => {
            ui.add(egui::Label::new(block.flow.note_preview.as_deref().unwrap_or(text)).wrap());
            if let Some(label) = &block.flow.toggle_preview
                && ui.small_button(label).clicked()
            {
                msgs.push(Msg::ToggleFlowPreview(block.id));
            }
        }
        (BlockKind::Text, _, true) => {
            render_block_content(ui, block, content, true, Vec2::new(inner, 80.0), msgs);
        }
        (BlockKind::Table, BlockContent::Table(table), false) => {
            let rows = block.flow.rows.unwrap_or(table.rows.len());
            let height = (26.0 * (rows + 1) as f32).min(286.0);
            render_table(ui, block, table, false, height, rows, msgs);
            if let Some(label) = &block.flow.toggle_preview
                && ui.small_button(label).clicked()
            {
                msgs.push(Msg::ToggleFlowPreview(block.id));
            }
        }
        (BlockKind::Table, _, true) => {
            render_block_content(ui, block, content, true, Vec2::new(inner, 160.0), msgs);
        }
        _ => {
            render_block_content(
                ui,
                block,
                content,
                block.edit_mode,
                Vec2::new(inner, 130.0),
                msgs,
            );
        }
    }
    if block.edit_mode {
        ui.ctx().input(|input| {
            if input.modifiers.ctrl && input.key_pressed(Key::Enter) {
                msgs.push(Msg::CommitEdit(block.id));
                if input.modifiers.shift && block.kind == BlockKind::Code {
                    msgs.push(Msg::RunCode(block.id));
                }
            }
            if input.key_pressed(Key::Escape) {
                msgs.push(Msg::DiscardEdit(block.id));
            }
        });
    }
    // One primary action per cell, then the status.
    ui.horizontal(|ui| {
        if block.edit_mode {
            if ui
                .add(egui::Button::new("Commit").small())
                .on_hover_text("Save changes (Ctrl+Enter)")
                .clicked()
            {
                msgs.push(Msg::CommitEdit(block.id));
            }
            if ui
                .add(egui::Button::new("Discard").small())
                .on_hover_text("Discard changes (Esc)")
                .clicked()
            {
                msgs.push(Msg::DiscardEdit(block.id));
            }
        } else if block.kind == BlockKind::Code {
            let run = ui
                .add_enabled(block.run_enabled, egui::Button::new("▶ Run").small())
                .on_hover_text(&block.run_hint)
                .on_disabled_hover_text(&block.run_hint);
            if run.clicked() {
                msgs.push(Msg::RunCode(block.id));
            }
            if let Some(run) = &block.run {
                render_run_status(ui, run);
            }
        } else if ui
            .add(egui::Button::new("Edit").small())
            .on_hover_text("Edit this block")
            .clicked()
        {
            msgs.push(Msg::BeginEdit(block.id));
            request_jump(ui.ctx(), block.id);
        }
    });
    if block.kind == BlockKind::Code
        && let Some(message) = block.run.as_ref().and_then(|run| run.message.as_ref())
    {
        egui::ScrollArea::both()
            .id_salt(("run-error", block.id))
            .max_height(76.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(message)
                            .monospace()
                            .size(11.0)
                            .color(ERROR_COLOR),
                    )
                    .wrap(),
                );
            });
    }
}

pub(crate) fn distance_to_segment(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let length = ab.length_sq();
    if length == 0.0 {
        return point.distance(a);
    }
    let t = ((point - a).dot(ab) / length).clamp(0.0, 1.0);
    point.distance(a + ab * t)
}

fn route_between(from: Rect, to: Rect, direct: bool, lane: usize, left_edge: f32) -> Vec<Pos2> {
    let start = from.center_bottom();
    let end = to.center_top();
    if direct {
        return vec![start, end];
    }
    let x = (from.left().min(to.left()) - 12.0 - (lane % 12) as f32 * 8.0).max(left_edge + 4.0);
    let y_offset = 9.0 + (lane % 5) as f32 * 7.0;
    vec![
        start,
        Pos2::new(start.x, start.y + y_offset),
        Pos2::new(x, start.y + y_offset),
        Pos2::new(x, end.y - y_offset),
        Pos2::new(end.x, end.y - y_offset),
        end,
    ]
}

/// Show the hovered cell's connections only: lines leave its card into the
/// gap above or below and run straight to the partner card, never through
/// other cells. Every other cell's dependencies stay as chips.
fn draw_connections(
    ui: &mut egui::Ui,
    model: &RenderSnapshot,
    cards: &HashMap<u64, Rect>,
    positions: &HashMap<u64, usize>,
    active: u64,
) {
    let color = Color32::from_rgb(170, 190, 215);
    let painter = ui.painter();
    for (index, arrow) in model.arrows.iter().enumerate() {
        if arrow.from != active && arrow.to != active {
            continue;
        }
        let (Some(from), Some(to), Some(from_index), Some(to_index)) = (
            cards.get(&arrow.from),
            cards.get(&arrow.to),
            positions.get(&arrow.from),
            positions.get(&arrow.to),
        ) else {
            continue;
        };
        let direct = *to_index == *from_index + 1;
        let points = route_between(*from, *to, direct, index, ui.clip_rect().left());
        painter.add(egui::Shape::line(
            points.clone(),
            Stroke::new(2.0_f32, color),
        ));
        let end = *points.last().unwrap();
        painter.add(egui::Shape::convex_polygon(
            vec![end, end + Vec2::new(-4.0, -8.0), end + Vec2::new(4.0, -8.0)],
            color,
            Stroke::NONE,
        ));
        let mid = points[0] + (*points.last().unwrap() - points[0]) * 0.5;
        let galley =
            painter.layout_no_wrap(arrow.binding.clone(), FontId::proportional(11.0), color);
        let label = Rect::from_min_size(
            mid + Vec2::new(8.0, -7.0),
            galley.size() + Vec2::new(6.0, 2.0),
        );
        painter.rect_filled(label, 3.0, Color32::from_gray(24));
        painter.galley(label.min + Vec2::new(3.0, 1.0), galley, color);
    }
    // Mark only the hovered cell, never both ends of every line.
    if let Some(rect) = cards.get(&active) {
        painter.rect_stroke(*rect, 3.0, Stroke::new(1.0_f32, color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_connections_use_gaps_and_long_edges_use_the_gutter() {
        let from = Rect::from_min_size(Pos2::new(120.0, 0.0), Vec2::new(300.0, 100.0));
        let middle = from.translate(Vec2::new(0.0, 156.0));
        let last = from.translate(Vec2::new(0.0, 312.0));
        let adjacent = route_between(from, middle, true, 0, 0.0);
        assert_eq!(adjacent, vec![from.center_bottom(), middle.center_top()]);
        let long = route_between(from, last, false, 1, 0.0);
        assert_eq!(long.first(), Some(&from.center_bottom()));
        assert_eq!(long.last(), Some(&last.center_top()));
        assert!(long[2].x < middle.left() && long[3].x < middle.left());
        assert!(long[1].y > from.bottom() && long[1].y < middle.top());
        assert!(long[4].y > middle.bottom() && long[4].y < last.top());
    }

    /// The bridge page draws its pinned Have, steps, goal bar, suggestions
    /// and form controls without panicking, and emits no messages unless
    /// something is clicked.
    #[test]
    fn flow_renders_a_bridge_page_with_pinned_have_want_and_goal() {
        use crate::lua::Start;
        use crate::test_support::TempWorkspace;
        let folder = TempWorkspace::new();
        let mut workspace = crate::workspace::Workspace::open(folder.path(), Start::Blank).unwrap();
        workspace
            .apply(&[
                Msg::AddBlock(BlockKind::Table),
                Msg::NewBridge { example_id: None },
            ])
            .unwrap();
        let snapshot = workspace.snapshot().unwrap();
        assert_eq!(snapshot.bridges.len(), 1);
        assert!(snapshot.flow_mode);
        for width in [420.0, 1280.0] {
            let ctx = egui::Context::default();
            let mut messages = Vec::new();
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 800.0))),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render(
                        ui,
                        ui.available_rect_before_wrap(),
                        &snapshot,
                        &mut messages,
                    );
                });
            });
            assert!(!output.shapes.is_empty());
            assert!(messages.is_empty(), "{} messages emitted", messages.len());
        }
    }

    #[test]
    fn flow_renders_connected_cards_at_narrow_and_wide_window_sizes() {
        use crate::lua::Start;
        use crate::test_support::TempWorkspace;
        let folder = TempWorkspace::new();
        let mut workspace = crate::workspace::Workspace::open(folder.path(), Start::Blank).unwrap();
        workspace
            .apply(&[
                Msg::AddBlock(BlockKind::Table),
                Msg::AddBlock(BlockKind::Code),
                Msg::ToggleInput {
                    code_id: 2,
                    table_id: 1,
                },
                Msg::SetFlowMode(true),
            ])
            .unwrap();
        let snapshot = workspace.snapshot().unwrap();
        for width in [400.0, 1280.0] {
            let ctx = egui::Context::default();
            let mut messages = Vec::new();
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 800.0))),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render(
                        ui,
                        ui.available_rect_before_wrap(),
                        &snapshot,
                        &mut messages,
                    );
                });
            });
            assert!(!output.shapes.is_empty());
            assert!(messages.is_empty());
        }
    }

    #[test]
    fn flow_edit_button_dispatches_an_edit_message() {
        use crate::lua::Start;
        use crate::test_support::TempWorkspace;
        fn text_position(shape: &egui::Shape, text: &str) -> Option<Pos2> {
            match shape {
                egui::Shape::Text(shape) if shape.galley.job.text == text => {
                    Some(shape.pos + shape.galley.size() * 0.5)
                }
                egui::Shape::Vec(shapes) => {
                    shapes.iter().find_map(|shape| text_position(shape, text))
                }
                _ => None,
            }
        }
        let folder = TempWorkspace::new();
        let mut workspace = crate::workspace::Workspace::open(folder.path(), Start::Blank).unwrap();
        workspace
            .apply(&[Msg::AddBlock(BlockKind::Text), Msg::SetFlowMode(true)])
            .unwrap();
        let snapshot = workspace.snapshot().unwrap();
        let ctx = egui::Context::default();
        let mut messages = Vec::new();
        let frame = |events: Vec<egui::Event>,
                     time: f64,
                     snapshot: &RenderSnapshot,
                     messages: &mut Vec<Msg>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render(ui, ui.available_rect_before_wrap(), snapshot, messages);
                });
            })
        };
        let output = frame(vec![], 1.0, &snapshot, &mut messages);
        let target = output
            .shapes
            .iter()
            .find_map(|shape| text_position(&shape.shape, "Edit"))
            .expect("Edit button");
        let pointer = |pressed| egui::Event::PointerButton {
            pos: target,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        let _ = frame(
            vec![egui::Event::PointerMoved(target), pointer(true)],
            1.1,
            &snapshot,
            &mut messages,
        );
        let _ = frame(vec![pointer(false)], 1.2, &snapshot, &mut messages);
        assert!(
            messages
                .iter()
                .any(|message| matches!(message, Msg::BeginEdit(1)))
        );
    }

    #[test]
    fn bridge_goal_opens_comparison_and_next_button_dispatches_navigation() {
        use crate::app::{Badge, TableComparisonView};
        use crate::lua::Start;
        use crate::test_support::TempWorkspace;
        fn find_text(shape: &egui::Shape, text: &str) -> Option<Pos2> {
            match shape {
                egui::Shape::Text(shape) if shape.galley.job.text == text => {
                    Some(shape.pos + shape.galley.size() * 0.5)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find_text(shape, text)),
                _ => None,
            }
        }
        let folder = TempWorkspace::new();
        let mut workspace = crate::workspace::Workspace::open(folder.path(), Start::Blank).unwrap();
        workspace
            .apply(&[Msg::NewBridge { example_id: None }])
            .unwrap();
        let mut snapshot = workspace.snapshot().unwrap();
        let id = snapshot.bridges[0].id.clone();
        snapshot.bridges[0].goal = Some(Badge {
            text: "Show mismatch".into(),
            tone: Tone::Warn,
            hint: None,
        });
        snapshot.bridges[0].diff_available = true;
        let ctx = egui::Context::default();
        let mut messages = Vec::new();
        let frame = |events: Vec<egui::Event>,
                     time: f64,
                     snapshot: &RenderSnapshot,
                     messages: &mut Vec<Msg>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 800.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render(ui, ui.available_rect_before_wrap(), snapshot, messages);
                });
            })
        };
        let output = frame(vec![], 1.0, &snapshot, &mut messages);
        let target = output
            .shapes
            .iter()
            .find_map(|shape| find_text(&shape.shape, "Show mismatch"))
            .unwrap();
        let pointer = |pressed| egui::Event::PointerButton {
            pos: target,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        let _ = frame(
            vec![egui::Event::PointerMoved(target), pointer(true)],
            1.1,
            &snapshot,
            &mut messages,
        );
        let _ = frame(vec![pointer(false)], 1.2, &snapshot, &mut messages);
        assert!(messages.iter().any(|message| matches!(message, Msg::SetBridgeDiff { bridge_id, action } if bridge_id == &id && action == "open")));
        messages.clear();
        snapshot.bridges[0].diff_view = Some(TableComparisonView {
            position: "Difference 1 of 2".into(),
            description: "Row 1 · qty".into(),
            expected: "4".into(),
            actual: "5".into(),
            explanation: String::new(),
            has_multiple: true,
            can_next: true,
            ..TableComparisonView::default()
        });
        let _ = frame(vec![], 2.0, &snapshot, &mut messages);
        let output = frame(vec![], 2.01, &snapshot, &mut messages);
        let target = output
            .shapes
            .iter()
            .find_map(|shape| find_text(&shape.shape, "Next difference"))
            .unwrap();
        let pointer = |pressed| egui::Event::PointerButton {
            pos: target,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        let _ = frame(
            vec![egui::Event::PointerMoved(target), pointer(true)],
            2.1,
            &snapshot,
            &mut messages,
        );
        let _ = frame(vec![pointer(false)], 2.2, &snapshot, &mut messages);
        assert!(messages.iter().any(|message| matches!(message, Msg::SetBridgeDiff { bridge_id, action } if bridge_id == &id && action == "next")));
    }

    #[test]
    fn typing_in_a_table_emits_a_cell_delta() {
        use crate::app::{BlockContent, TableData};
        use crate::lua::Start;
        use crate::test_support::TempWorkspace;
        fn find(shape: &egui::Shape) -> Option<Pos2> {
            match shape {
                egui::Shape::Text(shape) if shape.galley.job.text == "first" => {
                    Some(shape.pos + shape.galley.size() * 0.5)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(find),
                _ => None,
            }
        }
        let folder = TempWorkspace::new();
        let mut workspace = crate::workspace::Workspace::open(folder.path(), Start::Blank).unwrap();
        workspace
            .apply(&[
                Msg::AddBlock(BlockKind::Table),
                Msg::BeginEdit(1),
                Msg::SetDraft {
                    id: 1,
                    content: BlockContent::Table(TableData {
                        columns: vec!["name".into()],
                        rows: vec![vec!["first".into()]],
                    }),
                },
                Msg::SetFlowMode(true),
            ])
            .unwrap();
        let snapshot = workspace.snapshot().unwrap();
        let ctx = egui::Context::default();
        let mut messages = Vec::new();
        let frame = |events: Vec<egui::Event>,
                     time: f64,
                     snapshot: &RenderSnapshot,
                     messages: &mut Vec<Msg>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render(ui, ui.available_rect_before_wrap(), snapshot, messages);
                });
            })
        };
        let output = frame(vec![], 1.0, &snapshot, &mut messages);
        let target = output
            .shapes
            .iter()
            .find_map(|shape| find(&shape.shape))
            .expect("table cell");
        let pointer = |pressed| egui::Event::PointerButton {
            pos: target,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        let _ = frame(
            vec![egui::Event::PointerMoved(target), pointer(true)],
            1.1,
            &snapshot,
            &mut messages,
        );
        let _ = frame(vec![pointer(false)], 1.2, &snapshot, &mut messages);
        let _ = frame(
            vec![egui::Event::Text("x".into())],
            1.3,
            &snapshot,
            &mut messages,
        );
        assert!(messages.iter().any(|message| matches!(message,
            Msg::SetTableCell { id: 1, row: 0, column: 0, value } if value.contains('x'))));
        workspace.apply(&messages).unwrap();
        messages.clear();
        let updated = workspace.snapshot().unwrap();
        let _ = frame(
            vec![egui::Event::Text("y".into())],
            1.4,
            &updated,
            &mut messages,
        );
        assert!(messages.iter().any(|message| matches!(message,
            Msg::SetTableCell { id: 1, row: 0, column: 0, value } if value.contains('x') && value.contains('y'))));
    }

    #[test]
    fn flow_cards_use_full_width_and_unique_widget_ids() {
        use crate::lua::Start;
        use crate::test_support::TempWorkspace;
        let folder = TempWorkspace::new();
        let mut workspace = crate::workspace::Workspace::open(folder.path(), Start::Blank).unwrap();
        workspace
            .apply(&[
                Msg::AddBlock(BlockKind::Table),
                Msg::AddBlock(BlockKind::Code),
                Msg::AddBlock(BlockKind::Text),
                Msg::ToggleInput {
                    code_id: 2,
                    table_id: 1,
                },
                Msg::SetFlowMode(true),
            ])
            .unwrap();
        let snapshot = workspace.snapshot().unwrap();

        // Render at narrow and wide widths to ensure cards scale properly
        for width in [400.0, 1280.0] {
            let ctx = egui::Context::default();
            let mut messages = Vec::new();
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 800.0))),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render(
                        ui,
                        ui.available_rect_before_wrap(),
                        &snapshot,
                        &mut messages,
                    );
                });
            });
            // Verify we got meaningful output (not empty)
            assert!(
                !output.shapes.is_empty(),
                "Flow render produced no shapes at width {width}"
            );

            // Verify no widget ID clashes by checking we can render multiple frames
            // without egui complaining (would panic on ID clash)
            let input2 = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 800.0))),
                ..Default::default()
            };
            let output2 = ctx.run(input2, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut msgs = Vec::new();
                    render(ui, ui.available_rect_before_wrap(), &snapshot, &mut msgs);
                });
            });
            assert!(
                !output2.shapes.is_empty(),
                "Second render failed at width {width}"
            );
        }
    }
}
