mod common;
use common::*;
use invoice_core::dates::*;
use invoice_core::email::*;
use invoice_core::model::*;
use invoice_core::money::*;
use invoice_core::templates;
use invoice_core::validation::*;
use rust_decimal::Decimal;
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

fn cents(s: &str) -> i64 {
    parse_amount(s, Currency::Usd).unwrap().money.minor_units
}

fn usd(c: i64) -> Money {
    Money::new(c, Currency::Usd).unwrap()
}

// ------------------------------------------------------------------ money

#[test]
fn all_supported_formats_parse_to_the_same_value() {
    for input in [
        "3456.60", "3456,60", "3 456,60", "3 456.60", "3,456.60", "3.456,60", "3456,6", "3 456,6", "3\u{00A0}456,60", "3\u{202F}456,60",
        "3\u{2009}456.60", "  3456.60  ", "$3,456.60", "$ 3 456,60", "3456.60 USD", "3'456.60",
    ] {
        let p = parse_amount(input, Currency::Usd).unwrap_or_else(|e| panic!("{input:?}: {e}"));
        assert_eq!(p.money.minor_units, 345_660, "{input:?}");
        assert!(!p.ambiguous, "{input:?}");
    }
}

#[test]
fn whole_numbers() {
    assert_eq!(cents("3456"), 345_600);
    assert_eq!(cents("3 456"), 345_600);
    assert_eq!(cents("1,234,567"), 123_456_700);
    assert_eq!(cents("1.234.567"), 123_456_700);
    assert_eq!(cents("0"), 0);
    assert_eq!(cents("007"), 700);
}

#[test]
fn ambiguous_three_digit_group_is_flagged_not_silently_fixed() {
    for input in ["3,456", "3.456", "1,000"] {
        let p = parse_amount(input, Currency::Usd).unwrap();
        assert!(p.ambiguous && p.interpretation.contains("ambiguous"), "{input}");
    }
    assert_eq!(cents("3,456"), 345_600);
}

#[test]
fn decimal_places() {
    assert_eq!(cents("0.5"), 50);
    assert_eq!(cents("0,05"), 5);
    assert_eq!(parse_amount("3456.605", Currency::Usd), Err(MoneyParseError::TooManyFractionDigits(3)));
    assert_eq!(parse_amount("12345,678", Currency::Usd), Err(MoneyParseError::TooManyFractionDigits(3)));
    assert!(matches!(parse_amount("3456.", Currency::Usd), Err(MoneyParseError::InvalidFormat(_))));
}

#[test]
fn rejects_invalid_input() {
    use MoneyParseError::*;
    assert_eq!(parse_amount("", Currency::Usd), Err(Empty));
    assert_eq!(parse_amount("   ", Currency::Usd), Err(Empty));
    for neg in ["-5", "−5", "(5)", "5-"] {
        assert_eq!(parse_amount(neg, Currency::Usd), Err(Negative), "{neg}");
    }
    for bad in ["12a", "1e5", "٥٧٧٤", "5;6"] {
        assert!(matches!(parse_amount(bad, Currency::Usd), Err(InvalidCharacters(_))), "{bad}");
    }
    for bad in ["1.2.3,4.5", "3,45,6.60", "34 56,60", "3,456,60", "3.456.60", ",60", "3  456"] {
        assert!(parse_amount(bad, Currency::Usd).is_err(), "{bad}");
    }
    assert_eq!(parse_amount("5,77,4.60", Currency::Usd), Err(InvalidGrouping));
    assert_eq!(parse_amount("1234567890123", Currency::Usd), Err(TooLarge));
    assert!(parse_amount("999999999999.99", Currency::Usd).is_ok());
}

#[test]
fn formatting_is_locale_independent() {
    assert_eq!(usd(345_660).invoice(), "$ 3,456.60");
    assert_eq!(usd(0).invoice(), "$ 0.00");
    assert_eq!(usd(5).invoice(), "$ 0.05");
    assert_eq!(usd(100_000_000).invoice(), "$ 1,000,000.00");
    assert_eq!(usd(Money::MAX_MINOR_UNITS).invoice(), "$ 999,999,999,999.99");
    assert_eq!(Money::new(12345, Currency::Eur).unwrap().invoice(), "€ 123.45");
    // The process locale is never consulted.
    unsafe { std::env::set_var("LC_ALL", "de_DE.UTF-8") };
    assert_eq!(parse_amount("3.456,60", Currency::Usd).unwrap().money.invoice(), "$ 3,456.60");
}

