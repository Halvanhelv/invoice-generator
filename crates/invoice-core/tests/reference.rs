//! Tests against the real reference invoices. They run only where the git-ignored
//! `LocalReference/` folder exists, and never print bank details in assertion messages.
mod common;
use invoice_core::pdf::fonts::FontSet;
use invoice_core::pdf::{InvoicePdfGenerator, PdfGenerator, verify};

#[test]
fn references_import_completely_and_agree_on_payment_details() {
    let Some(refs) = common::references() else { return };
    assert!(refs.len() >= 2);
    for r in &refs {
        assert!(r.missing_fields().is_empty(), "{}: {:?}", r.source_filename, r.missing_fields());
        assert!(r.amounts_consistent());
        assert_eq!(r.page_count, 1);
        assert!(invoice_core::model::validate_payment(&r.payment).is_empty(), "imported payment details have issues");
    }
    let first = &refs[0].payment;
    assert!(refs.iter().all(|r| &r.payment == first), "reference documents disagree on payment details");
    let nov = &refs[1];
    assert_eq!(nov.number, Some(38));
    assert_eq!(nov.issue_date.map(|d| d.iso()).as_deref(), Some("2026-11-26"));
    assert_eq!(nov.due_date.map(|d| d.iso()).as_deref(), Some("2026-12-01"));
    // The amount itself is private: only check that it was read and is positive.
    assert!(nov.total.is_some_and(|m| m.is_positive()));
    assert_eq!(refs[0].number, Some(37));
}

#[test]
fn regenerated_references_verify_and_reimport() {
    let Some(refs) = common::references() else { return };
    let generator = PdfGenerator::new(FontSet::standard());
    for r in &refs {
        let snap = common::snapshot_from(r);
        let out = generator.generate(&snap).unwrap();
        let report = verify::verify(&out.data, &snap, &generator.fonts);
        assert!(report.passed(), "{}", report.summary());
        let again = invoice_core::import::import_pdf(out.data.clone(), &snap.filename).unwrap();
        assert!(again.payment == snap.payment, "payment details changed in round trip");
        assert_eq!(again.number, Some(snap.number));
        assert_eq!(again.total, Some(snap.totals().unwrap().total));
        assert_eq!(snap.filename, r.source_filename.replace("(1)", ""));
    }
}
