//! Domain model: profiles, payment details, settings, invoice snapshots and history records.

use crate::dates::{BillingPeriod, InvoiceDates};
use crate::money::{Currency, Money, MoneyError};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct SenderProfile {
    pub full_name: String,
    pub legal_name: String,
    pub address: String,
    pub country: String,
    pub email: String,
    pub phone: String,
    pub tax_id: String,
}

impl SenderProfile {
    pub fn first_name(&self) -> String {
        self.full_name.split_whitespace().next().unwrap_or(&self.full_name).to_string()
    }
    pub fn last_name(&self) -> String {
        self.full_name.split_whitespace().last().unwrap_or(&self.full_name).to_string()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct RecipientProfile {
    pub id: Uuid,
    pub company_name: String,
    pub address: String,
    pub country: String,
    /// Printed in the "To" block.
    pub email: String,
    /// Greeted in the email.
    pub contact_name: String,
}

impl Default for RecipientProfile {
    fn default() -> Self {
        RecipientProfile {
            id: Uuid::new_v4(),
            company_name: String::new(),
            address: String::new(),
            country: String::new(),
            email: String::new(),
            contact_name: String::new(),
        }
    }
}

/// Bank details, stored verbatim: never trimmed, re-cased, transliterated or "fixed".
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct PaymentDetails {
    pub bank_name: String,
    pub swift: String,
    pub iban: String,
    pub beneficiary_name: String,
    pub georgian_tin: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PaymentField {
    BankName,
    Swift,
    Iban,
    BeneficiaryName,
    GeorgianTin,
}

impl PaymentField {
    pub const ALL: [PaymentField; 5] =
        [PaymentField::BankName, PaymentField::Swift, PaymentField::Iban, PaymentField::BeneficiaryName, PaymentField::GeorgianTin];

    pub fn title(self) -> &'static str {
        match self {
            PaymentField::BankName => "Beneficiary’s Bank",
            PaymentField::Swift => "SWIFT",
            PaymentField::Iban => "Beneficiary’s IBAN",
            PaymentField::BeneficiaryName => "Name of Beneficiary",
            PaymentField::GeorgianTin => "Georgian TIN",
        }
    }

    /// Exact label printed in the PDF, including punctuation and the trailing space.
    pub fn pdf_label(self) -> &'static str {
        match self {
            PaymentField::BankName => "Beneficiary’s Bank: ",
            PaymentField::Swift => "Swift: ",
            PaymentField::Iban => "Beneficiary’s IBAN ",
            PaymentField::BeneficiaryName => "Name of Beneficiary ",
            PaymentField::GeorgianTin => "Georgian TIN: ",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            PaymentField::BankName => "bank_name",
            PaymentField::Swift => "swift",
            PaymentField::Iban => "iban",
            PaymentField::BeneficiaryName => "beneficiary_name",
            PaymentField::GeorgianTin => "georgian_tin",
        }
    }
}

impl PaymentDetails {
    pub fn get(&self, f: PaymentField) -> &str {
        match f {
            PaymentField::BankName => &self.bank_name,
            PaymentField::Swift => &self.swift,
            PaymentField::Iban => &self.iban,
            PaymentField::BeneficiaryName => &self.beneficiary_name,
            PaymentField::GeorgianTin => &self.georgian_tin,
        }
    }

    pub fn get_mut(&mut self, f: PaymentField) -> &mut String {
        match f {
            PaymentField::BankName => &mut self.bank_name,
            PaymentField::Swift => &mut self.swift,
            PaymentField::Iban => &mut self.iban,
            PaymentField::BeneficiaryName => &mut self.beneficiary_name,
            PaymentField::GeorgianTin => &mut self.georgian_tin,
        }
    }

    pub fn pdf_line(&self, f: PaymentField) -> String {
        format!("{}{}", f.pdf_label(), self.get(f))
    }

