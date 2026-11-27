//! Exact money: integer minor units (cents), never floating point.

use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Supported invoice currency. Every supported currency uses 2 minor digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Currency {
    #[serde(rename = "USD")]
    Usd,
    #[serde(rename = "EUR")]
    Eur,
    #[serde(rename = "GBP")]
    Gbp,
}

impl Currency {
    pub const ALL: [Currency; 3] = [Currency::Usd, Currency::Eur, Currency::Gbp];

    pub fn code(self) -> &'static str {
        match self {
            Currency::Usd => "USD",
            Currency::Eur => "EUR",
            Currency::Gbp => "GBP",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Currency::Usd => "$",
            Currency::Eur => "€",
            Currency::Gbp => "£",
        }
    }

    pub fn from_symbol(s: &str) -> Option<Currency> {
        Currency::ALL.into_iter().find(|c| c.symbol() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MoneyError {
    #[error("The amount is too large.")]
    Overflow,
    #[error("The value {0} cannot be represented in cents.")]
    NotRepresentable(String),
    #[error("Cannot combine amounts in different currencies.")]
    CurrencyMismatch,
}

/// An exact amount in minor units (cents).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Money {
    pub minor_units: i64,
    pub currency: Currency,
}

impl Money {
    /// Largest supported absolute value: 999,999,999,999.99
    pub const MAX_MINOR_UNITS: i64 = 99_999_999_999_999;

    pub fn new(minor_units: i64, currency: Currency) -> Result<Money, MoneyError> {
        if minor_units.unsigned_abs() > Self::MAX_MINOR_UNITS as u64 {
            return Err(MoneyError::Overflow);
        }
        Ok(Money { minor_units, currency })
    }

    pub fn zero(currency: Currency) -> Money {
        Money { minor_units: 0, currency }
    }

    /// From a decimal that must have at most 2 fraction digits.
    pub fn from_decimal_exact(value: Decimal, currency: Currency) -> Result<Money, MoneyError> {
        let scaled = value.checked_mul(Decimal::from(100)).ok_or(MoneyError::Overflow)?;
        if scaled != scaled.trunc() {
            return Err(MoneyError::NotRepresentable(value.to_string()));
        }
        let units: i64 = scaled.trunc().try_into().map_err(|_| MoneyError::Overflow)?;
        Money::new(units, currency)
    }

    /// Rounds to cents, half away from zero ("commercial rounding").
    pub fn rounding(value: Decimal, currency: Currency) -> Result<Money, MoneyError> {
        Money::from_decimal_exact(value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero), currency)
    }

    pub fn decimal(self) -> Decimal {
        Decimal::new(self.minor_units, 2)
    }

    pub fn is_positive(self) -> bool {
        self.minor_units > 0
    }

    pub fn checked_add(self, other: Money) -> Result<Money, MoneyError> {
        if self.currency != other.currency {
            return Err(MoneyError::CurrencyMismatch);
        }
        let sum = self.minor_units.checked_add(other.minor_units).ok_or(MoneyError::Overflow)?;
        Money::new(sum, self.currency)
    }

    /// `3,456.60` — US grouping, 2 decimals, independent of the system locale.
    pub fn plain(self) -> String {
        let abs = self.minor_units.unsigned_abs();
        let whole = (abs / 100).to_string();
        let cents = abs % 100;
        let mut grouped = String::new();
        for (i, ch) in whole.chars().enumerate() {
            if i > 0 && (whole.len() - i) % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(ch);
        }
        format!("{}{}.{:02}", if self.minor_units < 0 { "-" } else { "" }, grouped, cents)
    }

    /// Email format: `$3,456.60`.
    pub fn compact(self) -> String {
        format!("{}{}", self.currency.symbol(), self.plain())
    }

    /// Invoice format: `$ 3,456.60`.
    pub fn invoice(self) -> String {
        format!("{} {}", self.currency.symbol(), self.plain())
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.invoice())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MoneyParseError {
    #[error("Enter an amount.")]
    Empty,
    #[error("The amount contains invalid characters: {0}")]
    InvalidCharacters(String),
    #[error("The amount cannot be negative.")]
    Negative,
    #[error("The amount is not a valid number: {0}")]
    InvalidFormat(String),
    #[error("Thousands separators are in unexpected positions.")]
    InvalidGrouping,
    #[error("The amount has {0} decimal places; at most 2 are allowed.")]
    TooManyFractionDigits(usize),
    #[error("The amount is too large.")]
    TooLarge,
}

/// The parsed value and how separators were interpreted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAmount {
    pub money: Money,
    /// The separators allowed more than one reading; the user must confirm.
    pub ambiguous: bool,
    pub interpretation: String,
}

