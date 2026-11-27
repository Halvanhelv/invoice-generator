//! Manual check: opens the email for an existing invoice with a chosen mail option.
//! `cargo run --example compose_with -- <data dir> <GmailWeb|Spark|AppleMail|...> <invoice number>`
//! Opens a draft only; never sends.
use invoice_core::model::EmailClientKind;
use invoice_core::store::AppPaths;
use invoice_core::pdf::{PdfGenerator, fonts::FontSet};
use invoice_core::service::InvoiceService;
use invoice_core::store::Store;
use std::sync::Arc;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let kind: EmailClientKind = serde_json::from_str(&format!("\"{}\"", a[2])).expect("client kind");
    let number: i64 = a[3].parse().unwrap();
    let store = Store::open(AppPaths::new(std::path::Path::new(&a[1]))).unwrap();
    let service = InvoiceService::new(store, Arc::new(PdfGenerator::new(FontSet::standard())));
    let r = service.store.invoices().unwrap().into_iter().find(|r| r.number == number).expect("invoice");
    match service.prepare_email(r.id, Some(kind)) {
        Ok(res) => println!("OK confirmed={} client={} note={}", res.attachment_confirmed, res.client, res.note),
        Err(e) => println!("ERR {e}"),
    }
}
