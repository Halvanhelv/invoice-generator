//! Single-file backup (`.invoicebackup`, JSON): settings, profiles, payment details, history,
//! revisions, templates and every stored PDF, each with a SHA-256, plus an overall checksum.

use crate::store::{SCHEMA_VERSION, Store, StoreError, now_unix, write_verified};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const FORMAT: &str = "invoice-generator-backup";
pub const FORMAT_VERSION: i64 = 1;

#[derive(Serialize, Deserialize)]
struct Archive {
    format: String,
    format_version: i64,
    schema_version: i64,
    created_at: i64,
    tables: serde_json::Value,
    files: BTreeMap<String, FileEntry>,
    checksum: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct FileEntry {
    sha256: String,
    base64: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackupError {
    #[error("The file is not an Invoice Generator backup.")]
    NotABackup,
    #[error("Backup format {0} is not supported.")]
    UnsupportedFormat(i64),
    #[error("The backup was made by a newer version of Invoice Generator (schema {0}).")]
    NewerSchema(i64),
    #[error("The backup is damaged: {0}")]
    Damaged(String),
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Store(#[from] StoreError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub created_at: i64,
    pub schema_version: i64,
    pub invoice_count: usize,
    pub file_count: usize,
}

fn checksum(tables: &serde_json::Value, files: &BTreeMap<String, FileEntry>) -> String {
    let mut bytes = serde_json::to_vec(tables).unwrap();
    for (k, v) in files {
        bytes.extend_from_slice(k.as_bytes());
        bytes.extend_from_slice(v.sha256.as_bytes());
    }
    crate::sha256_hex(&bytes)
}

pub fn create(store: &Store, path: &Path) -> Result<Summary, BackupError> {
    let tables = store.export_tables()?;
    let mut files = BTreeMap::new();
    for rel in store.referenced_pdf_paths()? {
        let data = std::fs::read(store.paths.absolute(&rel)).map_err(|_| BackupError::Io(format!("Stored PDF {rel} is missing; repair the history before backing up.")))?;
        files.insert(rel, FileEntry { sha256: crate::sha256_hex(&data), base64: base64::engine::general_purpose::STANDARD.encode(&data) });
    }
    let archive = Archive {
        format: FORMAT.into(),
        format_version: FORMAT_VERSION,
        schema_version: store.schema_version()?,
        created_at: now_unix(),
        checksum: checksum(&tables, &files),
        tables,
        files,
    };
    let bytes = serde_json::to_vec(&archive).map_err(|e| BackupError::Io(e.to_string()))?;
    write_verified(&bytes, path).map_err(|e| BackupError::Io(e.to_string()))?;
    // Prove the written backup is restorable.
    inspect(path)
}

fn load(path: &Path) -> Result<Archive, BackupError> {
    let bytes = std::fs::read(path).map_err(|e| BackupError::Io(format!("Could not read {}: {e}", path.display())))?;
    let archive: Archive = serde_json::from_slice(&bytes).map_err(|_| BackupError::NotABackup)?;
    if archive.format != FORMAT {
        return Err(BackupError::NotABackup);
    }
    if archive.format_version > FORMAT_VERSION {
        return Err(BackupError::UnsupportedFormat(archive.format_version));
    }
    if archive.schema_version > SCHEMA_VERSION {
        return Err(BackupError::NewerSchema(archive.schema_version));
    }
    if checksum(&archive.tables, &archive.files) != archive.checksum {
        return Err(BackupError::Damaged("checksum mismatch".into()));
    }
    for (p, e) in &archive.files {
        // Path components, not substrings: "Inc..pdf" is a valid file name, "Invoices/../x" is not.
        let path = std::path::Path::new(p);
        let escapes = path.components().any(|c| !matches!(c, std::path::Component::Normal(_)));
        if escapes || !p.starts_with("Invoices/") || p.contains('\\') {
            return Err(BackupError::Damaged(format!("invalid file path {p}")));
        }
        let data = base64::engine::general_purpose::STANDARD.decode(&e.base64).map_err(|_| BackupError::Damaged(format!("file {p} is corrupt")))?;
        if crate::sha256_hex(&data) != e.sha256 {
            return Err(BackupError::Damaged(format!("file {p} is corrupt")));
        }
    }
    let referenced: Vec<String> = archive
        .tables
        .get("revisions")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|row| row.get(5).and_then(|v| v.as_str()).map(String::from))
        .collect();
    if referenced.iter().any(|p| !archive.files.contains_key(p)) {
        return Err(BackupError::Damaged("history references missing PDFs".into()));
    }
    Ok(archive)
}

/// Validates a backup without changing anything.
pub fn inspect(path: &Path) -> Result<Summary, BackupError> {
    let a = load(path)?;
    Ok(Summary {
        created_at: a.created_at,
        schema_version: a.schema_version,
        invoice_count: a.tables.get("invoices").and_then(|v| v.as_array()).map_or(0, Vec::len),
        file_count: a.files.len(),
    })
}

/// Replaces all data with the backup after writing a safety backup of the current state.
/// Files are staged and swapped in first; the database is replaced last, in one transaction.
/// Returns the safety backup's path.
pub fn restore(path: &Path, store: &Store) -> Result<PathBuf, BackupError> {
    let archive = load(path)?;
    let safety = store.paths.backups().join(format!("before-restore-{}.invoicebackup", now_unix()));
    create(store, &safety)?;

    let staging = store.paths.root.join(format!("Restore-{}", uuid::Uuid::new_v4()));
    let fail = |staging: &Path, msg: String| {
        let _ = std::fs::remove_dir_all(staging);
        BackupError::Io(format!("Restore failed; your data was not changed. {msg}"))
    };
    for (p, e) in &archive.files {
        let data = base64::engine::general_purpose::STANDARD.decode(&e.base64).unwrap();
        write_verified(&data, &staging.join(p)).map_err(|err| fail(&staging, err.to_string()))?;
    }
    // Swap the PDF folder, keeping the old one until the database commit succeeds.
    let old = store.paths.root.join(format!("Invoices-replaced-{}", uuid::Uuid::new_v4()));
    std::fs::rename(store.paths.invoices(), &old).map_err(|e| fail(&staging, e.to_string()))?;
    let staged = staging.join("Invoices");
    let swap = if staged.exists() { std::fs::rename(&staged, store.paths.invoices()) } else { std::fs::create_dir_all(store.paths.invoices()) };
    if let Err(e) = swap {
        let _ = std::fs::rename(&old, store.paths.invoices());
        return Err(fail(&staging, e.to_string()));
    }
    if let Err(e) = store.replace_all(&archive.tables) {
        let _ = std::fs::remove_dir_all(store.paths.invoices());
        let _ = std::fs::rename(&old, store.paths.invoices());
        return Err(fail(&staging, e.to_string()));
    }
    let _ = std::fs::remove_dir_all(&staging);
    let _ = std::fs::remove_dir_all(&old);
    Ok(safety)
}
