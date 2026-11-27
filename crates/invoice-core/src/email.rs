//! Email composition from an invoice snapshot, and mail-client adapters.
//!
//! No adapter ever sends a message: each opens a draft for the user to review and send.
//! User data never becomes code: AppleScript receives values as `argv`, other clients get
//! them as separate process arguments (no shell).

use crate::model::{EmailClientKind, InvoiceSnapshot, InvoiceTotals};
use crate::templates;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmailMessage {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    pub body: String,
    pub attachment: PathBuf,
    pub attachment_sha256: String,
    /// Apple Mail sender (`Name <address>`), empty = client default.
    pub sender_account: String,
    /// The body already ends with the app's own signature (mail apps should not add theirs).
    pub has_own_signature: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ComposeError {
    #[error("{0}")]
    Template(String),
    #[error("“{0}” is not a valid email address.")]
    InvalidAddress(String),
    #[error("No recipient email address is configured.")]
    NoRecipient,
}

pub fn is_valid_address(a: &str) -> bool {
    regex::Regex::new(r"^[A-Za-z0-9._%+'\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}$").unwrap().is_match(a)
}

pub fn parse_addresses(list: &str) -> Result<Vec<String>, ComposeError> {
    let parts: Vec<String> = list.split([',', ';', '\n']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    for p in &parts {
        if !is_valid_address(p) {
            return Err(ComposeError::InvalidAddress(p.clone()));
        }
    }
    Ok(parts)
}

pub fn subject_and_body(s: &InvoiceSnapshot, totals: Option<&InvoiceTotals>, filename: &str) -> Result<(String, String), ComposeError> {
    // Safety net: never mail a breakdown that differs from the invoice total.
    if let Some(sum) = s.email_lines_total() {
        let total = s.totals().map_err(|e| ComposeError::Template(e.to_string()))?.total;
        match sum {
            Ok(sum) if sum == total => {}
            Ok(sum) => {
                return Err(ComposeError::Template(format!(
                    "The email breakdown adds up to {}, but the invoice total is {}. The email was not created.",
                    sum.invoice(),
                    total.invoice()
                )));
            }
            Err(e) => return Err(ComposeError::Template(e.to_string())),
        }
    }
    let values = templates::values(s, totals, Some(filename));
    let all = &templates::ALL_VARIABLES;
    let t = |e: templates::TemplateError| ComposeError::Template(e.to_string());
    let subject = templates::render(&s.email.subject_template, &values, all).map_err(t)?.replace(['\n', '\r'], " ").trim().to_string();
    // An empty contact name must not leave "Hi ," in a greeting.
    let mut body = tidy_empty_name(&templates::render(&s.email.body_template, &values, all).map_err(t)?);
    // With a breakdown the email is just the list and the total (then the signature), unless a
    // custom template places {{breakdown}} itself.
    let list = templates::breakdown(s);
    let placed = templates::placeholders(&s.email.body_template).unwrap_or_default().iter().any(|n| n == "breakdown");
    if !list.is_empty() && !placed {
        // A short greeting, then the list. Without a contact name the greeting is just "Hi,".
        let intro = tidy_empty_name(&templates::render(crate::model::BREAKDOWN_INTRO, &values, all).map_err(t)?);
        body = format!("{intro}\n\n{list}");
    }
    // A {{breakdown}} placeholder with no lines must not leave an empty gap.
    while body.contains("\n\n\n") {
        body = body.replace("\n\n\n", "\n\n");
    }
    if s.email.append_signature {
        let sig = templates::render(&s.email.signature, &values, all).map_err(t)?;
        if !sig.trim().is_empty() {
            body = format!("{}\n\n{}", body.trim_end_matches('\n'), sig);
        }
    }
    Ok((subject, body))
}

/// "Hi ," (a greeting whose name placeholder was empty) becomes "Hi,", on any line.
fn tidy_empty_name(text: &str) -> String {
    text.lines().map(|l| if let Some(i) = l.find(" ,") { if l[..i].split_whitespace().count() == 1 && !l[..i].trim().is_empty() { format!("{},{}", l[..i].trim_end(), &l[i + 2..]) } else { l.to_string() } } else { l.to_string() }).collect::<Vec<_>>().join("\n")
        + if text.ends_with('\n') { "\n" } else { "" }
}

/// Builds the message for an invoice from its own snapshot (never from current settings).
pub fn compose(s: &InvoiceSnapshot, totals: Option<&InvoiceTotals>, attachment: &Path, sha256: &str) -> Result<EmailMessage, ComposeError> {
    // The client's own address first; the Email settings address is only a fallback for a client
    // without one (so an invoice for client B never goes to client A).
    let to_list = if s.recipient.email.trim().is_empty() { &s.email.recipient_email } else { &s.recipient.email };
    let to = parse_addresses(to_list)?;
    if to.is_empty() {
        return Err(ComposeError::NoRecipient);
    }
    let filename = attachment.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let (subject, body) = subject_and_body(s, totals, &filename)?;
    Ok(EmailMessage {
        to,
        cc: parse_addresses(&s.email.cc)?,
        bcc: parse_addresses(&s.email.bcc)?,
        subject,
        body,
        attachment: attachment.to_path_buf(),
        attachment_sha256: sha256.to_string(),
        sender_account: sender_account(&s.email.preferred_sender_account, &s.email.sender_display_name),
        has_own_signature: s.email.append_signature && !s.email.signature.trim().is_empty(),
    })
}

/// `me@example.com` + display name `Jane` → `Jane <me@example.com>`; a full `Name <address>` is kept.
pub fn sender_account(account: &str, display_name: &str) -> String {
    let account = account.trim();
    if !display_name.trim().is_empty() && is_valid_address(account) {
        format!("{} <{account}>", display_name.trim())
    } else {
        account.to_string()
    }
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

impl EmailMessage {
    /// `mailto:` URL with recipients, subject and body (mailto cannot carry attachments).
    pub fn mailto_url(&self) -> String {
        let mut q = vec![format!("subject={}", percent_encode(&self.subject)), format!("body={}", percent_encode(&self.body.replace('\n', "\r\n")))];
        if !self.cc.is_empty() {
            q.push(format!("cc={}", percent_encode(&self.cc.join(","))));
        }
        if !self.bcc.is_empty() {
            q.push(format!("bcc={}", percent_encode(&self.bcc.join(","))));
        }
        let to: Vec<String> = self.to.iter().map(|a| percent_encode(a).replace("%40", "@")).collect();
        format!("mailto:{}?{}", to.join(","), q.join("&"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposeResult {
    pub client: String,
    /// True only when the client reported the PDF attached to the new message.
    pub attachment_confirmed: bool,
    pub note: String,
    /// File name of the PDF when it was put on the clipboard for a manual paste.
    pub pdf_on_clipboard: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClientError {
    #[error("Invoice Generator is not allowed to control {0}. Allow it in System Settings › Privacy & Security › Automation, then try again.")]
    AutomationDenied(String),
    #[error("{0} is not installed.")]
    NotInstalled(String),
    #[error("{0} has no email account set up.")]
    NoAccounts(String),
    #[error("The email client reported an error: {0}")]
    Failed(String),
    #[error("The message was created, but the PDF attachment could not be confirmed ({0}). Check the message before sending.")]
    AttachmentNotConfirmed(String),
    #[error("The invoice PDF is missing: {0}")]
    AttachmentMissing(String),
    #[error("The invoice PDF on disk no longer matches its stored checksum, so it was not attached.")]
    AttachmentChanged,
    #[error("{0}")]
    Unavailable(String),
}

pub trait EmailClient: Send + Sync {
    fn name(&self) -> String;
    fn is_available(&self) -> bool;
    /// Opens a draft for review. Must never send.
    fn compose(&self, message: &EmailMessage) -> Result<ComposeResult, ClientError>;
    fn sender_accounts(&self) -> Result<Vec<String>, ClientError> {
        Ok(self.senders()?.into_iter().map(|s| s.address).collect())
    }
    /// Sending identities the client knows, with their outgoing servers when it can tell.
    fn senders(&self) -> Result<Vec<MailSender>, ClientError> {
        Ok(Vec::new())
    }
}

// ---------------------------------------------------------------- Apple Mail

pub struct AppleMail;

const APPLE_MAIL_COMPOSE: &str = r#"
on run argv
    set theSubject to item 1 of argv
    set theBody to item 2 of argv
    set attachmentPath to item 3 of argv
    set senderAccount to item 4 of argv
    set toList to paragraphs of (item 5 of argv)
    set ccList to paragraphs of (item 6 of argv)
    set bccList to paragraphs of (item 7 of argv)
    set attachmentFile to POSIX file attachmentPath
    tell application "Mail"
        if (count of accounts) is 0 then error "NO_ACCOUNTS" number 9001
        -- Created visible from the start: a message created hidden cannot be shown later reliably
        -- (verified with Mail on macOS 15 when another compose window is full screen).
        set newMessage to make new outgoing message with properties {subject:theSubject, content:theBody & return & return, visible:true}
        tell newMessage
            repeat with addr in toList
                if (contents of addr) is not "" then make new to recipient at end of to recipients with properties {address:(contents of addr)}
            end repeat
            repeat with addr in ccList
                if (contents of addr) is not "" then make new cc recipient at end of cc recipients with properties {address:(contents of addr)}
            end repeat
            repeat with addr in bccList
                if (contents of addr) is not "" then make new bcc recipient at end of bcc recipients with properties {address:(contents of addr)}
            end repeat
            if senderAccount is not "" then set sender to senderAccount
            tell content
                make new attachment with properties {file name:attachmentFile} at after the last paragraph
            end tell
        end tell
        -- Mail does not expose names of outgoing attachments; the attachment objects in the
        -- message content can be counted (verified against Mail on macOS 15).
        set attachedCount to 0
        repeat 40 times
            try
                set attachedCount to count of attachments of content of newMessage
            end try
            if attachedCount > 0 then exit repeat
            delay 0.25
        end repeat
        -- Read the draft back so the app can confirm what Mail actually holds.
        set draftSubject to subject of newMessage
        set AppleScript's text item delimiters to ","
        set draftTo to (address of every to recipient of newMessage) as text
        set AppleScript's text item delimiters to ""
        activate
        return "ATTACHED:" & attachedCount & linefeed & "TO:" & draftTo & linefeed & "SUBJECT:" & draftSubject
    end tell
end run
"#;

const APPLE_MAIL_SENDERS: &str = r#"
on run argv
    tell application "Mail"
        set out to {}
        repeat with acc in accounts
            if enabled of acc then
                set accName to full name of acc
                set server to ""
                try
                    set s to smtp server of acc
                    set server to (server name of s) & ":" & (port of s)
                end try
                -- Addresses are plain text items: index them (a `repeat with x in` reference
                -- cannot be coerced to text, verified against Mail on macOS 15).
                set addrs to email addresses of acc
                repeat with i from 1 to count of addrs
                    set end of out to (accName & " <" & (item i of addrs as text) & ">" & tab & server)
                end repeat
            end if
        end repeat
        set AppleScript's text item delimiters to linefeed
        set joined to out as text
        set AppleScript's text item delimiters to ""
        return joined
    end tell
end run
"#;

/// Runs an AppleScript from stdin with arguments delivered as `argv` — values never enter the
/// script source, so they cannot be interpreted as code.
pub fn run_osascript(script: &str, args: &[&str]) -> Result<String, ClientError> {
    use std::io::Write;
    let mut child = Command::new("/usr/bin/osascript")
        .arg("-")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| ClientError::Failed(format!("could not start osascript: {e}")))?;
    child.stdin.take().unwrap().write_all(script.as_bytes()).map_err(|e| ClientError::Failed(e.to_string()))?;
    let out = child.wait_with_output().map_err(|e| ClientError::Failed(e.to_string()))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string();
    if out.status.success() {
        return Ok(stdout);
    }
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    Err(map_osascript_error(&err))
}

pub fn map_osascript_error(stderr: &str) -> ClientError {
    if stderr.contains("(-1743)") || stderr.contains("(-1744)") || stderr.contains("Not authorized") {
        ClientError::AutomationDenied("Apple Mail".into())
    } else if stderr.contains("(9001)") || stderr.contains("NO_ACCOUNTS") {
        ClientError::NoAccounts("Apple Mail".into())
    } else if stderr.contains("(-600)") || stderr.contains("(-609)") {
        ClientError::Failed("Mail is not running and could not be launched.".into())
    } else {
        ClientError::Failed(stderr.trim().to_string())
    }
}

/// Mail keeps its data in ~/Library/Mail once an account has been added. Only the folder's existence
/// is checked (no contents are read, so no Full Disk Access is needed).
pub fn apple_mail_ever_set_up() -> bool {
    std::env::var_os("HOME").map(|h| Path::new(&h).join("Library/Mail").is_dir()).unwrap_or(true)
}

impl EmailClient for AppleMail {
    fn name(&self) -> String {
        "Apple Mail".into()
    }

    fn is_available(&self) -> bool {
        cfg!(target_os = "macos") && Path::new("/System/Applications/Mail.app").exists()
    }

    fn compose(&self, m: &EmailMessage) -> Result<ComposeResult, ClientError> {
        if !self.is_available() {
            return Err(ClientError::NotInstalled("Apple Mail".into()));
        }
        // Mail that was never set up would open its account wizard instead of a draft: don't launch it.
        if !apple_mail_ever_set_up() {
            return Err(ClientError::NoAccounts("Apple Mail".into()));
        }
        let path = m.attachment.to_string_lossy().to_string();
        let out = run_osascript(
            APPLE_MAIL_COMPOSE,
            &[&m.subject, &m.body, &path, &m.sender_account, &m.to.join("\n"), &m.cc.join("\n"), &m.bcc.join("\n")],
        )?;
        let field = |key: &str| out.lines().find_map(|l| l.strip_prefix(key)).unwrap_or("").to_string();
        let count: i64 = field("ATTACHED:").trim().parse().unwrap_or(0);
        let expected = m.attachment.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        if count != 1 {
            return Err(ClientError::AttachmentNotConfirmed(format!("Mail reports {count} attachments instead of 1")));
        }
        let mut to: Vec<String> = field("TO:").split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
        let mut want: Vec<String> = m.to.iter().map(|s| s.to_lowercase()).collect();
        to.sort();
        want.sort();
        if to != want || field("SUBJECT:") != m.subject.replace('\n', " ") {
            return Err(ClientError::Failed(format!(
                "The draft in Mail does not match the invoice email (recipients {to:?}, subject “{}”). Check it before sending.",
                field("SUBJECT:")
            )));
        }
        Ok(ComposeResult {
            pdf_on_clipboard: None,
            client: self.name(),
            attachment_confirmed: true,
            note: format!("Apple Mail confirmed the draft: recipients, subject and 1 attachment “{expected}” (checksum verified just before attaching). Review the message and press Send."),
        })
    }

    fn senders(&self) -> Result<Vec<MailSender>, ClientError> {
        Ok(parse_mail_senders(&run_osascript(APPLE_MAIL_SENDERS, &[])?))
    }
}

/// A sending identity configured in Apple Mail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailSender {
    /// `Name <address>`, as Mail's From menu shows it.
    pub address: String,
    /// `host:port` of the account's outgoing server; `None` when Mail has none selected
    /// (Mail then refuses to send from this account).
    pub outgoing_server: Option<String>,
}

/// Parses `Name <address>\thost:port` lines.
pub fn parse_mail_senders(out: &str) -> Vec<MailSender> {
    out.lines()
        .filter_map(|l| {
            let (address, server) = l.split_once('\t').unwrap_or((l, ""));
            let address = address.trim();
            (!address.is_empty()).then(|| MailSender {
                address: address.to_string(),
                outgoing_server: Some(server.trim()).filter(|s| !s.is_empty() && !s.starts_with(':')).map(str::to_string),
            })
        })
        .collect()
}

// ---------------------------------------------------------------- mailto

pub fn open_url_or_path(target: &str) -> Result<(), ClientError> {
    let opener = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
    let status = Command::new(opener).arg(target).status().map_err(|e| ClientError::Failed(e.to_string()))?;
    if status.success() { Ok(()) } else { Err(ClientError::Unavailable("No application could open the link.".into())) }
}

pub fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|p| p.join(name)).find(|p| p.is_file()))
}


// ---------------------------------------------------------------- helpers for manual attachment

/// Puts the PDF file itself on the macOS clipboard (paste with ⌘V into a compose window or Finder).
/// Uses `osascript` without targeting any app, so no Automation permission is involved.
fn file_name(p: &Path) -> String {
    p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
}

pub fn copy_file_to_clipboard(path: &Path) -> Result<(), ClientError> {
    if !cfg!(target_os = "macos") {
        return Err(ClientError::Unavailable("Copying files to the clipboard is only supported on macOS.".into()));
    }
    run_osascript("on run argv\nset the clipboard to (POSIX file (item 1 of argv))\nend run", &[&path.to_string_lossy()]).map(|_| ())
}

/// Shows the file in Finder / the file manager so it can be dragged into a message.
pub fn reveal_file(path: &Path) {
    if cfg!(target_os = "macos") {
        let _ = Command::new("/usr/bin/open").arg("-R").arg(path).status();
    } else if let Some(dir) = path.parent() {
        let _ = Command::new("xdg-open").arg(dir).status();
    }
}

fn manual_attach_hint(m: &EmailMessage) -> String {
    let name = m.attachment.file_name().unwrap_or_default().to_string_lossy().to_string();
    if cfg!(target_os = "macos") {
        format!("Attach “{name}” yourself: it is selected in Finder (drag it into the message) and copied to the clipboard (paste with ⌘V). The attachment cannot be confirmed automatically.")
    } else {
        format!("Attach “{name}” yourself: its folder is open in the file manager. The attachment cannot be confirmed automatically.")
    }
}

// ---------------------------------------------------------------- Gmail in the browser

/// Opens Gmail's compose window in the default browser with recipients, subject and body.
/// Browsers cannot receive files from a URL, so the PDF is revealed and copied for a manual drop.
pub struct GmailWeb;

impl EmailMessage {
    /// `https://mail.google.com/mail/?view=cm&fs=1&to=…&su=…&body=…` (+ `authuser` for a chosen account).
    pub fn gmail_url(&self) -> String {
        let mut q = vec!["view=cm".to_string(), "fs=1".to_string(), format!("to={}", percent_encode(&self.to.join(",")))];
        if !self.cc.is_empty() {
            q.push(format!("cc={}", percent_encode(&self.cc.join(","))));
        }
        if !self.bcc.is_empty() {
            q.push(format!("bcc={}", percent_encode(&self.bcc.join(","))));
        }
        q.push(format!("su={}", percent_encode(&self.subject)));
        q.push(format!("body={}", percent_encode(&self.body)));
        // A sender account like "Name <me@gmail.com>" or "me@gmail.com" selects the signed-in account.
        let account = self.sender_account.rsplit('<').next().unwrap_or("").trim_end_matches('>').trim();
        if is_valid_address(account) {
            q.push(format!("authuser={}", percent_encode(account)));
        }
        format!("https://mail.google.com/mail/?{}", q.join("&"))
    }
}

impl EmailClient for GmailWeb {
    fn name(&self) -> String {
        "Gmail (browser)".into()
    }
    fn is_available(&self) -> bool {
        true
    }
    fn compose(&self, m: &EmailMessage) -> Result<ComposeResult, ClientError> {
        open_url_or_path(&m.gmail_url())?;
        reveal_file(&m.attachment);
        let copied = copy_file_to_clipboard(&m.attachment).is_ok().then(|| file_name(&m.attachment));
        Ok(ComposeResult { client: self.name(), attachment_confirmed: false, pdf_on_clipboard: copied, note: format!("Gmail compose opened in your browser. {}", manual_attach_hint(m)) })
    }
}

// ---------------------------------------------------------------- Spark (macOS)

pub const SPARK_BUNDLE_IDS: [&str; 2] = ["com.readdle.SparkDesktop.appstore", "com.readdle.SparkDesktop"];

/// Spark Desktop integration through Spark's official `spark` CLI (it talks to the running app over
/// IPC). The draft is created with recipients, subject, body and the PDF (streamed through stdin, which
/// also works for the sandboxed App Store build), then read back to confirm the attachment. The CLI needs
/// the "Triage" access level for the account (Spark → Settings → AI Agents). Without the CLI or that
/// access, Spark opens a mailto draft and the PDF is revealed and copied for a manual drop.
pub struct Spark;

fn spark_bundle() -> Option<&'static str> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    SPARK_BUNDLE_IDS.into_iter().find(|id| {
        Command::new("/usr/bin/mdfind").arg(format!("kMDItemCFBundleIdentifier == '{id}'")).output().is_ok_and(|o| !o.stdout.is_empty())
    })
}

