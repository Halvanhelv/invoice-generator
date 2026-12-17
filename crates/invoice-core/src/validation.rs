//! The editable draft and its validation into an immutable snapshot.

use crate::dates::{BillingPeriod, CalendarDate, DateField, InvoiceDates};
use crate::money::{Currency, Money, ParsedAmount, parse_amount, parse_plain_decimal};
use crate::model::*;
use crate::templates;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Raw form state. Nothing here is trusted until `validate` turns it into a snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvoiceDraft {
    pub amount_text: String,
    /// The user explicitly confirmed this interpretation of an ambiguous amount.
    pub confirmed_ambiguous_amount: Option<Money>,
    pub period: BillingPeriod,
    /// None = automatically suggested number.
    pub number_override: Option<i64>,
    pub dates: InvoiceDates,
    pub overridden_dates: BTreeSet<DateField>,
    pub product_title: String,
    pub product_description: String,
    pub quantity_text: String,
    pub tax_rate_text: String,
    pub currency: Currency,
    pub recipient_id: Option<Uuid>,
    /// When revising: the invoice that receives a new revision (keeps its number).
    pub revising_invoice_id: Option<Uuid>,
    pub revising_invoice_number: Option<i64>,
    /// Email-only breakdown rows as typed: (label, amount text).
    #[serde(default)]
    pub email_lines: Vec<(String, String)>,
    /// The user explicitly asked for another invoice for this month, which already has one.
    #[serde(default)]
    pub confirmed_duplicate_period: Option<BillingPeriod>,
    /// The user explicitly asked for an invoice for this month, which has not started yet.
    #[serde(default)]
    pub confirmed_future_period: Option<BillingPeriod>,
}

impl InvoiceDraft {
    pub fn new(period: BillingPeriod, today: CalendarDate, defaults: &InvoiceDefaults, recipient_id: Option<Uuid>) -> Self {
        InvoiceDraft {
            amount_text: String::new(),
            confirmed_ambiguous_amount: None,
            period,
            number_override: None,
            dates: InvoiceDates::defaults(period, today),
            overridden_dates: BTreeSet::new(),
            product_title: defaults.product_title.clone(),
            product_description: defaults.product_description.clone(),
            quantity_text: defaults.quantity.normalize().to_string(),
            tax_rate_text: "0".into(),
            currency: defaults.currency,
            recipient_id,
            revising_invoice_id: None,
            revising_invoice_number: None,
            email_lines: Vec::new(),
            confirmed_duplicate_period: None,
            confirmed_future_period: None,
        }
    }

    /// Changes the period; only dates the user has not overridden follow it. A confirmation given
    /// for the old month (second invoice, future month) is dropped.
    pub fn set_period(&mut self, period: BillingPeriod, today: CalendarDate) {
        if period != self.period {
            self.confirmed_duplicate_period = None;
            self.confirmed_future_period = None;
        }
        self.period = period;
        let d = InvoiceDates::defaults(period, today);
        for f in DateField::ALL {
            if !self.overridden_dates.contains(&f) {
                self.dates.set(f, d.get(f));
            }
        }
    }

    pub fn set_date(&mut self, f: DateField, v: CalendarDate, today: CalendarDate) {
        self.dates.set(f, v);
        if InvoiceDates::defaults(self.period, today).get(f) == v {
            self.overridden_dates.remove(&f);
        } else {
            self.overridden_dates.insert(f);
        }
    }

    /// Restores the automatically calculated value of one date.
    pub fn reset_date(&mut self, f: DateField, today: CalendarDate) {
        self.overridden_dates.remove(&f);
        self.dates.set(f, InvoiceDates::defaults(self.period, today).get(f));
    }

