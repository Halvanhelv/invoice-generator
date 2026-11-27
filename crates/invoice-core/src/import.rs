//! Deterministic, rule-based extraction from existing invoice PDFs (text layer + positions).
//! No AI, no network. A value that cannot be extracted stays `None` — nothing is guessed.

use crate::dates::{BillingPeriod, CalendarDate};
use crate::model::*;
use crate::money::{Currency, Money, parse_amount, parse_plain_decimal};
use crate::pdf::reader::{self, PageText, ReadError};
use regex::Regex;
use rust_decimal::Decimal;

#[derive(Clone, Debug)]
pub struct ImportedInvoice {
    pub source_filename: String,
    pub pdf_data: Vec<u8>,
    pub sha256: String,
    pub page_count: usize,
    pub number: Option<i64>,
    pub issue_date: Option<CalendarDate>,
    pub due_date: Option<CalendarDate>,
    pub service_period_start: Option<CalendarDate>,
    pub service_period_end: Option<CalendarDate>,
    pub currency: Option<Currency>,
    pub quantity: Option<Decimal>,
    pub unit_price: Option<Money>,
    pub subtotal: Option<Money>,
    pub tax_amount: Option<Money>,
    pub total: Option<Money>,
    pub product_title: Option<String>,
    pub product_description: Option<String>,
    pub sender: Option<SenderProfile>,
    pub recipient: Option<RecipientProfile>,
    pub payment: PaymentDetails,
    pub missing_payment_fields: Vec<PaymentField>,
}

impl ImportedInvoice {
    pub fn period(&self) -> Option<BillingPeriod> {
        self.service_period_start.map(BillingPeriod::containing)
    }

    pub fn missing_fields(&self) -> Vec<String> {
        let mut m = Vec::new();
        let checks: [(&str, bool); 10] = [
            ("Invoice Number", self.number.is_none()),
            ("Issue Date", self.issue_date.is_none()),
            ("Due Date", self.due_date.is_none()),
            ("Service Period", self.service_period_start.is_none() || self.service_period_end.is_none()),
            ("Total", self.total.is_none()),
            ("Unit Price", self.unit_price.is_none()),
            ("Quantity", self.quantity.is_none()),
            ("Tax", self.tax_amount.is_none()),
            ("Sender", self.sender.is_none()),
            ("Recipient", self.recipient.is_none()),
        ];
        for (name, missing) in checks {
            if missing {
                m.push(name.to_string());
            }
        }
        m.extend(self.missing_payment_fields.iter().map(|f| f.title().to_string()));
        m
    }

    /// quantity × unit price = subtotal and subtotal + tax = total.
    pub fn amounts_consistent(&self) -> bool {
        let (Some(q), Some(u), Some(s), Some(t), Some(total)) = (self.quantity, self.unit_price, self.subtotal, self.tax_amount, self.total) else {
            return false;
        };
        let Ok(computed) = Money::rounding(u.decimal() * q, u.currency) else { return false };
        computed == s && s.checked_add(t).ok() == Some(total)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error("“{0}”: {1}")]
    Read(String, ReadError),
    #[error("“{0}” contains no extractable text (scanned image?).")]
    NoText(String),
}

/// Repairs extraction artifacts of the reference generator without touching values: a ligature
/// glyph with no Unicode mapping inside "Beneficiary", and no-break spaces in labels.
pub fn normalize_artifacts(s: &str) -> String {
    s.replace("Bene\u{0}ciary", "Beneficiary").replace('\u{a0}', " ")
}

fn re(p: &str) -> Regex {
    Regex::new(p).expect("valid regex")
}

fn first(p: &str, t: &str) -> Option<Vec<String>> {
    re(p).captures(t).map(|c| (1..c.len()).map(|i| c.get(i).map(|m| m.as_str().to_string()).unwrap_or_default()).collect())
}

pub fn all_captures(p: &str, t: &str) -> Vec<Vec<String>> {
    re(p).captures_iter(t)
        .map(|c| (1..c.len()).map(|i| c.get(i).map(|m| m.as_str().to_string()).unwrap_or_default()).collect())
        .collect()
}

