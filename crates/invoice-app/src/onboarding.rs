//! First run: import earlier invoices, confirm profiles and payment details, start invoicing.
//! Also hosts the import review shared with Invoice History.

use egui::RichText;
use invoice_core::dates::{BillingPeriod, CalendarDate};
use invoice_core::import::ImportedInvoice;
use invoice_core::model::*;
use invoice_core::money::parse_amount;
use invoice_core::templates;
use rust_decimal::Decimal;

use crate::app::App;
use crate::jobs::JobResult;
use crate::{theme, widgets};

/// One imported PDF under review. Extracted values are shown; nothing missing is invented.
pub struct Candidate {
    pub imported: ImportedInvoice,
    pub number: String,
    pub issue: String,
    pub due: String,
    pub start: String,
    pub end: String,
    pub amount: String,
    pub status: InvoiceStatus,
    pub include: bool,
    pub committed: Option<Result<i64, String>>,
}

impl Candidate {
    pub fn new(i: ImportedInvoice) -> Self {
        Candidate {
            number: i.number.map(|n| n.to_string()).unwrap_or_default(),
            issue: i.issue_date.map(|d| d.iso()).unwrap_or_default(),
            due: i.due_date.map(|d| d.iso()).unwrap_or_default(),
            start: i.service_period_start.map(|d| d.iso()).unwrap_or_default(),
            end: i.service_period_end.map(|d| d.iso()).unwrap_or_default(),
            amount: i.unit_price.map(|m| m.plain()).unwrap_or_default(),
            status: InvoiceStatus::Paid,
            include: true,
            committed: None,
            imported: i,
        }
    }

    /// The snapshot to store, or the reason it cannot be built yet.
    pub fn snapshot(&self, settings: &AppSettings, payment: &PaymentDetails) -> Result<InvoiceSnapshot, String> {
        let i = &self.imported;
        let number: i64 = self.number.trim().parse().map_err(|_| "Enter the invoice number.")?;
        let d = |s: &str, what: &str| CalendarDate::parse_iso(s.trim()).ok_or(format!("Enter the {what} as YYYY-MM-DD."));
        let (issue, due, start, end) = (d(&self.issue, "issue date")?, d(&self.due, "due date")?, d(&self.start, "service period start")?, d(&self.end, "service period end")?);
        let currency = i.currency.unwrap_or(settings.invoice.currency);
        let price = parse_amount(&self.amount, currency).map_err(|e| e.to_string())?.money;
        let quantity = i.quantity.unwrap_or(Decimal::ONE);
        let tax_rate = match (i.tax_amount, i.subtotal) {
            (Some(t), Some(s)) if t.is_positive() && s.is_positive() => (t.decimal() * Decimal::from(100) / s.decimal()).round_dp(4),
            _ => Decimal::ZERO,
        };
        let sender = i.sender.clone().ok_or("The sender could not be read from this PDF.")?;
        let mut recipient = i.recipient.clone().ok_or("The recipient could not be read from this PDF.")?;
        if let Some(existing) = settings.recipients.iter().find(|r| r.company_name == recipient.company_name) {
            recipient.id = existing.id;
            recipient.contact_name = existing.contact_name.clone();
        }
        if !i.missing_payment_fields.is_empty() {
            return Err("Some payment details could not be read from this PDF.".into());
        }
        let _ = payment;
        let mut s = InvoiceSnapshot {
            number,
            period: BillingPeriod::containing(start),
            dates: invoice_core::dates::InvoiceDates { issue_date: issue, due_date: due, service_period_start: start, service_period_end: end },
            currency,
            line_item: LineItem {
                title: i.product_title.clone().unwrap_or_else(|| settings.invoice.product_title.clone()),
                description: i.product_description.clone().unwrap_or_default(),
                quantity,
                unit_price: price,
            },
            tax_rate_percent: tax_rate,
            sender,
            recipient,
            payment: i.payment.clone(),
            email: settings.email.clone(),
            filename: String::new(),
            email_lines: Vec::new(),
        };
        s.filename = templates::filename(&settings.invoice.filename_template, &templates::values(&s, None, None)).map_err(|e| e.to_string())?;
        let totals = s.totals().map_err(|e| e.to_string())?;
        if let Some(t) = i.total {
            if t != totals.total {
                return Err(format!("The amounts do not add up: the PDF total is {}, the values give {}.", t.invoice(), totals.total.invoice()));
            }
        }
        Ok(s)
    }

