//! Human-readable YAML manifest (`.canvas.yaml`).
//!
//! Stores the canvas layout, viewport, block entries (with head hashes
//! pointing into the CAS), and arrow connections. Non-technical users
//! can open this in a text editor and tweak positions, titles, roles,
//! or hide blocks without touching the cryptographic internals.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::canonical::Sha256Hash;
use crate::cas::BlockKind;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CanvasManifest {
    pub version: u32,
    pub title: String,
    pub viewport: Viewport,
    pub blocks: Vec<BlockEntry>,
    pub arrows: Vec<ArrowEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Viewport {
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            pan_x: 0.0,
            pan_y: 0.0,
            zoom: 1.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlockEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    pub uuid: uuid::Uuid,
    pub kind: BlockKind,
    pub role: BlockRole,
    pub title: String,
    pub head_sha256: Sha256Hash,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub hidden: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BlockRole {
    Have,
    Want,
    Derived,
    Input,
    #[default]
    Note,
    Transform,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArrowEntry {
    pub id: String,
    pub from_uuid: uuid::Uuid,
    pub to_uuid: uuid::Uuid,
    pub binding: String,
}

impl CanvasManifest {
    pub fn new(title: String) -> Self {
        Self {
            version: 1,
            title,
            viewport: Viewport::default(),
            blocks: Vec::new(),
            arrows: Vec::new(),
        }
    }

    pub fn load<P: AsRef<Path>>(path: P) -> std::io::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let manifest: Self = serde_yaml::from_str(&content)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        Ok(manifest)
    }

    pub fn save<P: AsRef<Path>>(&self, path: P) -> std::io::Result<()> {
        let yaml = serde_yaml::to_string(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let path = path.as_ref();
        let temp = path.with_file_name(format!(".canvas-{}.tmp", uuid::Uuid::now_v7()));
        let result = std::fs::write(&temp, yaml).and_then(|()| std::fs::rename(&temp, path));
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result
    }

    /// Find a block by UUID.
    pub fn block(&self, uuid: &uuid::Uuid) -> Option<&BlockEntry> {
        self.blocks.iter().find(|b| &b.uuid == uuid)
    }

    /// Mutable find by UUID.
    pub fn block_mut(&mut self, uuid: &uuid::Uuid) -> Option<&mut BlockEntry> {
        self.blocks.iter_mut().find(|b| &b.uuid == uuid)
    }

    /// Get all visible (non-hidden) blocks.
    pub fn visible_blocks(&self) -> Vec<&BlockEntry> {
        self.blocks.iter().filter(|b| !b.hidden).collect()
    }
}
