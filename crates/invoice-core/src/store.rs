//! Local storage: SQLite (settings, payment details, history) + the app's own PDF copies.
//!
//! Writes that matter run inside `BEGIN IMMEDIATE` transactions, so concurrent writers (windows,
//! processes) serialize. Invoice numbers live in `used_numbers` (PRIMARY KEY): a number is taken
//! exactly once, atomically with its invoice, and is never released — not even by deletion.

use crate::model::*;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    #[error("Database error: {0}")]
    Sqlite(String),
    #[error("The invoice database is damaged: {0}")]
    Corrupted(String),
    #[error("The data was created by a newer version of Invoice Generator (schema {found}, this version supports {supported}).")]
    NewerSchema { found: i64, supported: i64 },
    #[error("{0}")]
    Conflict(String),
    #[error("The record no longer exists.")]
    NotFound,
    #[error("{0}")]
    FileSystem(String),
    #[error("Integrity check failed: {0}")]
    Integrity(String),
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        let s = e.to_string();
        if s.contains("malformed") || s.contains("not a database") {
            StoreError::Corrupted(s)
        } else if s.contains("UNIQUE constraint") {
            StoreError::Conflict(s)
        } else {
            StoreError::Sqlite(s)
        }
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(e: serde_json::Error) -> Self {
        StoreError::Corrupted(format!("stored data could not be read: {e}"))
    }
}

/// All application data lives under one root.
#[derive(Clone, Debug)]
pub struct AppPaths {
    pub root: PathBuf,
}

impl AppPaths {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        AppPaths { root: root.into() }
    }
    pub fn database(&self) -> PathBuf {
        self.root.join("Database/invoices.sqlite")
    }
    pub fn invoices(&self) -> PathBuf {
        self.root.join("Invoices")
    }
    pub fn backups(&self) -> PathBuf {
        self.root.join("Backups")
    }
    pub fn recovered(&self) -> PathBuf {
        self.root.join("Recovered")
    }
    pub fn absolute(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }
    pub fn create_directories(&self) -> Result<(), StoreError> {
        for d in [self.database().parent().unwrap().to_path_buf(), self.invoices(), self.backups(), self.recovered()] {
            std::fs::create_dir_all(&d).map_err(|e| StoreError::FileSystem(describe_io(&e, &d)))?;
        }
        Ok(())
    }
}

pub fn describe_io(e: &std::io::Error, path: &Path) -> String {
    match e.raw_os_error() {
        Some(28) => format!("There is not enough free disk space to save {}.", path.display()),
        Some(13) | Some(1) => format!("No permission to write to {}. Choose another folder.", path.display()),
        Some(30) => format!("{} is on a read-only volume.", path.display()),
        _ => format!("Could not save {}: {e}", path.display()),
    }
}

/// Atomic write (temporary file, flush, rename) followed by a read-back checksum comparison.
pub fn write_verified(data: &[u8], path: &Path) -> Result<(), StoreError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| StoreError::FileSystem(describe_io(&e, parent)))?;
    }
    fastframe_file::write(path, data).map_err(|e| StoreError::FileSystem(describe_io(&e, path)))?;
    let back = std::fs::read(path).map_err(|e| StoreError::FileSystem(describe_io(&e, path)))?;
    if crate::sha256_hex(&back) != crate::sha256_hex(data) {
        return Err(StoreError::Integrity(format!("the file written to {} does not match the generated document", path.display())));
    }
    Ok(())
}

pub const SCHEMA_VERSION: i64 = 1;

const MIGRATIONS: &[(i64, &str)] = &[(
    1,
    "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, json TEXT NOT NULL, updated_at INTEGER NOT NULL);
     CREATE TABLE IF NOT EXISTS payment_history (
        id INTEGER PRIMARY KEY AUTOINCREMENT, version INTEGER NOT NULL, json TEXT NOT NULL,
        changed_fields TEXT NOT NULL, confirmed_at INTEGER NOT NULL);
     CREATE TABLE IF NOT EXISTS invoices (
        id TEXT PRIMARY KEY, number INTEGER NOT NULL UNIQUE, status TEXT NOT NULL,
        created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
     CREATE TABLE IF NOT EXISTS revisions (
        id TEXT PRIMARY KEY, invoice_id TEXT NOT NULL REFERENCES invoices(id) ON DELETE CASCADE,
        revision INTEGER NOT NULL, snapshot_json TEXT NOT NULL, totals_json TEXT NOT NULL,
        pdf_path TEXT NOT NULL, pdf_sha256 TEXT NOT NULL, original_filename TEXT NOT NULL,
        export_path TEXT, source TEXT NOT NULL, created_at INTEGER NOT NULL,
        UNIQUE(invoice_id, revision));
     CREATE INDEX IF NOT EXISTS revisions_sha ON revisions(pdf_sha256);
     CREATE TABLE IF NOT EXISTS used_numbers (number INTEGER PRIMARY KEY, invoice_id TEXT NOT NULL, used_at INTEGER NOT NULL);",
)];

pub struct NewRevision {
    pub snapshot: InvoiceSnapshot,
    pub totals: InvoiceTotals,
    pub pdf_relative_path: String,
    pub pdf_sha256: String,
    pub original_filename: String,
    pub export_path: Option<String>,
    pub source: RevisionSource,
}

pub struct Store {
    pub paths: AppPaths,
    conn: Mutex<Connection>,
}

pub fn now_unix() -> i64 {
    jiff::Timestamp::now().as_second()
}

fn source_key(s: RevisionSource) -> &'static str {
    match s {
        RevisionSource::Generated => "generated",
        RevisionSource::Imported => "imported",
    }
}

