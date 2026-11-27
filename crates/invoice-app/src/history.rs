//! Invoice History: search, filters, sorting, details and actions.

use egui::RichText;
use invoice_core::import::ImportedInvoice;
use invoice_core::model::{InvoiceRecord, InvoiceStatus};
use uuid::Uuid;

use crate::app::{App, Modal, Screen};
use crate::onboarding::{self, Candidate};
use crate::{theme, widgets};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Number,
    Period,
    Amount,
    Created,
    Status,
}

pub struct HistoryState {
    pub records: Vec<InvoiceRecord>,
    pub dirty: bool,
    pub search: String,
    pub focus_search: bool,
    pub year: Option<i32>,
    pub status: Option<InvoiceStatus>,
    pub recipient: Option<String>,
    pub sort: SortKey,
    pub descending: bool,
    pub selected: Option<Uuid>,
    pub request_import: bool,
    pub imports: Vec<Candidate>,
    pub import_errors: Vec<String>,
}

impl Default for HistoryState {
    fn default() -> Self {
        HistoryState {
            records: Vec::new(),
            dirty: true,
            search: String::new(),
            focus_search: false,
            year: None,
            status: None,
            recipient: None,
            sort: SortKey::Number,
            descending: true,
            selected: None,
            request_import: false,
            imports: Vec::new(),
            import_errors: Vec::new(),
        }
    }
}

impl HistoryState {
    pub fn add_imports(&mut self, items: Vec<(String, Result<ImportedInvoice, String>)>) {
        for (name, r) in items {
            match r {
                Ok(i) => self.imports.push(Candidate::new(i)),
                Err(e) => self.import_errors.push(format!("{name}: {e}")),
            }
        }
    }

    fn visible(&self) -> Vec<&InvoiceRecord> {
        let q = self.search.to_lowercase();
        let mut v: Vec<&InvoiceRecord> = self
            .records
            .iter()
            .filter(|r| self.year.is_none_or(|y| r.period().year == y))
            .filter(|r| self.status.is_none_or(|s| r.status == s))
            .filter(|r| self.recipient.as_deref().is_none_or(|n| r.recipient_name() == n))
            .filter(|r| {
                q.is_empty()
                    || r.number.to_string().contains(&q)
                    || r.period().to_string().to_lowercase().contains(&q)
                    || r.recipient_name().to_lowercase().contains(&q)
                    || r.total().plain().contains(&q)
                    || r.status.title().to_lowercase().contains(&q)
            })
            .collect();
        v.sort_by(|a, b| match self.sort {
            SortKey::Number => a.number.cmp(&b.number),
            SortKey::Period => a.period().cmp(&b.period()),
            SortKey::Amount => a.total().minor_units.cmp(&b.total().minor_units),
            SortKey::Created => a.created_at.cmp(&b.created_at),
            SortKey::Status => a.status.title().cmp(b.status.title()),
        });
        if self.descending {
            v.reverse();
        }
        v
    }
}

fn format_time(unix: i64) -> String {
    invoice_core::dates::CalendarDate::from_unix_local(unix).iso()
}

/// A left-aligned table cell of fixed width.
fn cell<R>(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_ui_with_layout(egui::vec2(width, 26.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_width(width);
        add(ui)
    })
    .inner
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let service = app.service();
    if app.history.dirty {
        app.history.records = service.store.invoices().unwrap_or_default();
        app.history.dirty = false;
    }
    let dropped = onboarding::dropped_pdfs(ui.ctx());
    if !dropped.is_empty() {
        onboarding::import_files(app, dropped);
    }
    if app.history.request_import {
        app.history.request_import = false;
        onboarding::pick_and_import(app);
    }
    if !app.history.imports.is_empty() || !app.history.import_errors.is_empty() {
        import_review(app, ui);
        return;
    }

    let selected = app.history.selected.and_then(|id| app.history.records.iter().find(|r| r.id == id).cloned());
    if let Some(rec) = &selected {
        egui::Panel::right("details").resizable(false).exact_size(360.0).frame(egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 0, top: 0, bottom: 0 })).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt(("details", rec.id)).show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 12, top: 0, bottom: 0 }).show(ui, |ui| details(app, ui, rec));
            });
        });
    }
    egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| table_view(app, ui));
}