#[test]
fn rounding_and_overflow() {
    let d = |s: &str| Decimal::from_str(s).unwrap();
    assert_eq!(Money::rounding(d("1.005"), Currency::Usd).unwrap().minor_units, 101);
    assert_eq!(Money::rounding(d("1.004"), Currency::Usd).unwrap().minor_units, 100);
    assert_eq!(Money::rounding(d("2.675"), Currency::Usd).unwrap().minor_units, 268);
    assert!(Money::from_decimal_exact(d("1.005"), Currency::Usd).is_err());
    assert!(Money::new(Money::MAX_MINOR_UNITS + 1, Currency::Usd).is_err());
    assert!(usd(Money::MAX_MINOR_UNITS).checked_add(usd(1)).is_err());
    assert!(usd(1).checked_add(Money::new(1, Currency::Eur).unwrap()).is_err());
}

#[test]
fn calculator_keeps_values_consistent() {
    let item = |q: &str, price: i64| LineItem { title: "t".into(), description: String::new(), quantity: Decimal::from_str(q).unwrap(), unit_price: usd(price) };
    let t = compute_totals(&item("1", 345_660), Decimal::ZERO).unwrap();
    assert_eq!((t.unit_price, t.subtotal, t.tax_amount, t.total), (usd(345_660), usd(345_660), usd(0), usd(345_660)));
    let t = compute_totals(&item("2.5", 3333), Decimal::from(18)).unwrap();
    assert_eq!((t.subtotal, t.tax_amount, t.total), (usd(8333), usd(1500), usd(9833)));
    assert!(compute_totals(&item("0", 100), Decimal::ZERO).is_err());
    assert!(compute_totals(&item("1", 100), Decimal::from(101)).is_err());
    assert!(compute_totals(&item("1", 100), Decimal::from(-1)).is_err());
}

#[test]
fn money_and_decimals_serialize_losslessly() {
    let s = november();
    let json = serde_json::to_string(&s).unwrap();
    assert!(json.contains("345660"), "money stored as integer cents");
    assert!(json.contains("\"quantity\":\"1\""), "decimals stored as strings");
    assert_eq!(serde_json::from_str::<InvoiceSnapshot>(&json).unwrap(), s);
}

// ------------------------------------------------------------------ dates

#[test]
fn november_example_and_year_rollover() {
    let x = InvoiceDates::defaults(p(2026, 11), d(2026, 11, 26));
    assert_eq!((x.issue_date.iso(), x.due_date.iso()), ("2026-11-26".into(), "2026-12-01".into()));
    assert_eq!(x.service_period_string(), "11/1/2026-11/30/2026");
    let y = InvoiceDates::defaults(p(2026, 12), d(2026, 12, 28));
    assert_eq!(y.due_date.iso(), "2027-01-01");
    assert_eq!(y.service_period_string(), "12/1/2026-12/31/2026");
    assert_eq!(p(2026, 12).next(), p(2027, 1));
    assert_eq!(p(2027, 1).previous(), p(2026, 12));
}

#[test]
fn month_lengths_and_leap_years() {
    assert_eq!(p(2026, 2).last_day(), d(2026, 2, 28));
    assert_eq!(p(2028, 2).last_day(), d(2028, 2, 29));
    assert_eq!(p(2100, 2).last_day(), d(2100, 2, 28));
    assert_eq!(p(2000, 2).last_day(), d(2000, 2, 29));
    assert_eq!(p(2026, 4).last_day(), d(2026, 4, 30));
    assert_eq!(p(2026, 1).last_day(), d(2026, 1, 31));
    assert!(CalendarDate::new(2026, 2, 29).is_none());
    assert!(CalendarDate::new(2026, 4, 31).is_none());
    assert!(CalendarDate::parse_iso("2026-1-01").is_none());
    assert_eq!(CalendarDate::parse_us_short("11/30/2026"), Some(d(2026, 11, 30)));
    assert!(CalendarDate::parse_us_short("11/31/2026").is_none());
}