pub fn import_pdf(data: Vec<u8>, filename: &str) -> Result<ImportedInvoice, ImportError> {
    let doc = reader::extract_text(&data).map_err(|e| ImportError::Read(filename.into(), e))?;
    let page = &doc.pages[0];
    if page.glyphs.iter().all(|g| g.text.trim().is_empty()) {
        return Err(ImportError::NoText(filename.into()));
    }
    let text = normalize_artifacts(&page.full_text());
    let mut r = ImportedInvoice {
        source_filename: filename.into(),
        sha256: crate::sha256_hex(&data),
        pdf_data: data,
        page_count: doc.page_count,
        number: None,
        issue_date: None,
        due_date: None,
        service_period_start: None,
        service_period_end: None,
        currency: None,
        quantity: None,
        unit_price: None,
        subtotal: None,
        tax_amount: None,
        total: None,
        product_title: None,
        product_description: None,
        sender: None,
        recipient: None,
        payment: PaymentDetails::default(),
        missing_payment_fields: Vec::new(),
    };
    r.number = first(r"Invoice:\s*(\d{1,6})\b", &text).and_then(|m| m[0].parse().ok());
    r.issue_date = first(r"Issued on:\s*(\d{4}-\d{2}-\d{2})", &text).and_then(|m| CalendarDate::parse_iso(&m[0]));
    r.due_date = first(r"Due by:\s*(\d{4}-\d{2}-\d{2})", &text).and_then(|m| CalendarDate::parse_iso(&m[0]));
    if let Some(m) = first(r"(\d{1,2}/\d{1,2}/\d{4})\s*-\s*(\d{1,2}/\d{1,2}/\d{4})", &text) {
        r.service_period_start = CalendarDate::parse_us_short(&m[0]);
        r.service_period_end = CalendarDate::parse_us_short(&m[1]);
    }
    let money_re = r"([$€£])\s?(\d{1,3}(?:,\d{3})*\.\d{2})";
    let money = |m: &[String]| -> Option<Money> {
        let c = Currency::from_symbol(&m[0])?;
        parse_amount(&m[1], c).ok().map(|p| p.money)
    };
    r.subtotal = first(&format!(r"Subtotal\s+{money_re}"), &text).and_then(|m| money(&m));
    r.tax_amount = first(&format!(r"(?m)^Tax\s+{money_re}"), &text).and_then(|m| money(&m));
    r.total = first(&format!(r"(?m)^Total\s+{money_re}"), &text).and_then(|m| money(&m));
    if let Some(m) = first(&format!(r"(?m)(?:^|\s)(\d+(?:\.\d+)?)\s+{money_re}"), &text) {
        r.quantity = parse_plain_decimal(&m[0]);
        r.unit_price = money(&m[1..]);
    }
    r.currency = r.total.or(r.unit_price).map(|m| m.currency);

    // Product: rows of the table body, left column only.
    let lines = page.lines();
    if let Some(header) = lines.iter().position(|l| l.text.starts_with("Product") && l.text.contains("Total")) {
        let header_y = lines[header].baseline;
        let left_col = |y0: f64, y1: f64| normalize_artifacts(&page.text_in(0.0, y0, 287.0, y1));
        let body = left_col(header_y + 5.0, header_y + 120.0);
        let body_lines: Vec<&str> = body.lines().map(str::trim_end).collect();
        if let Some(title) = body_lines.first().filter(|t| !t.is_empty()) {
            r.product_title = Some(title.to_string());
            let desc: Vec<&str> = body_lines[1..].iter().take_while(|l| first(r"^\d{1,2}/\d{1,2}/\d{4}", l).is_none()).copied().collect();
            if !desc.is_empty() {
                r.product_description = Some(desc.join(" "));
            }
        }
    }

    // Parties: column regions between the "From"/"To" labels and "Payment details".
    let label_y = lines.iter().find(|l| l.text.starts_with("From")).map(|l| l.baseline);
    let payment_y = lines.iter().find(|l| l.text.starts_with("Payment details")).map(|l| l.baseline);
    if let (Some(ly), Some(py)) = (label_y, payment_y) {
        let to_x = page.glyphs.iter().find(|g| g.text == "T" && (g.baseline - ly).abs() < 0.5 && g.x > 150.0).map(|g| g.x);
        if let Some(to_x) = to_x {
            let from = normalize_artifacts(&page.text_in(0.0, ly + 2.0, to_x - 1.0, py - 2.0));
            let to = normalize_artifacts(&page.text_in(to_x - 0.5, ly + 2.0, page.width, py - 2.0));
            r.sender = parse_party(&from).map(|(name, address, country, email, phone)| SenderProfile {
                legal_name: name.clone(),
                full_name: name,
                address,
                country,
                email,
                phone,
                tax_id: String::new(),
            });
            r.recipient = parse_party(&to).map(|(name, address, country, email, _)| RecipientProfile {
                company_name: name,
                address,
                country,
                email,
                ..RecipientProfile::default()
            });
        }
    }
    parse_payment(page, &text, &mut r);
    Ok(r)
}

/// name, address, country, email, phone
fn parse_party(block: &str) -> Option<(String, String, String, String, String)> {
    let lines: Vec<String> = block.lines().map(|l| l.trim_end().to_string()).filter(|l| !l.is_empty()).collect();
    if lines.len() < 2 {
        return None;
    }
    let email_idx = lines.iter().position(|l| l.contains('@') && !l.contains(' '));
    let email = email_idx.map(|i| lines[i].clone()).unwrap_or_default();
    let phone = email_idx
        .and_then(|i| lines.get(i + 1))
        .filter(|l| first(r"^\+?[\d\s()\-]{6,}$", l).is_some())
        .cloned()
        .unwrap_or_default();
    let body = &lines[1..email_idx.unwrap_or(lines.len()).max(1)];
    let (address, country) = if body.len() >= 2 {
        (body[..body.len() - 1].join(" "), body[body.len() - 1].clone())
    } else {
        (body.join(" "), String::new())
    };
    Some((lines[0].clone(), address, country, email, phone))
}

fn parse_payment(_page: &PageText, text: &str, r: &mut ImportedInvoice) {
    let patterns = [
        (PaymentField::BankName, r"(?m)Beneficiary[’']s Bank:[ \t]*(.+?)[ \t]*$"),
        (PaymentField::Swift, r"(?m)Swift:[ \t]*(\S+)[ \t]*$"),
        (PaymentField::Iban, r"(?m)Beneficiary[’']s IBAN:?[ \t]*([A-Z0-9]+)[ \t]*$"),
        (PaymentField::BeneficiaryName, r"(?m)Name of Beneficiary:?[ \t]*(.+?)[ \t]*$"),
        (PaymentField::GeorgianTin, r"(?m)Georgian TIN:[ \t]*(.+?)[ \t]*$"),
    ];
    for (field, p) in patterns {
        let found: Vec<String> = all_captures(p, text).into_iter().filter_map(|c| c.into_iter().next()).collect();
        let mut distinct = found.clone();
        distinct.sort();
        distinct.dedup();
        // Two different values for one field: ambiguous, choose neither.
        if distinct.len() == 1 {
            *r.payment.get_mut(field) = distinct[0].clone();
        } else {
            r.missing_payment_fields.push(field);
        }
    }
}
