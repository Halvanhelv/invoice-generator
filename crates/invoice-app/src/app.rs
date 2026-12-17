//! Application shell: navigation, shortcuts, dialogs and background job results.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use egui::{Key, KeyboardShortcut, Modifiers, RichText};
use invoice_core::export::ConflictResolution;
use invoice_core::model::{AppSettings, Appearance};
use invoice_core::service::{EmailFallback, GenerateOutcome, InvoiceService, ServiceError};
use uuid::Uuid;

use crate::jobs::{JobResult, Jobs};
use crate::{history, new_invoice, onboarding, settings, theme, widgets};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    NewInvoice,
    History,
    Settings,
}

/// What to do after the user resolves a file-name conflict.
#[derive(Clone, Debug)]
pub enum PendingExport {
    /// The draft that ran into the conflict: resolving it generates exactly that, whatever the form shows by then.
    Generate { then_email: bool, draft: Box<invoice_core::validation::InvoiceDraft> },
    Reexport { invoice: Uuid, dir: PathBuf },
}

pub enum Modal {
    None,
    /// `owner`: the existing file is the PDF of that invoice, so it cannot be replaced.
    Conflict { existing: PathBuf, suggested: String, owner: Option<i64>, action: PendingExport },
    EmailFailed { message: String, fallback: Option<EmailFallback>, invoice: Uuid },
    Info { title: String, text: String },
    ConfirmDelete { invoice: Uuid, number: i64 },
    ConfirmRestore { path: PathBuf, summary: String },
    ConfirmEmail { invoice: Uuid },
    EmailPreview { preview: Box<invoice_core::service::EmailPreview>, ready: Result<(), String> },
}

/// The last successfully created or exported document, for the result actions.
#[derive(Clone)]
pub struct LastResult {
    pub invoice: Uuid,
    pub number: i64,
    pub exported_to: PathBuf,
    pub email_note: Option<String>,
}

pub struct App {
    pub ctx: egui::Context,
    pub service: Option<Arc<InvoiceService>>,
    pub startup_error: Option<String>,
    pub data_root: PathBuf,
    pub show_rx: Receiver<()>,
    pub jobs: Jobs,
    pub screen: Screen,
    pub editor: new_invoice::Editor,
    pub history: history::HistoryState,
    pub settings: settings::SettingsState,
    pub onboarding: Option<onboarding::Onboarding>,
    pub modal: Modal,
    pub toast: Option<(String, f64)>,
    pub last_result: Option<LastResult>,
    /// "The PDF is on the clipboard" hint shown above all windows (file name, time it appeared).
    pub clipboard_hint: Option<(String, f64)>,
    pub updates: crate::updates::Updates,
    /// Set when the update helper relaunched this version: confirmed after the first frame, or the
    /// helper rolls back.
    pub update_receipt: Option<fastframe_update::Receipt>,
    first_frame_done: bool,
    pub cached_settings: AppSettings,
    pub startup_problems: Vec<String>,
    pub busy: bool,
    pub busy_label: &'static str,
}

pub fn shortcut(key: Key, shift: bool) -> KeyboardShortcut {
    KeyboardShortcut::new(if shift { Modifiers::COMMAND | Modifiers::SHIFT } else { Modifiers::COMMAND }, key)
}

impl App {
    pub fn new(ctx: egui::Context, service: Result<InvoiceService, String>, data_root: PathBuf, show_rx: Receiver<()>) -> Self {
        let (service, startup_error) = match service {
            Ok(s) => (Some(Arc::new(s)), None),
            Err(e) => (None, Some(e)),
        };
        let updates = crate::updates::Updates::new(ctx.clone(), false, Vec::new());
        let mut app = App {
            jobs: Jobs::new(ctx.clone()),
            ctx,
            service,
            startup_error,
            data_root,
            show_rx,
            screen: Screen::NewInvoice,
            editor: new_invoice::Editor::default(),
            history: history::HistoryState::default(),
            settings: settings::SettingsState::default(),
            onboarding: None,
            modal: Modal::None,
            toast: None,
            last_result: None,
            clipboard_hint: None,
            // Off until `run` enables it: tests and embedded uses never reach the network.
            updates,
            update_receipt: None,
            first_frame_done: false,
            cached_settings: AppSettings::default(),
            startup_problems: Vec::new(),
            busy: false,
            busy_label: "",
        };
        if let Some(service) = app.service.clone() {
            let (moved, problems) = service.startup_recovery();
            if !moved.is_empty() {
                log::warn!("moved {} file(s) left by an interrupted save to Recovered/", moved.len());
            }
            app.startup_problems = problems;
            app.reload_settings();
            if !app.cached_settings.onboarding_completed {
                app.onboarding = Some(onboarding::Onboarding::default());
            }
            app.editor.reset(&service, None);
        }
        theme::install(&app.ctx);
        app.apply_appearance();
        app
    }