#[test]
fn day_arithmetic_across_dst_leap_day_and_years() {
    assert_eq!(d(2026, 3, 7).add_days(2), d(2026, 3, 9));
    assert_eq!(d(2026, 10, 24).add_days(2), d(2026, 10, 26));
    assert_eq!(d(2028, 2, 28).add_days(1), d(2028, 2, 29));
    assert_eq!(d(2026, 12, 31).add_days(1), d(2027, 1, 1));
    assert_eq!(d(2027, 1, 1).add_days(-1), d(2026, 12, 31));
    let mut x = d(2024, 1, 1);
    for _ in 0..3653 {
        let next = x.add_days(1);
        assert!(next > x);
        x = next;
    }
    assert_eq!(x, d(2034, 1, 1));
}

#[test]
fn today_uses_the_wall_clock_of_the_time_zone() {
    let instant: jiff::Timestamp = "2026-11-30T19:30:00Z".parse().unwrap();
    let tz = |n: &str| jiff::tz::TimeZone::get(n).unwrap();
    assert_eq!(CalendarDate::today_in(&tz("Asia/Tbilisi"), instant), d(2026, 11, 30));
    assert_eq!(CalendarDate::today_in(&tz("Pacific/Kiritimati"), instant), d(2026, 12, 1));
    assert_eq!(CalendarDate::today_in(&tz("America/Los_Angeles"), instant), d(2026, 11, 30));
}

#[test]
fn formats_and_names_are_fixed() {
    assert_eq!(d(2026, 1, 5).iso(), "2026-01-05");
    assert_eq!(d(2026, 1, 5).us_short(), "1/5/2026");
    assert_eq!(p(2026, 1).month_name(), "January");
    assert_eq!(p(2026, 11).to_string(), "November 2026");
    assert_eq!(serde_json::to_string(&d(2026, 11, 26)).unwrap(), "\"2026-11-26\"");
}

#[test]
fn draft_period_change_keeps_manual_overrides() {
    let today = d(2026, 11, 27);
    let mut x = InvoiceDraft::new(p(2026, 11), today, &InvoiceDefaults::default(), None);
    x.set_date(DateField::IssueDate, d(2026, 11, 26), today);
    x.set_date(DateField::DueDate, d(2026, 12, 15), today);
    x.set_period(p(2026, 12), today);
    assert_eq!(x.dates.issue_date, d(2026, 11, 26));
    assert_eq!(x.dates.due_date, d(2026, 12, 15));
    assert_eq!((x.dates.service_period_start, x.dates.service_period_end), (d(2026, 12, 1), d(2026, 12, 31)));
    x.reset_date(DateField::DueDate, today);
    assert_eq!(x.dates.due_date, d(2027, 1, 1));
    x.set_date(DateField::DueDate, d(2027, 1, 1), today);
    assert!(!x.overridden_dates.contains(&DateField::DueDate), "setting the automatic value clears the override");
    let before = x.dates;
    x.set_amount_text("3 456,6");
    assert_eq!(x.dates, before);
}

// ------------------------------------------------------------------ validation

fn context() -> ValidationContext {
    ValidationContext {
        settings: settings(),
        payment: StoredPayment { details: payment(), confirmed_at: Some(1), version: 1 },
        suggested_number: 39,
        used_numbers: BTreeSet::from([37, 38]),
        existing_periods: BTreeMap::from([(p(2026, 10), vec![37]), (p(2026, 11), vec![38])]),
        today: d(2026, 12, 28),
    }
}

#[test]
fn validator_builds_snapshot_for_december_scenario() {
    let mut x = InvoiceDraft::new(p(2026, 12), d(2026, 12, 28), &settings().invoice, None);
    x.set_amount_text("3 456,6");
    let v = validate(&x, &context());
    assert!(v.can_generate(), "{:?}", v.issues);
    let s = v.snapshot.unwrap();
    assert_eq!(s.number, 39);
    assert_eq!(s.line_item.unit_price.invoice(), "$ 3,456.60");
    assert_eq!(s.dates.service_period_string(), "12/1/2026-12/31/2026");
    assert_eq!(s.dates.due_date.iso(), "2027-01-01");
    assert_eq!(s.filename, "Sample Invoice December 2026.pdf");
}

#[test]
fn validator_blocks_reused_numbers_and_unconfirmed_payment() {
    let mut x = InvoiceDraft::new(p(2026, 12), d(2026, 12, 28), &settings().invoice, None);
    x.set_amount_text("100");
    x.number_override = Some(38);
    assert!(!validate(&x, &context()).can_generate());
    x.number_override = None;
    let mut c = context();
    c.payment.confirmed_at = None;
    assert!(validate(&x, &c).issues.iter().any(|i| i.field == IssueField::Payment && i.severity == Severity::Error));
}

