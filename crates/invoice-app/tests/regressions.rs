//! End-to-end UI tests driving the real app through its accessibility tree (egui_kittest).
//! Isolated data folder, synthetic data only, mail replaced by a recorder: nothing is ever sent
//! and no real mail app is opened.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use invoice_app::app::{App, Screen};
use invoice_core::dates::{BillingPeriod, CalendarDate, InvoiceDates};
use invoice_core::model::*;
use invoice_core::money::{Currency, parse_amount};
use invoice_core::pdf::fonts::FontSet;
use invoice_core::pdf::{InvoicePdfGenerator, PdfGenerator};
use invoice_core::store::{AppPaths, Store};
use invoice_core::templates;
use rust_decimal::Decimal;

#[derive(Debug)]
struct TestFile(PathBuf);
impl egui::DroppedFile for TestFile {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// Synthetic "earlier invoices" produced by the app's own generator.
fn synthetic_history(dir: &Path) -> Vec<PathBuf> {
    let generator = PdfGenerator::new(FontSet::standard());
    let sender = SenderProfile { full_name: "Alex Sample".into(), address: "Example st. 1".into(), country: "Sample Republic".into(), email: "alex@example.com".into(), phone: "+10000000000".into(), ..Default::default() };
    let recipient = RecipientProfile { company_name: "Example Consulting, LLC".into(), address: "1 Example Street".into(), country: "United States of America".into(), email: "billing@example.com".into(), ..Default::default() };
    let payment = PaymentDetails { bank_name: "JSC Example Bank".into(), swift: "EXAMGB22".into(), iban: "GB82WEST12345698765432".into(), beneficiary_name: "P/E Alex Sample".into(), georgian_tin: "000000000".into() };
    let mut out = Vec::new();
    for (n, m, amount, day) in [(37, 10u8, "2456.60", 27u8), (38, 11, "3456.60", 26)] {
        let period = BillingPeriod::new(2026, m).unwrap();
        let mut dates = InvoiceDates::defaults(period, CalendarDate::new(2026, m, day).unwrap());
        dates.issue_date = CalendarDate::new(2026, m, day).unwrap();
        let mut s = InvoiceSnapshot {
            number: n,
            period,
            dates,
            currency: Currency::Usd,
            line_item: LineItem { title: "Software development, consulting".into(), description: "Web development for Example Consulting LLC".into(), quantity: Decimal::ONE, unit_price: parse_amount(amount, Currency::Usd).unwrap().money },
            tax_rate_percent: Decimal::ZERO,
            sender: sender.clone(),
            recipient: recipient.clone(),
            payment: payment.clone(),
            email: EmailSettings::default(),
            filename: String::new(),
            email_lines: Vec::new(),
        };
        s.filename = templates::filename(DEFAULT_FILENAME_TEMPLATE, &templates::values(&s, None, None)).unwrap();
        let path = dir.join(&s.filename);
        std::fs::write(&path, generator.generate(&s).unwrap().data).unwrap();
        out.push(path);
    }
    out
}

struct Env {
    _tmp: tempfile::TempDir,
    data: PathBuf,
    export: PathBuf,
    pdfs: Vec<PathBuf>,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let export = tmp.path().join("export");
    let inbox = tmp.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    // Never write into the user's real Documents folder from a test.
    let store = Store::open(AppPaths::new(&data)).unwrap();
    let mut s = AppSettings::default();
    s.general.export_directory = export.display().to_string();
    store.save_settings(&s).unwrap();
    drop(store);
    Env { pdfs: synthetic_history(&inbox), _tmp: tmp, data, export }
}

fn harness(e: &Env) -> Harness<'static, App> {
    let service = invoice_app::build_service(e.data.clone(), true);
    let data = e.data.clone();
    let (_tx, rx) = std::sync::mpsc::channel();
    std::mem::forget(_tx);
    Harness::builder().with_size([1400.0, 900.0]).with_max_steps(64).build_eframe(move |cc| App::new(cc.egui_ctx.clone(), service, data, rx))
}

