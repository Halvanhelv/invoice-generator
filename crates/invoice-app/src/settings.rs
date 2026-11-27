//! Settings. Payment details have their own edit → review → confirm flow.

use egui::RichText;
use invoice_core::model::*;
use invoice_core::money::Currency;
use invoice_core::templates;

use crate::app::{App, Modal};
use crate::jobs::JobResult;
use crate::{theme, widgets};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    General,
    Sender,
    Recipients,
    Payment,
    Invoice,
    Email,
    Data,
}

const TABS: [(Tab, &str, &str); 7] = [
    (Tab::General, "General", "Appearance and export folder"),
    (Tab::Sender, "Sender", "Your name, address and contacts"),
    (Tab::Recipients, "Recipients", "Clients you invoice"),
    (Tab::Payment, "Payment Details", "Bank details printed on every invoice"),
    (Tab::Invoice, "Invoice", "Product, numbering, file names"),
    (Tab::Email, "Email", "Mail app, recipient, templates"),
    (Tab::Data, "Data", "Storage, backup and restore"),
];

#[derive(Default)]
pub struct SettingsState {
    pub tab: Option<Tab>,
    pub working: Option<AppSettings>,
    pub payment_edit: Option<PaymentDetails>,
    pub payment_review: bool,
    pub payment_ack: bool,
    pub payment_changed: Option<Vec<(PaymentField, String, String)>>,
    pub sender_accounts: Option<Result<Vec<invoice_core::email::MailSender>, String>>,
    /// A load from Mail is running or done for this visit of the Email tab.
    pub sender_accounts_requested: bool,
    pub saved_note: Option<String>,
    /// Typed SMTP password; cleared once saved to the keychain. Never part of the settings.
    pub smtp_password_input: String,
    /// Whether a password is saved, for the account key it was checked for.
    pub smtp_password_saved: Option<(String, bool)>,
    pub smtp_test: Option<Result<(), String>>,
    pub smtp_busy: bool,
    /// Scroll the Updates card into view once (from the sidebar's "Update to …").
    pub reveal_updates: bool,
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let service = app.service();
    if app.settings.working.is_none() {
        app.settings.working = Some(app.cached_settings.clone());
    }
    let tab = app.settings.tab.unwrap_or(Tab::General);
    let p = theme::palette(ui);

    widgets::page_title(ui, "Settings", None);
    egui::Panel::left("settings-nav")
        .resizable(false)
        .exact_size(230.0)
        .frame(egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 16, top: 0, bottom: 0 }))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (t, label, _) in TABS {
                if widgets::nav_item(ui, label, "", tab == t).clicked() {
                    app.settings.tab = Some(t);
                    app.settings.saved_note = None;
                }
            }
        });

    let editable = !matches!(tab, Tab::Payment | Tab::Data);
    if editable {
        let w = app.settings.working.clone().unwrap();
        let dirty = w != app.cached_settings;
        egui::Panel::bottom("settings-save").frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 10))).show(ui, |ui| {
            ui.horizontal(|ui| {
                let problems = validate_tab(tab, &w);
                if widgets::primary_button(ui, "  Save  ", dirty && problems.is_empty()).clicked() {
                    match service.store.save_settings(&w) {
                        Ok(()) => {
                            app.settings.saved_note = Some("Saved. Invoices created earlier keep their original details.".into());
                            app.cached_settings = w.clone();
                            app.apply_appearance();
                            app.editor.revalidate(&service);
                        }
                        Err(e) => app.settings.saved_note = Some(e.to_string()),
                    }
                }
                if widgets::secondary_button(ui, "Revert", dirty).clicked() {
                    app.settings.working = Some(app.cached_settings.clone());
                }
                if dirty {
                    ui.label(RichText::new("Unsaved changes").size(12.5).color(p.warning));
                } else if let Some(n) = &app.settings.saved_note {
                    ui.label(RichText::new(n).size(12.5).color(p.secondary));
                }
            });
        });
    }

    egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(720.0);
            ui.spacing_mut().item_spacing.y = 12.0;
            let (_, label, subtitle) = TABS.iter().find(|t| t.0 == tab).copied().unwrap();
            ui.label(RichText::new(label).size(18.0).strong().color(p.text));
            ui.add_space(-8.0);
            widgets::secondary(ui, subtitle);
            match tab {
                Tab::Payment => payment(app, ui),
                Tab::Data => data(app, ui),
                _ => {
                    let mut w = app.settings.working.take().unwrap();
                    match tab {
                        Tab::General => general(app, ui, &mut w),
                        Tab::Sender => sender(ui, &mut w),
                        Tab::Recipients => recipients(ui, &mut w),
                        Tab::Invoice => invoice(ui, &mut w),
                        Tab::Email => email(app, ui, &mut w),
                        _ => {}
                    }
                    for pr in validate_tab(tab, &w) {
                        widgets::callout(ui, widgets::Tone::Danger, &pr);
                    }
                    app.settings.working = Some(w);
                }
            }
            ui.add_space(16.0);
        });
    });
}

