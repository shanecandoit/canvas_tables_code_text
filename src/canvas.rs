//! The spatial canvas: camera (pan), world→screen transforms, the
//! dot-grid/origin backdrop, and the movable text boxes.
//!
//! Panning model (as in Excalidraw): boxes live in unbounded *world*
//! coordinates (`(0, 0)` is the origin; everything is beneath/right of
//! it). The camera is just an offset added to every world position when
//! drawing. Pan gestures change only the offset — world data never moves:
//! middle-mouse drag, Space+left-drag, or mouse/trackpad scroll.
//!
//! Rendering emits `Msg`s; it never mutates the model. Zoom can slot into
//! [`Camera::world_to_screen`] later without touching the model.

use egui::{
    Align2, Color32, CursorIcon, FontId, Key, PointerButton, Pos2, Rect, Sense, Stroke, Vec2,
};

use crate::app::{Model, Msg};

/// Camera offset: where world `(0, 0)` sits relative to the canvas rect's
/// top-left corner, in screen points.
#[derive(Clone, Copy)]
pub struct Camera {
    pub offset: Vec2,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            offset: Vec2::new(20.0, 20.0),
        }
    }
}

impl Camera {
    pub fn pan_by(&mut self, delta: Vec2) {
        self.offset += delta;
    }

    /// Screen position of world `(0, 0)` for a canvas starting at `canvas_min`.
    pub fn origin_screen(&self, canvas_min: Pos2) -> Pos2 {
        canvas_min + self.offset
    }

    /// World → screen. Zoom is 1.0 for now; multiply/divide here when added.
    pub fn world_to_screen(&self, canvas_min: Pos2, world: Pos2) -> Pos2 {
        self.origin_screen(canvas_min) + (world.to_vec2())
    }

    /// A copy of this camera shifted by an in-flight pan delta, so the
    /// frame being drawn already reflects the gesture while the matching
    /// `Msg::PanBy` is still queued for `update`.
    fn effective(&self, extra: Vec2) -> Camera {
        Camera {
            offset: self.offset + extra,
        }
    }
}

pub fn render(ui: &mut egui::Ui, model: &Model, msgs: &mut Vec<Msg>) {
    let rect = ui.available_rect_before_wrap();

    // --- Pan gestures ----------------------------------------------------
    // Middle-drag, or Space held with the primary button down. Wheel /
    // trackpad scroll over the canvas pans too. While panning, box drags
    // are suppressed (Excalidraw turns Space into a temporary hand tool).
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

    if panning {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if space_down {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
    if pan_delta != Vec2::ZERO {
        msgs.push(Msg::PanBy(pan_delta));
    }
    let camera = model.camera.effective(pan_delta);
    let suppress_box_drag = panning;

    let painter = ui.painter_at(rect);
    draw_grid_and_origin(&painter, &rect, &camera);

    // --- Boxes -----------------------------------------------------------
    for b in &model.boxes {
        let mut interacted = false;

        egui::Area::new(egui::Id::new(format!("textbox-{}", b.id)))
            .fixed_pos(camera.world_to_screen(rect.min, b.pos))
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::none()
                    .fill(Color32::from_gray(38))
                    .stroke(Stroke::new(1.0, Color32::from_gray(110)))
                    .inner_margin(egui::Margin::same(8.0))
                    .show(ui, |ui| {
                        ui.set_min_width(220.0);

                        // Title bar: the drag handle. Dragging emits a
                        // `DragBox` message; the origin/push rule itself
                        // lives in `Model::update`.
                        ui.horizontal(|ui| {
                            let (header_rect, response) =
                                ui.allocate_exact_size(Vec2::new(186.0, 18.0), Sense::drag());
                            // Six-dot grip drawn with the painter. (The
                            // Braille glyph ⠿ this replaced isn't in Inter
                            // or egui's bundled fonts, so it rendered as a
                            // missing-glyph box; shapes can't go missing.)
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
                                "Text box",
                                FontId::proportional(13.0),
                                Color32::from_gray(210),
                            );
                            if response.dragged() {
                                interacted = true;
                                if !suppress_box_drag {
                                    msgs.push(Msg::DragBox {
                                        id: b.id,
                                        delta: response.drag_delta(),
                                    });
                                }
                            }
                            if ui.small_button("×").clicked() {
                                msgs.push(Msg::DeleteBox(b.id));
                            }
                        });

                        ui.separator();

                        // Elm-style editing: render into a scratch draft
                        // and emit `SetText` on change; the model is only
                        // mutated later, in `update`.
                        let mut draft = b.text.clone();
                        let edit = ui.add(
                            egui::TextEdit::multiline(&mut draft)
                                .desired_width(220.0)
                                .desired_rows(4)
                                .hint_text("Type here..."),
                        );
                        if draft != b.text {
                            msgs.push(Msg::SetText {
                                id: b.id,
                                text: draft,
                            });
                        }
                        if edit.has_focus() || edit.clicked() {
                            interacted = true;
                        }
                    });
            });

        if interacted {
            msgs.push(Msg::BringToFront(b.id));
        }
    }
}

/// Dot grid in world space (dots at world multiples of the spacing, so the
/// grid moves with the content when panning), plus axes and the `(0, 0)`
/// marker out of the origin.
fn draw_grid_and_origin(painter: &egui::Painter, rect: &Rect, camera: &Camera) {
    let origin = camera.origin_screen(rect.min);
    let spacing = 24.0;

    // World coordinate visible at the canvas's top-left corner.
    let world_min = rect.min - origin;
    let mut wx = (world_min.x / spacing).floor() * spacing;
    while origin.x + wx < rect.max.x {
        let mut wy = (world_min.y / spacing).floor() * spacing;
        while origin.y + wy < rect.max.y {
            painter.circle_filled(
                Pos2::new(origin.x + wx, origin.y + wy),
                1.0,
                Color32::from_gray(70),
            );
            wy += spacing;
        }
        wx += spacing;
    }

    let axis = Stroke::new(1.0, Color32::from_gray(90));
    painter.line_segment([origin, Pos2::new(rect.max.x, origin.y)], axis);
    painter.line_segment([origin, Pos2::new(origin.x, rect.max.y)], axis);

    let accent = Color32::from_rgb(120, 180, 255);
    painter.circle_filled(origin, 3.5, accent);
    painter.circle_stroke(origin, 6.0, Stroke::new(1.0, accent));
    painter.text(
        origin + Vec2::new(10.0, 10.0),
        Align2::LEFT_TOP,
        "(0, 0)",
        FontId::proportional(11.0),
        Color32::from_gray(170),
    );
}