/// Steps the UI until `done` holds (background jobs finish on other threads).
fn wait_until(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(start.elapsed() < Duration::from_secs(60), "timed out waiting for {what}");
        h.step();
        std::thread::sleep(Duration::from_millis(15));
    }
    h.run_steps(3);
}

/// Focuses a text field through accessibility, then types into it.
fn type_into(h: &mut Harness<'static, App>, label: &str, text: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, label).focus();
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, label).type_text(text);
    h.run_steps(2);
}

fn onboard(h: &mut Harness<'static, App>, e: &Env) {
    assert!(h.state().onboarding.is_some(), "first run shows onboarding");
    for p in &e.pdfs {
        h.input_mut().dropped_files.push(Arc::new(TestFile(p.clone())));
    }
    h.step();
    wait_until(h, "imports", |a| a.onboarding.as_ref().is_some_and(|o| o.candidates.len() == 2));
    let o = h.state().onboarding.as_ref().unwrap();
    assert_eq!(o.sender.full_name, "Alex Sample");
    assert_eq!(o.payment.iban, "GB82WEST12345698765432");
    assert_eq!(o.starting_number, "39");
    h.get_by_label("  Continue  ").click_accesskit();
    h.run_steps(3);
    type_into(h, "Contact name (greeting)", "Jordan");
    h.get_by_label("  Continue  ").click_accesskit();
    h.run_steps(3);
    h.run_steps(2);
    assert!(h.get_by_label("  Confirm and Start  ").accesskit_node().is_disabled(), "payment details must be confirmed first");
    h.get_by_label("I have checked every payment detail and they are correct").click_accesskit();
    h.run_steps(2);
    h.get_by_label("  Confirm and Start  ").click_accesskit();
    h.run_steps(3);
    if let Some(o) = &h.state().onboarding {
        panic!("onboarding not finished: confirmed={} error={:?} committed={:?}", o.payment_confirmed, o.error, o.candidates.iter().map(|c| c.committed.clone()).collect::<Vec<_>>());
    }
}

fn set_amount(h: &mut Harness<'static, App>, text: &str) {
    let service = h.state().service();
    h.state_mut().editor.draft.set_amount_text(text);
    h.state_mut().editor.revalidate(&service);
    h.run_steps(2);
}

#[test]
fn bug_typed_date_is_ignored_by_cmd_s_while_field_has_focus() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    set_amount(&mut h, "100");
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Issue Date").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Issue Date").type_text("2026-12-15");
    h.run_steps(5);
    let shown = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Issue Date").accesskit_node().value().map(|s| s.to_string());
    eprintln!("field shows {shown:?}, draft issue date {}", h.state().editor.draft.dates.issue_date);
    // User presses ⌘S without leaving the field.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    h.step();
    wait_until(&mut h, "generation", |a| !a.busy && a.last_result.is_some());
    let r = &h.state().service().store.invoices().unwrap()[0];
    assert_eq!(r.latest.snapshot.dates.issue_date.iso(), "2026-12-15", "field showed {shown:?} but invoice was issued on {}", r.latest.snapshot.dates.issue_date);
}

#[test]
fn bug_late_preview_result_reappears_on_cleared_form() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    let mut reproduced = false;
    for _attempt in 0..5 {
        set_amount(&mut h, "4321");
        // Step until the debounced preview job has been spawned, but not finished.
        let start = Instant::now();
        while h.state().jobs.running == 0 && start.elapsed() < Duration::from_secs(10) {
            h.step();
        }
        assert!(h.state().jobs.running > 0, "preview job never started");
        // User clears the amount while the preview is still rendering.
        set_amount(&mut h, "");
        assert!(h.state().editor.preview.pdf.is_none());
        let start = Instant::now();
        while h.state().jobs.running > 0 && start.elapsed() < Duration::from_secs(30) {
            h.step();
            std::thread::sleep(Duration::from_millis(10));
        }
        h.run_steps(10);
        let a = h.state();
        if a.editor.draft.amount_text.is_empty() && a.editor.preview.pdf.is_some() {
            eprintln!("stale={} -> old preview shown on an empty form", a.editor.preview.stale);
            reproduced = true;
            break;
        }
    }
    assert!(!reproduced, "a preview of the old amount is shown although the amount field is empty");
}

