//! Dev probe: runs the AppleScript file in $TMPDIR/osa-probe/script.applescript with the lines of
//! args.txt as argv (through invoice_core::email::run_osascript), writes result.txt. Never sends.
fn main() {
    let dir = std::env::temp_dir().join("osa-probe");
    let script = std::fs::read_to_string(dir.join("script.applescript")).unwrap_or_default();
    let args_text = std::fs::read_to_string(dir.join("args.txt")).unwrap_or_default();
    let args: Vec<&str> = args_text.split('\u{1e}').collect();
    let result = format!("{:?}", invoice_core::email::run_osascript(&script, &args));
    std::fs::write(dir.join("result.txt"), result).unwrap();
}