fn validate_tab(tab: Tab, w: &AppSettings) -> Vec<String> {
    let mut problems = Vec::new();
    match tab {
        Tab::Sender if w.sender.full_name.trim().is_empty() => problems.push("Full Name is required.".into()),
        Tab::Recipients if w.recipients.iter().any(|r| r.company_name.trim().is_empty()) => problems.push("Every recipient needs a company name.".into()),
        Tab::Invoice => {
            let mut sample = std::collections::BTreeMap::new();
            for k in templates::FILENAME_VARIABLES {
                sample.insert(k, "x".to_string());
            }
            if let Err(e) = templates::filename(&w.invoice.filename_template, &sample) {
                problems.push(e.to_string());
            }
        }
        Tab::Email => {
            for (name, t) in [("Subject", &w.email.subject_template), ("Body", &w.email.body_template), ("Signature", &w.email.signature)] {
                if let Err(e) = templates::validate(t, &templates::ALL_VARIABLES) {
                    problems.push(format!("{name}: {e}"));
                }
            }
            for (name, list) in [("Fallback Recipient Email", &w.email.recipient_email), ("CC", &w.email.cc), ("BCC", &w.email.bcc)] {
                if let Err(e) = invoice_core::email::parse_addresses(list) {
                    problems.push(format!("{name}: {e}"));
                }
            }
        }
        _ => {}
    }
    problems
}

fn general(app: &mut App, ui: &mut egui::Ui, w: &mut AppSettings) {
    let p = theme::palette(ui);
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Appearance", Some("The invoice PDF always keeps its light design."));
        widgets::segmented(ui, &mut w.general.appearance, &[(Appearance::System, "System"), (Appearance::Light, "Light"), (Appearance::Dark, "Dark")]);
    });
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Export folder", Some("Where new invoice PDFs are saved."));
        let shown = if w.general.export_directory.is_empty() { "~/Documents/Invoices (default)".to_string() } else { w.general.export_directory.clone() };
        ui.label(RichText::new(shown).monospace().color(p.text));
        ui.horizontal(|ui| {
            if widgets::secondary_button(ui, "Choose Folder…", true).clicked() {
                if let Some(path) = widgets::pick_folder(&w.general.export_directory) {
                    w.general.export_directory = path.display().to_string();
                }
            }
            if !w.general.export_directory.is_empty() && widgets::link_button(ui, "Use default").clicked() {
                w.general.export_directory.clear();
            }
        });
    });
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Confirmations", None);
        ui.checkbox(&mut w.general.confirm_before_email, "Ask before creating the email");
    });
    updates_card(app, ui, w);
}

fn sender(ui: &mut egui::Ui, w: &mut AppSettings) {
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Personal", None);
        widgets::two_columns(
            ui,
            |ui| {
                widgets::text_field(ui, "Full Name", &mut w.sender.full_name);
            },
            |ui| {
                widgets::text_field(ui, "Legal Name", &mut w.sender.legal_name);
            },
        );
        widgets::multiline_field(ui, "Address", &mut w.sender.address, 2);
        widgets::text_field(ui, "Country", &mut w.sender.country);
    });
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Contact", None);
        widgets::two_columns(
            ui,
            |ui| {
                widgets::text_field(ui, "Email", &mut w.sender.email);
            },
            |ui| {
                widgets::text_field(ui, "Phone", &mut w.sender.phone);
            },
        );
    });
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Legal", None);
        widgets::text_field(ui, "Tax Identification Number", &mut w.sender.tax_id);
    });
}