    pub fn show(&mut self, ui: &mut egui::Ui, idx: usize, stored_payment: &StoredPayment) {
        let p = theme::palette(ui);
        let i = &self.imported;
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.include, "");
                ui.vertical(|ui| {
                    ui.label(RichText::new(&i.source_filename).strong().color(p.text));
                    ui.add_space(-6.0);
                    let summary = format!(
                        "Invoice {} · {} · {}",
                        i.number.map(|n| n.to_string()).unwrap_or("?".into()),
                        i.period().map(|p| p.to_string()).unwrap_or("period ?".into()),
                        i.total.map(|m| m.invoice()).unwrap_or("total ?".into())
                    );
                    ui.label(RichText::new(summary).size(12.5).color(p.secondary));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match &self.committed {
                    Some(Ok(n)) => widgets::badge(ui, &format!("Imported #{n}"), p.success, p.success_soft),
                    Some(Err(_)) => widgets::badge(ui, "Not imported", p.danger, p.danger_soft),
                    None if i.missing_fields().is_empty() => widgets::badge(ui, "All fields found", p.success, p.success_soft),
                    None => widgets::badge(ui, "Needs input", p.warning, p.warning_soft),
                });
            });
            let missing = i.missing_fields();
            if !missing.is_empty() {
                widgets::callout(ui, widgets::Tone::Warning, &format!("Not found in the PDF — fill in below or untick the file: {}", missing.join(", ")));
            }
            if stored_payment.is_confirmed() && i.missing_payment_fields.is_empty() && i.payment != stored_payment.details {
                let changed: Vec<&str> = i.payment.changed_fields(&stored_payment.details).iter().map(|f| f.title()).collect();
                widgets::callout(ui, widgets::Tone::Warning, &format!("Payment details in this PDF differ from yours ({}). They stay in this record only; your settings are not changed.", changed.join(", ")));
            }
            egui::CollapsingHeader::new(RichText::new("Extracted values").size(13.0).color(p.secondary)).id_salt(("cand", idx)).default_open(!missing.is_empty()).show(ui, |ui| {
                ui.columns(3, |c| {
                    widgets::text_field(&mut c[0], "Invoice Number", &mut self.number);
                    widgets::text_field(&mut c[1], "Amount", &mut self.amount);
                    c[2].label(RichText::new("Status").size(12.5).color(p.secondary));
                    egui::ComboBox::from_id_salt(("status", idx)).width(c[2].available_width()).selected_text(self.status.title()).show_ui(&mut c[2], |ui| {
                        for s in [InvoiceStatus::Generated, InvoiceStatus::Sent, InvoiceStatus::Paid, InvoiceStatus::Archived] {
                            ui.selectable_value(&mut self.status, s, s.title());
                        }
                    });
                });
                ui.columns(4, |c| {
                    widgets::text_field(&mut c[0], "Issued on", &mut self.issue);
                    widgets::text_field(&mut c[1], "Due by", &mut self.due);
                    widgets::text_field(&mut c[2], "Service from", &mut self.start);
                    widgets::text_field(&mut c[3], "Service to", &mut self.end);
                });
            });
            if let Some(Err(e)) = &self.committed {
                widgets::callout(ui, widgets::Tone::Danger, e);
            }
        });
    }
}

pub fn pick_and_import(app: &mut App) {
    let Some(files) = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).set_title("Import Invoices").pick_files() else { return };
    import_files(app, files);
}

pub fn import_files(app: &mut App, files: Vec<std::path::PathBuf>) {
    let service = app.service();
    app.jobs.spawn(&service, move |_| {
        JobResult::Imported(
            files
                .into_iter()
                .map(|f| {
                    let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let r = std::fs::read(&f).map_err(|e| e.to_string()).and_then(|d| invoice_core::import::import_pdf(d, &name).map_err(|e| e.to_string()));
                    (name, r)
                })
                .collect(),
        )
    });
}

pub fn dropped_pdfs(ctx: &egui::Context) -> Vec<std::path::PathBuf> {
    ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))).collect())
}

