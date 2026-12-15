//! Elm core: `Model`, `Msg`, and `update`, plus the thin `eframe` shell.
//!
//! The view (see `crate::view` / `crate::canvas`) only *describes* the UI
//! and emits `Msg` values; every state change goes through
//! [`Model::update`]. Nothing mutates the model during rendering.

use egui::{Pos2, Vec2};
use std::io;
use std::path::{Path, PathBuf};

use crate::canvas::Camera;
use crate::cas::BlockKind;
use crate::lua;
use crate::view;

/// A table stored as editable strings for the initial canvas editor.
#[derive(Clone, Debug, PartialEq)]
pub struct TableData {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Editable content carried by a canvas block.
#[derive(Clone, Debug, PartialEq)]
pub enum BlockContent {
    Text(String),
    Code(String),
    Table(TableData),
}

impl BlockContent {
    fn blank(kind: &BlockKind) -> Self {
        match kind {
            BlockKind::Text => Self::Text(String::new()),
            BlockKind::Code => Self::Code(
                "def transform(inputs):\n    return table(columns=[], rows=[])".to_owned(),
            ),
            BlockKind::Table => Self::Table(TableData {
                columns: vec!["column_1".to_owned()],
                rows: vec![vec![String::new()]],
            }),
        }
    }
}

/// One typed block in world (canvas) coordinates.
#[repr(C)]
pub struct CanvasBlock {
    pub id: u64,
    pub kind: BlockKind,
    /// Top-left corner in unbounded world coordinates.
    pub pos: Pos2,
    pub size: Vec2,
    pub hidden: bool,
    pub edit_mode: bool,
    pub content: BlockContent,
    pub draft: Option<BlockContent>,
}

impl Default for CanvasBlock {
    fn default() -> Self {
        Self {
            id: 0,
            kind: BlockKind::Text,
            pos: Pos2::ZERO,
            size: Vec2::new(300.0, 200.0),
            content: BlockContent::Text(String::new()),
            draft: None,
            hidden: false,
            edit_mode: false,
        }
    }
}

/// The whole application state. This is the Elm "model".
#[repr(C)]
pub struct Model {
    pub next_id: u64,
    pub blocks: Vec<CanvasBlock>,
    pub camera: Camera,
    pub lua: Option<lua::Lua>,
}

/// Everything that can happen to the model. The view emits these;
/// `update` is the only place that acts on them.
pub enum Msg {
    AddBlock(BlockKind),
    DeleteBlock(u64),
    SetDraft {
        id: u64,
        content: BlockContent,
    },
    DragBlock {
        id: u64,
        delta: Vec2,
    },
    ResizeBlock {
        id: u64,
        new_size: Vec2,
    },
    BeginEdit(u64),
    CommitEdit(u64),
    DiscardEdit(u64),
    BringToFront(u64),
    PanBy(Vec2),
    Zoom {
        factor: f32,
        center: Pos2,
        canvas_min: Pos2,
    },
    TakeScreenshot,
}

impl Default for Model {
    fn default() -> Self {
        let mut model = Self {
            blocks: Vec::new(),
            next_id: 1,
            camera: Camera::default(),
            lua: None,
        };
        model.add_initial_block(
            BlockKind::Text,
            Pos2::new(20.0, 40.0),
            BlockContent::Text("Welcome!\n\n- Add Text, Code, or Table blocks from the toolbar.\n- Drag a title bar to move a block anywhere on the canvas.\n- Drag the blue origin handle to move the canvas.\n- Middle-drag, Space+drag, or scroll to pan.\n- Pinch or Ctrl+scroll to zoom around the pointer.\n- Use the pencil button to edit; Ctrl+Enter commits and Esc discards.".to_owned()),
        );
        model.add_initial_block(
            BlockKind::Text,
            Pos2::new(300.0, 110.0),
            BlockContent::Text("Drag me around.\n\nThis is a plain text block.".to_owned()),
        );
        model.add_initial_block(
            BlockKind::Table,
            Pos2::new(110.0, 290.0),
            BlockContent::Table(TableData {
                columns: vec!["sku".into(), "qty".into(), "price".into()],
                rows: vec![
                    vec!["A-100".into(), "4".into(), "12.50".into()],
                    vec!["B-205".into(), "2".into(), "30.00".into()],
                ],
            }),
        );
        model
    }
}

impl Model {
    fn add_initial_block(&mut self, kind: BlockKind, pos: Pos2, content: BlockContent) {
        let id = self.next_id;
        self.next_id += 1;
        self.blocks.push(CanvasBlock {
            id,
            kind,
            pos,
            size: Vec2::new(340.0, 220.0),
            content,
            draft: None,
            hidden: false,
            edit_mode: false,
        });
    }

