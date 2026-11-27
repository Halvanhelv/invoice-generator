//! Independently re-reads a generated PDF and proves it says exactly what the snapshot says.
//!
//! The expected content is recomputed from the snapshot (never taken from the generator) and
//! compared with what hayro reads from the bytes: per field at its position, glyph by glyph,
//! as a whole page (nothing extra or stale), semantically (one IBAN, one invoice number…), and
//! visually for the payment lines and amounts (rendered glyphs equal the expected glyphs).

use super::fonts::FontSet;
use super::layout::{self, FieldKey, Layout, PAGE_HEIGHT, PAGE_WIDTH};
use super::reader::{self, PageText, Raster};
use super::render;
use crate::import::all_captures;
use crate::model::{InvoiceSnapshot, PaymentField, validate_payment};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub check: String,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub failures: Vec<Failure>,
    pub checks: usize,
    pub sha256: String,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }

    pub fn summary(&self) -> String {
        if self.passed() {
            format!("All {} checks passed.", self.checks)
        } else {
            self.failures.iter().map(|f| format!("{}: {}", f.check, f.detail)).collect::<Vec<_>>().join("\n")
        }
    }
}

struct Checker {
    failures: Vec<Failure>,
    checks: usize,
}

impl Checker {
    fn check(&mut self, name: &str, ok: bool, detail: impl FnOnce() -> String) {
        self.checks += 1;
        if !ok {
            self.failures.push(Failure { check: name.into(), detail: detail() });
        }
    }
}

fn words(s: &str) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for w in s.split_whitespace() {
        *m.entry(w.to_string()).or_insert(0) += 1;
    }
    m
}

/// Glyphs whose origin belongs to one laid-out line.
fn glyphs_of<'a>(page: &'a PageText, el: &layout::TextElement) -> Vec<&'a reader::TextGlyph> {
    let mut g: Vec<_> = page
        .glyphs
        .iter()
        // Up to 2pt past the line end, so an appended glyph (e.g. an extra space) is caught.
        .filter(|g| (g.baseline - el.baseline as f64).abs() < 0.4 && g.x >= el.x as f64 - 0.4 && g.x < (el.x + el.width) as f64 + 2.0)
        .collect();
    g.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
    g
}