fn recipients(ui: &mut egui::Ui, w: &mut AppSettings) {
    let p = theme::palette(ui);
    let mut action = None;
    let default = w.default_recipient().map(|r| r.id);
    for (i, r) in w.recipients.iter_mut().enumerate() {
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(if r.company_name.is_empty() { "New recipient" } else { &r.company_name }).size(15.5).strong());
                if default == Some(r.id) {
                    widgets::badge(ui, "Default", p.accent, p.accent_soft);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::link_button(ui, "Remove").clicked() {
                        action = Some((i, true));
                    }
                    if default != Some(r.id) && widgets::link_button(ui, "Make Default").clicked() {
                        action = Some((i, false));
                    }
                });
            });
            widgets::text_field(ui, "Company Name", &mut r.company_name);
            widgets::multiline_field(ui, "Address", &mut r.address, 2);
            widgets::two_columns(
                ui,
                |ui| {
                    widgets::text_field(ui, "Country", &mut r.country);
                },
                |ui| {
                    widgets::text_field(ui, "Email", &mut r.email);
                },
            );
            widgets::text_field(ui, "Contact Name", &mut r.contact_name);
        });
    }
    match action {
        Some((i, true)) => {
            w.recipients.remove(i);
        }
        Some((i, false)) => w.default_recipient_id = Some(w.recipients[i].id),
        None => {}
    }
    if widgets::secondary_button(ui, "+ Add Recipient", true).clicked() {
        w.recipients.push(RecipientProfile::default());
    }
}

fn invoice(ui: &mut egui::Ui, w: &mut AppSettings) {
    let p = theme::palette(ui);
    let mut quantity = w.invoice.quantity.normalize().to_string();
    let mut start = w.invoice.starting_invoice_number.to_string();
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Product", Some("Default line item for new invoices."));
        widgets::text_field(ui, "Product Title", &mut w.invoice.product_title);
        widgets::multiline_field(ui, "Product Description", &mut w.invoice.product_description, 2);
        ui.columns(2, |c| {
            widgets::text_field(&mut c[0], "Default Quantity", &mut quantity);
            widgets::field_label(&mut c[1], "Default Currency");
            egui::ComboBox::from_id_salt("def-currency").width(c[1].available_width()).selected_text(w.invoice.currency.code()).show_ui(&mut c[1], |ui| {
                for cur in Currency::ALL {
                    ui.selectable_value(&mut w.invoice.currency, cur, cur.code());
                }
            });
        });
    });
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Numbering", Some("The next number is one more than the highest ever used (deleted invoices included), and never below this one."));
        widgets::text_field(ui, "First Invoice Number", &mut start);
    });
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "File name", None);
        widgets::text_field(ui, "Filename Template", &mut w.invoice.filename_template);
        widgets::secondary(ui, format!("Variables: {}", templates::FILENAME_VARIABLES.map(|v| format!("{{{{{v}}}}}")).join("  ")));
        let mut sample = std::collections::BTreeMap::new();
        for (k, v) in [("month", "December"), ("year", "2026"), ("invoice_number", "39"), ("recipient_name", "Contact"), ("recipient_company", "Client"), ("amount", "1,000.00"), ("currency", "USD")] {
            sample.insert(k, v.to_string());
        }
        sample.insert("sender_name", w.sender.full_name.clone());
        sample.insert("sender_first_name", w.sender.first_name());
        sample.insert("sender_last_name", w.sender.last_name());
        if let Ok(n) = templates::filename(&w.invoice.filename_template, &sample) {
            ui.label(RichText::new(format!("Example: {n}")).color(p.text));
        }
    });
    if let Some(q) = invoice_core::money::parse_plain_decimal(&quantity).filter(|q| !q.is_sign_negative() && !q.is_zero()) {
        w.invoice.quantity = q;
    }
    // Tax is not used: always 0.
    w.invoice.tax_rate_percent = rust_decimal::Decimal::ZERO;
    if let Ok(n) = start.trim().parse::<i64>() {
        if n >= 1 {
            w.invoice.starting_invoice_number = n;
        }
    }
}