    pub fn service(&self) -> Arc<InvoiceService> {
        self.service.clone().expect("service available")
    }

    pub fn reload_settings(&mut self) {
        if let Some(s) = &self.service {
            self.cached_settings = s.store.load_settings().unwrap_or_default();
        }
    }

    pub fn apply_appearance(&self) {
        self.ctx.set_theme(match self.cached_settings.general.appearance {
            Appearance::System => egui::ThemePreference::System,
            Appearance::Light => egui::ThemePreference::Light,
            Appearance::Dark => egui::ThemePreference::Dark,
        });
    }

    pub fn notify(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), self.ctx.input(|i| i.time) + 6.0));
    }

    pub fn show_error(&mut self, title: &str, text: impl Into<String>) {
        self.modal = Modal::Info { title: title.into(), text: text.into() };
    }

    // ------------------------------------------------------------ actions shared by screens

    /// Generates what the form shows now.
    pub fn start_generate(&mut self, then_email: bool, resolution: Option<ConflictResolution>) {
        let draft = self.editor.draft.clone();
        self.generate_draft(draft, then_email, resolution);
    }

    fn generate_draft(&mut self, draft: invoice_core::validation::InvoiceDraft, then_email: bool, resolution: Option<ConflictResolution>) {
        if self.busy {
            return; // a critical operation is already running
        }
        let Some(service) = self.service.clone() else { return };
        let dir = match service.export_directory() {
            Ok(d) => d,
            Err(e) => return self.show_error("Export folder", e.to_string()),
        };
        self.busy = true;
        self.busy_label = "Generating and verifying the PDF…";
        self.jobs.spawn(&service, move |s| JobResult::Generated { result: s.generate(&draft, &dir, resolution), then_email, draft: Box::new(draft) });
    }

    pub fn uses_smtp(&self) -> bool {
        self.cached_settings.email.preferred_client == invoice_core::model::EmailClientKind::Smtp
    }

    /// Shows the final email. With SMTP this is the only way to send.
    pub fn start_email_preview(&mut self, invoice: Uuid) {
        if self.busy {
            return;
        }
        let Some(service) = self.service.clone() else { return };
        self.busy = true;
        self.busy_label = "Preparing the email preview…";
        self.jobs.spawn(&service, move |s| {
            JobResult::EmailPreview(s.email_preview(invoice).map(|p| {
                let ready = if p.kind == invoice_core::model::EmailClientKind::Smtp {
                    let settings = s.store.load_settings().map(|x| x.email.smtp).unwrap_or_default();
                    invoice_core::smtp::check_settings(&settings).map_err(|e| e.to_string()).and_then(|_| {
                        if s.smtp_password_saved(&settings) { Ok(()) } else { Err("No SMTP password is saved. Add it in Settings › Email.".to_string()) }
                    })
                } else {
                    Ok(())
                };
                (p, ready)
            }))
        });
    }

    /// Sends over SMTP. Only reachable from the preview's Send button.
    pub fn start_smtp_send(&mut self, invoice: Uuid) {
        if self.busy {
            return;
        }
        let Some(service) = self.service.clone() else { return };
        self.busy = true;
        self.busy_label = "Sending the email…";
        self.jobs.spawn(&service, move |s| JobResult::SmtpSent { invoice, result: s.send_smtp(invoice) });
    }

    /// Opens the email with a specific mail option this once (e.g. Gmail when the mail app failed);
    /// with `remember`, that option becomes the setting.
    pub fn start_email_with(&mut self, invoice: Uuid, kind: invoice_core::model::EmailClientKind, remember: bool) {
        if self.busy {
            return;
        }
        let Some(service) = self.service.clone() else { return };
        if remember {
            let mut s = self.cached_settings.clone();
            s.email.preferred_client = kind;
            if let Err(e) = service.store.save_settings(&s) {
                return self.show_error("Could not save the setting", e.to_string());
            }
            self.reload_settings();
            self.settings.working = None;
        }
        self.busy = true;
        self.busy_label = "Opening the email…";
        self.jobs.spawn(&service, move |s| JobResult::Email { invoice, result: s.prepare_email(invoice, Some(kind)) });
    }

    pub fn start_email(&mut self, invoice: Uuid, confirmed: bool) {
        if self.busy {
            return;
        }
        if self.uses_smtp() {
            // SMTP never sends from here: the preview is where the user reviews and presses Send.
            return self.start_email_preview(invoice);
        }
        if !confirmed && self.cached_settings.general.confirm_before_email {
            self.modal = Modal::ConfirmEmail { invoice };
            return;
        }
        let Some(service) = self.service.clone() else { return };
        self.busy = true;
        self.busy_label = "Creating the email draft…";
        self.jobs.spawn(&service, move |s| JobResult::Email { invoice, result: s.prepare_email(invoice, None) });
    }

    pub fn start_reexport(&mut self, invoice: Uuid, dir: PathBuf, resolution: Option<ConflictResolution>) {
        let Some(service) = self.service.clone() else { return };
        self.busy = true;
        self.jobs.spawn(&service, move |s| JobResult::Exported(s.reexport(invoice, &dir, resolution)));
    }

    fn handle_jobs(&mut self) {
        while let Some(result) = self.jobs.try_recv() {
            match result {
                JobResult::Preview { seq, result } => self.editor.preview_finished(&self.ctx, seq, result),
                JobResult::Generated { result, then_email, draft } => {
                    self.busy = false;
                    match result {
                        Ok(GenerateOutcome::Created { record, exported_to }) => {
                            log::info!("invoice {} generated and verified", record.number);
                            self.last_result = Some(LastResult { invoice: record.id, number: record.number, exported_to, email_note: None });
                            self.history.dirty = true;
                            let id = record.id;
                            if then_email {
                                self.start_email(id, false);
                            } else {
                                self.notify(format!("Invoice {} saved and verified.", record.number));
                            }
                            self.editor.after_generate(&self.service(), record.period());
                        }
                        Ok(GenerateOutcome::NeedsConflictResolution { existing, suggested_version, owner }) => {
                            self.modal = Modal::Conflict { existing, suggested: suggested_version, owner, action: PendingExport::Generate { then_email, draft } };
                        }
                        Err(e) => self.show_service_error(e, None),
                    }
                }
                JobResult::Exported(result) => {
                    self.busy = false;
                    match result {
                        Ok(GenerateOutcome::Created { record, exported_to }) => {
                            self.notify(format!("Exported the original PDF of invoice {} to {}", record.number, exported_to.display()));
                            self.history.dirty = true;
                        }
                        Ok(GenerateOutcome::NeedsConflictResolution { existing, suggested_version, owner }) => {
                            if let Some(id) = self.history.selected {
                                let dir = existing.parent().map(PathBuf::from).unwrap_or_default();
                                self.modal = Modal::Conflict { existing, suggested: suggested_version, owner, action: PendingExport::Reexport { invoice: id, dir } };
                            }
                        }
                        Err(e) => self.show_service_error(e, None),
                    }
                }
                JobResult::Email { invoice, result } => {
                    self.busy = false;
                    self.history.dirty = true;
                    match result {
                        Ok(r) => {
                            if let Some(last) = &mut self.last_result {
                                if last.invoice == invoice {
                                    last.email_note = Some(r.note.clone());
                                }
                            }
                            if let Some(name) = r.pdf_on_clipboard.clone() {
                                self.clipboard_hint = Some((name, self.ctx.input(|i| i.time)));
                            }
                            self.notify(r.note);
                        }
                        Err(e) => self.show_service_error(e, Some(invoice)),
                    }
                }
                JobResult::Imported(items) => {
                    if let Some(o) = &mut self.onboarding {
                        o.add_imports(items, &self.cached_settings);
                    } else {
                        self.history.add_imports(items);
                    }
                }
                JobResult::Message(r) => {
                    self.busy = false;
                    match r {
                        Ok(m) => self.show_error("Done", m),
                        Err(e) => self.show_error("Something went wrong", e),
                    }
                    self.reload_settings();
                    self.history.dirty = true;
                }
                JobResult::SenderAccounts(r) => self.settings.sender_accounts = Some(r),
                JobResult::EmailPreview(r) => {
                    self.busy = false;
                    match r {
                        Ok((preview, ready)) => self.modal = Modal::EmailPreview { preview: Box::new(preview), ready },
                        Err(e) => self.show_service_error(e, None),
                    }
                }
                JobResult::SmtpSent { invoice, result } => {
                    self.busy = false;
                    self.history.dirty = true;
                    match result {
                        Ok(note) => {
                            if let Some(last) = &mut self.last_result {
                                if last.invoice == invoice {
                                    last.email_note = Some(note.clone());
                                }
                            }
                            self.modal = Modal::None;
                            self.notify(note);
                        }
                        Err(e) => self.show_error("The email was not sent", format!("{e}\n\nThe invoice is saved. You can try again from the preview.")),
                    }
                }
                JobResult::SmtpPassword { key, result } => {
                    self.settings.smtp_busy = false;
                    match result {
                        Ok(saved) => self.settings.smtp_password_saved = Some((key, saved)),
                        Err(e) => {
                            self.settings.smtp_password_saved = Some((key, false));
                            self.settings.smtp_test = Some(Err(e));
                        }
                    }
                }
                JobResult::SmtpTest(r) => {
                    self.settings.smtp_busy = false;
                    self.settings.smtp_test = Some(r);
                }
            }
        }
    }

    pub fn show_service_error(&mut self, e: ServiceError, invoice: Option<Uuid>) {
        log::warn!("operation failed: {}", e.to_string().lines().next().unwrap_or_default());
        match e {
            ServiceError::Email(_, ref fallback) => {
                let (message, fallback) = (e.to_string(), fallback.clone());
                self.modal = Modal::EmailFailed { message, fallback, invoice: invoice.unwrap_or_default() };
            }
            ServiceError::Verification(_) => self.show_error("Verification failed — nothing was saved", e.to_string()),
            other => self.show_error("Could not complete the operation", other.to_string()),
        }
    }

    fn shortcuts(&mut self) {
        // egui matches Cmd+S logically even when Shift is held, so Cmd+Shift+S is consumed first.
        let (gen_email, save, new, import, print, prefs, find) = self.ctx.input_mut(|i| {
            let gen_email = i.consume_shortcut(&shortcut(Key::S, true));
            (
                gen_email,
                !gen_email && i.consume_shortcut(&shortcut(Key::S, false)),
                i.consume_shortcut(&shortcut(Key::N, false)),
                i.consume_shortcut(&shortcut(Key::O, false)),
                i.consume_shortcut(&shortcut(Key::P, false)),
                i.consume_shortcut(&shortcut(Key::Comma, false)),
                i.consume_shortcut(&shortcut(Key::F, false)),
            )
        });
        let email = false;
        if !matches!(self.modal, Modal::None) || self.onboarding.is_some() {
            return;
        }
        if new {
            self.screen = Screen::NewInvoice;
            if let Some(s) = self.service.clone() {
                self.editor.reset(&s, None);
            }
        }
        if (save || gen_email || email) && self.screen == Screen::NewInvoice {
            // Shortcuts only start generation; they never send mail and never overwrite files
            // (a name conflict always asks).
            self.start_generate(gen_email || email, None);
        }
        if import {
            self.history.request_import = true;
            self.screen = Screen::History;
        }
        if print {
            if let Some(path) = self.editor.preview_file() {
                widgets::open_path(&path);
            }
        }
        if prefs {
            self.screen = Screen::Settings;
        }
        if find {
            self.screen = Screen::History;
            self.history.focus_search = true;
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui);
        ui.add_space(6.0);
        ui.label(RichText::new("Invoice Generator").size(16.0).strong().color(p.text));
        ui.label(RichText::new("Monthly invoices, verified").size(12.0).color(p.secondary));
        ui.add_space(18.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        for (screen, label, hint) in [
            (Screen::NewInvoice, "New Invoice", "⌘N"),
            (Screen::History, "Invoice History", "⌘F"),
            (Screen::Settings, "Settings", "⌘,"),
        ] {
            if widgets::nav_item(ui, label, hint, self.screen == screen).clicked() {
                self.screen = screen;
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(4.0);
            if let Some(s) = &self.service {
                if let Some(v) = self.updates.offered().map(str::to_string) {
                    if widgets::primary_button(ui, &format!("Update to {v}"), true).on_hover_text("Settings › General › Updates").clicked() {
                        self.screen = Screen::Settings;
                        self.settings.tab = Some(settings::Tab::General);
                        self.settings.reveal_updates = true;
                    }
                    ui.add_space(6.0);
                }
                if let Ok(n) = s.suggested_number() {
                    ui.label(RichText::new(format!("Next invoice · #{n}")).size(11.5).color(p.secondary));
                }
            }
            if self.jobs.running > 0 {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Working…").size(12.0).color(p.secondary));
                });
            }
        });
    }

    fn modals(&mut self, ctx: &egui::Context) {
        let mut close = false;
        let mut next: Option<Box<dyn FnOnce(&mut App)>> = None;
        match &self.modal {
            Modal::None => {}
            Modal::Info { title, text } => {
                let (title, text) = (title.clone(), text.clone());
                widgets::modal(ctx, "info", |ui| {
                    ui.label(RichText::new(&title).size(18.0).strong());
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| ui.label(&text));
                    ui.add_space(8.0);
                    if widgets::primary_button(ui, "   OK   ", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape) || i.key_pressed(Key::Enter)) {
                        close = true;
                    }
                });
            }
            Modal::Conflict { existing, suggested, owner, action } => {
                let (existing, suggested, owner, action) = (existing.clone(), suggested.clone(), *owner, action.clone());
                widgets::modal(ctx, "conflict", |ui| {
                    ui.label(RichText::new("A file with this name already exists").size(18.0).strong());
                    ui.label(existing.display().to_string());
                    if let PendingExport::Generate { draft, .. } = &action {
                        ui.label(RichText::new(format!("Saving the invoice for {}.", draft.period)).strong());
                    }
                    if let Some(n) = owner {
                        ui.label(RichText::new(format!("It is the PDF of invoice {n}, so it is kept as it is.")).color(theme::palette(ui).warning));
                    }
                    ui.add_space(8.0);
                    let mut choice = None;
                    ui.horizontal(|ui| {
                        if owner.is_none() && widgets::secondary_button(ui, "Replace Existing File", true).clicked() {
                            choice = Some(ConflictResolution::ReplaceExisting);
                        }
                        if widgets::primary_button(ui, &format!("Save as “{suggested}”"), true).clicked() {
                            choice = Some(ConflictResolution::SaveAsNewVersion);
                        }
                        if widgets::link_button(ui, "Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                            close = true;
                        }
                    });
                    if let Some(c) = choice {
                        close = true;
                        next = Some(Box::new(move |app: &mut App| match action {
                            PendingExport::Generate { then_email, draft } => app.generate_draft(*draft, then_email, Some(c)),
                            PendingExport::Reexport { invoice, dir } => app.start_reexport(invoice, dir, Some(c)),
                        }));
                    }
                });
            }
            Modal::EmailFailed { message, fallback, invoice } => {
                let (message, fallback, invoice) = (message.clone(), fallback.clone(), *invoice);
                widgets::modal(ctx, "email-failed", |ui| {
                    ui.label(RichText::new("The email could not be prepared").size(18.0).strong());
                    ui.label("The invoice is saved. Nothing was sent.");
                    ui.add_space(6.0);
                    widgets::callout(ui, widgets::Tone::Warning, &message);
                    ui.add_space(8.0);
                    // Many people have no mail app at all, only Gmail in the browser: offer it directly.
                    let gmail_failed = message.contains("Gmail");
                    if fallback.is_some() && !gmail_failed {
                        widgets::callout_with(ui, widgets::Tone::Info, |ui| {
                            ui.label(RichText::new("Use Gmail in your browser instead?").strong());
                            ui.label("Gmail opens with the recipient, subject and text filled in. The PDF is selected in Finder and copied — paste it into the message with ⌘V.");
                            ui.horizontal_wrapped(|ui| {
                                if widgets::primary_button(ui, "Open in Gmail", true).clicked() {
                                    close = true;
                                    next = Some(Box::new(move |app: &mut App| app.start_email_with(invoice, invoice_core::model::EmailClientKind::GmailWeb, false)));
                                }
                                if widgets::secondary_button(ui, "Always Use Gmail in the Browser", true).clicked() {
                                    close = true;
                                    next = Some(Box::new(move |app: &mut App| app.start_email_with(invoice, invoice_core::model::EmailClientKind::GmailWeb, true)));
                                }
                            });
                        });
                        ui.add_space(8.0);
                    }
                    if let Some(fb) = &fallback {
                        ui.horizontal_wrapped(|ui| {
                            if widgets::secondary_button(ui, "Try Again", true).clicked() {
                                close = true;
                                next = Some(Box::new(move |app: &mut App| app.start_email(invoice, true)));
                            }
                            if widgets::secondary_button(ui, "Reveal PDF", true).clicked() {
                                widgets::reveal(&fb.attachment);
                            }
                            if widgets::secondary_button(ui, "Copy Subject", true).clicked() {
                                ui.ctx().copy_text(fb.subject.clone());
                            }
                            if widgets::secondary_button(ui, "Copy Body", true).clicked() {
                                ui.ctx().copy_text(fb.body.clone());
                            }
                        });
                    }
                    if widgets::link_button(ui, "Close").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        close = true;
                    }
                });
            }
            Modal::ConfirmDelete { invoice, number } => {
                let (invoice, number) = (*invoice, *number);
                widgets::modal(ctx, "delete", |ui| {
                    ui.label(RichText::new(format!("Delete invoice {number}?")).size(18.0).strong());
                    ui.label("Its revisions and the app's copy of the PDF are removed from the history. Exported files are not touched. The number will not be reused.");
                    ui.horizontal(|ui| {
                        if widgets::danger_button(ui, "Delete").clicked() {
                            close = true;
                            next = Some(Box::new(move |app: &mut App| {
                                match app.service().delete(invoice) {
                                    Ok(()) => app.notify(format!("Invoice {number} deleted.")),
                                    Err(e) => app.show_error("Delete failed", e.to_string()),
                                }
                                app.history.selected = None;
                                app.history.dirty = true;
                            }));
                        }
                        if widgets::link_button(ui, "Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                            close = true;
                        }
                    });
                });
            }
            Modal::EmailPreview { preview, ready } => {
                let (preview, ready) = (preview.clone(), ready.clone());
                let busy = self.busy;
                let smtp = preview.kind == invoice_core::model::EmailClientKind::Smtp;
                widgets::modal_sized(ctx, "email-preview", 680.0, |ui| {
                    let p = theme::palette(ui);
                    ui.label(RichText::new(format!("Email preview — Invoice {} · {}", preview.number, preview.period)).size(18.0).strong());
                    ui.label(RichText::new(if smtp { format!("Sends through {}", preview.client) } else { format!("Opens as a draft in {}. Nothing is sent until you press Send there.", preview.client) }).color(p.secondary));
                    ui.add_space(6.0);
                    let m = &preview.message;
                    let name = m.attachment.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                    crate::email_view::show(
                        ui,
                        &crate::email_view::EmailView { from: &m.sender_account, to: &m.to, cc: &m.cc, bcc: &m.bcc, subject: &m.subject, body: &m.body, attachment: &name, attachment_size: Some(preview.attachment_size) },
                        300.0,
                    );
                    ui.add_space(8.0);
                    if let Err(why) = &ready {
                        widgets::callout(ui, widgets::Tone::Warning, why);
                        ui.add_space(4.0);
                    }
                    ui.horizontal(|ui| {
                        let id = preview.invoice;
                        if smtp {
                            if widgets::primary_button(ui, &format!("Send to {}", m.to.join(", ")), ready.is_ok() && !busy).clicked() {
                                next = Some(Box::new(move |app: &mut App| app.start_smtp_send(id)));
                            }
                        } else if widgets::primary_button(ui, "Create Draft", !busy).clicked() {
                            close = true;
                            next = Some(Box::new(move |app: &mut App| app.start_email(id, true)));
                        }
                        if busy {
                            ui.spinner();
                        }
                        if widgets::link_button(ui, if smtp { "Cancel" } else { "Close" }).clicked() || (!busy && ui.input(|i| i.key_pressed(Key::Escape))) {
                            close = true;
                        }
                    });
                });
            }
            Modal::ConfirmEmail { invoice } => {
                let invoice = *invoice;
                widgets::modal(ctx, "confirm-email", |ui| {
                    ui.label(RichText::new("Create the email?").size(18.0).strong());
                    ui.label("A draft opens in your mail app for you to review and send.");
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, "Create Email", true).clicked() {
                            close = true;
                            next = Some(Box::new(move |app: &mut App| app.start_email(invoice, true)));
                        }
                        if widgets::link_button(ui, "Cancel").clicked() {
                            close = true;
                        }
                    });
                });
            }
            Modal::ConfirmRestore { path, summary } => {
                let (path, summary) = (path.clone(), summary.clone());
                widgets::modal(ctx, "restore", |ui| {
                    ui.label(RichText::new("Replace all data with this backup?").size(18.0).strong());
                    ui.label(&summary);
                    ui.label("Your current data is saved to a safety backup first.");
                    ui.horizontal(|ui| {
                        if widgets::danger_button(ui, "Restore").clicked() {
                            close = true;
                            next = Some(Box::new(move |app: &mut App| {
                                let service = app.service();
                                app.busy = true;
                                app.jobs.spawn(&service, move |s| {
                                    JobResult::Message(
                                        invoice_core::backup::restore(&path, &s.store)
                                            .map(|safety| format!("Backup restored. Your previous data was saved to {}.", safety.display()))
                                            .map_err(|e| e.to_string()),
                                    )
                                });
                            }));
                        }
                        if widgets::link_button(ui, "Cancel").clicked() {
                            close = true;
                        }
                    });
                });
            }
        }
        if close {
            self.modal = Modal::None;
        }
        if let Some(f) = next {
            f(self);
        }
    }
}

