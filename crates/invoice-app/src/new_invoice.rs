//! New Invoice: editor on the left, live PDF preview on the right, actions at the bottom.

use std::path::PathBuf;
use std::sync::Arc;

use egui::{Key, RichText};
use invoice_core::dates::{BillingPeriod, CalendarDate, DateField};
use invoice_core::model::InvoiceSnapshot;
use invoice_core::money::Currency;
use invoice_core::service::InvoiceService;
use invoice_core::validation::{InvoiceDraft, IssueKind, Severity, Validation};

use crate::app::App;
use crate::jobs::JobResult;
use crate::preview::{self, Fit, Preview};
use crate::{theme, widgets};

pub struct Editor {
    pub draft: InvoiceDraft,
    pub validation: Option<Validation>,
    pub preview: Preview,
    changed_at: Option<f64>,
    seq: u64,
    shown_seq: u64,
    previewed: Option<InvoiceSnapshot>,
    date_buffers: [String; 4],
    suggested_number: Option<i64>,
    /// Changes whenever a new draft is loaded so the form scrolls back to the top.
    form_generation: u64,
    number_buffer: String,
    pub focus_amount: bool,
    today: CalendarDate,
    /// The right pane shows the email instead of the PDF.
    pub show_email: bool,
}

impl Default for Editor {
    fn default() -> Self {
        let today = CalendarDate::today();
        Editor {
            draft: InvoiceDraft::new(BillingPeriod::containing(today), today, &Default::default(), None),
            validation: None,
            preview: Preview::default(),
            changed_at: None,
            seq: 0,
            shown_seq: 0,
            previewed: None,
            date_buffers: Default::default(),
            suggested_number: None,
            form_generation: 0,
            number_buffer: String::new(),
            focus_amount: true,
            today,
            show_email: false,
        }
    }
}

impl Editor {
    /// A fresh draft with automatic values for `period` (current month by default).
    pub fn reset(&mut self, service: &Arc<InvoiceService>, period: Option<BillingPeriod>) {
        if let Ok(d) = service.new_draft(period) {
            self.today = service.today();
            self.draft = d;
            self.number_buffer.clear();
            self.focus_amount = true;
            self.form_generation += 1;
            self.revalidate(service);
        }
    }

    pub fn load(&mut self, service: &Arc<InvoiceService>, draft: InvoiceDraft) {
        self.today = service.today();
        self.draft = draft;
        self.number_buffer = self.draft.number_override.map(|n| n.to_string()).unwrap_or_default();
        self.focus_amount = true;
        self.form_generation += 1;
        self.revalidate(service);
    }

    /// The generated invoice is shown in the result panel. The form starts clean but stays on the
    /// month just invoiced: it never moves to another month by itself, and that month now asks
    /// for a confirmation before a second invoice.
    pub fn after_generate(&mut self, service: &Arc<InvoiceService>, period: BillingPeriod) {
        self.preview = Preview::default();
        self.previewed = None;
        self.drop_pending_previews();
        self.reset(service, Some(period));
    }

    /// A preview still being rendered belongs to an earlier form state: its result is dropped.
    fn drop_pending_previews(&mut self) {
        self.seq += 1;
        self.shown_seq = self.seq;
    }

    pub fn revalidate(&mut self, service: &Arc<InvoiceService>) {
        self.validation = service.validate(&self.draft).ok();
        self.suggested_number = service.suggested_number().ok();
        self.changed_at = Some(f64::NAN);
    }

    pub fn preview_finished(&mut self, ctx: &egui::Context, seq: u64, result: Result<(Vec<u8>, preview::Page), String>) {
        if seq < self.shown_seq {
            return;
        }
        self.shown_seq = seq;
        match result {
            Ok((pdf, page)) => self.preview.set(ctx, pdf, page),
            Err(e) => self.preview.error = Some(e),
        }
    }

