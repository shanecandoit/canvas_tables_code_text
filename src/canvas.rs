//! The spatial canvas: camera (pan + zoom), world→screen transforms, the
//! dot-grid/origin backdrop, and the movable/resizable text boxes.
//!
//! Panning model (as in Excalidraw): boxes live in unbounded *world*
//! coordinates (`(0, 0)` is the origin; everything is beneath/right of
//! it). The camera has an offset and zoom. Pan gestures change the offset;
//! zoom gestures change the zoom factor. World data never moves.
//!
//! Rendering emits `Msg`s; it never mutates the model.

use egui::{
    Align2, Color32, CursorIcon, FontId, Key, PointerButton, Pos2, Rect, Sense, Stroke, Vec2,
};

use crate::app::{BlockContent, CanvasBlock, Msg, RenderSnapshot};
use crate::cas::BlockKind;

/// Camera with offset and zoom. World `(0, 0)` maps to
/// `canvas_min + offset` at zoom 1.0.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Camera {
    pub zoom: f32,
    pub offset: Vec2,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            offset: Vec2::new(20.0, 20.0),
            zoom: 1.0,
        }
    }
}

impl Camera {
    pub fn pan_by(&mut self, delta: Vec2) {
        self.offset += delta;
    }

    pub fn zoom_by(&mut self, _factor: f32, _center_screen: Pos2, _canvas_min: Pos2) {
        // Zoom disabled
    }

    pub fn origin_screen(&self, canvas_min: Pos2) -> Pos2 {
        canvas_min + self.offset
    }

    pub fn world_to_screen(&self, canvas_min: Pos2, world: Pos2) -> Pos2 {
        self.origin_screen(canvas_min) + (world.to_vec2() * self.zoom)
    }

    pub fn screen_to_world(&self, canvas_min: Pos2, screen: Pos2) -> Pos2 {
        let v = (screen - self.origin_screen(canvas_min)) / self.zoom;
        Pos2::new(v.x, v.y)
    }

    pub fn effective(&self, extra: Vec2) -> Camera {
        Camera {
            offset: self.offset + extra,
            zoom: self.zoom,
        }
    }
}