fn is_space_separator(c: char) -> bool {
    matches!(c, ' ' | '\u{00A0}' | '\u{202F}' | '\u{2007}' | '\u{2009}' | '\u{2008}' | '\u{205F}' | '\'' | '\u{2019}')
}

fn is_trim_space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{00A0}' | '\u{202F}' | '\u{2007}' | '\u{2009}')
}

/// Parses amounts typed in many regional styles. Accepts `3456.60`, `3456,60`, `3 456,60`,
/// `3 456.60`, `3,456.60`, `3.456,60`, `3456,6`, `3 456,6`, `3456`, with regular, no-break and
/// narrow no-break spaces. Never uses floating point and never silently fixes ambiguous input.
pub fn parse_amount(input: &str, currency: Currency) -> Result<ParsedAmount, MoneyParseError> {
    let mut text = input.trim_matches(is_trim_space).to_string();
    if text.is_empty() {
        return Err(MoneyParseError::Empty);
    }
    if text.starts_with('-') || text.starts_with('\u{2212}') || text.starts_with('(') || text.ends_with('-') {
        return Err(MoneyParseError::Negative);
    }
    // Optional currency markers.
    // "US$" belongs to dollars only; for euros or pounds it is a currency mismatch, not a marker.
    let us = if currency == Currency::Usd { "US$" } else { "\u{0}" };
    for prefix in [us, currency.symbol(), currency.code()] {
        if text.to_uppercase().starts_with(&prefix.to_uppercase()) {
            text = text[prefix.len()..].to_string();
            break;
        }
    }
    for suffix in [currency.code(), currency.symbol()] {
        if text.to_uppercase().ends_with(&suffix.to_uppercase()) {
            text.truncate(text.len() - suffix.len());
            break;
        }
    }
    let text = text.trim_matches(is_trim_space).to_string();
    if text.starts_with('-') || text.starts_with('\u{2212}') {
        return Err(MoneyParseError::Negative);
    }
    if text.is_empty() {
        return Err(MoneyParseError::Empty);
    }

    let mut invalid: Vec<char> = text
        .chars()
        .filter(|c| !(c.is_ascii_digit() || *c == '.' || *c == ',' || is_space_separator(*c)))
        .collect();
    if !invalid.is_empty() {
        invalid.sort();
        invalid.dedup();
        return Err(MoneyParseError::InvalidCharacters(invalid.into_iter().collect()));
    }
    let chars: Vec<char> = text.chars().collect();
    if !chars[0].is_ascii_digit() {
        return Err(MoneyParseError::InvalidFormat("must start with a digit".into()));
    }
    let dots = chars.iter().filter(|c| **c == '.').count();
    let commas = chars.iter().filter(|c| **c == ',').count();
    let has_space_groups = chars.iter().any(|c| is_space_separator(*c));

    let mut decimal_sep: Option<char> = None;
    let mut punct_group: Option<char> = None;
    let mut ambiguous = false;
    let interpretation: String;

    match (dots, commas) {
        (0, 0) => {
            interpretation = if has_space_groups { "Spaces read as thousands separators." } else { "Whole amount." }.into();
        }
        (_, 0) | (0, _) => {
            let sep = if dots > 0 { '.' } else { ',' };
            let name = if sep == '.' { "Period" } else { "Comma" };
            if dots + commas > 1 {
                if has_space_groups {
                    return Err(MoneyParseError::InvalidGrouping);
                }
                punct_group = Some(sep);
                interpretation = format!("{name} read as thousands separator.");
            } else {
                let idx = chars.iter().position(|c| *c == sep).unwrap();
                let fraction = &chars[idx + 1..];
                if !fraction.iter().all(|c| c.is_ascii_digit()) {
                    return Err(MoneyParseError::InvalidFormat(format!("unexpected characters after the {}", name.to_lowercase())));
                }
                match fraction.len() {
                    0 => return Err(MoneyParseError::InvalidFormat(format!("nothing after the {}", name.to_lowercase()))),
                    1 | 2 => {
                        decimal_sep = Some(sep);
                        interpretation = format!("{name} read as decimal separator.");
                    }
                    3 => {
                        let integer = &chars[..idx];
                        if !has_space_groups && (1..=3).contains(&integer.len()) && integer.iter().all(|c| c.is_ascii_digit()) {
                            punct_group = Some(sep);
                            ambiguous = true;
                            interpretation = format!(
                                "{name} read as thousands separator (ambiguous: it could also be a decimal separator)."
                            );
                        } else {
                            return Err(MoneyParseError::TooManyFractionDigits(3));
                        }
                    }
                    n => return Err(MoneyParseError::TooManyFractionDigits(n)),
                }
            }
        }
        _ => {
            let last_dot = chars.iter().rposition(|c| *c == '.').unwrap();
            let last_comma = chars.iter().rposition(|c| *c == ',').unwrap();
            let dec = if last_dot > last_comma { '.' } else { ',' };
            let count = if dec == '.' { dots } else { commas };
            if count != 1 {
                return Err(MoneyParseError::InvalidFormat("more than one decimal separator".into()));
            }
            if has_space_groups {
                return Err(MoneyParseError::InvalidGrouping);
            }
            decimal_sep = Some(dec);
            punct_group = Some(if dec == '.' { ',' } else { '.' });
            interpretation = if dec == '.' {
                "Comma read as thousands separator, period as decimal separator.".into()
            } else {
                "Period read as thousands separator, comma as decimal separator.".into()
            };
        }
    }

    let (integer_chars, fraction_chars): (&[char], &[char]) = match decimal_sep.and_then(|d| chars.iter().position(|c| *c == d)) {
        Some(idx) => (&chars[..idx], &chars[idx + 1..]),
        None => (&chars[..], &[]),
    };
    if !fraction_chars.iter().all(|c| c.is_ascii_digit()) {
        return Err(MoneyParseError::InvalidFormat("unexpected characters after decimal separator".into()));
    }
    if fraction_chars.len() > 2 {
        return Err(MoneyParseError::TooManyFractionDigits(fraction_chars.len()));
    }

    // Validate grouping.
    let mut groups: Vec<String> = vec![String::new()];
    let mut kinds = std::collections::BTreeSet::new();
    for &c in integer_chars {
        if c.is_ascii_digit() {
            groups.last_mut().unwrap().push(c);
        } else if Some(c) == punct_group || is_space_separator(c) {
            kinds.insert(if Some(c) == punct_group { 'p' } else { 's' });
            if groups.last().unwrap().is_empty() {
                return Err(MoneyParseError::InvalidGrouping);
            }
            groups.push(String::new());
        } else {
            return Err(MoneyParseError::InvalidFormat(format!("unexpected separator '{c}'")));
        }
    }
    if groups.len() > 1 {
        if kinds.len() != 1 || !(1..=3).contains(&groups[0].len()) || groups[1..].iter().any(|g| g.len() != 3) {
            return Err(MoneyParseError::InvalidGrouping);
        }
    }
    let digits: String = groups.concat();
    if digits.is_empty() {
        return Err(MoneyParseError::InvalidFormat("missing whole part".into()));
    }
    let trimmed = digits.trim_start_matches('0');
    if trimmed.len() > 12 {
        return Err(MoneyParseError::TooLarge);
    }
    let whole: i64 = if trimmed.is_empty() { 0 } else { trimmed.parse().map_err(|_| MoneyParseError::TooLarge)? };
    let mut fraction: String = fraction_chars.iter().collect();
    while fraction.len() < 2 {
        fraction.push('0');
    }
    let cents: i64 = fraction.parse().unwrap_or(0);
    let total = whole.checked_mul(100).and_then(|v| v.checked_add(cents)).ok_or(MoneyParseError::TooLarge)?;
    let money = Money::new(total, currency).map_err(|_| MoneyParseError::TooLarge)?;
    Ok(ParsedAmount { money, ambiguous, interpretation })
}

/// Parses a plain decimal (quantity, tax rate) with a period separator, exactly.
pub fn parse_plain_decimal(s: &str) -> Option<Decimal> {
    let t = s.trim();
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-') || t.matches('.').count() > 1 {
        return None;
    }
    t.parse::<Decimal>().ok().map(|d| d.normalize())
}