    /// Writes the current preview to a temporary file (for Open in Viewer / Print).
    pub fn preview_file(&self) -> Option<PathBuf> {
        let pdf = self.preview.pdf.as_ref()?;
        let name = self.previewed.as_ref().map(|s| s.filename.clone()).unwrap_or_else(|| "Invoice preview.pdf".into());
        let dir = std::env::temp_dir().join("invoice-generator-preview");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("PREVIEW - {name}"));
        std::fs::write(&path, pdf).ok()?;
        Some(path)
    }

    fn schedule_preview(&mut self, app_ctx: &egui::Context, jobs: &mut crate::jobs::Jobs, service: &Arc<InvoiceService>) {
        let now = app_ctx.input(|i| i.time);
        let Some(changed) = self.changed_at else { return };
        let changed = if changed.is_nan() {
            self.changed_at = Some(now);
            now
        } else {
            changed
        };
        let valid = self.validation.as_ref().filter(|v| v.can_preview()).and_then(|v| v.snapshot.clone());
        match valid {
            None => {
                self.changed_at = None;
                self.drop_pending_previews();
                if self.draft.amount_text.trim().is_empty() && !self.draft.email_lines.iter().any(|(l, a)| !l.trim().is_empty() || !a.trim().is_empty()) {
                    // Nothing entered yet: an earlier invoice's preview would only mislead.
                    self.preview.clear();
                    self.previewed = None;
                } else {
                    // Keep the last valid preview, clearly marked as not matching the form.
                    self.preview.stale = self.preview.pdf.is_some();
                }
            }
            Some(snapshot) => {
                if self.previewed.as_ref() == Some(&snapshot) {
                    self.preview.stale = false;
                    self.changed_at = None;
                    return;
                }
                if now - changed < 0.25 {
                    app_ctx.request_repaint_after(std::time::Duration::from_millis(260));
                    return; // debounce
                }
                self.changed_at = None;
                self.seq += 1;
                let seq = self.seq;
                self.previewed = Some(snapshot.clone());
                let ppp = app_ctx.pixels_per_point() * 2.0;
                jobs.spawn(service, move |s| JobResult::Preview {
                    seq,
                    result: s.preview(&snapshot).map_err(|e| e.to_string()).and_then(|pdf| preview::render(&pdf, ppp).map(|page| (pdf, page))),
                });
            }
        }
    }
}

const FIELD_LABELS: [(DateField, &str); 4] = [
    (DateField::IssueDate, "Issue Date"),
    (DateField::DueDate, "Due Date"),
    (DateField::ServicePeriodStart, "Service Period Start"),
    (DateField::ServicePeriodEnd, "Service Period End"),
];

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let service = app.service();
    let mut changed = false;
    let p = theme::palette(ui);

    egui::Panel::bottom("actions")
        .frame(egui::Frame::new().fill(p.card).stroke(egui::Stroke::new(1.0, p.border)).inner_margin(egui::Margin::symmetric(24, 12)))
        .show(ui, |ui| actions_bar(app, ui));

    // The editor never takes more than 45% so the preview keeps a usable width.
    let editor_max = (ui.available_width() * 0.45).max(380.0);
    egui::Panel::left("editor")
        .resizable(true)
        .default_size(editor_max.min(470.0))
        .min_size(380.0)
        .max_size(editor_max)
        .frame(egui::Frame::new().fill(p.window).inner_margin(egui::Margin { left: 24, right: 20, top: 20, bottom: 12 }))
        .show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt(("editor", app.editor.form_generation)).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;
                changed |= editor_form(app, ui, &service);
                ui.add_space(12.0);
            });
        });

    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(p.canvas).inner_margin(egui::Margin::same(16)))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut tab = app.editor.show_email;
                if widgets::segmented(ui, &mut tab, &[(false, "PDF"), (true, "Email")]) {
                    app.editor.show_email = tab;
                }
                if app.editor.show_email {
                    return;
                }
                ui.separator();
                let avail = ui.available_size();
                let mut fit = match app.editor.preview.fit {
                    Fit::Page => 0,
                    Fit::Width => 1,
                    Fit::Zoom(_) => 2,
                };
                if widgets::segmented(ui, &mut fit, &[(0, "Fit Page"), (1, "Fit Width")]) {
                    app.editor.preview.fit = if fit == 0 { Fit::Page } else { Fit::Width };
                }
                if widgets::secondary_button(ui, "−", true).on_hover_text("Zoom Out").clicked() {
                    app.editor.preview.zoom_by(avail, 1.0 / 1.2);
                }
                if widgets::secondary_button(ui, "+", true).on_hover_text("Zoom In").clicked() {
                    app.editor.preview.zoom_by(avail, 1.2);
                }
                let has = app.editor.preview.pdf.is_some();
                if widgets::secondary_button(ui, "Open in Preview", has).clicked() {
                    if let Some(path) = app.editor.preview_file() {
                        widgets::open_path(&path);
                    }
                }
                if widgets::secondary_button(ui, "Print…", has).on_hover_text("Opens the preview in your PDF viewer to print (⌘P)").clicked() {
                    if let Some(path) = app.editor.preview_file() {
                        widgets::open_path(&path);
                    }
                }
            });
            if app.editor.preview.stale {
                // Name what is wrong instead of pointing at "highlighted fields".
                let problems: Vec<String> = app
                    .editor
                    .validation
                    .as_ref()
                    .map(|v| v.issues.iter().filter(|i| i.severity == invoice_core::validation::Severity::Error).map(|i| i.message.clone()).collect())
                    .unwrap_or_default();
                let text = match problems.as_slice() {
                    [] => "The preview shows the last valid version and does not match the form yet.".to_string(),
                    [one] => format!("The preview shows the last valid version. To update it: {one}"),
                    [one, rest @ ..] => format!("The preview shows the last valid version. To update it: {one} (and {} more in the form)", rest.len()),
                };
                widgets::callout(ui, widgets::Tone::Warning, &text);
            }
            if let Some(e) = app.editor.preview.error.clone() {
                widgets::callout(ui, widgets::Tone::Danger, &e);
            }
            if let Some(last) = app.last_result.clone() {
                result_panel(app, ui, &last);
            }
            if app.editor.show_email {
                live_email(app, ui);
            } else {
                app.editor.preview.show(ui);
            }
        });

    if changed {
        app.editor.revalidate(&service);
    }
    let ctx = app.ctx.clone();
    app.editor.schedule_preview(&ctx, &mut app.jobs, &service);
}

