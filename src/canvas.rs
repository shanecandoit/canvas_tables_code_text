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

use crate::app::{Model, Msg};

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

    pub fn zoom_by(&mut self, factor: f32, center_screen: Pos2, canvas_min: Pos2) {
        // Zoom relative to the screen center point.
        // Convert screen center to world coordinates before zoom.
        let world_center = self.screen_to_world(canvas_min, center_screen);
        self.zoom = (self.zoom * factor).clamp(0.1, 10.0);
        // Adjust offset so the world_center stays at the same screen position.
        let new_screen_center = self.world_to_screen(canvas_min, world_center);
        self.offset += center_screen - new_screen_center;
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

pub fn render(ui: &mut egui::Ui, model: &Model, msgs: &mut Vec<Msg>) {
    let rect = ui.available_rect_before_wrap();

    // --- Pan gestures ----------------------------------------------------
    let (pan_delta, panning, space_down) = ui.ctx().input(|i| {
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
    let (zoom_delta, hover_pos) = ui.ctx().input(|i| {
        let zoom = if i.pointer.hover_pos().is_some_and(|p| rect.contains(p)) {
            i.zoom_delta()
        } else {
            1.0
        };
        (zoom, i.pointer.hover_pos())
    });

    if panning {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if space_down {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
    if pan_delta != Vec2::ZERO {
        msgs.push(Msg::PanBy(pan_delta));
    }
    if zoom_delta != 1.0
        && let Some(center) = hover_pos
    {
        msgs.push(Msg::Zoom {
            factor: zoom_delta,
            center,
        });
    }

    let camera = model.camera.effective(pan_delta);
    let suppress_box_drag = panning;

    let painter = ui.painter_at(rect);
    draw_grid_and_origin(&painter, &rect, &camera);

    // --- Boxes -----------------------------------------------------------
    for b in &model.boxes {
        if b.hidden {
            continue;
        }
        let mut interacted = false;

        let screen_pos = camera.world_to_screen(rect.min, b.pos);
        let screen_size = Vec2::new(b.size.x * camera.zoom, b.size.y * camera.zoom);

        egui::Area::new(egui::Id::new(format!("textbox-{}", b.id)))
            .fixed_pos(screen_pos)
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

                        // Title bar with drag handle and edit mode indicator.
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
                                if b.edit_mode {
                                    "Text box (editing)"
                                } else {
                                    "Text box"
                                },
                                FontId::proportional(13.0),
                                Color32::from_gray(210),
                            );
                            if response.dragged() {
                                interacted = true;
                                if !suppress_box_drag {
                                    let screen_delta =
                                        ui.ctx().input(|input| input.pointer.delta());
                                    let world_delta = screen_delta / camera.zoom;
                                    msgs.push(Msg::DragBox {
                                        id: b.id,
                                        delta: world_delta,
                                    });
                                }
                            }
                            if ui.small_button("×").clicked() {
                                msgs.push(Msg::DeleteBox(b.id));
                            }
                            if ui
                                .small_button(if b.edit_mode { "✓" } else { "✎" })
                                .clicked()
                            {
                                if b.edit_mode {
                                    msgs.push(Msg::CommitEdit(b.id));
                                } else {
                                    msgs.push(Msg::ToggleEditMode(b.id));
                                }
                            }
                        });

                        ui.separator();

                        // Text edit area.
                        let mut draft = b.text.clone();
                        let edit_height = (content_size.y - 60.0).max(24.0);
                        let edit = ui.add_sized(
                            Vec2::new(content_size.x, edit_height),
                            egui::TextEdit::multiline(&mut draft)
                                .desired_width(content_size.x)
                                .desired_rows(1)
                                .hint_text(if b.edit_mode {
                                    "Editing... (Ctrl+Enter to commit, Esc to cancel)"
                                } else {
                                    "Double-click or click ✎ to edit"
                                }),
                        );
                        if draft != b.text {
                            msgs.push(Msg::SetText {
                                id: b.id,
                                text: draft,
                            });
                        }

                        // Resize handle at the lower-right corner.
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (resize_rect, resize_response) =
                                ui.allocate_exact_size(Vec2::new(12.0, 12.0), Sense::drag());
                            let grip = Color32::from_gray(150);
                            for length in [8.0, 5.0, 2.0] {
                                let bottom_right = resize_rect.max - Vec2::splat(2.0);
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
                                msgs.push(Msg::ResizeBox { id: b.id, new_size });
                            }
                        });
                        if edit.has_focus() || edit.clicked() {
                            interacted = true;
                        }

                        // Handle keyboard in edit mode.
                        if b.edit_mode {
                            ui.ctx().input(|i| {
                                if i.modifiers.ctrl && i.key_pressed(Key::Enter) {
                                    msgs.push(Msg::CommitEdit(b.id));
                                }
                                if i.key_pressed(Key::Escape) {
                                    msgs.push(Msg::ToggleEditMode(b.id));
                                }
                            });
                        }
                    });
            });

        if interacted {
            msgs.push(Msg::BringToFront(b.id));
        }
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
