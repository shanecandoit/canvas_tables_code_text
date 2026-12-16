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
        let mut manifest: Self = serde_yaml::from_str(&content)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&mut self) -> std::io::Result<()> {
        use std::collections::HashSet;
        let invalid =
            |message: String| std::io::Error::new(std::io::ErrorKind::InvalidData, message);
        if self.version != 1 {
            return Err(invalid(format!(
                "unsupported canvas version {}",
                self.version
            )));
        }
        if !self.viewport.pan_x.is_finite()
            || !self.viewport.pan_y.is_finite()
            || !self.viewport.zoom.is_finite()
            || self.viewport.zoom <= 0.0
        {
            return Err(invalid("invalid viewport".into()));
        }
        let mut ids = HashSet::new();
        let mut uuids = HashSet::new();
        for block in &self.blocks {
            if !uuids.insert(block.uuid) {
                return Err(invalid(format!("duplicate block UUID {}", block.uuid)));
            }
            if let Some(id) = block.id
                && (id == 0 || !ids.insert(id))
            {
                return Err(invalid(format!("invalid or duplicate block id {id}")));
            }
            let hash = block.head_sha256.as_hex();
            if hash.len() != 64
                || !hash
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            {
                return Err(invalid(format!("invalid hash for block {}", block.uuid)));
            }
            if !block.x.is_finite()
                || !block.y.is_finite()
                || !block.width.is_finite()
                || !block.height.is_finite()
                || block.width <= 0.0
                || block.height <= 0.0
            {
                return Err(invalid(format!(
                    "invalid geometry for block {}",
                    block.uuid
                )));
            }
        }
        let mut next = 1;
        for block in &mut self.blocks {
            if block.id.is_none() {
                while ids.contains(&next) {
                    next += 1;
                }
                block.id = Some(next);
                ids.insert(next);
            }
        }
        let mut arrow_ids = HashSet::new();
        for arrow in &self.arrows {
            let id = arrow
                .id
                .parse::<u64>()
                .map_err(|_| invalid(format!("invalid arrow id {}", arrow.id)))?;
            if id == 0
                || !arrow_ids.insert(id)
                || !uuids.contains(&arrow.from_uuid)
                || !uuids.contains(&arrow.to_uuid)
            {
                return Err(invalid(format!("invalid arrow {}", arrow.id)));
            }
        }
        Ok(())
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
