//! A scrollable dependency-ordered projection of the same Lua document.

use std::collections::HashMap;

use egui::{Color32, FontId, Key, Pos2, Rect, RichText, Stroke, Vec2};

use crate::app::{CanvasBlock, Msg, RenderSnapshot};
use crate::canvas::{render_block_content, render_code_footer};
use crate::cas::BlockKind;

const GAP: f32 = 56.0;
const GUTTER: f32 = 120.0;

pub fn render(ui: &mut egui::Ui, rect: Rect, model: &RenderSnapshot, msgs: &mut Vec<Msg>) {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(*ui.layout()));
    child.set_clip_rect(rect);
    egui::ScrollArea::vertical()
        .id_salt("flow-scroll")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            let gutter = (ui.available_width() * 0.2).clamp(36.0, GUTTER);
            let width = (ui.available_width() - gutter * 2.0).clamp(160.0, 720.0);
            let margin = (ui.available_width() - width) * 0.5;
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
                let row = ui.horizontal(|ui| {
                    ui.add_space(margin);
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
                            ui.set_width((width - 20.0).max(140.0));
                            ui.horizontal(|ui| {
                                ui.strong(&block.label);
                                if let Some(badge) = &block.badge {
                                    ui.label(
                                        RichText::new(&badge.text)
                                            .color(Color32::from_rgb(110, 190, 140)),
                                    )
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
                            ui.separator();
                            for line in &block.input_strip {
                                ui.label(RichText::new(line).monospace().small())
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
                            let (edited, changed) = render_block_content(
                                ui,
                                block,
                                content,
                                block.edit_mode,
                                Vec2::new(ui.available_width(), height),
                            );
                            if changed {
                                msgs.push(Msg::SetDraft {
                                    id: block.id,
                                    content: edited,
                                });
                            }
                            if block.kind == BlockKind::Code {
                                render_code_footer(ui, model, block, msgs);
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
                        })
                        .response
                        .rect
                });
                cards.insert(*id, row.inner);
                ui.add_space(GAP);
            }
            draw_connections(ui, model, &cards, &positions);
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
        let start = Pos2::new(from.center().x, from.bottom());
        let end = Pos2::new(to.center().x, to.top());
        let points = if direct {
            vec![start, end]
        } else {
            let lane = (index % 12) as f32;
            let x = from.left().min(to.left()) - 12.0 - lane * 8.0;
            let y_offset = 9.0 + (index % 5) as f32 * 7.0;
            vec![
                start,
                Pos2::new(start.x, start.y + y_offset),
                Pos2::new(x, start.y + y_offset),
                Pos2::new(x, end.y - y_offset),
                Pos2::new(end.x, end.y - y_offset),
                end,
            ]
        };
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
