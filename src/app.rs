//! Elm core: `Model`, `Msg`, and `update`, plus the thin `eframe` shell.
//!
//! The view (see `crate::view` / `crate::canvas`) only *describes* the UI
//! and emits `Msg` values; every state change goes through
//! [`Model::update`]. Nothing mutates the model during rendering.

use egui::{Pos2, Vec2};

use crate::canvas::Camera;
use crate::view;

/// One text box in world (canvas) coordinates.
pub struct TextBox {
    pub id: u64,
    /// Top-left corner in world space. Always `>= (0, 0)`: boxes live
    /// beneath and to the right of the origin. See `Msg::DragBox`.
    pub pos: Pos2,
    pub text: String,
}

/// The whole application state. This is the Elm "model".
pub struct Model {
    pub boxes: Vec<TextBox>,
    pub next_id: u64,
    pub camera: Camera,
}

/// Everything that can happen to the model. The view emits these;
/// `update` is the only place that acts on them.
pub enum Msg {
    AddBox,
    DeleteBox(u64),
    SetText {
        id: u64,
        text: String,
    },
    /// Drag delta in world points (screen points while zoom == 1).
    DragBox {
        id: u64,
        delta: Vec2,
    },
    BringToFront(u64),
    /// Pan the camera by a screen-space delta.
    PanBy(Vec2),
}

impl Default for Model {
    fn default() -> Self {
        let mut model = Self {
            boxes: Vec::new(),
            next_id: 1,
            camera: Camera::default(),
        };
        model.add_box(
            Pos2::new(20.0, 40.0),
            "Welcome!\n\n- Drag a box by its title bar to move it.\n- Click inside a box to edit its text.\n- Click a box to bring it to the front.\n- Everything stays beneath/right of the (0, 0) origin.\n  Drag a box past it and the others get pushed down/right.\n- Pan like Excalidraw: middle-drag, Space+drag, or scroll.",
        );
        model.add_box(
            Pos2::new(300.0, 110.0),
            "Drag me around.\n\nThis is a plain text box.\nAdd more with the button above.",
        );
        model.add_box(
            Pos2::new(110.0, 290.0),
            "HAVE example\nsku, qty, price\nA-100, 4, 12.50\nB-205, 2, 30.00",
        );
        model
    }
}

impl Model {
    fn add_box(&mut self, pos: Pos2, text: &str) {
        let id = self.next_id;
        self.next_id += 1;
        self.boxes.push(TextBox {
            id,
            pos,
            text: text.to_owned(),
        });
    }

    /// The Elm `update`: apply one message to the model.
    pub fn update(&mut self, msg: Msg) {
        match msg {
            Msg::AddBox => {
                // Offset each new box so they don't all land on top of each other.
                let n = self.boxes.len() as f32;
                let offset = (n % 8.0) * 28.0;
                self.add_box(
                    Pos2::new(60.0 + offset, 60.0 + offset),
                    "New text box\n\nEdit me...",
                );
            }
            Msg::DeleteBox(id) => {
                self.boxes.retain(|b| b.id != id);
            }
            Msg::SetText { id, text } => {
                if let Some(b) = self.boxes.iter_mut().find(|b| b.id == id) {
                    b.text = text;
                }
            }
            Msg::DragBox { id, delta } => {
                // Boxes must stay beneath/right of the world origin (0, 0).
                // If this drag would take the box above/left of it, pin it
                // at the origin edge and push every *other* box down/right
                // by the overflow instead.
                let Some(i) = self.boxes.iter().position(|b| b.id == id) else {
                    return;
                };
                let desired = self.boxes[i].pos + delta;
                let overflow = Vec2::new((-desired.x).max(0.0), (-desired.y).max(0.0));
                self.boxes[i].pos = Pos2::new(desired.x.max(0.0), desired.y.max(0.0));
                if overflow != Vec2::ZERO {
                    for (j, other) in self.boxes.iter_mut().enumerate() {
                        if j != i {
                            other.pos += overflow;
                        }
                    }
                }
            }
            Msg::BringToFront(id) => {
                if let Some(idx) = self.boxes.iter().position(|b| b.id == id)
                    && idx + 1 != self.boxes.len()
                {
                    let b = self.boxes.remove(idx);
                    self.boxes.push(b);
                }
            }
            Msg::PanBy(delta) => {
                self.camera.pan_by(delta);
            }
        }
    }
}

/// Thin `eframe` shell: owns the model, renders the view, applies the
/// emitted messages. Equivalent to Elm's `Browser.element` glue.
#[derive(Default)]
pub struct App {
    model: Model,
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut msgs = Vec::new();
        view::render(ctx, &self.model, &mut msgs);
        for msg in msgs {
            self.model.update(msg);
        }
    }
}