fn email(app: &mut App, ui: &mut egui::Ui, w: &mut AppSettings) {
    let p = theme::palette(ui);
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Mail app", None);
        egui::ComboBox::from_id_salt("client").width(ui.available_width()).height(420.0).selected_text(w.email.preferred_client.title()).show_ui(ui, |ui| {
            for k in EmailClientKind::available_on_this_platform() {
                let client = invoice_core::email::client_for(k);
                let mut label = k.title().to_string();
                if !client.is_available() {
                    label.push_str(" — not installed");
                } else if !invoice_core::email::verified(k) {
                    label.push_str(" — not verified on this Mac");
                }
                ui.selectable_value(&mut w.email.preferred_client, k, label);
            }
        });
        widgets::secondary(
            ui,
            match w.email.preferred_client {
                EmailClientKind::AppleMail => "Apple Mail: the draft is created with the PDF attached; the app confirms the attachment, recipients and subject.",
                EmailClientKind::GmailWeb => "Gmail: compose opens in your browser with recipient, subject and text. Browsers cannot take files from apps, so attach the PDF yourself: it is copied — paste with ⌘V — and shown in Finder. Put the Gmail address to use in Send From.",
                EmailClientKind::Spark => "Spark: with Triage access (Spark Pro) the draft is created with the PDF attached; otherwise the message opens and you paste the PDF with ⌘V.",
                EmailClientKind::Smtp => "SMTP: the app sends the email itself, after you check it in the preview and press Send. For Gmail use an app password.",
                EmailClientKind::Unsupported => "",
            },
        );
        if w.email.preferred_client == EmailClientKind::Smtp {
            // Sensible start: Gmail with the sender's own address.
            if w.email.smtp.username.trim().is_empty() && invoice_core::email::is_valid_address(w.sender.email.trim()) {
                w.email.smtp.username = w.sender.email.trim().to_string();
            }
        } else {
            sender_picker(app, ui, w, &p);
        }
    });
    if w.email.preferred_client == EmailClientKind::Smtp {
        smtp_card(app, ui, w, &p);
    }
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Recipient", None);
        widgets::text_field_with(ui, "Fallback Recipient Email", &mut w.email.recipient_email, "used only for a client without an email", false);
        widgets::secondary(ui, "Each invoice goes to its client's email (Settings › Recipients). This address is used only when that client has none.");
        widgets::two_columns(
            ui,
            |ui| {
                widgets::text_field(ui, "CC", &mut w.email.cc);
            },
            |ui| {
                widgets::text_field(ui, "BCC", &mut w.email.bcc);
            },
        );
    });
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Message", None);
        widgets::text_field(ui, "Subject Template", &mut w.email.subject_template);
        widgets::multiline_field(ui, "Body Template", &mut w.email.body_template, 6);
        widgets::multiline_field(ui, "Signature", &mut w.email.signature, 2);
        ui.checkbox(&mut w.email.append_signature, "Append the signature (turn off if your mail app adds its own)");
        widgets::secondary(ui, format!("Variables: {}", templates::ALL_VARIABLES.map(|v| format!("{{{{{v}}}}}")).join("  ")));
    });
    let sample = app.history.records.first().map(|r| r.latest.snapshot.clone()).or_else(|| app.editor.validation.as_ref().and_then(|v| v.snapshot.clone()));
    if let Some(mut s) = sample {
        s.email = w.email.clone();
        if let Ok((subject, body)) = invoice_core::email::subject_and_body(&s, s.totals().ok().as_ref(), &s.filename) {
            widgets::card(ui, |ui| {
                widgets::card_title(ui, "Preview", None);
                let to = if w.email.recipient_email.is_empty() { s.recipient.email.clone() } else { w.email.recipient_email.clone() };
                widgets::key_value(ui, "To", &to);
                widgets::key_value(ui, "Subject", &subject);
                widgets::key_value(ui, "Attachment", &s.filename);
                ui.separator();
                ui.label(body);
            });
        }
    }
}