pub fn render(ui: &mut egui::Ui, model: &RenderSnapshot, msgs: &mut Vec<Msg>) {
    let rect = ui.available_rect_before_wrap();

    // --- Pan gestures ----------------------------------------------------
    let (mut pan_delta, panning, space_down) = ui.ctx().input(|i| {
        let middle_down = i.pointer.button_down(PointerButton::Middle);
        let space = i.key_down(Key::Space);
        let panning = middle_down || (space && i.pointer.primary_down());
        let mut delta = if panning {
            i.pointer.delta()
        } else {
            Vec2::ZERO
        };
        if i.pointer.hover_pos().is_some_and(|p| rect.contains(p)) {
            delta += i.smooth_scroll_delta;
        }
        (delta, panning, space)
    });

    // --- Zoom gestures ---------------------------------------------------
    // Zoom disabled - no operation

    let origin = model.camera.origin_screen(rect.min);
    let origin_response = ui.interact(
        Rect::from_center_size(origin, Vec2::splat(20.0)),
        egui::Id::new("canvas-origin-handle"),
        Sense::drag(),
    );
    let origin_drag = origin_response.dragged() && !panning;
    if origin_drag {
        pan_delta += ui.ctx().input(|input| input.pointer.delta());
    }

    if panning || origin_drag {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if origin_response.hovered() || space_down {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
    if pan_delta != Vec2::ZERO {
        msgs.push(Msg::PanBy(pan_delta));
    }

    let camera = model.camera.effective(pan_delta);
    let suppress_block_drag = panning || origin_drag;

    let painter = ui.painter_at(rect);
    draw_grid_and_origin(&painter, &rect, &camera);

    // --- Boxes -----------------------------------------------------------
    for b in &model.blocks {
        if b.hidden {
            continue;
        }
        let mut interacted = false;

        let screen_pos = camera.world_to_screen(rect.min, b.pos);
        let screen_size = Vec2::new(b.size.x * camera.zoom, b.size.y * camera.zoom);

        egui::Area::new(egui::Id::new(format!("block-{}", b.id)))
            .fixed_pos(screen_pos)
            .constrain(false)
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                let frame_color = if b.edit_mode {
                    Color32::from_rgb(120, 180, 255)
                } else {
                    Color32::from_gray(110)
                };
                egui::Frame::none()
                    .fill(Color32::from_gray(38))
                    .stroke(Stroke::new(1.0, frame_color))
                    .inner_margin(egui::Margin::same(8.0))
                    .show(ui, |ui| {
                        let content_size = Vec2::new(
                            (screen_size.x - 16.0).max(84.0),
                            (screen_size.y - 16.0).max(84.0),
                        );
                        ui.set_width(content_size.x);
                        ui.set_height(content_size.y);
                        let content_rect = Rect::from_min_size(ui.max_rect().min, content_size);

                        // Title bar with drag handle and block type.
                        ui.horizontal(|ui| {
                            let header_width = (content_size.x - 64.0).max(0.0);
                            let (header_rect, response) = ui
                                .allocate_exact_size(Vec2::new(header_width, 18.0), Sense::drag());
                            // Six-dot grip.
                            let dot = Color32::from_gray(150);
                            let grip_x = header_rect.min.x + 3.0;
                            let grip_y = header_rect.center().y;
                            for dx in [0.0_f32, 5.0] {
                                for dy in [-4.5_f32, 0.0, 4.5] {
                                    ui.painter().circle_filled(
                                        Pos2::new(grip_x + dx, grip_y + dy),
                                        1.4,
                                        dot,
                                    );
                                }
                            }
                            ui.painter().text(
                                Pos2::new(header_rect.min.x + 16.0, header_rect.center().y),
                                Align2::LEFT_CENTER,
                                format!("{} · #{}", block_title(b), b.id),
                                FontId::proportional(13.0),
                                Color32::from_gray(210),
                            );
                            if response.dragged() {
                                interacted = true;
                                if !suppress_block_drag {
                                    let screen_delta =
                                        ui.ctx().input(|input| input.pointer.delta());
                                    let world_delta = screen_delta / camera.zoom;
                                    msgs.push(Msg::DragBlock {
                                        id: b.id,
                                        delta: world_delta,
                                    });
                                }
                            }
                            if ui.small_button("×").clicked() {
                                msgs.push(Msg::DeleteBlock(b.id));
                            }
                            if ui
                                .small_button(if b.edit_mode { "✓" } else { "✎" })
                                .clicked()
                            {
                                if b.edit_mode {
                                    msgs.push(Msg::CommitEdit(b.id));
                                } else {
                                    msgs.push(Msg::BeginEdit(b.id));
                                }
                            }
                        });

                        ui.separator();

                        // Text edit area.
                        let edit_height = (content_size.y - 60.0).max(24.0);
                        let content = if b.edit_mode {
                            b.draft.as_ref().unwrap_or(&b.content)
                        } else {
                            &b.content
                        };
                        let (edited_content, content_changed) = render_block_content(
                            ui,
                            b,
                            content,
                            b.edit_mode,
                            Vec2::new(content_size.x, edit_height),
                        );
                        if content_changed {
                            msgs.push(Msg::SetDraft {
                                id: b.id,
                                content: edited_content,
                            });
                        }

                        // Overlay the resize target at the fixed lower-right
                        // corner so its position does not depend on content height.
                        let resize_rect = Rect::from_min_size(
                            content_rect.max - Vec2::splat(16.0),
                            Vec2::splat(16.0),
                        );
                        let resize_response = ui.interact(
                            resize_rect,
                            egui::Id::new(("block-resize", b.id)),
                            Sense::drag(),
                        );
                        let grip = Color32::from_gray(150);
                        for length in [8.0, 5.0, 2.0] {
                            let bottom_right = resize_rect.max - Vec2::splat(3.0);
                            ui.painter().line_segment(
                                [
                                    Pos2::new(bottom_right.x - length, bottom_right.y),
                                    Pos2::new(bottom_right.x, bottom_right.y - length),
                                ],
                                Stroke::new(1.0, grip),
                            );
                        }
                        if resize_response.dragged() {
                            interacted = true;
                            let screen_delta = ui.ctx().input(|input| input.pointer.delta());
                            let world_delta = screen_delta / camera.zoom;
                            let new_size =
                                Vec2::new(b.size.x + world_delta.x, b.size.y + world_delta.y);
                            msgs.push(Msg::ResizeBlock { id: b.id, new_size });
                        }

                        // Handle keyboard in edit mode.
                        if b.edit_mode {
                            ui.ctx().input(|i| {
                                if i.modifiers.ctrl && i.key_pressed(Key::Enter) {
                                    msgs.push(Msg::CommitEdit(b.id));
                                }
                                if i.key_pressed(Key::Escape) {
                                    msgs.push(Msg::DiscardEdit(b.id));
                                }
                            });
                            interacted = true;
                        }
                    });
            });

        if interacted {
            msgs.push(Msg::BringToFront(b.id));
        }
    }

    draw_offscreen_indicators(&painter, rect, &camera, &model.blocks);
}

