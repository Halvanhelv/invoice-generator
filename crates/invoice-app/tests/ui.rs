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

#[test]
fn scenario_a_onboarding_imports_history_and_proposes_december_39() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    let app = h.state();
    assert!(app.onboarding.is_none());
    let service = app.service();
    let records = service.store.invoices().unwrap();
    assert_eq!(records.iter().map(|r| r.number).collect::<Vec<_>>(), vec![38, 37]);
    assert_eq!(service.store.load_payment().unwrap().details.iban, "GB82WEST12345698765432");
    assert!(service.store.load_payment().unwrap().is_confirmed());
    assert_eq!(app.editor.draft.period, BillingPeriod::new(2026, 12).unwrap());
    assert_eq!(app.editor.validation.as_ref().unwrap().snapshot.as_ref().map(|s| s.number), None, "no amount yet");
    assert_eq!(service.suggested_number().unwrap(), 39);
    assert_eq!(service.store.load_settings().unwrap().recipients[0].contact_name, "Jordan");
}

#[test]
fn scenarios_b_and_c_amount_generate_and_email() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    type_into(&mut h, "Amount", "3 456,6");
    h.run_steps(3);
    assert!(h.query_by_label_contains("= $ 3,456.60").is_some(), "interpreted amount is shown");
    let snap = h.state().editor.validation.as_ref().unwrap().snapshot.clone().unwrap();
    assert_eq!(snap.number, 39);
    assert_eq!(snap.dates.service_period_string(), "12/1/2026-12/31/2026");
    assert_eq!(snap.dates.due_date.iso(), "2027-01-01");
    assert_eq!(snap.filename, "Sample Invoice December 2026.pdf");
    // The live preview is the real PDF from the same generator.
    wait_until(&mut h, "preview", |a| a.editor.preview.pdf.is_some());
    let preview_text = invoice_core::pdf::reader::extract_text(h.state().editor.preview.pdf.as_ref().unwrap()).unwrap().pages[0].full_text();
    assert_eq!(preview_text.matches("$ 3,456.60").count(), 4);
    assert_eq!(h.state().service().store.invoices().unwrap().len(), 2, "preview creates no record");

    h.get_by_label("  Generate & Create Email  ").click_accesskit();
    h.step();
    wait_until(&mut h, "generation and email", |a| !a.busy && a.last_result.as_ref().is_some_and(|r| r.email_note.is_some()));
    let service = h.state().service();
    let records = service.store.invoices().unwrap();
    assert_eq!(records[0].number, 39);
    assert_eq!(records[0].status, InvoiceStatus::EmailPrepared);
    let exported = e.export.join("Sample Invoice December 2026.pdf");
    assert!(exported.exists());
    let mail = std::fs::read_to_string(e.data.join("mock-email.log")).unwrap();
    assert!(mail.contains("billing@example.com") && mail.contains("Invoice — December 2026 — Alex Sample") && mail.contains("Sample Invoice December 2026.pdf"), "{mail}");
    assert_eq!(mail.lines().count(), 1, "exactly one draft, never sent");
}

#[test]
fn invalid_amount_blocks_generation_and_keeps_number() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    type_into(&mut h, "Amount", "12a");
    h.run_steps(3);
    assert!(h.query_by_label_contains("invalid characters").is_some());
    assert!(h.get_by_label("  Generate & Create Email  ").accesskit_node().is_disabled());
    assert!(h.get_by_label("Generate PDF").accesskit_node().is_disabled());
    assert_eq!(h.state().service().suggested_number().unwrap(), 39);
}

#[test]
fn ambiguous_amount_needs_explicit_confirmation() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    type_into(&mut h, "Amount", "3,456");
    h.run_steps(3);
    assert!(h.get_by_label("Generate PDF").accesskit_node().is_disabled());
    h.get_by_label("Yes, the amount is $ 3,456.00").click_accesskit();
    h.run_steps(3);
    assert!(!h.get_by_label("Generate PDF").accesskit_node().is_disabled());
}