#[test]
fn ambiguous_amount_requires_confirmation() {
    let mut x = InvoiceDraft::new(p(2026, 12), d(2026, 12, 28), &settings().invoice, None);
    x.set_amount_text("3,456");
    let v = validate(&x, &context());
    assert!(v.can_preview() && !v.can_generate());
    x.confirmed_ambiguous_amount = Some(usd(345_600));
    assert!(validate(&x, &context()).can_generate());
    x.set_amount_text("3,457");
    assert!(!validate(&x, &context()).can_generate(), "editing the amount drops the confirmation");
}

#[test]
fn existing_period_needs_confirmation_then_stays_a_warning() {
    let mut x = InvoiceDraft::new(p(2026, 11), d(2026, 11, 27), &settings().invoice, None);
    x.set_amount_text("100");
    let v = validate(&x, &context());
    assert!(v.issues.iter().any(|i| i.severity == Severity::NeedsConfirmation && i.message.contains("#38")));
    assert!(v.can_preview() && !v.can_generate());
    x.confirmed_duplicate_period = Some(p(2026, 11));
    let v = validate(&x, &context());
    assert!(v.issues.iter().any(|i| i.severity == Severity::Warning && i.message.contains("#38")));
    assert!(v.can_generate());
}

// ------------------------------------------------------------------ payment details

#[test]
fn payment_validation_reports_and_never_modifies() {
    assert!(validate_payment(&payment()).is_empty());
    assert!(iban_checksum_valid("GB82WEST12345698765432") && iban_checksum_valid("DE89370400440532013000"));
    assert!(!iban_checksum_valid("GB82WEST12345698765433"));
    assert!(!iban_well_formed("GB82 WEST 1234 5698 7654 32") && !iban_well_formed("gb82west12345698765432"));
    let mut x = payment();
    x.iban = " GB82WEST12345698765432".into();
    x.swift = "exam gb22".into();
    let original = x.clone();
    let issues = validate_payment(&x);
    assert_eq!(x, original);
    assert!(issues.contains(&PaymentIssue::SurroundingWhitespace(PaymentField::Iban)));
    assert!(issues.contains(&PaymentIssue::InvalidSwiftFormat));
    assert!(validate_payment(&PaymentDetails::default()).contains(&PaymentIssue::Missing(PaymentField::Iban)));
    let mut y = payment();
    y.bank_name = "JSC  Example".into();
    assert!(validate_payment(&y).iter().any(|i| i.is_blocking()));
}

#[test]
fn payment_pdf_lines_match_reference_labels() {
    let x = payment();
    assert_eq!(x.pdf_line(PaymentField::BankName), "Beneficiary’s Bank: JSC Example Bank");
    assert_eq!(x.pdf_line(PaymentField::Swift), "Swift: EXAMGB22");
    assert_eq!(x.pdf_line(PaymentField::Iban), "Beneficiary’s IBAN GB82WEST12345698765432");
    assert_eq!(x.pdf_line(PaymentField::BeneficiaryName), "Name of Beneficiary P/E Alex Sample");
    assert_eq!(x.pdf_line(PaymentField::GeorgianTin), "Georgian TIN: 000000000");
    let mut z = payment();
    z.iban = "DE89370400440532013000".into();
    assert_eq!(z.changed_fields(&payment()), vec![PaymentField::Iban]);
}

// ------------------------------------------------------------------ templates

#[test]
fn templates_and_filenames() {
    let s = november();
    let t = s.totals().unwrap();
    let v = templates::values(&s, Some(&t), Some("x.pdf"));
    assert_eq!(templates::render(DEFAULT_SUBJECT_TEMPLATE, &v, &templates::ALL_VARIABLES).unwrap(), "Invoice — November 2026 — Alex Sample");
    assert_eq!(s.filename, "Sample Invoice November 2026.pdf");
    assert_eq!(templates::validate("Hi {{nmae}}", &templates::ALL_VARIABLES), Err(templates::TemplateError::UnknownVariables(vec!["nmae".into()])));
    assert_eq!(templates::validate("Hi {{month", &templates::ALL_VARIABLES), Err(templates::TemplateError::Unterminated));
    let mut lit = BTreeMap::new();
    lit.insert("month", "{{year}}".to_string());
    lit.insert("year", "2026".to_string());
    assert_eq!(templates::render("{{month}}-{{year}} $(rm -rf ~)", &lit, &templates::ALL_VARIABLES).unwrap(), "{{year}}-2026 $(rm -rf ~)");
    let all = templates::filename("{{invoice_number}} {{sender_name}} {{recipient_name}} {{amount}} {{currency}} {{month}} {{year}} {{sender_last_name}}", &v).unwrap();
    assert_eq!(all, "38 Alex Sample Jordan 3,456.60 USD November 2026 Sample.pdf");
    assert_eq!(templates::versioned("A B.pdf", 2), "A B v2.pdf");
}

