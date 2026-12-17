//! Orchestrates the critical operations. All business rules live here or below — never in the UI.

use crate::dates::{BillingPeriod, CalendarDate, DateField};
use crate::email::{self, ClientError, ComposeResult, EmailClient, EmailMessage};
use crate::export::{self, ConflictResolution, ExportError};
use crate::model::*;
use crate::pdf::InvoicePdfGenerator;
use crate::pdf::verify::{self, Report};
use crate::store::{NewRevision, Store, StoreError, now_unix, write_verified};
use crate::templates::sanitize_filename;
use crate::validation::{self, InvoiceDraft, Issue, Severity, Validation, ValidationContext};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Debug, Clone, thiserror::Error)]
pub enum ServiceError {
    #[error("{}", .0.iter().filter(|i| i.severity >= Severity::NeedsConfirmation).map(|i| i.message.clone()).collect::<Vec<_>>().join("\n"))]
    Validation(Vec<Issue>),
    #[error("The PDF could not be generated: {0}")]
    Generation(String),
    #[error("The generated PDF did not pass verification. Nothing was saved and no email was prepared.\n\n{}", .0.summary())]
    Verification(Report),
    #[error("{0}")]
    Storage(String),
    #[error("{0}")]
    Export(ExportError),
    #[error("{0}")]
    Email(ClientError, Option<EmailFallback>),
    #[error("The invoice no longer exists.")]
    NotFound,
    #[error("{0}")]
    Import(String),
    #[error("Another invoice operation is in progress.")]
    Busy,
    #[error("{0}")]
    Smtp(crate::smtp::SmtpError),
}

impl From<StoreError> for ServiceError {
    fn from(e: StoreError) -> Self {
        ServiceError::Storage(e.to_string())
    }
}

/// What the user can do by hand when the mail integration fails. The invoice itself is safe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmailFallback {
    pub subject: String,
    pub body: String,
    pub recipients: Vec<String>,
    pub attachment: PathBuf,
}

#[derive(Debug, Clone)]
pub enum GenerateOutcome {
    Created { record: Box<InvoiceRecord>, exported_to: PathBuf },
    /// A file with that name exists: ask the user, then call again with a resolution.
    /// `owner` is the number of another invoice whose PDF it is: that file is never replaced.
    NeedsConflictResolution { existing: PathBuf, suggested_version: String, owner: Option<i64> },
}

pub type ClientFactory = Box<dyn Fn(EmailClientKind) -> Box<dyn EmailClient> + Send + Sync>;
pub type Clock = Box<dyn Fn() -> (CalendarDate, i64) + Send + Sync>;
/// Sends a message (or, with `None`, only logs in) over SMTP. Replaced in tests and mock mode.
pub type SmtpSender = Box<dyn Fn(&SmtpSettings, &str, Option<&lettre::Message>) -> Result<(), crate::smtp::SmtpError> + Send + Sync>;

/// The final email, as the preview shows it.
#[derive(Clone, Debug)]
pub struct EmailPreview {
    pub invoice: Uuid,
    pub number: i64,
    /// The month the invoice is for, shown on the preview.
    pub period: BillingPeriod,
    pub kind: EmailClientKind,
    /// Where it goes: the mail app's name, or the SMTP server.
    pub client: String,
    pub message: EmailMessage,
    pub attachment_size: u64,
}

fn real_smtp(s: &SmtpSettings, password: &str, message: Option<&lettre::Message>) -> Result<(), crate::smtp::SmtpError> {
    match message {
        Some(m) => crate::smtp::send(s, password, m),
        None => crate::smtp::test_login(s, password),
    }
}

pub struct InvoiceService {
    pub store: Store,
    pub generator: Arc<dyn InvoicePdfGenerator>,
    clients: ClientFactory,
    clock: Clock,
    busy: Mutex<()>,
    secrets: Box<dyn crate::secrets::SecretStore>,
    smtp: SmtpSender,
}

impl InvoiceService {
    pub fn new(store: Store, generator: Arc<dyn InvoicePdfGenerator>) -> Self {
        let mut s = Self::with(store, generator, Box::new(email::client_for), Box::new(|| (CalendarDate::today(), now_unix())));
        s.secrets = Box::new(crate::secrets::Keychain);
        s
    }

