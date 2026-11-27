//! Dev spike: from inside an app bundle, opens an Apple Mail draft with a synthetic PDF and
//! records whether Mail confirmed the attachment. Never sends.
use invoice_core::email::{AppleMail, EmailClient, EmailMessage};
fn main() {
    let dir = std::env::temp_dir().join("invoice-mail-spike");
    std::fs::create_dir_all(&dir).unwrap();
    let pdf = dir.join("Sample Invoice December 2026.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% synthetic spike attachment\n").unwrap();
    let m = EmailMessage {
        to: vec!["spike-test@example.com".into()],
        cc: vec![],
        bcc: vec![],
        subject: "SPIKE — do not send — \"quotes\" & 'apostrophes' \\ end".into(),
        body: "Test body with \"quotes\", backslash \\ and a line\nbreak.\n\" & do shell script \"echo pwned\"".into(),
        attachment: pdf.clone(),
        attachment_sha256: String::new(),
        sender_account: String::new(),
        has_own_signature: false,
    };
    let result = format!("{:?}", AppleMail.compose(&m));
    std::fs::write(dir.join("result.txt"), &result).unwrap();
    println!("{result}");
}
