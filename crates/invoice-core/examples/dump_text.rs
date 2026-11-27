//! Dev tool: prints the hayro text layer of PDFs (lines with positions).
fn main() {
    for path in std::env::args().skip(1) {
        let data = std::fs::read(&path).expect("read");
        let doc = invoice_core::pdf::reader::extract_text(&data).expect("pdf");
        println!("===== {path} pages={}", doc.page_count);
        for line in doc.pages[0].lines() {
            println!("{:7.2} {:7.2} {:?}", line.x, line.baseline, line.text);
        }
    }
}