fn payment(app: &mut App, ui: &mut egui::Ui) {
    let service = app.service();
    let stored = service.store.load_payment().unwrap_or_default();
    let p = theme::palette(ui);
    let st = &mut app.settings;
    let mut revalidate = false;
    match st.payment_edit.as_mut() {
        None => {
            widgets::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Current details").size(15.5).strong());
                    if stored.is_confirmed() {
                        widgets::badge(ui, &format!("Confirmed · v{}", stored.version), p.success, p.success_soft);
                    } else {
                        widgets::badge(ui, "Not confirmed", p.warning, p.warning_soft);
                    }
                });
                for f in PaymentField::ALL {
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(egui::vec2(170.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.set_min_width(170.0);
                            ui.label(RichText::new(f.title()).color(p.secondary));
                        });
                        ui.label(RichText::new(stored.details.get(f)).monospace().color(p.text));
                    });
                }
                widgets::secondary(ui, "Invoices created earlier keep the details they were created with.");
                if widgets::primary_button(ui, "Edit Payment Details…", true).clicked() {
                    st.payment_edit = Some(stored.details.clone());
                    st.payment_review = false;
                    st.payment_ack = false;
                    st.payment_changed = None;
                }
            });
            if let Some(changed) = &st.payment_changed {
                widgets::callout_with(ui, widgets::Tone::Success, |ui| {
                    ui.label(RichText::new("Saved. Changed fields:").strong().color(p.success));
                    if changed.is_empty() {
                        ui.label("Nothing changed.");
                    }
                    for (f, old, new) in changed {
                        ui.label(format!("{}: “{}” → “{}”", f.title(), old, new));
                    }
                });
            }
        }
        Some(edit) => {
            if !st.payment_review {
                let (mut review, mut cancel) = (false, false);
                widgets::card(ui, |ui| {
                    widgets::card_title(ui, "Edit", Some("Values are stored exactly as typed. Nothing is corrected automatically."));
                    for f in PaymentField::ALL {
                        widgets::text_field_with(ui, f.title(), edit.get_mut(f), "", true);
                    }
                    let issues = validate_payment(edit);
                    for i in &issues {
                        widgets::callout(ui, if i.is_blocking() { widgets::Tone::Danger } else { widgets::Tone::Warning }, &i.message());
                    }
                    ui.horizontal(|ui| {
                        review = widgets::primary_button(ui, "Review Changes…", !issues.iter().any(|i| i.is_blocking())).clicked();
                        cancel = widgets::secondary_button(ui, "Cancel", true).clicked();
                    });
                });
                if review {
                    st.payment_review = true;
                }
                if cancel {
                    st.payment_edit = None;
                }
            } else {
                let changed = edit.changed_fields(&stored.details);
                let new = edit.clone();
                let (mut confirm, mut back) = (false, false);
                widgets::card(ui, |ui| {
                    widgets::card_title(ui, "Review the changes", Some("Compare every character before confirming."));
                    if changed.is_empty() {
                        ui.label("No field changed.");
                    }
                    for f in &changed {
                        ui.label(RichText::new(f.title()).color(p.secondary));
                        ui.horizontal(|ui| {
                            widgets::badge(ui, "old", p.danger, p.danger_soft);
                            ui.label(RichText::new(stored.details.get(*f)).monospace().strikethrough());
                        });
                        ui.horizontal(|ui| {
                            widgets::badge(ui, "new", p.success, p.success_soft);
                            ui.label(RichText::new(new.get(*f)).monospace().strong());
                        });
                    }
                    for i in validate_payment(&new) {
                        widgets::callout(ui, widgets::Tone::Warning, &i.message());
                    }
                    ui.checkbox(&mut st.payment_ack, "I have checked every character of the new payment details");
                    ui.horizontal(|ui| {
                        confirm = widgets::primary_button(ui, "Confirm and Save", st.payment_ack).clicked();
                        back = widgets::secondary_button(ui, "Back", true).clicked();
                    });
                });
                if back {
                    st.payment_review = false;
                }
                if confirm {
                    match service.store.confirm_payment(&new, invoice_core::store::now_unix()) {
                        Ok(fields) => {
                            st.payment_changed = Some(fields.into_iter().map(|f| (f, stored.details.get(f).to_string(), new.get(f).to_string())).collect());
                            st.payment_edit = None;
                            revalidate = true;
                        }
                        Err(e) => st.payment_changed = Some(vec![(PaymentField::Iban, "save failed".into(), e.to_string())]),
                    }
                }
            }
        }
    }
    if revalidate {
        app.editor.revalidate(&service);
    }
}

fn data(app: &mut App, ui: &mut egui::Ui) {
    let service = app.service();
    let p = theme::palette(ui);
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Storage", Some("Everything is stored locally on this computer."));
        ui.label(RichText::new(service.store.paths.root.display().to_string()).monospace().color(p.text));
        ui.horizontal(|ui| {
            if widgets::secondary_button(ui, "Reveal Data Folder", true).clicked() {
                widgets::reveal(&service.store.paths.root);
            }
            if widgets::secondary_button(ui, "Check Stored PDFs", true).clicked() {
                let problems = service.store.check_stored_pdfs().unwrap_or_else(|e| vec![e.to_string()]);
                app.show_error("Stored PDF check", if problems.is_empty() { "Every stored PDF exists and matches its SHA-256 checksum.".into() } else { problems.join("\n") });
            }
        });
    });
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Backup", None);
        widgets::callout(ui, widgets::Tone::Warning, "A backup contains personal and financial data (addresses, bank details, invoices). Store it safely — it is never uploaded anywhere.");
        ui.horizontal(|ui| {
            if widgets::primary_button(ui, "Export Backup…", true).clicked() {
                if let Some(path) = rfd::FileDialog::new().set_file_name(format!("Invoice Generator {}.invoicebackup", invoice_core::dates::CalendarDate::today().iso())).save_file() {
                    app.busy = true;
                    app.jobs.spawn(&service, move |s| {
                        JobResult::Message(
                            invoice_core::backup::create(&s.store, &path)
                                .map(|sum| format!("Backup saved: {} invoices, {} PDFs.\n{}", sum.invoice_count, sum.file_count, path.display()))
                                .map_err(|e| e.to_string()),
                        )
                    });
                }
            }
            if widgets::secondary_button(ui, "Restore Backup…", true).clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("Invoice Generator backup", &["invoicebackup"]).pick_file() {
                    match invoice_core::backup::inspect(&path) {
                        Ok(sum) => {
                            app.modal = Modal::ConfirmRestore {
                                summary: format!("{}: {} invoices, {} PDFs, schema {}.", path.display(), sum.invoice_count, sum.file_count, sum.schema_version),
                                path,
                            }
                        }
                        Err(e) => app.show_error("This backup cannot be restored", e.to_string()),
                    }
                }
            }
        });
    });
}

