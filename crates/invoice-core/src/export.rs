//! Writing PDFs into user folders. Never overwrites silently; every write can be rolled back
//! until it is committed.

use crate::store::{describe_io, write_verified};
use crate::templates::versioned;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Next number = max(confirmed starting number, highest number ever used + 1).
pub fn next_number(used: &BTreeSet<i64>, starting: i64) -> i64 {
    starting.max(used.iter().max().map(|m| m + 1).unwrap_or(1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictResolution {
    ReplaceExisting,
    SaveAsNewVersion,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExportError {
    #[error("A file named “{}” already exists.", .existing.file_name().unwrap_or_default().to_string_lossy())]
    Conflict { existing: PathBuf, suggested_version: String },
    #[error("Export was cancelled.")]
    Cancelled,
    #[error("The export folder {0} does not exist or is not accessible.")]
    DirectoryMissing(String),
    #[error("{0}")]
    FileSystem(String),
}

pub struct PendingExport {
    pub path: PathBuf,
    backup_of_replaced: Option<PathBuf>,
    done: bool,
}

impl PendingExport {
    /// Keeps the new file; discards the backup of a replaced file.
    pub fn commit(mut self) {
        self.done = true;
        if let Some(b) = &self.backup_of_replaced {
            let _ = std::fs::remove_file(b);
        }
    }

    /// Removes the new file and restores a replaced one.
    pub fn rollback(mut self) {
        self.undo();
    }

    fn undo(&mut self) {
        if self.done {
            return;
        }
        self.done = true;
        let _ = std::fs::remove_file(&self.path);
        if let Some(b) = &self.backup_of_replaced {
            let _ = std::fs::rename(b, &self.path);
        }
    }
}

impl Drop for PendingExport {
    fn drop(&mut self) {
        self.undo();
    }
}

pub fn next_version_name(dir: &Path, filename: &str) -> String {
    let mut v = 2;
    while dir.join(versioned(filename, v)).exists() {
        v += 1;
    }
    versioned(filename, v)
}

pub fn conflict(dir: &Path, filename: &str) -> Option<ExportError> {
    let p = dir.join(filename);
    p.exists().then(|| ExportError::Conflict { existing: p, suggested_version: next_version_name(dir, filename) })
}

/// Writes `data`. When the file exists, `resolution` must say what to do, else `Conflict`.
pub fn write(data: &[u8], dir: &Path, filename: &str, resolution: Option<ConflictResolution>) -> Result<PendingExport, ExportError> {
    if !dir.exists() {
        std::fs::create_dir_all(dir).map_err(|_| ExportError::DirectoryMissing(dir.display().to_string()))?;
    } else if !dir.is_dir() {
        return Err(ExportError::DirectoryMissing(dir.display().to_string()));
    }
    if filename.contains('/') || filename.contains('\\') || filename == "." || filename == ".." || filename.is_empty() {
        return Err(ExportError::FileSystem("Invalid filename.".into()));
    }
    let mut target = dir.join(filename);
    let mut backup = None;
    if target.exists() {
        match resolution {
            None => return Err(conflict(dir, filename).unwrap()),
            Some(ConflictResolution::Cancel) => return Err(ExportError::Cancelled),
            Some(ConflictResolution::SaveAsNewVersion) => target = dir.join(next_version_name(dir, filename)),
            Some(ConflictResolution::ReplaceExisting) => {
                let b = dir.join(format!(".{filename}.replaced-{}", uuid::Uuid::new_v4()));
                std::fs::rename(&target, &b).map_err(|e| ExportError::FileSystem(describe_io(&e, &target)))?;
                backup = Some(b);
            }
        }
    }
    if let Err(e) = write_verified(data, &target) {
        if let Some(b) = &backup {
            let _ = std::fs::rename(b, &target);
        }
        return Err(ExportError::FileSystem(e.to_string()));
    }
    Ok(PendingExport { path: target, backup_of_replaced: backup, done: false })
}