#[derive(Default)]
pub struct Onboarding {
    pub step: usize,
    pub candidates: Vec<Candidate>,
    pub errors: Vec<String>,
    pub sender: SenderProfile,
    pub recipient: RecipientProfile,
    pub payment: PaymentDetails,
    pub product_title: String,
    pub product_description: String,
    pub starting_number: String,
    pub payment_confirmed: bool,
    pub payment_conflict: bool,
    pub error: Option<String>,
}

impl Onboarding {
    pub fn add_imports(&mut self, items: Vec<(String, Result<ImportedInvoice, String>)>, settings: &AppSettings) {
        for (name, r) in items {
            match r {
                Ok(i) => {
                    if !self.candidates.iter().any(|c| c.imported.sha256 == i.sha256) {
                        self.candidates.push(Candidate::new(i));
                    }
                }
                Err(e) => self.errors.push(format!("{name}: {e}")),
            }
        }
        self.candidates.sort_by_key(|c| c.imported.number);
        self.prefill(settings);
    }

    /// Profiles from the newest import. Payment details only when every import agrees.
    fn prefill(&mut self, settings: &AppSettings) {
        let Some(latest) = self.candidates.iter().rev().find(|c| c.imported.sender.is_some()) else { return };
        let i = &latest.imported;
        self.sender = i.sender.clone().unwrap_or_default();
        let mut r = i.recipient.clone().unwrap_or_default();
        r.contact_name = self.recipient.contact_name.clone();
        self.recipient = r;
        self.product_title = i.product_title.clone().unwrap_or_else(|| settings.invoice.product_title.clone());
        self.product_description = i.product_description.clone().unwrap_or_default();
        let complete: Vec<&PaymentDetails> = self.candidates.iter().filter(|c| c.imported.missing_payment_fields.is_empty()).map(|c| &c.imported.payment).collect();
        let distinct = complete.iter().fold(Vec::<&PaymentDetails>::new(), |mut acc, p| {
            if !acc.contains(p) {
                acc.push(p);
            }
            acc
        });
        self.payment_conflict = distinct.len() > 1;
        self.payment = if distinct.len() == 1 { distinct[0].clone() } else { PaymentDetails::default() };
        self.payment_confirmed = false;
        let max = self.candidates.iter().filter_map(|c| c.imported.number).max();
        self.starting_number = max.map(|m| (m + 1).to_string()).unwrap_or_else(|| "1".into());
    }
}

fn stepper(ui: &mut egui::Ui, step: usize) {
    let p = theme::palette(ui);
    ui.horizontal(|ui| {
        for (i, label) in ["Import invoices", "Your details", "Payment details"].iter().enumerate() {
            let (fg, bg) = if i == step { (p.on_accent, p.accent) } else if i < step { (p.success, p.success_soft) } else { (p.secondary, p.hover) };
            egui::Frame::new().fill(bg).corner_radius(egui::CornerRadius::same(14)).inner_margin(egui::Margin::symmetric(12, 5)).show(ui, |ui| {
                let mark = if i < step { "✓".to_string() } else { (i + 1).to_string() };
                ui.label(RichText::new(format!("{mark}  {label}")).size(12.5).strong().color(fg));
            });
            if i < 2 {
                ui.label(RichText::new("—").color(p.border));
            }
        }
    });
}