#[test]
fn filename_sanitization_prevents_traversal() {
    let mut v = BTreeMap::new();
    v.insert("month", "../../etc".to_string());
    v.insert("year", "2026".to_string());
    v.insert("sender_last_name", "a/b:c".to_string());
    let name = templates::filename("{{sender_last_name}} {{month}} {{year}}", &v).unwrap();
    assert_eq!(name, "a-b-c ..-..-etc 2026.pdf");
    assert!(!name.contains('/') && !name.starts_with('.'));
    assert!(templates::filename("   ", &v).is_err());
    assert!(templates::filename("..", &v).is_err());
    assert!(templates::filename("{{issue_date}}", &v).is_err(), "issue_date is not a filename variable");
    assert_eq!(templates::filename("A\u{0}B\nC", &v).unwrap(), "A B C.pdf");
    assert_eq!(templates::filename(".hidden", &v).unwrap(), "hidden.pdf");
}

// ------------------------------------------------------------------ email

#[test]
fn email_is_built_from_snapshot() {
    let s = november();
    let m = compose(&s, Some(&s.totals().unwrap()), std::path::Path::new("/tmp/Sample Invoice November 2026.pdf"), "abc").unwrap();
    assert_eq!(m.to, vec!["billing@example.com"]);
    assert_eq!(m.subject, "Invoice — November 2026 — Alex Sample");
    assert_eq!(m.body, "Hi Jordan,\n\nPlease find attached my invoice for November 2026.\n\nThank you!\n\nBest regards,\nAlex");
    let mut no_sig = november();
    no_sig.email.append_signature = false;
    assert!(!compose(&no_sig, None, std::path::Path::new("/tmp/a.pdf"), "").unwrap().body.contains("Best regards"));
    let mut bad = november();
    bad.email.cc = "not an address".into();
    assert!(compose(&bad, None, std::path::Path::new("/tmp/a.pdf"), "").is_err());
    // Injection attempts are refused in the client's address and in the fallback address.
    let mut injected = november();
    injected.recipient.email = "a@example.com\" & do shell script \"x".into();
    assert!(compose(&injected, None, std::path::Path::new("/tmp/a.pdf"), "").is_err());
    let mut fallback = november();
    fallback.recipient.email.clear();
    fallback.email.recipient_email = "a@example.com\" & do shell script \"x".into();
    assert!(compose(&fallback, None, std::path::Path::new("/tmp/a.pdf"), "").is_err());
}

#[test]
fn mailto_url_is_fully_encoded() {
    let m = EmailMessage {
        to: vec!["a@example.com".into()],
        cc: vec![],
        bcc: vec![],
        subject: "Invoice — Nov & more?".into(),
        body: "Line 1\nLine 2 + 50% #x".into(),
        attachment: "/tmp/a.pdf".into(),
        attachment_sha256: String::new(),
        sender_account: String::new(),
        has_own_signature: false,
    };
    let u = m.mailto_url();
    assert!(u.starts_with("mailto:a@example.com?subject="));
    assert!(u.contains("%26") && u.contains("%3F") && u.contains("%2B") && u.contains("%25") && u.contains("%23") && u.contains("%0D%0A"));
    assert!(!u.contains(' ') && !u.contains('\n'));
}

#[test]
fn osascript_errors_are_mapped() {
    assert_eq!(map_osascript_error("execution error: Not authorized to send Apple events to Mail. (-1743)"), ClientError::AutomationDenied("Apple Mail".into()));
    assert_eq!(map_osascript_error("execution error: NO_ACCOUNTS (9001)"), ClientError::NoAccounts("Apple Mail".into()));
    assert!(matches!(map_osascript_error("execution error: boom (-2700)"), ClientError::Failed(_)));
}