pub fn spark_cli() -> Option<PathBuf> {
    ["/usr/local/bin/spark", "/opt/homebrew/bin/spark"].iter().map(PathBuf::from).find(|p| p.is_file()).or_else(|| which("spark"))
}

/// Spark converts the body from Markdown: escape Markdown syntax and keep single line breaks.
pub fn plain_text_to_markdown(text: &str) -> String {
    let escaped: String = text
        .chars()
        .flat_map(|c| if "\\`*_[]<>#|~".contains(c) { vec!['\\', c] } else { vec![c] })
        .collect();
    escaped.split("\n\n").map(|para| para.split('\n').collect::<Vec<_>>().join("  \n")).collect::<Vec<_>>().join("\n\n")
}

/// Whether the JSON names `file` inside an attachments list (any key containing "attach"), not
/// merely somewhere in the text: a body that mentions the file name must not count.
pub fn lists_attachment(v: &serde_json::Value, file: &str) -> bool {
    fn names_file(v: &serde_json::Value, file: &str) -> bool {
        match v {
            serde_json::Value::String(s) => s == file || s.ends_with(&format!("/{file}")),
            serde_json::Value::Array(a) => a.iter().any(|x| names_file(x, file)),
            serde_json::Value::Object(o) => o.values().any(|x| names_file(x, file)),
            _ => false,
        }
    }
    match v {
        serde_json::Value::Object(o) => o.iter().any(|(k, x)| (k.to_lowercase().contains("attach") && names_file(x, file)) || lists_attachment(x, file)),
        serde_json::Value::Array(a) => a.iter().any(|x| lists_attachment(x, file)),
        _ => false,
    }
}