fn editor_form(app: &mut App, ui: &mut egui::Ui, service: &Arc<InvoiceService>) -> bool {
    let mut changed = false;
    let p = theme::palette(ui);
    let settings = app.cached_settings.clone();
    let ed = &mut app.editor;
    match ed.draft.revising_invoice_number {
        Some(n) => widgets::page_title(ui, &format!("Invoice {n}"), Some("Editing creates a new revision; the number stays the same.")),
        None => widgets::page_title(ui, "New Invoice", Some("Enter the amount — everything else is filled in for you.")),
    }

    // Amount — the one value typed every month.
    widgets::card(ui, |ui| {
        ui.label(RichText::new("Amount").size(12.5).color(p.secondary));
        ui.add_space(-4.0);
        let mut amount = ed.draft.amount_text.clone();
        let from_breakdown = breakdown_active(&ed.draft);
        let r = ui.add_enabled(
            !from_breakdown,
            egui::TextEdit::singleline(&mut amount)
                .id(egui::Id::new("amount-field"))
                .hint_text("0.00")
                .font(egui::FontId::proportional(28.0))
                .margin(egui::Margin::symmetric(12, 10))
                .desired_width(f32::INFINITY),
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Amount"));

        if ed.focus_amount && !from_breakdown {
            r.request_focus();
            ed.focus_amount = false;
        }
        if amount != ed.draft.amount_text {
            ed.draft.set_amount_text(&amount);
            changed = true;
        }
        // One caption line in every state, so the cards below never jump while typing.
        match ed.validation.as_ref().and_then(|v| v.parsed_amount.clone()) {
            _ if from_breakdown => widgets::secondary(ui, "Calculated from the email breakdown below."),
            Some(parsed) => {
                ui.label(RichText::new(format!("= {}", parsed.money.invoice())).size(15.0).strong().color(p.text));
                ui.add_space(-8.0);
                widgets::secondary(ui, parsed.interpretation.clone());
                if parsed.ambiguous && ed.draft.confirmed_ambiguous_amount != Some(parsed.money) {
                    widgets::callout_with(ui, widgets::Tone::Warning, |ui| {
                        ui.label(RichText::new("This amount can be read two ways. Please confirm.").color(p.warning));
                        if widgets::primary_button(ui, &format!("Yes, the amount is {}", parsed.money.invoice()), true).clicked() {
                            ed.draft.confirmed_ambiguous_amount = Some(parsed.money);
                            changed = true;
                        }
                    });
                }
            }
            None => {
                let error = ed.validation.as_ref().and_then(|v| v.issues.iter().find(|i| i.field == invoice_core::validation::IssueField::Amount && i.severity == Severity::Error)).map(|i| i.message.clone());
                match error {
                    Some(e) if !ed.draft.amount_text.trim().is_empty() => {
                        ui.label(RichText::new(e).color(p.danger));
                    }
                    _ => widgets::secondary(ui, "Any format works: 3456.60 · 3 456,60 · 3,456.60 · 3.456,60"),
                }
            }
        }
    });

    // Email breakdown (email only, never in the PDF). When present, the invoice amount is its sum.
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Email breakdown", Some("Optional. Listed in the email with a Total line — not printed in the PDF. When you add lines, the invoice amount is their sum."));
        let mut remove = None;
        for (i, (label, amount)) in ed.draft.email_lines.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                // Widths are derived from the card width so the row never overflows it.
                let gap = ui.spacing().item_spacing.x;
                let remove_w = 58.0;
                let fields = (ui.available_width() - remove_w - 2.0 * gap - 24.0).max(120.0);
                let l = ui.add(egui::TextEdit::singleline(label).hint_text("e.g. Subscription").margin(egui::Margin::symmetric(10, 8)).desired_width(fields * 0.62));
                l.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, format!("Breakdown name {}", i + 1)));
                let a = ui.add(egui::TextEdit::singleline(amount).hint_text("0.00").margin(egui::Margin::symmetric(10, 8)).desired_width(fields * 0.38));
                a.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, format!("Breakdown amount {}", i + 1)));
                changed |= l.changed() || a.changed();
                if widgets::link_button(ui, "Remove").on_hover_text("Remove this line").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            ed.draft.email_lines.remove(i);
            changed = true;
        }
        // Breakdown problems are shown here, next to the rows they are about.
        if let Some(v) = &ed.validation {
            for i in v.issues.iter().filter(|i| i.field == invoice_core::validation::IssueField::Email && i.message.to_lowercase().contains("breakdown")) {
                widgets::callout(ui, widgets::Tone::Danger, &i.message);
            }
        }
        ui.horizontal(|ui| {
            if widgets::secondary_button(ui, "+ Add line", true).clicked() {
                ed.draft.email_lines.push((String::new(), String::new()));
                changed = true;
            }
            if let Some(sum) = breakdown_sum(&ed.draft) {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("Total in email: {}", sum.invoice())).strong().color(p.text));
                });
            }
        });
    });
    // Keep the invoice amount equal to the breakdown total.
    if breakdown_active(&ed.draft) {
        if let Some(sum) = breakdown_sum(&ed.draft) {
            if ed.draft.amount_text != sum.plain() {
                ed.draft.set_amount_text(&sum.plain());
                changed = true;
            }
        }
    }

    // Period and number
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Invoice", None);
        let mut period = ed.draft.period;
        ui.columns(2, |c| {
            widgets::field_label(&mut c[0], "Invoice Month");
            // One list of whole months (newest first): picking a month never keeps another year,
            // and a click or a scroll never changes it by accident.
            let current = BillingPeriod::containing(ed.today);
            let mut months: Vec<BillingPeriod> = std::iter::successors(Some(current.next().next().next()), |m| Some(m.previous())).take(28).collect();
            if !months.contains(&period) {
                months.push(period);
                months.sort_by(|a, b| b.cmp(a));
            }
            egui::ComboBox::from_id_salt("month").width(c[0].available_width().min(180.0)).selected_text(period.to_string()).height(320.0).show_ui(&mut c[0], |ui| {
                for m in months {
                    let label = if m == current { format!("{m}  ·  this month") } else { m.to_string() };
                    ui.selectable_value(&mut period, m, label);
                }
            });
            widgets::field_label(&mut c[1], "Invoice Number");
            let suggested = ed.validation.as_ref().and_then(|v| v.snapshot.as_ref().map(|s| s.number)).or(ed.suggested_number);
            let locked = ed.draft.revising_invoice_number.is_some();
            let hint = ed.draft.revising_invoice_number.or(suggested).map(|n| format!("{n}  ·  automatic")).unwrap_or_else(|| "automatic".into());
            c[1].horizontal(|ui| {
                let r = ui.add_enabled(!locked, egui::TextEdit::singleline(&mut ed.number_buffer).hint_text(hint).margin(egui::Margin::symmetric(10, 8)).desired_width(130.0));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Invoice Number"));
                if r.changed() {
                    let t = ed.number_buffer.trim();
                    ed.draft.number_override = if t.is_empty() { None } else { t.parse().ok().or(Some(-1)) };
                    changed = true;
                }
                if ed.draft.number_override.is_some() && widgets::link_button(ui, "↺ auto").clicked() {
                    ed.number_buffer.clear();
                    ed.draft.number_override = None;
                    changed = true;
                }
            });
        });
        if period != ed.draft.period {
            ed.draft.set_period(period, ed.today);
            changed = true;
        }
        month_callouts(ed, ui, service, &mut changed);
    });

    // Dates
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Dates", Some("Calculated from the month. Edit any date; ↺ restores it."));
        for row in [[0usize, 1], [2, 3]] {
            ui.columns(2, |c| {
                for (col, i) in row.iter().enumerate() {
                    let (field, label) = FIELD_LABELS[*i];
                    let value = ed.draft.dates.get(field);
                    let (new, reset) = widgets::date_field(&mut c[col], label, value, &mut ed.date_buffers[*i], ed.draft.overridden_dates.contains(&field));
                    if let Some(d) = new {
                        ed.draft.set_date(field, d, ed.today);
                        changed = true;
                    }
                    if reset {
                        ed.draft.reset_date(field, ed.today);
                        ed.date_buffers[*i] = ed.draft.dates.get(field).iso();
                        changed = true;
                    }
                }
            });
        }
        widgets::secondary(ui, format!("Service period on the invoice: {}", ed.draft.dates.service_period_string()));
    });

    // Details
    widgets::card(ui, |ui| {
        egui::CollapsingHeader::new(RichText::new("Advanced Settings").size(15.5).strong()).id_salt("advanced").show_unindented(ui, |ui| {
            changed |= widgets::text_field(ui, "Product Title", &mut ed.draft.product_title).changed();
            changed |= widgets::multiline_field(ui, "Product Description", &mut ed.draft.product_description, 2).changed();
            ui.columns(2, |c| {
                changed |= widgets::text_field(&mut c[0], "Quantity", &mut ed.draft.quantity_text).changed();
                widgets::field_label(&mut c[1], "Currency");
                let before = ed.draft.currency;
                egui::ComboBox::from_id_salt("currency").width(c[1].available_width()).selected_text(ed.draft.currency.code()).show_ui(&mut c[1], |ui| {
                    for cur in Currency::ALL {
                        ui.selectable_value(&mut ed.draft.currency, cur, cur.code());
                    }
                });
                changed |= before != ed.draft.currency;
            });
            widgets::field_label(ui, "Recipient");
            let current = settings.recipient(ed.draft.recipient_id).map(|r| r.company_name.clone()).unwrap_or_else(|| "—".into());
            egui::ComboBox::from_id_salt("recipient").width(ui.available_width()).selected_text(current).show_ui(ui, |ui| {
                for r in &settings.recipients {
                    if ui.selectable_label(ed.draft.recipient_id == Some(r.id), &r.company_name).clicked() {
                        ed.draft.recipient_id = Some(r.id);
                        changed = true;
                    }
                }
            });
        });
    });

    if let Some(v) = &ed.validation {
        let shown: Vec<_> = v.issues.iter().filter(|i| i.kind == IssueKind::General).filter(|i| i.field != invoice_core::validation::IssueField::Amount && !(i.field == invoice_core::validation::IssueField::Email && i.message.to_lowercase().contains("breakdown"))).cloned().collect();
        widgets::issues(ui, &shown);
    }
    changed
}