    pub fn with(store: Store, generator: Arc<dyn InvoicePdfGenerator>, clients: ClientFactory, clock: Clock) -> Self {
        // Tests and mock mode never touch the real keychain.
        InvoiceService { store, generator, clients, clock, busy: Mutex::new(()), secrets: Box::new(crate::secrets::MemorySecrets::default()), smtp: Box::new(real_smtp) }
    }

    /// Replaces the SMTP transport (tests, `--mock-email`).
    pub fn with_smtp(mut self, smtp: SmtpSender) -> Self {
        self.smtp = smtp;
        self
    }

    pub fn today(&self) -> CalendarDate {
        (self.clock)().0
    }

    fn now(&self) -> i64 {
        (self.clock)().1
    }

    // ------------------------------------------------------------- drafts

    pub fn new_draft(&self, period: Option<BillingPeriod>) -> Result<InvoiceDraft, ServiceError> {
        let s = self.store.load_settings()?;
        let today = self.today();
        let mut d = InvoiceDraft::new(period.unwrap_or(BillingPeriod::containing(today)), today, &s.invoice, s.default_recipient().map(|r| r.id));
        // Recurring items (subscriptions, lessons…) carry over from the latest invoice.
        if let Some(latest) = self.store.invoices()?.into_iter().max_by_key(|r| r.number) {
            d.email_lines = latest.latest.snapshot.email_lines.iter().map(|l| (l.label.clone(), l.amount.plain())).collect();
        }
        Ok(d)
    }

    pub fn suggested_number(&self) -> Result<i64, ServiceError> {
        Ok(export::next_number(&self.store.used_numbers()?, self.store.load_settings()?.invoice.starting_invoice_number))
    }

    /// The month after the latest invoiced period (or the current month when there is none).
    /// Invoice numbers per billing month, for explaining a suggested month.
    pub fn invoiced_periods(&self) -> Result<BTreeMap<BillingPeriod, Vec<i64>>, ServiceError> {
        let mut m: BTreeMap<BillingPeriod, Vec<i64>> = BTreeMap::new();
        for r in self.store.invoices()? {
            m.entry(r.period()).or_default().push(r.number);
        }
        for v in m.values_mut() {
            v.sort();
        }
        Ok(m)
    }

    pub fn suggested_next_period(&self) -> Result<BillingPeriod, ServiceError> {
        Ok(self.store.invoices()?.iter().map(InvoiceRecord::period).max().map(|p| p.next()).unwrap_or(BillingPeriod::containing(self.today())))
    }

    pub fn context(&self, draft: &InvoiceDraft) -> Result<ValidationContext, ServiceError> {
        let settings = self.store.load_settings()?;
        let mut used = self.store.used_numbers()?;
        let suggested = export::next_number(&used, settings.invoice.starting_invoice_number);
        if let Some(n) = draft.revising_invoice_number {
            used.remove(&n);
        }
        let mut periods: BTreeMap<BillingPeriod, Vec<i64>> = BTreeMap::new();
        for r in self.store.invoices()? {
            if Some(r.id) != draft.revising_invoice_id {
                periods.entry(r.period()).or_default().push(r.number);
            }
        }
        Ok(ValidationContext { settings, payment: self.store.load_payment()?, suggested_number: suggested, used_numbers: used, existing_periods: periods, today: self.today() })
    }

    pub fn validate(&self, draft: &InvoiceDraft) -> Result<Validation, ServiceError> {
        Ok(validation::validate(draft, &self.context(draft)?))
    }

    /// Preview with the production generator. Stores nothing and reserves no number.
    pub fn preview(&self, snapshot: &InvoiceSnapshot) -> Result<Vec<u8>, ServiceError> {
        self.generator.generate(snapshot).map(|g| g.data).map_err(|e| ServiceError::Generation(e.to_string()))
    }

    pub fn export_directory(&self) -> Result<PathBuf, ServiceError> {
        let g = self.store.load_settings()?.general;
        if !g.export_directory.is_empty() {
            return Ok(PathBuf::from(g.export_directory));
        }
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        Ok(home.join("Documents").join("Invoices"))
    }

    pub fn verify(&self, data: &[u8], snapshot: &InvoiceSnapshot) -> Report {
        verify::verify(data, snapshot, self.generator.fonts())
    }