/// AppleScript receives values only as argv: an injected payload is echoed back, never executed.
#[cfg(target_os = "macos")]
#[test]
fn osascript_arguments_are_data_not_code() {
    let payload = "\" & (do shell script \"touch /tmp/invoice-injection-test\") & \"";
    let _ = std::fs::remove_file("/tmp/invoice-injection-test");
    let out = run_osascript("on run argv\nreturn item 1 of argv\nend run", &[payload]).unwrap();
    assert_eq!(out, payload);
    assert!(!std::path::Path::new("/tmp/invoice-injection-test").exists());
}

fn sample_message() -> EmailMessage {
    EmailMessage {
        to: vec!["a@example.com".into()],
        cc: vec!["c@example.com".into()],
        bcc: vec![],
        subject: "Invoice — December 2026 & more".into(),
        body: "Hi,\nI'm attaching it. 100% done, #1".into(),
        attachment: "/tmp/My Invoice, Dec 2026.pdf".into(),
        attachment_sha256: String::new(),
        sender_account: "Me <me@example.com>".into(),
        has_own_signature: true,
    }
}

#[test]
fn gmail_compose_url_is_encoded_and_selects_account() {
    let u = sample_message().gmail_url();
    assert!(u.starts_with("https://mail.google.com/mail/?view=cm&fs=1&to=a%40example.com"));
    assert!(u.contains("&cc=c%40example.com"));
    assert!(u.contains("&su=Invoice%20%E2%80%94%20December%202026%20%26%20more"));
    assert!(u.contains("body=Hi%2C%0AI%27m%20attaching"));
    assert!(u.ends_with("&authuser=me%40example.com"));
    assert!(!u.contains(' ') && !u.contains('\n'));
}

#[test]
fn options_saved_by_older_versions_fall_back_to_the_platform_default() {
    for old in ["SystemDefault", "Outlook", "Thunderbird", "XdgEmail", "Mailto"] {
        let k: EmailClientKind = serde_json::from_str(&format!("\"{old}\"")).unwrap();
        assert_eq!(k, EmailClientKind::Unsupported, "{old}");
    }
    assert!(!EmailClientKind::available_on_this_platform().contains(&EmailClientKind::Unsupported));
}

#[test]
fn every_platform_client_has_an_adapter() {
    for k in EmailClientKind::available_on_this_platform() {
        assert!(!client_for(k).name().is_empty(), "{k:?}");
    }
}

#[test]
fn sender_display_name_is_applied_to_plain_addresses() {
    assert_eq!(sender_account("me@example.com", "Alex Sample"), "Alex Sample <me@example.com>");
    assert_eq!(sender_account("Other <me@example.com>", "Alex Sample"), "Other <me@example.com>");
    assert_eq!(sender_account("", "Alex Sample"), "");
    assert_eq!(sender_account("me@example.com", ""), "me@example.com");
}

#[test]
fn spark_draft_arguments_are_separate_and_markdown_safe() {
    let mut m = sample_message();
    m.body = "Hi *Jordan*,\n\nInvoice for #12 [December].\n\nBest regards,\nAlex".into();
    let args = Spark::draft_arguments(&m, Some("me@example.com"), false);
    assert_eq!(&args[..2], ["draft", "--json"]);
    let pos = |flag: &str| args.iter().position(|a| a == flag).unwrap();
    assert_eq!(args[pos("--to") + 1], "a@example.com");
    assert_eq!(args[pos("--cc") + 1], "c@example.com");
    assert_eq!(args[pos("--subject") + 1], m.subject);
    assert_eq!(args[pos("--body") + 1], "Hi \\*Jordan\\*,\n\nInvoice for \\#12 \\[December\\].\n\nBest regards,  \nAlex");
    assert_eq!(args[pos("--account") + 1], "me@example.com");
    assert!(args.contains(&"--no-signature".to_string()));
    assert_eq!(args.last().unwrap(), "My Invoice, Dec 2026.pdf");
}

// ------------------------------------------------------------------ email breakdown

fn with_lines(lines: &[(&str, &str)]) -> InvoiceSnapshot {
    let mut s = november();
    s.email_lines = lines.iter().map(|(l, a)| EmailLine { label: l.to_string(), amount: parse_amount(a, Currency::Usd).unwrap().money }).collect();
    s
}

