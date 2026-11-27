mod common;
use common::*;
use invoice_core::model::*;
use invoice_core::money::{Currency, Money};
use invoice_core::pdf::fonts::FontSet;
use invoice_core::pdf::layout::{FieldKey, Layout, TextElement, WHITE};
use invoice_core::pdf::reader::{extract_text, rasterize};
use invoice_core::pdf::{GenerateError, GeneratedPdf, InvoicePdfGenerator, PdfGenerator, render, verify};
use rust_decimal::Decimal;

fn generator() -> PdfGenerator {
    PdfGenerator::new(FontSet::standard())
}

/// Test-only generator that draws a different value for one field (Scenario G).
struct Tampering<F: Fn(&mut InvoiceSnapshot) + Send + Sync> {
    inner: PdfGenerator,
    tamper: F,
}

impl<F: Fn(&mut InvoiceSnapshot) + Send + Sync> InvoicePdfGenerator for Tampering<F> {
    fn generate(&self, s: &InvoiceSnapshot) -> Result<GeneratedPdf, GenerateError> {
        let mut altered = s.clone();
        (self.tamper)(&mut altered);
        self.inner.generate(&altered)
    }
    fn fonts(&self) -> &FontSet {
        &self.inner.fonts
    }
}

fn tampered(f: impl Fn(&mut InvoiceSnapshot) + Send + Sync) -> Vec<u8> {
    Tampering { inner: generator(), tamper: f }.generate(&november()).unwrap().data
}

#[test]
fn generated_pdf_passes_verification() {
    let g = generator();
    let s = november();
    let pdf = g.generate(&s).unwrap();
    let r = verify::verify(&pdf.data, &s, &g.fonts);
    assert!(r.passed(), "{}", r.summary());
    assert!(r.checks > 100, "{}", r.checks);
}

#[test]
fn text_layer_contains_expected_values() {
    let g = generator();
    let data = g.generate(&november()).unwrap().data;
    let doc = extract_text(&data).unwrap();
    assert_eq!(doc.page_count, 1);
    let text = doc.pages[0].full_text();
    for want in [
        "Invoice: 38",
        "Issued on: 2026-11-26",
        "Due by: 2026-12-01",
        "11/1/2026-11/30/2026",
        "Beneficiary’s IBAN GB82WEST12345698765432",
        "Swift: EXAMGB22",
        "Georgian TIN: 000000000",
        "Name of Beneficiary P/E Alex Sample",
        "Beneficiary’s Bank: JSC Example Bank",
        "1 / 1",
        "Invoice Summary",
        "Software development, consulting",
        "#1A  Springfield",
    ] {
        assert!(text.contains(want), "missing {want:?} in\n{text}");
    }
    assert_eq!(text.matches("$ 3,456.60").count(), 4);
    assert_eq!(text.matches("$ 0.00").count(), 1);
}

#[test]
fn fonts_are_embedded_and_output_is_deterministic() {
    let g = generator();
    let s = november();
    let a = g.generate(&s).unwrap().data;
    let b = g.generate(&s).unwrap().data;
    assert_eq!(a, b, "identical input must give identical bytes");
    let raw = String::from_utf8_lossy(&a);
    assert!(raw.contains("/FontFile2") || raw.contains("/FontFile3"), "fonts must be embedded");
    assert!(raw.contains("/ToUnicode"));
    assert!(!raw.contains("/URI"), "no external references");
}

#[test]
fn different_month_has_no_stale_values() {
    let g = generator();
    let nov = snapshot(38, p(2026, 11), "2456.60", d(2026, 11, 26));
    let dec = snapshot(39, p(2026, 12), "3456.60", d(2026, 12, 28));
    let data = g.generate(&dec).unwrap().data;
    let text = extract_text(&data).unwrap().pages[0].full_text();
    assert!(!text.contains("2,456.60") && !text.contains("Invoice: 38") && !text.contains("11/1/2026"));
    assert!(text.contains("12/1/2026-12/31/2026") && text.contains("Due by: 2027-01-01"));
    assert!(verify::verify(&data, &dec, &g.fonts).passed());
    assert!(!verify::verify(&data, &nov, &g.fonts).passed());
}