/// "Send from": the accounts configured in Apple Mail, loaded automatically; other clients
/// (Gmail in the browser, Spark) take the address as text.
fn sender_picker(app: &mut App, ui: &mut egui::Ui, w: &mut AppSettings, p: &theme::Palette) {
    let uses_mail = cfg!(target_os = "macos") && w.email.preferred_client == EmailClientKind::AppleMail;
    if uses_mail && !app.settings.sender_accounts_requested {
        app.settings.sender_accounts_requested = true;
        let service = app.service();
        app.jobs.spawn(&service, |s| JobResult::SenderAccounts(s.mail_senders().map_err(|e| e.to_string())));
    }
    widgets::two_columns(
        ui,
        |ui| {
            if !uses_mail {
                widgets::text_field_with(ui, "Send From", &mut w.email.preferred_sender_account, "mail app default", false);
                return;
            }
            widgets::field_label(ui, "Send From");
            let current = w.email.preferred_sender_account.clone();
            let selected = if current.trim().is_empty() { "Mail default account".to_string() } else { current.clone() };
            let list = match &app.settings.sender_accounts {
                Some(Ok(l)) => l.clone(),
                _ => Vec::new(),
            };
            let r = egui::ComboBox::from_id_salt("send-from").width(ui.available_width()).height(360.0).wrap_mode(egui::TextWrapMode::Truncate).selected_text(selected).show_ui(ui, |ui| {
                ui.selectable_value(&mut w.email.preferred_sender_account, String::new(), "Mail default account");
                for s in &list {
                    let label = match &s.outgoing_server {
                        Some(_) => s.address.clone(),
                        None => format!("{}  — no outgoing server", s.address),
                    };
                    ui.selectable_value(&mut w.email.preferred_sender_account, s.address.clone(), label);
                }
                // A saved address Mail no longer has stays visible so it is not silently lost.
                if !current.is_empty() && !list.iter().any(|s| s.address == current) {
                    ui.selectable_value(&mut w.email.preferred_sender_account, current.clone(), format!("{current}  — not in Mail"));
                }
            });
            r.response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, "Send From"));
        },
        |ui| {
            widgets::text_field(ui, "Sender Display Name", &mut w.email.sender_display_name);
        },
    );
    if !uses_mail {
        return;
    }
    let chosen = w.email.preferred_sender_account.clone();
    match app.settings.sender_accounts.clone() {
        None => widgets::secondary(ui, "Loading accounts from Mail…"),
        Some(Err(e)) => {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("Could not read Mail accounts: {e}")).color(p.danger));
                if widgets::link_button(ui, "Try again").clicked() {
                    app.settings.sender_accounts = None;
                    app.settings.sender_accounts_requested = false;
                }
            });
        }
        Some(Ok(list)) => {
            if let Some(s) = list.iter().find(|s| s.address == chosen) {
                match &s.outgoing_server {
                    Some(server) => widgets::secondary(ui, &format!("Sends through {server}.")),
                    None => widgets::callout(
                        ui,
                        widgets::Tone::Warning,
                        "Mail has no outgoing server selected for this account, so it cannot send from it. Choose another account, or pick a server in Mail → Settings → Accounts → Server Settings.",
                    ),
                }
            } else if chosen.trim().is_empty() {
                widgets::secondary(ui, "Mail decides which account to send from. Choose one to always send invoices from the same address.");
            }
        }
    }
}

