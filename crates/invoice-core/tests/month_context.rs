//! The month picked in the form is the month that gets invoiced: no second invoice for a month,
//! no invoice for a future month and no overwritten PDF of another invoice without saying so.
//! Each test failed before its fix.
mod common;
use common::*;
use invoice_core::dates::*;
use invoice_core::email::*;
use invoice_core::export::ConflictResolution;
use invoice_core::model::*;
use invoice_core::pdf::PdfGenerator;
use invoice_core::pdf::fonts::FontSet;
use invoice_core::service::*;
use invoice_core::store::*;
use invoice_core::validation::{InvoiceDraft, IssueKind, Severity};
use std::path::PathBuf;
use std::sync::Arc;

struct NoopClient;
impl EmailClient for NoopClient {
    fn name(&self) -> String {
        "Mock".into()
    }
    fn is_available(&self) -> bool {
        true
    }
    fn compose(&self, _m: &EmailMessage) -> Result<ComposeResult, ClientError> {
        Ok(ComposeResult { client: "Mock".into(), attachment_confirmed: true, note: String::new(), pdf_on_clipboard: None })
    }
}

struct Env {
    _tmp: tempfile::TempDir,
    export: PathBuf,
    service: InvoiceService,
}

/// Today is December 17, 2026.
fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(AppPaths::new(tmp.path().join("data"))).unwrap();
    let mut s = settings();
    s.invoice.starting_invoice_number = 37;
    store.save_settings(&s).unwrap();
    store.confirm_payment(&payment(), 1).unwrap();
    let service = InvoiceService::with(
        store,
        Arc::new(PdfGenerator::new(FontSet::standard())),
        Box::new(|_| Box::new(NoopClient)),
        Box::new(|| (CalendarDate::new(2026, 12, 17).unwrap(), 1_800_000_000)),
    );
    Env { export: tmp.path().join("export"), _tmp: tmp, service }
}

fn draft(e: &Env, period: BillingPeriod, amount: &str) -> InvoiceDraft {
    let mut d = e.service.new_draft(Some(period)).unwrap();
    d.set_amount_text(amount);
    d
}

fn created(o: GenerateOutcome) -> (InvoiceRecord, PathBuf) {
    match o {
        GenerateOutcome::Created { record, exported_to } => (*record, exported_to),
        other => panic!("expected Created, got {other:?}"),
    }
}

fn has(e: &Env, d: &InvoiceDraft, kind: IssueKind) -> bool {
    e.service.validate(d).unwrap().issues.iter().any(|i| i.kind == kind && i.severity == Severity::NeedsConfirmation)
}

#[test]
fn a_second_invoice_for_a_month_needs_an_explicit_confirmation() {
    let e = env();
    created(e.service.generate(&draft(&e, p(2026, 12), "100"), &e.export, None).unwrap());

    let mut again = draft(&e, p(2026, 12), "100");
    assert!(has(&e, &again, IssueKind::AlreadyInvoiced));
    assert!(!e.service.validate(&again).unwrap().can_generate());
    assert!(matches!(e.service.generate(&again, &e.export, Some(ConflictResolution::SaveAsNewVersion)), Err(ServiceError::Validation(_))));
    assert_eq!(e.service.store.invoices().unwrap().len(), 1, "nothing created, no number taken");
    assert_eq!(e.service.suggested_number().unwrap(), 38);

    again.confirmed_duplicate_period = Some(p(2026, 12));
    assert!(e.service.validate(&again).unwrap().can_generate());

    // A confirmation is for one month only: moving away and back asks again.
    again.set_period(p(2026, 11), e.service.today());
    again.set_period(p(2026, 12), e.service.today());
    assert!(has(&e, &again, IssueKind::AlreadyInvoiced));
}

#[test]
fn a_revision_is_not_a_second_invoice_for_its_month() {
    let e = env();
    let (dec, _) = created(e.service.generate(&draft(&e, p(2026, 12), "100"), &e.export, None).unwrap());
    let mut rev = e.service.draft_from(&dec, true, None).unwrap();
    rev.set_amount_text("200");
    assert!(!has(&e, &rev, IssueKind::AlreadyInvoiced));
    assert!(e.service.validate(&rev).unwrap().can_generate());
}

