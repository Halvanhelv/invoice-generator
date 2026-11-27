//! Regression tests for bugs found by a review pass (each failed before its fix).
mod common;
use common::*;
use invoice_core::backup;
use invoice_core::dates::*;
use invoice_core::email::*;
use invoice_core::model::*;
use invoice_core::money::*;
use invoice_core::pdf::fonts::FontSet;
use invoice_core::pdf::{InvoicePdfGenerator, PdfGenerator};
use invoice_core::service::*;
use invoice_core::store::*;
use std::sync::Arc;

struct NoopClient;
impl EmailClient for NoopClient {
    fn name(&self) -> String { "Mock".into() }
    fn is_available(&self) -> bool { true }
    fn compose(&self, _m: &EmailMessage) -> Result<ComposeResult, ClientError> {
        Ok(ComposeResult { client: "Mock".into(), attachment_confirmed: true, note: String::new(), pdf_on_clipboard: None })
    }
}

fn service(tmp: &tempfile::TempDir) -> InvoiceService {
    let store = Store::open(AppPaths::new(tmp.path().join("data"))).unwrap();
    let mut s = settings();
    s.invoice.starting_invoice_number = 37;
    store.save_settings(&s).unwrap();
    store.confirm_payment(&payment(), 1).unwrap();
    InvoiceService::with(
        store,
        Arc::new(PdfGenerator::new(FontSet::standard())),
        Box::new(|_| Box::new(NoopClient)),
        Box::new(|| (CalendarDate::new(2026, 12, 28).unwrap(), 1_800_000_000)),
    )
    .with_smtp(Box::new(|_, _, _| Ok(())))
}

fn generate(svc: &InvoiceService, tmp: &tempfile::TempDir, amount: &str) -> InvoiceRecord {
    let mut d = svc.new_draft(Some(BillingPeriod::new(2026, 12).unwrap())).unwrap();
    d.set_amount_text(amount);
    match svc.generate(&d, &tmp.path().join("export"), None).unwrap() {
        GenerateOutcome::Created { record, .. } => *record,
        o => panic!("{o:?}"),
    }
}

#[test]
fn bug_backup_fails_when_a_stored_filename_contains_double_dot() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = service(&tmp);
    let g = PdfGenerator::new(FontSet::standard());
    let s = november();
    let pdf = g.generate(&s).unwrap().data;
    // A perfectly ordinary file name with a double dot (typo) in it.
    svc.commit_import(&pdf, "Sample Invoice Nov..2026.pdf", &s, InvoiceStatus::Paid).unwrap();
    let r = backup::create(&svc.store, &tmp.path().join("b.invoicebackup"));
    assert!(r.is_ok(), "backup must succeed, got {r:?}");
}

#[test]
fn bug_smtp_send_demotes_paid_invoice_to_sent() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = service(&tmp);
    let mut s = svc.store.load_settings().unwrap();
    s.email.preferred_client = EmailClientKind::Smtp;
    s.email.smtp.username = "alex@example.com".into();
    svc.store.save_settings(&s).unwrap();
    svc.save_smtp_password(&s.email.smtp, "pw").unwrap();
    let rec = generate(&svc, &tmp, "100");
    svc.set_status(rec.id, InvoiceStatus::Paid).unwrap();
    svc.send_smtp(rec.id).unwrap(); // e.g. re-sending a copy / reminder
    let st = svc.store.invoice(rec.id).unwrap().unwrap().status;
    assert_eq!(st, InvoiceStatus::Paid, "a paid invoice must stay paid");
}

#[test]
fn bug_us_dollar_prefix_accepted_for_eur() {
    let r = parse_amount("US$100", Currency::Eur);
    assert!(r.is_err(), "US$100 must not be read as EUR: {r:?}");
}

#[test]
fn text_the_pdf_check_would_reject_is_reported_by_validation_first() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = service(&tmp);
    for (description, expected) in [
        ("Sprint ending 2026-12-31", "date"),
        ("Includes $ 20.00 subscription", "amount"),
        ("Ref GB33BUKB20201555555555", "bank account"),
        ("Tab\there", "invisible"),
    ] {
        let mut d = svc.new_draft(Some(BillingPeriod::new(2026, 12).unwrap())).unwrap();
        d.set_amount_text("100");
        d.product_description = description.into();
        let v = svc.validate(&d).unwrap();
        assert!(!v.can_generate(), "{description}");
        assert!(v.issues.iter().any(|i| i.message.contains(expected)), "{description}: {:?}", v.issues);
    }
    // Plain text, a newline and "$20.00" (no space, which the PDF check accepts) still generate.
    let mut d = svc.new_draft(Some(BillingPeriod::new(2026, 12).unwrap())).unwrap();
    d.set_amount_text("100");
    d.product_description = "Web development\nincl. $20.00 tools".into();
    assert!(svc.validate(&d).unwrap().can_generate());
    assert!(svc.generate(&d, &tmp.path().join("export"), None).is_ok());
}

#[test]
fn bug_greeting_without_contact_name_is_hi_space_comma() {
    let mut s = november();
    s.recipient.contact_name = String::new();
    let (_, body) = subject_and_body(&s, Some(&s.totals().unwrap()), "x.pdf").unwrap();
    assert!(!body.starts_with("Hi ,"), "body: {body:?}");
}