fn smtp_card(app: &mut App, ui: &mut egui::Ui, w: &mut AppSettings, p: &theme::Palette) {
    use invoice_core::model::{GMAIL_APP_PASSWORDS_URL, GMAIL_SMTP_HOST, SmtpSecurity};
    let service = app.service();
    // Password state for the account in the form (host + username), refreshed when either changes.
    let key = invoice_core::secrets::smtp_key(&w.email.smtp.username, &w.email.smtp.host);
    let checked = app.settings.smtp_password_saved.as_ref().is_some_and(|(k, _)| k == &key);
    if !checked && !app.settings.smtp_busy {
        // The keychain may ask for permission: never on the UI thread.
        app.settings.smtp_busy = true;
        app.settings.smtp_test = None;
        let (smtp, k) = (w.email.smtp.clone(), key.clone());
        app.jobs.spawn(&service, move |s| JobResult::SmtpPassword { key: k, result: Ok(s.smtp_password_saved(&smtp)) });
    }
    let saved = checked && app.settings.smtp_password_saved.as_ref().is_some_and(|(_, s)| *s);
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "SMTP account", Some("Gmail is filled in by default — add your app password and you are done."));
        widgets::two_columns(
            ui,
            |ui| {
                widgets::text_field(ui, "SMTP Server", &mut w.email.smtp.host);
            },
            |ui| {
                ui.columns(2, |c| {
                    widgets::field_label(&mut c[0], "Port");
                    let mut port = w.email.smtp.port.to_string();
                    let r = c[0].add(egui::TextEdit::singleline(&mut port).margin(egui::Margin::symmetric(10, 8)).desired_width(f32::INFINITY));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Port"));
                    if r.changed() {
                        w.email.smtp.port = port.trim().parse().unwrap_or(0);
                    }
                    widgets::field_label(&mut c[1], "Security");
                    let before = w.email.smtp.security;
                    egui::ComboBox::from_id_salt("smtp-security").width(c[1].available_width()).selected_text(w.email.smtp.security.title()).show_ui(&mut c[1], |ui| {
                        for sec in [SmtpSecurity::SslTls, SmtpSecurity::StartTls] {
                            ui.selectable_value(&mut w.email.smtp.security, sec, sec.title());
                        }
                    });
                    if before != w.email.smtp.security && w.email.smtp.port == before.default_port() {
                        w.email.smtp.port = w.email.smtp.security.default_port();
                    }
                });
            },
        );
        widgets::two_columns(
            ui,
            |ui| {
                widgets::text_field_with(ui, "Username", &mut w.email.smtp.username, "you@gmail.com", false);
            },
            |ui| {
                widgets::text_field_with(ui, "From Address", &mut w.email.smtp.from_address, "same as username", false);
            },
        );
        widgets::field_label(ui, "Password");
        ui.horizontal(|ui| {
            let hint = if saved { "•••••••• saved in the keychain — type to replace" } else { "app password" };
            let r = ui.add(
                egui::TextEdit::singleline(&mut app.settings.smtp_password_input)
                    .password(true)
                    .hint_text(hint)
                    .margin(egui::Margin::symmetric(10, 8))
                    .desired_width((ui.available_width() - 260.0).max(160.0)),
            );
            r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "SMTP Password"));
            let can_save = !app.settings.smtp_password_input.trim().is_empty() && !w.email.smtp.username.trim().is_empty() && !app.settings.smtp_busy;
            if widgets::primary_button(ui, "Save Password", can_save).clicked() {
                let pw = std::mem::take(&mut app.settings.smtp_password_input);
                let (smtp, k) = (w.email.smtp.clone(), key.clone());
                app.settings.smtp_busy = true;
                app.settings.smtp_test = None;
                app.jobs.spawn(&service, move |s| JobResult::SmtpPassword { key: k, result: s.save_smtp_password(&smtp, &pw).map(|_| true).map_err(|e| e.to_string()) });
            }
            if saved && !app.settings.smtp_busy && widgets::link_button(ui, "Forget").clicked() {
                let (smtp, k) = (w.email.smtp.clone(), key.clone());
                app.settings.smtp_busy = true;
                app.settings.smtp_test = None;
                app.jobs.spawn(&service, move |s| JobResult::SmtpPassword { key: k, result: s.forget_smtp_password(&smtp).map(|_| false).map_err(|e| e.to_string()) });
            }
        });
        if w.email.smtp.host.trim().eq_ignore_ascii_case(GMAIL_SMTP_HOST) {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(RichText::new("Gmail needs an app password, not your normal one (2-Step Verification must be on).").size(12.5).color(p.secondary));
                if widgets::link_button(ui, "Create an app password in your Google Account →").clicked() {
                    widgets::open_path(std::path::Path::new(GMAIL_APP_PASSWORDS_URL));
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            let can_test = saved && !app.settings.smtp_busy;
            if widgets::secondary_button(ui, "Test Login", can_test).on_hover_text("Connects and logs in. Sends nothing.").clicked() {
                app.settings.smtp_busy = true;
                app.settings.smtp_test = None;
                let smtp = w.email.smtp.clone();
                app.jobs.spawn(&service, move |s| JobResult::SmtpTest(s.test_smtp(&smtp).map_err(|e| e.to_string())));
            }
            if app.settings.smtp_busy {
                ui.spinner();
            }
            match &app.settings.smtp_test {
                Some(Ok(())) => {
                    ui.label(RichText::new("✓ Logged in — the account works.").color(p.success));
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(p.danger));
                }
                None if !checked => {
                    ui.label(RichText::new("Checking the keychain… (macOS may ask you to allow access)").color(p.secondary));
                }
                None if !saved => {
                    ui.label(RichText::new("No password saved yet.").color(p.secondary));
                }
                None => {}
            }
        });
        if !invoice_core::smtp::is_local_host(&w.email.smtp.host) {
            widgets::secondary(ui, "The connection is always encrypted. The password is stored only in the system keychain — never in the app's data or backups.");
        }
    });
}