fn drop_zone(ui: &mut egui::Ui, hovering: bool) -> bool {
    let p = theme::palette(ui);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 150.0), egui::Sense::hover());
    let fill = if hovering { p.accent_soft } else { p.card };
    ui.painter().rect_filled(rect, egui::CornerRadius::same(14), fill);
    let stroke = egui::Stroke::new(1.5, if hovering { p.accent } else { p.input_border });
    let r = rect.shrink(1.0);
    for (a, b) in [(r.left_top(), r.right_top()), (r.right_top(), r.right_bottom()), (r.right_bottom(), r.left_bottom()), (r.left_bottom(), r.left_top())] {
        ui.painter().add(egui::Shape::dashed_line(&[a, b], stroke, 6.0, 5.0));
    }
    let inner = egui::Rect::from_center_size(rect.center(), egui::vec2(360.0, 110.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Center)));
    child.add_space(10.0);
    child.label(RichText::new("Drop your earlier invoice PDFs here").size(16.0).strong().color(p.text));
    child.label(RichText::new("or").color(p.secondary));
    let clicked = widgets::primary_button(&mut child, "  Choose PDF Files…  ", true).clicked();
    clicked
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let dropped = dropped_pdfs(ui.ctx());
    if !dropped.is_empty() {
        import_files(app, dropped);
    }
    let hovering = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
    let settings = app.cached_settings.clone();
    let importing = app.jobs.running > 0;
    let (mut finish, mut skip, mut pick) = (false, false, false);
    {
        let Some(o) = app.onboarding.as_mut() else { return };
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let width = ui.available_width().min(780.0);
            let pad = ((ui.available_width() - width) / 2.0).max(0.0);
            ui.horizontal(|ui| {
                ui.add_space(pad);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 12.0;
                    ui.add_space(28.0);
                    widgets::page_title(ui, "Welcome to Invoice Generator", Some("Three short steps, then every month is just the amount. Nothing leaves this computer."));
                    stepper(ui, o.step);
                    ui.add_space(4.0);
                    match o.step {
                        0 => {
                            if drop_zone(ui, hovering) {
                                pick = true;
                            }
                            if importing {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    widgets::secondary(ui, "Reading the PDFs…");
                                });
                            }
                            for e in &o.errors {
                                widgets::callout(ui, widgets::Tone::Danger, e);
                            }
                            let stored = StoredPayment::default();
                            for (i, c) in o.candidates.iter_mut().enumerate() {
                                c.show(ui, i, &stored);
                            }
                            ui.horizontal(|ui| {
                                let label = if o.candidates.is_empty() { "Continue without importing" } else { "Continue" };
                                if widgets::primary_button(ui, &format!("  {label}  "), true).clicked() {
                                    o.step = 1;
                                }
                                if widgets::link_button(ui, "Skip setup — I'll use Settings").clicked() {
                                    skip = true;
                                }
                            });
                        }
                        1 => {
                            widgets::card(ui, |ui| {
                                widgets::card_title(ui, "You", Some("Printed in the header and the From block."));
                                widgets::text_field(ui, "Your name", &mut o.sender.full_name);
                                widgets::text_field(ui, "Address", &mut o.sender.address);
                                widgets::two_columns(
                                    ui,
                                    |ui| {
                                        widgets::text_field(ui, "Country", &mut o.sender.country);
                                    },
                                    |ui| {
                                        widgets::text_field(ui, "Phone", &mut o.sender.phone);
                                    },
                                );
                                widgets::text_field(ui, "Email", &mut o.sender.email);
                            });
                            widgets::card(ui, |ui| {
                                widgets::card_title(ui, "Client", Some("Printed in the To block; the email goes to this address."));
                                widgets::text_field(ui, "Client company", &mut o.recipient.company_name);
                                widgets::text_field(ui, "Client address", &mut o.recipient.address);
                                widgets::two_columns(
                                    ui,
                                    |ui| {
                                        widgets::text_field(ui, "Client country", &mut o.recipient.country);
                                    },
                                    |ui| {
                                        widgets::text_field(ui, "Client email (invoice and recipient)", &mut o.recipient.email);
                                    },
                                );
                                widgets::text_field_with(ui, "Contact name (greeting)", &mut o.recipient.contact_name, "e.g. Jordan — used in “Hi …,”", false);
                            });
                            widgets::card(ui, |ui| {
                                widgets::card_title(ui, "Invoice", None);
                                widgets::text_field(ui, "Product title", &mut o.product_title);
                                widgets::text_field(ui, "Product description", &mut o.product_description);
                                widgets::text_field(ui, "Next invoice number", &mut o.starting_number);
                            });
                            ui.horizontal(|ui| {
                                if widgets::secondary_button(ui, "  Back  ", true).clicked() {
                                    o.step = 0;
                                }
                                let ok = !o.sender.full_name.trim().is_empty() && !o.recipient.company_name.trim().is_empty();
                                if widgets::primary_button(ui, "  Continue  ", ok).clicked() {
                                    o.step = 2;
                                }
                                if !ok {
                                    widgets::secondary(ui, "Your name and the client company are required.");
                                }
                            });
                        }
                        _ => {
                            if o.payment_conflict {
                                widgets::callout(ui, widgets::Tone::Danger, "The imported invoices contain DIFFERENT payment details. Nothing was chosen for you — enter the correct details.");
                            }
                            widgets::card(ui, |ui| {
                                widgets::card_title(ui, "Payment details", Some("Printed on every invoice exactly as written here. Check every character."));
                                for f in PaymentField::ALL {
                                    if widgets::text_field_with(ui, f.title(), o.payment.get_mut(f), "", true).changed() {
                                        o.payment_confirmed = false;
                                    }
                                }
                                let any = PaymentField::ALL.iter().any(|f| !o.payment.get(*f).is_empty());
                                for issue in validate_payment(&o.payment) {
                                    if !any && matches!(issue, PaymentIssue::Missing(_)) {
                                        continue;
                                    }
                                    let tone = if issue.is_blocking() { widgets::Tone::Danger } else { widgets::Tone::Warning };
                                    widgets::callout(ui, tone, &issue.message());
                                }
                                ui.add_space(4.0);
                                ui.checkbox(&mut o.payment_confirmed, "I have checked every payment detail and they are correct");
                            });
                            if let Some(e) = &o.error {
                                widgets::callout(ui, widgets::Tone::Danger, e);
                            }
                            ui.horizontal(|ui| {
                                if widgets::secondary_button(ui, "  Back  ", true).clicked() {
                                    o.step = 1;
                                }
                                let blocking = validate_payment(&o.payment).iter().any(|i| i.is_blocking());
                                if widgets::primary_button(ui, "  Confirm and Start  ", o.payment_confirmed && !blocking && !o.sender.full_name.trim().is_empty()).clicked() {
                                    finish = true;
                                }
                            });
                        }
                    }
                    ui.add_space(28.0);
                });
            });
        });
    }
    if pick {
        pick_and_import(app);
    }
    if skip {
        let mut s = settings.clone();
        s.onboarding_completed = true;
        let _ = app.service().store.save_settings(&s);
        app.onboarding = None;
        app.reload_settings();
        app.screen = crate::app::Screen::Settings;
    }
    if finish {
        complete(app, settings);
    }
}