fn table_view(app: &mut App, ui: &mut egui::Ui) {
    let p = theme::palette(ui);
    ui.horizontal(|ui| {
        widgets::page_title(ui, "Invoice History", None);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::secondary_button(ui, "Import PDFs…", true).on_hover_text("⌘O — or drop PDF files on the window").clicked() {
                app.history.request_import = true;
            }
        });
    });

    let h = &mut app.history;
    // Filters must never be wider than the area (egui would widen the page and clip the table).
    let full = ui.available_width();
    let two_rows = full < 780.0;
    let combo_w = if two_rows { ((full - 2.0 * 10.0) / 3.0 - 28.0).clamp(90.0, 150.0) } else { 140.0 };
    let search_w = if two_rows { full } else { full - 3.0 * (combo_w + 38.0) };
    let r = ui
        .horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut h.search).hint_text("Search number, month, client, amount…").margin(egui::Margin::symmetric(10, 8)).desired_width(search_w.min(420.0)))
        })
        .inner;
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Search History"));
    if h.focus_search {
        r.request_focus();
        h.focus_search = false;
    }
    let mut filters = |ui: &mut egui::Ui| {
        let years: std::collections::BTreeSet<i32> = h.records.iter().map(|r| r.period().year).collect();
        egui::ComboBox::from_id_salt("year").width(combo_w).selected_text(h.year.map(|y| y.to_string()).unwrap_or("All years".into())).show_ui(ui, |ui| {
            ui.selectable_value(&mut h.year, None, "All years");
            for y in years.iter().rev() {
                ui.selectable_value(&mut h.year, Some(*y), y.to_string());
            }
        });
        egui::ComboBox::from_id_salt("status").width(combo_w).selected_text(h.status.map(|s| s.title()).unwrap_or("All statuses")).show_ui(ui, |ui| {
            ui.selectable_value(&mut h.status, None, "All statuses");
            for st in InvoiceStatus::ALL {
                ui.selectable_value(&mut h.status, Some(st), st.title());
            }
        });
        let names: std::collections::BTreeSet<String> = h.records.iter().map(|r| r.recipient_name().to_string()).collect();
        egui::ComboBox::from_id_salt("recipient").width(combo_w).selected_text(h.recipient.clone().unwrap_or("All clients".into())).show_ui(ui, |ui| {
            ui.selectable_value(&mut h.recipient, None, "All clients");
            for n in names {
                ui.selectable_value(&mut h.recipient, Some(n.clone()), n);
            }
        });
    };
    ui.horizontal(|ui| filters(ui));
    ui.add_space(6.0);


    let mut action: Option<(Uuid, &'static str)> = None;
    let h = &mut app.history;
    let rows: Vec<InvoiceRecord> = h.visible().into_iter().cloned().collect();
    widgets::card(ui, |ui| {
        // Adaptive columns: the Created column is dropped when the table is narrow.
        let gap = ui.spacing().item_spacing.x;
        let avail = ui.available_width();
        let show_created = avail > 720.0;
        let mut fixed = [56.0, 130.0, 0.0, 110.0, if show_created { 100.0 } else { 0.0 }, 110.0];
        let cols = if show_created { 6.0 } else { 5.0 };
        let mut client_w = avail - fixed.iter().sum::<f32>() - cols * gap;
        if client_w < 90.0 {
            fixed[1] = 115.0;
            client_w = (avail - fixed.iter().sum::<f32>() - cols * gap).max(60.0);
        }
        let widths = [fixed[0], fixed[1], client_w, fixed[3], fixed[4], fixed[5]];
        // Header
        ui.horizontal(|ui| {
            for (i, (key, title)) in [(Some(SortKey::Number), "No."), (Some(SortKey::Period), "Month"), (None, "Client"), (Some(SortKey::Amount), "Amount"), (Some(SortKey::Created), "Created"), (Some(SortKey::Status), "Status")].iter().enumerate() {
                if widths[i] == 0.0 {
                    continue;
                }
                let arrow = match key {
                    Some(k) if *k == h.sort => if h.descending { " ↓" } else { " ↑" },
                    _ => "",
                };
                let r = cell(ui, widths[i], |ui| ui.add(egui::Button::new(RichText::new(format!("{title}{arrow}")).size(12.0).strong().color(p.secondary)).frame(false)));
                if let (Some(k), true) = (key, r.clicked()) {
                    if h.sort == *k {
                        h.descending = !h.descending;
                    } else {
                        h.sort = *k;
                        h.descending = true;
                    }
                }
            }
        });
        ui.separator();
        if rows.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(if h.records.is_empty() { "No invoices yet" } else { "No invoices match the filters" }).size(15.0).color(p.secondary));
            });
            ui.add_space(20.0);
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for r in &rows {
                let is_sel = h.selected == Some(r.id);
                let row = egui::Frame::new()
                    .fill(if is_sel { p.hover } else { egui::Color32::TRANSPARENT })
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(0, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let n = cell(ui, widths[0], |ui| ui.add(egui::Button::new(RichText::new(r.number.to_string()).strong().color(p.text)).frame(false)));
                            cell(ui, widths[1], |ui| ui.label(r.period().to_string()));
                            cell(ui, widths[2], |ui| ui.add(egui::Label::new(RichText::new(r.recipient_name()).color(p.secondary)).truncate()));
                            cell(ui, widths[3], |ui| ui.label(RichText::new(r.total().invoice()).strong()));
                            if widths[4] > 0.0 {
                                cell(ui, widths[4], |ui| ui.label(RichText::new(format_time(r.created_at)).color(p.secondary)));
                            }
                            cell(ui, widths[5], |ui| widgets::status_badge(ui, r.status));
                            n
                        })
                        .inner
                    });
                let whole = ui.interact(row.response.rect, egui::Id::new(("row", r.id)), egui::Sense::click());
                if row.inner.clicked() || whole.clicked() {
                    h.selected = Some(r.id);
                }
                if whole.hovered() && !is_sel {
                    ui.painter().rect_filled(row.response.rect, egui::CornerRadius::same(8), p.hover.gamma_multiply(0.5));
                }
                whole.context_menu(|ui| {
                    for (label, key) in ACTIONS {
                        if ui.button(*label).clicked() {
                            action = Some((r.id, key));
                            ui.close();
                        }
                    }
                });
            }
        });
    });
    if let Some((id, key)) = action {
        app.history.selected = Some(id);
        run_action(app, id, key);
    }
}

