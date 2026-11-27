//! `{{variable}}` substitution (no expressions, nothing executed) and safe filenames.

use crate::model::{InvoiceSnapshot, InvoiceTotals};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateError {
    #[error("Unknown template variable(s): {}", .0.iter().map(|v| format!("{{{{{v}}}}}")).collect::<Vec<_>>().join(", "))]
    UnknownVariables(Vec<String>),
    #[error("A placeholder is missing its closing }}.")]
    Unterminated,
}

pub const ALL_VARIABLES: [&str; 17] = [
    "breakdown",
    "recipient_first_name",
    "month",
    "year",
    "invoice_number",
    "amount",
    "currency",
    "sender_name",
    "sender_first_name",
    "sender_last_name",
    "recipient_name",
    "recipient_company",
    "filename",
    "issue_date",
    "due_date",
    "service_period_start",
    "service_period_end",
];

pub const FILENAME_VARIABLES: [&str; 10] = [
    "month",
    "year",
    "invoice_number",
    "sender_name",
    "sender_first_name",
    "sender_last_name",
    "recipient_name",
    "recipient_company",
    "amount",
    "currency",
];

pub fn placeholders(template: &str) -> Result<Vec<String>, TemplateError> {
    let mut names = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        let after = &rest[open + 2..];
        let close = after.find("}}").ok_or(TemplateError::Unterminated)?;
        names.push(after[..close].trim().to_string());
        rest = &after[close + 2..];
    }
    Ok(names)
}

pub fn validate(template: &str, allowed: &[&str]) -> Result<(), TemplateError> {
    let mut unknown: Vec<String> = placeholders(template)?.into_iter().filter(|n| !allowed.contains(&n.as_str())).collect();
    unknown.dedup();
    if unknown.is_empty() { Ok(()) } else { Err(TemplateError::UnknownVariables(unknown)) }
}

/// Values are inserted literally and never re-evaluated.
pub fn render(template: &str, values: &BTreeMap<&'static str, String>, allowed: &[&str]) -> Result<String, TemplateError> {
    validate(template, allowed)?;
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let close = after.find("}}").unwrap();
        let name = after[..close].trim();
        if let Some(v) = values.get(name) {
            out.push_str(v);
        }
        rest = &after[close + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

pub fn values(s: &InvoiceSnapshot, totals: Option<&InvoiceTotals>, filename: Option<&str>) -> BTreeMap<&'static str, String> {
    let mut v = BTreeMap::new();
    v.insert("month", s.period.month_name().to_string());
    v.insert("year", s.period.year.to_string());
    v.insert("invoice_number", s.number.to_string());
    v.insert("currency", s.currency.code().to_string());
    v.insert("sender_name", s.sender.full_name.clone());
    v.insert("sender_first_name", s.sender.first_name());
    v.insert("sender_last_name", s.sender.last_name());
    v.insert("recipient_name", s.recipient.contact_name.trim().to_string());
    v.insert("recipient_first_name", s.recipient.contact_name.split_whitespace().next().unwrap_or("").to_string());
    v.insert("recipient_company", s.recipient.company_name.clone());
    v.insert("issue_date", s.dates.issue_date.iso());
    v.insert("due_date", s.dates.due_date.iso());
    v.insert("service_period_start", s.dates.service_period_start.iso());
    v.insert("service_period_end", s.dates.service_period_end.iso());
    if let Some(t) = totals {
        v.insert("amount", t.total.plain());
    }
    if let Some(f) = filename {
        v.insert("filename", f.to_string());
    }
    v.insert("breakdown", breakdown(s));
    v
}

/// `- Name: $23.60` per line, a blank line, then `Total: $3,456.60`; empty when there are no lines.
pub fn breakdown(s: &InvoiceSnapshot) -> String {
    let Some(Ok(total)) = s.email_lines_total() else { return String::new() };
    let lines: Vec<String> = s.email_lines.iter().map(|l| format!("- {}: {}", l.label, l.amount.compact())).collect();
    format!("{}\n\nTotal: {}", lines.join("\n"), total.compact())
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FilenameError {
    #[error("Filename template: {0}")]
    Template(#[from] TemplateError),
    #[error("The filename template produces an empty name.")]
    Empty,
    #[error("The filename is too long.")]
    TooLong,
    #[error("The filename is not allowed.")]
    Reserved,
}

/// Replaces path separators and characters file systems reject, strips control characters and
/// leading dots: the result is always one path component that cannot escape a folder.
pub fn sanitize_filename(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.chars() {
        if c.is_control() {
            out.push(' ');
        } else if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            out.push('-');
        } else {
            out.push(c);
        }
    }
    while out.contains("  ") {
        out = out.replace("  ", " ");
    }
    let trimmed = out.trim().trim_start_matches('.').trim();
    trimmed.to_string()
}

pub fn filename(template: &str, values: &BTreeMap<&'static str, String>) -> Result<String, FilenameError> {
    let rendered = render(template, values, &FILENAME_VARIABLES)?;
    let mut base = sanitize_filename(&rendered);
    if base.to_lowercase().ends_with(".pdf") {
        base.truncate(base.len() - 4);
        base = base.trim().to_string();
    }
    if base.is_empty() {
        return Err(FilenameError::Empty);
    }
    if base == "." || base == ".." {
        return Err(FilenameError::Reserved);
    }
    let name = format!("{base}.pdf");
    if name.len() > 240 {
        return Err(FilenameError::TooLong);
    }
    Ok(name)
}

/// `Name.pdf` → `Name v2.pdf`
pub fn versioned(filename: &str, version: u32) -> String {
    let base = filename.strip_suffix(".pdf").unwrap_or(filename);
    format!("{base} v{version}.pdf")
}