#[test]
fn scenario_e_payment_change_requires_review_and_confirmation() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    h.state_mut().screen = Screen::Settings;
    h.run_steps(2);
    h.get_by_label("Payment Details").click_accesskit();
    h.run_steps(2);
    h.get_by_label("Edit Payment Details…").click_accesskit();
    h.run_steps(2);
    // Replace the field's content (typing appends to the existing value).
    h.state_mut().settings.payment_edit.as_mut().unwrap().iban = "DE89370400440532013000".into();
    h.run_steps(2);
    h.get_by_label("Review Changes…").click_accesskit();
    h.run_steps(2);
    assert!(h.query_by_label("GB82WEST12345698765432").is_some() && h.query_by_label("DE89370400440532013000").is_some(), "old and new values shown");
    assert!(h.get_by_label("Confirm and Save").accesskit_node().is_disabled());
    h.get_by_label("I have checked every character of the new payment details").click_accesskit();
    h.run_steps(2);
    h.get_by_label("Confirm and Save").click_accesskit();
    h.run_steps(2);
    let service = h.state().service();
    assert_eq!(service.store.load_payment().unwrap().details.iban, "DE89370400440532013000");
    assert!(h.query_by_label_contains("Beneficiary’s IBAN: “GB82WEST12345698765432” → “DE89370400440532013000”").is_some());
    // Old invoices keep their original details.
    for r in service.store.invoices().unwrap() {
        assert_eq!(r.latest.snapshot.payment.iban, "GB82WEST12345698765432");
    }
}

#[test]
fn history_lists_filters_and_marks_paid() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    h.get_by_label_contains("Invoice History").click_accesskit();
    h.run_steps(3);
    assert!(h.query_by_label("37").is_some() && h.query_by_label("38").is_some());
    type_into(&mut h, "Search History", "November");
    h.run_steps(3);
    assert!(h.query_by_label("37").is_none() && h.query_by_label("38").is_some());
    h.get_by_label("38").click_accesskit();
    h.run_steps(2);
    h.get_by_label("Mark as Sent").click_accesskit();
    h.run_steps(3);
    let service = h.state().service();
    let r = service.store.invoices().unwrap().into_iter().find(|r| r.number == 38).unwrap();
    assert_eq!(r.status, InvoiceStatus::Sent);
}

// ------------------------------------------------------------------ layout checks

type Boxes = Vec<(String, egui::accesskit::Rect)>;

fn intersect(a: egui::accesskit::Rect, b: egui::accesskit::Rect) -> egui::accesskit::Rect {
    egui::accesskit::Rect { x0: a.x0.max(b.x0), y0: a.y0.max(b.y0), x1: a.x1.min(b.x1), y1: a.y1.min(b.y1) }
}

/// Visible text-bearing widgets. Widgets scrolled out of their scroll area are clipped away, and
/// floating notifications (toasts) are skipped.
fn collect(node: &egui_kittest::Node<'_>, clip: egui::accesskit::Rect, out: &mut Boxes) {
    let n = node.accesskit_node();
    if n.is_hidden() {
        return;
    }
    let mut clip = clip;
    if n.clips_children() {
        if let Some(b) = n.bounding_box() {
            clip = intersect(clip, b);
        }
    }
    use egui::accesskit::Role::*;
    let text = n.label().or_else(|| n.value()).unwrap_or_default();
    if matches!(n.role(), Label | Button | TextInput | MultilineTextInput | ComboBox | CheckBox | Link | Heading | Image) && !text.trim().is_empty() && !text.starts_with("Setup complete") {
        if let Some(b) = n.bounding_box() {
            let v = intersect(b, clip);
            // Only fully visible widgets are judged; partly scrolled ones are clipped by design.
            if v.width() > 0.5 && v.height() > 0.5 && (v.width() - b.width()).abs() < 1.0 && (v.height() - b.height()).abs() < 1.0 {
                out.push((format!("{:?} “{}”", n.role(), text.chars().take(40).collect::<String>()), b));
            }
        }
    }
    for c in node.children() {
        collect(&c, clip, out);
    }
}