#[test]
fn bug_typed_date_is_ignored_when_clicking_generate_pdf_with_the_mouse() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    set_amount(&mut h, "100");
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Issue Date").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Issue Date").type_text("2026-12-15");
    h.run_steps(5);
    h.get_by_label("Generate PDF").click(); // real pointer click
    h.step();
    wait_until(&mut h, "generation", |a| !a.busy && a.last_result.is_some());
    let r = &h.state().service().store.invoices().unwrap()[0];
    assert_eq!(r.latest.snapshot.dates.issue_date.iso(), "2026-12-15", "mouse click: invoice was issued on {}", r.latest.snapshot.dates.issue_date);
}

fn generate_pdf(h: &mut Harness<'static, App>) {
    h.get_by_label("Generate PDF").click_accesskit();
    h.step();
    wait_until(h, "generation", |a| !a.busy && (a.last_result.is_some() || !matches!(a.modal, invoice_app::app::Modal::None)));
}

#[test]
fn bug_after_generating_the_form_jumps_to_the_next_month() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    let month = h.state().editor.draft.period;
    set_amount(&mut h, "100");
    generate_pdf(&mut h);
    assert!(h.state().last_result.is_some(), "generated");
    assert_eq!(h.state().editor.draft.period, month, "the form stays on the month just invoiced");
    // Pressing Generate again makes nothing: the month already has its invoice.
    set_amount(&mut h, "100");
    assert!(!h.state().editor.validation.as_ref().unwrap().can_generate());
    h.get_by_label("Generate PDF").click_accesskit();
    h.run_steps(5);
    assert_eq!(h.state().service().store.invoices().unwrap().iter().filter(|r| r.period() == month).count(), 1);
    // Only an explicit confirmation for this month allows a second one.
    h.get_by_label(&format!("Make another invoice for {month}")).click_accesskit();
    h.run_steps(3);
    assert!(h.state().editor.validation.as_ref().unwrap().can_generate());
}

#[test]
fn bug_replace_generates_what_the_form_shows_when_the_button_is_clicked() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    set_amount(&mut h, "100");
    let name = h.state().editor.validation.as_ref().unwrap().snapshot.as_ref().unwrap().filename.clone();
    std::fs::create_dir_all(&e.export).unwrap();
    std::fs::write(e.export.join(&name), b"user file").unwrap();
    generate_pdf(&mut h);
    assert!(matches!(h.state().modal, invoice_app::app::Modal::Conflict { .. }), "asks about the existing file");
    // The form changes behind the dialog (another month, another amount).
    let service = h.state().service();
    let asked = h.state().editor.draft.period;
    h.state_mut().editor.draft.set_amount_text("999");
    h.state_mut().editor.draft.period = asked.previous().previous().previous();
    h.state_mut().editor.revalidate(&service);
    h.get_by_label("Replace Existing File").click_accesskit();
    h.step();
    wait_until(&mut h, "generation", |a| !a.busy && a.last_result.is_some());
    let records = service.store.invoices().unwrap();
    let made = records.iter().max_by_key(|r| r.number).unwrap();
    assert_eq!(made.period(), asked, "the invoice the dialog asked about");
    assert_eq!(made.latest.totals.total.minor_units, 10_000);
}

#[test]
fn bug_replace_overwrites_the_pdf_of_another_invoice() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    let month = h.state().editor.draft.period;
    set_amount(&mut h, "100");
    generate_pdf(&mut h);
    let first = h.state().last_result.clone().unwrap();
    let original = std::fs::read(&first.exported_to).unwrap();
    set_amount(&mut h, "250");
    h.get_by_label(&format!("Make another invoice for {month}")).click_accesskit();
    h.run_steps(3);
    generate_pdf(&mut h);
    assert!(matches!(h.state().modal, invoice_app::app::Modal::Conflict { .. }));
    assert!(h.query_by_label("Replace Existing File").is_none(), "no Replace for another invoice's PDF");
    assert!(h.query_by_label_contains(&format!("PDF of invoice {}", first.number)).is_some());
    assert_eq!(std::fs::read(&first.exported_to).unwrap(), original);
}