/// The month's own notices: it already has an invoice, or it has not started yet. Each one blocks
/// Generate until confirmed for this month with its button.
fn month_callouts(ed: &mut Editor, ui: &mut egui::Ui, service: &Arc<InvoiceService>, changed: &mut bool) {
    let p = theme::palette(ui);
    let Some(v) = &ed.validation else { return };
    let period = ed.draft.period;
    let current = BillingPeriod::containing(ed.today);
    for issue in v.issues.iter().filter(|i| i.kind != IssueKind::General).cloned().collect::<Vec<_>>() {
        let pending = issue.severity == Severity::NeedsConfirmation;
        let tone = if pending { widgets::Tone::Warning } else { widgets::Tone::Info };
        widgets::callout_with(ui, tone, |ui| {
            ui.label(RichText::new(&issue.message).color(if pending { p.warning } else { p.accent }));
            match issue.kind {
                IssueKind::AlreadyInvoiced => {
                    if pending && widgets::secondary_button(ui, &format!("Make another invoice for {period}"), true).clicked() {
                        ed.draft.confirmed_duplicate_period = Some(period);
                        *changed = true;
                    }
                    // The next month without an invoice, offered only once it has started.
                    if let (Ok(next), Ok(invoiced)) = (service.suggested_next_period(), service.invoiced_periods()) {
                        if next != period && next <= current {
                            let numbers = |p: &BillingPeriod| invoiced.get(p).map(|n| n.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                            let mut skipped = Vec::new();
                            let mut m = period.next();
                            while m < next {
                                if invoiced.contains_key(&m) {
                                    skipped.push(format!("{m} ({})", numbers(&m)));
                                }
                                m = m.next();
                            }
                            if !skipped.is_empty() {
                                ui.label(RichText::new(format!("{} {} invoiced too, so the next month without an invoice is {next}.", skipped.join(", "), if skipped.len() == 1 { "is" } else { "are" })).color(p.accent));
                            }
                            if widgets::link_button(ui, &format!("Switch to {next} →")).clicked() {
                                ed.draft.set_period(next, ed.today);
                                *changed = true;
                            }
                        }
                    }
                }
                IssueKind::FuturePeriod => {
                    if widgets::secondary_button(ui, &format!("Invoice {period} in advance"), true).clicked() {
                        ed.draft.confirmed_future_period = Some(period);
                        *changed = true;
                    }
                    if widgets::link_button(ui, &format!("Switch to {current} →")).clicked() {
                        ed.draft.set_period(current, ed.today);
                        *changed = true;
                    }
                }
                IssueKind::General => {}
            }
        });
    }
}

fn actions_bar(app: &mut App, ui: &mut egui::Ui) {
    let p = theme::palette(ui);
    let v = app.editor.validation.as_ref();
    let can = v.is_some_and(|v| v.can_generate()) && !app.busy;
    let total = v.and_then(|v| v.totals.as_ref()).map(|t| t.total.invoice());
    let filename = v.and_then(|v| v.snapshot.as_ref()).map(|s| (format!("{} · {}", s.number, s.period), s.filename.clone()));
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("TOTAL").size(11.0).color(p.secondary));
            ui.add_space(-8.0);
            ui.label(RichText::new(total.as_deref().unwrap_or("—")).size(24.0).strong().color(p.text));
        });
        ui.add_space(16.0);
        if let Some((n, f)) = &filename {
            ui.vertical(|ui| {
                ui.label(RichText::new(format!("INVOICE {n}")).size(11.0).color(p.secondary));
                ui.add_space(-6.0);
                ui.label(RichText::new(f).color(p.text));
            });
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (label, hint) = if app.uses_smtp() {
                ("  Generate & Preview Email  ", "⇧⌘S — generates, verifies, saves, then shows the email. It is sent only when you press Send.")
            } else {
                ("  Generate & Create Email  ", "⇧⌘S — generates, verifies, saves, then opens a draft. Never sends.")
            };
            if widgets::primary_button(ui, label, can).on_hover_text(hint).clicked() {
                app.start_generate(true, None);
            }
            if widgets::secondary_button(ui, "Generate PDF", can).on_hover_text("⌘S").clicked() {
                app.start_generate(false, None);
            }
            if app.busy {
                ui.spinner();
                ui.label(RichText::new(app.busy_label).color(p.secondary));
            }
        });
    });
    if ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.command) && can {
        app.start_generate(true, None);
    }
}