/// Every visible text-bearing widget lies inside the window and no two of them overlap.
fn assert_clean_layout(h: &Harness<'static, App>, what: &str, size: (f64, f64)) {
    let mut boxes = Boxes::new();
    collect(&h.root(), egui::accesskit::Rect { x0: 0.0, y0: 0.0, x1: size.0, y1: size.1 }, &mut boxes);
    // An open dialog covers the screen behind it (it comes last in the tree): judge only the dialog.
    if let Some(i) = boxes.iter().position(|(n, _)| n.contains("Email preview — Invoice") || n.contains("The email could not be prepared") || n.contains("A file with this name already exists")) {
        boxes.drain(..i);
    }
    // Fixed bottom bars (New Invoice actions, Settings save): content scrolled below their top edge
    // is clipped by its scroll area (egui does not report that clip to accessibility).
    let bars: [(&str, f64, &[&str]); 2] = [
        ("“TOTAL”", 14.0, &["“TOTAL”", "“INVOICE ", "Generate & Create Email", "Generate & Preview Email", "“Generate PDF”", "“—”", "“$ ", "Invoice December", "Invoice November"]),
        ("“  Save  ”", 12.0, &["“  Save  ”", "“Revert”", "“Unsaved changes”", "“Saved."]),
    ];
    for (anchor, pad, members) in bars {
        if let Some(top) = boxes.iter().find(|(n, _)| n.contains(anchor)).map(|(_, b)| b.y0 - pad) {
            boxes.retain(|(n, b)| if members.iter().any(|k| n.contains(k)) { b.y0 >= top } else { b.y1 <= top });
        }
    }
    let mut problems = Vec::new();
    for (name, b) in &boxes {
        if b.x1 > size.0 + 1.0 || b.y1 > size.1 + 1.0 || b.x0 < -1.0 || b.y0 < -1.0 {
            problems.push(format!("{name} outside the window: {b:?}"));
        }
    }
    for i in 0..boxes.len() {
        for j in i + 1..boxes.len() {
            let (a, b) = (&boxes[i].1, &boxes[j].1);
            let ix = a.x1.min(b.x1) - a.x0.max(b.x0);
            let iy = a.y1.min(b.y1) - a.y0.max(b.y0);
            let contains = |p: &egui::accesskit::Rect, q: &egui::accesskit::Rect| p.x0 <= q.x0 + 0.5 && p.y0 <= q.y0 + 0.5 && p.x1 >= q.x1 - 0.5 && p.y1 >= q.y1 - 0.5;
            if ix > 1.5 && iy > 1.5 && !contains(a, b) && !contains(b, a) {
                problems.push(format!("{} overlaps {}", boxes[i].0, boxes[j].0));
            }
        }
    }
    assert!(problems.is_empty(), "layout problems on {what} at {size:?}:\n{}", problems.join("\n"));
}

#[test]
fn layout_has_no_overlaps_or_overflow_on_any_screen() {
    for (w, hgt) in [(1100.0, 700.0), (1280.0, 820.0), (1600.0, 1000.0)] {
        let e = env();
        let service = invoice_app::build_service(e.data.clone(), true);
        let data = e.data.clone();
        let (_tx, rx) = std::sync::mpsc::channel();
        std::mem::forget(_tx);
        let mut h = Harness::builder().with_size([w as f32, hgt as f32]).with_max_steps(64).build_eframe(move |cc| App::new(cc.egui_ctx.clone(), service, data, rx));
        assert_clean_layout(&h, "onboarding step 1 (empty)", (w, hgt));
        onboard(&mut h, &e);
        h.run_steps(3);
        assert_clean_layout(&h, "new invoice (empty)", (w, hgt));
        type_into(&mut h, "Amount", "3 456,6");
        wait_until(&mut h, "preview", |a| a.editor.preview.pdf.is_some());
        assert_clean_layout(&h, "new invoice (filled)", (w, hgt));
        h.state_mut().editor.draft.email_lines = vec![("Software development".into(), "2682".into()), ("Subscription".into(), "774.60".into())];
        h.run_steps(4);
        assert_clean_layout(&h, "new invoice (breakdown)", (w, hgt));
        h.state_mut().screen = Screen::History;
        h.run_steps(3);
        assert_clean_layout(&h, "history", (w, hgt));
        let id = h.state().history.records[0].id;
        h.state_mut().history.selected = Some(id);
        h.run_steps(3);
        assert_clean_layout(&h, "history with details", (w, hgt));
        h.state_mut().start_email_preview(id);
        wait_until(&mut h, "email preview", |a| matches!(a.modal, invoice_app::app::Modal::EmailPreview { .. }));
        h.run_steps(3);
        assert_clean_layout(&h, "email preview dialog", (w, hgt));
        h.state_mut().modal = invoice_app::app::Modal::None;
        h.run_steps(2);
        h.state_mut().screen = Screen::Settings;
        for tab in [
            invoice_app::settings::Tab::General,
            invoice_app::settings::Tab::Sender,
            invoice_app::settings::Tab::Recipients,
            invoice_app::settings::Tab::Payment,
            invoice_app::settings::Tab::Invoice,
            invoice_app::settings::Tab::Email,
            invoice_app::settings::Tab::Data,
        ] {
            h.state_mut().settings.tab = Some(tab);
            h.run_steps(3);
            assert_clean_layout(&h, "settings tab", (w, hgt));
        }
        h.state_mut().settings.tab = Some(invoice_app::settings::Tab::Email);
        h.state_mut().settings.working.as_mut().unwrap().email.preferred_client = invoice_core::model::EmailClientKind::Smtp;
        h.run_steps(4);
        assert_clean_layout(&h, "settings smtp", (w, hgt));
    }
}

