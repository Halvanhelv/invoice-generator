//! Sending an invoice email over SMTP. Used only from the email preview, after the user presses
//! Send: generating an invoice never sends anything by itself.

use crate::email::EmailMessage;
use crate::model::{SmtpSecurity, SmtpSettings};
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SmtpError {
    #[error("SMTP is not set up: {0}")]
    NotConfigured(String),
    #[error("No SMTP password is saved for {0}. Enter it in Settings › Email.")]
    NoPassword(String),
    #[error("Could not build the message: {0}")]
    Message(String),
    #[error("The SMTP server refused the login. Check the username and password (Gmail needs an app password).")]
    Auth(String),
    #[error("Could not send through {server}: {reason}")]
    Send { server: String, reason: String },
}

/// Local relays (e.g. a bridge on this computer) may run without TLS; any other host must use TLS.
pub fn is_local_host(host: &str) -> bool {
    matches!(host.trim(), "localhost" | "127.0.0.1" | "::1" | "[::1]")
}

pub fn check_settings(s: &SmtpSettings) -> Result<(), SmtpError> {
    if s.host.trim().is_empty() {
        return Err(SmtpError::NotConfigured("enter the SMTP server".into()));
    }
    if s.port == 0 {
        return Err(SmtpError::NotConfigured("enter the SMTP port".into()));
    }
    if s.username.trim().is_empty() {
        return Err(SmtpError::NotConfigured("enter the SMTP username".into()));
    }
    if !crate::email::is_valid_address(s.from_address()) {
        return Err(SmtpError::NotConfigured(format!("“{}” is not a valid From address", s.from_address())));
    }
    Ok(())
}

fn transport(s: &SmtpSettings, password: &str) -> Result<SmtpTransport, SmtpError> {
    let host = s.host.trim();
    let creds = Credentials::new(s.username.trim().to_string(), password.to_string());
    let err = |e: lettre::transport::smtp::Error| SmtpError::Send { server: format!("{host}:{}", s.port), reason: e.to_string() };
    let builder = if is_local_host(host) {
        SmtpTransport::builder_dangerous(host)
    } else {
        match s.security {
            SmtpSecurity::SslTls => SmtpTransport::relay(host).map_err(err)?,
            SmtpSecurity::StartTls => SmtpTransport::starttls_relay(host).map_err(err)?,
        }
    };
    Ok(builder.port(s.port).credentials(creds).timeout(Some(Duration::from_secs(30))).build())
}

fn classify(s: &SmtpSettings, e: lettre::transport::smtp::Error) -> SmtpError {
    let reason = e.to_string();
    // 535 = authentication failed (Gmail: "Username and Password not accepted").
    if e.status().is_some_and(|c| c.to_string().starts_with("535")) || reason.contains("535") {
        return SmtpError::Auth(reason);
    }
    SmtpError::Send { server: format!("{}:{}", s.host.trim(), s.port), reason }
}

/// `Name <address>` mailbox for the From header.
pub fn from_mailbox(s: &SmtpSettings, display_name: &str) -> Result<Mailbox, SmtpError> {
    let addr = s.from_address().parse().map_err(|e| SmtpError::Message(format!("From address: {e}")))?;
    Ok(Mailbox::new(Some(display_name.trim().to_string()).filter(|n| !n.is_empty()), addr))
}

/// Builds the exact MIME message: plain-text body plus the verified PDF.
pub fn build_message(m: &EmailMessage, from: Mailbox, pdf: Vec<u8>) -> Result<Message, SmtpError> {
    let e = |e: &dyn std::fmt::Display| SmtpError::Message(e.to_string());
    let mut b = Message::builder().from(from).subject(m.subject.clone());
    for a in &m.to {
        b = b.to(a.parse().map_err(|x| e(&x))?);
    }
    for a in &m.cc {
        b = b.cc(a.parse().map_err(|x| e(&x))?);
    }
    for a in &m.bcc {
        b = b.bcc(a.parse().map_err(|x| e(&x))?);
    }
    let name = m.attachment.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| "invoice.pdf".into());
    let pdf_type = ContentType::parse("application/pdf").map_err(|x| e(&x))?;
    b.multipart(MultiPart::mixed().singlepart(SinglePart::plain(m.body.clone())).singlepart(Attachment::new(name).body(pdf, pdf_type)))
        .map_err(|x| e(&x))
}

pub fn send(s: &SmtpSettings, password: &str, message: &Message) -> Result<(), SmtpError> {
    let t = transport(s, password)?;
    t.send(message).map(|_| ()).map_err(|e| classify(s, e))
}

/// Connects and logs in without sending anything.
pub fn test_login(s: &SmtpSettings, password: &str) -> Result<(), SmtpError> {
    check_settings(s)?;
    let t = transport(s, password)?;
    match t.test_connection() {
        Ok(true) => Ok(()),
        Ok(false) => Err(SmtpError::Send { server: format!("{}:{}", s.host.trim(), s.port), reason: "the server did not respond".into() }),
        Err(e) => Err(classify(s, e)),
    }
}