fn complete(app: &mut App, mut settings: AppSettings) {
    let service = app.service();
    let Some(o) = app.onboarding.as_mut() else { return };
    let start: i64 = match o.starting_number.trim().parse() {
        Ok(n) if n >= 1 => n,
        _ => {
            o.error = Some("Enter the next invoice number.".into());
            return;
        }
    };
    settings.sender = o.sender.clone();
    settings.sender.legal_name = o.sender.full_name.clone();
    let mut recipient = o.recipient.clone();
    if let Some(existing) = settings.recipients.iter().find(|r| r.company_name == recipient.company_name) {
        recipient.id = existing.id;
    }
    settings.recipients.retain(|r| r.id != recipient.id);
    settings.recipients.insert(0, recipient.clone());
    settings.default_recipient_id = Some(recipient.id);
    settings.invoice.product_title = o.product_title.clone();
    settings.invoice.product_description = o.product_description.clone();
    settings.invoice.starting_invoice_number = start;
    settings.email.recipient_email = recipient.email.clone();
    if let Err(e) = service.store.save_settings(&settings).and_then(|_| service.store.confirm_payment(&o.payment, invoice_core::store::now_unix()).map(|_| ())) {
        o.error = Some(e.to_string());
        return;
    }
    let payment = o.payment.clone();
    let mut failed = false;
    for c in o.candidates.iter_mut().filter(|c| c.include && !matches!(c.committed, Some(Ok(_)))) {
        let r = c
            .snapshot(&settings, &payment)
            .and_then(|s| service.commit_import(&c.imported.pdf_data, &c.imported.source_filename, &s, c.status).map_err(|e| e.to_string()));
        failed |= r.is_err();
        c.committed = Some(r.map(|rec| rec.number));
    }
    if failed {
        o.error = Some("Some invoices could not be imported (see above). Fix or untick them, then confirm again.".into());
        return;
    }
    settings.onboarding_completed = true;
    let _ = service.store.save_settings(&settings);
    app.onboarding = None;
    app.reload_settings();
    let next = service.suggested_next_period().ok();
    app.editor.reset(&service, next);
    app.history.dirty = true;
    app.notify("Setup complete. The next invoice is ready — enter the amount.");
}