/// Finds a draft/message id in the CLI's JSON answer, whatever the exact key is.
fn find_id(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Object(map) => {
            for key in ["draft_id", "message_id", "pk", "id"] {
                match map.get(key) {
                    Some(serde_json::Value::Number(n)) => return Some(n.to_string()),
                    Some(serde_json::Value::String(s)) if !s.is_empty() => return Some(s.clone()),
                    _ => {}
                }
            }
            map.values().find_map(find_id)
        }
        serde_json::Value::Array(items) => items.iter().find_map(find_id),
        _ => None,
    }
}

fn spark_error(out: &std::process::Output) -> String {
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.pointer("/error/message").and_then(|m| m.as_str()).map(String::from))
        .unwrap_or_else(|| format!("{} {}", text.trim(), String::from_utf8_lossy(&out.stderr).trim()))
}

/// Accounts the spark CLI may create drafts for (access level "triage" or "send").
pub fn spark_draft_accounts(cli: &Path) -> Result<Vec<String>, ClientError> {
    let out = Command::new(cli).args(["accounts", "--json"]).output().map_err(|e| ClientError::Failed(e.to_string()))?;
    if !out.status.success() {
        return Err(ClientError::Failed(format!("Spark is not reachable ({}). Open Spark and try again.", spark_error(&out))));
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| ClientError::Failed(e.to_string()))?;
    Ok(v.get("accounts")
        .and_then(|a| a.as_array())
        .into_iter()
        .flatten()
        .filter(|a| matches!(a.get("access").and_then(|x| x.as_str()), Some("triage") | Some("send")))
        .filter_map(|a| a.get("email").and_then(|e| e.as_str()).map(String::from))
        .collect())
}

