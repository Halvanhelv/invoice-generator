//! Shared test helpers. Synthetic data only; real documents are read from the git-ignored
//! `LocalReference/` folder and tests that need them are skipped when it is absent.
#![allow(dead_code)]

use invoice_core::dates::*;
use invoice_core::import::{ImportedInvoice, import_pdf};
use invoice_core::model::*;
use invoice_core::money::*;
use invoice_core::templates;
use rust_decimal::Decimal;
use std::path::PathBuf;
use uuid::Uuid;

pub fn sender() -> SenderProfile {
    SenderProfile {
        full_name: "Alex Sample".into(),
        legal_name: "P/E Alex Sample".into(),
        address: "Sample Republic, Exampletown st. Testing Avenue, N12, building. 34".into(),
        country: "Sample Republic".into(),
        email: "alex@example.com".into(),
        phone: "+10000000000".into(),
        tax_id: String::new(),
    }
}

pub fn recipient() -> RecipientProfile {
    RecipientProfile {
        id: Uuid::from_u128(1),
        company_name: "Example Consulting, LLC".into(),
        address: "1 Example Street, #1A  Springfield, ZZ 00000".into(),
        country: "United States of America".into(),
        email: "billing@example.com".into(),
        contact_name: "Jordan".into(),
    }
}

/// ISO 13616 documentation example IBAN — valid checksum, not a real account.
pub fn payment() -> PaymentDetails {
    PaymentDetails {
        bank_name: "JSC Example Bank".into(),
        swift: "EXAMGB22".into(),
        iban: "GB82WEST12345698765432".into(),
        beneficiary_name: "P/E Alex Sample".into(),
        georgian_tin: "000000000".into(),
    }
}

pub fn settings() -> AppSettings {
    let mut s = AppSettings::default();
    s.sender = sender();
    s.recipients = vec![recipient()];
    s.default_recipient_id = Some(recipient().id);
    s.invoice.product_description = "Web development for Example Consulting LLC".into();
    s.email.recipient_email = "billing@example.com".into();
    s.onboarding_completed = true;
    s
}

pub fn d(y: i32, m: u8, day: u8) -> CalendarDate {
    CalendarDate::new(y, m, day).unwrap()
}

pub fn p(y: i32, m: u8) -> BillingPeriod {
    BillingPeriod::new(y, m).unwrap()
}

pub fn snapshot(number: i64, period: BillingPeriod, amount: &str, issue: CalendarDate) -> InvoiceSnapshot {
    let s = settings();
    let mut dates = InvoiceDates::defaults(period, issue);
    dates.issue_date = issue;
    let mut snap = InvoiceSnapshot {
        number,
        period,
        dates,
        currency: Currency::Usd,
        line_item: LineItem {
            title: s.invoice.product_title.clone(),
            description: s.invoice.product_description.clone(),
            quantity: Decimal::ONE,
            unit_price: parse_amount(amount, Currency::Usd).unwrap().money,
        },
        tax_rate_percent: Decimal::ZERO,
        sender: sender(),
        recipient: recipient(),
        payment: payment(),
        email: s.email.clone(),
        filename: String::new(),
        email_lines: Vec::new(),
    };
    snap.filename = templates::filename(&s.invoice.filename_template, &templates::values(&snap, None, None)).unwrap();
    snap
}

pub fn november() -> InvoiceSnapshot {
    snapshot(38, p(2026, 11), "3456.60", d(2026, 11, 26))
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn artifacts_dir() -> PathBuf {
    let dir = repo_root().join("QA/artifacts");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Imported local reference invoices sorted by number, or None (test skipped) when absent.
pub fn references() -> Option<Vec<ImportedInvoice>> {
    let dir = std::env::var("INVOICE_REFERENCE_DIR").map(PathBuf::from).unwrap_or_else(|_| repo_root().join("LocalReference"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).ok()?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))).collect();
    files.sort();
    if files.is_empty() {
        eprintln!("SKIPPED: no local reference PDFs in {}", dir.display());
        return None;
    }
    let mut all: Vec<ImportedInvoice> = files.iter().map(|f| import_pdf(std::fs::read(f).unwrap(), &f.file_name().unwrap().to_string_lossy()).unwrap()).collect();
    all.sort_by_key(|i| i.number);
    Some(all)
}

/// A snapshot reproducing an imported reference exactly.
pub fn snapshot_from(i: &ImportedInvoice) -> InvoiceSnapshot {
    assert!(i.missing_fields().is_empty(), "reference import incomplete: {:?}", i.missing_fields());
    let mut snap = InvoiceSnapshot {
        number: i.number.unwrap(),
        period: i.period().unwrap(),
        dates: InvoiceDates {
            issue_date: i.issue_date.unwrap(),
            due_date: i.due_date.unwrap(),
            service_period_start: i.service_period_start.unwrap(),
            service_period_end: i.service_period_end.unwrap(),
        },
        currency: i.currency.unwrap(),
        line_item: LineItem {
            title: i.product_title.clone().unwrap(),
            description: i.product_description.clone().unwrap_or_default(),
            quantity: i.quantity.unwrap(),
            unit_price: i.unit_price.unwrap(),
        },
        tax_rate_percent: Decimal::ZERO,
        sender: i.sender.clone().unwrap(),
        recipient: i.recipient.clone().unwrap(),
        payment: i.payment.clone(),
        email: EmailSettings::default(),
        filename: String::new(),
        email_lines: Vec::new(),
    };
    snap.filename = templates::filename(DEFAULT_FILENAME_TEMPLATE, &templates::values(&snap, None, None)).unwrap();
    snap
}