#[test]
fn email_breakdown_sets_the_invoice_amount_and_is_saved() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    for _ in 0..3 {
        h.get_by_label("+ Add line").click_accesskit();
        h.run_steps(2);
    }
    for (i, (name, amount)) in [("Software development", "2 682"), ("Subscription", "20"), ("English lessons", "754,60")].iter().enumerate() {
        type_into(&mut h, &format!("Breakdown name {}", i + 1), name);
        type_into(&mut h, &format!("Breakdown amount {}", i + 1), amount);
    }
    h.run_steps(3);
    assert_eq!(h.state().editor.draft.amount_text, "3,456.60", "amount follows the breakdown");
    assert!(h.query_by_label_contains("Total in email: $ 3,456.60").is_some());
    assert!(h.query_by_label_contains("Calculated from the email breakdown").is_some());
    assert!(h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Amount").accesskit_node().is_disabled());
    h.state_mut().screen = Screen::NewInvoice;
    h.get_by_label("  Generate & Create Email  ").click_accesskit();
    h.step();
    wait_until(&mut h, "generation and email", |a| !a.busy && a.last_result.as_ref().is_some_and(|r| r.email_note.is_some()));
    let r = &h.state().service().store.invoices().unwrap()[0];
    assert_eq!(r.total().invoice(), "$ 3,456.60");
    assert_eq!(r.latest.snapshot.email_lines.len(), 3);
    assert_eq!(invoice_core::templates::breakdown(&r.latest.snapshot).lines().last(), Some("Total: $3,456.60"));
}

#[test]
fn send_from_lists_mail_accounts_and_warns_about_missing_outgoing_server() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    h.state_mut().screen = Screen::Settings;
    h.state_mut().settings.tab = Some(invoice_app::settings::Tab::Email);
    h.run_steps(3);
    if !cfg!(target_os = "macos") {
        return;
    }
    wait_until(&mut h, "mail accounts", |a| matches!(a.settings.sender_accounts, Some(Ok(_))));
    h.run_steps(2);
    assert!(h.query_by_label_contains("Mail decides which account").is_some());
    h.state_mut().settings.working.as_mut().unwrap().email.preferred_sender_account = "Test Sender <no-smtp@example.com>".into();
    h.run_steps(3);
    assert!(h.query_by_label_contains("no outgoing server selected").is_some());
    // A long address must not widen the form.
    h.state_mut().settings.working.as_mut().unwrap().email.preferred_sender_account = format!("Test Sender <{}@example.com>", "very-long-address".repeat(4));
    h.run_steps(3);
    assert_clean_layout(&h, "send from (long address)", (1400.0, 900.0));
    h.state_mut().settings.working.as_mut().unwrap().email.preferred_sender_account = "Test Sender <sender@example.com>".into();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Sends through smtp.example.com:465").is_some());
    assert_clean_layout(&h, "send from", (1400.0, 900.0));
}