    fn add_block(&mut self, kind: BlockKind) {
        let n = self.blocks.len() as f32;
        let offset = (n % 8.0) * 28.0;
        let id = self.next_id;
        self.next_id += 1;
        self.blocks.push(CanvasBlock {
            id,
            kind: kind.clone(),
            pos: Pos2::new(60.0 + offset, 60.0 + offset),
            size: Vec2::new(340.0, 220.0),
            content: BlockContent::blank(&kind),
            draft: None,
            hidden: false,
            edit_mode: false,
        });
    }

    pub fn update(&mut self, msg: Msg) {
        match msg {
            Msg::AddBlock(kind) => self.add_block(kind),
            Msg::DeleteBlock(id) => {
                self.blocks.retain(|block| block.id != id);
            }
            Msg::SetDraft { id, content } => {
                if let Some(block) = self.blocks.iter_mut().find(|block| block.id == id)
                    && block.edit_mode
                {
                    block.draft = Some(content);
                }
            }
            Msg::DragBlock { id, delta } => {
                let Some(block) = self.blocks.iter_mut().find(|block| block.id == id) else {
                    return;
                };
                block.pos += delta;
            }
            Msg::ResizeBlock { id, new_size } => {
                if let Some(block) = self.blocks.iter_mut().find(|block| block.id == id) {
                    block.size = Vec2::new(new_size.x.max(100.0), new_size.y.max(100.0));
                }
            }
            Msg::BeginEdit(id) => {
                if let Some(block) = self.blocks.iter_mut().find(|block| block.id == id) {
                    block.draft = Some(block.content.clone());
                    block.edit_mode = true;
                }
            }
            Msg::CommitEdit(id) => {
                if let Some(block) = self.blocks.iter_mut().find(|block| block.id == id) {
                    if let Some(draft) = block.draft.take() {
                        block.content = draft;
                    }
                    block.edit_mode = false;
                }
            }
            Msg::DiscardEdit(id) => {
                if let Some(block) = self.blocks.iter_mut().find(|block| block.id == id) {
                    block.draft = None;
                    block.edit_mode = false;
                }
            }
            Msg::BringToFront(id) => {
                if let Some(idx) = self.blocks.iter().position(|block| block.id == id)
                    && idx + 1 != self.blocks.len()
                {
                    let block = self.blocks.remove(idx);
                    self.blocks.push(block);
                }
            }
            Msg::PanBy(delta) => {
                self.camera.pan_by(delta);
            }
            Msg::Zoom {
                factor,
                center,
                canvas_min,
            } => {
                self.camera.zoom_by(factor, center, canvas_min);
            }
            Msg::TakeScreenshot => {}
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
    screenshot_status: String,
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut msgs = Vec::new();
        view::render(ctx, &self.model, &self.screenshot_status, &mut msgs);
        for msg in msgs {
            if matches!(msg, Msg::TakeScreenshot) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
            } else {
                self.model.update(msg);
            }
        }

        let screenshots = ctx.input(|input| {
            input
                .raw
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        });
        for screenshot in screenshots {
            match save_screenshot(screenshot.as_ref()) {
                Ok(path) => {
                    self.screenshot_status = format!("Saved {}", path.display());
                }
                Err(error) => {
                    self.screenshot_status = format!("Screenshot failed: {error}");
                }
            }
        }
    }
}

/// Save an egui screenshot as a PNG in the workspace `screenshots/` folder.
pub fn save_screenshot(image: &egui::ColorImage) -> io::Result<PathBuf> {
    save_screenshot_to(image, Path::new("screenshots"))
}

fn save_screenshot_to(image: &egui::ColorImage, directory: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(directory)?;
    let timestamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%.fZ");
    let mut path = directory.join(format!("canvas-{timestamp}.png"));
    let mut suffix = 1;
    while path.exists() {
        path = directory.join(format!("canvas-{timestamp}-{suffix}.png"));
        suffix += 1;
    }

    let file = std::fs::File::create(&path)?;
    let mut encoder = png::Encoder::new(file, image.size[0] as u32, image.size[1] as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let mut rgba = Vec::with_capacity(image.pixels.len() * 4);
    for pixel in &image.pixels {
        rgba.extend_from_slice(&pixel.to_array());
    }
    writer
        .write_image_data(&rgba)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshots_are_saved_as_png_files() {
        let directory =
            std::env::temp_dir().join(format!("canvas-shot-test-{}", uuid::Uuid::now_v7()));
        let image = egui::ColorImage::new([2, 2], egui::Color32::from_rgb(255, 0, 0));
        let path = save_screenshot_to(&image, &directory).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        std::fs::remove_dir_all(directory).unwrap();
    }
}