const CLIPBOARD_HINT_SECONDS: f64 = 20.0;

impl App {
    /// Once the window is up: confirm a just-installed update, and run the daily check when due.
    fn after_first_frame(&mut self) {
        if self.first_frame_done {
            return;
        }
        self.first_frame_done = true;
        if let Some(receipt) = self.update_receipt.take() {
            std::thread::spawn(move || {
                if let Err(e) = receipt.acknowledge() {
                    log::warn!("could not confirm the update: {e:#}");
                }
            });
            self.notify(format!("Updated to version {}.", crate::updates::VERSION));
        }
        self.maybe_check_for_updates();
    }

    /// The scheduled check (once a day, unless turned off). Records the time it ran.
    pub fn maybe_check_for_updates(&mut self) {
        if !self.updates.enabled || self.service.is_none() {
            return;
        }
        let now = invoice_core::store::now_unix();
        let g = &self.cached_settings.general;
        if !crate::updates::Updates::due(!g.update_checks_off, g.last_update_check, now) {
            return;
        }
        self.updates.check(false);
        let mut s = self.cached_settings.clone();
        s.general.last_update_check = now;
        if self.service().store.save_settings(&s).is_ok() {
            self.cached_settings = s;
        }
    }

    /// A small window above every other app (the browser or Spark is in front by then) saying the
    /// PDF is on the clipboard. It never takes focus, so ⌘V goes straight to the message.
    fn clipboard_hint_window(&mut self, ctx: &egui::Context) {
        let Some((name, shown)) = self.clipboard_hint.clone() else { return };
        let now = ctx.input(|i| i.time);
        if now - shown > CLIPBOARD_HINT_SECONDS {
            self.clipboard_hint = None;
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        let size = egui::vec2(420.0, 136.0);
        let monitor = ctx.input(|i| i.viewport().monitor_size).unwrap_or(egui::vec2(1440.0, 900.0));
        let builder = egui::ViewportBuilder::default()
            .with_title("PDF copied")
            .with_inner_size(size)
            .with_position(egui::pos2(monitor.x - size.x - 24.0, 36.0))
            .with_decorations(false)
            .with_resizable(false)
            .with_always_on_top()
            .with_active(false)
            .with_taskbar(false);
        let mut close = false;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("clipboard-hint"), builder, |ui, _| {
            let p = theme::palette(ui);
            egui::CentralPanel::default().frame(egui::Frame::new().fill(p.card).stroke(egui::Stroke::new(1.0, p.border)).inner_margin(egui::Margin::same(14))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    widgets::badge(ui, "PDF", p.on_accent, p.accent);
                    ui.label(RichText::new("The invoice PDF is on the clipboard").strong().color(p.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::close_button(ui, "Close this notice").clicked() {
                            close = true;
                        }
                    });
                });
                ui.label(RichText::new(format!("Click in the message and press ⌘V to attach “{name}”.")).color(p.secondary));
                ui.horizontal(|ui| {
                    let left = (CLIPBOARD_HINT_SECONDS - (now - shown)).ceil().max(0.0);
                    ui.label(RichText::new(format!("Closes in {left:.0} s")).size(11.5).color(p.secondary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::link_button(ui, "Dismiss").clicked() {
                            close = true;
                        }
                    });
                });
            });
            if ui.input(|i| i.viewport().close_requested()) {
                close = true;
            }
        });
        if close {
            self.clipboard_hint = None;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.show_rx.try_recv().is_ok() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        self.handle_jobs();
        self.after_first_frame();
        if self.updates.poll() {
            // The helper has the update: quit so it can swap the app and relaunch it.
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.clipboard_hint_window(&ctx);
        if let Some(err) = self.startup_error.clone() {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.heading("Invoice Generator could not open its data");
                ui.label(err);
                ui.label(format!("Data folder: {}", self.data_root.display()));
                ui.label("Your files were not changed. Restore a backup or move the folder aside, then restart the app.");
                if ui.button("Reveal Data Folder").clicked() {
                    widgets::reveal(&self.data_root);
                }
            });
            return;
        }
        self.shortcuts();

        if self.onboarding.is_some() {
            let p = theme::palette(ui);
            egui::CentralPanel::default().frame(egui::Frame::new().fill(p.window)).show(ui, |ui| onboarding::show(self, ui));
            self.modals(&ctx);
            return;
        }

        let p = theme::palette(ui);
        egui::Panel::left("sidebar")
            .resizable(false)
            .exact_size(220.0)
            .frame(egui::Frame::new().fill(p.sidebar).stroke(egui::Stroke::new(1.0, p.border)).inner_margin(egui::Margin::symmetric(14, 18)))
            .show(ui, |ui| self.sidebar(ui));
        if !self.startup_problems.is_empty() {
            let text = format!("Stored PDF check: {}", self.startup_problems.join("; "));
            egui::Panel::top("problems").frame(egui::Frame::new().fill(p.window).inner_margin(egui::Margin::symmetric(24, 10))).show(ui, |ui| widgets::callout(ui, widgets::Tone::Warning, &text));
        }
        let margin = if self.screen == Screen::NewInvoice { egui::Margin::ZERO } else { egui::Margin::symmetric(28, 22) };
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.window).inner_margin(margin)).show(ui, |ui| match self.screen {
            Screen::NewInvoice => new_invoice::show(self, ui),
            Screen::History => history::show(self, ui),
            Screen::Settings => settings::show(self, ui),
        });
        if let Some((text, until)) = self.toast.clone() {
            if ctx.input(|i| i.time) > until {
                self.toast = None;
            } else {
                egui::Area::new(egui::Id::new("toast")).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -80.0]).show(&ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_max_width(560.0);
                        ui.label(text);
                    });
                });
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            }
        }
        self.modals(&ctx);
    }

}