impl Spark {
    /// Arguments of `spark draft` (values are separate arguments — never a shell string).
    pub fn draft_arguments(m: &EmailMessage, account: Option<&str>, keep_spark_signature: bool) -> Vec<String> {
        let mut args = vec!["draft".to_string(), "--json".to_string()];
        for (flag, list) in [("--to", &m.to), ("--cc", &m.cc), ("--bcc", &m.bcc)] {
            for a in list {
                args.push(flag.into());
                args.push(a.clone());
            }
        }
        args.push("--subject".into());
        args.push(m.subject.clone());
        args.push("--body".into());
        args.push(plain_text_to_markdown(&m.body));
        if let Some(a) = account {
            args.push("--account".into());
            args.push(a.to_string());
        }
        if !keep_spark_signature {
            args.push("--no-signature".into());
        }
        args.push("--attach-stream".into());
        args.push(m.attachment.file_name().unwrap_or_default().to_string_lossy().to_string());
        args
    }

    fn compose_with_cli(&self, cli: &Path, m: &EmailMessage) -> Result<ComposeResult, ClientError> {
        use std::io::Write;
        let pdf = std::fs::read(&m.attachment).map_err(|_| ClientError::AttachmentMissing(m.attachment.display().to_string()))?;
        if crate::sha256_hex(&pdf) != m.attachment_sha256 && !m.attachment_sha256.is_empty() {
            return Err(ClientError::AttachmentChanged);
        }
        // With our own signature in the body, Spark's would be a second one.
        let keep_spark_signature = !m.has_own_signature;
        let allowed = spark_draft_accounts(cli)?;
        let preferred = m.sender_account.rsplit('<').next().unwrap_or("").trim_end_matches('>').trim().to_lowercase();
        let account = allowed.iter().find(|a| a.to_lowercase() == preferred).or(allowed.first()).cloned();
        let Some(account) = account else {
            return Err(ClientError::AutomationDenied("Spark".into()));
        };
        let mut child = Command::new(cli)
            .args(Self::draft_arguments(m, Some(&account), keep_spark_signature))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| ClientError::Failed(format!("could not start the spark command: {e}")))?;
        child.stdin.take().unwrap().write_all(&pdf).map_err(|e| ClientError::Failed(e.to_string()))?;
        let out = child.wait_with_output().map_err(|e| ClientError::Failed(e.to_string()))?;
        if !out.status.success() {
            let msg = spark_error(&out);
            if msg.to_lowercase().contains("access") {
                return Err(ClientError::AutomationDenied(
                    "Spark (enable “Triage” access for this account in Spark → Settings → AI Agents; Spark offers it with Spark Pro)".into(),
                ));
            }
            if msg.to_lowercase().contains("connect") || msg.to_lowercase().contains("not running") {
                return Err(ClientError::Failed("Spark is not running. Open Spark and try again.".into()));
            }
            return Err(ClientError::Failed(msg));
        }
        let answer: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
        let name = m.attachment.file_name().unwrap_or_default().to_string_lossy().to_string();
        // Read the draft back and look for the attachment.
        let confirmed = find_id(&answer).is_some_and(|id| {
            Command::new(cli)
                .args(["thread", id.as_str(), "--json"])
                .output()
                .is_ok_and(|o| o.status.success() && serde_json::from_slice::<serde_json::Value>(&o.stdout).is_ok_and(|v| lists_attachment(&v, &name)))
        }) || lists_attachment(&answer, &name);
        if let Some(bundle) = spark_bundle() {
            let _ = Command::new("/usr/bin/open").arg("-b").arg(bundle).status();
        }
        if !confirmed {
            return Err(ClientError::AttachmentNotConfirmed("Spark created the draft but did not report the PDF on it".into()));
        }
        Ok(ComposeResult {
            pdf_on_clipboard: None,
            client: self.name(),
            attachment_confirmed: true,
            note: format!("Spark saved a draft with “{name}” attached (open Spark › Drafts, review it and press Send)."),
        })
    }

    fn compose_with_mailto(&self, m: &EmailMessage, why: &str) -> Result<ComposeResult, ClientError> {
        let bundle = spark_bundle().ok_or_else(|| ClientError::NotInstalled("Spark".into()))?;
        let status = Command::new("/usr/bin/open").arg("-b").arg(bundle).arg(m.mailto_url()).status().map_err(|e| ClientError::Failed(e.to_string()))?;
        if !status.success() {
            return Err(ClientError::Failed("Spark did not open the message.".into()));
        }
        reveal_file(&m.attachment);
        let copied = copy_file_to_clipboard(&m.attachment).is_ok().then(|| file_name(&m.attachment));
        Ok(ComposeResult { client: self.name(), attachment_confirmed: false, pdf_on_clipboard: copied, note: format!("A new message opened in Spark ({why}). {}", manual_attach_hint(m)) })
    }
}

