//! Invoice Generator — desktop app (macOS and Linux). The binary only calls `run`.

pub mod app;
pub mod email_view;
pub mod history;
pub mod jobs;
pub mod new_invoice;
pub mod onboarding;
pub mod preview;
pub mod settings;
pub mod theme;
pub mod updates;
pub mod widgets;

use std::path::PathBuf;
use std::sync::Arc;

use invoice_core::email::{ClientError, ComposeResult, EmailClient, EmailMessage};
use invoice_core::pdf::PdfGenerator;
use invoice_core::pdf::fonts::FontSet;
use invoice_core::service::InvoiceService;
use invoice_core::store::{AppPaths, Store};

pub const APP_ID: &str = "dev.local.InvoiceGenerator";
const DIRS: fastframe_dirs::App = fastframe_dirs::App::new("invoice-generator", "dev", "local", "Invoice Generator");

/// Command-line options (used by automated tests and for portable data folders).
pub struct Options {
    /// Keep all data in this folder instead of the platform's per-user folder.
    pub data_dir: Option<PathBuf>,
    /// Replace real mail clients with a recorder (UI tests must never open a real mail app).
    pub mock_email: bool,
}

pub fn parse_options(arguments: &[std::ffi::OsString]) -> Options {
    let mut o = Options { data_dir: std::env::var_os("INVOICE_GENERATOR_DATA_DIR").map(PathBuf::from), mock_email: false };
    let mut args = arguments.iter().skip(1).map(|a| a.to_string_lossy().to_string());
    while let Some(a) = args.next() {
        match a.as_str() {
            "--data-dir" => o.data_dir = args.next().map(PathBuf::from),
            "--mock-email" => o.mock_email = true,
            _ => {}
        }
    }
    o
}

/// Records messages instead of opening a mail client. Never sends anything anywhere.
pub struct RecordingClient {
    pub log_file: PathBuf,
    pub kind: invoice_core::model::EmailClientKind,
}

impl EmailClient for RecordingClient {
    fn name(&self) -> String {
        "Test recorder".into()
    }
    fn is_available(&self) -> bool {
        true
    }
    fn compose(&self, m: &EmailMessage) -> Result<ComposeResult, ClientError> {
        let line = format!("client={:?} to={:?} from={:?} subject={:?} attachment={}\n", self.kind, m.to, m.sender_account, m.subject, m.attachment.display());
        use std::io::Write;
        std::fs::OpenOptions::new().create(true).append(true).open(&self.log_file).and_then(|mut f| f.write_all(line.as_bytes())).map_err(|e| ClientError::Failed(e.to_string()))?;
        // Like the real Gmail/Spark adapters, the manual-paste options report the PDF on the clipboard.
        let manual = matches!(self.kind, invoice_core::model::EmailClientKind::GmailWeb | invoice_core::model::EmailClientKind::Spark);
        Ok(ComposeResult {
            client: self.name(),
            attachment_confirmed: !manual,
            note: "Recorded (test mode).".into(),
            pdf_on_clipboard: manual.then(|| m.attachment.file_name().unwrap_or_default().to_string_lossy().to_string()),
        })
    }
    fn senders(&self) -> Result<Vec<invoice_core::email::MailSender>, ClientError> {
        use invoice_core::email::MailSender;
        Ok(vec![
            MailSender { address: "Test Sender <sender@example.com>".into(), outgoing_server: Some("smtp.example.com:465".into()) },
            MailSender { address: "Test Sender <no-smtp@example.com>".into(), outgoing_server: None },
        ])
    }
}

/// Test double for a computer where Apple Mail was never set up.
pub struct NoMailApp;

impl EmailClient for NoMailApp {
    fn name(&self) -> String {
        "Apple Mail".into()
    }
    fn is_available(&self) -> bool {
        true
    }
    fn compose(&self, _: &EmailMessage) -> Result<ComposeResult, ClientError> {
        Err(ClientError::NoAccounts("Apple Mail".into()))
    }
}