const ACTIONS: &[(&str, &str)] = &[
    ("Open PDF", "open"),
    ("Reveal in Finder", "reveal"),
    ("Export Original PDF…", "export"),
    ("Create Email", "email"),
    ("Preview Email", "preview-email"),
    ("Create Next Invoice", "next"),
    ("Duplicate Invoice", "duplicate"),
    ("Edit as New Revision", "revise"),
    ("Mark as Sent", "sent"),
    ("Mark as Paid", "paid"),
    ("Archive", "archive"),
    ("Delete…", "delete"),
];

fn run_action(app: &mut App, id: Uuid, key: &str) {
    let service = app.service();
    let Some(rec) = app.history.records.iter().find(|r| r.id == id).cloned() else { return };
    match key {
        "open" | "reveal" => match service.verified_stored_pdf(&rec.latest) {
            Ok(p) => {
                if key == "open" {
                    widgets::open_path(&p)
                } else {
                    widgets::reveal(&p)
                }
            }
            Err(e) => app.show_service_error(e, None),
        },
        "export" => {
            let start = service.export_directory().map(|d| d.display().to_string()).unwrap_or_default();
            if let Some(dir) = widgets::pick_folder(&start) {
                app.start_reexport(id, dir, None);
            }
        }
        "email" => app.start_email(id, false),
        "preview-email" => app.start_email_preview(id),
        "next" | "duplicate" | "revise" => {
            let period = match key {
                "next" => Some(service.suggested_next_period().unwrap_or(rec.period().next())),
                "duplicate" => Some(rec.period()),
                _ => None,
            };
            match service.draft_from(&rec, key == "revise", period) {
                Ok(mut d) => {
                    if key == "next" {
                        d.amount_text.clear();
                    }
                    app.editor.load(&service, d);
                    app.screen = Screen::NewInvoice;
                }
                Err(e) => app.show_service_error(e, None),
            }
        }
        "sent" | "paid" | "archive" => {
            let status = match key {
                "sent" => InvoiceStatus::Sent,
                "paid" => InvoiceStatus::Paid,
                _ => InvoiceStatus::Archived,
            };
            if let Err(e) = service.set_status(id, status) {
                app.show_service_error(e, None);
            }
            app.history.dirty = true;
        }
        "delete" => app.modal = Modal::ConfirmDelete { invoice: id, number: rec.number },
        _ => {}
    }
}