fn result_panel(app: &mut App, ui: &mut egui::Ui, last: &crate::app::LastResult) {
    let p = theme::palette(ui);
    widgets::callout_with(ui, widgets::Tone::Success, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("✓  Invoice {} saved and verified", last.number)).strong().color(p.success));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::link_button(ui, "Dismiss").clicked() {
                    app.last_result = None;
                }
            });
        });
        ui.label(RichText::new(last.exported_to.display().to_string()).size(12.0).color(p.secondary));
        if let Some(note) = &last.email_note {
            ui.label(RichText::new(note).size(12.5).color(p.text));
        }
        ui.horizontal_wrapped(|ui| {
            if widgets::secondary_button(ui, "Open PDF", true).clicked() {
                widgets::open_path(&last.exported_to);
            }
            if widgets::secondary_button(ui, "Reveal in Finder", true).clicked() {
                widgets::reveal(&last.exported_to);
            }
            if widgets::secondary_button(ui, "Copy File Path", true).clicked() {
                ui.ctx().copy_text(last.exported_to.display().to_string());
            }
            let label = if app.uses_smtp() { "Preview & Send Email" } else { "Create Email" };
            if widgets::secondary_button(ui, label, true).clicked() {
                app.start_email(last.invoice, false);
            }
            if !app.uses_smtp() && widgets::secondary_button(ui, "Preview Email", true).clicked() {
                app.start_email_preview(last.invoice);
            }
        });
    });
}