    pub fn set_amount_text(&mut self, text: &str) {
        if text != self.amount_text {
            self.confirmed_ambiguous_amount = None;
        }
        self.amount_text = text.to_string();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Warning,
    /// Blocks generation until the user explicitly confirms.
    NeedsConfirmation,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IssueField {
    Amount,
    InvoiceNumber,
    Dates,
    Product,
    Quantity,
    TaxRate,
    Sender,
    Recipient,
    Payment,
    Email,
    Filename,
}

/// Issues the form handles in its own way (instead of matching on the message).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IssueKind {
    General,
    /// The month already has an invoice.
    AlreadyInvoiced,
    /// The month is after the current one.
    FuturePeriod,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Issue {
    pub field: IssueField,
    pub severity: Severity,
    pub message: String,
    pub kind: IssueKind,
}

impl Issue {
    fn new(field: IssueField, severity: Severity, message: impl Into<String>) -> Issue {
        Issue { field, severity, message: message.into(), kind: IssueKind::General }
    }

    fn of(kind: IssueKind, field: IssueField, severity: Severity, message: impl Into<String>) -> Issue {
        Issue { kind, ..Issue::new(field, severity, message) }
    }
}

#[derive(Clone, Debug)]
pub struct Validation {
    pub snapshot: Option<InvoiceSnapshot>,
    pub totals: Option<InvoiceTotals>,
    pub parsed_amount: Option<ParsedAmount>,
    pub issues: Vec<Issue>,
}

impl Validation {
    pub fn has_errors(&self) -> bool {
        self.issues.iter().any(|i| i.severity == Severity::Error)
    }
    pub fn can_preview(&self) -> bool {
        self.snapshot.is_some() && !self.has_errors()
    }
    pub fn can_generate(&self) -> bool {
        self.can_preview() && !self.issues.iter().any(|i| i.severity == Severity::NeedsConfirmation)
    }
}

/// Data from storage the validator needs.
#[derive(Clone, Debug)]
pub struct ValidationContext {
    pub settings: AppSettings,
    pub payment: StoredPayment,
    pub suggested_number: i64,
    /// Every number ever used (deleted invoices included), except the one being revised.
    pub used_numbers: BTreeSet<i64>,
    /// Existing invoice numbers per period (except the one being revised).
    pub existing_periods: BTreeMap<BillingPeriod, Vec<i64>>,
    /// Today, from the service clock: a period after this month is a future month.
    pub today: CalendarDate,
}

pub const MAXIMUM_AMOUNT_MINOR: i64 = 10_000_000_00;

pub fn effective_number(draft: &InvoiceDraft, ctx: &ValidationContext) -> i64 {
    draft.revising_invoice_number.or(draft.number_override).unwrap_or(ctx.suggested_number)
}

pub fn validate(draft: &InvoiceDraft, ctx: &ValidationContext) -> Validation {
    use IssueField as F;
    use Severity as S;
    let mut issues = Vec::new();
    let settings = &ctx.settings;

    let parsed = match parse_amount(&draft.amount_text, draft.currency) {
        Ok(p) => {
            if !p.money.is_positive() {
                issues.push(Issue::new(F::Amount, S::Error, "The amount must be greater than zero."));
            } else if p.money.minor_units > MAXIMUM_AMOUNT_MINOR {
                issues.push(Issue::new(F::Amount, S::Error, "The amount exceeds the maximum of 10,000,000.00."));
            }
            if p.ambiguous && draft.confirmed_ambiguous_amount != Some(p.money) {
                issues.push(Issue::new(
                    F::Amount,
                    S::NeedsConfirmation,
                    format!("“{}” was read as {}. {}", draft.amount_text, p.money.invoice(), p.interpretation),
                ));
            }
            Some(p)
        }
        Err(e) => {
            issues.push(Issue::new(F::Amount, S::Error, e.to_string()));
            None
        }
    };

    let quantity = parse_plain_decimal(&draft.quantity_text).filter(|q| *q > Decimal::ZERO);
    if quantity.is_none() {
        issues.push(Issue::new(F::Quantity, S::Error, "Quantity must be a positive number (use a period as decimal separator)."));
    }
    let tax = parse_plain_decimal(&draft.tax_rate_text).filter(|t| *t >= Decimal::ZERO && *t <= Decimal::from(100));
    if tax.is_none() {
        issues.push(Issue::new(F::TaxRate, S::Error, "Tax rate must be a number between 0 and 100."));
    }

    let number = effective_number(draft, ctx);
    if !(1..=999_999).contains(&number) {
        issues.push(Issue::new(F::InvoiceNumber, S::Error, "Invoice number must be between 1 and 999999."));
    } else if draft.revising_invoice_number.is_none() && ctx.used_numbers.contains(&number) {
        issues.push(Issue::new(
            F::InvoiceNumber,
            S::Error,
            format!("Invoice number {number} has already been used. Numbers are never reused."),
        ));
    }
    // The picked month is the month invoiced: a second invoice for it, or one for a month that
    // has not started, is made only when the user says so for that month.
    if draft.revising_invoice_number.is_none() {
        if let Some(existing) = ctx.existing_periods.get(&draft.period).filter(|v| !v.is_empty()) {
            let list: Vec<String> = existing.iter().map(|n| format!("#{n}")).collect();
            let confirmed = draft.confirmed_duplicate_period == Some(draft.period);
            let (severity, tail) = if confirmed { (S::Warning, "This will be another invoice for it.") } else { (S::NeedsConfirmation, "Confirm to make another invoice for it.") };
            issues.push(Issue::of(IssueKind::AlreadyInvoiced, F::Dates, severity, format!("{} is already invoiced ({}). {tail}", draft.period, list.join(", "))));
        }
    }
    let current = BillingPeriod::containing(ctx.today);
    if draft.period > current && draft.confirmed_future_period != Some(draft.period) {
        issues.push(Issue::of(
            IssueKind::FuturePeriod,
            F::Dates,
            S::NeedsConfirmation,
            format!("{} has not started yet (this month is {current}). Confirm to invoice it in advance.", draft.period),
        ));
    }

    let d = &draft.dates;
    if d.service_period_end < d.service_period_start {
        issues.push(Issue::new(F::Dates, S::Error, "Service period ends before it starts."));
    }
    if d.due_date < d.issue_date {
        issues.push(Issue::new(F::Dates, S::Warning, "Due date is before the issue date (normal only for invoices issued late)."));
    }

    if draft.product_title.trim().is_empty() {
        issues.push(Issue::new(F::Product, S::Error, "Product title is empty."));
    }
    if draft.product_title.contains('\n') {
        issues.push(Issue::new(F::Product, S::Error, "Product title must be a single line."));
    }
    if settings.sender.full_name.trim().is_empty() {
        issues.push(Issue::new(F::Sender, S::Error, "Sender name is missing. Complete Settings › Sender."));
    }
    let Some(recipient) = settings.recipient(draft.recipient_id).cloned() else {
        issues.push(Issue::new(F::Recipient, S::Error, "No recipient configured. Add one in Settings › Recipients."));
        return Validation { snapshot: None, totals: None, parsed_amount: parsed, issues };
    };
    if recipient.company_name.trim().is_empty() {
        issues.push(Issue::new(F::Recipient, S::Error, "Recipient company name is missing."));
    }
    if !ctx.payment.is_confirmed() {
        issues.push(Issue::new(F::Payment, S::Error, "Payment details have not been confirmed. Review them in Settings › Payment Details."));
    }
    for i in validate_payment(&ctx.payment.details).into_iter().filter(PaymentIssue::is_blocking) {
        issues.push(Issue::new(F::Payment, S::Error, i.message()));
    }
    for (name, t) in [("Subject", &settings.email.subject_template), ("Body", &settings.email.body_template), ("Signature", &settings.email.signature)] {
        if let Err(e) = templates::validate(t, &templates::ALL_VARIABLES) {
            issues.push(Issue::new(F::Email, S::Error, format!("{name} template: {e}")));
        }
    }

    // Email breakdown: every row needs a label and an unambiguous amount.
    let mut email_lines = Vec::new();
    for (i, (label, amount)) in draft.email_lines.iter().enumerate() {
        let (label, amount) = (label.trim(), amount.trim());
        if label.is_empty() && amount.is_empty() {
            continue;
        }
        let row = i + 1;
        if label.is_empty() {
            issues.push(Issue::new(F::Email, S::Error, format!("Email breakdown, row {row}: enter a name.")));
            continue;
        }
        match parse_amount(amount, draft.currency) {
            Ok(p) if p.ambiguous => issues.push(Issue::new(
                F::Email,
                S::Error,
                format!("Email breakdown, “{label}”: “{amount}” is ambiguous — write it as {} or with cents.", p.money.plain().replace(',', "")),
            )),
            Ok(p) if !p.money.is_positive() => issues.push(Issue::new(F::Email, S::Error, format!("Email breakdown, “{label}”: the amount must be greater than zero."))),
            Ok(p) => email_lines.push(EmailLine { label: label.to_string(), amount: p.money }),
            Err(e) => issues.push(Issue::new(F::Email, S::Error, format!("Email breakdown, “{label}”: {e}"))),
        }
    }

    let (Some(p), Some(quantity), Some(tax)) = (parsed.as_ref(), quantity, tax) else {
        return Validation { snapshot: None, totals: None, parsed_amount: parsed, issues };
    };
    if !p.money.is_positive() {
        return Validation { snapshot: None, totals: None, parsed_amount: parsed, issues };
    }

    let mut snapshot = InvoiceSnapshot {
        number,
        period: draft.period,
        dates: draft.dates,
        currency: draft.currency,
        line_item: LineItem {
            title: draft.product_title.clone(),
            description: draft.product_description.clone(),
            quantity,
            unit_price: p.money,
        },
        tax_rate_percent: tax,
        sender: settings.sender.clone(),
        recipient,
        payment: ctx.payment.details.clone(),
        email: settings.email.clone(),
        filename: String::new(),
        email_lines,
    };
    let totals = match snapshot.totals() {
        Ok(t) => Some(t),
        Err(e) => {
            issues.push(Issue::new(F::Amount, S::Error, e.to_string()));
            None
        }
    };
    // The breakdown in the email must add up to exactly the invoice total in the PDF.
    let row_errors = issues.iter().any(|i| i.field == F::Email && i.message.starts_with("Email breakdown"));
    if let (Some(t), Some(sum), false) = (totals.as_ref(), snapshot.email_lines_total(), row_errors) {
        match sum {
            Ok(sum) if sum != t.total => issues.push(Issue::new(
                F::Email,
                S::Error,
                format!("The email breakdown adds up to {}, but the invoice total is {}. They must match.", sum.invoice(), t.total.invoice()),
            )),
            Ok(_) => {}
            Err(e) => issues.push(Issue::new(F::Email, S::Error, format!("Email breakdown: {e}"))),
        }
    }
    issues.extend(printable_text_issues(&snapshot));
    match templates::filename(&settings.invoice.filename_template, &templates::values(&snapshot, totals.as_ref(), None)) {
        Ok(name) => snapshot.filename = name,
        Err(e) => {
            issues.push(Issue::new(F::Filename, S::Error, e.to_string()));
            return Validation { snapshot: None, totals, parsed_amount: parsed, issues };
        }
    }
    Validation { snapshot: Some(snapshot), totals, parsed_amount: parsed, issues }
}

/// Free text printed on the PDF must pass the same checks as the final PDF verification, so the
/// form reports a problem before Generate instead of verification failing afterwards: no extra
/// dates, amounts or IBAN-like codes (they could be mistaken for the invoice's own), and only
/// characters the PDF font can draw.
pub fn printable_text_issues(s: &InvoiceSnapshot) -> Vec<Issue> {
    use std::sync::LazyLock;
    static DATE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\d{4}-\d{2}-\d{2}|\d{1,2}/\d{1,2}/\d{4}-\d{1,2}/\d{1,2}/\d{4}").unwrap());
    static MONEY: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"[$€£] [\d,]+\.\d{2}").unwrap());
    static IBAN: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\b[A-Z]{2}\d{2}[A-Z0-9]{11,30}\b").unwrap());
    let fields: [(IssueField, &str, &str); 11] = [
        (IssueField::Sender, "Your name", &s.sender.full_name),
        (IssueField::Sender, "Your address", &s.sender.address),
        (IssueField::Sender, "Your country", &s.sender.country),
        (IssueField::Sender, "Your email", &s.sender.email),
        (IssueField::Sender, "Your phone", &s.sender.phone),
        (IssueField::Recipient, "Client company", &s.recipient.company_name),
        (IssueField::Recipient, "Client address", &s.recipient.address),
        (IssueField::Recipient, "Client country", &s.recipient.country),
        (IssueField::Recipient, "Client email", &s.recipient.email),
        (IssueField::Product, "Product title", &s.line_item.title),
        (IssueField::Product, "Product description", &s.line_item.description),
    ];
    let mut out = Vec::new();
    for (field, name, text) in fields {
        let problem = if let Some(c) = crate::pdf::fonts::uncovered_char(text) {
            Some(if c.is_whitespace() || c.is_control() {
                format!("{name} contains a tab or another invisible character; use plain spaces.")
            } else {
                format!("{name} contains “{c}”, which the invoice font cannot print. Use Latin letters there.")
            })
        } else if let Some(m) = DATE.find(text) {
            Some(format!("{name} contains the date “{}”. The invoice may only show its own dates; write it out in words.", m.as_str()))
        } else if let Some(m) = MONEY.find(text) {
            Some(format!("{name} contains the amount “{}”. The invoice may only show its own amounts.", m.as_str()))
        } else {
            IBAN.find(text).map(|m| format!("{name} contains “{}”, which looks like a bank account number. Only the payment details may contain one.", m.as_str()))
        };
        if let Some(p) = problem {
            out.push(Issue::new(field, Severity::Error, p));
        }
    }
    out
}
