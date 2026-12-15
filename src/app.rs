//! Elm core: `Model`, `Msg`, and `update`, plus the thin `eframe` shell.
//!
//! The view (see `crate::view` / `crate::canvas`) only *describes* the UI
//! and emits `Msg` values; every state change goes through
//! [`Model::update`]. Nothing mutates the model during rendering.

use egui::{Pos2, Vec2};

use crate::canvas::Camera;
use crate::lua;
use crate::view;

/// One text box in world (canvas) coordinates.
#[repr(C)]
pub struct TextBox {
    pub id: u64,
    /// Top-left corner in world space. Always `>= (0, 0)`: boxes live
    /// beneath and to the right of the origin. See `Msg::DragBox`.
    pub pos: Pos2,
    pub size: Vec2,
    pub hidden: bool,
    pub edit_mode: bool,
    pub text: String,
}

impl Default for TextBox {
    fn default() -> Self {
        Self {
            id: 0,
            pos: Pos2::ZERO,
            size: Vec2::new(300.0, 200.0),
            text: String::new(),
            hidden: false,
            edit_mode: false,
        }
    }
}

/// The whole application state. This is the Elm "model".
#[repr(C)]
pub struct Model {
    pub next_id: u64,
    pub boxes: Vec<TextBox>,
    pub camera: Camera,
    pub lua: Option<lua::Lua>,
}

/// Everything that can happen to the model. The view emits these;
/// `update` is the only place that acts on them.
pub enum Msg {
    AddBox,
    DeleteBox(u64),
    SetText { id: u64, text: String },
    DragBox { id: u64, delta: Vec2 },
    ResizeBox { id: u64, new_size: Vec2 },
    SetHidden { id: u64, hidden: bool },
    ToggleEditMode(u64),
    CommitEdit(u64),
    BringToFront(u64),
    PanBy(Vec2),
    Zoom { factor: f32, center: Pos2 },
}

impl Default for Model {
    fn default() -> Self {
        let mut model = Self {
            boxes: Vec::new(),
            next_id: 1,
            camera: Camera::default(),
            lua: None,
        };
        model.add_box(
            Pos2::new(20.0, 40.0),
            "Welcome!\n\n- Drag a box by its title bar to move it.\n- Click inside a box to edit its text.\n- Click a box to bring it to the front.\n- Everything stays beneath/right of the (0, 0) origin.\n  Drag a box past it and the others get pushed down/right.\n- Pan like Excalidraw: middle-drag, Space+drag, or scroll.\n- Scroll to zoom (centered on cursor).\n- Double-click a box to enter Edit mode; Ctrl+Enter to commit, Esc to discard.",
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
            size: Vec2::new(300.0, 200.0),
            text: text.to_owned(),
            hidden: false,
            edit_mode: false,
        });
    }

    pub fn update(&mut self, msg: Msg) {
        match msg {
            Msg::AddBox => {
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
            Msg::ResizeBox { id, new_size } => {
                if let Some(b) = self.boxes.iter_mut().find(|b| b.id == id) {
                    b.size = Vec2::new(new_size.x.max(100.0), new_size.y.max(60.0));
                }
            }
            Msg::SetHidden { id, hidden } => {
                if let Some(b) = self.boxes.iter_mut().find(|b| b.id == id) {
                    b.hidden = hidden;
                }
            }
            Msg::ToggleEditMode(id) => {
                if let Some(b) = self.boxes.iter_mut().find(|b| b.id == id) {
                    b.edit_mode = !b.edit_mode;
                }
            }
            Msg::CommitEdit(id) => {
                if let Some(b) = self.boxes.iter_mut().find(|b| b.id == id) {
                    b.edit_mode = false;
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
            Msg::Zoom { factor, center } => {
                self.camera.zoom_by(factor, center, Pos2::ZERO); // canvas_min will be applied in canvas
            }
        }
    }

    pub fn init_lua(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.lua = Some(lua::init_lua(self)?);
        Ok(())
    }
}

#[derive(Default)]
#[repr(C)]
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