    // ------------------------------------------------------------- generate

    /// validate → generate → verify → store the app copy → re-verify it → export → record (atomic).
    /// On any failure nothing is recorded, no number is consumed and written files are rolled back.
    pub fn generate(&self, draft: &InvoiceDraft, dir: &Path, resolution: Option<ConflictResolution>) -> Result<GenerateOutcome, ServiceError> {
        let _guard = self.busy.try_lock().map_err(|_| ServiceError::Busy)?;
        let v = self.validate(draft)?;
        let (Some(snapshot), Some(totals)) = (v.snapshot.clone(), v.totals.clone()) else { return Err(ServiceError::Validation(v.issues)) };
        if !v.can_generate() {
            return Err(ServiceError::Validation(v.issues));
        }
        let pdf = self.generator.generate(&snapshot).map_err(|e| ServiceError::Generation(e.to_string()))?;
        let report = self.verify(&pdf.data, &snapshot);
        if !report.passed() {
            return Err(ServiceError::Verification(report));
        }
        if let Some(outcome) = self.check_conflict(dir, &snapshot.filename, draft.revising_invoice_id, resolution)? {
            return Ok(outcome);
        }

        let invoice_id = draft.revising_invoice_id.unwrap_or_else(Uuid::new_v4);
        let revision_id = Uuid::new_v4();
        let relative = format!("Invoices/{invoice_id}/{revision_id}/{}", snapshot.filename);
        let internal = self.store.paths.absolute(&relative);
        let revision_dir = internal.parent().unwrap().to_path_buf();
        write_verified(&pdf.data, &internal).map_err(|e| ServiceError::Storage(e.to_string()))?;
        // Re-verify exactly the bytes that were persisted.
        let persisted_ok = std::fs::read(&internal).map(|d| self.verify(&d, &snapshot).passed()).unwrap_or(false);
        if !persisted_ok {
            remove_revision_dir(&revision_dir);
            return Err(ServiceError::Storage("The saved PDF could not be re-verified.".into()));
        }
        let pending = match export::write(&pdf.data, dir, &snapshot.filename, resolution) {
            Ok(p) => p,
            Err(e) => {
                remove_revision_dir(&revision_dir);
                return Err(ServiceError::Export(e));
            }
        };
        let new = NewRevision {
            snapshot: snapshot.clone(),
            totals,
            pdf_relative_path: relative,
            pdf_sha256: report.sha256.clone(),
            original_filename: snapshot.filename.clone(),
            export_path: Some(pending.path.display().to_string()),
            source: RevisionSource::Generated,
        };
        let result = match draft.revising_invoice_id {
            Some(id) => self.store.add_revision(id, revision_id, &new, InvoiceStatus::Generated, self.now()),
            None => self.store.create_invoice(invoice_id, revision_id, &new, InvoiceStatus::Generated, self.now()),
        };
        match result {
            Ok(record) => {
                let exported_to = pending.path.clone();
                pending.commit();
                if let Ok(mut s) = self.store.load_settings() {
                    s.general.last_export_directory = dir.display().to_string();
                    let _ = self.store.save_settings(&s);
                }
                Ok(GenerateOutcome::Created { record: Box::new(record), exported_to })
            }
            Err(e) => {
                pending.rollback();
                remove_revision_dir(&revision_dir);
                Err(e.into())
            }
        }
    }

    /// With no resolution yet, a name conflict asks the user. Replacing is refused when the file
    /// is the exported PDF of another invoice in the history (`own` may replace its own file).
    fn check_conflict(&self, dir: &Path, filename: &str, own: Option<Uuid>, resolution: Option<ConflictResolution>) -> Result<Option<GenerateOutcome>, ServiceError> {
        let Some(ExportError::Conflict { existing, suggested_version }) = export::conflict(dir, filename) else { return Ok(None) };
        let owner = self.exported_by(&existing, own)?;
        match (resolution, owner) {
            (None, owner) => Ok(Some(GenerateOutcome::NeedsConflictResolution { existing, suggested_version, owner })),
            (Some(ConflictResolution::ReplaceExisting), Some(n)) => Err(ServiceError::Export(ExportError::FileSystem(format!(
                "“{}” is the PDF of invoice {n} and is not replaced. Save as “{suggested_version}” instead.",
                existing.file_name().unwrap_or_default().to_string_lossy()
            )))),
            _ => Ok(None),
        }
    }