#[test]
fn breakdown_is_listed_in_the_email_with_total() {
    let s = with_lines(&[("Design tool (Subscription)", "23.60"), ("Insurance", "51"), ("Article", "100"), ("Code editor (Subscription)", "100"), ("Development", "3182")]);
    let m = compose(&s, Some(&s.totals().unwrap()), std::path::Path::new("/tmp/a.pdf"), "").unwrap();
    assert_eq!(
        m.body,
        "Hi Jordan,\n\nHere is the breakdown for November 2026:\n\n- Design tool (Subscription): $23.60\n- Insurance: $51.00\n- Article: $100.00\n- Code editor (Subscription): $100.00\n- Development: $3,182.00\n\nTotal: $3,456.60\n\nBest regards,\nAlex"
    );
    // Explicit placeholder in a custom template.
    let mut t = s.clone();
    t.email.body_template = "Items:\n{{breakdown}}\n\nThanks".into();
    let body = compose(&t, None, std::path::Path::new("/tmp/a.pdf"), "").unwrap().body;
    assert!(body.starts_with("Items:\n- Design tool (Subscription): $23.60"), "{body}");
    assert_eq!(body.matches("Total: $3,456.60").count(), 1);
    // No lines: the usual message, no blank gap left by the placeholder.
    let mut e = november();
    e.email.body_template = "Hi\n\n{{breakdown}}\n\nThanks".into();
    let body = compose(&e, None, std::path::Path::new("/tmp/a.pdf"), "").unwrap().body;
    assert!(!body.contains("Total:") && !body.contains("\n\n\n"), "{body:?}");
    assert!(compose(&november(), None, std::path::Path::new("/tmp/a.pdf"), "").unwrap().body.starts_with("Hi "));
}

#[test]
fn mismatched_breakdown_never_reaches_an_email() {
    let s = with_lines(&[("Work", "5000"), ("Subscription", "20")]); // 5,020.00 ≠ 3,456.60
    let err = compose(&s, None, std::path::Path::new("/tmp/a.pdf"), "").unwrap_err();
    assert!(err.to_string().contains("adds up to $ 5,020.00") && err.to_string().contains("$ 3,456.60"), "{err}");
}

#[test]
fn validator_blocks_mismatch_ambiguity_and_unnamed_rows() {
    let mut x = InvoiceDraft::new(p(2026, 12), d(2026, 12, 28), &settings().invoice, None);
    x.set_amount_text("3456.60");
    x.email_lines = vec![("Work".into(), "5000".into()), ("Subscription".into(), "20".into())];
    let v = validate(&x, &context());
    assert!(!v.can_generate());
    assert!(v.issues.iter().any(|i| i.message.contains("must match")), "{:?}", v.issues);
    x.email_lines = vec![("Work".into(), "2682".into()), ("Insurance".into(), "774.60".into())];
    assert!(validate(&x, &context()).can_generate());
    assert_eq!(validate(&x, &context()).snapshot.unwrap().email_lines.len(), 2);
    x.email_lines.push(("".into(), "10".into()));
    assert!(validate(&x, &context()).issues.iter().any(|i| i.message.contains("enter a name")));
    x.email_lines = vec![("Work".into(), "3,456".into())];
    x.set_amount_text("3456");
    assert!(validate(&x, &context()).issues.iter().any(|i| i.message.contains("ambiguous")));
    x.email_lines = vec![("".into(), "".into())];
    assert!(validate(&x, &context()).can_generate(), "empty rows are ignored");
}

#[test]
fn mail_sender_list_marks_accounts_without_outgoing_server() {
    let l = invoice_core::email::parse_mail_senders("A <a@example.com>\tsmtp.example.com:465\nB <b@example.com>\t\nC <c@example.com>\n\n");
    assert_eq!(l.len(), 3);
    assert_eq!(l[0].outgoing_server.as_deref(), Some("smtp.example.com:465"));
    assert_eq!(l[1].outgoing_server, None);
    assert_eq!(l[2].address, "C <c@example.com>");
}

#[test]
fn breakdown_greeting_uses_the_contact_first_name_or_none() {
    let mut s = with_lines(&[("Work", "3456.60")]);
    s.recipient.contact_name = "Jordan Example".into();
    let body = compose(&s, None, std::path::Path::new("/tmp/a.pdf"), "").unwrap().body;
    assert!(body.starts_with("Hi Jordan,\n\nHere is the breakdown for November 2026:\n\n- Work: $3,456.60"), "{body}");
    s.recipient.contact_name = String::new();
    let body = compose(&s, None, std::path::Path::new("/tmp/a.pdf"), "").unwrap().body;
    assert!(body.starts_with("Hi,\n\nHere is the breakdown"), "{body}");
}
