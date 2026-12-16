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
    /// UI scale chosen by the user, remembered between sessions. It is
    /// separate from `viewport.zoom`, which pans the camera. Lua decides
    /// valid values (presets), so this only carries the number.
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    /// Window size chosen last session; absent when it was never saved.
    /// Lua decides valid values and the bounds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowSize>,
    /// Example frames: one scenario's have tables, want tables and notes.
    /// List order is the order they were added. Older files have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<ExampleEntry>,
    /// Bridges: an Example plus an ordered list of Code steps connected in
    /// a chain, with the want table the last step's result is paired with.
    /// Older files have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bridges: Vec<BridgeEntry>,
}

/// A bridge in the manifest. Steps are ordinary Code blocks and `want` is
/// an ordinary want table of the Example; the pairing is explicit, never
/// inferred from equal hashes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BridgeEntry {
    pub id: String,
    #[serde(default)]
    pub title: String,
    pub example: String,
    #[serde(default)]
    pub steps: Vec<uuid::Uuid>,
    /// The want table the last step's result is compared with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub want: Option<uuid::Uuid>,
    #[serde(default = "default_auto_run")]
    pub auto_run: bool,
}

fn default_auto_run() -> bool {
    true
}

/// An Example frame on the canvas. It holds data, not code: the members
/// are ordinary blocks, and deleting the frame keeps them unless asked
/// otherwise. `members` stores membership explicitly, never computed from
/// geometry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExampleEntry {
    pub id: String,
    #[serde(default)]
    pub title: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub members: Vec<uuid::Uuid>,
    /// How the want is compared with the actual result. `exact` today.
    #[serde(default = "exact_compare")]
    pub compare: String,
}

fn exact_compare() -> String {
    "exact".to_owned()
}