#[test]
fn smtp_shows_the_email_and_sends_only_on_send() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    // Choose SMTP with the defaults (Gmail) and save a password.
    let mut s = h.state().cached_settings.clone();
    s.email.preferred_client = invoice_core::model::EmailClientKind::Smtp;
    s.email.smtp.username = "alex@example.com".into();
    h.state().service().store.save_settings(&s).unwrap();
    h.state().service().save_smtp_password(&s.email.smtp, "abcd efgh ijkl mnop").unwrap();
    h.state_mut().reload_settings();
    h.run_steps(2);
    type_into(&mut h, "Amount", "3 456,6");
    wait_until(&mut h, "valid form", |a| a.editor.validation.as_ref().is_some_and(|v| v.can_preview()));
    // Live email tab.
    h.state_mut().editor.show_email = true;
    h.run_steps(3);
    assert!(h.query_by_label_contains("through smtp.gmail.com:465").is_some());
    assert!(h.query_by_label_contains("alex@example.com").is_some());
    h.state_mut().editor.show_email = false;
    h.get_by_label("  Generate & Preview Email  ").click_accesskit();
    h.step();
    wait_until(&mut h, "preview", |a| matches!(a.modal, invoice_app::app::Modal::EmailPreview { .. }));
    h.run_steps(2);
    let log = e.data.join("mock-email.log");
    assert!(!log.exists() || !std::fs::read_to_string(&log).unwrap().contains("smtp-send"), "nothing sent before Send");
    assert!(h.query_by_label_contains("Email preview — Invoice").is_some());
    assert_clean_layout(&h, "email preview", (1400.0, 900.0));
    h.get_by_label_contains("Send to ").click_accesskit();
    h.step();
    wait_until(&mut h, "sent", |a| !a.busy && matches!(a.modal, invoice_app::app::Modal::None));
    let text = std::fs::read_to_string(&log).unwrap();
    assert_eq!(text.matches("smtp-send").count(), 1, "{text}");
    assert!(!text.contains("abcd"), "password never logged");
    let r = &h.state().service().store.invoices().unwrap()[0];
    assert_eq!(r.status, invoice_core::model::InvoiceStatus::Sent);
}

#[test]
fn without_a_mail_app_gmail_in_the_browser_is_one_click_away() {
    let e = env();
    // This computer has no mail app set up.
    std::fs::create_dir_all(&e.data).unwrap();
    std::fs::write(e.data.join("mock-no-mail-app"), b"").unwrap();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    type_into(&mut h, "Amount", "3 456,6");
    wait_until(&mut h, "valid form", |a| a.editor.validation.as_ref().is_some_and(|v| v.can_preview()));
    h.get_by_label("  Generate & Create Email  ").click_accesskit();
    h.step();
    wait_until(&mut h, "email failure", |a| matches!(a.modal, invoice_app::app::Modal::EmailFailed { .. }));
    h.run_steps(2);
    assert!(h.query_by_label_contains("has no email account set up").is_some());
    assert!(h.query_by_label_contains("Use Gmail in your browser instead?").is_some());
    assert_clean_layout(&h, "no mail app", (1400.0, 900.0));
    h.get_by_label("Always Use Gmail in the Browser").click_accesskit();
    h.step();
    wait_until(&mut h, "gmail draft", |a| !a.busy && matches!(a.modal, invoice_app::app::Modal::None));
    let log = std::fs::read_to_string(e.data.join("mock-email.log")).unwrap();
    assert!(log.contains("client=GmailWeb"), "{log}");
    // The "PDF is on the clipboard" hint appears above all windows.
    assert!(h.state().clipboard_hint.as_ref().is_some_and(|(name, _)| name.ends_with(".pdf")));
    h.run_steps(2);
    assert!(h.query_by_label_contains("The invoice PDF is on the clipboard").is_some());
    h.get_by_label("Close this notice").click_accesskit();
    h.run_steps(3);
    assert!(h.state().clipboard_hint.is_none(), "the × closes the hint");
    assert_eq!(h.state().cached_settings.email.preferred_client, invoice_core::model::EmailClientKind::GmailWeb, "choice remembered");
    assert_eq!(h.state().service().store.load_settings().unwrap().email.preferred_client, invoice_core::model::EmailClientKind::GmailWeb);
}

