//! Helpers shared by tests.

use std::path::{Path, PathBuf};

/// A throwaway workspace folder, removed when dropped. Stored objects are
/// read-only, which Windows refuses to delete, so cleanup clears that first.
pub struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    pub fn new() -> Self {
        let root = std::env::temp_dir().join(format!("canvas-workspace-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Number of object files under `.objects/sha256/`.
    pub fn object_count(&self) -> usize {
        files_under(&self.root.join(".objects").join("sha256"))
            .iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .count()
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        for file in files_under(&self.root) {
            if let Ok(metadata) = std::fs::metadata(&file) {
                let mut permissions = metadata.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                permissions.set_readonly(false);
                let _ = std::fs::set_permissions(&file, permissions);
            }
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn files_under(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = std::fs::read_dir(directory) else {
        return files;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }
    files
}