impl ExampleEntry {
    pub fn new(id: String, title: String, x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            id,
            title,
            x,
            y,
            width,
            height,
            members: Vec::new(),
            compare: exact_compare(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowSize {
    pub width: f32,
    pub height: f32,
}

fn default_ui_scale() -> f32 {
    1.0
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
            ui_scale: default_ui_scale(),
            window: None,
            examples: Vec::new(),
            bridges: Vec::new(),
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
        let mut example_ids = HashSet::new();
        for example in &self.examples {
            if example.id.trim().is_empty() || !example_ids.insert(example.id.clone()) {
                return Err(invalid(format!(
                    "invalid or duplicate example id '{}'",
                    example.id
                )));
            }
            if !example.x.is_finite()
                || !example.y.is_finite()
                || !example.width.is_finite()
                || !example.height.is_finite()
                || example.width <= 0.0
                || example.height <= 0.0
            {
                return Err(invalid(format!(
                    "invalid geometry for example '{}'",
                    example.id
                )));
            }
            let mut members = HashSet::new();
            for member in &example.members {
                if !uuids.contains(member) {
                    return Err(invalid(format!(
                        "example '{}' refers to unknown block {member}",
                        example.id
                    )));
                }
                if !members.insert(member) {
                    return Err(invalid(format!(
                        "example '{}' lists block {member} twice",
                        example.id
                    )));
                }
            }
        }
        let mut bridge_ids = HashSet::new();
        for bridge in &self.bridges {
            if bridge.id.trim().is_empty() || !bridge_ids.insert(bridge.id.clone()) {
                return Err(invalid(format!(
                    "invalid or duplicate bridge id '{}'",
                    bridge.id
                )));
            }
            if !example_ids.contains(&bridge.example) {
                return Err(invalid(format!(
                    "bridge '{}' refers to unknown example '{}'",
                    bridge.id, bridge.example
                )));
            }
            let mut steps = HashSet::new();
            for step in &bridge.steps {
                if !uuids.contains(step) {
                    return Err(invalid(format!(
                        "bridge '{}' refers to unknown step block {step}",
                        bridge.id
                    )));
                }
                if !steps.insert(*step) {
                    return Err(invalid(format!(
                        "bridge '{}' lists step {step} twice",
                        bridge.id
                    )));
                }
            }
            if let Some(want) = &bridge.want
                && !uuids.contains(want)
            {
                return Err(invalid(format!(
                    "bridge '{}' refers to unknown want block {want}",
                    bridge.id
                )));
            }
        }
        Ok(())
    }

    pub fn save<P: AsRef<Path>>(&self, path: P) -> std::io::Result<()> {
        let mut document = serde_yaml::to_value(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let viewport = document.get_mut("viewport").ok_or_else(invalid_layout)?;
        round_field(viewport, "pan_x", false)?;
        round_field(viewport, "pan_y", false)?;
        if let Some(window) = document.get_mut("window") {
            for key in ["width", "height"] {
                round_field(window, key, true)?;
            }
        }
        let blocks = document
            .get_mut("blocks")
            .and_then(serde_yaml::Value::as_sequence_mut)
            .ok_or_else(invalid_layout)?;
        for block in blocks {
            for key in ["x", "y"] {
                round_field(block, key, false)?;
            }
            for key in ["width", "height"] {
                round_field(block, key, true)?;
            }
        }
        if let Some(examples) = document
            .get_mut("examples")
            .and_then(serde_yaml::Value::as_sequence_mut)
        {
            for example in examples {
                for key in ["x", "y"] {
                    round_field(example, key, false)?;
                }
                for key in ["width", "height"] {
                    round_field(example, key, true)?;
                }
            }
        }
        let yaml = serde_yaml::to_string(&document)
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

fn invalid_layout() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid canvas layout")
}

/// Store layout coordinates as whole numbers without rounding the zoom factor
/// or changing the live document. Preserve positive dimensions after rounding.
fn round_field(value: &mut serde_yaml::Value, key: &str, dimension: bool) -> std::io::Result<()> {
    let field = value.get_mut(key).ok_or_else(invalid_layout)?;
    let number = field
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(invalid_layout)?;
    if dimension && number <= 0.0 {
        return Err(invalid_layout());
    }
    let rounded = if dimension {
        number.round().max(1.0)
    } else {
        number.round()
    };
    *field = if rounded >= i64::MIN as f64 && rounded < -(i64::MIN as f64) {
        serde_yaml::Value::Number(serde_yaml::Number::from(rounded as i64))
    } else {
        serde_yaml::Value::Number(serde_yaml::Number::from(rounded))
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempWorkspace;

    /// UI scale and window size are Rust fields and YAML lines; Lua decides
    /// which values mean something (see workspace tests).
    #[test]
    fn ui_scale_and_window_size_round_trip_and_older_files_default() {
        let folder = TempWorkspace::new();
        let path = folder.path().join(".canvas.yaml");
        let mut manifest = CanvasManifest::new("Test".into());
        manifest.ui_scale = 1.25;
        manifest.window = Some(WindowSize {
            width: 1400.0,
            height: 900.0,
        });
        manifest.save(&path).unwrap();
        let yaml = std::fs::read_to_string(&path).unwrap();
        for line in ["ui_scale: 1.25", "window:", "width: 1400", "height: 900"] {
            assert!(yaml.lines().any(|actual| actual.trim() == line), "{yaml}");
        }
        let loaded = CanvasManifest::load(&path).unwrap();
        assert_eq!(loaded.ui_scale, 1.25);
        assert_eq!(loaded.window, manifest.window);

        let older = yaml
            .lines()
            .filter(|line| {
                !line.trim_start().starts_with("ui_scale")
                    && !line.trim_start().starts_with("window")
                    && !line.trim_start().starts_with("width")
                    && !line.trim_start().starts_with("height")
            })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, older).unwrap();
        let loaded = CanvasManifest::load(&path).unwrap();
        assert_eq!(loaded.ui_scale, 1.0);
        assert_eq!(loaded.window, None);
    }

    #[test]
    fn examples_round_trip_and_invalid_members_are_rejected() {
        let folder = TempWorkspace::new();
        let path = folder.path().join(".canvas.yaml");
        let mut manifest = CanvasManifest::new("Test".into());
        let member = uuid::Uuid::now_v7();
        manifest.blocks.push(BlockEntry {
            id: Some(1),
            uuid: member,
            kind: BlockKind::Table,
            role: BlockRole::Have,
            title: "Orders".into(),
            head_sha256: "b".repeat(64).parse().unwrap(),
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 200.0,
            hidden: false,
        });
        let mut example = ExampleEntry::new(
            "example-1".into(),
            "Refunds".into(),
            10.4,
            20.5,
            800.0,
            300.6,
        );
        example.members.push(member);
        manifest.examples.push(example);
        manifest.save(&path).unwrap();
        let yaml = std::fs::read_to_string(&path).unwrap();
        for line in [
            "examples:",
            "- id: example-1",
            "title: Refunds",
            "x: 10",
            "y: 21",
            "width: 800",
            "height: 301",
            "compare: exact",
        ] {
            assert!(yaml.lines().any(|actual| actual.trim() == line), "{yaml}");
        }
        let loaded = CanvasManifest::load(&path).unwrap();
        assert_eq!(loaded.examples.len(), 1);
        assert_eq!(loaded.examples[0].members, vec![member]);
        assert_eq!(loaded.examples[0].compare, "exact");

        // A member that is not a block fails to load.
        let mut broken = loaded.clone();
        broken.examples[0].members.push(uuid::Uuid::now_v7());
        broken.save(&path).unwrap();
        let error = CanvasManifest::load(&path).unwrap_err();
        assert!(error.to_string().contains("unknown block"), "{error}");

        // Duplicate example ids and a repeated member are rejected too.
        let mut duplicate = loaded.clone();
        duplicate.examples.push(ExampleEntry::new(
            "example-1".into(),
            "Copy".into(),
            0.0,
            0.0,
            100.0,
            100.0,
        ));
        duplicate.save(&path).unwrap();
        let error = CanvasManifest::load(&path).unwrap_err();
        assert!(
            error.to_string().contains("duplicate example id"),
            "{error}"
        );
        let mut twice = loaded.clone();
        twice.examples[0].members.push(member);
        twice.save(&path).unwrap();
        let error = CanvasManifest::load(&path).unwrap_err();
        assert!(error.to_string().contains("twice"), "{error}");

        // Older files without `examples` still load.
        let older = yaml
            .lines()
            .take_while(|line| !line.starts_with("examples:"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, older).unwrap();
        let loaded = CanvasManifest::load(&path).unwrap();
        assert!(loaded.examples.is_empty());
    }

    #[test]
    fn saved_layout_uses_rounded_integers_without_changing_live_values_or_zoom() {
        let folder = TempWorkspace::new();
        let path = folder.path().join(".canvas.yaml");
        let mut manifest = CanvasManifest::new("Test".into());
        manifest.viewport = Viewport {
            pan_x: 12.6,
            pan_y: -3.5,
            zoom: 0.125,
        };
        manifest.blocks.push(BlockEntry {
            id: Some(1),
            uuid: uuid::Uuid::now_v7(),
            kind: BlockKind::Text,
            role: BlockRole::Note,
            title: "Example".into(),
            head_sha256: "a".repeat(64).parse().unwrap(),
            x: 4.5,
            y: -2.4,
            width: 100.6,
            height: 0.1,
            hidden: false,
        });
        manifest.save(&path).unwrap();
        let yaml = std::fs::read_to_string(&path).unwrap();
        for line in [
            "pan_x: 13",
            "pan_y: -4",
            "zoom: 0.125",
            "x: 5",
            "y: -2",
            "width: 101",
            "height: 1",
        ] {
            assert!(yaml.lines().any(|actual| actual.trim() == line), "{yaml}");
        }
        let loaded = CanvasManifest::load(&path).unwrap();
        assert_eq!(loaded.viewport.zoom, 0.125);
        assert_eq!(loaded.blocks[0].x, 5.0);
        assert_eq!(loaded.blocks[0].height, 1.0);
        assert_eq!(manifest.blocks[0].x, 4.5);
        assert_eq!(manifest.viewport.pan_x, 12.6);
    }
}