pub fn build_service(root: PathBuf, mock_email: bool) -> Result<InvoiceService, String> {
    let store = Store::open(AppPaths::new(&root)).map_err(|e| e.to_string())?;
    let fonts = FontSet::standard();
    let generator = Arc::new(PdfGenerator::new(fonts));
    if mock_email {
        let log_file = root.join("mock-email.log");
        let smtp_log = log_file.clone();
        Ok(InvoiceService::with(
            store,
            generator,
            Box::new(move |kind| {
                // Test mode for "no mail app on this computer": a `mock-no-mail-app` file in the data folder.
                let no_mail_app = log_file.parent().is_some_and(|d| d.join("mock-no-mail-app").exists());
                if no_mail_app && kind == invoice_core::model::EmailClientKind::AppleMail {
                    Box::new(NoMailApp) as Box<dyn EmailClient>
                } else {
                    Box::new(RecordingClient { log_file: log_file.clone(), kind })
                }
            }),
            Box::new(|| (invoice_core::dates::CalendarDate::today(), invoice_core::store::now_unix())),
        )
        .with_smtp(Box::new(move |s, _password, message| {
            // Test mode: record what would be sent; nothing leaves the computer. The password is never logged.
            let line = match message {
                Some(m) => format!("smtp-send server={}:{} envelope={:?}\n", s.host, s.port, m.envelope()),
                None => format!("smtp-login server={}:{}\n", s.host, s.port),
            };
            use std::io::Write;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&smtp_log)
                .and_then(|mut f| f.write_all(line.as_bytes()))
                .map_err(|e| invoice_core::smtp::SmtpError::Send { server: s.host.clone(), reason: e.to_string() })
        })))
    } else {
        Ok(InvoiceService::new(store, generator))
    }
}

pub fn run() -> eframe::Result {
    // First, before logging or the single-instance lock: the update helper is a copy of this
    // program started with `--apply-update`; `intercept` runs it and exits.
    let launch = fastframe_update::intercept(&updates::CONFIG);
    // The previous version's helper checks a download with `--version` before installing it.
    if launch.arguments.iter().any(|a| a == "--version") {
        println!("{} {}", updates::SLUG, updates::VERSION);
        return Ok(());
    }
    let options = parse_options(&launch.arguments);
    // The new version is relaunched with the same options (the data folder, test mode).
    let relaunch: Vec<String> = launch.arguments.iter().skip(1).map(|a| a.to_string_lossy().to_string()).collect();
    let data_root = match &options.data_dir {
        Some(d) => d.clone(),
        None => DIRS.installed().map(|d| d.state).unwrap_or_else(|| PathBuf::from("Invoice Generator data")),
    };
    let _ = std::fs::create_dir_all(&data_root);
    // Logs never contain invoice contents, bank details or email text: the app only logs events.
    let _ = fastframe_log::Logging::new("invoice-generator", env!("CARGO_PKG_VERSION"))
        .filter("warn,invoice_generator=info")
        .file(data_root.join("invoice-generator.log"))
        .panic_log(data_root.join("panic.log"))
        .init();

    // One running copy per data folder: a second launch brings the first window forward.
    // Short slot names: the socket path must fit in 104 bytes under macOS $TMPDIR.
    let slot = if options.data_dir.is_some() { fastframe_instance::Slot::new("invgen").scoped("d") } else { fastframe_instance::Slot::new("invgen") };
    let (show_tx, show_rx) = std::sync::mpsc::channel::<()>();
    let _guard = match slot.claim("show", move |request| {
        (request == "show").then(|| {
            let _ = show_tx.send(());
            "ok".to_owned()
        })
    }) {
        fastframe_instance::Claim::First(guard) => Some(guard),
        _ => {
            log::info!("another copy is running; asked it to show its window");
            return Ok(());
        }
    };

    let service = build_service(data_root.clone(), options.mock_email);
    let native = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Invoice Generator")
            .with_app_id(APP_ID)
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([1100.0, 700.0])
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).unwrap_or_default())
            .with_drag_and_drop(true),
        persist_window: true,
        ..Default::default()
    };
    eframe::run_native(
        "Invoice Generator",
        native,
        Box::new(move |cc| {
            let mut fonts = fastframe_fonts::FontSetup::default().definitions();
            let rendering = fastframe_text::detect();
            rendering.apply_to(&mut fonts);
            cc.egui_ctx.set_fonts(fonts);
            cc.egui_ctx.all_styles_mut(|style| rendering.apply_to_visuals(&mut style.visuals));
            theme::install(&cc.egui_ctx);
            let mut app = app::App::new(cc.egui_ctx.clone(), service, data_root, show_rx);
            app.updates = updates::Updates::new(cc.egui_ctx.clone(), !options.mock_email, relaunch);
            app.update_receipt = launch.receipt;
            if let Some(error) = launch.error {
                log::warn!("update rolled back: {}", launch.failure.unwrap_or_default());
                app.modal = app::Modal::Info { title: "The update was not installed".into(), text: format!("{error}\n\nThe previous version is running, with all your data.") };
            }
            Ok(Box::new(app))
        }),
    )
}
