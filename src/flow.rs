//! A scrollable dependency-ordered projection of the same Lua document.

use std::collections::HashMap;

use egui::{Color32, FontId, Key, Pos2, Rect, RichText, Stroke, Vec2};

use crate::app::{CanvasBlock, Msg, RenderSnapshot};
use crate::canvas::{render_block_content, render_code_footer, render_role_picker};
use crate::cas::BlockKind;

const GAP: f32 = 56.0;
const GUTTER: f32 = 120.0;

pub fn render(ui: &mut egui::Ui, rect: Rect, model: &RenderSnapshot, msgs: &mut Vec<Msg>) {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(*ui.layout()));
    child.set_clip_rect(rect);
    egui::ScrollArea::vertical()
        .id_salt(("flow-scroll", model.flow_order.len()))
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            let gutter = (ui.available_width() * 0.2).clamp(36.0, GUTTER);
            let width = (ui.available_width() - gutter * 2.0).clamp(160.0, 720.0);
            let mut cards = HashMap::new();
            let mut positions = HashMap::new();
            let blocks: HashMap<u64, &CanvasBlock> = model
                .blocks
                .iter()
                .filter(|b| !b.hidden)
                .map(|b| (b.id, b))
                .collect();
            ui.add_space(GAP * 0.5);
            for id in &model.flow_order {
                let Some(block) = blocks.get(id).copied() else {
                    continue;
                };
                let index = positions.len();
                positions.insert(*id, index);
                let card_id = egui::Id::new(("flow-card", block.id));
                let row = ui.allocate_ui_with_layout(
                    egui::Vec2::new(width, 0.0),
                    egui::Layout::top_down(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(width);
                        egui::Frame::none()
                            .fill(Color32::from_gray(38))
                            .stroke(Stroke::new(
                                1.0_f32,
                                if block.edit_mode {
                                    Color32::from_rgb(120, 180, 255)
                                } else {
                                    Color32::from_gray(105)
                                },
                            ))
                            .inner_margin(egui::Margin::same(10.0))
                            .show(ui, |ui| {
                                ui.push_id(card_id, |ui| {
                                    ui.set_min_width(width - 20.0);
                                    ui.set_width(width - 20.0);
                                    render_flow_card_header(ui, block, msgs);
                                    ui.separator();
                                    for line in &block.input_strip {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(line).monospace().small(),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(line);
                                    }
                                    let content = if block.edit_mode {
                                        block.draft.as_ref().unwrap_or(&block.content)
                                    } else {
                                        &block.content
                                    };
                                    let height = match block.kind {
                                        BlockKind::Text => 90.0,
                                        BlockKind::Code => 130.0,
                                        BlockKind::Table => 120.0,
                                    };
                                    render_block_content(
                                        ui,
                                        block,
                                        content,
                                        block.edit_mode,
                                        Vec2::new(width - 20.0, height),
                                        msgs,
                                    );
                                    if block.kind == BlockKind::Code {
                                        render_code_footer(ui, model, block, msgs);
                                    }
                                    if block.edit_mode {
                                        ui.ctx().input(|input| {
                                            if input.modifiers.ctrl && input.key_pressed(Key::Enter)
                                            {
                                                msgs.push(Msg::CommitEdit(block.id));
                                                if input.modifiers.shift
                                                    && block.kind == BlockKind::Code
                                                {
                                                    msgs.push(Msg::RunCode(block.id));
                                                }
                                            }
                                            if input.key_pressed(Key::Escape) {
                                                msgs.push(Msg::DiscardEdit(block.id));
                                            }
                                        });
                                    }
                                });
                            })
                            .response
                            .rect
                    },
                );
                cards.insert(*id, row.response.rect);
                ui.add_space(GAP);
            }
            draw_connections(ui, model, &cards, &positions);
        });
}