fn updates_card(app: &mut App, ui: &mut egui::Ui, w: &mut AppSettings) {
    use crate::updates::{State, VERSION};
    let p = theme::palette(ui);
    widgets::card(ui, |ui| {
        widgets::card_title(ui, "Updates", Some("New versions come from the app's GitHub releases. Each one is checked against the publisher's signature before it is installed."));
        if std::mem::take(&mut app.settings.reveal_updates) {
            ui.scroll_to_cursor(Some(egui::Align::TOP));
        }
        ui.label(RichText::new(format!("Version {VERSION}")).color(p.text));
        let mut automatic = !w.general.update_checks_off;
        if ui.checkbox(&mut automatic, "Check for updates automatically (once a day)").changed() {
            w.general.update_checks_off = !automatic;
        }
        if !app.updates.enabled {
            widgets::secondary(ui, "Updates are off in test mode.");
            return;
        }
        ui.add_space(4.0);
        let mut action = None;
        match &app.updates.state {
            State::Idle => {
                if widgets::secondary_button(ui, "Check for Updates", true).clicked() {
                    action = Some("check");
                }
            }
            State::Checking => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Checking for updates…").color(p.secondary));
                });
            }
            State::UpToDate => {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("✓ You have the latest version ({VERSION}).")).color(p.success));
                    if widgets::link_button(ui, "Check Again").clicked() {
                        action = Some("check");
                    }
                });
            }
            State::Available { release, blocked } => {
                widgets::callout_with(ui, widgets::Tone::Info, |ui| {
                    ui.label(RichText::new(format!("Version {} is available", release.version)).strong());
                    match blocked {
                        None => {
                            ui.label("It is downloaded, verified, and installed when you restart. Your data stays as it is.");
                            ui.horizontal_wrapped(|ui| {
                                if widgets::primary_button(ui, "Download Update", true).clicked() {
                                    action = Some("download");
                                }
                                if widgets::link_button(ui, "What's New").clicked() {
                                    widgets::open_path(std::path::Path::new(&release.url));
                                }
                            });
                        }
                        Some(reason) => {
                            ui.label(format!("This copy can't update itself: {reason}. Download it from the release page."));
                            if widgets::primary_button(ui, "Open Release Page", true).clicked() {
                                widgets::open_path(std::path::Path::new(&release.url));
                            }
                        }
                    }
                });
            }
            State::Downloading { version, received, total } => {
                let fraction = if *total > 0 { *received as f32 / *total as f32 } else { 0.0 };
                ui.label(RichText::new(format!("Downloading version {version}…")).color(p.text));
                ui.add(egui::ProgressBar::new(fraction).show_percentage().desired_width(ui.available_width().min(420.0)));
                if fraction >= 1.0 {
                    widgets::secondary(ui, "Verifying the download…");
                }
            }
            State::Ready { version, .. } => {
                widgets::callout_with(ui, widgets::Tone::Success, |ui| {
                    ui.label(RichText::new(format!("Version {version} is ready")).strong());
                    ui.label("The app restarts into the new version. If it does not start, the current version comes back.");
                    let can = !app.busy;
                    if widgets::primary_button(ui, "Restart to Update", can).on_disabled_hover_text("Wait until the current operation finishes.").clicked() {
                        action = Some("restart");
                    }
                });
            }
            State::Restarting => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Installing the update…").color(p.secondary));
                });
            }
            State::Failed(e) => {
                widgets::callout(ui, widgets::Tone::Warning, &format!("The update check or download failed: {e}"));
                if widgets::secondary_button(ui, "Try Again", true).clicked() {
                    action = Some("check");
                }
            }
        }
        match action {
            Some("check") => app.updates.check(true),
            Some("download") => app.updates.download(),
            Some("restart") => app.updates.restart(),
            _ => {}
        }
    });
}
