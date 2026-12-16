//! Side-by-side rendering of the Lua comparison snapshot.

use egui::{Align, Layout, RichText, Vec2};

use crate::app::{
    BlockContent, CanvasBlock, Msg, RenderSnapshot, TableComparisonView, TableData, TableDiffMarks,
};
use crate::canvas::{TABLE_CELL_WIDTH, TABLE_ROW_HEIGHT, aligned_cell};

pub(crate) fn show(ctx: &egui::Context, model: &RenderSnapshot, msgs: &mut Vec<Msg>) {
    show_want(ctx, model, msgs);
    for bridge in &model.bridges {
        show_bridge(ctx, model, bridge, msgs);
    }
}

pub(crate) fn show_want(ctx: &egui::Context, model: &RenderSnapshot, msgs: &mut Vec<Msg>) {
    if let Some(diff) = &model.want_diff_view
        && let Some(id) = diff.expected_id
    {
        render_comparison(
            ctx,
            model,
            egui::Id::new(("want-diff", id)),
            diff,
            |action| {
                msgs.push(Msg::SetWantDiff {
                    id,
                    action: action.into(),
                });
            },
        );
    }
}

fn show_bridge(
    ctx: &egui::Context,
    model: &RenderSnapshot,
    bridge: &crate::app::BridgeView,
    msgs: &mut Vec<Msg>,
) {
    if let Some(diff) = &bridge.diff_view {
        render_comparison(
            ctx,
            model,
            egui::Id::new(("bridge-diff", &bridge.id)),
            diff,
            |action| {
                msgs.push(Msg::SetBridgeDiff {
                    bridge_id: bridge.id.clone(),
                    action: action.into(),
                });
            },
        );
    }
}

fn render_comparison(
    ctx: &egui::Context,
    model: &RenderSnapshot,
    id: egui::Id,
    diff: &TableComparisonView,
    mut navigate: impl FnMut(&str),
) {
    let mut open = true;
    let width = (ctx.screen_rect().width() - 24.0).clamp(160.0, 840.0);
    egui::Window::new("Compare expected and actual")
        .id(id)
        .open(&mut open)
        .collapsible(false)
        .default_width(width)
        .max_width(width)
        .show(ctx, |ui| {
            ui.label(RichText::new(&diff.position).small());
            ui.label(RichText::new(&diff.description).strong());
            let blocks = [diff.expected_id, diff.actual_id]
                .map(|id| id.and_then(|id| model.blocks.iter().find(|block| block.id == id)));
            let pane_width = (ui.available_width() - 2.0 * ui.spacing().item_spacing.x) * 0.5;
            ui.horizontal_top(|ui| {
                for (label, value, block) in [
                    ("Expected", &diff.expected, blocks[0]),
                    ("Actual", &diff.actual, blocks[1]),
                ] {
                    ui.allocate_ui_with_layout(
                        Vec2::new(pane_width, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(pane_width);
                            let name = block
                                .and_then(|block| block.title.as_deref())
                                .filter(|title| !title.is_empty());
                            ui.label(
                                RichText::new(name.map_or_else(
                                    || label.to_owned(),
                                    |name| format!("{label} · {name}"),
                                ))
                                .strong(),
                            );
                            ui.add(egui::Label::new(value).wrap());
                        },
                    );
                }
            });
            if !diff.explanation.is_empty() {
                ui.label(&diff.explanation);
            }
            if diff.has_multiple {
                ui.horizontal_wrapped(|ui| {
                    for (label, action, enabled) in [
                        ("Previous difference", "previous", diff.can_previous),
                        ("Next difference", "next", diff.can_next),
                    ] {
                        if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                            navigate(action);
                        }
                    }
                });
            }
            if let [Some(expected), Some(actual)] = blocks
                && let (BlockContent::Table(expected_table), BlockContent::Table(actual_table)) =
                    (&expected.content, &actual.content)
            {
                let destination = (&diff.revision, &diff.position);
                let destination_id = id.with("destination");
                let changed = ctx.data_mut(|data| {
                    if data.get_temp::<egui::Id>(destination_id) == Some(id.with(destination)) {
                        false
                    } else {
                        data.insert_temp(destination_id, id.with(destination));
                        true
                    }
                });
                let height = (ctx.screen_rect().height() * 0.38).clamp(90.0, 320.0);
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt(id.with("rows"))
                    .max_height(height)
                    .auto_shrink([false, true]);
                if changed {
                    let pitch = TABLE_ROW_HEIGHT + ui.spacing().item_spacing.y;
                    scroll = scroll.vertical_scroll_offset(
                        diff.row
                            .map_or(0.0, |row| row.saturating_sub(1) as f32 * pitch),
                    );
                }
                scroll.show_rows(
                    ui,
                    TABLE_ROW_HEIGHT,
                    expected_table.rows.len().max(actual_table.rows.len()) + 1,
                    |ui, rows| {
                        let pane_width = (ui.available_width() - ui.spacing().item_spacing.x) * 0.5;
                        ui.horizontal_top(|ui| {
                            for (block, table, marks, column) in [
                                (
                                    expected,
                                    expected_table,
                                    &diff.expected_marks,
                                    diff.expected_column,
                                ),
                                (actual, actual_table, &diff.actual_marks, diff.actual_column),
                            ] {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(pane_width, 0.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_width(pane_width);
                                        let mut scroll = egui::ScrollArea::horizontal()
                                            .id_salt((id, block.id))
                                            .max_width(pane_width)
                                            .auto_shrink([false, true]);
                                        if changed {
                                            let pitch =
                                                TABLE_CELL_WIDTH + ui.spacing().item_spacing.x;
                                            scroll = scroll.horizontal_scroll_offset(
                                                column.map_or(0.0, |column| column as f32 * pitch),
                                            );
                                        }
                                        scroll.show(ui, |ui| {
                                            render_comparison_rows(
                                                ui,
                                                block,
                                                table,
                                                marks,
                                                rows.clone(),
                                                diff.row,
                                                column,
                                            );
                                        });
                                    },
                                );
                            }
                        });
                    },
                );
            }
        });
    if !open {
        ctx.data_mut(|data| data.remove::<egui::Id>(id.with("destination")));
        navigate("close");
    }
}