pub fn verify(data: &[u8], snapshot: &InvoiceSnapshot, fonts: &FontSet) -> Report {
    let sha256 = crate::sha256_hex(data);
    let mut c = Checker { failures: Vec::new(), checks: 0 };
    c.check("File not empty", !data.is_empty(), || "the PDF has 0 bytes".into());
    c.check("PDF header", data.starts_with(b"%PDF-"), || "missing %PDF- header".into());
    let doc = match reader::extract_text(data) {
        Ok(d) => d,
        Err(e) => {
            c.check("PDF opens", false, || e.to_string());
            return Report { failures: c.failures, checks: c.checks, sha256 };
        }
    };
    c.check("Page count", doc.page_count == 1, || format!("expected 1 page, found {}", doc.page_count));
    let page = &doc.pages[0];
    c.check("Page size", (page.width - PAGE_WIDTH as f64).abs() < 0.01 && (page.height - PAGE_HEIGHT as f64).abs() < 0.01, || {
        format!("expected {PAGE_WIDTH}×{PAGE_HEIGHT}, found {}×{}", page.width, page.height)
    });
    c.check("Crop box", page.crop_equals_media, || "crop box differs from media box".into());
    c.check("No invisible text", page.glyphs.iter().all(|g| !g.invisible), || "the page contains invisible text".into());
    c.check("Text is mapped", page.glyphs.iter().all(|g| g.text != "\u{FFFD}" && g.text != "\0"), || "some glyphs have no Unicode mapping".into());

    let (totals, expected) = match snapshot.totals().map_err(|e| e.to_string()).and_then(|t| layout::layout(snapshot, &t, fonts).map(|l| (t, l)).map_err(|e| e.to_string())) {
        Ok(v) => v,
        Err(e) => {
            c.check("Expected layout", false, || e);
            return Report { failures: c.failures, checks: c.checks, sha256 };
        }
    };

    // 1. Every expected line, at its position, with every glyph where it must be.
    for el in &expected.texts {
        let want = el.text.as_str();
        if want.trim().is_empty() {
            continue;
        }
        let found = glyphs_of(page, el);
        let got: String = found.iter().map(|g| g.text.as_str()).collect::<String>();
        let name = if el.key.is_payment() { "Payment details" } else { "Field" };
        c.check(name, got == want, || format!("{}: expected “{want}”, found “{got}”", el.key));
        // Glyph origins: shaping the expected text gives the exact x of every glyph.
        let shaped = fonts.shape(&el.text, el.weight);
        let mut x = el.x as f64;
        let mut positions_ok = shaped.len() == found.len();
        for (s, g) in shaped.iter().zip(found.iter()) {
            if (g.x - (x + s.x_offset as f64 * el.size as f64)).abs() > 0.05 {
                positions_ok = false;
            }
            x += s.x_advance as f64 * el.size as f64;
        }
        c.check("Glyph positions", positions_ok, || format!("{}: glyphs are not where the text says they are", el.key));
    }

    // 2. Whole page: nothing extra, nothing missing (catches stale, hidden or duplicated values).
    let page_text: String = page.full_text();
    let want_words = words(&expected.texts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" "));
    let got_words = words(&page_text);
    let extra: Vec<String> = got_words.iter().filter(|(w, n)| want_words.get(*w).copied().unwrap_or(0) < **n).map(|(w, _)| w.clone()).collect();
    let missing: Vec<String> = want_words.iter().filter(|(w, n)| got_words.get(*w).copied().unwrap_or(0) < **n).map(|(w, _)| w.clone()).collect();
    c.check("No unexpected text", extra.is_empty(), || format!("unexpected text in document: {}", extra.join(" ")));
    c.check("No missing text", missing.is_empty(), || format!("text missing from document: {}", missing.join(" ")));

    // 3. Semantics of the text layer.
    let caps = |p: &str| -> Vec<String> { all_captures(p, &page_text).into_iter().filter_map(|v| v.into_iter().next()).collect() };
    let number = caps(r"Invoice:\s*(\d+)");
    c.check("Invoice number", number == vec![snapshot.number.to_string()], || format!("expected [{}], found {number:?}", snapshot.number));
    let issued = caps(r"Issued on:\s*(\d{4}-\d{2}-\d{2})");
    c.check("Issue date", issued == vec![snapshot.dates.issue_date.iso()], || format!("expected {}, found {issued:?}", snapshot.dates.issue_date));
    let due = caps(r"Due by:\s*(\d{4}-\d{2}-\d{2})");
    c.check("Due date", due == vec![snapshot.dates.due_date.iso()], || format!("expected {}, found {due:?}", snapshot.dates.due_date));
    let all_dates = caps(r"(\d{4}-\d{2}-\d{2})");
    c.check(
        "No other dates",
        all_dates.iter().all(|d| *d == snapshot.dates.issue_date.iso() || *d == snapshot.dates.due_date.iso()),
        || format!("unexpected dates {all_dates:?}"),
    );
    let period = caps(r"(\d{1,2}/\d{1,2}/\d{4}-\d{1,2}/\d{1,2}/\d{4})");
    c.check("Service period", period == vec![snapshot.dates.service_period_string()], || {
        format!("expected {}, found {period:?}", snapshot.dates.service_period_string())
    });
    let mut money = caps(r"([$€£] [\d,]+\.\d{2})");
    money.sort();
    let mut want_money: Vec<String> = [totals.unit_price, totals.total, totals.subtotal, totals.tax_amount, totals.total].iter().map(|m| m.invoice()).collect();
    want_money.sort();
    c.check("Amounts", money == want_money, || format!("expected {want_money:?}, found {money:?}"));
    for (key, value, name) in [
        (FieldKey::UnitPrice, totals.unit_price, "Unit price"),
        (FieldKey::LineTotal, totals.total, "Line total"),
        (FieldKey::Subtotal, totals.subtotal, "Subtotal"),
        (FieldKey::SummaryTax, totals.tax_amount, "Tax"),
        (FieldKey::SummaryTotal, totals.total, "Total"),
    ] {
        let read = expected.element(&key).map(|el| glyphs_of(page, el).iter().map(|g| g.text.as_str()).collect::<String>());
        c.check(name, read.as_deref() == Some(value.invoice().as_str()), || format!("expected {}, found {read:?}", value.invoice()));
    }

    // 4. Payment details: completeness, exact values, no alternative account numbers.
    let p = &snapshot.payment;
    let blocking: Vec<String> = validate_payment(p).into_iter().filter(|i| i.is_blocking()).map(|i| i.message()).collect();
    c.check("Payment details complete", blocking.is_empty(), || blocking.join("; "));
    let ibans = caps(r"(?m)Beneficiary[’']s IBAN:?[ \t]*([A-Z0-9]+)[ \t]*$");
    c.check("IBAN", ibans == vec![p.iban.clone()], || format!("expected exactly one IBAN {}, found {ibans:?}", p.iban));
    let mut iban_like = caps(r"\b([A-Z]{2}\d{2}[A-Z0-9]{11,30})\b");
    iban_like.dedup();
    c.check("No alternative IBAN", iban_like == vec![p.iban.clone()], || format!("IBAN-like values found: {iban_like:?}"));
    for f in PaymentField::ALL {
        let line = p.pdf_line(f);
        let count = page.lines().iter().filter(|l| l.text == line).count();
        c.check("Payment line", count == 1, || format!("“{}” must appear exactly once, found {count}", f.title()));
    }

    // 5. Rendered glyphs of critical lines equal the glyphs of the expected text.
    let keys: Vec<FieldKey> = PaymentField::ALL
        .into_iter()
        .map(FieldKey::Payment)
        .chain([FieldKey::InvoiceTitle, FieldKey::LineTotal, FieldKey::SummaryTotal, FieldKey::UnitPrice])
        .collect();
    match visual_mismatches(data, &expected, &keys, fonts) {
        Some(bad) => {
            for k in &keys {
                c.check("Rendered text", !bad.contains(k), || format!("{k} does not render as expected"));
            }
        }
        None => c.check("Rendered text", false, || "the page could not be rendered for visual verification".into()),
    }

    Report { failures: c.failures, checks: c.checks, sha256 }
}