#[test]
fn bug_second_recipient_gets_mailed_to_first_recipients_address() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = service(&tmp);
    let mut s = svc.store.load_settings().unwrap();
    // As onboarding leaves it: global Recipient Email = first client's address.
    let mut b = recipient();
    b.id = uuid::Uuid::from_u128(2);
    b.company_name = "Other Client GmbH".into();
    b.email = "ap@other.example".into();
    s.recipients.push(b.clone());
    svc.store.save_settings(&s).unwrap();
    let mut d = svc.new_draft(Some(BillingPeriod::new(2026, 12).unwrap())).unwrap();
    d.set_amount_text("100");
    d.recipient_id = Some(b.id);
    let rec = match svc.generate(&d, &tmp.path().join("export"), None).unwrap() {
        GenerateOutcome::Created { record, .. } => *record,
        o => panic!("{o:?}"),
    };
    assert_eq!(rec.latest.snapshot.recipient.company_name, "Other Client GmbH");
    let m = svc.email_message(&rec).unwrap();
    assert_eq!(m.to, vec!["ap@other.example".to_string()], "invoice for Other Client is mailed to {:?}", m.to);
}

#[test]
fn iban_with_spaces_is_blocked_at_confirmation_and_never_changed() {
    let mut p = payment();
    p.iban = "GB82 WEST 1234 5698 7654 32".into();
    let issues = validate_payment(&p);
    assert!(issues.iter().any(|i| i.is_blocking() && i.message().contains("without spaces")), "{issues:?}");
    assert_eq!(p.iban, "GB82 WEST 1234 5698 7654 32", "values are never changed automatically");
}

#[test]
fn bug_backup_and_restore_fail_for_generated_invoice_when_template_value_ends_with_dot() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = service(&tmp);
    let mut s = svc.store.load_settings().unwrap();
    s.invoice.filename_template = "Invoice {{month}} {{year}} {{recipient_company}}".into();
    s.recipients[0].company_name = "Example Consulting Inc.".into();
    svc.store.save_settings(&s).unwrap();
    let rec = generate(&svc, &tmp, "100");
    assert!(rec.latest.original_filename.ends_with("Inc..pdf"), "{}", rec.latest.original_filename);
    let r = backup::create(&svc.store, &tmp.path().join("b.invoicebackup"));
    assert!(r.is_ok(), "Export Backup fails: {r:?}");
}

#[test]
fn bug_restore_impossible_once_such_a_file_exists() {
    // Make a valid backup first (clean data), then add a ".." file, then try to restore.
    let tmp = tempfile::tempdir().unwrap();
    let svc = service(&tmp);
    generate(&svc, &tmp, "100");
    let good = tmp.path().join("good.invoicebackup");
    backup::create(&svc.store, &good).unwrap();
    let g = PdfGenerator::new(FontSet::standard());
    let s = november();
    svc.commit_import(&g.generate(&s).unwrap().data, "Nov..pdf", &s, InvoiceStatus::Paid).unwrap();
    let r = backup::restore(&good, &svc.store);
    assert!(r.is_ok(), "restoring a valid backup fails: {r:?}");
}

#[test]
fn characters_the_font_cannot_print_are_reported_before_generating() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = service(&tmp);
    let mut s = svc.store.load_settings().unwrap();
    s.recipients[0].address = "12 Rustaveli Ave, თბილისი".into();
    svc.store.save_settings(&s).unwrap();
    let mut d = svc.new_draft(Some(BillingPeriod::new(2026, 12).unwrap())).unwrap();
    d.set_amount_text("100");
    let v = svc.validate(&d).unwrap();
    assert!(!v.can_generate());
    assert!(v.issues.iter().any(|i| i.message.contains("cannot print")), "{:?}", v.issues);
}


#[test]
fn table_verification_false_positives() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = service(&tmp);
    for desc in ["Includes $ 20.00 subscription", "Line one\nLine two", "Tab\there", "Ref GB33BUKB20201555555555"] {
        let mut d = svc.new_draft(Some(BillingPeriod::new(2026, 12).unwrap())).unwrap();
        d.set_amount_text("100");
        d.product_description = desc.into();
        let v = svc.validate(&d).unwrap();
        let r = svc.generate(&d, &tmp.path().join(format!("export-{}", desc.len())), None);
        eprintln!("DESC {desc:?}: can_generate={} -> {}", v.can_generate(), match &r { Ok(_) => "OK".into(), Err(e) => e.to_string().replace('\n', " | ") });
    }
}

#[test]
fn spark_attachment_is_confirmed_only_from_the_attachments_list() {
    use invoice_core::email::lists_attachment;
    use serde_json::json;
    let name = "Doe Invoice December 2026.pdf";
    assert!(lists_attachment(&json!({"draft": {"id": "1", "attachments": [{"name": name, "size": 100}]}}), name));
    assert!(lists_attachment(&json!({"messages": [{"attachmentNames": [name]}]}), name));
    // The file name in the body or subject is not an attachment.
    assert!(!lists_attachment(&json!({"draft": {"body": format!("Attached: {name}"), "attachments": []}}), name));
    assert!(!lists_attachment(&json!({"subject": name}), name));
}