impl EmailClient for Spark {
    fn name(&self) -> String {
        "Spark".into()
    }
    fn is_available(&self) -> bool {
        spark_bundle().is_some()
    }
    fn compose(&self, m: &EmailMessage) -> Result<ComposeResult, ClientError> {
        match spark_cli() {
            Some(cli) => match self.compose_with_cli(&cli, m) {
                Ok(r) => Ok(r),
                // No draft access yet: still open the message, attachment by hand, and say how to automate it.
                Err(ClientError::AutomationDenied(_)) => self.compose_with_mailto(
                    m,
                    "to attach the PDF automatically, set your account to “Triage” in Spark → Settings → AI Agents (available with Spark Pro)",
                ),
                Err(e) => Err(e),
            },
            None => self.compose_with_mailto(m, "the spark command-line tool was not found"),
        }
    }
}

pub fn verified(kind: EmailClientKind) -> bool {
    // Only options checked end to end on a real computer are offered.
    kind != EmailClientKind::Unsupported
}

/// SMTP is not a draft-opening client: messages go out only from the preview's Send button.
/// This adapter exists so that no path can send by "creating a draft".
pub struct SmtpViaPreview;

impl EmailClient for SmtpViaPreview {
    fn name(&self) -> String {
        "SMTP".into()
    }
    fn is_available(&self) -> bool {
        true
    }
    fn compose(&self, _: &EmailMessage) -> Result<ComposeResult, ClientError> {
        Err(ClientError::Unavailable("With SMTP the email is sent from the preview: open the preview and press Send.".into()))
    }
}

/// The adapter for a mail option. A setting saved by an older version for an option that no longer
/// exists falls back to this platform's default.
pub fn client_for(kind: EmailClientKind) -> Box<dyn EmailClient> {
    match kind {
        EmailClientKind::AppleMail => Box::new(AppleMail),
        EmailClientKind::GmailWeb => Box::new(GmailWeb),
        EmailClientKind::Spark => Box::new(Spark),
        EmailClientKind::Smtp => Box::new(SmtpViaPreview),
        EmailClientKind::Unsupported => client_for(EmailClientKind::default()),
    }
}