fn visual_mismatches(data: &[u8], expected: &Layout, keys: &[FieldKey], fonts: &FontSet) -> Option<Vec<FieldKey>> {
    let dpi = 216.0;
    let actual = reader::rasterize(data, 0, dpi).ok()?;
    let only = Layout { shapes: Vec::new(), texts: expected.texts.iter().filter(|t| keys.contains(&t.key)).cloned().collect() };
    let reference_pdf = render::render(&only, fonts, &render::PdfInfo { title: String::new(), author: String::new() }).ok()?;
    let reference: Raster = reader::rasterize(&reference_pdf, 0, dpi).ok()?;
    if actual.width != reference.width || actual.height != reference.height {
        return None;
    }
    let mut bad = Vec::new();
    for key in keys {
        let Some(el) = expected.element(key) else {
            bad.push(key.clone());
            continue;
        };
        let (x0, y0, x1, y1) = el.bounds();
        let s = actual.scale;
        let (px0, py0) = (((x0 - 2.0) as f64 * s).max(0.0) as usize, ((y0 - 1.0) as f64 * s).max(0.0) as usize);
        let (px1, py1) = ((((x1 + 2.0) as f64) * s) as usize, (((y1 + 1.0) as f64) * s) as usize);
        let (mut differing, mut inked) = (0usize, 0usize);
        for y in py0..py1.min(actual.height) {
            for x in px0..px1.min(actual.width) {
                let (a, e) = (actual.gray(x, y) as i32, reference.gray(x, y) as i32);
                if e < 200 {
                    inked += 1;
                }
                if (a - e).abs() > 96 {
                    differing += 1;
                }
            }
        }
        if inked == 0 || differing as f64 > inked as f64 * 0.02 {
            bad.push(key.clone());
        }
    }
    Some(bad)
}