    /// The number of the invoice (other than `own`) any of whose revisions was exported to `path`.
    fn exported_by(&self, path: &Path, own: Option<Uuid>) -> Result<Option<i64>, ServiceError> {
        let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        for record in self.store.invoices()? {
            if Some(record.id) == own {
                continue;
            }
            for rev in self.store.revisions(record.id)? {
                let Some(exported) = rev.export_path.as_deref() else { continue };
                let exported = std::fs::canonicalize(exported).unwrap_or_else(|_| PathBuf::from(exported));
                if exported == target {
                    return Ok(Some(record.number));
                }
            }
        }
        Ok(None)
    }

    // ------------------------------------------------------------- history operations

    pub fn internal_pdf(&self, rev: &InvoiceRevision) -> PathBuf {
        self.store.paths.absolute(&rev.pdf_relative_path)
    }

    /// The stored PDF after checking it still has the SHA-256 recorded when it passed verification.
    pub fn verified_stored_pdf(&self, rev: &InvoiceRevision) -> Result<PathBuf, ServiceError> {
        let path = self.internal_pdf(rev);
        let data = std::fs::read(&path).map_err(|_| ServiceError::Email(ClientError::AttachmentMissing(path.display().to_string()), None))?;
        if crate::sha256_hex(&data) != rev.pdf_sha256 {
            return Err(ServiceError::Email(ClientError::AttachmentChanged, None));
        }
        // Full verification ran when this file was created; from then on its SHA-256 proves it is
        // unchanged. Re-verifying with today's fonts would wrongly reject invoices after a font
        // change or a restore on another system.
        if !data.starts_with(b"%PDF-") {
            return Err(ServiceError::Email(ClientError::AttachmentChanged, None));
        }
        Ok(path)
    }

    /// Copies the original stored PDF (never regenerated) to a folder.
    pub fn reexport(&self, id: Uuid, dir: &Path, resolution: Option<ConflictResolution>) -> Result<GenerateOutcome, ServiceError> {
        let record = self.store.invoice(id)?.ok_or(ServiceError::NotFound)?;
        let src = self.verified_stored_pdf(&record.latest)?;
        let data = std::fs::read(&src).map_err(|e| ServiceError::Storage(e.to_string()))?;
        let name = record.latest.original_filename.clone();
        if let Some(outcome) = self.check_conflict(dir, &name, Some(id), resolution)? {
            return Ok(outcome);
        }
        let pending = export::write(&data, dir, &name, resolution).map_err(ServiceError::Export)?;
        let path = pending.path.clone();
        pending.commit();
        self.store.set_export_path(record.latest.id, Some(&path.display().to_string()))?;
        Ok(GenerateOutcome::Created { record: Box::new(self.store.invoice(id)?.ok_or(ServiceError::NotFound)?), exported_to: path })
    }

    /// The email of a stored invoice, from its own snapshot (never from current settings).
    pub fn email_message(&self, record: &InvoiceRecord) -> Result<EmailMessage, ServiceError> {
        let rev = &record.latest;
        let path = self.verified_stored_pdf(rev)?;
        email::compose(&rev.snapshot, Some(&rev.totals), &path, &rev.pdf_sha256).map_err(|e| ServiceError::Email(ClientError::Unavailable(e.to_string()), None))
    }

    /// Accounts Apple Mail can send from (for the "Send From" setting).
    pub fn mail_senders(&self) -> Result<Vec<email::MailSender>, ClientError> {
        (self.clients)(EmailClientKind::AppleMail).senders()
    }