    pub fn changed_fields(&self, other: &PaymentDetails) -> Vec<PaymentField> {
        PaymentField::ALL.into_iter().filter(|f| self.get(*f) != other.get(*f)).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaymentIssue {
    Missing(PaymentField),
    SurroundingWhitespace(PaymentField),
    LineBreak(PaymentField),
    RepeatedSpaces(PaymentField),
    InvalidIbanFormat,
    InvalidIbanChecksum,
    InvalidSwiftFormat,
}

impl PaymentIssue {
    /// Blocking issues prevent generation; the others are warnings shown before confirmation.
    pub fn is_blocking(&self) -> bool {
        // A malformed IBAN blocks too: the PDF verifier requires exactly one well-formed IBAN, so
        // every invoice would fail verification. Values are never changed automatically.
        matches!(self, PaymentIssue::Missing(_) | PaymentIssue::SurroundingWhitespace(_) | PaymentIssue::LineBreak(_) | PaymentIssue::RepeatedSpaces(_) | PaymentIssue::InvalidIbanFormat)
    }

    pub fn message(&self) -> String {
        match self {
            PaymentIssue::Missing(f) => format!("{} is empty.", f.title()),
            PaymentIssue::SurroundingWhitespace(f) => format!("{} starts or ends with whitespace.", f.title()),
            PaymentIssue::LineBreak(f) => format!("{} contains a line break.", f.title()),
            PaymentIssue::RepeatedSpaces(f) => format!("{} contains two or more spaces in a row.", f.title()),
            PaymentIssue::InvalidIbanFormat => {
                "The IBAN must be written without spaces: 2 letters, 2 digits, then letters and digits (e.g. GB82WEST12345698765432).".into()
            }
            PaymentIssue::InvalidIbanChecksum => {
                "The IBAN check digits are not valid (ISO 13616 mod-97 check failed). Check every character.".into()
            }
            PaymentIssue::InvalidSwiftFormat => "The SWIFT/BIC code should be 8 or 11 letters/digits.".into(),
        }
    }
}

/// Reports problems in payment details. Never modifies values.
pub fn validate_payment(p: &PaymentDetails) -> Vec<PaymentIssue> {
    let mut issues = Vec::new();
    for f in PaymentField::ALL {
        let v = p.get(f);
        if v.is_empty() {
            issues.push(PaymentIssue::Missing(f));
            continue;
        }
        if v.trim() != v {
            issues.push(PaymentIssue::SurroundingWhitespace(f));
        }
        if v.contains(['\n', '\r']) {
            issues.push(PaymentIssue::LineBreak(f));
        }
        if v.contains("  ") {
            issues.push(PaymentIssue::RepeatedSpaces(f));
        }
    }
    if !p.iban.is_empty() {
        if !iban_well_formed(&p.iban) {
            issues.push(PaymentIssue::InvalidIbanFormat);
        } else if !iban_checksum_valid(&p.iban) {
            issues.push(PaymentIssue::InvalidIbanChecksum);
        }
    }
    if !p.swift.is_empty() && !swift_well_formed(&p.swift) {
        issues.push(PaymentIssue::InvalidSwiftFormat);
    }
    issues
}

pub fn iban_well_formed(iban: &str) -> bool {
    let c: Vec<char> = iban.chars().collect();
    (15..=34).contains(&c.len())
        && c[0].is_ascii_uppercase()
        && c[1].is_ascii_uppercase()
        && c[2].is_ascii_digit()
        && c[3].is_ascii_digit()
        && c[4..].iter().all(|x| x.is_ascii_digit() || x.is_ascii_uppercase())
}

/// ISO 13616 mod-97 check.
pub fn iban_checksum_valid(iban: &str) -> bool {
    if !iban_well_formed(iban) {
        return false;
    }
    let rearranged: String = iban[4..].chars().chain(iban[..4].chars()).collect();
    let mut rem: u32 = 0;
    for ch in rearranged.chars() {
        let v = if ch.is_ascii_digit() { ch as u32 - '0' as u32 } else { ch as u32 - 'A' as u32 + 10 };
        for d in v.to_string().chars() {
            rem = (rem * 10 + d.to_digit(10).unwrap()) % 97;
        }
    }
    rem == 1
}

pub fn swift_well_formed(s: &str) -> bool {
    let c: Vec<char> = s.chars().collect();
    (c.len() == 8 || c.len() == 11)
        && c[..6].iter().all(|x| x.is_ascii_uppercase())
        && c[6..].iter().all(|x| x.is_ascii_uppercase() || x.is_ascii_digit())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredPayment {
    pub details: PaymentDetails,
    /// Unix seconds of the explicit confirmation; None = never confirmed.
    pub confirmed_at: Option<i64>,
    pub version: i64,
}

impl StoredPayment {
    pub fn is_confirmed(&self) -> bool {
        self.confirmed_at.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EmailClientKind {
    /// Apple Mail (macOS): the draft is created with the PDF attached, and confirmed.
    AppleMail,
    /// Gmail in the default web browser. The PDF is attached by hand (⌘V or drag).
    GmailWeb,
    /// Spark (macOS): through Spark's CLI with the PDF attached (needs Triage access, Spark Pro),
    /// otherwise the message opens and the PDF is attached by hand.
    Spark,
    /// Sent by the app itself over SMTP — only from the email preview, after the user presses Send.
    Smtp,
    /// An option saved by an older version that no longer exists (System Default, Outlook,
    /// Thunderbird, xdg-email, mailto). Treated as the platform default.
    #[serde(other)]
    Unsupported,
}

impl Default for EmailClientKind {
    fn default() -> Self {
        if cfg!(target_os = "macos") { EmailClientKind::AppleMail } else { EmailClientKind::GmailWeb }
    }
}

impl EmailClientKind {
    pub fn title(self) -> &'static str {
        match self {
            EmailClientKind::AppleMail => "Apple Mail",
            EmailClientKind::GmailWeb => "Gmail in the browser",
            EmailClientKind::Spark => "Spark",
            EmailClientKind::Smtp => "SMTP — send from this app (recommended)",
            EmailClientKind::Unsupported => "No longer available",
        }
    }

    pub fn available_on_this_platform() -> Vec<EmailClientKind> {
        use EmailClientKind::*;
        // SMTP first: the only option that attaches the PDF and sends without manual steps everywhere.
        if cfg!(target_os = "macos") { vec![Smtp, AppleMail, GmailWeb, Spark] } else { vec![Smtp, GmailWeb] }
    }
}

pub const DEFAULT_SUBJECT_TEMPLATE: &str = "Invoice — {{month}} {{year}} — {{sender_name}}";
pub const DEFAULT_BODY_TEMPLATE: &str = "Hi {{recipient_first_name}},\n\nPlease find attached my invoice for {{month}} {{year}}.\n\nThank you!";
/// Opening of an email with a breakdown: a short greeting before the list.
pub const BREAKDOWN_INTRO: &str = "Hi {{recipient_first_name}},\n\nHere is the breakdown for {{month}} {{year}}:";
pub const DEFAULT_SIGNATURE: &str = "Best regards,\n{{sender_first_name}}";
pub const DEFAULT_FILENAME_TEMPLATE: &str = "{{sender_last_name}} Invoice {{month}} {{year}}";

/// How the SMTP connection is encrypted. There is deliberately no plain-text mode for real servers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SmtpSecurity {
    /// Implicit TLS, usually port 465 (Gmail: smtp.gmail.com:465).
    #[default]
    SslTls,
    /// STARTTLS upgrade, usually port 587. The upgrade is required, never optional.
    StartTls,
}

impl SmtpSecurity {
    pub fn title(self) -> &'static str {
        match self {
            SmtpSecurity::SslTls => "SSL/TLS",
            SmtpSecurity::StartTls => "STARTTLS",
        }
    }
    pub fn default_port(self) -> u16 {
        match self {
            SmtpSecurity::SslTls => 465,
            SmtpSecurity::StartTls => 587,
        }
    }
}

pub const GMAIL_SMTP_HOST: &str = "smtp.gmail.com";
/// Google's page for creating an app password (needs 2-Step Verification).
pub const GMAIL_APP_PASSWORDS_URL: &str = "https://myaccount.google.com/apppasswords";

/// SMTP account. The password is never stored here: it lives in the system keychain.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct SmtpSettings {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    /// Login, usually the full email address.
    pub username: String,
    /// The From address; empty = the username.
    pub from_address: String,
}

impl Default for SmtpSettings {
    fn default() -> Self {
        SmtpSettings { host: GMAIL_SMTP_HOST.into(), port: 465, security: SmtpSecurity::SslTls, username: String::new(), from_address: String::new() }
    }
}

impl SmtpSettings {
    pub fn from_address(&self) -> &str {
        if self.from_address.trim().is_empty() { self.username.trim() } else { self.from_address.trim() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct EmailSettings {
    pub recipient_email: String,
    pub cc: String,
    pub bcc: String,
    pub sender_display_name: String,
    pub signature: String,
    /// Off when the mail client adds its own signature.
    pub append_signature: bool,
    pub preferred_client: EmailClientKind,
    /// Apple Mail sender, e.g. `Jane <jane@example.com>`. Empty = client default.
    pub preferred_sender_account: String,
    pub subject_template: String,
    pub body_template: String,
    pub smtp: SmtpSettings,
}

impl Default for EmailSettings {
    fn default() -> Self {
        EmailSettings {
            recipient_email: String::new(),
            cc: String::new(),
            bcc: String::new(),
            sender_display_name: String::new(),
            signature: DEFAULT_SIGNATURE.into(),
            append_signature: true,
            preferred_client: EmailClientKind::default(),
            preferred_sender_account: String::new(),
            subject_template: DEFAULT_SUBJECT_TEMPLATE.into(),
            body_template: DEFAULT_BODY_TEMPLATE.into(),
            smtp: SmtpSettings::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct InvoiceDefaults {
    pub product_title: String,
    pub product_description: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub quantity: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub tax_rate_percent: Decimal,
    pub currency: Currency,
    pub filename_template: String,
    /// First number when the history is empty (confirmed by the user).
    pub starting_invoice_number: i64,
}

impl Default for InvoiceDefaults {
    fn default() -> Self {
        InvoiceDefaults {
            product_title: "Software development, consulting".into(),
            product_description: String::new(),
            quantity: Decimal::ONE,
            tax_rate_percent: Decimal::ZERO,
            currency: Currency::Usd,
            filename_template: DEFAULT_FILENAME_TEMPLATE.into(),
            starting_invoice_number: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    pub appearance: Appearance,
    /// Empty = `~/Documents/Invoices`.
    pub export_directory: String,
    pub last_export_directory: String,
    pub confirm_before_email: bool,
    /// The daily update check is on unless this is set (Settings › General › Updates).
    pub update_checks_off: bool,
    /// Unix time of the last update check.
    pub last_update_check: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub general: GeneralSettings,
    pub sender: SenderProfile,
    pub recipients: Vec<RecipientProfile>,
    pub default_recipient_id: Option<Uuid>,
    pub invoice: InvoiceDefaults,
    pub email: EmailSettings,
    pub onboarding_completed: bool,
}

impl AppSettings {
    pub fn default_recipient(&self) -> Option<&RecipientProfile> {
        self.default_recipient_id
            .and_then(|id| self.recipients.iter().find(|r| r.id == id))
            .or_else(|| self.recipients.first())
    }

    pub fn recipient(&self, id: Option<Uuid>) -> Option<&RecipientProfile> {
        match id {
            Some(id) => self.recipients.iter().find(|r| r.id == id).or_else(|| self.default_recipient()),
            None => self.default_recipient(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LineItem {
    pub title: String,
    pub description: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub quantity: Decimal,
    pub unit_price: Money,
}

/// All derived money values. Produced only by `compute_totals`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InvoiceTotals {
    #[serde(with = "rust_decimal::serde::str")]
    pub quantity: Decimal,
    pub unit_price: Money,
    pub subtotal: Money,
    #[serde(with = "rust_decimal::serde::str")]
    pub tax_rate_percent: Decimal,
    pub tax_amount: Money,
    pub total: Money,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CalculationError {
    #[error("Quantity must be greater than zero.")]
    InvalidQuantity,
    #[error("Tax rate must be between 0 and 100 percent.")]
    InvalidTaxRate,
    #[error("{0}")]
    Money(#[from] MoneyError),
}

/// subtotal = round(qty × price, 2); tax = round(subtotal × rate / 100, 2); total = subtotal + tax.
pub fn compute_totals(item: &LineItem, tax_rate_percent: Decimal) -> Result<InvoiceTotals, CalculationError> {
    if item.quantity <= Decimal::ZERO {
        return Err(CalculationError::InvalidQuantity);
    }
    if tax_rate_percent < Decimal::ZERO || tax_rate_percent > Decimal::from(100) {
        return Err(CalculationError::InvalidTaxRate);
    }
    let c = item.unit_price.currency;
    let product = item.unit_price.decimal().checked_mul(item.quantity).ok_or(MoneyError::Overflow)?;
    let subtotal = Money::rounding(product, c)?;
    let tax = Money::rounding(subtotal.decimal() * tax_rate_percent / Decimal::from(100), c)?;
    let total = subtotal.checked_add(tax)?;
    Ok(InvoiceTotals {
        quantity: item.quantity,
        unit_price: item.unit_price,
        subtotal,
        tax_rate_percent,
        tax_amount: tax,
        total,
    })
}

/// One line of the optional breakdown shown in the email body (never in the PDF),
/// e.g. "Subscription — $ 20.00". The lines must add up to the invoice total.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EmailLine {
    pub label: String,
    pub amount: Money,
}

/// Everything printed on, and mailed with, one invoice revision. Later settings changes never alter it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InvoiceSnapshot {
    pub number: i64,
    pub period: BillingPeriod,
    pub dates: InvoiceDates,
    pub currency: Currency,
    pub line_item: LineItem,
    #[serde(with = "rust_decimal::serde::str")]
    pub tax_rate_percent: Decimal,
    pub sender: SenderProfile,
    pub recipient: RecipientProfile,
    pub payment: PaymentDetails,
    pub email: EmailSettings,
    pub filename: String,
    /// Email-only breakdown; its sum equals the invoice total (checked before generating and mailing).
    #[serde(default)]
    pub email_lines: Vec<EmailLine>,
}

impl InvoiceSnapshot {
    /// Sum of the email breakdown lines, if there are any.
    pub fn email_lines_total(&self) -> Option<Result<Money, MoneyError>> {
        if self.email_lines.is_empty() {
            return None;
        }
        Some(self.email_lines.iter().try_fold(Money::zero(self.currency), |acc, l| acc.checked_add(l.amount)))
    }

    pub fn totals(&self) -> Result<InvoiceTotals, CalculationError> {
        compute_totals(&self.line_item, self.tax_rate_percent)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InvoiceStatus {
    Draft,
    Generated,
    EmailPrepared,
    Sent,
    Paid,
    Archived,
}

impl InvoiceStatus {
    pub const ALL: [InvoiceStatus; 6] = [
        InvoiceStatus::Draft,
        InvoiceStatus::Generated,
        InvoiceStatus::EmailPrepared,
        InvoiceStatus::Sent,
        InvoiceStatus::Paid,
        InvoiceStatus::Archived,
    ];

    pub fn title(self) -> &'static str {
        match self {
            InvoiceStatus::Draft => "Draft",
            InvoiceStatus::Generated => "Generated",
            InvoiceStatus::EmailPrepared => "Email Prepared",
            InvoiceStatus::Sent => "Sent",
            InvoiceStatus::Paid => "Paid",
            InvoiceStatus::Archived => "Archived",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            InvoiceStatus::Draft => "draft",
            InvoiceStatus::Generated => "generated",
            InvoiceStatus::EmailPrepared => "email_prepared",
            InvoiceStatus::Sent => "sent",
            InvoiceStatus::Paid => "paid",
            InvoiceStatus::Archived => "archived",
        }
    }

    pub fn from_key(k: &str) -> Option<InvoiceStatus> {
        InvoiceStatus::ALL.into_iter().find(|s| s.key() == k)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RevisionSource {
    Generated,
    Imported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvoiceRevision {
    pub id: Uuid,
    pub invoice_id: Uuid,
    pub revision: i64,
    pub snapshot: InvoiceSnapshot,
    pub totals: InvoiceTotals,
    /// The app's own copy, relative to the data root.
    pub pdf_relative_path: String,
    pub pdf_sha256: String,
    pub original_filename: String,
    pub export_path: Option<String>,
    pub source: RevisionSource,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvoiceRecord {
    pub id: Uuid,
    pub number: i64,
    pub status: InvoiceStatus,
    pub created_at: i64,
    pub updated_at: i64,
    pub latest: InvoiceRevision,
    pub revision_count: i64,
}

impl InvoiceRecord {
    pub fn period(&self) -> BillingPeriod {
        self.latest.snapshot.period
    }
    pub fn total(&self) -> Money {
        self.latest.totals.total
    }
    pub fn recipient_name(&self) -> &str {
        &self.latest.snapshot.recipient.company_name
    }
}
