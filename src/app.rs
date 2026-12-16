//! Rust view snapshot and `Msg` definitions, plus the thin `eframe` shell.
//!
//! The view emits `Msg` values. Lua applies them to the authoritative
//! document; Rust converts that document to a read-only render snapshot.

use egui::{Pos2, Vec2};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

use crate::canvas::Camera;
use crate::cas::BlockKind;
use crate::manifest::BlockRole;
use crate::view;
use crate::workspace::Workspace;

/// A table stored as editable strings for the initial canvas editor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableData {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Editable content carried by a canvas block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum BlockContent {
    Text(String),
    Code(String),
    Table(TableData),
}

/// One typed block in world (canvas) coordinates.
pub struct CanvasBlock {
    pub id: u64,
    pub kind: BlockKind,
    pub role: BlockRole,
    /// Top-left corner in unbounded world coordinates.
    pub pos: Pos2,
    pub size: Vec2,
    pub hidden: bool,
    pub edit_mode: bool,
    pub content: BlockContent,
    pub draft: Option<BlockContent>,
    /// Hash of the committed revision shown in Read mode.
    pub head_sha256: Option<String>,
    /// Last run of a Code block, if it has run.
    pub run: Option<RunState>,
}

/// A dataflow connection: a table feeding a Code block, or a Code block
/// writing a table. `binding` is the Starlark name on the Code side.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Arrow {
    pub id: u64,
    pub from: u64,
    pub to: u64,
    pub binding: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    Running,
    Ok,
    Error,
    /// Code or inputs changed since the last run.
    Stale,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunState {
    pub status: RunStatus,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub cache_hit: bool,
}

/// A finished Starlark run, reported back to the Lua document.
#[derive(Clone, Debug)]
pub struct RunResult {
    pub code_id: u64,
    pub error: Option<String>,
    pub cache_hit: bool,
    pub outputs: Vec<RunOutput>,
}

/// A table revision a run produced for one output block.
#[derive(Clone, Debug, Serialize)]
pub struct RunOutput {
    pub uuid: String,
    pub sha256: String,
    pub content: BlockContent,
}

/// Read-only Rust projection of the Lua-owned document for rendering.
pub struct RenderSnapshot {
    pub blocks: Vec<CanvasBlock>,
    pub arrows: Vec<Arrow>,
    pub camera: Camera,
    /// A short message for the user, such as why a connection was refused.
    pub notice: Option<String>,
}

/// Serde-safe document state owned by Lua. Screen geometry stays in Rust;
/// these scalar coordinates are the bridge between the reducer and egui.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LuaDocument {
    pub blocks: Vec<LuaBlock>,
    #[serde(default)]
    pub arrows: Vec<Arrow>,
    pub camera: LuaCamera,
    #[serde(default)]
    pub notice: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LuaBlock {
    pub id: u64,
    pub kind: BlockKind,
    pub role: BlockRole,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub hidden: bool,
    pub edit_mode: bool,
    pub content: BlockContent,
    #[serde(default)]
    pub draft: Option<BlockContent>,
    #[serde(default)]
    pub head_sha256: Option<String>,
    #[serde(default)]
    pub run: Option<RunState>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LuaCamera {
    pub zoom: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

/// UI events that the Lua reducer applies to its document model.
pub enum Msg {
    AddBlock(BlockKind),
    AlignBlocks,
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
    /// Run a Code block's committed source on the Starlark worker.
    RunCode(u64),
    /// Connect or disconnect a table as an input of a Code block.
    ToggleInput {
        code_id: u64,
        table_id: u64,
    },
    /// Sent by the workspace when the worker finishes a run.
    RunFinished(RunResult),
    BringToFront(u64),
    PanBy(Vec2),
    Zoom {
        factor: f32,
        center: Pos2,
        canvas_min: Pos2,
    },
    TakeScreenshot,
}

impl RenderSnapshot {
    pub(crate) fn from_lua_document(document: LuaDocument) -> Self {
        Self {
            blocks: document
                .blocks
                .into_iter()
                .map(|block| CanvasBlock {
                    id: block.id,
                    kind: block.kind,
                    role: block.role,
                    pos: Pos2::new(block.x, block.y),
                    size: Vec2::new(block.width, block.height),
                    hidden: block.hidden,
                    edit_mode: block.edit_mode,
                    content: block.content,
                    draft: block.draft,
                    head_sha256: block.head_sha256,
                    run: block.run,
                })
                .collect(),
            arrows: document.arrows,
            camera: Camera {
                zoom: document.camera.zoom,
                offset: Vec2::new(document.camera.offset_x, document.camera.offset_y),
            },
            notice: document.notice,
        }
    }
}

pub struct App {
    snapshot: RenderSnapshot,
    workspace: Workspace,
    status_message: String,
}

impl App {
    /// Open the workspace in the current folder (`.objects/` lives there).
    pub fn new() -> Result<Self, String> {
        let workspace = Workspace::open(".")?;
        let snapshot = workspace.snapshot()?;
        Ok(Self {
            snapshot,
            workspace,
            status_message: String::new(),
        })
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut msgs = Vec::new();
        view::render(ctx, &self.snapshot, &self.status_message, &mut msgs);
        let mut state_msgs = Vec::new();
        for msg in msgs {
            if matches!(msg, Msg::TakeScreenshot) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
            } else {
                state_msgs.push(msg);
            }
        }
        if let Err(error) = self.workspace.apply(&state_msgs) {
            self.status_message = format!("Lua state error: {error}");
        } else if !state_msgs.is_empty() && self.status_message.starts_with("Lua state error:") {
            self.status_message.clear();
        }
        // Finished Starlark runs arrive from the worker threads here; the UI
        // thread only applies their results.
        if let Err(error) = self.workspace.poll() {
            self.status_message = format!("Run error: {error}");
        }
        if let Some(error) = self.workspace.take_store_errors().pop() {
            self.status_message = error;
        }
        match self.workspace.snapshot() {
            Ok(snapshot) => self.snapshot = snapshot,
            Err(error) => self.status_message = format!("Lua snapshot error: {error}"),
        }
        if self.workspace.is_running() {
            // Keep polling while a run is in flight, without busy-looping.
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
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
                    self.status_message = format!("Saved {}", path.display());
                }
                Err(error) => {
                    self.status_message = format!("Screenshot failed: {error}");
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