    /// The message exactly as it will be handed to the mail app or SMTP server, with the current
    /// computer-level choices applied (mail app, sending account), and the PDF re-verified.
    fn outgoing(&self, record: &InvoiceRecord, kind: EmailClientKind, settings: &AppSettings) -> Result<(EmailMessage, EmailFallback), ServiceError> {
        let mut m = self.email_message(record)?;
        // Like the mail app, the sending account belongs to this computer: always the current setting.
        m.sender_account = if kind == EmailClientKind::Smtp {
            let name = if settings.email.sender_display_name.trim().is_empty() { record.latest.snapshot.sender.full_name.clone() } else { settings.email.sender_display_name.clone() };
            email::sender_account(settings.email.smtp.from_address(), &name)
        } else {
            email::sender_account(&settings.email.preferred_sender_account, &settings.email.sender_display_name)
        };
        let fallback = EmailFallback { subject: m.subject.clone(), body: m.body.clone(), recipients: m.to.clone(), attachment: m.attachment.clone() };
        // Re-check the attachment right before handing it over.
        let ok = std::fs::read(&m.attachment).map(|d| crate::sha256_hex(&d) == m.attachment_sha256).unwrap_or(false);
        if !ok {
            return Err(ServiceError::Email(ClientError::AttachmentChanged, Some(fallback)));
        }
        Ok((m, fallback))
    }

    /// What the final email will look like, for the preview.
    pub fn email_preview(&self, id: Uuid) -> Result<EmailPreview, ServiceError> {
        let record = self.store.invoice(id)?.ok_or(ServiceError::NotFound)?;
        let settings = self.store.load_settings()?;
        let kind = settings.email.preferred_client;
        let (message, _) = self.outgoing(&record, kind, &settings)?;
        let attachment_size = std::fs::metadata(&message.attachment).map(|m| m.len()).unwrap_or(0);
        let client = if kind == EmailClientKind::Smtp { format!("SMTP · {}:{}", settings.email.smtp.host.trim(), settings.email.smtp.port) } else { (self.clients)(kind).name() };
        Ok(EmailPreview { invoice: id, number: record.number, period: record.period(), kind, client, message, attachment_size })
    }

    /// Opens a draft with the stored PDF. Repeating it never creates a new invoice. Never sends:
    /// with SMTP selected this refuses, because SMTP sends only from the preview.
    pub fn prepare_email(&self, id: Uuid, client: Option<EmailClientKind>) -> Result<ComposeResult, ServiceError> {
        let record = self.store.invoice(id)?.ok_or(ServiceError::NotFound)?;
        let settings = self.store.load_settings()?;
        // The mail app is a preference of this computer, not invoice data: use the current setting.
        let kind = client.unwrap_or(settings.email.preferred_client);
        if kind == EmailClientKind::Smtp {
            return Err(ServiceError::Email(ClientError::Unavailable("With SMTP the email is sent from the preview: open the preview and press Send.".into()), None));
        }
        let (m, fallback) = self.outgoing(&record, kind, &settings)?;
        let result = (self.clients)(kind).compose(&m).map_err(|e| ServiceError::Email(e, Some(fallback)))?;
        if result.attachment_confirmed && matches!(record.status, InvoiceStatus::Generated | InvoiceStatus::Draft) {
            let _ = self.store.set_status(id, InvoiceStatus::EmailPrepared, self.now());
        }
        Ok(result)
    }

    // ------------------------------------------------------------- SMTP

    fn smtp_password_key(settings: &AppSettings) -> String {
        crate::secrets::smtp_key(&settings.email.smtp.username, &settings.email.smtp.host)
    }

    /// Whether a password is saved for this SMTP account (host + username).
    pub fn smtp_password_saved(&self, smtp: &SmtpSettings) -> bool {
        !smtp.username.trim().is_empty() && matches!(self.secrets.get(&crate::secrets::smtp_key(&smtp.username, &smtp.host)), Ok(Some(p)) if !p.is_empty())
    }

    /// Saves the password for this SMTP account in the keychain.
    pub fn save_smtp_password(&self, smtp: &SmtpSettings, password: &str) -> Result<(), ServiceError> {
        if smtp.username.trim().is_empty() {
            return Err(ServiceError::Storage("Enter the SMTP username first.".into()));
        }
        // Google shows app passwords in groups of four ("abcd efgh ijkl mnop"); spaces are not part of it.
        let password = if smtp.host.trim().eq_ignore_ascii_case(GMAIL_SMTP_HOST) { password.split_whitespace().collect::<String>() } else { password.trim().to_string() };
        if password.is_empty() {
            return Err(ServiceError::Storage("The password is empty.".into()));
        }
        self.secrets
            .set(&crate::secrets::smtp_key(&smtp.username, &smtp.host), &password)
            .map_err(|e| ServiceError::Storage(format!("Could not save the password in the keychain: {e}")))
    }

