//! Dev end-to-end check on real local reference PDFs (never committed):
//!   e2e <client: apple|gmail|spark|none> <reference pdf>...
//! Imports the references into a throwaway data folder, confirms the imported payment details,
//! generates the next invoice for "3 456,6", then opens a draft in the chosen client addressed to
//! spike-test@example.com (the real recipient is replaced so nothing can reach a client). Never sends.
use invoice_core::import::import_pdf;
use invoice_core::model::*;
use invoice_core::pdf::PdfGenerator;
use invoice_core::pdf::fonts::FontSet;
use invoice_core::service::*;
use invoice_core::store::*;
use invoice_core::templates;
use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let kind = match args[0].as_str() {
        "apple" => Some(EmailClientKind::AppleMail),
        "gmail" => Some(EmailClientKind::GmailWeb),
        "spark" => Some(EmailClientKind::Spark),
        _ => None,
    };
    let root = std::env::temp_dir().join(format!("invoice-e2e-{}", std::process::id()));
    let out = std::env::temp_dir().join("invoice-e2e-result.txt");
    let mut report = String::new();
    let store = Store::open(AppPaths::new(&root)).unwrap();
    let service = InvoiceService::new(store, Arc::new(PdfGenerator::new(FontSet::standard())));
    let mut settings = AppSettings::default();
    settings.general.export_directory = root.join("export").display().to_string();
    for path in &args[1..] {
        let data = std::fs::read(path).unwrap();
        let name = std::path::Path::new(path).file_name().unwrap().to_string_lossy().to_string();
        let i = import_pdf(data.clone(), &name).unwrap();
        assert!(i.missing_fields().is_empty(), "{:?}", i.missing_fields());
        settings.sender = i.sender.clone().unwrap();
        let mut r = i.recipient.clone().unwrap();
        r.contact_name = "Test Contact".into();
        settings.recipients = vec![r.clone()];
        settings.default_recipient_id = Some(r.id);
        settings.invoice.product_description = i.product_description.clone().unwrap_or_default();
        settings.email.recipient_email = "spike-test@example.com".into(); // never the real client
        service.store.save_settings(&settings).unwrap();
        service.store.confirm_payment(&i.payment, now_unix()).unwrap();
        let mut snap = InvoiceSnapshot {
            number: i.number.unwrap(),
            period: i.period().unwrap(),
            dates: invoice_core::dates::InvoiceDates { issue_date: i.issue_date.unwrap(), due_date: i.due_date.unwrap(), service_period_start: i.service_period_start.unwrap(), service_period_end: i.service_period_end.unwrap() },
            currency: i.currency.unwrap(),
            line_item: LineItem { title: i.product_title.clone().unwrap(), description: i.product_description.clone().unwrap_or_default(), quantity: i.quantity.unwrap(), unit_price: i.unit_price.unwrap() },
            tax_rate_percent: rust_decimal::Decimal::ZERO,
            sender: i.sender.clone().unwrap(),
            recipient: r,
            payment: i.payment.clone(),
            email: settings.email.clone(),
            filename: String::new(),
            email_lines: Vec::new(),
        };
        snap.filename = templates::filename(DEFAULT_FILENAME_TEMPLATE, &templates::values(&snap, None, None)).unwrap();
        service.commit_import(&data, &name, &snap, InvoiceStatus::Paid).unwrap();
    }
    report += &format!("history: {:?}\nnext number: {}\nnext period: {}\n", service.store.invoices().unwrap().iter().map(|r| r.number).collect::<Vec<_>>(), service.suggested_number().unwrap(), service.suggested_next_period().unwrap());
    let mut draft = service.new_draft(Some(service.suggested_next_period().unwrap())).unwrap();
    draft.set_amount_text("3 456,6");
    let dir = service.export_directory().unwrap();
    let t = std::time::Instant::now();
    let outcome = service.generate(&draft, &dir, None).unwrap();
    let GenerateOutcome::Created { record, exported_to } = outcome else { panic!("conflict") };
    report += &format!("generated #{} in {:?} -> {}\nsha256 {}\n", record.number, t.elapsed(), exported_to.file_name().unwrap().to_string_lossy(), record.latest.pdf_sha256);
    let text = invoice_core::pdf::reader::extract_text(&std::fs::read(&exported_to).unwrap()).unwrap().pages[0].full_text();
    report += &format!("amount occurrences: {}\nperiod line: {}\ndue: {}\n", text.matches("$ 3,456.60").count(), text.contains("12/1/2026-12/31/2026"), text.contains("Due by: 2027-01-01"));
    report += &format!("payment equals import: {}\n", record.latest.snapshot.payment == service.store.load_payment().unwrap().details);
    std::fs::copy(&exported_to, std::env::temp_dir().join("invoice-e2e-December.pdf")).unwrap();
    if let Some(k) = kind {
        report += &format!("email {:?}: {:?}\n", k, service.prepare_email(record.id, Some(k)));
        report += &format!("status: {:?}\n", service.store.invoice(record.id).unwrap().unwrap().status);
    }
    std::fs::write(&out, &report).unwrap();
    println!("{report}");
}