fn render_comparison_rows(
    ui: &mut egui::Ui,
    block: &CanvasBlock,
    table: &TableData,
    marks: &TableDiffMarks,
    rows: std::ops::Range<usize>,
    selected_row: Option<usize>,
    selected_column: Option<usize>,
) {
    for index in rows {
        let row = index.checked_sub(1);
        ui.horizontal(|ui| {
            let label = row.map_or_else(|| "Row".into(), |row| (row + 1).to_string());
            ui.add_sized(
                [38.0, TABLE_ROW_HEIGHT],
                egui::Label::new(RichText::new(label).small()).truncate(),
            );
            let row_mark = row.and_then(|row| marks.row(row));
            if let Some(row) = row
                && row >= table.rows.len()
            {
                let text = row_mark.map_or("Missing row", |mark| mark.text.as_str());
                aligned_cell(
                    ui,
                    RichText::new(text),
                    false,
                    row_mark,
                    false,
                    Some(row) == selected_row,
                );
                return;
            }
            let cell_marks = row.map_or(&[][..], |row| marks.row_cells(row));
            for (column, heading) in table.columns.iter().enumerate() {
                let text = match row {
                    None => RichText::new(heading).strong(),
                    Some(row) => {
                        RichText::new(table.rows[row].get(column).map_or("", String::as_str))
                            .monospace()
                    }
                };
                let mark = cell_marks
                    .iter()
                    .find(|mark| mark.column == column)
                    .map(|mark| &mark.badge)
                    .or(row_mark)
                    .or_else(|| marks.column(column));
                aligned_cell(
                    ui,
                    text,
                    block.numeric_columns.get(column).copied().unwrap_or(false),
                    mark,
                    row.is_some(),
                    selected_row == row
                        && selected_column.is_none_or(|selected| column == selected),
                );
            }
        });
    }
}