#[test]
fn special_characters_round_trip() {
    let g = generator();
    let mut s = november();
    s.sender.full_name = "Zoë O’Brien-Łukasz".into();
    s.recipient.company_name = "Ünïcode & Söns, LLC".into();
    s.line_item.description = "Développement — “web” & <API> 100% $ test".into();
    let r = verify::verify(&g.generate(&s).unwrap().data, &s, &g.fonts);
    assert!(r.passed(), "{}", r.summary());
}

#[test]
fn long_address_wraps_and_pushes_content_down() {
    let g = generator();
    let mut s = november();
    s.sender.address = format!("{}N1", "Very long street name ".repeat(6));
    let pdf = g.generate(&s).unwrap();
    let address_lines = pdf.layout.texts.iter().filter(|t| matches!(t.key, FieldKey::From("address", _))).count();
    assert!(address_lines > 2);
    assert!(pdf.layout.element(&FieldKey::PaymentHeader).unwrap().baseline > 271.0);
    assert!(verify::verify(&pdf.data, &s, &g.fonts).passed());
    let rects: Vec<_> = pdf.layout.texts.iter().map(|t| t.bounds()).collect();
    for i in 0..rects.len() {
        for j in i + 1..rects.len() {
            let (a, b) = (rects[i], rects[j]);
            let overlap = a.0 + 0.5 < b.2 - 0.5 && b.0 + 0.5 < a.2 - 0.5 && a.1 + 2.0 < b.3 - 2.0 && b.1 + 2.0 < a.3 - 2.0;
            assert!(!overlap, "{} overlaps {}", pdf.layout.texts[i].key, pdf.layout.texts[j].key);
        }
    }
}

#[test]
fn too_long_values_are_rejected_not_clipped() {
    let g = generator();
    let mut s = november();
    s.line_item.title = "Extremely long product title ".repeat(5);
    assert!(matches!(g.generate(&s), Err(GenerateError::Layout(_))));
    let mut tall = november();
    tall.sender.address = "Line of address text that wraps ".repeat(60);
    assert!(g.generate(&tall).is_err());
    let mut iban = november();
    iban.payment.iban = "GB82WEST12345698765432".repeat(5);
    assert!(g.generate(&iban).is_err());
}

#[test]
fn large_amounts_and_tax_fit() {
    let g = generator();
    let s = snapshot(38, p(2026, 11), "9999999.99", d(2026, 11, 26));
    assert!(verify::verify(&g.generate(&s).unwrap().data, &s, &g.fonts).passed());
    let mut t = snapshot(38, p(2026, 11), "1000", d(2026, 11, 26));
    t.tax_rate_percent = Decimal::from(18);
    let pdf = g.generate(&t).unwrap();
    assert_eq!(pdf.layout.element(&FieldKey::LineTax).unwrap().text, "18%");
    assert_eq!(pdf.layout.element(&FieldKey::SummaryTax).unwrap().text, "$ 180.00");
    assert_eq!(pdf.layout.element(&FieldKey::SummaryTotal).unwrap().text, "$ 1,180.00");
    assert_eq!(pdf.layout.element(&FieldKey::UnitPrice).unwrap().text, "$ 1,000.00");
    assert!(verify::verify(&pdf.data, &t, &g.fonts).passed());
}

#[test]
fn verifier_detects_tampered_iban() {
    let g = generator();
    let data = tampered(|s| s.payment.iban = "GB82WEST12345698765433".into());
    let r = verify::verify(&data, &november(), &g.fonts);
    assert!(!r.passed());
    assert!(r.failures.iter().any(|f| f.check == "Payment details" && f.detail.contains("payment.iban")), "{}", r.summary());
    assert!(r.failures.iter().any(|f| f.check == "IBAN"));
}

#[test]
fn verifier_detects_every_payment_field_change() {
    let g = generator();
    for f in PaymentField::ALL {
        let data = tampered(move |s| s.payment.get_mut(f).push('X'));
        assert!(!verify::verify(&data, &november(), &g.fonts).passed(), "change in {f:?} not detected");
    }
}