    pub fn forget_smtp_password(&self, smtp: &SmtpSettings) -> Result<(), ServiceError> {
        self.secrets.delete(&crate::secrets::smtp_key(&smtp.username, &smtp.host)).map_err(ServiceError::Storage)
    }

    fn smtp_password(&self, s: &AppSettings) -> Result<String, ServiceError> {
        match self.secrets.get(&Self::smtp_password_key(s)) {
            Ok(Some(p)) if !p.is_empty() => Ok(p),
            Ok(_) => Err(ServiceError::Smtp(crate::smtp::SmtpError::NoPassword(s.email.smtp.username.clone()))),
            Err(e) => Err(ServiceError::Storage(format!("Could not read the password from the keychain: {e}"))),
        }
    }

    /// Logs in to the saved SMTP account without sending anything.
    pub fn test_smtp(&self, smtp: &SmtpSettings) -> Result<(), ServiceError> {
        crate::smtp::check_settings(smtp).map_err(ServiceError::Smtp)?;
        let mut s = AppSettings::default();
        s.email.smtp = smtp.clone();
        let password = self.smtp_password(&s)?;
        (self.smtp)(smtp, &password, None).map_err(ServiceError::Smtp)
    }

    /// Sends the invoice email over SMTP. Called only when the user presses Send in the preview.
    /// No automatic retry: a duplicate invoice email is worse than an error.
    pub fn send_smtp(&self, id: Uuid) -> Result<String, ServiceError> {
        let _guard = self.busy.try_lock().map_err(|_| ServiceError::Busy)?;
        let record = self.store.invoice(id)?.ok_or(ServiceError::NotFound)?;
        let settings = self.store.load_settings()?;
        crate::smtp::check_settings(&settings.email.smtp).map_err(ServiceError::Smtp)?;
        let (m, _) = self.outgoing(&record, EmailClientKind::Smtp, &settings)?;
        let password = self.smtp_password(&settings)?;
        let pdf = std::fs::read(&m.attachment).map_err(|e| ServiceError::Email(ClientError::AttachmentMissing(e.to_string()), None))?;
        if crate::sha256_hex(&pdf) != m.attachment_sha256 {
            return Err(ServiceError::Email(ClientError::AttachmentChanged, None));
        }
        let name = if settings.email.sender_display_name.trim().is_empty() { record.latest.snapshot.sender.full_name.clone() } else { settings.email.sender_display_name.clone() };
        let from = crate::smtp::from_mailbox(&settings.email.smtp, &name).map_err(ServiceError::Smtp)?;
        let message = crate::smtp::build_message(&m, from, pdf).map_err(ServiceError::Smtp)?;
        (self.smtp)(&settings.email.smtp, &password, Some(&message)).map_err(ServiceError::Smtp)?;
        // Sending again (a copy) never moves a Paid or Archived invoice back to Sent.
        if matches!(record.status, InvoiceStatus::Draft | InvoiceStatus::Generated | InvoiceStatus::EmailPrepared) {
            let _ = self.store.set_status(id, InvoiceStatus::Sent, self.now());
        }
        log::info!("invoice {} sent over SMTP", record.number);
        Ok(format!("Invoice {} was sent to {}.", record.number, m.to.join(", ")))
    }

    pub fn set_status(&self, id: Uuid, status: InvoiceStatus) -> Result<(), ServiceError> {
        Ok(self.store.set_status(id, status, self.now())?)
    }

    /// Removes an invoice from history (after user confirmation). Its PDFs are deleted from the app's
    /// storage (exported copies are untouched) and its number is never reused.
    pub fn delete(&self, id: Uuid) -> Result<(), ServiceError> {
        self.store.delete_invoice(id)?;
        let _ = std::fs::remove_dir_all(self.store.paths.invoices().join(id.to_string()));
        Ok(())
    }