#[test]
fn update_card_states_have_a_clean_layout() {
    use invoice_app::updates::State;
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    h.state_mut().screen = Screen::Settings;
    h.state_mut().settings.tab = Some(invoice_app::settings::Tab::General);
    h.run_steps(3);
    assert!(h.query_by_label_contains("Updates are off in test mode").is_some(), "tests never reach the network");
    // Render every state without any network call.
    h.state_mut().updates.enabled = true;
    let release = || fastframe_update::Release { version: "9.9.9".into(), url: "https://example.com/r".into(), published_at: None };
    let states: Vec<(&str, Box<dyn Fn() -> State>)> = vec![
        ("idle", Box::new(|| State::Idle)),
        ("checking", Box::new(|| State::Checking)),
        ("up to date", Box::new(|| State::UpToDate)),
        ("available", Box::new(move || State::Available { release: release(), blocked: None })),
        ("blocked", Box::new(move || State::Available { release: release(), blocked: Some("installed by Homebrew".into()) })),
        ("downloading", Box::new(|| State::Downloading { version: "9.9.9".into(), received: 512, total: 1024 })),
        ("ready", Box::new(|| State::Ready { version: "9.9.9".into(), prepared: None })),
        ("failed", Box::new(|| State::Failed("network unreachable".into()))),
    ];
    for (name, make) in states {
        h.state_mut().updates.state = make();
        h.run_steps(3);
        assert_clean_layout(&h, &format!("updates: {name}"), (1400.0, 900.0));
    }
    // A newer version is also offered from the sidebar.
    h.state_mut().updates.state = State::Available { release: fastframe_update::Release { version: "9.9.9".into(), url: String::new(), published_at: None }, blocked: None };
    h.run_steps(2);
    assert!(h.query_by_label("Update to 9.9.9").is_some());
}

#[test]
fn preview_is_cleared_without_an_amount_and_the_banner_names_the_problem() {
    let e = env();
    let mut h = harness(&e);
    onboard(&mut h, &e);
    type_into(&mut h, "Amount", "9999");
    wait_until(&mut h, "preview", |a| a.editor.preview.pdf.is_some());
    // Cleared amount: no stale invoice on screen.
    set_amount(&mut h, "");
    h.run_steps(4);
    assert!(h.state().editor.preview.pdf.is_none(), "an empty amount shows no earlier invoice");
    assert!(h.query_by_label_contains("The preview shows the last valid version").is_none());
    assert!(h.query_by_label_contains("The preview appears here as soon as the amount is valid").is_some());
    // An invalid amount keeps the last valid preview and says why it is stale.
    set_amount(&mut h, "9999");
    wait_until(&mut h, "preview again", |a| a.editor.preview.pdf.is_some());
    set_amount(&mut h, "abc");
    h.run_steps(4);
    assert!(h.state().editor.preview.stale);
    assert!(h.query_by_label_contains("To update it:").is_some());
    assert!(h.query_by_label_contains("highlighted fields").is_none());
}

fn set_amount(h: &mut Harness<'static, App>, text: &str) {
    let service = h.state().service();
    h.state_mut().editor.draft.set_amount_text(text);
    h.state_mut().editor.revalidate(&service);
    h.run_steps(2);
}

#[test]
fn month_notices_and_the_conflict_dialog_have_a_clean_layout() {
    let (w, hgt) = (1100.0, 700.0);
    let e = env();
    let service = invoice_app::build_service(e.data.clone(), true);
    let data = e.data.clone();
    let (_tx, rx) = std::sync::mpsc::channel();
    std::mem::forget(_tx);
    let mut h = Harness::builder().with_size([w as f32, hgt as f32]).with_max_steps(64).build_eframe(move |cc| App::new(cc.egui_ctx.clone(), service, data, rx));
    onboard(&mut h, &e);
    let month = h.state().editor.draft.period;
    set_amount(&mut h, "100");
    h.get_by_label("Generate PDF").click_accesskit();
    h.step();
    wait_until(&mut h, "generation", |a| !a.busy && a.last_result.is_some());
    set_amount(&mut h, "100");
    assert!(h.query_by_label(&format!("Make another invoice for {month}")).is_some());
    assert_clean_layout(&h, "already invoiced notice", (w, hgt));

    h.get_by_label(&format!("Make another invoice for {month}")).click_accesskit();
    h.run_steps(3);
    h.get_by_label("Generate PDF").click_accesskit();
    h.step();
    wait_until(&mut h, "conflict", |a| !a.busy && matches!(a.modal, invoice_app::app::Modal::Conflict { .. }));
    assert_clean_layout(&h, "conflict dialog for another invoice's file", (w, hgt));
    h.state_mut().modal = invoice_app::app::Modal::None;
    h.run_steps(2);

    let service = h.state().service();
    let today = h.state().editor.draft.dates.issue_date;
    h.state_mut().editor.draft.set_period(month.next().next(), today);
    h.state_mut().editor.revalidate(&service);
    h.run_steps(3);
    assert!(h.query_by_label(&format!("Invoice {} in advance", month.next().next())).is_some());
    assert_clean_layout(&h, "future month notice", (w, hgt));
}