impl Store {
    pub fn open(paths: AppPaths) -> Result<Store, StoreError> {
        paths.create_directories()?;
        let db = paths.database();
        let existed = db.exists();
        let conn = Connection::open(&db)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")?;
        if existed {
            let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
            if check != "ok" {
                return Err(StoreError::Corrupted(check));
            }
        }
        let store = Store { paths, conn: Mutex::new(conn) };
        store.migrate()?;
        Ok(store)
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn schema_version(&self) -> Result<i64, StoreError> {
        let c = self.conn();
        let v: Option<String> = c.query_row("SELECT value FROM meta WHERE key = 'schema_version'", [], |r| r.get(0)).optional()?;
        Ok(v.and_then(|v| v.parse().ok()).unwrap_or(0))
    }

    fn migrate(&self) -> Result<(), StoreError> {
        self.conn().execute_batch("CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)")?;
        let current = self.schema_version()?;
        if current > SCHEMA_VERSION {
            return Err(StoreError::NewerSchema { found: current, supported: SCHEMA_VERSION });
        }
        if current == SCHEMA_VERSION {
            return Ok(());
        }
        if current > 0 {
            // Keep a copy of the database before changing its schema.
            let _ = self.conn().execute_batch("PRAGMA wal_checkpoint(FULL)");
            let copy = self.paths.backups().join(format!("pre-migration-v{current}-{}.sqlite", now_unix()));
            let _ = std::fs::copy(self.paths.database(), copy);
        }
        let mut c = self.conn();
        for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(sql)?;
            tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES('schema_version', ?1)", params![version.to_string()])?;
            tx.commit()?;
        }
        Ok(())
    }

    // ----------------------------------------------------------- settings

    fn load_json<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<Option<T>, StoreError> {
        let json: Option<String> = self.conn().query_row("SELECT json FROM settings WHERE key = ?1", params![key], |r| r.get(0)).optional()?;
        Ok(match json {
            Some(j) => Some(serde_json::from_str(&j)?),
            None => None,
        })
    }

    fn save_json<T: serde::Serialize>(&self, key: &str, value: &T) -> Result<(), StoreError> {
        let json = serde_json::to_string(value).map_err(|e| StoreError::Sqlite(e.to_string()))?;
        self.conn().execute("INSERT OR REPLACE INTO settings(key, json, updated_at) VALUES(?1, ?2, ?3)", params![key, json, now_unix()])?;
        Ok(())
    }

    pub fn load_settings(&self) -> Result<AppSettings, StoreError> {
        let mut s: AppSettings = self.load_json("app")?.unwrap_or_default();
        // A mail option saved by an older version that no longer exists becomes this platform's default.
        if s.email.preferred_client == crate::model::EmailClientKind::Unsupported {
            s.email.preferred_client = crate::model::EmailClientKind::default();
        }
        Ok(s)
    }

    pub fn save_settings(&self, s: &AppSettings) -> Result<(), StoreError> {
        self.save_json("app", s)
    }

    pub fn load_editor_draft<T: serde::de::DeserializeOwned>(&self) -> Option<T> {
        self.load_json("editor_draft").ok().flatten()
    }

    pub fn save_editor_draft<T: serde::Serialize>(&self, draft: Option<&T>) -> Result<(), StoreError> {
        match draft {
            Some(d) => self.save_json("editor_draft", d),
            None => {
                self.conn().execute("DELETE FROM settings WHERE key = 'editor_draft'", [])?;
                Ok(())
            }
        }
    }

    // ----------------------------------------------------------- payment details