    /// A draft prefilled from an existing invoice. `as_revision` keeps the number and its dates.
    pub fn draft_from(&self, record: &InvoiceRecord, as_revision: bool, period: Option<BillingPeriod>) -> Result<InvoiceDraft, ServiceError> {
        let s = &record.latest.snapshot;
        let mut d = self.new_draft(Some(period.unwrap_or(s.period)))?;
        d.amount_text = s.line_item.unit_price.plain();
        d.product_title = s.line_item.title.clone();
        d.product_description = s.line_item.description.clone();
        d.quantity_text = s.line_item.quantity.normalize().to_string();
        d.tax_rate_text = s.tax_rate_percent.normalize().to_string();
        d.currency = s.currency;
        d.email_lines = s.email_lines.iter().map(|l| (l.label.clone(), l.amount.plain())).collect();
        if self.store.load_settings()?.recipients.iter().any(|r| r.id == s.recipient.id) {
            d.recipient_id = Some(s.recipient.id);
        }
        if as_revision {
            d.revising_invoice_id = Some(record.id);
            d.revising_invoice_number = Some(record.number);
            d.dates = s.dates;
            d.overridden_dates = DateField::ALL.into_iter().collect();
        }
        Ok(d)
    }

    // ------------------------------------------------------------- import

    /// Same file, used number, or same period and recipient as an existing invoice.
    pub fn duplicate_check(&self, sha: &str, number: Option<i64>, period: Option<BillingPeriod>, recipient: Option<&str>) -> Result<(bool, bool, Vec<i64>), ServiceError> {
        let used = self.store.used_numbers()?;
        let same_period = self
            .store
            .invoices()?
            .into_iter()
            .filter(|r| Some(r.period()) == period && Some(r.recipient_name()) == recipient)
            .map(|r| r.number)
            .collect();
        Ok((self.store.revisions_with_hash(sha)? > 0, number.is_some_and(|n| used.contains(&n)), same_period))
    }

    /// Stores a confirmed import. The original PDF bytes are kept unchanged.
    pub fn commit_import(&self, pdf: &[u8], original_filename: &str, snapshot: &InvoiceSnapshot, status: InvoiceStatus) -> Result<InvoiceRecord, ServiceError> {
        let sha = crate::sha256_hex(pdf);
        let (same_file, used, _) = self.duplicate_check(&sha, Some(snapshot.number), Some(snapshot.period), Some(&snapshot.recipient.company_name))?;
        if same_file {
            return Err(ServiceError::Import(format!("“{original_filename}” has already been imported.")));
        }
        if used {
            return Err(ServiceError::Import(format!("Invoice number {} already exists in the history.", snapshot.number)));
        }
        let totals = snapshot.totals().map_err(|e| ServiceError::Import(e.to_string()))?;
        let (id, rev) = (Uuid::new_v4(), Uuid::new_v4());
        let safe = match sanitize_filename(original_filename) {
            n if n.is_empty() => "invoice.pdf".to_string(),
            n => n,
        };
        let relative = format!("Invoices/{id}/{rev}/{safe}");
        let path = self.store.paths.absolute(&relative);
        write_verified(pdf, &path).map_err(|e| ServiceError::Storage(e.to_string()))?;
        let new = NewRevision {
            snapshot: snapshot.clone(),
            totals,
            pdf_relative_path: relative,
            pdf_sha256: sha,
            original_filename: original_filename.into(),
            export_path: None,
            source: RevisionSource::Imported,
        };
        self.store.create_invoice(id, rev, &new, status, self.now()).map_err(|e| {
            remove_revision_dir(path.parent().unwrap());
            e.into()
        })
    }

    // ------------------------------------------------------------- startup

    /// Moves files left by interrupted saves aside and checks every stored PDF.
    pub fn startup_recovery(&self) -> (Vec<PathBuf>, Vec<String>) {
        let moved = self.store.quarantine_orphans().unwrap_or_default();
        let problems = self.store.check_stored_pdfs().unwrap_or_else(|e| vec![e.to_string()]);
        remove_empty_dirs(&self.store.paths.invoices());
        (moved, problems)
    }
}

/// Removes a revision folder and its invoice folder when that becomes empty.
fn remove_revision_dir(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    if let Some(parent) = dir.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

fn remove_empty_dirs(dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            if e.path().is_dir() {
                remove_empty_dirs(&e.path());
                let _ = std::fs::remove_dir(e.path());
            }
        }
    }
}