fn details(app: &mut App, ui: &mut egui::Ui, rec: &InvoiceRecord) {
    let p = theme::palette(ui);
    let s = &rec.latest.snapshot;
    let mut chosen = None;
    widgets::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Invoice {}", rec.number)).size(18.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::link_button(ui, "Close").clicked() {
                    chosen = Some("close");
                }
                widgets::status_badge(ui, rec.status);
            });
        });
        ui.label(RichText::new(rec.total().invoice()).size(22.0).strong().color(p.text));
        widgets::secondary(ui, s.period.to_string());
        ui.separator();
        for (k, v) in [
            ("Issued on", s.dates.issue_date.iso()),
            ("Due by", s.dates.due_date.iso()),
            ("Service", s.dates.service_period_string()),
            ("Client", s.recipient.company_name.clone()),
            ("File", rec.latest.original_filename.clone()),
            ("Revision", format!("{} of {}", rec.latest.revision, rec.revision_count)),
            ("Source", format!("{:?}", rec.latest.source)),
            ("SHA-256", format!("{}…", &rec.latest.pdf_sha256[..16])),
        ] {
            widgets::key_value(ui, k, &v);
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            let label = if app.uses_smtp() { "Preview & Send Email" } else { "Create Email" };
            if widgets::primary_button(ui, label, true).clicked() {
                chosen = Some("email");
            }
            if !app.uses_smtp() && widgets::secondary_button(ui, "Preview Email", true).clicked() {
                chosen = Some("preview-email");
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (label, key) in [("Open PDF", "open"), ("Reveal in Finder", "reveal"), ("Export Original PDF…", "export")] {
                if widgets::secondary_button(ui, label, true).clicked() {
                    chosen = Some(key);
                }
            }
        });
        ui.label(RichText::new("Status").size(12.5).color(p.secondary));
        ui.horizontal_wrapped(|ui| {
            for (label, key) in [("Mark as Sent", "sent"), ("Mark as Paid", "paid"), ("Archive", "archive")] {
                if widgets::secondary_button(ui, label, true).clicked() {
                    chosen = Some(key);
                }
            }
        });
        ui.label(RichText::new("New invoice from this one").size(12.5).color(p.secondary));
        ui.horizontal_wrapped(|ui| {
            for (label, key) in [("Create Next Invoice", "next"), ("Duplicate Invoice", "duplicate"), ("Edit as New Revision", "revise")] {
                if widgets::secondary_button(ui, label, true).clicked() {
                    chosen = Some(key);
                }
            }
        });
        ui.add_space(4.0);
        if ui.add(egui::Button::new(RichText::new("Delete…").color(p.danger)).frame(false)).clicked() {
            chosen = Some("delete");
        }
    });
    match chosen {
        Some("close") => app.history.selected = None,
        Some(k) => run_action(app, rec.id, k),
        None => {}
    }
}

fn import_review(app: &mut App, ui: &mut egui::Ui) {
    let service = app.service();
    let settings = app.cached_settings.clone();
    let stored = service.store.load_payment().unwrap_or_default();
    widgets::page_title(ui, "Import Invoices", Some("Check the extracted values. Fields that could not be read are empty — fill them in or untick the file. Imports never change your settings or payment details."));
    for e in &app.history.import_errors {
        widgets::callout(ui, widgets::Tone::Danger, e);
    }
    let mut commit = false;
    let mut cancel = false;
    egui::ScrollArea::vertical().max_height(ui.available_height() - 48.0).show(ui, |ui| {
        for (i, c) in app.history.imports.iter_mut().enumerate() {
            if let Ok((same, used, same_period)) = service.duplicate_check(&c.imported.sha256, c.number.trim().parse().ok(), c.imported.period(), c.imported.recipient.as_ref().map(|r| r.company_name.as_str())) {
                if same {
                    widgets::callout(ui, widgets::Tone::Danger, &format!("{} was already imported.", c.imported.source_filename));
                    c.include = false;
                } else if used {
                    widgets::callout(ui, widgets::Tone::Danger, &format!("Invoice number {} already exists.", c.number));
                }
                if !same_period.is_empty() {
                    widgets::callout(ui, widgets::Tone::Warning, &format!("The same month and client already has invoice(s) {same_period:?}."));
                }
            }
            c.show(ui, i, &stored);
        }
    });
    ui.horizontal(|ui| {
        if widgets::primary_button(ui, "  Import Selected  ", true).clicked() {
            commit = true;
        }
        if widgets::secondary_button(ui, "Cancel", true).clicked() {
            cancel = true;
        }
    });
    if commit {
        let mut all_ok = true;
        for c in app.history.imports.iter_mut().filter(|c| c.include && !matches!(c.committed, Some(Ok(_)))) {
            let r = c.snapshot(&settings, &stored.details).and_then(|s| service.commit_import(&c.imported.pdf_data, &c.imported.source_filename, &s, c.status).map_err(|e| e.to_string()));
            all_ok &= r.is_ok();
            c.committed = Some(r.map(|x| x.number));
        }
        app.history.dirty = true;
        if all_ok {
            app.history.imports.clear();
            app.history.import_errors.clear();
            app.notify("Import complete.");
        }
    }
    if cancel {
        app.history.imports.clear();
        app.history.import_errors.clear();
    }
}