/// The breakdown has at least one filled row.
fn breakdown_active(d: &InvoiceDraft) -> bool {
    d.email_lines.iter().any(|(l, a)| !l.trim().is_empty() || !a.trim().is_empty())
}

/// Sum of the breakdown rows when every filled row has a valid, unambiguous amount.
fn breakdown_sum(d: &InvoiceDraft) -> Option<invoice_core::money::Money> {
    let mut sum = invoice_core::money::Money::zero(d.currency);
    let mut any = false;
    for (l, a) in &d.email_lines {
        if l.trim().is_empty() && a.trim().is_empty() {
            continue;
        }
        let p = invoice_core::money::parse_amount(a, d.currency).ok().filter(|p| !p.ambiguous)?;
        sum = sum.checked_add(p.money).ok()?;
        any = true;
    }
    any.then_some(sum)
}

/// The email the current form would produce, exactly as composed for sending.
fn live_email(app: &mut App, ui: &mut egui::Ui) {
    let p = theme::palette(ui);
    let Some(v) = app.editor.validation.clone() else { return };
    let Some(snapshot) = v.snapshot.clone() else {
        widgets::secondary(ui, "The email preview appears as soon as the form is valid.");
        return;
    };
    ui.add_space(8.0);
    let email = &app.cached_settings.email;
    let from = if email.preferred_client == invoice_core::model::EmailClientKind::Smtp {
        let name = if email.sender_display_name.trim().is_empty() { snapshot.sender.full_name.clone() } else { email.sender_display_name.clone() };
        invoice_core::email::sender_account(email.smtp.from_address(), &name)
    } else {
        invoice_core::email::sender_account(&email.preferred_sender_account, &email.sender_display_name)
    };
    let via = if email.preferred_client == invoice_core::model::EmailClientKind::Smtp {
        format!("Sent from this app through {}:{} after you press Send in the preview.", email.smtp.host.trim(), email.smtp.port)
    } else {
        format!("Opens as a draft in {}.", email.preferred_client.title())
    };
    ui.label(RichText::new(via).color(p.secondary));
    match invoice_core::email::compose(&snapshot, v.totals.as_ref(), std::path::Path::new(&snapshot.filename), "") {
        Ok(m) => {
            egui::ScrollArea::vertical().id_salt("live-email").auto_shrink([false, false]).show(ui, |ui| {
                crate::email_view::show(
                    ui,
                    &crate::email_view::EmailView { from: &from, to: &m.to, cc: &m.cc, bcc: &m.bcc, subject: &m.subject, body: &m.body, attachment: &snapshot.filename, attachment_size: None },
                    f32::INFINITY,
                );
            });
        }
        Err(e) => widgets::callout(ui, widgets::Tone::Danger, &e.to_string()),
    }
}
