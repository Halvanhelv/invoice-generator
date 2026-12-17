//! Background work: slow or blocking operations never run on the UI thread.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use invoice_core::email::ComposeResult;
use invoice_core::import::ImportedInvoice;
use invoice_core::service::{GenerateOutcome, InvoiceService, ServiceError};
use uuid::Uuid;

pub enum JobResult {
    Preview { seq: u64, result: Result<(Vec<u8>, crate::preview::Page), String> },
    /// `draft` is what was generated, so a name conflict can be resolved for exactly that draft.
    Generated { result: Result<GenerateOutcome, ServiceError>, then_email: bool, draft: Box<invoice_core::validation::InvoiceDraft> },
    Email { invoice: Uuid, result: Result<ComposeResult, ServiceError> },
    Imported(Vec<(String, Result<ImportedInvoice, String>)>),
    Message(Result<String, String>),
    SenderAccounts(Result<Vec<invoice_core::email::MailSender>, String>),
    Exported(Result<GenerateOutcome, ServiceError>),
    /// The preview, and whether SMTP is ready to send (`Err` explains what is missing).
    EmailPreview(Result<(invoice_core::service::EmailPreview, Result<(), String>), ServiceError>),
    SmtpSent { invoice: Uuid, result: Result<String, ServiceError> },
    SmtpTest(Result<(), String>),
    /// Keychain state for an SMTP account key (the keychain may show a system prompt, so it is
    /// never touched on the UI thread).
    SmtpPassword { key: String, result: Result<bool, String> },
}

pub struct Jobs {
    tx: Sender<JobResult>,
    pub rx: Receiver<JobResult>,
    ctx: egui::Context,
    pub running: usize,
}

impl Jobs {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        Jobs { tx, rx, ctx, running: 0 }
    }

    pub fn spawn(&mut self, service: &Arc<InvoiceService>, work: impl FnOnce(&InvoiceService) -> JobResult + Send + 'static) {
        self.running += 1;
        let (tx, ctx, service) = (self.tx.clone(), self.ctx.clone(), service.clone());
        std::thread::spawn(move || {
            let r = work(&service);
            let _ = tx.send(r);
            ctx.request_repaint();
        });
    }

    pub fn try_recv(&mut self) -> Option<JobResult> {
        let r = self.rx.try_recv().ok();
        if r.is_some() {
            self.running = self.running.saturating_sub(1);
        }
        r
    }
}