#[test]
fn verifier_detects_lookalike_characters_and_inserted_spaces() {
    let g = generator();
    let s = november();
    for data in [
        tampered(|s| s.payment.georgian_tin = "O00000000".into()),
        tampered(|s| s.payment.beneficiary_name = "P/E Аlex Sample".into()),
        tampered(|s| s.payment.iban = "GB82 WEST12345698765432".into()),
        tampered(|s| s.payment.swift = "EXAMGB22 ".into()),
    ] {
        assert!(!verify::verify(&data, &s, &g.fonts).passed());
    }
}

#[test]
fn verifier_detects_wrong_amounts_numbers_dates_and_parties() {
    let g = generator();
    let s = november();
    let cases: Vec<Box<dyn Fn(&mut InvoiceSnapshot) + Send + Sync>> = vec![
        Box::new(|s| s.line_item.unit_price = Money::new(577_461, Currency::Usd).unwrap()),
        Box::new(|s| s.number = 39),
        Box::new(|s| s.dates.issue_date = d(2026, 11, 25)),
        Box::new(|s| s.dates.due_date = d(2026, 12, 2)),
        Box::new(|s| s.dates.service_period_end = d(2026, 11, 29)),
        Box::new(|s| s.sender.email = "other@example.com".into()),
        Box::new(|s| s.recipient.company_name = "Other LLC".into()),
    ];
    for (i, change) in cases.into_iter().enumerate() {
        let data = Tampering { inner: generator(), tamper: change }.generate(&s).unwrap().data;
        assert!(!verify::verify(&data, &s, &g.fonts).passed(), "case {i} not detected");
    }
}

#[test]
fn verifier_detects_hidden_stale_text_extra_pages_and_corruption() {
    let g = generator();
    let s = november();
    let good = g.generate(&s).unwrap();
    let mut texts = good.layout.texts.clone();
    texts.push(TextElement {
        key: FieldKey::Extra,
        text: "$ 2,456.60".into(),
        weight: invoice_core::pdf::fonts::Weight::Regular,
        size: 10.5,
        color: WHITE,
        x: 100.0,
        baseline: 700.0,
        width: 50.0,
        ascent: 10.0,
        descent: 4.0,
    });
    let stale = render::render(&Layout { shapes: good.layout.shapes.clone(), texts }, &g.fonts, &render::PdfInfo { title: String::new(), author: String::new() }).unwrap();
    let r = verify::verify(&stale, &s, &g.fonts);
    assert!(r.failures.iter().any(|f| f.check == "No unexpected text"), "{}", r.summary());

    assert!(!verify::verify(&[], &s, &g.fonts).passed());
    assert!(!verify::verify(b"%PDF-1.4 garbage", &s, &g.fonts).passed());
    assert!(!verify::verify(&good.data[..good.data.len() / 2], &s, &g.fonts).passed());
}

#[test]
fn preview_raster_renders() {
    let g = generator();
    let data = g.generate(&november()).unwrap().data;
    let r = rasterize(&data, 0, 72.0).unwrap();
    assert!((594..=595).contains(&r.width) && (841..=842).contains(&r.height));
    assert!(r.rgba.chunks(4).any(|p| p[0] < 50), "text is drawn");
}

#[test]
fn generation_and_verification_are_fast() {
    let g = generator();
    let s = november();
    let t = std::time::Instant::now();
    for _ in 0..10 {
        g.generate(&s).unwrap();
    }
    let gen_ms = t.elapsed().as_secs_f64() * 100.0;
    let data = g.generate(&s).unwrap().data;
    let t = std::time::Instant::now();
    verify::verify(&data, &s, &g.fonts);
    let ver_ms = t.elapsed().as_secs_f64() * 1000.0;
    println!("PERF generate {gen_ms:.1} ms, verify {ver_ms:.1} ms (debug build: {})", cfg!(debug_assertions));
    assert!(gen_ms < 1000.0 && ver_ms < 5000.0);
}