    pub fn load_payment(&self) -> Result<StoredPayment, StoreError> {
        Ok(self.load_json("payment")?.unwrap_or_default())
    }

    /// Stores new, explicitly confirmed payment details exactly as given and returns what changed.
    pub fn confirm_payment(&self, details: &PaymentDetails, at: i64) -> Result<Vec<PaymentField>, StoreError> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: StoredPayment = tx
            .query_row("SELECT json FROM settings WHERE key = 'payment'", [], |r| r.get::<_, String>(0))
            .optional()?
            .map(|j| serde_json::from_str(&j))
            .transpose()?
            .unwrap_or_default();
        let changed = details.changed_fields(&current.details);
        let stored = StoredPayment { details: details.clone(), confirmed_at: Some(at), version: current.version + 1 };
        let json = serde_json::to_string(&stored).unwrap();
        tx.execute("INSERT OR REPLACE INTO settings(key, json, updated_at) VALUES('payment', ?1, ?2)", params![json, at])?;
        tx.execute(
            "INSERT INTO payment_history(version, json, changed_fields, confirmed_at) VALUES(?1, ?2, ?3, ?4)",
            params![stored.version, serde_json::to_string(details).unwrap(), changed.iter().map(|f| f.key()).collect::<Vec<_>>().join(","), at],
        )?;
        tx.commit()?;
        Ok(changed)
    }

    pub fn payment_history(&self) -> Result<Vec<(i64, PaymentDetails, String, i64)>, StoreError> {
        let c = self.conn();
        let mut st = c.prepare("SELECT version, json, changed_fields, confirmed_at FROM payment_history ORDER BY version")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (v, j, ch, at) = row?;
            out.push((v, serde_json::from_str(&j)?, ch, at));
        }
        Ok(out)
    }

    // ----------------------------------------------------------- numbering

    pub fn used_numbers(&self) -> Result<BTreeSet<i64>, StoreError> {
        let c = self.conn();
        let mut st = c.prepare("SELECT number FROM used_numbers")?;
        let v = st.query_map([], |r| r.get::<_, i64>(0))?.collect::<Result<BTreeSet<_>, _>>()?;
        Ok(v)
    }

    // ----------------------------------------------------------- invoices

    /// Atomically reserves the number and creates the invoice with revision 1. Fails (changing
    /// nothing) if the number was ever used.
    pub fn create_invoice(&self, id: Uuid, revision_id: Uuid, new: &NewRevision, status: InvoiceStatus, at: i64) -> Result<InvoiceRecord, StoreError> {
        {
            let mut c = self.conn();
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let n = new.snapshot.number;
            let used: Option<i64> = tx.query_row("SELECT number FROM used_numbers WHERE number = ?1", params![n], |r| r.get(0)).optional()?;
            if used.is_some() {
                return Err(StoreError::Conflict(format!("Invoice number {n} has already been used.")));
            }
            tx.execute("INSERT INTO used_numbers(number, invoice_id, used_at) VALUES(?1, ?2, ?3)", params![n, id.to_string(), at])?;
            tx.execute(
                "INSERT INTO invoices(id, number, status, created_at, updated_at) VALUES(?1, ?2, ?3, ?4, ?4)",
                params![id.to_string(), n, status.key(), at],
            )?;
            insert_revision(&tx, revision_id, id, 1, new, at)?;
            tx.commit()?;
        }
        self.invoice(id)?.ok_or(StoreError::NotFound)
    }

    /// Adds a revision to an existing invoice; the number never changes.
    pub fn add_revision(&self, invoice_id: Uuid, revision_id: Uuid, new: &NewRevision, status: InvoiceStatus, at: i64) -> Result<InvoiceRecord, StoreError> {
        {
            let mut c = self.conn();
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let number: Option<i64> = tx.query_row("SELECT number FROM invoices WHERE id = ?1", params![invoice_id.to_string()], |r| r.get(0)).optional()?;
            let number = number.ok_or(StoreError::NotFound)?;
            if number != new.snapshot.number {
                return Err(StoreError::Conflict(format!("A revision must keep invoice number {number}.")));
            }
            let next: i64 = tx.query_row("SELECT COALESCE(MAX(revision), 0) + 1 FROM revisions WHERE invoice_id = ?1", params![invoice_id.to_string()], |r| r.get(0))?;
            insert_revision(&tx, revision_id, invoice_id, next, new, at)?;
            tx.execute("UPDATE invoices SET status = ?1, updated_at = ?2 WHERE id = ?3", params![status.key(), at, invoice_id.to_string()])?;
            tx.commit()?;
        }
        self.invoice(invoice_id)?.ok_or(StoreError::NotFound)
    }

    pub fn set_status(&self, id: Uuid, status: InvoiceStatus, at: i64) -> Result<(), StoreError> {
        let n = self.conn().execute("UPDATE invoices SET status = ?1, updated_at = ?2 WHERE id = ?3", params![status.key(), at, id.to_string()])?;
        if n == 0 { Err(StoreError::NotFound) } else { Ok(()) }
    }

    pub fn set_export_path(&self, revision_id: Uuid, path: Option<&str>) -> Result<(), StoreError> {
        self.conn().execute("UPDATE revisions SET export_path = ?1 WHERE id = ?2", params![path, revision_id.to_string()])?;
        Ok(())
    }

    /// Removes the invoice and its revisions from history; its number stays used forever.
    /// Returns the internal PDF paths that belonged to it.
    pub fn delete_invoice(&self, id: Uuid) -> Result<Vec<String>, StoreError> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let paths: Vec<String> = {
            let mut st = tx.prepare("SELECT pdf_path FROM revisions WHERE invoice_id = ?1")?;
            st.query_map(params![id.to_string()], |r| r.get(0))?.collect::<Result<_, _>>()?
        };
        let n = tx.execute("DELETE FROM invoices WHERE id = ?1", params![id.to_string()])?;
        if n == 0 {
            return Err(StoreError::NotFound);
        }
        tx.commit()?;
        Ok(paths)
    }

    pub fn invoices(&self) -> Result<Vec<InvoiceRecord>, StoreError> {
        let ids: Vec<String> = {
            let c = self.conn();
            let mut st = c.prepare("SELECT id FROM invoices ORDER BY number DESC")?;
            st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?
        };
        let mut out = Vec::new();
        for id in ids {
            if let Some(r) = self.invoice(Uuid::parse_str(&id).map_err(|e| StoreError::Corrupted(e.to_string()))?)? {
                out.push(r);
            }
        }
        Ok(out)
    }

    pub fn invoice(&self, id: Uuid) -> Result<Option<InvoiceRecord>, StoreError> {
        let row: Option<(i64, String, i64, i64)> = self
            .conn()
            .query_row("SELECT number, status, created_at, updated_at FROM invoices WHERE id = ?1", params![id.to_string()], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .optional()?;
        let Some((number, status, created_at, updated_at)) = row else { return Ok(None) };
        let revisions = self.revisions(id)?;
        let Some(latest) = revisions.last().cloned() else { return Ok(None) };
        Ok(Some(InvoiceRecord {
            id,
            number,
            status: InvoiceStatus::from_key(&status).unwrap_or(InvoiceStatus::Generated),
            created_at,
            updated_at,
            latest,
            revision_count: revisions.len() as i64,
        }))
    }

    pub fn revisions(&self, invoice_id: Uuid) -> Result<Vec<InvoiceRevision>, StoreError> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT id, revision, snapshot_json, totals_json, pdf_path, pdf_sha256, original_filename, export_path, source, created_at
             FROM revisions WHERE invoice_id = ?1 ORDER BY revision",
        )?;
        let rows = st.query_map(params![invoice_id.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, i64>(9)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, revision, snap, totals, pdf, sha, name, export, source, created) = row?;
            out.push(InvoiceRevision {
                id: Uuid::parse_str(&id).map_err(|e| StoreError::Corrupted(e.to_string()))?,
                invoice_id,
                revision,
                snapshot: serde_json::from_str(&snap)?,
                totals: serde_json::from_str(&totals)?,
                pdf_relative_path: pdf,
                pdf_sha256: sha,
                original_filename: name,
                export_path: export,
                source: if source == "imported" { RevisionSource::Imported } else { RevisionSource::Generated },
                created_at: created,
            });
        }
        Ok(out)
    }

    pub fn revisions_with_hash(&self, sha: &str) -> Result<i64, StoreError> {
        Ok(self.conn().query_row("SELECT COUNT(*) FROM revisions WHERE pdf_sha256 = ?1", params![sha], |r| r.get(0))?)
    }

    pub fn referenced_pdf_paths(&self) -> Result<BTreeSet<String>, StoreError> {
        let c = self.conn();
        let mut st = c.prepare("SELECT pdf_path FROM revisions")?;
        let v = st.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<BTreeSet<_>, _>>()?;
        Ok(v)
    }

    /// Every stored PDF must exist and still have its recorded SHA-256.
    pub fn check_stored_pdfs(&self) -> Result<Vec<String>, StoreError> {
        let mut problems = Vec::new();
        for r in self.invoices()? {
            for rev in self.revisions(r.id)? {
                match std::fs::read(self.paths.absolute(&rev.pdf_relative_path)) {
                    Err(_) => problems.push(format!("Invoice {} revision {}: stored PDF is missing", r.number, rev.revision)),
                    Ok(d) if crate::sha256_hex(&d) != rev.pdf_sha256 => {
                        problems.push(format!("Invoice {} revision {}: stored PDF does not match its checksum", r.number, rev.revision))
                    }
                    _ => {}
                }
            }
        }
        Ok(problems)
    }

    /// Moves PDFs no revision references (left by an interrupted save) to `Recovered/`.
    pub fn quarantine_orphans(&self) -> Result<Vec<PathBuf>, StoreError> {
        let referenced = self.referenced_pdf_paths()?;
        let mut moved = Vec::new();
        let mut stack = vec![self.paths.invoices()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) {
                    let rel = p.strip_prefix(&self.paths.root).unwrap().to_string_lossy().replace('\\', "/");
                    if !referenced.contains(&rel) {
                        let target = self.paths.recovered().join(format!("{}-{}", now_unix(), p.file_name().unwrap().to_string_lossy()));
                        if std::fs::rename(&p, &target).is_ok() {
                            moved.push(target);
                        }
                    }
                }
            }
        }
        Ok(moved)
    }

    // ----------------------------------------------------------- raw access for backups

    pub(crate) fn export_tables(&self) -> Result<serde_json::Value, StoreError> {
        let c = self.conn();
        let mut out = serde_json::Map::new();
        for table in ["settings", "payment_history", "invoices", "revisions", "used_numbers"] {
            let mut st = c.prepare(&format!("SELECT * FROM {table}"))?;
            let n = st.column_count();
            let rows = st.query_map([], |r| {
                let mut row = Vec::new();
                for i in 0..n {
                    let v: rusqlite::types::Value = r.get(i)?;
                    row.push(match v {
                        rusqlite::types::Value::Null => serde_json::Value::Null,
                        rusqlite::types::Value::Integer(i) => serde_json::json!(i),
                        rusqlite::types::Value::Real(f) => serde_json::json!(f),
                        rusqlite::types::Value::Text(t) => serde_json::json!(t),
                        rusqlite::types::Value::Blob(_) => serde_json::Value::Null,
                    });
                }
                Ok(serde_json::Value::Array(row))
            })?;
            out.insert(table.into(), serde_json::Value::Array(rows.collect::<Result<_, _>>()?));
        }
        Ok(serde_json::Value::Object(out))
    }

    pub(crate) fn replace_all(&self, tables: &serde_json::Value) -> Result<(), StoreError> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for t in ["revisions", "invoices", "used_numbers", "payment_history", "settings"] {
            tx.execute(&format!("DELETE FROM {t}"), [])?;
        }
        for t in ["settings", "payment_history", "invoices", "revisions", "used_numbers"] {
            for row in tables.get(t).and_then(|v| v.as_array()).into_iter().flatten() {
                let values: Vec<rusqlite::types::Value> = row
                    .as_array()
                    .ok_or_else(|| StoreError::Corrupted("bad row".into()))?
                    .iter()
                    .map(|v| match v {
                        serde_json::Value::Null => rusqlite::types::Value::Null,
                        serde_json::Value::Number(n) if n.is_i64() => rusqlite::types::Value::Integer(n.as_i64().unwrap()),
                        serde_json::Value::Number(n) => rusqlite::types::Value::Real(n.as_f64().unwrap_or(0.0)),
                        serde_json::Value::String(s) => rusqlite::types::Value::Text(s.clone()),
                        other => rusqlite::types::Value::Text(other.to_string()),
                    })
                    .collect();
                let placeholders = vec!["?"; values.len()].join(", ");
                tx.execute(&format!("INSERT INTO {t} VALUES({placeholders})"), rusqlite::params_from_iter(values))?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

fn insert_revision(tx: &rusqlite::Transaction, id: Uuid, invoice_id: Uuid, revision: i64, new: &NewRevision, at: i64) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO revisions(id, invoice_id, revision, snapshot_json, totals_json, pdf_path, pdf_sha256, original_filename, export_path, source, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            id.to_string(),
            invoice_id.to_string(),
            revision,
            serde_json::to_string(&new.snapshot).unwrap(),
            serde_json::to_string(&new.totals).unwrap(),
            new.pdf_relative_path,
            new.pdf_sha256,
            new.original_filename,
            new.export_path,
            source_key(new.source),
            at
        ],
    )?;
    Ok(())
}