fn block_title(block: &CanvasBlock) -> &'static str {
    match (&block.kind, block.edit_mode) {
        (BlockKind::Text, false) => "Text block",
        (BlockKind::Text, true) => "Text block (editing)",
        (BlockKind::Code, false) => "Code block",
        (BlockKind::Code, true) => "Code block (editing)",
        (BlockKind::Table, false) => "Table block",
        (BlockKind::Table, true) => "Table block (editing)",
    }
}

fn render_block_content(
    ui: &mut egui::Ui,
    block: &CanvasBlock,
    content: &BlockContent,
    edit_mode: bool,
    size: Vec2,
) -> (BlockContent, bool) {
    let mut edited = content.clone();
    match &mut edited {
        BlockContent::Text(text) => render_text_or_code(ui, text, false, edit_mode, size),
        BlockContent::Code(source) => render_text_or_code(ui, source, true, edit_mode, size),
        BlockContent::Table(table) => {
            if edit_mode {
                ui.horizontal(|ui| {
                    if ui.small_button("+ row").clicked() {
                        table.rows.push(vec![String::new(); table.columns.len()]);
                    }
                    if ui.small_button("+ column").clicked() {
                        table
                            .columns
                            .push(format!("column_{}", table.columns.len() + 1));
                        for row in &mut table.rows {
                            row.push(String::new());
                        }
                    }
                });
            }
            egui::ScrollArea::both().max_height(size.y).show(ui, |ui| {
                egui::Grid::new(format!("table-grid-{}", block.id))
                    .striped(true)
                    .show(ui, |ui| {
                        for column in &mut table.columns {
                            if edit_mode {
                                ui.add_sized([104.0, 22.0], egui::TextEdit::singleline(column));
                            } else {
                                ui.label(egui::RichText::new(column.as_str()).strong());
                            }
                        }
                        ui.end_row();
                        for row in &mut table.rows {
                            row.resize(table.columns.len(), String::new());
                            for cell in row {
                                if edit_mode {
                                    ui.add_sized([104.0, 22.0], egui::TextEdit::singleline(cell));
                                } else {
                                    ui.label(cell.as_str());
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
        }
    }
    let changed = edit_mode && &edited != content;
    (edited, changed)
}

fn render_text_or_code(
    ui: &mut egui::Ui,
    text: &mut String,
    is_code: bool,
    edit_mode: bool,
    size: Vec2,
) {
    if edit_mode {
        let mut editor = egui::TextEdit::multiline(text)
            .desired_width(size.x)
            .desired_rows(1);
        if is_code {
            editor = editor.font(egui::TextStyle::Monospace);
        }
        ui.add_sized(size, editor);
    } else {
        let rich = if is_code {
            egui::RichText::new(text.as_str()).monospace()
        } else {
            egui::RichText::new(text.as_str())
        };
        egui::ScrollArea::both().max_height(size.y).show(ui, |ui| {
            ui.add_sized(size, egui::Label::new(rich).wrap());
        });
    }
}

fn draw_offscreen_indicators(
    painter: &egui::Painter,
    viewport: Rect,
    camera: &Camera,
    blocks: &[CanvasBlock],
) {
    let safe_rect = viewport.shrink(18.0);
    let center = safe_rect.center();
    let color = Color32::from_rgba_unmultiplied(180, 190, 205, 105);
    for block in blocks.iter().filter(|block| !block.hidden) {
        let target = camera.world_to_screen(
            viewport.min,
            block.pos + Vec2::new(block.size.x * 0.5, block.size.y * 0.5),
        );
        if safe_rect.contains(target) {
            continue;
        }
        let delta = target - center;
        if delta.length_sq() <= f32::EPSILON {
            continue;
        }
        let direction = delta.normalized();
        let half = safe_rect.size() * 0.5;
        let distance_x = if direction.x.abs() > f32::EPSILON {
            half.x / direction.x.abs()
        } else {
            f32::INFINITY
        };
        let distance_y = if direction.y.abs() > f32::EPSILON {
            half.y / direction.y.abs()
        } else {
            f32::INFINITY
        };
        let edge = center + direction * distance_x.min(distance_y);
        let perpendicular = Vec2::new(-direction.y, direction.x);
        let base = edge - direction * 10.0;
        painter.line_segment([edge - direction * 22.0, base], Stroke::new(1.0, color));
        painter.add(egui::Shape::convex_polygon(
            vec![edge, base + perpendicular * 4.0, base - perpendicular * 4.0],
            color,
            Stroke::NONE,
        ));
        painter.text(
            edge - direction * 25.0,
            Align2::CENTER_CENTER,
            format!("#{}", block.id),
            FontId::proportional(10.0),
            color,
        );
    }
}

fn draw_grid_and_origin(painter: &egui::Painter, rect: &Rect, camera: &Camera) {
    let origin = camera.origin_screen(rect.min);
    let world_min = (rect.min - origin) / camera.zoom;
    let mut wx = (world_min.x / 24.0).floor() * 24.0;
    while origin.x + wx * camera.zoom < rect.max.x {
        let mut wy = (world_min.y / 24.0).floor() * 24.0;
        while origin.y + wy * camera.zoom < rect.max.y {
            painter.circle_filled(
                Pos2::new(origin.x + wx * camera.zoom, origin.y + wy * camera.zoom),
                (1.0 * camera.zoom).max(0.5),
                Color32::from_gray(70),
            );
            wy += 24.0;
        }
        wx += 24.0;
    }

    let axis = Stroke::new(1.0, Color32::from_gray(90));
    painter.line_segment([origin, Pos2::new(rect.max.x, origin.y)], axis);
    painter.line_segment([origin, Pos2::new(origin.x, rect.max.y)], axis);

    let accent = Color32::from_rgb(120, 180, 255);
    painter.circle_filled(origin, 3.5 * camera.zoom, accent);
    painter.circle_stroke(origin, 6.0 * camera.zoom, Stroke::new(1.0, accent));
    painter.text(
        origin + Vec2::new(10.0, 10.0) * camera.zoom,
        Align2::LEFT_TOP,
        "(0, 0)",
        FontId::proportional(11.0 * camera.zoom),
        Color32::from_gray(170),
    );
}