#[test]
fn a_month_after_the_current_one_needs_an_explicit_confirmation() {
    let e = env();
    for (y, m) in [(2027, 1), (2027, 12)] {
        let mut d = draft(&e, p(y, m), "100");
        assert!(has(&e, &d, IssueKind::FuturePeriod), "{y}-{m}");
        assert!(matches!(e.service.generate(&d, &e.export, None), Err(ServiceError::Validation(_))));
        d.confirmed_future_period = Some(p(y, m));
        assert!(!has(&e, &d, IssueKind::FuturePeriod));
    }
    // The current month and past months are normal.
    for (y, m) in [(2026, 12), (2026, 11), (2025, 1)] {
        assert!(!has(&e, &draft(&e, p(y, m), "100"), IssueKind::FuturePeriod), "{y}-{m}");
    }
    assert!(e.service.store.invoices().unwrap().is_empty());
}

#[test]
fn replace_never_overwrites_the_pdf_of_another_invoice() {
    let e = env();
    let (dec, path) = created(e.service.generate(&draft(&e, p(2026, 12), "100"), &e.export, None).unwrap());
    let original = std::fs::read(&path).unwrap();

    let mut second = draft(&e, p(2026, 12), "250");
    second.confirmed_duplicate_period = Some(p(2026, 12));
    match e.service.generate(&second, &e.export, None).unwrap() {
        GenerateOutcome::NeedsConflictResolution { existing, owner, .. } => {
            assert_eq!(existing, path);
            assert_eq!(owner, Some(dec.number), "the dialog must say whose file it is");
        }
        other => panic!("expected a conflict, got {other:?}"),
    }
    assert!(e.service.generate(&second, &e.export, Some(ConflictResolution::ReplaceExisting)).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original, "invoice #37's file is untouched");
    assert_eq!(e.service.store.invoices().unwrap().len(), 1, "a refused replace creates nothing");

    let (_, v2) = created(e.service.generate(&second, &e.export, Some(ConflictResolution::SaveAsNewVersion)).unwrap());
    assert_eq!(v2.file_name().unwrap(), "Sample Invoice December 2026 v2.pdf");
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
fn a_revision_and_a_reexport_may_replace_their_own_file() {
    let e = env();
    let (dec, path) = created(e.service.generate(&draft(&e, p(2026, 12), "100"), &e.export, None).unwrap());
    let mut rev = e.service.draft_from(&dec, true, None).unwrap();
    rev.set_amount_text("200");
    match e.service.generate(&rev, &e.export, None).unwrap() {
        GenerateOutcome::NeedsConflictResolution { owner, .. } => assert_eq!(owner, None),
        other => panic!("expected a conflict, got {other:?}"),
    }
    let (_, replaced) = created(e.service.generate(&rev, &e.export, Some(ConflictResolution::ReplaceExisting)).unwrap());
    assert_eq!(replaced, path);

    match e.service.reexport(dec.id, &e.export, None).unwrap() {
        GenerateOutcome::NeedsConflictResolution { owner, .. } => assert_eq!(owner, None),
        other => panic!("expected a conflict, got {other:?}"),
    }
    created(e.service.reexport(dec.id, &e.export, Some(ConflictResolution::ReplaceExisting)).unwrap());
}

#[test]
fn a_file_of_a_deleted_invoice_or_the_user_can_still_be_replaced() {
    let e = env();
    let (dec, path) = created(e.service.generate(&draft(&e, p(2026, 12), "100"), &e.export, None).unwrap());
    e.service.delete(dec.id).unwrap();
    let d = draft(&e, p(2026, 12), "100");
    match e.service.generate(&d, &e.export, None).unwrap() {
        GenerateOutcome::NeedsConflictResolution { owner, .. } => assert_eq!(owner, None),
        other => panic!("expected a conflict, got {other:?}"),
    }
    let (_, replaced) = created(e.service.generate(&d, &e.export, Some(ConflictResolution::ReplaceExisting)).unwrap());
    assert_eq!(replaced, path);
}