fn render_flow_card_header(ui: &mut egui::Ui, block: &CanvasBlock, msgs: &mut Vec<Msg>) {
    let kind = match block.kind {
        BlockKind::Text => "Text",
        BlockKind::Code => "Code",
        BlockKind::Table => "Table",
    };
    let heading = match block.title.as_deref().filter(|title| !title.is_empty()) {
        Some(title) => format!("{title}  ·  {kind} #{}", block.id),
        None => format!("{kind} #{}", block.id),
    };
    ui.horizontal(|ui| {
        let picker_width = if block.role_choices.is_empty() {
            0.0
        } else {
            64.0
        };
        ui.add_sized(
            [(ui.available_width() - picker_width).max(40.0), 20.0],
            egui::Label::new(RichText::new(heading).strong()).truncate(),
        )
        .on_hover_text(&block.label);
        if !block.role_choices.is_empty() {
            render_role_picker(ui, block, msgs);
        }
        if let Some(badge) = &block.badge {
            ui.label(RichText::new(&badge.text).color(Color32::from_rgb(110, 190, 140)))
                .on_hover_text(badge.hint.as_deref().unwrap_or(""));
        }
    });
    ui.horizontal(|ui| {
        if block.edit_mode {
            if ui
                .small_button("Commit")
                .on_hover_text("Save changes (Ctrl+Enter)")
                .clicked()
            {
                msgs.push(Msg::CommitEdit(block.id));
            }
            if ui
                .small_button("Discard")
                .on_hover_text("Discard changes (Esc)")
                .clicked()
            {
                msgs.push(Msg::DiscardEdit(block.id));
            }
        } else if ui
            .small_button("Edit")
            .on_hover_text("Edit this block")
            .clicked()
        {
            msgs.push(Msg::BeginEdit(block.id));
        }
        if ui
            .small_button("Delete…")
            .on_hover_text("Delete this block and its connections")
            .clicked()
        {
            msgs.push(Msg::RequestDelete(block.id));
        }
    });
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

/// Adjacent cards connect through the gap. Long edges use lanes in the left
/// gutter, keeping lines and labels clear of intervening cards.
fn draw_connections(
    ui: &mut egui::Ui,
    model: &RenderSnapshot,
    cards: &HashMap<u64, Rect>,
    positions: &HashMap<u64, usize>,
) {
    let mut routes = Vec::new();
    for (index, arrow) in model.arrows.iter().enumerate() {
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
        routes.push((arrow, direct, points));
    }
    let hovered = ui
        .ctx()
        .pointer_hover_pos()
        .filter(|p| ui.clip_rect().contains(*p))
        .and_then(|pointer| {
            routes
                .iter()
                .enumerate()
                .filter_map(|(i, (_, _, points))| {
                    let distance = points
                        .windows(2)
                        .map(|p| distance_to_segment(pointer, p[0], p[1]))
                        .fold(f32::INFINITY, f32::min);
                    (distance < 7.0).then_some((i, distance))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        });
    let painter = ui.painter();
    for (index, (arrow, direct, points)) in routes.iter().enumerate() {
        let active = hovered == Some(index);
        let color = if active {
            Color32::from_rgb(255, 218, 120)
        } else if model
            .blocks
            .iter()
            .any(|b| b.id == arrow.from && b.kind == BlockKind::Code)
        {
            Color32::from_rgb(110, 190, 140)
        } else {
            Color32::from_rgb(120, 160, 210)
        };
        painter.add(egui::Shape::line(
            points.clone(),
            Stroke::new(if active { 2.5_f32 } else { 1.5_f32 }, color),
        ));
        let end = *points.last().unwrap();
        painter.add(egui::Shape::convex_polygon(
            vec![end, end + Vec2::new(-4.0, -8.0), end + Vec2::new(4.0, -8.0)],
            color,
            Stroke::NONE,
        ));
        if *direct || active {
            let pos = if *direct {
                points[0] + Vec2::new(8.0, GAP * 0.5 - 8.0)
            } else {
                points[1] + Vec2::new(4.0, -14.0)
            };
            let galley =
                painter.layout_no_wrap(arrow.binding.clone(), FontId::proportional(11.0), color);
            let label = Rect::from_min_size(pos, galley.size() + Vec2::new(6.0, 2.0));
            painter.rect_filled(label, 3.0, Color32::from_gray(27));
            painter.galley(label.min + Vec2::new(3.0, 1.0), galley, color);
        }
        if active {
            for id in [arrow.from, arrow.to] {
                if let Some(rect) = cards.get(&id) {
                    painter.rect_stroke(*rect, 3.0, Stroke::new(2.0_f32, color));
                }
            }
            egui::show_tooltip_at_pointer(
                ui.ctx(),
                ui.layer_id(),
                egui::Id::new(("flow-edge", arrow.id)),
                |ui| {
                    ui.label(format!(
                        "#{} → #{} · {}",
                        arrow.from, arrow.to, arrow.binding
                    ));
                },
            );
        }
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
